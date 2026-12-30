"""Exercise the Rust SQL against the actual SQLite booking baseline."""
from pathlib import Path
import re
import sqlite3
import unittest

ROOT = Path(__file__).resolve().parents[3]
SQL = dict(re.findall(r'const (\w+):\s*&str\s*=\s*(?:r#)?"([^"]+)"', (ROOT / "src/saved_offers_http.rs").read_text()))


class SavedOffers(unittest.TestCase):
    def setUp(self):
        db = sqlite3.connect(":memory:")
        self.addCleanup(db.close)
        db.row_factory = sqlite3.Row
        db.execute("PRAGMA foreign_keys=ON")
        db.executescript((ROOT / "migrations/baseline/BOOKINGS_DB.sql").read_text())
        self.db = db
        for name in ("VERSIONS", "ROOMS", "MESSAGES"):
            db.execute(SQL[name])
        self.fields = ["pkg", "owner", "{}", 1234, 6, "ru", "2026-01-01", "2027-01-01", "original"]
        self.query("CREATE", *self.fields, "opaque", "tokenhash")
        self.query("VERSION", "owner", "original", 1)

    def query(self, key, *args):
        return self.db.execute(SQL[key], args).fetchone()

    def test_owner_replay_and_revision(self):
        self.assertIsNone(self.query("READ", "wrong", "pkg"))
        self.assertEqual(self.query("READ", "owner", "pkg")["revision"], 1)
        self.query("CREATE", *self.fields, "opaque2", "tokenhash2")
        self.assertEqual(self.query("REPLAY", "owner", "original", 1)["revision"], 1)
        self.assertIsNone(self.query("REPLAY", "owner", "different", 1))
        self.query("UPDATE", *self.fields[:-1], "second", 1)
        self.query("VERSION", "owner", "second", 2)
        self.query("UPDATE", *self.fields[:-1], "third", 1)
        self.assertEqual(self.query("READ", "owner", "pkg")["revision"], 2)
        self.assertEqual(self.db.execute("SELECT COUNT(*) FROM client_saved_package_versions").fetchone()[0], 2)
        self.assertEqual(self.db.execute("SELECT COUNT(*) FROM bookings").fetchone()[0], 0)
        self.assertIsNone(self.query("LINK", "pkg", "owner", 2, "absent", "2026-02-01"))

    def test_pending_only_idempotent_thread(self):
        for owner in ("wrong", "owner", "owner"):
            self.query("SEND", "pkg", owner, 1, "message", "request", 1, "2026-03-01")
            self.query("ASK", "pkg", "request", 6, 1)
            if owner == "wrong":
                self.assertIsNone(self.query("LIST", "pkg"))
        self.assertEqual(self.query("REQUEST", "pkg", 1)["state"], "pending")
        self.assertIsNotNone(self.query("CONFIRM", "pkg", 1, "message", "request", 1))
        self.assertIsNone(self.query("CONFIRM", "pkg", 1, "replaced", "request", 1))
        self.assertIsNone(self.query("LIST", "other"))
        self.query("SEND", "pkg", "owner", 1, "late", "later", None, "2028-01-01")
        self.assertEqual(len(self.db.execute(SQL["LIST"], ("pkg",)).fetchall()), 1)


if __name__ == "__main__":
    unittest.main()
