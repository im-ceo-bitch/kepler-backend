"""Run the booking holder SQL directly against a clean HOTELS_DB."""
from pathlib import Path
import re
import sqlite3
import unittest

ROOT = Path(__file__).resolve().parents[1]
SOURCE = (ROOT / "src/trip_security_http.rs").read_text()
SQL = dict(re.findall(r'const (\w+): &str =\s*r#"(.*?)"#;', SOURCE, re.S))
BOOKING = "IUM-2026-ABCD234"
PHOTO = "security/" + BOOKING + "/photo.jpg"
T0 = "2026-12-29T09:00:00.000Z"
T1 = "2026-12-30T09:00:00.000Z"


class TripSecurity(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(":memory:")
        self.addCleanup(self.db.close)
        self.db.row_factory = sqlite3.Row
        self.db.executescript((ROOT / "migrations/baseline/HOTELS_DB.sql").read_text())
        self.db.execute("PRAGMA foreign_keys=ON")
        self.db.execute("INSERT INTO pilgrims(id) VALUES (1),(2)")
        self.db.execute("""INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id,status)
                        VALUES ('trip',?,1,'payment_pending')""", (BOOKING,))

    def state(self, pid="1"):
        return self.db.execute(SQL["STATE"], [BOOKING, pid]).fetchone()

    def photo(self, pid="1", old="", key=PHOTO):
        args=[BOOKING,pid,"receipt",key,"image/jpeg",T0,"receipt" if old else "",old,T0 if old else ""]
        return self.db.execute(SQL["PHOTO"], args).fetchone()

    def submit(self, pid="1", key=PHOTO):
        args=[BOOKING,pid,"Test","User","EXAMPLE1234","1234",T1,key,T0]
        return self.db.execute(SQL["SUBMIT"], args).fetchone()

    def test_status_gate_and_manual_review(self):
        self.assertIsNone(self.state()["id"])
        self.assertIsNone(self.submit())
        self.db.execute("UPDATE pilgrim_trips SET status='availability_check'")
        self.assertIsNone(self.photo())
        self.db.execute("UPDATE pilgrim_trips SET status='payment_pending'")
        self.assertIsNotNone(self.photo())
        self.assertEqual(self.state()["status"],"draft")
        self.assertIsNotNone(self.submit())
        row=self.state()
        self.assertEqual((row["status"],row["passport_last4"]),("submitted","1234"))
        self.assertNotIn("passport_number",row.keys())
        self.assertIsNone(self.submit())
        self.assertIsNone(self.photo(old=PHOTO))
        self.assertEqual(self.db.execute("SELECT count(*) FROM iumrah_identity_confirmations").fetchone()[0],0)

    def test_owner_change_and_tombstone(self):
        self.assertIsNone(self.photo(pid="2"))
        self.assertIsNotNone(self.photo())
        self.assertIsNone(self.state("2"))
        self.assertIsNone(self.submit("2"))
        self.db.execute("UPDATE pilgrim_trips SET pilgrim_id=2")
        self.assertIsNone(self.state())
        self.assertIsNone(self.state("2"))
        self.assertIsNone(self.submit("2"))
        self.assertIsNone(self.photo(pid="2",old=PHOTO))
        self.db.execute("UPDATE pilgrim_trips SET pilgrim_id=1")
        self.db.execute("INSERT INTO booking_tombstones(booking_id) VALUES (?)",(BOOKING,))
        self.assertIsNone(self.state())
        self.assertIsNone(self.submit())
        self.assertIsNone(self.photo(old=PHOTO))

    def test_replacement_race_and_external_review(self):
        replacement=PHOTO.replace("photo","second")
        self.assertIsNotNone(self.photo())
        self.assertIsNotNone(self.photo(old=PHOTO,key=replacement))
        self.assertIsNone(self.submit())
        self.assertIsNone(self.photo(old=PHOTO))
        self.db.execute("""INSERT INTO iumrah_identity_confirmations
            (id,booking_id,identity_fingerprint,first_name,last_name,passport_last4,status,created_at,updated_at)
            VALUES ('decision',?,'reference','Test','User','1234','confirmed',?,?)""",(BOOKING,T0,T1))
        self.assertIsNone(self.submit(key=replacement))
        self.assertIsNone(self.photo(old=replacement))

    def test_resubmission_after_staff_rejection(self):
        self.assertIsNotNone(self.photo())
        self.assertIsNotNone(self.submit())
        self.db.execute("""UPDATE iumrah_security_submissions SET status='needs_resubmission',
                         review_note='please resubmit',updated_at=?""",(T0,))
        self.assertIsNotNone(self.submit())
        self.assertEqual(self.state()["review_note"],"")


if __name__ == "__main__":
    unittest.main()
