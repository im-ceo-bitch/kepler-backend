"""Run staff API on disposable D1 only. No client profile and no external auth."""
import base64
import hashlib
import hmac
import json
import secrets
import subprocess
import tempfile
import time
import uuid
from pathlib import Path
from urllib.request import Request

from local_runtime import free_port, local_env, local_worker, open_local
from smoke_client_runtime import ROOT, schema


def session(key, version=2, lifetime=60, role="superadmin"):
    def encode(b):
        return base64.urlsafe_b64encode(b).rstrip(b"=")
    claims = {"v": 1, "credentialVersion": version, "role": role, "sub": "local",
              "displayName": "Local", "exp": int(time.time())+lifetime}
    body = encode(json.dumps(claims).encode())
    sig = encode(hmac.digest(key.encode(), body, hashlib.sha256))
    return "iumrah_staff_session=" + (body+b"."+sig).decode()


def main():
    with tempfile.TemporaryDirectory() as d:
        tmp = Path(d)
        state = tmp/"state"
        env = local_env(tmp)
        key = secrets.token_hex(32)
        config = ROOT/(".admin-"+uuid.uuid4().hex+".generated.json")
        cfg = json.loads((ROOT/"wrangler.json").read_text())
        cfg.pop("build")
        cfg["name"] = "kepler-admin-local"
        cfg["vars"] = {"KEPLER_PACKAGE_ADMIN_MODE": "rust-v1",
                       "KEPLER_PACKAGE_ADMIN_HOST": "127.0.0.1", "IUMRAH_SESSION_SECRET": key}
        names = ["HOTELS", "BOOKINGS"]
        cfg["d1_databases"] = [{"binding": n+"_DB", "database_name": "adm-"+n.lower(),
                                "database_id": str(uuid.uuid4())} for n in names]
        config.write_text(json.dumps(cfg))
        try:
            for name in names:
                sql = schema(name)
                if name == "BOOKINGS":
                    sql += "\nINSERT INTO staff_recovery_state(id,credential_version) VALUES(1,2);"
                f = tmp/(name+".sql")
                f.write_text(sql)
                subprocess.run(["wrangler", "d1", "execute", "adm-"+name.lower(), "--local",
                                "--config", str(config), "--persist-to", str(state), "--file", str(f)],
                               cwd=ROOT, env=env, check=True, stdout=subprocess.DEVNULL, timeout=120)
            with local_worker(ROOT, config, state, env, free_port(), tmp/"admin.log", admin=True) as url:
                def check(path, status, token="", verb="GET", origin=None, payload=None):
                    headers = {"Cookie": token, "Content-Type": "application/json"}
                    if origin:
                        headers["Origin"] = origin
                    req = Request(url+path, data=json.dumps(payload or {}).encode() if verb == "POST" else None,
                                  method=verb, headers=headers)
                    with open_local(req, 30) as resp:
                        data = json.load(resp)
                        assert resp.status == status, (verb, path, status, resp.status, data.get("error"))
                        return data
                flights = "/api/admin/package/flights/curated"
                owner = session(key, lifetime=600)
                for cookie in ["", session(key, version=1), session(key, lifetime=-1),
                               session(key, role="guest"), session(secrets.token_hex(32))]:
                    check(flights, 401, cookie)
                check(flights, 403, owner, "POST", "https://untrusted.invalid")
                assert check(flights, 200, owner)["offers"] == []
                check(flights, 400, owner, "POST")
                check("/api/admin/package/flights/curation-search", 503, owner, "POST")
                leg = {"origin": "TAS", "destination": "JED", "airline_code": "HY",
                       "flight_number": "HY 335", "stops": 0, "duration_minutes": 300,
                       "departure_at": "2099-03-01T05:00:00Z", "arrival_at": "2099-03-01T10:00:00Z"}
                offer = {"travelerCount": 2, "published": True, "priority": 1,
                         "itinerary": {"id": "synthetic", "observed_at": "2099-01-01T00:00:00Z",
                                       "price": {"amount": 500, "currency": "USD", "status": "verified"},
                                       "legs": [leg]}}
                key1 = check(flights, 200, owner, "POST", payload=offer)["offer"]["id"]
                offer["itinerary"]["id"] = "new-provider-reference"
                offer["itinerary"]["price"]["amount"] = 520
                assert check(flights, 200, owner, "POST", payload=offer)["offer"]["id"] == key1
                published = check(flights, 200, owner)["offers"]
                assert len(published) == 1 and published[0]["id"] == key1
                assert check(flights+"/"+key1, 200, owner, "DELETE")["deletedID"] == key1
                assert not check(flights, 200, owner)["offers"]
                check("/api/admin/package/care-requests", 200, owner)
                check("/api/admin/package/booking/IUM-2099-ABCDEFG", 404, owner, "DELETE")
                for path in ["/api/bookings", "/api/package/health", "/api/auth/staff/login",
                             "/api/business/v1/auth/session", "/api/admin/hotels/import-jobs"]:
                    check(path, 404, owner)
                print("Staff separation, signed session expiry and rotation, origin, flight list, Care and booking checks passed.")
        finally:
            config.unlink(missing_ok=True)


if __name__ == "__main__":
    main()
