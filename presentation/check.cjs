// In-process workerd, no external providers.
const {Miniflare}=require("miniflare");
const {randomUUID,randomBytes}=require("node:crypto");
const fs=require("node:fs"),path=require("node:path"),assert=require("node:assert/strict");
const config=require("./wrangler.json"),secret=randomBytes(32).toString("hex"),install=randomUUID();
const directory=process.env.PRESENTATION_CAPTURE;
if(directory)fs.mkdirSync(directory,{mode:0o700});
const root=path.resolve(__dirname,"..");
const sources=["presentation/index.mjs", ...fs.readdirSync(__dirname).filter(s=>s.endsWith(".mjs")&&s!=="index.mjs").map(s=>"presentation/"+s),"presentation/engine/index.js"];
const modules=sources.map(name=>({type:"ESModule",path:path.join(root,name)}));
modules.push({type:"CompiledWasm",path:path.join(root,"presentation/engine/index_bg.wasm")});
// Optional fault injection is confined to this in-memory test process.
// Interrupt two real multi-call operations after a successful internal write.
const interrupt=process.env.PRESENTATION_FAULTS==="1";
if(interrupt){
  const module=modules.find(m=>m.path.endsWith("/master.mjs"));
  module.contents=fs.readFileSync(module.path,"utf8").replace("      return data;",`
      if ((method==="POST" && path.endsWith("/supply/catalog")) ||
          (method==="POST" && body?.kind==="settle")) {
        if (!globalThis.failures) globalThis.failures=new Set();
        const key=state.generation + ":" + state.revision;
        if(!globalThis.failures.has(key)){
           globalThis.failures.add(key);
           throw Error("LOCAL_INTERRUPTION");
        }
      }
      return data;`);
}
const mf=new Miniflare({modules,modulesRoot:root,cf:false,host:"127.0.0.1",
  compatibilityDate:config.compatibility_date,compatibilityFlags:config.compatibility_flags,
  durableObjects:{TRIPS:{className:"PresentationTrip",useSQLite:true}},
  bindings:{PRESENTATION_KEY:secret},outboundService:()=>{throw Error("External request forbidden")}});
async function call(route,command=null,status=200,device=install,key=secret) {
  const body=command?JSON.stringify(command):null;
  const r=await mf.dispatchFetch("http://localhost/v1/presentation/"+route,{method:body?"POST":"GET",
    headers:{"X-Presentation-ID":device,"Authorization":"Bearer "+key,"Content-Type":"application/json"},body});
  const text=await r.text();
  assert.equal(r.status,status,route+" "+command?.action+" "+r.status+" "+text.slice(0,82));
  assert.equal(r.headers.get("Cache-Control"),"no-store");
  return JSON.parse(text);
}
function command(s, action=s.next){
  return {id:randomUUID(),revision:s.revision,generation:s.generation,action};
}
async function run(mode){
  let s=await call(mode);
  const list=[s];
  assert.equal(s.next,"plan");
  assert.equal(s.sandbox,true);
  await call(mode+"/documents/ticket",null,404);
  await call(mode,command(s,"close"),409);
  await call(mode,{...command(s),amount:99},422);
  let first;
  while(s.next){
    const op=command(s);
    first??=op;
    const old=s;
    if(interrupt && ((op.action==="order" && mode!=="manual") ||
                     (op.action==="pay" && mode!=="iumrah"))){
      await call(mode,op,503);
      assert.deepEqual(await call(mode),old);
    }
    if(["plan","advance","pay","reconcile","close"].includes(op.action)){
      const [a,b]=await Promise.all([call(mode,op),call(mode,op)]);
      assert.deepEqual(a,b);s=a;
    }else s=await call(mode,op);
    assert.equal(s.revision,old.revision+1);
    assert.deepEqual(await call(mode),s);
    assert.equal(s.history.at(-1).action,op.action);
    assert.equal(s.profitMinor,s.paidMinor-s.expenseMinor);
    assert.equal(s.bankMinor+s.cashMinor,200000+s.profitMinor);
    list.push(s);
    if(op.action==="advance")assert.equal(s.paidMinor,50000);
    if(op.action==="order")assert.equal(s.orders.length,7);
    if(op.action==="pay")assert.equal(s.heldMinor,({manual:0,hybrid:21210,iumrah:101000})[mode]);
    if(op.action==="sale"){
      const profile=await call(mode+"/documents/traveler");
      assert.equal(Buffer.from(profile.pdf,"base64").subarray(0,5).toString(),"%PDF-");
    }
    if(op.action==="documents" || op.action==="close"){
      for(const kind of ["ticket","visa","voucher"]){
        const d=await call(mode+"/documents/"+kind);
        assert.equal(d.generation,s.generation);
        const bytes=Buffer.from(d.pdf,"base64");
        assert.equal(bytes.subarray(0,5).toString(),"%PDF-");
        if(directory && mode==="iumrah")fs.writeFileSync(path.join(directory,kind+".pdf"),bytes);
      }
    }
  }
  assert.equal(s.phase,"closed");
  const fee={manual:0,hybrid:210,iumrah:1000}[mode];
  assert.equal(s.paidMinor,150000);
  assert.equal(s.feeMinor,fee);
  assert.equal(s.profitMinor,50000-fee);
  assert.equal(s.day,s.endDay);
  assert.equal(s.attended,true);
  assert.deepEqual(await call(mode,first),s);
  await call(mode,command(s,"sale"),409);
  assert.equal((await call(mode,null,200,randomUUID())).revision,0);
  if(directory)fs.writeFileSync(path.join(directory,mode+".json"),JSON.stringify(list));
  console.log("PASS",mode,s.revision,s.phase,s.profitMinor,"cents, replays, isolation, 3 PDFs before and after closing");
  return s;
}
async function main(){
  if(process.env.PRESENTATION_PROBE){
    const origin=(await mf.ready).origin;
    assert.match(origin,/^http:\/\/127\.0\.0\.1:\d+$/);
    await new Promise((resolve,reject)=>{
      const proc=require("node:child_process").spawn(process.env.PRESENTATION_PROBE,[],{
        stdio:"inherit",env:{PATH:process.env.PATH,PROBE_ORIGIN:origin,PROBE_KEY:secret}});
      proc.once("error",reject);
      proc.once("exit",code=>code===0?resolve():reject(Error("Swift client failed")));
    });
    return;
  }
  await call("manual",null,401,install,"bad");
  await call("manual",null,401,"bad");
  await call("manual/__test",null,404);
  const [a,b,c]=await Promise.all(["manual","hybrid","iumrah"].map(run));
  const reset=command(b,"reset");
  const blank=await call("hybrid",reset);
  assert.notEqual(blank.generation,b.generation);
  assert.deepEqual(await call("hybrid",reset),blank);
  assert.equal(blank.revision,0);
  await call("hybrid",command(b,"plan"),409);
  await call("hybrid/documents/visa",null,404);
  assert.equal((await call("hybrid",command(blank))).revision,1);
  assert.deepEqual(await call("manual"),a);
  assert.deepEqual(await call("iumrah"),c);
  console.log("PASS stale action refused, reset isolated, reset replay safe, trip can start again");
}
main().catch(error=>{console.error(error);process.exitCode=1}).finally(()=>mf.dispose());

