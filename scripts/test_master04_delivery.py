"""Actual Worker delivery SQL against the released D1 schema. No network access."""
import json
import re
import unittest
import uuid
from pathlib import Path

import test_master03_portal as portal

ROOT = Path(__file__).resolve().parents[1]
SQL = {file.stem: file.read_text() for file in (ROOT / "src/sale_delivery").glob("*.sql")}
CONNECT = dict(re.findall(r'const (\w+):&str="([^"]+)";', (ROOT / "src/active_sale_connect.rs").read_text()))


class Delivery(unittest.TestCase):
    def setUp(self):
        f = portal.Portal()
        f.setUp()
        self.addCleanup(f.doCleanups)
        self.db = db = f.db
        self.actor = f.employee
        ddl = ROOT / "migrations"
        release = sorted(ddl.glob("business16*.sql"))
        for migration in release or [ddl / "part04_ops.sql", ddl / "part04_delivery.sql"]:
            for _ in range(2):
                db.executescript(migration.read_text())
        for number in range(17, 23):
            db.executescript(next((ROOT/'migrations').glob(f'business{number}_*.sql')).read_text())
        f.country("TR")
        f.new()
        self.assertTrue(f.reserve())
        self.base = (*self.actor, "agency", "test", "one")
        db.execute(CONNECT["ISSUE"], (*self.base, "token-hash", "cipher"))
        for channel in ("sms", "email", "whatsapp"):
            db.execute(CONNECT["ENQUEUE"], (*self.base, channel, "id-" + channel))

    def due(self, orgs=("agency",)):
        return [dict(row) for row in self.db.execute(SQL["due"], (json.dumps(orgs),))]

    def guard(self, row):
        return (row["attempt"], str(row["revision"]), str(row["cash_paid"]), row["contact"], row["token_hash"])

    def claim(self, row):
        key = "claim_doc" if row["topic"] == "document" else "claim_invite"
        return self.db.execute(SQL[key], self.guard(row)).fetchone()

    def finish(self, row, state="accepted", provider="123"):
        self.db.execute(CONNECT["COMPLETE"], ("agency", "test", "one", row["attempt"], state, provider))

    def test_cron_after_logout_competes_with_app_once(self):
        self.assertFalse(self.due(["other"]))
        email, sms = self.due()
        self.assertEqual((email["channel"], sms["channel"]), ("email", "sms"))
        self.assertTrue(self.claim(email))
        self.assertFalse(self.claim(email))
        self.assertFalse(self.db.execute(CONNECT["CLAIM"], (*self.base, "email")).fetchone())
        self.finish(email)
        self.db.execute("UPDATE iumrah_account_sessions SET revoked_at='2026-12-24T12:00:00Z'")
        self.assertTrue(self.claim(sms))
        self.finish(sms, "unknown", "")
        self.assertFalse(self.due())
        self.db.execute("UPDATE kb_connect_job SET due=unixepoch()-1")
        self.assertEqual([row["channel"] for row in self.due()], ["email"])
        self.assertFalse(self.claim(email))

    def test_online_first_status_probe_lease_and_terminal_result(self):
        job = self.due()[0]
        self.assertTrue(self.db.execute(CONNECT["CLAIM"], (*self.base, job["channel"])).fetchone())
        self.assertTrue(self.db.execute(SQL["check_manual"], (*self.guard(job), *self.actor)).fetchone())
        self.assertFalse(self.claim(job))
        self.finish(job, "unknown", "123")
        args = (job["attempt"], "123")
        self.assertFalse(self.db.execute(SQL["probe"], args).fetchone())
        self.db.execute("UPDATE kb_connect_job SET due=unixepoch()-1")
        self.assertFalse(self.db.execute(SQL["probe"], (job["attempt"], "456")).fetchone())
        self.assertTrue(self.db.execute(SQL["probe"], args).fetchone())
        self.assertFalse(self.db.execute(SQL["probe"], args).fetchone())
        self.db.execute("UPDATE kb_connect_delivery SET state='delivered' WHERE attempt=?", (job["attempt"],))
        self.finish(job, "failed")
        row = self.db.execute("SELECT state,probes FROM kb_connect_job WHERE attempt=?", (job["attempt"],)).fetchone()
        self.assertEqual(tuple(row), ("delivered", 1))

    def test_balance_contact_and_invitation_rechecked(self):
        job = self.due()[0]
        self.db.execute("""INSERT INTO kb_fin_event(org,id,actor,kind,amount,sale,fingerprint,note)
        VALUES ('agency','paid','staff','collect',25001,'test','sample','')""")
        self.assertFalse(self.claim(job))
        new = self.due()[0]
        self.assertEqual((new["cash_paid"], new["cash_due"]), (25001, 24999))
        self.assertFalse(self.claim({**new, "token_hash": "stale"}))
        self.assertFalse(self.claim({**new, "contact": "stale"}))
        self.assertTrue(self.claim(new))
        self.assertFalse(self.db.execute(SQL["check_manual"], (*self.guard(job), *self.actor)).fetchone())

    def test_revoke_expiry_employee_regrant_and_portal_fences(self):
        for mutation in (
            "UPDATE kb_connect_invite SET revoked=unixepoch()",
            "UPDATE kb_connect_invite SET claimed=unixepoch()",
            "UPDATE kb_connect_invite SET expires=unixepoch()",
            "UPDATE kb_invitation SET revoked=unixepoch()",
            "UPDATE kb_invitation SET version=version+1",
            "UPDATE kb_org SET legal='suspended'",
            "INSERT INTO kb_sale_portal_uz(org,sale) VALUES('agency','test')",
        ):
            with self.subTest(mutation=mutation):
                self.db.execute("SAVEPOINT change")
                try:
                    row = self.due()[0]
                    self.db.execute(mutation)
                    self.assertFalse(self.due())
                    self.assertFalse(self.claim(row))
                finally:
                    self.db.execute("ROLLBACK TO change")
                    self.db.execute("RELEASE change")

    def docs(self):
        job = self.due()[0]
        self.assertTrue(self.claim(job))
        self.finish(job)
        plan = dict(groups=[dict(id="g", seats=10)], tasks=[
            dict(assigneeID="staff", memberToken="v1", status="open")])
        self.db.execute("""INSERT INTO kb_departure_ops(org,departure,revision,plan_revision,payload,editor,changed)
          VALUES('agency','D',1,1,?,'staff',unixepoch())""", (json.dumps(plan),))
        for version, kind in enumerate(("voucher", "ticket"), 1):
            self.db.execute("""INSERT INTO kb_journey_document(org,departure,sale,slot,kind,version,pages,cipher,editor)
            VALUES ('agency','D','test',1,?,?,1,?,'staff')""", (kind, version, "v2:" + "x" * 80))
        self.assertEqual(len(self.due()), 1)
        self.db.execute("UPDATE kb_connect_job SET due=unixepoch()-1 WHERE topic='document'")
        docs = [j for j in self.due() if j["topic"] == "document"]
        self.assertEqual(len(docs), 1)
        self.assertEqual(uuid.UUID(docs[0]["attempt"]).version, 4)
        return docs[0]

    def test_document_batch_single_claim_and_exact_revocation(self):
        job = self.docs()
        self.db.execute("DELETE FROM kb_journey_document WHERE kind='ticket'")
        self.assertTrue(self.claim(job))
        self.assertFalse(self.claim(job))
        entries = self.db.execute(SQL["latest"], ("agency", "test", "one")).fetchall()
        self.assertEqual([(e["channel"], e["state"]) for e in entries], [("email", "sending")])
        self.assertFalse(self.db.execute(SQL["latest"], ("other", "test", "one")).fetchall())

    def test_no_document_notice_after_withdrawal(self):
        row = self.docs()
        self.db.execute("DELETE FROM kb_journey_document")
        self.assertFalse(self.claim(row))
        self.assertFalse(self.db.execute(SQL["latest"], ("agency", "test", "one")).fetchall())

    def test_document_notices_inherit_invitation_revocation(self):
        row = self.docs()
        self.db.execute("UPDATE kb_connect_invite SET revoked=unixepoch()")
        self.assertFalse(self.claim(row))
        self.assertFalse(self.due())

if __name__ == "__main__":
    unittest.main()
