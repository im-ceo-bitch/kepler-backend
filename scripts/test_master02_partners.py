"""Exercise the actual SQL under two native leases. No Worker or live service."""
import json
from pathlib import Path
import sqlite3
import unittest

ROOT = Path(__file__).resolve().parents[1]
PARTS = ROOT / 'src' / 'agency_partners'
FRAGMENT = ROOT / 'migrations' / 'part-02-partners.sql'
MIGRATION = ROOT / 'migrations' / 'business14_departure_operations.sql'
MARKER = '-- A supplier and every signed original belong to one legal entity.'
SCOPE = ('session', 'phone', 'agency')
OTHER = ('b', 'mac', 'second')
PARTNER = '3660aed3-a97f-470b-a685-4fb82feb8c24'
DOC = 'b1015044-83e6-48f8-a94c-0887affc6d24'
SEALED = 'v2:' + 'abcd' * 60
COMPANY = dict(name='Private hotel', kind='hotel', contact='Front desk', archived=False, revision=0)
RATE = dict(partnerRevision=1, revision=0, number='H27', startDay=20000, endDay=20364, archived=False,
            kind='quota', quota=25, unit='room_night', currency='SAR', releaseDays=7, paymentDays=10, tariffMinor=25700)


class PartnerTest(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(':memory:')
        self.addCleanup(self.db.close)
        self.db.row_factory = sqlite3.Row
        self.db.executescript("""
          PRAGMA foreign_keys=ON;
          CREATE TABLE kb_people(uid TEXT PRIMARY KEY);
          CREATE TABLE kb_org(id TEXT PRIMARY KEY);
          CREATE TABLE kb_draft(org TEXT,payload TEXT);
          CREATE TABLE kb_native_access(hash TEXT,device TEXT,org TEXT,uid TEXT,role TEXT);
          INSERT INTO kb_org VALUES('agency'),('second');
          INSERT INTO kb_people VALUES('me'),('another'),('admin'),('employee');
          INSERT INTO kb_native_access VALUES('session','phone','agency','me','owner'),
            ('b','mac','second','another','owner'),('admin','ios','agency','admin','admin'),
            ('staff','ios','agency','employee','operator');
        """)
        sql = (FRAGMENT if FRAGMENT.exists() else MIGRATION).read_text()
        sql = sql[sql.index(MARKER):]
        end = sql.index(');', sql.index('CREATE VIEW IF NOT EXISTS kb_partner_editor')) + 2
        self.db.executescript(sql[:end])
        self.db.executescript(sql[:end])
        # The minimal legacy fixture has no team tables. Reuse the legacy
        # partner scope; full responsibility checks run in test_staff_scope.
        self.db.execute('CREATE VIEW kb_staff_partner AS SELECT * FROM kb_partner_editor')
        self.assertEqual(self.read('partner', SCOPE, COMPANY, PARTNER)['revision'], 1)
        self.assertEqual(self.read('import', SCOPE, RATE, PARTNER, DOC, SEALED)['revision'], 1)

    def read(self, file, scope=SCOPE, *values):
        args = (*scope, *(json.dumps(v) if isinstance(v, dict) else v for v in values))
        return self.db.execute((PARTS / (file + '.sql')).read_text(), args).fetchone()

    def test_directory_does_not_disclose_original_or_cross_tenants(self):
        self.assertNotIn(SEALED, str(dict(self.read('snapshot'))))
        self.assertEqual(self.read('snapshot', OTHER)['partners'], '[]')
        self.assertIsNone(self.read('pdf', OTHER, PARTNER, DOC))
        self.assertIsNone(self.read('import', OTHER, RATE, PARTNER, DOC, SEALED))
        self.assertIsNone(self.read('pdf', SCOPE, 'wrong', DOC))
        self.assertEqual(self.read('pdf', SCOPE, PARTNER, DOC)['document'], SEALED)

    def test_lease_change_blocked_at_write_time(self):
        for scope in [('staff', 'ios', 'agency'), ('session', 'mac', 'agency'), ('session', 'phone', 'second')]:
            self.assertIsNone(self.read('snapshot', scope))
            self.assertIsNone(self.read('partner', scope, COMPANY, 'a'))
            self.assertIsNone(self.read('terms', scope, dict(RATE, revision=1), PARTNER, DOC))
            self.assertIsNone(self.read('pdf', scope, PARTNER, DOC))
        self.db.execute("INSERT INTO kb_draft VALUES('agency',?)", (json.dumps(dict(ownerPending=True)),))
        self.assertIsNone(self.read('snapshot'))
        self.assertIsNone(self.read('partner', SCOPE, COMPANY, 'hidden'))
        self.assertIsNone(self.read('terms', SCOPE, dict(RATE, revision=1), PARTNER, DOC))
        self.assertIsNone(self.read('pdf', SCOPE, PARTNER, DOC))

    def test_metadata_edits_cannot_change_signed_original(self):
        self.assertIsNone(self.read('import', SCOPE, RATE, PARTNER, DOC, SEALED + 'new'))
        changed = dict(RATE, revision=1, tariffMinor=450)
        response = self.read('terms', ('admin', 'ios', 'agency'), changed, PARTNER, DOC)
        self.assertEqual(response['revision'], 2)
        self.assertIsNone(self.read('terms', SCOPE, changed, PARTNER, DOC))
        contract = json.loads(self.read('snapshot')['contracts'])[0]
        self.assertEqual((contract['tariffMinor'], contract['author'], contract['editor']), (450,'me','admin'))
        self.assertEqual(self.read('pdf', SCOPE, PARTNER, DOC)['document'], SEALED)
        with self.assertRaises(sqlite3.IntegrityError):
            self.db.execute("UPDATE kb_partner_contract SET document=?", (SEALED + 'new',))

    def test_archiving_protects_contract_and_no_orphan_revisions(self):
        self.assertIsNone(self.read('partner', SCOPE, COMPANY, PARTNER))
        self.assertIsNone(self.read('partner', SCOPE, dict(COMPANY, revision=1), 'does-not-exist'))
        self.assertEqual(self.read('partner', SCOPE, dict(COMPANY, revision=1, archived=True), PARTNER)['revision'], 2)
        self.assertIsNone(self.read('import', SCOPE, dict(RATE, partnerRevision=2), PARTNER,'new',SEALED))
        self.assertIsNone(self.read('terms', SCOPE, dict(RATE, partnerRevision=2, revision=1), PARTNER, DOC))
        self.assertEqual(self.read('partner', SCOPE, dict(COMPANY, revision=2), PARTNER)['revision'], 3)
        self.assertIsNone(self.read('terms', SCOPE, dict(RATE, revision=1), PARTNER, DOC))
        self.assertEqual(self.read('terms', SCOPE, dict(RATE, partnerRevision=3,revision=1), PARTNER,DOC)['revision'],2)

    def test_invalid_rate_limits(self):
        for key, bad in [('endDay',19999),('startDay',-1),('quota',0),('unit','kg'),('currency','XYZ'),
                         ('kind','price'),('paymentDays',-1),('releaseDays',3651),('tariffMinor',0)]:
            with self.subTest(field=key), self.assertRaises(sqlite3.IntegrityError):
                self.read('terms', SCOPE, {**RATE,'revision':1,key:bad}, PARTNER,DOC)


if __name__ == '__main__':
    unittest.main()
