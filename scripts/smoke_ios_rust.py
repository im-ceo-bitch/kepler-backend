#!/usr/bin/env python3
"""Local workerd + D1 end-to-end test. No remote bindings, real OTP delivery or deployment."""
import concurrent.futures
import sqlite3
import copy
import datetime
import zipfile
import io
import hashlib
import hmac
import json
from pathlib import Path
import re
import subprocess
import tempfile
from urllib.request import Request
import uuid

from local_runtime import free_port, local_env, local_worker, open_local
from smoke_identity import build_seed
from smoke_quote import KEY, booking, crypt, encoded

ROOT = Path(__file__).resolve().parents[1]
FIX = ROOT / "tests/fixtures"


def table(database, name):
    source = (ROOT/f"migrations/baseline/{database}_DB.sql").read_text()
    return re.search(rf"CREATE TABLE IF NOT EXISTS {name} \(.*?;", source, re.S).group()


def seed(tmp):
    build_seed(tmp, json.loads((FIX / "flight-parity.json").read_text()))
    with (tmp/"hotels.sql").open("a") as f:
        print(table("HOTELS", "iumrah_booking_email_subscriptions"), file=f)
        print(table("HOTELS", "intelligence_events"), file=f)
        print("ALTER TABLE booking_document_publication_v3 ADD COLUMN updated_at TEXT;",file=f)
        for name in ("booking_operations_audit_v3","booking_document_requirement_state_v3",
                     "booking_itinerary_items","booking_itinerary_times_v3","booking_refunds_v3",
                     "booking_cancel_request_v3","booking_travel_feedback_v3","booking_umrah_certificates_v3"):
            print(table("HOTELS",name),file=f)
        synthetic = hashlib.sha256(b"local-wallet-fixture-session").hexdigest()
        print(f"INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at) VALUES('{synthetic}',123456,'2026-01-01','2099-01-01','2026-01-01');", file=f)
        for file in ["client_booking.sql", "client_care.sql"]:
            print((ROOT/"migrations/local"/file).read_text(), file=f)
        salt = "0123456789abcdef"
        digest = hashlib.pbkdf2_hmac("sha256", b"012345", salt.encode(), 100000).hex()
        for field, recipient in [("email", "fixture@example.invalid"), ("phone", "+998000000000")]:
            print(f"""INSERT INTO iumrah_guest_booking_{field}_challenges
              (id,{field},salt,code_hash,created_at,expires_at)
              VALUES ('challenge-{field}','{recipient}','{salt}','{digest}',
              '2026-01-01T00:00:00.000Z','2099-02-01T00:00:00.000Z');""", file=f)
    with (tmp/"bookings.sql").open("a") as f:
        print(table("BOOKINGS", "booking_creation_delivery_v1"), file=f)
        print(table("BOOKINGS", "booking_events"), file=f)
        print(table("BOOKINGS", "business_offers"), file=f)
        print(table("BOOKINGS", "booking_telegram_subscriptions"), file=f)
        print(table("BOOKINGS", "booking_telegram_outbox"), file=f)
        print((ROOT/"migrations/local/client_telegram.sql").read_text(), file=f)


def verify_handoff(state, secret, bid, token, link):
    # Verify across runtimes using the deployed WebCrypto encoding, independent of Rust.
    for dbfile in state.rglob("*.sqlite"):
        with sqlite3.connect(dbfile.as_uri()+"?mode=ro",uri=True) as db:
            if not db.execute("SELECT 1 FROM sqlite_schema WHERE name='telegram_mini_pending'").fetchone():
                continue
            intent=db.execute("SELECT channel,contact_done,push_done,device_token FROM booking_creation_delivery_v1 WHERE booking_id=?",(bid,)).fetchall()
            assert intent==[("email",0,1,None)],"Missing or duplicated durable booking intent"
            row=db.execute("SELECT ciphertext,iv FROM telegram_mini_pending WHERE booking_id=? AND token_hash=?",
                           (bid,hashlib.sha256(link.encode()).hexdigest())).fetchone()
            assert row
            subprocess.run(["node","-e", """
            const {createHmac,createHash,webcrypto}=require('node:crypto');
            const [secret,ct,iv,token]=JSON.parse(require('node:fs').readFileSync(0,'utf8'));
            (async()=>{
              const seed=createHmac('sha256',secret).update('iumrah:v25:telegram:mini-credentials').digest('hex');
              const key=await webcrypto.subtle.importKey('raw',createHash('sha256').update(seed).digest(),'AES-GCM',false,['decrypt']);
              const raw=await webcrypto.subtle.decrypt({name:'AES-GCM',iv:Buffer.from(iv,'base64url')},key,Buffer.from(ct,'base64url'));
              if(new TextDecoder().decode(raw)!=='b:'+token) process.exit(1);
            })().catch(()=>process.exit(1));
            """],input=json.dumps([secret,*row,token]),text=True,check=True,timeout=15)
            return
    raise AssertionError("Missing local Telegram storage")


def exercise(base,check_telegram_format,secret):
    def req(path, status, body=None, token=None, method=None, owner=None, hook=None):
        headers = {"Content-Type": "application/json"}
        if hook:
            headers["x-telegram-bot-api-secret-token"] = hook
        if token:
            headers["x-booking-token"] = token
        if owner:
            headers["x-package-owner"] = owner
        data = encoded(body).encode() if body is not None else None
        request = Request(base + path, data=data, headers=headers, method=method)
        with open_local(request, timeout=60) as res:
            obj = json.load(res)
            assert res.status == status, (path, res.status, status, obj.get("error"))
            assert res.headers["cache-control"] == "no-store"
            return obj

    health = req("/api/package/health", 200)
    assert health["roomCategoriesReady"] and health["quoteSealingMode"] == "dedicated"
    assert health["bookingRoomColumnsReady"] and health["hotelsDbConfigured"]
    assert "TAS" in encoded(req("/api/airports?q=TAS", 200)["airports"])
    analytics = "/api/catalog/hotels/intelligence/events"
    event = {"id": str(uuid.uuid4()), "name": "app_open", "screen": "home", "elementId": "",
             "occurredAt": datetime.datetime.now(datetime.timezone.utc).isoformat()}
    data = {"events": [event], "visitorId": str(uuid.uuid4()), "sessionId": str(uuid.uuid4()),
            "appVersion": "1.0", "platform": "ios"}
    req(analytics, 202, data)
    req(analytics, 202, data)
    req(analytics, 400, {**data, "events": [{**event, "name": "user entered text"}]})
    prefix = "/api/package/booking-contact/"
    req(prefix+"sms/start", 400, {"phone": "+123"})
    req(prefix+"email/start", 400, {"email": "a@"})
    req(prefix+"email/start", 503, {"email": "fixture@example.invalid"})
    req(prefix+"sms/start", 503, {"phone": "+998000000000"})
    req(prefix+"email/confirm", 400, {"challengeID": "challenge-email", "code": "654321"})
    contacts = {}
    for channel, field in [("email", "email"), ("sms", "phone")]:
        args = {"challengeID": "challenge-"+field, "code": "012345"}
        contacts[channel] = req(prefix+channel+"/confirm", 200, args)
        assert re.fullmatch("[0-9a-f]{64}", contacts[channel]["verificationToken"])
        req(prefix+channel+"/confirm", 400, args)

    raw = {"tier":"economy","tripType":"oneWay","includeMadinah":False,
           "travelers":{"adults":2,"children":0,"infants":0,"rooms":1},
           "flight":{"providerItineraryId":"curated:published-fixture",
                     "legs":[{"origin":"TAS","destination":"JED","departureDate":"2099-01-01"}]},
           "hotels":{"makkah":{"hotelId":"fixture-hotel","nights":5}}}
    estimate = {"flights":[{**raw["flight"]["legs"][0], "identity":"curated:published-fixture","cabin":"economy"}],
                "adults":2,"roomCount":1,"rooms":[],"includeMadinah":False,"start":"2099-01-01",
                "end":"2099-01-06","haramain":{"enabled":False,"ticketCount":0}}
    price = req("/api/package/estimate",200,estimate)["estimate"]
    assert price["totalPackagePrice"] > 0 and not price["bookingAllowed"] and "quoteProof" not in price
    req("/api/package/estimate",400,{**estimate,"flights":[]})
    q = req("/api/package/quote", 200, raw)["quote"]
    snap = crypt("open", q["quoteProof"])["snapshot"]
    draft = booking(snap)
    draft["input"].update(originCode="TAS", arrivalAirportCode="JED", startDate="2099-01-01",
                          endDate="2099-01-06", **{"from":"Tashkent"})
    draft["selection"]["flightId"] = "curated:published-fixture"
    draft["route"]["returnOrigin"] = "JED"
    draft["generatorTrace"]["makkahHotel"] = {"hotelId":"fixture-hotel","hotelName":"Fixture","city":"Makkah"}
    draft.update(stay=q["stayPlan"], stayPolicy="balanced", flight="Synthetic",
                 customization={}, includedServices=["flight","makkahHotel"],
                 hotelNames={"makkah":"Fixture","madinah":""},
                 pilgrimProfile={"firstName":"Synthetic","lastName":"Guest","phone":"+998000000001"})
    proof = contacts["email"]["verificationToken"]
    intent = {"requestID":str(uuid.uuid4()),"event":"booking_created","contactChannel":"email",
              "contact":"fixture@example.invalid","verificationToken":proof,"locale":"ru"}
    body = {"booking":draft, "lang":"ru","quoteProof":q["quoteProof"],"notificationIntent":intent}
    owner = hashlib.sha256(uuid.uuid4().bytes).hexdigest()
    saved = {k:body[k] for k in ["lang","quoteProof","booking"]}
    root = "/api/offers/saved"
    req(root,403,saved)
    receipt = req(root,200,saved,owner=owner)
    assert receipt["revision"] == 1 and "pilgrimProfile" not in receipt["package"]
    item = root+"/"+receipt["packageID"]
    req(item,404,owner="a"*64)
    assert req(item,200,owner=owner)["revision"] == 1
    req(item,200,{**saved,"revision":1},owner=owner,method="PATCH")
    assert req(item,200,owner=owner)["revision"] == 2
    msg = {"body":"Fixture message","revision":2,"requestID":str(uuid.uuid4())}
    for _ in range(2):
        req(item+"/thread",200,msg,owner=owner)
    assert len(req(item+"/thread",200,owner=owner)["messages"]) == 1
    path = "/api/bookings"
    req(path, 400, {**body,"quoteProof":""})
    req(path, 409, {**body,"notificationIntent":{**intent,"contact":"other@example.invalid"}})
    for keys, value in [(("totalUsd",),1), (("input","endDate"),"2000-01-01"),
                        (("stay","makkahCheckIn"),"2098-01-01"), (("generatorTrace","accessToken"),"bad"), (("generatorTrace","nuiteeRooms"),[{"id":"fake"}])]:
        invalid = copy.deepcopy(body)
        node = invalid["booking"]
        for k in keys[:-1]:
            node = node[k]
        node[keys[-1]] = value
        req(path,409,invalid)
    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        results = list(pool.map(lambda _: req(path,200,body), range(2)))
    first, second = results
    bid, token = first["booking"]["id"], first["accessToken"]
    assert re.fullmatch(r"IUM-\d{4}-[A-Z2-9]{7}", bid)
    assert second["booking"]["id"] == bid and second["accessToken"] == token
    assert proof not in encoded(first) and q["quoteProof"] not in encoded(first)
    assert first["booking"]["status"] == "AVAILABILITY_CHECK"
    assert "phone" not in first["booking"]["pilgrimProfile"]
    retry = {**body, "booking": dict(reversed(list(draft.items())))}
    assert req(path,200,retry)["accessToken"] == token
    req(path,409,{**body,"notificationIntent":{**intent,"requestID":str(uuid.uuid4())}})
    req(path,409,{**body,"booking":{**draft,"flight":"changed"}})
    req(path+"/"+bid,403)
    assert req(path+"/"+bid,200,token=token)["booking"]["id"] == bid
    refund="/api/catalog/hotels/client/bookings/"+bid+"/refund-preview"
    req(refund,403)
    estimate=req(refund,200,token=token)
    assert estimate["available"] and estimate["manualReview"] and estimate["estimateCents"] is None
    assert estimate["paidCents"]==estimate["refundedCents"]==0
    assert [x["code"] for x in estimate["items"]]==[x["code"] for x in q["tripSummary"]["components"]]
    assert "supplierCostUsd" not in encoded(estimate)
    for media in ["payment-qr","document-unknown","receipt-unknown"]:
        req("/api/catalog/hotels/client/trips/"+bid+"/media/"+media,403,token=token)
    link = {"revision":2, "bookingID":bid}
    req(item+"/booking",403,link,owner=owner)
    req(item+"/booking",200,link,token,owner=owner)
    if check_telegram_format is not None:
        tg = "/api/telegram/link"
        req(tg+"?bookingId="+bid,401)
        assert req(tg+"?bookingId="+bid,200,token=token)["linked"] is False
        req(tg,401,{"bookingId":bid},"x"*48)
        first=req(tg,200,{"bookingId":bid,"language":"uz-Cyrl"},token)
        assert re.fullmatch("[a-f0-9]{64}",first["startParameter"])
        assert first["linkUrl"]=="https://t.me/TestIumrahBot?start="+first["startParameter"]
        assert token not in json.dumps(first)
        check_telegram_format(bid, token, first["startParameter"])
        second=req(tg,200,{"bookingId":bid,"language":"uz_cyrl"},token)
        assert second["startParameter"]!=first["startParameter"]
        check_telegram_format(bid, token, second["startParameter"])
        hook=hmac.new(secret.encode(),b"iumrah:v25:telegram:webhook",hashlib.sha256).hexdigest()
        def update(uid,text,key=hook,status=200,kind="private",bot=False):
            payload={"message":{"message_id":8,"text":text,
                     "from":{"id":uid,"is_bot":bot,"username":"local"+str(uid)},
                     "chat":{"id":uid,"type":kind}}}
            return req("/api/telegram/webhook",status,payload,hook=key)
        cmd="/start "+second["startParameter"]
        update(17,cmd,"invalid",401)
        update(17,cmd,kind="group")
        update(17,cmd,bot=True)
        update(17,"/start "+first["startParameter"])
        assert not req(tg+"?bookingId="+bid,200,token=token)["connected"]
        # Two chats try to consume the same link. Only one subscription wins.
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            claims=list(pool.map(lambda uid: update(uid,cmd),[193,194]))
        assert all(r["ok"] for r in claims)
        check=req(tg+"?bookingId="+bid,200,token=token)
        assert check["linked"] and check["connected"] and check["miniAppReady"]
        assert check["username"] in ("local193","local194")
        winner=int(check["username"][5:])
        from urllib.parse import urlencode
        def sign_mini(uid,offset=0):
            fields={"auth_date":str(int(datetime.datetime.now(datetime.timezone.utc).timestamp())+offset),
                    "user":json.dumps({"id":uid,"first_name":"Test"},separators=(",",":"))}
            key=hmac.new(b"WebAppData",b"local-test-only",hashlib.sha256).digest()
            raw="\n".join(k+"="+v for k,v in sorted(fields.items()))
            fields["hash"]=hmac.new(key,raw.encode(),hashlib.sha256).hexdigest()
            return urlencode(fields)
        mini="/telegram/mini/"
        proof_mini=sign_mini(winner)
        unlinked=sign_mini(195)
        req(mini+"bootstrap",401,{"initData":sign_mini(winner,-4600)})
        req(mini+"bootstrap",401,{"initData":proof_mini+"&user=other"})
        req(mini+"snapshot",404,{"initData":unlinked,"bookingId":bid})
        assert req(mini+"bootstrap",200,{"initData":unlinked})["emptyReason"]=="BOOKING_NOT_LINKED"
        assert req(mini+"care/bot",200,{"initData":proof_mini})["url"]=="https://t.me/TestIumrahBot"
        req(mini+"care/attachment",400,{"initData":proof_mini,"bookingId":bid,"path":"/api/admin"})
        req(mini+"trip-action",400,{"initData":proof_mini,"bookingId":bid,"action":"passport","position":0})
        req(mini+"document",400,{"initData":proof_mini,"bookingId":bid,"documentId":"../forbidden"})
        req(mini+"action",400,{"initData":proof_mini,"bookingId":bid,"action":"change-status"})
        assert req(mini+"bootstrap",200,{"initData":proof_mini})["locale"]=="uz_cyrl"
        update(195,cmd)
        assert req(tg+"?bookingId="+bid,200,token=token)["username"]==check["username"]
        update(winner,"/status")
        update(winner,"/manager")
        update(winner,"/manager")
        update(winner,"/stop")
        update(195,cmd)
        check=req(tg+"?bookingId="+bid,200,token=token)
        assert not check["connected"] and not check["linked"] and not check["miniAppReady"]
        req(mini+"snapshot",404,{"initData":proof_mini,"bookingId":bid})
        print("Telegram handoff, webhook authentication, single winner, replay and disconnect passed.")
    commit = "/api/package/quote/commit/"+bid
    assert req(commit,200,{"quoteProof":q["quoteProof"]},token)["quoteId"] == q["quoteId"]
    url = "/api/package/booking/"+bid+"/verified-"
    req(url+"email",401,{"verificationToken":proof})
    for field, channel in [("email","email"),("phone","sms")]:
        attach = {"verificationToken": contacts[channel]["verificationToken"], "locale":"ru"}
        for _ in range(2):
            assert req(url+field,200,attach,token)[field] == contacts[channel][field]
    req(url+"phone",400,{"verificationToken":proof},token)
    req(url+"email",405,token=token)
    print("iOS guest checks passed: channels, quote, tampering, concurrent booking, replay, owner read, commit, contact binding.")


def wallet_config(tmp):
    # Ephemeral local certificates exercise the file format only. Never use Apple credentials.
    def run(*args):
        subprocess.run(["openssl", *args], cwd=tmp, stdout=subprocess.DEVNULL,
                       stderr=subprocess.DEVNULL, check=True, timeout=30)
    run("req","-x509","-nodes","-newkey","rsa:2048","-subj","/CN=Local test CA",
        "-keyout","ca.key","-out","ca.crt","-days","1")
    run("req","-new","-nodes","-newkey","rsa:2048","-subj","/CN=Local pass",
        "-keyout","leaf.key","-out","leaf.csr")
    run("x509","-req","-in","leaf.csr","-CA","ca.crt","-CAkey","ca.key","-CAcreateserial",
        "-out","leaf.crt","-days","1")
    run("pkcs8","-topk8","-nocrypt","-in","leaf.key","-out","signing.pem")
    return {"WALLET_CERT_PEM":(tmp/"leaf.crt").read_text(),"WALLET_WWDR_CERT_PEM":(tmp/"ca.crt").read_text(),
            "WALLET_KEY_PEM":(tmp/"signing.pem").read_text(),"WALLET_PASS_TYPE_ID":"pass.local.example",
            "WALLET_TEAM_ID":"LOCALTEST1"}


def wallet_checks(base,tmp):
    url = base+"/api/package/client/account/wallet-pass"
    with open_local(Request(url),timeout=15) as r:
        assert r.status==401
    with open_local(Request(url,headers={"Authorization":"Bearer local-wallet-fixture-session"}),timeout=30) as r:
        assert r.status==200 and r.headers["content-type"]=="application/vnd.apple.pkpass", r.status
        payload = r.read()
    with zipfile.ZipFile(io.BytesIO(payload)) as z:
        assert z.testzip() is None
        for file in ["manifest.json","signature"]:
            (tmp/file).write_bytes(z.read(file))
        manifest = json.loads(z.read("manifest.json"))
        assert set(manifest)==set(z.namelist())-{"manifest.json","signature"}
        for name,digest in manifest.items():
            assert hashlib.sha1(z.read(name)).hexdigest()==digest
        assert json.loads(z.read("pass.json"))["passTypeIdentifier"] == "pass.local.example"
    subprocess.run(["openssl","cms","-verify","-binary","-inform","DER","-in","signature",
                    "-content","manifest.json","-CAfile","ca.crt","-purpose","any","-out","verified"],
                   cwd=tmp,check=True,timeout=15)
    assert (tmp/"verified").read_bytes()==(tmp/"manifest.json").read_bytes()
    print("Wallet fixture: authenticated .pkpass, all asset digests and CMS signature verified locally.")



def main():
    with tempfile.TemporaryDirectory(prefix="kepler-ios-test-") as directory:
        tmp = Path(directory)
        env = local_env(tmp)
        seed(tmp)
        cfg = json.loads((ROOT/"wrangler.json").read_text())
        cfg.pop("build")
        cfg["name"] = "kepler-ios-local"
        cfg["vars"] = {f"KEPLER_{k}_FIXTURE_MODE":"local-fixtures-v1"
                       for k in ("IOS","HOTEL","FLIGHT","IDENTITY")}
        cfg["vars"]["PACKAGE_QUOTE_SEAL_KEY"] = KEY
        cfg["vars"]["IUMRAH_SESSION_SECRET"]=uuid.uuid4().hex
        cfg["vars"]["IUMRAH_TELEGRAM_BOT_TOKEN"]="local-test-only"
        cfg["vars"].update(wallet_config(tmp))
        cfg["d1_databases"] = [{"binding": name.upper()+"_DB","database_name":"ios-"+name,
                                "database_id":str(uuid.uuid4())} for name in ["hotels","bookings"]]
        config = ROOT / (".kepler-ios-"+uuid.uuid4().hex+".generated.json")
        state = tmp/"state"
        config.write_text(json.dumps(cfg))
        try:
            for name in ["hotels","bookings"]:
                subprocess.run(["wrangler","d1","execute","ios-"+name,"--local","--persist-to",str(state),
                                "--config",str(config),"--file",str(tmp/(name+".sql"))],
                               cwd=ROOT,env=env,check=True,timeout=120)
            with local_worker(ROOT,config,state,env,free_port(),tmp/"worker.log") as base:
                exercise(base,lambda *args: verify_handoff(state,cfg['vars']['IUMRAH_SESSION_SECRET'],*args),cfg['vars']['IUMRAH_SESSION_SECRET'])
                wallet_checks(base,tmp)
            for dbfile in state.rglob("*.sqlite"):
                with sqlite3.connect(dbfile.as_uri()+"?mode=ro",uri=True) as db:
                    if not db.execute("SELECT 1 FROM sqlite_schema WHERE name='telegram_mini_pending'").fetchone():
                        continue
                    assert db.execute("SELECT COUNT(*) FROM telegram_mini_pending").fetchone()==(0,)
                    assert db.execute("SELECT COUNT(*) FROM telegram_mini_credentials").fetchone()==(0,)
                    assert db.execute("SELECT COUNT(*) FROM telegram_care_messages").fetchone()==(1,)
                    assert db.execute("SELECT attempts,delivered_at IS NOT NULL FROM booking_telegram_outbox").fetchall()==[(1,1)]
                    break
            else:
                raise AssertionError("Missing Telegram tables")
        finally:
            config.unlink(missing_ok=True)


if __name__ == "__main__":
    main()
