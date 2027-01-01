"""Exercise the real customer binding selection locally, with zero external credentials."""
from pathlib import Path
import csv, json, sqlite3, uuid, tempfile, subprocess
from urllib.request import Request
from local_runtime import local_env,local_worker,open_local,free_port
ROOT=Path(__file__).resolve().parents[1]
EXTRA={"HOTELS":["hotels_tables","booking","care","media","delivery","family"],"BOOKINGS":["bookings_tables","telegram"],"FLIGHTS":[]}
def schema(name):
    baseline=(ROOT/f"migrations/baseline/{name}_DB.sql").read_text()
    additional="\n".join((ROOT/f"migrations/local/client_{t}.sql").read_text() for t in EXTRA[name])
    if name=="HOTELS":
        baseline+="\n"+(ROOT/"migrations/local/client_staging_once.sql").read_text()
    return baseline+"\n"+additional+"\n"+additional
def check(base):
    with (ROOT/"contracts/ios-client.tsv").open() as f:
        routes=[r for r in csv.reader(f,delimiter="\t") if r[0]!="method" and r[3]!="ios_off"]
    assert len(routes)==126
    failures=[]
    for method,p,*_ in routes:
        path=p.replace("{id}","IUM-2099-ABCDEFG").replace("{position}","1")
        if "/offers/saved/" in path:path=path.replace("IUM-2099-ABCDEFG","PKG-93E8D128-83C2-4AAD-9CAB-35AD7CCC00AD")
        if "/storefront/packages/" in path:path=path.replace("IUM-2099-ABCDEFG","1234567890")
        data=None if method=="GET" else b"{}"
        with open_local(Request(base+path,data=data,headers={"Content-Type":"application/json"},method=method),15) as r:
            raw=r.read()
            try: obj=json.loads(raw)
            except ValueError: obj={}
            error=str(obj.get('error','')) if isinstance(obj,dict) else ''
            if r.status==500 or "PREVIEW_DISABLED" in error or error in ["CLIENT_ROUTE_UNHANDLED","MODULE_NOT_MIGRATED","MIGRATION_INCOMPLETE","CLIENT_CONFIGURATION_INVALID","LOCAL_CONFIGURATION_ONLY"] or (r.status==404 and error=="NOT_FOUND" and not r.headers.get("x-kepler-environment")):
                failures.append((method,p,r.status,error))
            if r.status==405: failures.append((method,p,r.status,error))
            if method=="GET" and p.endswith("/trips"):assert r.status in (401,403)
    for p in ("/api/admin/package/booking/IUM-2099-ABCDEFG","/api/business/v1/auth/session","/api/internal/telegram/retry","/__kepler/health","/api/package/family/circle"):
        with open_local(Request(base+p),5) as r: assert r.status==404,(p,r.status)
    assert not failures,failures
    print(f"Dispatched {len(routes)} active iOS method/path pairs without fixtures. Checked isolated scope on 5 disallowed routes.")
def main(guest=False):
    with tempfile.TemporaryDirectory() as d:
        tmp=Path(d)
        env=local_env(tmp)
        if guest:
            from smoke_ios_rust import seed, exercise, KEY
            seed(tmp)
        state=tmp/"state"
        config=ROOT/(".runtime-"+uuid.uuid4().hex+".generated.json")
        cfg=json.loads((ROOT/"wrangler.json").read_text())
        cfg.pop("build")
        cfg["name"]="kepler-native-client-test"
        cfg["vars"]={"KEPLER_CLIENT_MODE":"rust-v1","KEPLER_CLIENT_HOST":"127.0.0.1","KEPLER_IDENTITY_PROVIDER_MODE":"live-v1"}
        if guest:
            cfg["vars"]["PACKAGE_QUOTE_SEAL_KEY"]=KEY
            cfg["vars"]["IUMRAH_SESSION_SECRET"]=uuid.uuid4().hex
        cfg["d1_databases"]=[{"binding":name+"_DB","database_name":"ios-"+name.lower(),"database_id":str(uuid.uuid4())} for name in EXTRA]
        config.write_text(json.dumps(cfg))
        try:
            for name in EXTRA:
                ddl=schema(name)
                if guest and name!="FLIGHTS":
                    ddl=(tmp/(name.lower()+".sql")).read_text()
                    if name=="HOTELS":
                        for t in ["media","delivery","family"]:
                            ddl+="\n"+(ROOT/f"migrations/local/client_{t}.sql").read_text()
                with sqlite3.connect(":memory:") as conn: conn.executescript(ddl)
                f=tmp/(name+".sql")
                f.write_text(ddl)
                subprocess.run(["wrangler","d1","execute","ios-"+name.lower(),"--local","--config",str(config),"--persist-to",str(state),"--file",str(f)],cwd=ROOT,env=env,check=True,stdout=subprocess.DEVNULL,timeout=90)
            with local_worker(ROOT,config,state,env,free_port(),tmp/"worker.log",client=True) as base:
                if guest: exercise(base,None,None)
                else: check(base)
        finally: config.unlink(missing_ok=True)
if __name__=="__main__":
    main()
    main(guest=True)
