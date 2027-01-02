// Run with Node 22+, Miniflare 4 on NODE_PATH and a locally compiled Worker.
// Every outbound request terminates in this process. No Apple account required.
const {Miniflare, Response} = require("miniflare");
const {generateKeyPairSync, randomBytes, verify} = require("node:crypto");
const {execFileSync} = require("node:child_process");
const assert = require("node:assert/strict");
const path = require("node:path");
const {setTimeout: pause} = require("node:timers/promises");
process.chdir(path.resolve(__dirname, ".."));
const fixture = JSON.parse(execFileSync("python3", ["-B", "-c", `
import sys, sqlite3, json
sys.path.insert(0,'scripts')
from test_family_access import seed, SENDER, TRAVEL
def statements(name):
    text=''
    for c in seed(name):
        text+=c
        if c==';' and sqlite3.complete_statement(text):
            yield text.strip()
            text=''
print(json.dumps(dict(sender=SENDER,trip=TRAVEL,db={k+'_DB':list(statements(k)) for k in ['HOTELS','BOOKINGS']})))
`]));
const {privateKey,publicKey} = generateKeyPairSync("ec",{namedCurve:"prime256v1"});
const captured = [];
let answer = 200;
const mf = new Miniflare({
    modules: true, scriptPath: "build/index.js", modulesRules: [{type:"CompiledWasm",include:["**/*.wasm"]}],
    compatibilityDate: "2026-07-08", d1Databases: Object.keys(fixture.db),
    bindings: {KEPLER_CLIENT_MODE:"rust-v1",KEPLER_CLIENT_HOST:"127.0.0.1",KEPLER_IDENTITY_PROVIDER_MODE:"live-v1",
        KEPLER_IOS_DELIVERY:"live-v1", APPLE_TEAM_ID:"LOCALTEAM1",APNS_KEY_ID:"LOCALTEST1",
        APNS_PRIVATE_KEY:privateKey.export({type:"pkcs8",format:"pem"})},
    outboundService: async req => {
        captured.push({url:req.url, headers:req.headers, body:await req.json()});
        return new Response(answer === 410 ? '{"reason":"Unregistered"}' : "",{status:answer});
    }
});
const secret = () => randomBytes(32).toString("hex");
async function run(){
    for(const [name,sql] of Object.entries(fixture.db)){
        const db = await mf.getD1Database(name);
        for(let i=0;i<sql.length;i+=30) await db.batch(sql.slice(i,i+30).map(s=>db.prepare(s)));
    }
    const db = await mf.getD1Database("HOTELS_DB");
    const guest = secret(), code = secret(), token = secret(), installation = secret();
    async function call(op,data,asGuest=false,expected=200) {
        let headers = {"content-type":"application/json"};
        if(asGuest) headers["X-Family-Session"] = guest;
        else headers.Authorization = "Bearer "+fixture.sender;
        let res = await mf.dispatchFetch("http://127.0.0.1/api/package/family/invitations",
            {method:"POST",headers,body:JSON.stringify({action:"together",op,...data})});
        const result = await res.json();
        assert.equal(res.status,expected,op+" "+(result.error||""));
        return result;
    }
    await call("issue",{requestKey:code,bookingID:fixture.trip});
    const {room} = await call("join",{code,adult:true,label:"Private"},true);
    const roomID=room.id;
    async function waitFor(predicate){
        for(let i=0;i<100;i++) {if(await predicate()) return; await pause(100);}
        throw Error("Dispatch timed out. Captured "+captured.length);
    }
    for(const [i,environment] of ["development","production"].entries()){
        await call("push",{enabled:true,token,installation,environment,revision:i+1,locale:"ru"},true);
        answer = i===0 ? 200 : 410;
        await call("meeting",{roomID,label:"Private",latitude:21.427,longitude:39.824+i});
        await waitFor(()=>captured.length>i);
        const {url,body,headers}=captured[i];
        assert.equal(url,"https://api."+(i?"":"sandbox.")+"push.apple.com/3/device/"+token);
        assert.deepEqual(Object.keys(body).sort(),["aps","eventID","type"]);
        assert.equal(body.type,"family_together");
        for(const k of [token,installation,guest,roomID,"Private","21.427",fixture.trip]) assert(!JSON.stringify(body).includes(k));
        assert.equal(headers.get("apns-topic"),"com.iumrah.app");
        assert.equal(headers.get("apns-push-type"),"alert");
        assert.equal(headers.get("apns-collapse-id"),body.eventID);
        assert.equal(headers.get("apns-id"),body.eventID);
        const ttl=Number(headers.get("apns-expiration"))-Date.now()/1000;
        assert(ttl>0 && ttl<=600);
        const auth=headers.get("authorization");
        assert(auth.startsWith("bearer "));
        assert.equal(auth,captured[0].headers.get("authorization"),"reuse provider JWT");
        const [h,p,s]=auth.slice(7).split(".");
        assert(verify("sha256",Buffer.from(h+"."+p),{key:publicKey,dsaEncoding:"ieee-p1363"},Buffer.from(s,"base64url")));
        const {eventID}=body;
        if(i===0){
            await waitFor(async()=>await db.prepare("SELECT state FROM family_push_outbox_v8 WHERE event_id=?").bind(eventID).first("state")==="sent");
            const result=await call("resolve",{eventID},true);
            assert.equal(result.room.id,roomID);
            assert.equal(result.kind,"meeting");
            await call("resolve",{eventID},false,403);
        } else {
            await waitFor(async()=>await db.prepare("SELECT count(*) AS n FROM family_push_devices_v8").first("n")===0);
            await call("resolve",{eventID},true,403);
        }
    }
    assert.equal(captured.length,2);
    console.log("PASS local APNs adapter · signed requests, sandbox + production targets, privacy, tap, 410 removal");
}
run().catch(error=>{console.error(error);process.exitCode=1;}).finally(()=>mf.dispose());
