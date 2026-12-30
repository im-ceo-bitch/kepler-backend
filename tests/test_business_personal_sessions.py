"""Exercise exact Rust SQL against the existing Business D1 SQLite schema."""
import os
import re
import sqlite3
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = Path(os.environ.get("BUSINESS_SCHEMA_DIR", ROOT / "migrations"))
SOURCE = (ROOT / "src/native_business_release.rs").read_text()

def sql(name):
    return re.search(r'pub const ' + name + r':&str="([^"]+)";', SOURCE).group(1)

class Sessions(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(":memory:")
        self.db.row_factory = sqlite3.Row
        self.db.executescript((SCHEMA / "business_identity.sql").read_text())
        views = (SCHEMA / "business10.sql").read_text()
        self.db.executescript(views[views.index("CREATE VIEW IF NOT EXISTS kb_native_session"):views.index("CREATE VIEW IF NOT EXISTS kb_native_actor")])
        for pid in (1, 2):
            self.db.execute("INSERT INTO pilgrims(id,display_name,email) VALUES(?,?,?)",(pid,"Test",f"p{pid}@example.com"))
            self.db.execute("INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,activated_at,password_updated_at) VALUES(?,?,?,?,?)",(pid,"salt","hash","2026-01-01","2026-01-01"))
            cols = [r[1] for r in self.db.execute("PRAGMA table_info(iumrah_client_account_emails)")]
            data = {"pilgrim_id":pid,"email_normalized":f"p{pid}@example.com","email_display":f"p{pid}@example.com","verified_at":"2026-01-01","updated_at":"2026-01-01","created_at":"2026-01-01"}
            data = {k:v for k,v in data.items() if k in cols}
            self.db.execute(f"INSERT INTO iumrah_client_account_emails({','.join(data)}) VALUES({','.join('?' for _ in data)})",tuple(data.values()))
        self.add(1,"main",1)
        self.add(1,"secondary",0)
        self.add(1,"third",0)
        self.add(2,"other-account",1)
        self.add(1,"expired",0,expiry="2000-01-01T00:00:00Z")
        self.add(1,"revoked-device",0)
        self.db.execute("UPDATE iumrah_client_devices SET revoked_at='2020-01-01' WHERE id='d-revoked-device'")
        self.db.commit()

    def add(self,pid,name,primary,expiry="2099-01-01T00:00:00Z"):
        now="2026-01-01T00:00:00Z"
        self.db.execute("INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at) VALUES(?,?,?,?,?)",(name,pid,now,expiry,now))
        self.db.execute("INSERT INTO iumrah_client_devices(id,pilgrim_id,installation_id,secret_hash,is_primary,created_at,first_seen_at,last_seen_at) VALUES(?,?,?,?,?,?,?,?)",("d-"+name,pid,"i-"+name,"proof",primary,now,now,now))
        self.db.execute("INSERT INTO iumrah_client_session_bindings(session_id,token_hash,pilgrim_id,device_id,created_at,last_seen_at) VALUES(?,?,?,?,?,?)",("session-"+name,name,pid,"d-"+name,now,now))

    def query(self,name,actor="main",target=None,proof=None):
        args=(actor,proof or f"i-{actor}:proof")
        if target is not None: args+=(target,)
        return self.db.execute(sql(name),args).fetchall()

    def test_list_scopes_account_and_hides_secrets(self):
        rows=self.query("PERSONAL_LIST")
        self.assertEqual({r["id"] for r in rows},{"session-main","session-secondary","session-third"})
        self.assertEqual(rows[0]["isCurrent"],1)
        self.assertNotIn("token_hash",rows[0].keys())
        self.assertNotIn("secret_hash",rows[0].keys())
        self.assertFalse(self.query("PERSONAL_LIST",proof="bad"))
        self.assertEqual(self.query("PERSONAL_CURRENT")[0]["id"],"session-main")

    def test_primary_only_and_no_cross_account(self):
        self.assertFalse(self.query("PERSONAL_REVOKE","secondary","session-main"))
        self.assertFalse(self.query("PERSONAL_REVOKE","main","session-other-account"))
        self.assertFalse(self.query("PERSONAL_REVOKE","main","session-main"))
        self.assertTrue(self.query("PERSONAL_REVOKE","main","session-secondary"))
        self.assertFalse(self.query("PERSONAL_CURRENT","secondary"))
        self.assertTrue(self.query("PERSONAL_CURRENT","main"))
        self.assertTrue(self.query("PERSONAL_CURRENT","other-account"))

    def test_bulk_and_revocation_race(self):
        self.query("PERSONAL_REVOKE","main","")
        self.assertEqual([r["id"] for r in self.query("PERSONAL_LIST")],["session-main"])
        self.assertTrue(self.query("PERSONAL_CURRENT","other-account"))
        self.assertFalse(self.query("PERSONAL_REVOKE","third","session-main"))

    def test_touch_does_not_extend_expiry(self):
        old=self.query("PERSONAL_CURRENT")[0]["expiresAt"]
        self.query("PERSONAL_TOUCH",proof="wrong")
        self.assertEqual(self.db.execute("SELECT last_used_at FROM iumrah_account_sessions WHERE token_hash='main'").fetchone()[0],"2026-01-01T00:00:00Z")
        self.query("PERSONAL_TOUCH")
        self.assertEqual(self.query("PERSONAL_CURRENT")[0]["expiresAt"],old)
        self.assertNotEqual(self.db.execute("SELECT last_used_at FROM iumrah_account_sessions WHERE token_hash='main'").fetchone()[0],"2026-01-01T00:00:00Z")

    def test_business_profile_requires_bound_verified_active_identity(self):
        self.db.execute("UPDATE pilgrims SET email='old@example.com' WHERE id=1")
        profile=self.query("PERSONAL_PROFILE")[0]
        self.assertEqual(profile["email"],"p1@example.com")
        self.assertEqual(profile["id"],1)
        self.assertEqual(profile["expires_at"],self.query("PERSONAL_CURRENT")[0]["expiresAt"])
        self.assertFalse(self.query("PERSONAL_PROFILE",proof="i-secondary:proof"))
        self.assertFalse(self.query("PERSONAL_PROFILE","expired"))
        self.assertFalse(self.query("PERSONAL_PROFILE","revoked-device"))
        self.query("PERSONAL_REVOKE","main","session-secondary")
        self.assertFalse(self.query("PERSONAL_PROFILE","secondary"))
        self.db.execute("DELETE FROM iumrah_client_account_emails WHERE pilgrim_id=1")
        self.assertFalse(self.query("PERSONAL_PROFILE"))
        self.assertEqual(self.query("PERSONAL_PROFILE","other-account")[0]["id"],2)

    def test_concurrent_touches_write_only_once(self):
        self.db.execute("UPDATE iumrah_account_sessions SET last_used_at=datetime('now','-2 minutes') WHERE token_hash='main'")
        for name in ("PERSONAL_CURRENT","PERSONAL_PROFILE"):
            self.assertEqual(self.query(name)[0]["touch_due"],1)
        count=self.db.total_changes
        self.query("PERSONAL_TOUCH")
        self.query("PERSONAL_TOUCH")
        self.assertEqual(self.db.total_changes-count,1)
        for name in ("PERSONAL_CURRENT","PERSONAL_PROFILE"):
            self.assertEqual(self.query(name)[0]["touch_due"],0)
        self.db.execute("UPDATE iumrah_account_sessions SET last_used_at=datetime('now','-2 minutes') WHERE token_hash='main'")
        self.assertEqual(self.query("PERSONAL_PROFILE")[0]["touch_due"],1)

    def test_primary_role_is_checked_again_on_mutation(self):
        self.assertEqual(self.query("PERSONAL_CURRENT")[0]["primary_device"],1)
        self.db.execute("UPDATE iumrah_client_devices SET is_primary=0 WHERE id='d-main'")
        self.assertFalse(self.query("PERSONAL_REVOKE","main","session-secondary"))
        self.assertFalse(self.query("PERSONAL_REVOKE","main",""))
        self.assertTrue(self.query("PERSONAL_PROFILE","secondary"))

    def test_locked_actor_cannot_read_or_mutate(self):
        self.db.execute("UPDATE iumrah_accounts SET locked_until='2099-01-01' WHERE pilgrim_id=1")
        self.assertEqual(self.query("PERSONAL_PREFLIGHT")[0]["locked"],1)
        self.assertFalse(self.query("PERSONAL_PREFLIGHT",proof="wrong"))
        self.assertFalse(self.query("PERSONAL_PREFLIGHT","expired"))
        self.assertFalse(self.query("PERSONAL_PREFLIGHT","revoked-device"))
        self.assertFalse(self.query("PERSONAL_PROFILE"))
        self.assertFalse(self.query("PERSONAL_CURRENT"))
        self.assertFalse(self.query("PERSONAL_REVOKE","main","session-secondary"))
        self.db.execute("UPDATE iumrah_accounts SET locked_until='2000-01-01' WHERE pilgrim_id=1")
        self.assertTrue(self.query("PERSONAL_PROFILE"))
        self.assertTrue(self.query("PERSONAL_PROFILE","secondary"))

if __name__ == "__main__":
    unittest.main()
