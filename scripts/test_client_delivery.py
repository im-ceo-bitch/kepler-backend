"""Run the actual outbox SQL against disposable schemas without any network."""
from pathlib import Path
import json
import re
import sqlite3
import unittest

ROOT = Path(__file__).resolve().parents[1]
CODE = ROOT / "src/client_delivery"
SQL = {}
for path in (CODE.with_suffix(".rs"), *CODE.glob("*.rs")):
    SQL.update(re.findall(r'const (\w+): &str =\s*r#"(.*?)"#;', path.read_text(), re.S))
NOW, PAST, FUTURE = "2026-12-30", "2026-12-29", "2026-12-31"
TOPIC = "com.iumrah.app"
TOKEN = "a"*64
EMAIL = "user@example.invalid"


class Delivery(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(":memory:")
        self.addCleanup(self.db.close)
        self.db.row_factory = sqlite3.Row
        for name in ["HOTELS", "BOOKINGS"]:
            self.db.executescript((ROOT / f"migrations/baseline/{name}_DB.sql").read_text())
        for _ in range(2):
            self.db.executescript((ROOT / "migrations/local/client_delivery.sql").read_text())
        self.db.execute("PRAGMA foreign_keys=ON")
        self.db.execute("UPDATE ios_delivery_events SET handled_at=? WHERE event_id='_started'", (PAST,))
        self.db.execute("INSERT INTO pilgrims(id) VALUES (1)")
        self.db.execute("INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id,booking_number) VALUES ('t','trip',1,1)")
        self.db.execute("""INSERT INTO bookings(id,access_token_hash,status,created_at,updated_at,lang,plan_id,
            total_cents,per_pilgrim_cents,traveler_count,rooms,origin_code,outbound_destination,return_origin,
            start_date,end_date,payload_json) VALUES ('trip','hash','AVAILABILITY_CHECK',?,?,'ru','plan',
            100,100,1,1,'TAS','JED','MED','2026-12-28','2026-12-31','{}')""",(NOW,NOW))

    def sql(self, key, *args):
        return self.db.execute(SQL[key],args)

    def test_schema(self):
        self.assertGreaterEqual(len(SQL),25)
        for key,statement in SQL.items():
            with self.subTest(query=key):
                count=max(int(i) for i in re.findall(r'\?(\d+)',statement))
                self.db.execute("EXPLAIN "+statement,[""]*count)

    def test_unauthorized_booking_and_retry(self):
        def add(proof,token):
            return self.sql("CREATION","trip",proof,"request","sms","ru",token,"production",NOW).rowcount
        self.assertEqual(add("wrong",TOKEN),0)
        self.assertEqual(add("hash",TOKEN),1)
        self.assertEqual(add("hash",None),0)
        self.assertEqual(len(self.sql("DUE",NOW,PAST).fetchall()),1)
        got=self.sql("CLAIM","trip",NOW,"A",FUTURE).fetchone()
        self.assertEqual(got["device_token"],TOKEN)
        self.assertEqual(got["push_done"],0)
        self.assertIsNone(self.sql("CLAIM","trip",NOW,"B",FUTURE).fetchone())
        self.assertEqual(self.sql("FINISH","trip","B","1","1",FUTURE).rowcount,0)
        self.assertEqual(self.sql("FINISH","trip","A","1","1",FUTURE).rowcount,1)
        self.assertIsNone(self.db.execute("SELECT device_token FROM booking_creation_delivery_v1").fetchone()[0])
        self.assertIsNone(self.sql("DUE",FUTURE,PAST).fetchone())

    def test_sms_deduplication(self):
        key=("trip","availability_check","+998000000000")
        self.assertEqual(self.sql("ENQUEUE_SMS",*key,"text","rid",NOW).rowcount,1)
        self.assertEqual(self.sql("ENQUEUE_SMS",*key,"text","rid",NOW).rowcount,0)
        self.assertTrue(self.sql("SMS_CLAIM",*key,"A",FUTURE,NOW).fetchone())
        self.assertFalse(self.sql("SMS_CLAIM",*key,"B",FUTURE,NOW).fetchone())
        self.assertEqual(self.sql("SMS_RECEIPT",*key,"B","accepted","msg",NOW).rowcount,0)
        self.assertEqual(self.sql("SMS_RECEIPT",*key,"A","accepted","msg",NOW).rowcount,1)
        self.sql("SMS_FINISH",*key,"A","accepted","msg","",NOW)
        self.assertFalse(self.sql("SMS_DUE",NOW).fetchone())
        self.db.execute("DELETE FROM booking_sms_jobs_v2")
        self.assertEqual(self.sql("ENQUEUE_SMS",*key,"text","rid",NOW).rowcount,0)

    def test_sms_expiry(self):
        self.sql("ENQUEUE_SMS","trip","cancelled","+998000000000","text","rid",NOW)
        self.db.execute("UPDATE booking_sms_jobs_v2 SET attempts=8")
        self.sql("EXPIRE_SMS",PAST,NOW)
        self.assertEqual(self.db.execute("SELECT state FROM booking_sms_jobs_v2").fetchone()[0],"expired")

    def test_email_status_and_lease(self):
        self.db.execute("INSERT INTO iumrah_booking_email_subscriptions(booking_id,email,locale,verified_at) VALUES('trip',?,'ru',?)",(EMAIL,NOW))
        self.assertTrue(self.sql("EMAIL_DUE",NOW).fetchone())
        args=(FUTURE,"trip",EMAIL,NOW,"checking","availability_check")
        self.assertTrue(self.sql("EMAIL_CLAIM","A",*args).fetchone())
        self.assertIsNone(self.sql("EMAIL_CLAIM","B",*args).fetchone())
        self.assertEqual(self.sql("EMAIL_FINISH","trip","B","","checking",NOW,"",EMAIL).rowcount,0)
        self.sql("EMAIL_FINISH","trip","A","","checking",NOW,"",EMAIL)
        self.assertIsNone(self.sql("EMAIL_DUE",NOW).fetchone())
        self.db.execute("UPDATE pilgrim_trips SET status='cancelled'")
        self.assertTrue(self.sql("EMAIL_DUE",NOW).fetchone())
        self.assertIsNone(self.sql("EMAIL_CLAIM","C",*args).fetchone())
        self.db.execute("INSERT INTO booking_tombstones(booking_id) VALUES('trip')")
        self.assertIsNone(self.sql("EMAIL_DUE",NOW).fetchone())
        self.assertIsNone(self.sql("TRIP","trip").fetchone())

    def test_registration_ownership(self):
        self.sql("SUBSCRIBE_GUEST",TOKEN,"trip","production",TOPIC,"ru",NOW)
        def targets(pid):
            return self.sql("TARGETS",pid,TOPIC,NOW,"trip",TOKEN).fetchall()
        self.assertEqual(len(targets("")),1)
        self.db.execute("INSERT INTO iumrah_account_sessions VALUES('session',1,?,?,?,NULL)",(NOW,FUTURE,NOW))
        self.db.execute("""INSERT INTO client_notification_devices(installation_id,device_token,app_bundle_id,pilgrim_id,
             is_authenticated,account_session_hash) VALUES('client',?,?,1,1,'session')""",(TOKEN,TOPIC))
        self.assertEqual(len(targets("")),0)
        self.assertEqual(len(targets("2")),0)
        self.assertEqual(len(targets("1")),1)
        self.assertIsNone(self.sql("TEST_TARGET","client","1","wrong",TOPIC,NOW).fetchone())
        self.assertTrue(self.sql("TEST_TARGET","client","1","session",TOPIC,NOW).fetchone())
        self.db.execute("UPDATE iumrah_account_sessions SET revoked_at=?",(NOW,))
        self.assertEqual(len(targets("1")),0)
        self.assertIsNone(self.sql("TEST_TARGET","client","1","session",TOPIC,NOW).fetchone())

    def test_push_claim_and_test_cooldown(self):
        self.assertTrue(self.sql("TEST_CLAIM","installation",FUTURE,NOW).fetchone())
        self.assertFalse(self.sql("TEST_CLAIM","installation",FUTURE,NOW).fetchone())
        args=("event","change","trip","booking_status","payment_pending",TOKEN,NOW)
        self.assertEqual(self.sql("ENQUEUE",*args).rowcount,1)
        self.assertEqual(self.sql("ENQUEUE",*args).rowcount,0)
        self.assertTrue(self.sql("CLAIM_PUSH","lease",FUTURE,"event",NOW).fetchone())
        self.assertFalse(self.sql("CLAIM_PUSH","other",FUTURE,"event",NOW).fetchone())
        self.assertEqual(self.sql("FINISH_PUSH","sent","",NOW,"event","other").rowcount,0)
        self.sql("FINISH_PUSH","sent","",NOW,"event","lease")
        self.assertFalse(self.sql("DUE_PUSH",FUTURE).fetchone())

    def test_no_historical_replay(self):
        self.db.executemany("INSERT INTO booking_status_history(id,booking_id,new_status,created_at) VALUES(?,'trip','completed',?)",
                            [("before","2025-01-01"),("now",NOW)])
        self.assertEqual([i["id"] for i in self.sql("CHANGES","2020")],["now"])
        self.db.execute("INSERT INTO ios_delivery_events VALUES('now',?)",(NOW,))
        self.assertFalse(self.sql("CHANGES","2020").fetchone())

    def test_old_device_error_cannot_disable_replacement(self):
        self.sql("SUBSCRIBE_GUEST",TOKEN,"trip","production",TOPIC,"ru",PAST)
        self.db.execute("UPDATE client_push_subscriptions SET updated_at=?",(NOW,))
        self.assertEqual(self.sql("RESULT_TRIP","failed",NOW,"APNS_410","1","trip",TOKEN,PAST).rowcount,0)
        self.assertEqual(len(self.sql("TARGETS","",TOPIC,NOW,"trip",TOKEN).fetchall()),1)
        self.assertEqual(self.sql("RESULT_TRIP","failed",NOW,"APNS_410","1","trip",TOKEN,NOW).rowcount,1)
        self.assertFalse(self.sql("TARGETS","",TOPIC,NOW,"trip",TOKEN).fetchone())

    def test_separate_staff_topic(self):
        self.db.executemany("INSERT INTO business_push_devices(device_token,app_bundle_id) VALUES(?,?)",
                            [(TOKEN,TOPIC),("b"*64,"com.iumrah.root")])
        staff=self.sql("STAFF_TARGETS","com.iumrah.root").fetchall()
        self.assertEqual([device["device_token"] for device in staff],["b"*64])

    def test_receipts_retry_only_the_failed_staff_device(self):
        topic = "com.iumrah.root"
        second = "b" * 64
        self.db.executemany(
            "INSERT INTO business_push_devices(device_token,app_bundle_id,created_at,updated_at) VALUES(?,?,?,?)",
            [(TOKEN, topic, PAST, PAST), (second, topic, PAST, PAST), ("c"*64, TOPIC, PAST, PAST),
             ("d"*64, topic, FUTURE, FUTURE), ("bad-token", topic, PAST, PAST)])
        self.db.execute("UPDATE pilgrim_trips SET status='payment_pending'")
        self.db.executemany(
            "INSERT INTO booking_payment_receipts(id,booking_id,payment_method,object_key,content_type,created_at) "
            "VALUES(?,'trip','visa',?,'image/jpeg',?)",
            [("receipt","private/receipts/trip/ios-1.png",NOW),
             ("web","private/receipts/trip/123.png",NOW),
             ("old","private/receipts/trip/ios-2.png","2020-01-01")])
        def due(at):
            return [(r["receipt_id"],r["device_token"]) for r in self.sql("RECEIPT_DUE",topic,"2019",at)]
        def claim(device, lease, at=NOW):
            return self.sql("RECEIPT_CLAIM","receipt",device,FUTURE,lease,at,PAST,topic,"trip").fetchone()
        self.assertEqual(due(NOW), [("receipt",TOKEN), ("receipt",second)])
        self.assertEqual(claim(TOKEN,"first")["attempts"], 1)
        self.assertIsNone(claim(TOKEN,"duplicate"))
        self.assertEqual(claim(second,"failed")["attempts"], 1)
        self.assertFalse(due(NOW))
        self.assertEqual(self.sql("RECEIPT_RESULT","receipt",TOKEN,"stale","sent","",NOW,FUTURE).rowcount,0)
        self.sql("RECEIPT_RESULT","receipt",TOKEN,"first","sent","",NOW,FUTURE)
        self.sql("RECEIPT_RESULT","receipt",second,"failed","pending","APNS_503",NOW,FUTURE)
        self.assertFalse(due(NOW))
        self.assertEqual(due(FUTURE), [("receipt",second)])
        self.assertEqual(claim(second,"again",FUTURE)["attempts"], 2)
        self.db.execute("UPDATE ios_receipt_staff_delivery SET attempts=8 WHERE device_token=?", (second,))
        self.sql("RECEIPT_RESULT","receipt",second,"again","pending","APNS_503",NOW,FUTURE)
        self.assertFalse(due(FUTURE))
        self.assertEqual(self.db.execute("SELECT state FROM ios_receipt_staff_delivery WHERE device_token=?",(second,)).fetchone()[0],"failed")
        self.db.execute("DELETE FROM ios_receipt_staff_delivery")
        self.db.execute("UPDATE booking_payment_receipts SET review_status='approved'")
        self.assertFalse(due(FUTURE))
        self.assertIsNone(claim(TOKEN,"reviewed"))
        self.db.execute("UPDATE booking_payment_receipts SET review_status='submitted'")
        self.db.execute("INSERT INTO booking_tombstones(booking_id) VALUES('trip')")
        self.assertFalse(due(FUTURE))
        self.assertIsNone(claim(TOKEN,"deleted"))

    def test_prior_initial_delivery_respected(self):
        self.db.execute("INSERT INTO booking_initial_push_delivery VALUES('trip',?,?,'accepted')",(TOKEN,PAST))
        self.assertEqual(self.sql("ENQUEUE","id","event","trip","booking_created","availability_check",TOKEN,NOW).rowcount,0)
        self.assertEqual(self.sql("ENQUEUE","id2","event2","trip","booking_status","payment_pending",TOKEN,NOW).rowcount,1)

    def test_catalog(self):
        copy=json.loads((CODE/"copy.json").read_text())
        for lang in ["ru","en","uz","uz-cyrl"]:
            self.assertEqual(set(copy["sms"]),set(copy["labels"][lang]))
            self.assertTrue(copy["terminal"][lang]["cancelledBody"])
            for kind in ["certificate_update","itinerary_update","travel_document","availability_delay","payment_review","umrah_certificate"]:
                self.assertEqual(set(copy[kind][lang]),{"title","body"})

if __name__ == "__main__":
    unittest.main()
