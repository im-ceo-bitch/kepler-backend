// Only fixed operations on a synthetic trip. No proxy, arbitrary SQL, uploads or clock parameters.
import {bootstrap} from "./seed.mjs";
import {advance} from "./trip.mjs";
import {runtime} from "./master.mjs";
const UUID=/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
const PREFIX=/^\/v1\/presentation\/(manual|hybrid|iumrah)(?:\/documents\/(ticket|voucher|visa|traveler))?$/;
const KEY=/^[A-Za-z0-9_-]{32,128}$/;
// Do not keep a demonstration beyond the shortest supplier hold.
const ttl=24*3600*1000;
const headers={"Cache-Control":"no-store","X-Content-Type-Options":"nosniff","Referrer-Policy":"no-referrer"};
const json=(data,status=200)=>Response.json(data,{status,headers});
const fail=(status,error)=>json({error},status);
const steps=mode=>["plan","sale","advance","order","approve","pay","reconcile","documents","gather","depart","return","balance","audit","close"]
  .filter(x=>mode!=="manual"||!["approve","reconcile"].includes(x));

function empty(mode) {
  const hex=()=>crypto.randomUUID().replaceAll("-","");
  return {mode,generation:crypto.randomUUID(),revision:0,history:[],vault:hex()+hex(),
    tenant:crypto.randomUUID(),expires:Date.now()+ttl,
    view:{phase:"draft",paidMinor:0,expenseMinor:0,feeMinor:0,profitMinor:0,bankMinor:200000,cashMinor:0,
      heldMinor:0,orders:[],documents:0,attended:false,day:0,startDay:0,endDay:0,reference:""}};
}
function snapshot(s) {
  return json({...s.view,mode:s.mode,revision:s.revision,generation:s.generation,
    next:steps(s.mode)[s.revision]??null,history:s.history,sandbox:true,version:1});
}
export default {
  async fetch(request,env){
    const url=new URL(request.url), route=PREFIX.exec(url.pathname);
    if(!route || url.search) return fail(404,"UNKNOWN_ROUTE");
    if(!["GET","POST"].includes(request.method) || (route[2] && request.method!=="GET"))return fail(405,"METHOD");
    if(!env.TRIPS || !KEY.test(env.PRESENTATION_KEY??""))return fail(503,"NOT_CONFIGURED");
    const auth=request.headers.get("Authorization")??"";
    const device=request.headers.get("X-Presentation-ID")??"";
    const bytes=new TextEncoder(), expected=bytes.encode("Bearer "+env.PRESENTATION_KEY), supplied=bytes.encode(auth);
    if(!UUID.test(device)||expected.length!==supplied.length||!crypto.subtle.timingSafeEqual(expected,supplied))return fail(401,"ACCESS");
    let command=null;
    if(request.method==="POST"){
      if(request.headers.get("Content-Type")?.split(";")[0]!=="application/json")return fail(415,"CONTENT");
      if(!request.body || Number(request.headers.get("Content-Length")??0)>512)return fail(413,"SIZE");
      const stream=request.body.getReader(), buffer=new Uint8Array(512);
      let n=0;
      try {
        for(;;){
          const {done,value}=await stream.read();
          if(done)break;
          if(n+value.length>512){stream.cancel().catch(()=>{});return fail(413,"SIZE")}
          buffer.set(value,n); n+=value.length;
        }
        command=JSON.parse(new TextDecoder("utf-8",{fatal:true}).decode(buffer.subarray(0,n)));
      }catch{return fail(400,"BODY")}
      if(!command || Object.keys(command).sort().join()!=="action,generation,id,revision" ||
        !UUID.test(command.id) || !UUID.test(command.generation) ||
        !Number.isSafeInteger(command.revision) || typeof command.action!=="string")return fail(422,"COMMAND");
    }
    // The access key never enters the object or downstream Business APIs.
    const id=env.TRIPS.idFromName("v1:"+device+":"+route[1]);
    try {
      return await env.TRIPS.get(id).fetch("https://private.invalid"+url.pathname,{
        method:request.method,body:command?JSON.stringify(command):undefined});
    }catch{return fail(503,"RETRY")}
  }
};

export class PresentationTrip {
  constructor(ctx) {
    this.storage=ctx.storage;
    this.tail=Promise.resolve();
  }
  enqueue(fn) {
    const next=this.tail.then(fn);
    this.tail=next.then(()=>{},()=>{});
    return next;
  }
  fetch(req) {
    return this.enqueue(async()=>{
      try{return await this.handle(req)}
      catch(err){
        console.warn("presentation/step",String(err.message??err).slice(0,160),err.stack?.split("\n")[1]);
        return fail(503,"RETRY");
      }
    });
  }
  alarm(){
    return this.enqueue(async()=>{
      const row=this.current();
      if(!row || row.state.expires<=Date.now())await this.storage.deleteAll();
      else await this.storage.setAlarm(row.state.expires);
    });
  }
  current(){
    const db=this.storage.sql;
    if(!db.exec("SELECT name FROM sqlite_schema WHERE name='sb_state'").toArray().length)return null;
    const row=db.exec("SELECT state,pending FROM sb_state WHERE id=1").toArray()[0];
    return row?{state:JSON.parse(row.state),pending:JSON.parse(row.pending)}:null;
  }
  async fresh(mode,id=null){
    const state=empty(mode);
    state.resetID=id;
    await this.storage.deleteAll();
    this.storage.transactionSync(()=>{
      const db=this.storage.sql;
      db.exec("CREATE TABLE sb_state(id INTEGER PRIMARY KEY, state TEXT NOT NULL,pending TEXT)");
      db.exec("CREATE TABLE sb_calls(seq INTEGER PRIMARY KEY, route TEXT NOT NULL, answer TEXT NOT NULL)");
      db.exec("INSERT INTO sb_state(id,state) VALUES(1,?)",JSON.stringify(state));
    });
    await this.storage.setAlarm(state.expires);
    return state;
  }
  commit(s){
    this.storage.transactionSync(()=>{
      this.storage.sql.exec("UPDATE sb_state SET state=?,pending=NULL WHERE id=1",JSON.stringify(s));
      this.storage.sql.exec("DELETE FROM sb_calls");
    });
  }
  async handle(req){
    const [,mode,kind]=PREFIX.exec(new URL(req.url).pathname);
    let row=this.current();
    if(!row || row.state.expires<=Date.now())row={state:await this.fresh(mode)};
    const s=row.state;
    if(kind){
      const t=s.trip, rev=t?.versions?.[kind];
      if(kind==="traveler" ? !t?.sale : !rev || !s.view.documents)return fail(404,"DOCUMENT");
      const path=kind==="traveler" ? s.org+"/active-sales/"+t.sale+"/travelers/1/pdf" :
        s.org+"/journey/"+t.departure+"/document/"+t.sale+"/1/"+kind+"/"+rev;
      const {pdf}=await runtime(this.storage,s,{},true).call("GET",path);
      return json({pdf,kind,generation:s.generation,sandbox:true});
    }
    if(req.method==="GET")return snapshot(s);
    const cmd=await req.json();
    if(cmd.action==="reset" && cmd.id===s.resetID)return snapshot(s);
    if(cmd.generation!==s.generation || cmd.id===s.resetID)return fail(409,"STALE");
    const prior=s.history.find(x=>x.id===cmd.id);
    if(prior)return prior.action===cmd.action && s.history.indexOf(prior)===cmd.revision?snapshot(s):fail(409,"ID_REUSED");
    if(cmd.revision!==s.revision)return fail(409,"STALE");
    if(cmd.action==="reset")return snapshot(await this.fresh(mode,cmd.id));
    if(cmd.action!==steps(mode)[s.revision])return fail(409,"STEP");
    if(!s.actors){
      try {
        await bootstrap(runtime(this.storage,s,{ids:[],now:Math.floor(Date.now()/1000)}));
        this.commit(s);
      }catch(err){await this.storage.deleteAll(); throw err}
    }
    const task=row.pending??{ids:[],now:Math.floor(Date.now()/1000)};
    if(task.bank)s.bank=task.bank;
    await advance(runtime(this.storage,s,task),cmd.action);
    s.history.push({id:cmd.id,action:cmd.action,day:s.view.day,paidMinor:s.view.paidMinor,expenseMinor:s.view.expenseMinor});
    s.revision++;
    this.commit(s);
    return snapshot(s);
  }
}

