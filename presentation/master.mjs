// Only the per-presentation database is passed to the actual Rust service.
import Worker from "./engine/index.js";
import { AsyncLocalStorage } from "node:async_hooks";
import { partnerConfig, bankRequest, debit } from "./treasury.mjs";

// All provider calls are in-process. No fall-through to the public network.
const localOnly = new AsyncLocalStorage();
const localFetch = async (resource,init) => {
  const state = localOnly.getStore();
  if (!state) throw Error("OUTBOUND_DISABLED");
  return bankRequest(state,new Request(resource,init));
};
globalThis.fetch = localFetch;
if (globalThis.fetch !== localFetch) throw Error("ISOLATION_REQUIRED");

class Statement {
  constructor(db,sql,args=[]) { Object.assign(this,{db,sql,args}); }
  bind(...args) { return new Statement(this.db,this.sql,args); }
  async all() { return this.db.execute(this); }
  async run() { return this.db.execute(this); }
  async first(column) {
    const row = this.db.execute(this).results[0];
    return column ? row?.[column] ?? null : row ?? null;
  }
}
class D1Database {
  constructor(storage,state) { Object.assign(this,{storage,state}); }
  prepare(sql) {
    const day=this.state.tripDay;
    if (Number.isSafeInteger(day) && day>0 && sql.includes(" AS today,") && sql.includes("kb_departure_stage"))
      sql=sql.replaceAll("(unixepoch()+10800)/86400",String(day));
    return new Statement(this,sql);
  }
  execute({sql,args}) {
    const db=this.storage.sql;
    try {
      const cursor=db.exec(sql,...args);
      const results=cursor.toArray();
      const write=cursor.rowsWritten>0;
      const stats=write ? db.exec("SELECT changes() AS changes, last_insert_rowid() AS id").one() : null;
      return {results,success:true,meta:{changes:stats?.changes||0,last_row_id:stats?.id||0,
        changed_db:write,duration:0,rows_read:cursor.rowsRead,rows_written:cursor.rowsWritten}};
    } catch (error) {
      const message=error.message ?? "SQL_ERROR";
      console.warn("presentation/sql",sql.trim().split(/\s+/)[0].slice(0,15));
      throw new Error("D1_ERROR: "+message,{cause:error});
    }
  }
  async batch(statements) {
    return this.storage.transactionSync(()=>statements.map(s=>this.execute(s)));
  }
}
// worker-rs validates the binding name even in optimized builds.
Object.defineProperty(D1Database,"name",{value:"D1Database"});

export function runtime(storage,state,pending,reading=false) {
  const db=new D1Database(storage,state);
  let position=0,id=0;
  return {
    state,sql:storage.sql,now:pending.now,
    uuid() { return pending.ids[id++] ??= crypto.randomUUID(); },
    debit(paymentID) { return debit(state,paymentID); },
    async call(method,path,body=null,actor="owner") {
      if (!path.startsWith("/api/business/v1/organizations/") || !["owner","supplier"].includes(actor))
        throw Error("DENIED_INTERNAL_ROUTE");
      const index=position++;
      const route=[actor,method,path].join(" ");
      const cached=!reading && storage.sql.exec("SELECT route,answer FROM sb_calls WHERE seq=?",index).toArray()[0];
      if (cached) {
        if (route!==cached.route) throw Error("COMMAND_SEQUENCE_CHANGED");
        return JSON.parse(cached.answer);
      }
      const principal=state.actors[actor];
      const req=new Request("https://business.invalid"+path,{
        method,redirect:"manual",
        headers:{"Content-Type":"application/json",Authorization:"Bearer "+principal.token,
          "X-Iumrah-Device-ID":principal.install,"X-Iumrah-Device-Secret":principal.secret},
        body:body==null?undefined:JSON.stringify(body)
      });
      const env={HOTELS_DB:db,KEPLER_BUSINESS_IDENTITY_MODE:"live-v1",
        KEPLER_ACTIVE_SALE_DOC_KEY:state.vault,KEPLER_SUPPLIER_PAY_CONFIG:JSON.stringify(partnerConfig(state))};
      const response=await localOnly.run(state,()=>Worker.prototype.fetch.call({env,ctx:{}},req));
      const data=await response.json();
      if (!response.ok || data.ok===false) {
        console.warn("presentation/master",index,method,path.split("/")[6],response.status,data.error);
        throw Error("MASTER_"+response.status+"_"+(data.error||"UNAVAILABLE"));
      }
      if(!reading) storage.transactionSync(()=>{
        storage.sql.exec("INSERT INTO sb_calls(seq,route,answer) VALUES (?,?,?)",index,route,JSON.stringify(data));
        storage.sql.exec("UPDATE sb_state SET pending=? WHERE id=1",JSON.stringify({...pending,bank:state.bank}));
      });
      return data;
    }
  };
}
