"""Run with python3 crates/package/tests/checkout_sql.py. No external D1/R2 access."""
from pathlib import Path
import re
import sqlite3
import unittest

ROOT = Path(__file__).resolve().parents[3]
SOURCE = (ROOT / "src/booking_checkout_http.rs").read_text()
SQL = dict(re.findall(r'const (\w+):\s*&str\s*=\s*(?:r#)?"([^"]+)"', SOURCE))
TRIP = "IUM-2026-A23B45C"
NOW = "2026-03-01T10:00:00.000Z"


def database(name):
    connection = sqlite3.connect(":memory:")
    connection.row_factory = sqlite3.Row
    connection.executescript((ROOT / f"migrations/baseline/{name}_DB.sql").read_text())
    return connection


class Checkout(unittest.TestCase):
    def setUp(self):
        self.db = database("HOTELS")
        self.addCleanup(self.db.close)
        self.db.execute("INSERT INTO pilgrims(id) VALUES(5)")
        self.db.execute(
            "INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id) VALUES('trip',?,5)", (TRIP,)
        )

    def run_sql(self, name, *args):
        return self.db.execute(SQL[name], args).fetchone()

    def test_statements_compile_against_baseline(self):
        bookings = database("BOOKINGS")
        self.addCleanup(bookings.close)
        self.assertGreaterEqual(len(SQL), 20)
        for key, sql in SQL.items():
            db = bookings if key == "PEOPLE" else self.db
            params = max(map(int, re.findall(r"\?(\d+)", sql)), default=0)
            db.execute("EXPLAIN " + sql, [None] * params)

    def test_traveler_and_conditional_passport_update(self):
        args = ["row", 1, "adult", "self", "First", "", "Last", "male", "2001-01-01",
                "", "UZ", "UZ", "AB12345", "", "2030-01-01", "UZ",
                "123", "", "Another", "234", ""]
        self.assertIsNone(self.run_sql("SAVE", TRIP, 6, *args))
        self.assertEqual(self.run_sql("SAVE", TRIP, 5, *args)["completed"], 0)
        stamp = self.run_sql("OLD_PHOTO", TRIP, 1)["updated_at"]
        upload = [1, "passports/test", "image/jpeg", NOW, stamp, None]
        self.assertIsNone(self.run_sql("PHOTO", TRIP, 6, *upload))
        self.assertIsNotNone(self.run_sql("PHOTO", TRIP, 5, *upload))
        self.assertIsNone(self.run_sql("PHOTO", TRIP, 5, *upload))
        self.assertEqual(self.run_sql("SAVE", TRIP, 5, *args)["completed"], 1)
        view = self.run_sql("TRAVELERS", TRIP)
        self.assertEqual(view["firstName"], "First")
        self.assertEqual(view["passportNumber"], "AB12345")
        self.assertNotIn("passport_object_key", view.keys())
        self.db.execute("UPDATE pilgrim_trips SET status='booking_confirmed'")
        self.assertIsNone(self.run_sql("SAVE", TRIP, 5, *args))

    def test_receipt_requires_pending_payment_and_never_marks_paid(self):
        self.db.execute("INSERT INTO booking_payment_instructions(booking_id,visa_card_number) VALUES(?,'1234')", (TRIP,))
        stamp = self.run_sql("PAYMENT", TRIP)["updated_at"]
        def submit(pid=5, method="visa", item="receipt", version=stamp):
            return self.run_sql("SUBMIT", TRIP, pid, item, method, "receipts/" + item, "image/jpeg", 120, NOW, version)
        self.assertIsNone(submit())
        self.db.execute("UPDATE pilgrim_trips SET status='payment_pending'")
        self.assertIsNone(submit(pid=6))
        self.assertIsNone(submit(method="humo"))
        self.assertIsNone(submit(version="stale"))
        self.db.execute("UPDATE pilgrim_trips SET price_lock_expires_at='2026-03-01T09:00:00Z'")
        self.assertIsNone(submit())
        self.db.execute("UPDATE pilgrim_trips SET price_lock_expires_at='2026-03-01T11:00:00Z'")
        self.assertIsNotNone(submit())
        self.assertIsNone(submit(item="retry"))
        receipt = self.run_sql("RECEIPTS", TRIP)
        self.assertEqual(receipt["reviewStatus"], "submitted")
        self.assertIsNone(receipt["amountUsd"])
        self.assertIsNone(self.run_sql("RECEIPT_FILE", "unrelated", "receipt"))
        self.db.execute("UPDATE booking_payment_receipts SET review_status='rejected'")
        self.assertIsNotNone(submit(item="retry"))
        self.assertIsNone(submit(item="duplicate"))
        self.db.execute("UPDATE booking_payment_receipts SET review_status='approved'")
        self.db.execute("UPDATE pilgrim_trips SET payment_status='paid'")
        self.assertIsNone(submit(item="overpayment"))

    def test_only_staff_saved_transfer_controls_refund_cutoff(self):
        item = TRIP + "-hotel-transfer"
        self.db.execute("INSERT INTO booking_itinerary_items(id,booking_id,date_local,title,created_at,updated_at) "
                        "VALUES(?,?,'2026-03-02','Transfer',?,?)", (item, TRIP, NOW, NOW))
        self.db.execute("INSERT INTO booking_itinerary_times_v3(booking_id,item_id,time_local) "
                        "VALUES(?,?,'13:15')", (TRIP, item))
        self.assertIsNone(self.run_sql("PICKUP", TRIP))
        self.db.execute("INSERT INTO booking_operations_audit_v3(id,booking_id,action,target_id,actor,created_at) "
                        "VALUES('audit',?,'itinerary_saved',?,'operator',?)", (TRIP, item, NOW))
        self.assertEqual(tuple(self.run_sql("PICKUP", TRIP)), ("2026-03-02", "13:15"))
        self.assertIsNone(self.run_sql("PICKUP", "unrelated"))

    def test_retention_of_passport_used_by_security_review(self):
        key = "private/passports/" + TRIP + "/scan.jpeg"
        self.assertIsNone(self.run_sql("RETAIN_PHOTO", key))
        self.db.execute("INSERT INTO iumrah_security_submissions(id,booking_id,passport_object_key,created_at,updated_at) "
                        "VALUES('submission',?,?,?,?)", (TRIP, key, NOW, NOW))
        self.assertIsNotNone(self.run_sql("RETAIN_PHOTO", key))
        self.assertIsNone(self.run_sql("RETAIN_PHOTO", key + "-other"))

    def test_published_documents_only(self):
        self.db.execute("INSERT INTO booking_travel_documents(id,booking_id,title,object_key,content_type) VALUES('doc',?,'Ticket','key','application/pdf')", (TRIP,))
        self.assertIsNotNone(self.run_sql("DOCUMENT_FILE", TRIP, "doc"))
        self.assertIsNone(self.run_sql("DOCUMENT_FILE", "unrelated", "doc"))
        self.db.execute("INSERT INTO booking_document_publication_v3 VALUES('doc',?,'[]','revoked','tester',?)", (TRIP, NOW))
        self.assertIsNone(self.run_sql("DOCUMENT_FILE", TRIP, "doc"))
        self.assertIsNone(self.run_sql("DOCUMENTS", TRIP))

    def test_request_is_idempotent_and_does_not_cancel_the_trip(self):
        self.run_sql("CANCEL", TRIP, 6, NOW)
        self.assertIsNone(self.run_sql("CANCELLED", TRIP))
        self.run_sql("CANCEL", TRIP, 5, NOW)
        self.run_sql("CANCEL", TRIP, 5, "later")
        self.assertEqual(self.run_sql("CANCELLED", TRIP)["created_at"], NOW)
        self.assertEqual(self.db.execute("SELECT status FROM pilgrim_trips").fetchone()[0], "availability_check")
        self.assertIsNone(self.run_sql("REVIEW", TRIP, 5, 5, "sample", NOW))
        self.db.execute("UPDATE pilgrim_trips SET status='completed'")
        self.assertIsNotNone(self.run_sql("REVIEW", TRIP, 5, 5, "sample", NOW))
        self.assertIsNone(self.run_sql("REVIEW", TRIP, 5, 4, "overwrite", NOW))


if __name__ == "__main__":
    unittest.main()
