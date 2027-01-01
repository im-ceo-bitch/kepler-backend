"""Portal gates are exercised against the same SQL used in the Worker."""
import json
import sqlite3
import unittest
from pathlib import Path
import test_native_business_onboarding as native

ROOT = Path(__file__).resolve().parents[1]
SQL = {path.stem:path.read_text() for path in (ROOT/'src/sale_portal').glob('*.sql')}


class Portal(unittest.TestCase):
    def setUp(self):
        f = native.NativeBusiness()
        f.setUp()
        self.addCleanup(f.doCleanups)
        self.db = db = f.db
        f.create()
        f.invite()
        f.runq('ACCEPT',(native.hashed('token'),),f.b)
        for migration in ('business11_active_sale.sql','business12_connect.sql','business13_finance.sql',
                          'business14_departure_operations.sql','business26_team_permissions.sql','business15_active_sale.sql','business15_active_sale.sql'):
            db.executescript((ROOT/'migrations'/migration).read_text())
        from test_active_sale import install_balance
        install_balance(db)
        db.row_factory = sqlite3.Row
        self.owner, self.employee = f.a, f.b
        model = dict(maximum=50,archived=False,directSales=True,product=dict(currency='USD'),
                     startDate=3_000_000_000,salesDeadline=2_900_000_000)
        db.execute("INSERT INTO kb_planning VALUES ('agency','departure','D',1,?,unixepoch())",(json.dumps(model),))

    def country(self, value):
        value=json.dumps(dict(country=value))
        self.db.execute("INSERT INTO kb_draft(org,payload,version) VALUES('agency',?,1) ON CONFLICT(org) DO UPDATE SET payload=excluded.payload,version=kb_draft.version+1",(value,))

    def new(self, sale='test'):
        self.db.execute("""INSERT INTO kb_active_sale(org,id,actor,group_id,group_revision,product_id,title,category,
          start_day,deadline_day,party,unit_minor,capacity,contact) VALUES('agency',?,'staff','D',1,'P','Comfort',
          'Comfort',24000,23000,1,50000,50,'sealed')""",(sale,))
        self.db.execute("INSERT INTO kb_active_traveler VALUES ('agency',?,1,'values',NULL,2)",(sale,))
        self.assertEqual(self.state(sale)['revision'],2)

    def state(self,sale='test',actor=None):
        return self.db.execute(SQL['snapshot'],(*(actor or self.employee),'agency',sale)).fetchone()

    def record(self,version=2,sale='test',actor=None,scope='uz',amount=50000):
        seal='v1:'+'a'*48 if scope=='uz' else ''
        key='b'*64 if scope=='uz' else ''
        return self.db.execute(SQL['record'],(*(actor or self.employee),'agency',sale,str(version),scope,seal,key,str(amount))).fetchone()

    def reserve(self):
        return self.db.execute("UPDATE kb_active_sale SET state='reserved',revision=revision+1 WHERE id='test' AND state='draft' RETURNING id").fetchone()

    def test_scope_cannot_be_overridden_or_inherited(self):
        self.country('Узбекистан')
        self.new()
        self.country('TR')
        self.assertEqual(self.state()['region'],'uz')
        self.assertIsNone(self.record(scope='other'))
        self.assertIsNone(self.record(actor=self.owner))
        self.assertIsNone(self.state(actor=self.owner))
        self.assertIsNone(self.record(amount=3))
        self.assertIsNone(self.reserve())
        self.assertTrue(self.record())
        self.assertIsNone(self.record())
        self.assertTrue(self.reserve())
        self.assertIsNone(self.record(version=4))

    def test_scope_unknown_is_explicit(self):
        self.new()
        self.assertEqual(self.state()['region'],'unknown')
        self.assertIsNone(self.reserve())
        self.assertTrue(self.record(scope='other'))
        self.assertTrue(self.state()['ready'])
        self.country('uz')
        self.assertFalse(self.state()['ready'])
        self.assertIsNone(self.reserve())

    def test_non_uz_still_allowed(self):
        self.country('SA')
        self.new()
        self.assertTrue(self.reserve())

    def test_country_changes_advance_clock_brand_edits_do_not(self):
        self.new()
        self.assertEqual(self.state()['revision'],2)
        self.country('SA')
        self.assertEqual(self.state()['revision'],3)
        self.db.execute("""UPDATE kb_draft SET payload=json_set(payload,'$.country',' sa ','$.brand','Logo 2')
                            WHERE org='agency'""")
        self.assertEqual(self.state()['revision'],3)
        self.country('UZ')
        self.assertEqual(self.state()['revision'],4)
        self.assertFalse(self.state()['ready'])
        self.assertIsNone(self.record(version=3))
        self.db.execute("""UPDATE kb_draft SET payload=json_set(payload,'$.brand','Logo 3')
                            WHERE org='agency'""")
        self.country('UZ')
        self.assertEqual(self.state()['revision'],4)
        self.assertTrue(self.record(version=4))

    def test_legacy_uz_sale_pinned_before_profile_update(self):
        self.country('UZ')
        self.new()
        self.db.execute("DELETE FROM kb_sale_portal_uz WHERE sale='test'")
        for _ in range(2):
            self.db.executescript((ROOT/'migrations/business15_active_sale.sql').read_text())
            self.assertEqual(self.state()['revision'],2)
        self.country('SA')
        self.assertEqual(self.state()['region'],'uz')
        self.assertFalse(self.state()['ready'])

    def test_legacy_uz_sale_pinned_before_profile_removal(self):
        self.country('UZ')
        self.new()
        self.db.execute("DELETE FROM kb_sale_portal_uz WHERE sale='test'")
        self.db.execute("DELETE FROM kb_draft WHERE org='agency'")
        self.country('SA')
        self.assertEqual(self.state()['region'],'uz')
        self.assertFalse(self.state()['ready'])

    def test_revision_and_person_binding(self):
        self.country('UZ')
        self.new()
        self.assertTrue(self.record())
        self.db.execute("UPDATE kb_active_traveler SET data='other' WHERE slot=1")
        self.assertFalse(self.state()['ready'])
        self.assertIsNone(self.reserve())
        self.assertTrue(self.record(version=4))
        self.db.execute("UPDATE kb_active_sale SET contact='new',revision=revision+1")
        self.assertFalse(self.state()['ready'])
        self.assertTrue(self.record(version=6))
        self.assertTrue(self.reserve())

    def test_invoice_not_reused(self):
        self.country('UZ')
        self.new()
        self.new('two')
        self.assertTrue(self.record())
        self.assertIsNone(self.record(sale='two'))
        self.assertFalse(self.state('two')['ready'])
        self.db.execute("UPDATE kb_active_sale SET state='cancelled' WHERE id='test'")
        self.assertTrue(self.record(sale='two'))

    def test_cash_payment_is_separate_from_staff_attestation(self):
        self.country('UZ')
        self.new()
        self.assertTrue(self.record())
        self.assertTrue(self.reserve())
        self.assertTrue(self.state()['reconciled'])
        def payment(total):
            state=self.state()
            return self.db.execute(SQL['payment'],(*self.employee,'agency','test',str(state['revision']),
                          'v1:'+'d'*48,str(total),str(state['last_entry']))).fetchone()
        def collect(ident):
            self.db.execute("""INSERT INTO kb_fin_event(org,id,actor,kind,amount,sale,fingerprint,note)
            VALUES ('agency',?,'staff','collect',25000,'test','demo','')""",(ident,))
        def invite():
            return self.db.execute("""INSERT INTO kb_connect_invite(org,sale,id,actor,token_hash,token_cipher,expires)
            VALUES ('agency','test','invite','staff','t','v',unixepoch()+3600) RETURNING id""").fetchone()
        self.assertIsNone(payment(25000))
        collect('pay1')
        self.assertFalse(self.state()['reconciled'])
        self.assertIsNone(invite())
        self.assertIsNone(payment(50000))
        self.assertTrue(payment(25000))
        self.assertTrue(self.state()['reconciled'])
        self.assertEqual(self.state()['paid'],25000)
        self.assertIsNone(payment(25000))
        collect('pay2')
        self.assertFalse(self.state()['reconciled'])
        self.assertIsNone(invite())
        self.assertTrue(payment(50000))
        self.assertTrue(invite())
        self.assertEqual(self.db.execute("SELECT count(*) FROM kb_sale_portal_payment").fetchone()[0],2)
