"""Verify operations snapshot under read-only restrictions on both sale tenants."""
from pathlib import Path
import unittest
from master12_recovery import fixture, reviewed_plan

class Support(unittest.TestCase):
    query = Path(__file__).with_name('master12_support.sql').read_text()

    def setUp(self):
        self.db = fixture(reviewed_plan())
        self.addCleanup(self.db.close)

    def snapshot(self):
        self.db.execute("PRAGMA query_only=ON")
        try:
            cursor=self.db.execute(self.query)
            rows=cursor.fetchall()
            self.assertEqual(len(rows),1)
            self.assertTrue(all(type(n) is int and n>=0 for n in rows[0]))
            return dict(zip((c[0] for c in cursor.description), rows[0]))
        finally:
            self.db.execute("PRAGMA query_only=OFF")

    def test_scoped_expiry_and_revocation(self):
        before=self.snapshot()
        self.assertEqual(before['approvals_due_24h'],1)
        self.assertEqual(before['expired_scan_leases'],0)
        self.assertEqual(before['scans_without_lease'],0)
        self.db.execute("UPDATE kb_pilot_scope SET revoked=1")
        self.db.execute("UPDATE kb_scan_lease SET expires=unixepoch()-1")
        after=self.snapshot()
        self.assertEqual(after['expired_scan_leases'],2)
        self.assertEqual(after['approvals_due_24h'],0)

    def test_combines_queues_without_exposing_rows(self):
        self.assertEqual(self.snapshot()['delayed_deliveries'],0)
        for table in ('kb_connect_job','kb_messenger_job'):
            self.db.execute("UPDATE "+table+" SET due=unixepoch()-901")
        self.assertEqual(self.snapshot()['delayed_deliveries'],4)
