"""Real migration and statement checks for per-traveler scans, no personal data."""
import re
import sqlite3
import time
import unittest
import test_active_sale as fixture

ROOT = fixture.ROOT
SQL = {p.stem: p.read_text() for p in (ROOT/'src/sale_privacy').glob('*.sql')}
SOURCE = (ROOT / 'src/active_sale_http.rs').read_text()
PDF = re.search(r'format!\("(INSERT INTO kb_active_pdf[^"]+)"\)', SOURCE).group(1).replace('{OWN}', fixture.const(SOURCE,'OWN'))
TRAVELER = fixture.const(SOURCE, 'TRAVELER')
OWN = fixture.const(SOURCE,'OWN')
GET = re.search(r'format!\("(SELECT p.version,p.ciphertext[^"]+)"\)', SOURCE).group(1).replace('{OWN}', OWN)
VERSIONS = re.search(r'format!\("(SELECT p.version,p.page_count[^"]+)"\)', SOURCE).group(1).replace('{OWN}', OWN)
JPEG = re.search(r'format!\("(SELECT t.document FROM kb_active_traveler[^"]+)"\)', SOURCE).group(1).replace('{OWN}', OWN)
OLD = 'old'
ORG = 'agency'


class ScanPrivacy(unittest.TestCase):
    def setUp(self):
        f = fixture.ActiveSaleSQL()
        f.setUp()
        self.addCleanup(f.doCleanups)
        self.db, self.a, self.b, self.c = f.db, f.a, f.b, f.c
        self.runq = f.runq
        # Real pre-upgrade rows, including a legacy JPEG on a confirmed booking.
        f.new('sale', party=2, cap=50)
        f.new(OLD, party=1, cap=50)
        f.contact(OLD, 1)
        f.traveler(OLD, 2, 1)
        f.reserve(OLD, 3)
        self.assertEqual(self.rev(OLD), 4)
        self.db.executescript((ROOT / 'migrations/business14_departure_operations.sql').read_text())
        for _ in range(2):
            self.db.executescript((ROOT / 'migrations/business15_active_sale.sql').read_text())

    def rev(self, sale='sale'):
        return self.db.execute('SELECT revision FROM kb_active_sale WHERE id=?', (sale,)).fetchone()[0]

    def write(self, method='pdf', slot=1, days=30):
        rev = self.rev()
        args = (*self.a, ORG, 'sale', str(rev), str(slot))
        envelope = 'v1:synthetic-' + str(rev)
        with self.db:
            if method == 'pdf':
                self.assertEqual(self.db.execute(PDF, (*args, '1', '300', 'digest', 'cipher')).fetchone(), (rev+1,))
            self.assertEqual(self.db.execute(TRAVELER, (*args,envelope,'v1:jpeg' if method == 'jpeg' else '')).fetchone(), (slot,))
            review = (ORG,'sale',slot,rev,envelope,method,days if method!='manual' else 0)
            self.assertEqual(self.db.execute(SQL['review'], review).fetchall(), [(slot,)])
        self.assertEqual(self.rev(), rev+1)

    def erase(self, sale='sale', slot=1, actor=None, rev=None):
        args = (*(actor or self.a),ORG,sale,rev or self.rev(sale),slot)
        return self.db.execute(SQL['erase'], args).fetchall()

    def row(self, sale='sale', slot=1):
        cursor = self.db.execute(SQL['travelers'], (*self.a,ORG,sale))
        for row in cursor:
            d = dict(zip((c[0] for c in cursor.description),row))
            if d['slot']==slot:
                return d
        self.fail('expected traveler')

    def sweep(self):
        for args in self.db.execute(SQL['scheduled']).fetchall():
            self.db.execute(SQL['cleanup'],args)

    def test_legacy_quarantine_and_withdrawal_do_not_cancel_reserved_seat(self):
        self.assertEqual(self.row(OLD)['quarantine'], 1)
        self.assertIsNone(self.row(OLD)['verified'])
        self.assertFalse(self.db.execute(JPEG,(*self.a,ORG,OLD,1)).fetchall())
        self.assertEqual(self.db.execute(SQL['discover'],(*self.a,ORG,OLD)).fetchall(), [(ORG, OLD, 1)])
        self.assertFalse(self.db.execute(SQL['discover'],(*self.b,ORG,OLD)).fetchall())
        self.sweep()
        self.assertGreater(self.row(OLD)['expires'],int(time.time())+29*86400)
        self.assertFalse(self.db.execute(JPEG,(*self.a,ORG,OLD,1)).fetchall())
        self.assertEqual(self.erase(OLD,actor=self.b), [])
        self.assertEqual(self.erase(OLD,actor=self.c), [(1,)])
        self.assertEqual(self.erase(OLD), [])
        self.assertEqual(self.db.execute("SELECT revision,state FROM kb_active_sale WHERE id='old'").fetchone(), (5,'reserved'))
        self.assertEqual(self.row(OLD)['attached'], 0)
        self.assertIsNone(self.row(OLD)['expires'])
        self.assertEqual(self.db.execute('SELECT kind FROM kb_scan_event ORDER BY rowid').fetchall(), [('quarantined',),('withdrawn',)])

    def test_deadline_is_earliest_and_expiry_blocks_read_before_sweep(self):
        self.write(days=30)
        initial = self.row()['expires']
        self.write(days=90)
        self.assertEqual(self.row()['expires'], initial)
        self.write(days=7)
        self.assertLess(self.row()['expires'], initial)
        args = (*self.a,ORG,'sale',1)
        self.assertEqual(len(self.db.execute(VERSIONS,args).fetchall()),3)
        self.assertTrue(self.db.execute(GET,(*args,2)).fetchall())
        self.assertFalse(self.db.execute(GET,(*self.b,ORG,'sale',1,2)).fetchall())
        self.db.execute("UPDATE kb_scan_lease SET expires=unixepoch() WHERE sale='sale'")
        self.assertFalse(self.db.execute(GET,(*args,2)).fetchall())
        self.assertFalse(self.db.execute(VERSIONS,args).fetchall())
        self.assertEqual(self.row()['readable'],0)
        self.sweep()
        self.assertEqual(self.rev(),5)
        self.assertEqual(self.row()['attached'],0)
        self.assertIsNotNone(self.row()['verified'])
        self.assertFalse(self.db.execute('SELECT version FROM kb_active_pdf').fetchall())
        self.sweep()
        self.assertEqual(self.rev(),5)

    def test_stale_revision_cannot_erase_another_version_or_renew_a_lease(self):
        self.write()
        self.write(method='manual')
        old_deadline = self.row()['expires']
        self.assertEqual(self.erase(rev=2),[])
        self.assertEqual(self.erase(actor=self.b),[])
        self.assertEqual(self.row()['expires'], old_deadline)
        self.assertEqual(self.db.execute(SQL['review'],(ORG,'sale',1,2,'v1:uncommitted','pdf',90)).fetchall(),[])
        self.assertEqual(self.erase(actor=self.c), [(1,)])
        self.assertEqual(self.rev(), 4)
        self.write()
        self.db.execute(SQL['cleanup'],(ORG,'sale',1))
        self.assertEqual(self.row()['readable'],1)
        self.assertEqual(self.row()['latest'],5)
        self.assertFalse(self.db.execute(GET,(*self.c,ORG,'sale',1,2)).fetchall())

    def test_pdf_rollback_on_invalid_term_and_non_personal_audit(self):
        with self.assertRaises(sqlite3.IntegrityError):
            self.write(days=365)
        self.assertFalse(self.db.execute('SELECT * FROM kb_active_pdf').fetchall())
        self.assertEqual(self.rev(),1)
        self.write()
        columns = {row[1] for row in self.db.execute('PRAGMA table_info(kb_scan_event)')}
        self.assertEqual(columns,{'org','sale','slot','revision','kind','method','recorded','days','policy'})
        for statement in ["DELETE FROM kb_scan_event", "UPDATE kb_scan_event SET days=7"]:
            with self.assertRaises(sqlite3.IntegrityError):
                self.db.execute(statement)
        self.assertEqual(self.db.execute('SELECT kind,days FROM kb_scan_event').fetchall(), [('verified',30)])

    def test_manual_form_has_no_grant_and_cancel_cleans_other_slot(self):
        self.write(method='manual',slot=1)
        self.write(slot=2)
        self.assertIsNotNone(self.row()['verified'])
        self.assertIsNone(self.row()['expires'])
        self.assertEqual(self.erase(slot=1),[])
        self.assertTrue(self.row(slot=2)['readable'])
        self.db.execute("UPDATE kb_active_sale SET state='cancelled',revision=revision+1 WHERE id='sale'")
        for table in ['kb_scan_lease','kb_active_pdf','kb_active_traveler']:
            self.assertFalse(self.db.execute("SELECT * FROM "+table+" WHERE sale='sale'").fetchall())
        self.assertEqual(self.db.execute("SELECT slot FROM kb_scan_event WHERE kind='cancelled'").fetchall(),[(2,)])

    def test_lost_membership_cannot_read_or_withdraw(self):
        self.write(method='jpeg',slot=1,days=7)
        self.assertTrue(self.db.execute(JPEG,(*self.c,ORG,'sale',1)).fetchone())
        self.db.execute("UPDATE iumrah_client_devices SET revoked_at='now' WHERE id='device3'")
        self.assertFalse(self.db.execute(JPEG,(*self.c,ORG,'sale',1)).fetchone())
        self.assertFalse(self.erase(actor=self.c))
        self.db.execute("UPDATE kb_scan_lease SET expires=unixepoch()-1 WHERE sale='sale'")
        self.assertFalse(self.db.execute(JPEG,(*self.a,ORG,'sale',1)).fetchone())
        self.sweep()
        self.assertEqual(self.rev(),3)
        self.assertEqual(self.row()['attached'],0)
        self.assertIsNotNone(self.row()['verified'])


if __name__=='__main__':
    unittest.main()
