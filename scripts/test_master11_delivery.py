"""Run the Worker SQL against released tables, including outbox races and revocation."""
import json
import unittest
from uuid import uuid4
import test_master04_delivery as delivery

SQL = delivery.SQL
MIGRATIONS = delivery.ROOT / "migrations"


class Messenger(unittest.TestCase):
    def setUp(self):
        self.f = f = delivery.Delivery()
        f.setUp()
        self.addCleanup(f.doCleanups)
        self.db = db = f.db
        path = MIGRATIONS / "business23_channels.sql"
        for _ in range(2):
            db.executescript(path.read_text())
        # Pre-existing messages must not be replayed on deployment.
        self.assertEqual([], self.due())
        db.execute("DELETE FROM kb_connect_delivery WHERE channel='whatsapp'")
        db.execute(delivery.CONNECT['ENQUEUE'], (*f.base, "whatsapp", "wa"))
        db.execute("""INSERT INTO kb_trip_proof(challenge,org,sale,invite,slot,traveler_version,access_hash,access_until)
          VALUES(?,'agency','test','one',1,2,?,unixepoch()+1200)""", ('a'*64, 'b'*64))
        self.token = "t"*64
        self.binding = str(uuid4())

    def due(self):
        return [dict(row) for row in self.db.execute(SQL['messenger_due'], (json.dumps(["agency"]),))]

    def link(self, key='b'*64):
        return self.db.execute(SQL["link"], (key, self.token, self.binding, "trip_bot", "agency")).fetchone()

    def pair(self):
        return self.db.execute(SQL["pair"], (self.token, self.binding, "encrypted", "trip_bot")).fetchone()

    def claim(self, row):
        sql = "wa_claim" if row['channel']=='whatsapp' and row['topic']=='invite' else "messenger_claim"
        return self.db.execute(SQL[sql], self.f.guard(row)).fetchone()

    def summary(self):
        return [dict(r) for r in self.db.execute(SQL['summary'], ("agency", "test", "one"))]

    def retry(self, channel, attempt, topic="invite"):
        return self.db.execute(SQL['retry'], (*self.f.base, channel, topic, attempt, str(uuid4()))).fetchone()

    def test_non_replayable_otp_link(self):
        self.assertIsNone(self.link("invalid"))
        self.assertTrue(self.link())
        self.assertTrue(self.pair())
        self.assertIsNone(self.pair())
        self.assertIsNone(self.link())
        self.assertEqual({r["channel"] for r in self.due()}, {"telegram","whatsapp"})
        row = next(r for r in self.due() if r["channel"]=="telegram")
        self.db.execute("DELETE FROM kb_telegram_link")
        self.assertIsNone(self.claim(row))
        self.assertNotIn("telegram", [r["channel"] for r in self.summary()])

    def test_logout_before_pair(self):
        self.assertTrue(self.link())
        self.db.execute("UPDATE kb_trip_proof SET access_hash=NULL,access_until=NULL")
        self.assertFalse(self.pair())

    def test_expired_before_pair(self):
        self.assertTrue(self.link())
        self.db.execute("UPDATE kb_telegram_link SET valid_until=unixepoch()")
        self.assertFalse(self.pair())

    def test_claim_and_retry_with_live_witness(self):
        row, = self.due()
        self.assertTrue(self.claim(row))
        self.assertFalse(self.db.execute(delivery.CONNECT["CLAIM"], (*self.f.base, "whatsapp")).fetchone())
        self.f.finish(row, "accepted")
        self.assertFalse(self.retry("whatsapp", "wa"))
        self.db.execute("UPDATE kb_connect_delivery SET state='failed' WHERE channel='whatsapp'")
        self.assertFalse(self.retry("sms", "wa"))
        self.assertTrue(self.retry("whatsapp", "wa"))
        self.assertFalse(self.retry("whatsapp", "wa"))
        self.assertEqual("pending", self.due()[0]["state"])
        self.db.execute("UPDATE kb_invitation SET version=version+1")
        self.assertFalse(self.claim(row))

    def test_retry_rotates_key_and_stops_after_three(self):
        key = "id-email"
        for n in range(4):
            self.db.execute("UPDATE kb_connect_delivery SET state='failed' WHERE channel='email'")
            row = next(r for r in self.summary() if r["channel"]=="email")
            self.assertEqual((row["attempt"],row["retries"]), (key,n))
            result = self.retry("email", key)
            if n == 3:
                self.assertFalse(result)
            else:
                self.assertTrue(result)
                self.assertNotEqual(key, result[0])
                key = result[0]

    def test_document_retirement_and_tenant_boundaries(self):
        self.assertTrue(self.link())
        self.assertTrue(self.pair())
        for row in self.due():
            self.assertTrue(self.claim(row))
            if row["channel"]=="telegram":
                self.db.execute("UPDATE kb_messenger_job SET state='accepted' WHERE attempt=?", (row["attempt"],))
            else:
                self.f.finish(row)
        self.f.docs()
        self.db.execute("UPDATE kb_messenger_job SET due=unixepoch()-1 WHERE topic='document'")
        docs = self.due()
        self.assertEqual(2, len(docs))
        self.assertEqual({r['channel'] for r in self.summary() if r['topic']=='document'}, {"email","whatsapp","telegram"})
        self.assertFalse(self.db.execute(SQL['summary'], ('another','test','one')).fetchall())
        self.assertTrue(self.claim(docs[0]))
        self.assertFalse(self.claim(docs[0]))
        self.db.execute("UPDATE kb_messenger_job SET state='failed' WHERE attempt=?", (docs[0]["attempt"],))
        self.assertTrue(self.retry(docs[0]["channel"], docs[0]["attempt"],"document"))
        self.db.execute("DELETE FROM kb_journey_document")
        self.assertFalse(self.claim(docs[1]))
        self.assertFalse(self.due())
        self.assertFalse(self.db.execute("PRAGMA foreign_key_check").fetchall())

    def receipt(self, provider="p", status="delivered", org="agency"):
        self.db.execute(SQL["receipt"], (provider, status, json.dumps([org])))

    def assertWA(self, state):
        for table in ("kb_connect_delivery", "kb_messenger_job"):
            row=self.db.execute("SELECT state FROM "+table+" WHERE attempt='wa'").fetchone()
            self.assertEqual(row[0], state)

    def test_regrant_denies_old_retry(self):
        self.db.execute("UPDATE kb_connect_delivery SET state='failed' WHERE channel='whatsapp'")
        latest=lambda: next(r for r in self.summary() if r["channel"]=="whatsapp")
        self.assertTrue(latest()["retryable"])
        self.db.execute("UPDATE kb_invitation SET version=version+1")
        self.assertFalse(latest()["retryable"])
        self.assertFalse(self.retry("whatsapp","wa"))

    def test_early_webhook_and_duplicate(self):
        row,=self.due()
        self.assertTrue(self.claim(row))
        self.receipt()
        self.assertWA("sending")
        self.f.finish(row, "accepted", "p")
        self.assertWA("delivered")
        self.receipt(status="failed")
        self.assertWA("delivered")
        self.assertFalse(self.db.execute("SELECT * FROM kb_wa_receipt").fetchall())

    def test_webhook_scope_and_old_retry(self):
        row,=self.due()
        self.assertTrue(self.claim(row))
        self.f.finish(row, "accepted", "p")
        self.receipt(org="other")
        self.receipt(provider="another")
        self.assertWA("accepted")
        self.receipt(status="failed")
        self.assertWA("failed")
        self.assertTrue(self.retry("whatsapp", "wa"))
        self.assertTrue(self.claim(self.due()[0]))
        self.receipt()
        self.f.finish(row, "accepted", "new")
        self.assertWA("accepted")
        self.receipt(provider="new")
        self.assertWA("delivered")

    def test_early_webhook_document(self):
        row,=self.due()
        self.assertTrue(self.claim(row))
        self.f.finish(row)
        self.f.docs()
        self.db.execute("UPDATE kb_messenger_job SET due=unixepoch()-1 WHERE topic='document'")
        job,=self.due()
        self.assertTrue(self.claim(job))
        self.receipt()
        self.db.execute("UPDATE kb_messenger_job SET state='accepted',provider_id='p' WHERE attempt=?",(job["attempt"],))
        status=self.db.execute("SELECT state FROM kb_messenger_job WHERE attempt=?",(job["attempt"],)).fetchone()
        self.assertEqual(status[0], "delivered")

    def test_manual_rechecks_original_grant(self):
        row,=self.due()
        self.assertTrue(self.db.execute(delivery.CONNECT['CLAIM'], (*self.f.base, 'whatsapp')).fetchone())
        guard=SQL["check_manual"]+"\n"+SQL["manual_witness"]
        proof=(*self.f.guard(row),*self.f.actor)
        self.assertTrue(self.db.execute(guard,proof).fetchone())
        self.db.execute("UPDATE kb_invitation SET version=version+1")
        self.assertFalse(self.db.execute(guard,proof).fetchone())

    def test_pair_survives_logout_until_revised(self):
        self.assertTrue(self.link())
        self.assertTrue(self.pair())
        self.db.execute("UPDATE kb_trip_proof SET access_hash=NULL,access_until=NULL")
        self.assertTrue(self.db.execute("SELECT * FROM kb_telegram_link").fetchone())
        self.db.execute("UPDATE kb_active_traveler SET revision=revision+1")
        self.assertFalse(self.db.execute("SELECT * FROM kb_telegram_link").fetchone())

    def test_revocation_erases_binding(self):
        self.assertTrue(self.link())
        self.assertTrue(self.pair())
        self.db.execute("UPDATE kb_connect_invite SET revoked=unixepoch()")
        self.assertFalse(self.due())
        self.assertFalse(self.db.execute("SELECT * FROM kb_telegram_link").fetchall())


if __name__=="__main__":
    unittest.main()
