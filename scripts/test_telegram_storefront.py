"""HTTP roundtrip on local workerd and isolated fixture databases only."""
from smoke_ios_rust import (Path, ROOT, local_env, local_worker, open_local, seed,
                            json, tempfile, uuid, KEY, subprocess, free_port, Request)
import hmac, hashlib, time
from urllib.parse import urlencode


def seed_trip(tmp):
    seed(tmp)
    with (tmp/"hotels.sql").open("a") as f:
        print("""CREATE TABLE IF NOT EXISTS hotel_amenities (hotel_id TEXT, amenity TEXT, position INTEGER);
        UPDATE curated_flight_offers SET inbound_origin='JED',inbound_destination='TAS',inbound_date='2099-01-06',
        itinerary_json=json_set(itinerary_json,'$.legs[1]',json_set(json_extract(itinerary_json,'$.legs[0]'),
        '$.origin','JED','$.destination','TAS','$.departure_at','2099-01-06T10:00:00+03:00','$.arrival_at','2099-01-06T17:00:00+05:00'))
        WHERE id='published-fixture';""",file=f)


def sign(uid=109):
    raw={"auth_date":str(int(time.time())),"user":json.dumps({"id":uid,"first_name":"Fixture"})}
    k=hmac.new(b"WebAppData",b"local-test-only",hashlib.sha256).digest()
    raw["hash"]=hmac.new(k,"\n".join(f"{k}={v}" for k,v in sorted(raw.items())).encode(),hashlib.sha256).hexdigest()
    return urlencode(raw)


def check(base):
    with open_local(Request(base+"/telegram/mini"),timeout=60) as r:
        assert r.status==200 and b'<!doctype html>' in r.read()
    def api(action,body,status=200,user=109):
        payload={**body,"action":action,"initData":sign(user)}
        req=Request(base+"/telegram/mini/storefront",data=json.dumps(payload).encode(),headers={"content-type":"application/json"})
        with open_local(req,timeout=60) as r:
            x=json.load(r)
            assert r.status==status,(action,r.status,x.get("error"))
            assert not any(k in x for k in ("accessToken","quoteProof","token","bookingToken"))
            return x
    api("packages",{"origin":"BAD"},400)
    api("rooms",{"hotelId":"../../account"},400)
    api("checkout",{"draft":{"iv":"bad","ciphertext":"bad"}},400)
    api("recover",{"channel":"sms","consent":False},400)
    api("quote",{"origin":"TAS","travelers":{"adults":0}},400)
    api("hotels",{"city":"Makkah"})
    api("hotel",{"hotelId":"fixture-hotel"})
    rooms=api("rooms",{"hotelId":"fixture-hotel"})["categories"]
    assert rooms
    m={"origin":"TAS","firstCity":"JED","both":False,"selection":{"completeID":"published-fixture"},
       "travelers":{"adults":2,"children":0,"infants":0,"rooms":1},"makkah":{"hotelId":"fixture-hotel","roomId":rooms[0]["id"]},"transferVehicle":"malibu"}
    q=api("quote",m)
    assert q["quote"]["total"]>0 and q["quote"]["currency"]=="USD"
    api("checkout",{"draft":q["draft"]},409,110)
    v=api("otpConfirm",{"channel":"email","challengeID":"challenge-email","code":"012345"})
    body={"draft":q["draft"],"phone":"+998000000000","email":"fixture@example.invalid",
          "firstName":"Test","lastName":"Mini","verificationToken":v["verificationToken"],"channel":"email","consent":True}
    r=api("checkout",body)
    assert r["linked"] and r["reportSaved"] and r["bookingId"].startswith("IUM-")
    assert r==api("checkout",body)
    api("checkout",{**body,"firstName":"Changed"},409)
    print("Mini App storefront quote, checkout, replay and scope checks passed.")


def main():
    with tempfile.TemporaryDirectory(prefix="telegram-shop-") as directory:
        tmp=Path(directory)
        env=local_env(tmp)
        seed_trip(tmp)
        cfg=json.loads((ROOT/"wrangler.json").read_text())
        cfg.pop("build")
        for key in ("services","routes","triggers","r2_buckets","queues","kv_namespaces"):
            cfg.pop(key,None)
        cfg["name"]="telegram-shop-local"
        cfg["vars"]={f"KEPLER_{k}_FIXTURE_MODE":"local-fixtures-v1" for k in ("IOS","HOTEL","FLIGHT","IDENTITY","CARE")}
        secret=uuid.uuid4().hex
        cfg["vars"].update(PACKAGE_QUOTE_SEAL_KEY=KEY,IUMRAH_SESSION_SECRET=secret,IUMRAH_TELEGRAM_BOT_TOKEN="local-test-only")
        cfg["d1_databases"]=[{"binding":name.upper()+"_DB","database_name":"tg-"+name,"database_id":str(uuid.uuid4())} for name in ["bookings","hotels"]]
        conf=ROOT/(".tg-"+uuid.uuid4().hex+".generated.json")
        state=tmp/"state"
        conf.write_text(json.dumps(cfg))
        try:
            for name in ("hotels","bookings"):
                subprocess.run(["wrangler","d1","execute","tg-"+name,"--local","--persist-to",str(state),"--config",str(conf),"--file",str(tmp/(name+".sql"))],cwd=ROOT,env=env,check=True,timeout=180,stdout=subprocess.DEVNULL)
            with local_worker(ROOT,conf,state,env,free_port(),tmp/"worker.log") as base:
                check(base)
        finally:
            conf.unlink(missing_ok=True)


if __name__=="__main__":
    main()
