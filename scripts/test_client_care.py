"""Exercise the actual Worker SQL against a disposable HOTELS_DB baseline."""
from pathlib import Path
import re
import sqlite3
import unittest

ROOT = Path(__file__).resolve().parents[1]
SOURCE = (ROOT / "src/client_care_http.rs").read_text()
SQL = dict(re.findall(r'const (\w+): &str =\s*r#"(.*?)"#;', SOURCE, re.S))
NOW = "2026-12-30T09:00:00.000Z"
BEFORE = "2026-12-29T09:00:00.000Z"
AFTER = "2026-12-31T09:00:00.000Z"


class Care(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(":memory:")
        self.addCleanup(self.db.close)
        self.db.row_factory = sqlite3.Row
        self.db.executescript((ROOT / "migrations/baseline/HOTELS_DB.sql").read_text())
        self.db.execute("PRAGMA foreign_keys=ON")
        for _ in range(2):
            self.db.executescript((ROOT / "migrations/local/client_care.sql").read_text())
        for pid in [1, 2]:
            self.db.execute("INSERT INTO pilgrims(id) VALUES (?)", (pid,))
            self.db.execute("INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id) VALUES (?,?,?)",
                            (str(pid), f"trip-{pid}", pid))

    def sql(self, key, *args):
        return self.db.execute(SQL[key], args)

    def test_eligibility(self):
        self.assertTrue(self.sql("ACTIVE_TRIP", "1", "").fetchone())
        self.assertFalse(self.sql("ACTIVE_TRIP", "1", "trip-2").fetchone())
        self.db.execute("UPDATE pilgrim_trips SET status='completed' WHERE pilgrim_id=1")
        self.db.execute("INSERT INTO booking_tombstones(booking_id) VALUES ('trip-2')")
        for pid in ["1", "2"]:
            self.assertFalse(self.sql("ACTIVE_TRIP", pid, "").fetchone())

    def test_message_retry_and_scoped_read(self):
        for thread in ["trip-1", "trip-2", "care-pilgrim:1"]:
            self.sql("THREAD", thread)
        self.sql("INSERT_TEXT", "m1", "trip-1", "Да", "cid")
        self.sql("BUMP_THREAD", "Да", BEFORE, "trip-1", "m1")
        self.db.execute("UPDATE business_chat_threads SET unread_for_staff=0")
        self.sql("INSERT_TEXT", "retry", "trip-1", "Нет", "cid")
        self.sql("BUMP_THREAD", "Нет", NOW, "trip-1", "retry")
        existing = self.sql("FIND_TEXT", "trip-1", "cid").fetchall()
        self.assertEqual([(v["id"], v["body"]) for v in existing], [("m1", "Да")])
        thread = self.db.execute("SELECT * FROM business_chat_threads WHERE booking_id='trip-1'").fetchone()
        self.assertEqual((thread["last_message_at"],thread["unread_for_staff"]), (BEFORE,0))
        self.sql("INSERT_FILE", "a1", "trip-1", "chat/trip-1/a1.jpg", "255")
        self.sql("INSERT_PHOTO", "p1", "trip-1", "a1")
        self.sql("BUMP_THREAD", "Фотография", NOW, "trip-1", "p1")
        for thread in ["trip-1", "care-pilgrim:1", "trip-2"]:
            self.db.execute("""INSERT INTO business_chat_messages(id,booking_id,sender_type,body)
                             VALUES (?,?,'staff','OK')""", (thread,thread))
        scopes = dict(re.findall(r'Self::(Booking|Account)\(_\) => "([^"]+)"',
                                 (ROOT / "src/chat_paging.rs").read_text()))
        for kind, key, extra, expected in [("Booking", "trip-1", [], 3),
                                          ("Account", "care-pilgrim:1", ["1"], 4)]:
            self.db.execute(SQL["RECEIPT"].replace("{scope}", scopes[kind]), [key, NOW, key, *extra])
            cursor = self.db.execute("SELECT message_cursor FROM kepler_client_chat_reads WHERE scope_key=?",
                                     (key,)).fetchone()[0]
            self.assertEqual(cursor,expected)
        self.assertEqual(self.db.execute("SELECT SUM(unread_for_staff) FROM business_chat_threads").fetchone()[0],1)

    def bind(self, inst, token, pid, session):
        self.sql("ROTATE_TOKEN", inst, token, NOW)
        self.sql("RESET_READS", inst, pid)
        self.sql("DEVICE", inst, token, "production", "com.iumrah.app", "ru",
                 pid, "1" if pid else "0", session, NOW)

    def visible(self, inst, pid, session):
        args = [inst, pid, session, NOW]
        rows = self.db.execute(SQL["VISIBLE"] + SQL["FEED"], args)
        return {r["id"]: r["is_read"] for r in rows}

    def test_feed_session_isolation_and_expiry(self):
        for name, scope, booking, status, sent, expires in [
            ("public", "all", None, "published", BEFORE, AFTER),
            ("open", "guest", None, "published", BEFORE, AFTER),
            ("member", "authenticated", None, "published", BEFORE, AFTER),
            ("travel", "has_trip", None, "published", BEFORE, AFTER),
            ("owned", "all", "trip-1", "published", BEFORE, AFTER),
            ("other", "all", "trip-2", "published", BEFORE, AFTER),
            ("expired", "all", None, "published", BEFORE, NOW),
            ("failed", "all", None, "failed", BEFORE, AFTER),
            ("future", "all", None, "published", AFTER, AFTER),
        ]:
            self.db.execute("""INSERT INTO client_system_notifications
                (id,title,body,target_scope,destination,destination_booking_id,status,created_at,sent_at,expires_at)
                VALUES (?,'title','body',?,?,?,?,?,?,?)""",
                (name, scope, "booking" if booking else "care", booking, status, BEFORE, sent, expires))
        self.bind("ios", "token", "1", "session")
        self.assertEqual(set(self.visible("ios","1","session")),{"public","member","travel","owned"})
        for pid, proof in [("",""), ("1","stale"), ("2","session")]:
            self.assertEqual(self.visible("ios",pid,proof),{})
        for name, read in [("other", False), ("expired", False), ("owned", True), ("owned", True)]:
            row=self.db.execute(SQL["VISIBLE"]+SQL["READ"],["ios","1","session",NOW,name]).fetchone()
            self.assertEqual(row is not None, read)
        self.assertEqual(self.visible("ios","1","session")["owned"],1)
        self.db.execute("INSERT INTO booking_tombstones(booking_id) VALUES ('trip-1')")
        self.assertEqual(set(self.visible("ios","1","session")),{"public","member"})
        self.bind("ios","token","","")
        self.assertEqual(set(self.visible("ios","","")),{"public","open"})
        self.assertEqual(self.db.execute("SELECT COUNT(*) FROM client_system_notification_reads").fetchone()[0],0)
        self.bind("next","token","2","other")
        self.assertEqual(self.visible("ios","",""),{})
        self.assertIn("other",self.visible("next","2","other"))
        for locale in ["ru","uz"]:
            self.sql("SUBSCRIBE","token","trip-2","production","com.iumrah.app",locale,NOW)
        self.assertEqual([r[0] for r in self.db.execute("SELECT locale FROM client_push_subscriptions")],["uz"])


if __name__ == "__main__":
    unittest.main()
