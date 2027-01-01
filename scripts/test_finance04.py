"""Run the actual D1 statements against the native session, company and sale schemas."""
import sqlite3
import tempfile
from concurrent.futures import ThreadPoolExecutor
from threading import Barrier
import unittest
import uuid
from pathlib import Path
import test_active_sale as active
from test_native_business_onboarding import hashed

ROOT = Path(__file__).resolve().parents[1]
SQL = {p.stem: p.read_text() for p in (ROOT / 'src/finance').glob('*.sql')}


class Finance04(unittest.TestCase):
    def setUp(self):
        self.fixture = f = active.ActiveSaleSQL()
        f.setUp()
        self.addCleanup(f.doCleanups)
        self.db = f.db
        self.owner, self.staff, self.second = f.a, f.b, f.c
        for sale, actor in [('A', f.a), ('B', f.b)]:
            f.new(sale, actor, party=2, cap=50)
            f.contact(sale, 1, actor)
            f.traveler(sale, 2, 1, actor)
            f.traveler(sale, 3, 2, actor)
            self.assertEqual(f.reserve(sale, 4, actor), [(sale,)])
        self.db.executescript((ROOT/'migrations/business13_finance.sql').read_text())
        for n in (14,15,16,17,18,19,20,21,22,23,24):
            self.db.executescript(next((ROOT/'migrations').glob(f'business{n}_*.sql')).read_text())
        self.db.row_factory = sqlite3.Row

    def read(self, key, actor=None, sale='', group='', offset=0, org='agency'):
        args = [*(actor or self.owner), org]
        if key in ('entries', 'sales', 'pending'):
            args += [sale, group, str(offset)]
        return [dict(r) for r in self.db.execute(SQL[key], args)]

    def rev(self):
        return self.db.execute('SELECT coalesce((SELECT revision FROM kb_fin_clock WHERE org="agency"),0)').fetchone()[0]

    def post(self, kind, amount=0, actor=None, sale='', group='', ref='', target='', source='',
             note='', ident=None, expected=None, ok=True, org='agency'):
        ident = ident or str(uuid.uuid4())
        old = self.rev()
        fields = [str(old if expected is None else expected), ident, kind, str(amount), sale, group, ref, target, source, note]
        fingerprint = hashed(str(fields))
        args = [*(actor or self.owner), org]
        self.db.execute(SQL['post'], (*args, *fields, fingerprint))
        result = self.db.execute(SQL['receipt'], (*args, ident)).fetchone()
        self.assertEqual(self.rev(), old + int(ok), kind)
        if ok:
            self.assertIsNotNone(result)
            self.assertEqual(result['fingerprint'], fingerprint)
        return ident

    def balance(self):
        return {a['id']:(a['balanceMinor'],a['pendingMinor']) for a in self.read('accounts')}

    def test_two_live_connections_race_to_fulfill_one_request(self):
        req=self.post('request',1500,self.staff,sale='B')
        rev=self.rev()
        self.db.commit()
        with tempfile.TemporaryDirectory() as tmp:
            file=Path(tmp)/'race.db'
            with sqlite3.connect(file) as clone:
                self.db.backup(clone)
            clone.close()
            ready=Barrier(2)
            def take(lease):
                db=sqlite3.connect(file,timeout=10)
                db.execute("PRAGMA foreign_keys=ON")
                try:
                    fields=[str(rev),str(uuid.uuid4()),'collect','1500','B','',req,'','','']
                    ready.wait(timeout=5)
                    with db:
                        db.execute("BEGIN IMMEDIATE")
                        db.execute(SQL['post'],(*lease,'agency',*fields,hashed(str(fields))))
                        return db.execute('SELECT changes()').fetchone()[0]
                finally:
                    db.close()
            with ThreadPoolExecutor(max_workers=2) as pool:
                self.assertEqual(sorted(pool.map(take,[self.owner,self.second])),[0,1])
            db=sqlite3.connect(file)
            try:
                self.assertEqual(db.execute("SELECT paid FROM kb_fin_sale WHERE id='B'").fetchone()[0],1500)
                self.assertEqual(db.execute("SELECT count(*) FROM kb_fin_pending").fetchone()[0],0)
                self.assertEqual(db.execute("SELECT revision FROM kb_fin_clock WHERE org='agency'").fetchone()[0],rev+1)
            finally:
                db.close()

    def test_owner_receipt_installment_refund_and_replay(self):
        rev = self.rev()
        receipt = self.post('collect', 7000, sale='A')
        self.post('collect', 7000, sale='A', ident=receipt, expected=rev, ok=False)
        self.post('collect', 9000, sale='A', ident=receipt, ok=False)
        self.post('collect', 5000, sale='A', actor=self.second, expected=rev, ok=False)
        self.post('bankReceipt', 13001, sale='A', note='statement', ok=False)
        self.post('bankReceipt', 13000, sale='A', note='statement')
        self.post('collect', 1, sale='A', ok=False)
        self.assertEqual(self.read('sales', sale='A')[0]['dueMinor'], 0)
        self.post('refund', 7001, sale='A', source='owner', note='error', ok=False)
        self.post('refund', 2000, sale='A', source='bank', note='error')
        self.assertEqual(self.read('sales', sale='A')[0]['paidMinor'], 18000)
        self.assertEqual(self.read('sales', sale='A')[0]['dueMinor'], 2000)
        rows=self.db.execute(active.scope_sql('SELECT s.id,s.group_id'), (*self.owner,'agency')).fetchall()
        self.assertEqual([(r['id'],r['cash_paid'],r['cash_due']) for r in rows],[('A',18000,2000)])
        self.assertEqual(self.balance(), {'owner':(7000,0),'bank':(11000,0)})
        self.assertEqual(self.read('totals')[0]['receivedMinor'], 20000)
        self.assertEqual(self.read('totals')[0]['refundedMinor'], 2000)
        self.assertEqual(self.read('groups')[0]['dueMinor'], 22000)
        self.assertEqual(self.read('groups')[0]['paidCount'], 0)
        self.assertEqual(len(self.read('entries', sale='A')), 3)
        self.assertEqual(self.fixture.get('A')[0]['cash_paid'], 18000)

    def test_request_fulfillment_same_sale_amount_and_version(self):
        self.post('collect', 2000, self.staff, sale='B', ok=False)
        req = self.post('request', 6000, self.staff, sale='B')
        self.assertEqual(self.fixture.get('B', self.staff)[0]['cash_requested'], 6000)
        self.post('request', 2000, self.staff, sale='B', ok=False)
        self.post('collect', 6000, sale='B', ok=False)
        self.post('bankReceipt', 6000, sale='B', note='external', ok=False)
        self.post('collect', 6001, sale='B', ref=req, ok=False)
        self.post('collect', 6000, sale='A', ref=req, ok=False)
        self.post('collect', 6000, sale='B', ref=req)
        self.post('cancel', ref=req, ok=False)
        self.post('collect', 6000, sale='B', ref=req, ok=False)
        self.assertEqual(self.read('pending'), [])
        self.assertEqual(self.fixture.get('B', self.staff)[0]['cash_due'], 14000)
        self.assertIsNone(self.fixture.get('B', self.staff)[0]['cash_requested'])
        self.assertEqual(self.balance()['owner'], (6000,0))

    def test_request_cancel_has_no_effect_and_frees_sale(self):
        req = self.post('request', 1000, self.staff, sale='B')
        self.post('cancel', actor=self.staff, ref=req)
        self.post('collect', 1000, sale='B', ref=req, ok=False)
        self.assertEqual(self.read('pending'), [])
        self.assertEqual(self.read('totals')[0]['receivedMinor'], 0)
        self.post('collect', 1000, sale='B')
        self.assertEqual(self.read('entries', sale='B')[1]['kind'], 'cancel')

    def assign_staff(self, mask):
        version = self.db.execute("SELECT version FROM kb_invitation WHERE id='invite'").fetchone()[0]
        receipt = self.fixture.runq('TEAM_CHANGE_SET', ('agency', 'invite', str(version), str(mask), '1'))
        self.assertEqual(receipt[0]['dutyMask'], mask)

    def checkout(self, sale):
        sql = (ROOT / 'src/collection/read.sql').read_text()
        return self.db.execute(sql, (*self.staff, 'agency', sale)).fetchone()

    def test_finance_follows_explicit_duties_even_when_storage_role_is_unchanged(self):
        self.post('policy', target='hybrid')
        for mask in range(1, 32):
            with self.subTest(mask=mask):
                self.assign_staff(mask)
                sales, cashier = bool(mask & 2), bool(mask & 8)
                access = self.read('access', self.staff)
                self.assertEqual(bool(access), sales or cashier)
                self.assertEqual(bool(self.checkout('B')), sales)
                self.assertIsNone(self.checkout('A'))
                self.assertEqual([x['id'] for x in self.read('sales', self.staff)], ['B'] if sales else [])
                if access:
                    self.assertFalse(access[0]['owner'])
                    self.assertEqual(access[0]['cashier'], cashier)
                    self.assertEqual(access[0]['canRequest'], sales)
                    self.assertTrue(access[0]['canCollect'])
                    own_row = next(m for m in self.read('members', self.staff) if m['id'] == 'staff')
                    self.assertEqual(own_row['role'], access[0]['role'])
                    if not sales:
                        self.assertEqual(own_row['role'], 'viewer')
                self.assertFalse(self.read('totals', self.staff))
                self.assertFalse(self.read('groups', self.staff))
                self.assertFalse(self.read('recent', self.staff))

    def test_demoted_seller_cannot_cancel_old_request_or_see_it_outside_cashier_policy(self):
        self.assign_staff(2)
        req = self.post('request', 500, self.staff, sale='B')
        self.assign_staff(12)
        self.assertFalse(self.read('pending', self.staff))
        self.post('cancel', actor=self.staff, ref=req, ok=False)
        self.post('policy', target='cashier')
        self.assertEqual(self.read('pending', self.staff)[0]['id'], req)
        self.post('cancel', actor=self.staff, ref=req, ok=False)
        self.post('cancel', ref=req)

    def test_cashier_with_other_duties_cannot_use_an_old_sale_or_hide_custody(self):
        self.post('policy', target='managers')
        self.assign_staff(2)
        self.post('collect', 300, self.staff, sale='B')
        self.assign_staff(4)
        self.assertFalse(self.read('entries', self.staff))
        self.post('request', 200, self.staff, sale='B', ok=False)
        self.post('collect', 200, self.staff, sale='B', ok=False)
        req = self.post('request', 1500, sale='A')
        for mask in (9, 12, 24):
            self.assign_staff(mask)
            self.assertFalse(self.read('access', self.staff)[0]['canCollect'])
            self.assertIsNone(self.checkout('A'))
            self.post('collect', 1500, self.staff, sale='A', ref=req, ok=False)
            self.post('collect', 500, self.staff, sale='B', ok=False)
            self.post('request', 500, self.staff, sale='B', ok=False)
            self.post('expense', 100, self.staff, source='staff', note='cost', ok=False)
            self.post('deposit', 100, self.staff, ok=False)
        self.post('policy', target='hybrid')
        self.assign_staff(9)
        # A partial request may be collected in cash. Online checkout must cover the full due.
        self.assertFalse(self.checkout('A')['canCreate'])
        self.post('cancel', ref=req)
        req = self.post('request', 20000, sale='A')
        self.assertTrue(self.checkout('A')['canCreate'])
        self.assertFalse(self.checkout('A')['owner'])
        self.assertIsNone(self.checkout('B'))
        self.post('collect', 20000, self.staff, sale='A', ref=req)
        self.assertIsNone(self.checkout('A'))
        self.post('revoke', target='staff')
        self.assertFalse(self.read('access', self.staff))
        self.assertIsNone(self.checkout('B'))
        self.post('recoverCash', 20300, source='staff', note='Collected by owner')
        self.assertEqual(self.balance()['staff'], (0, 0))

    def test_cashier_role_confined_to_requests_and_revoked_on_role_change(self):
        self.post('policy', target='cashier')
        self.db.execute("UPDATE kb_invitation SET role='viewer',version=version+1 WHERE member='staff'")
        self.assertEqual(self.read('access',self.staff), [])
        self.post('grant', target='staff')
        self.assertEqual(self.read('access',self.staff)[0]['cashier'], 1)
        self.assertEqual(self.fixture.runq('FAST_LIST', user=self.staff)[0]['cashierAssigned'],1)
        self.assertEqual(self.read('sales',self.staff), [])
        req=self.post('request', 1500, sale='A')
        self.assertEqual([s['id'] for s in self.read('sales',self.staff)], ['A'])
        self.post('collect', 1500, self.staff, sale='A', ref=req)
        self.post('collect', 500, self.staff, sale='A', ok=False)
        self.assertEqual(self.read('sales',self.staff), [])
        self.assertEqual(self.read('accounts',self.staff)[0]['balanceMinor'],1500)
        self.post('revoke',target='staff')
        self.assertEqual(self.fixture.runq('FAST_LIST', user=self.staff)[0]['cashierAssigned'],0)
        self.assertEqual(self.read('access',self.staff), [])
        self.post('grant',target='staff')
        self.db.execute("UPDATE kb_invitation SET role='operator',version=version+1 WHERE member='staff'")
        self.assertEqual(self.read('access',self.staff)[0]['cashier'],0)
        self.assertEqual(self.balance()['staff'],(1500,0))

    def test_transfer_reserves_funds_until_recipient_confirms(self):
        self.post('policy',target='managers')
        self.post('collect', 5000, self.staff, sale='A',ok=False)
        self.post('collect', 5000, self.staff, sale='B')
        hand=self.post('handover', 3000, self.staff, target='owner')
        self.assertEqual(self.balance()['staff'], (5000,3000))
        self.post('handover', 2001, self.staff,target='owner',ok=False)
        self.post('accept',actor=self.staff,ref=hand,ok=False)
        self.post('accept',ref=hand)
        self.post('accept',ref=hand,ok=False)
        self.assertEqual(self.balance()['staff'], (2000,0))
        self.assertEqual(self.balance()['owner'], (3000,0))
        hand=self.post('handover', 1000,self.staff,target='owner')
        self.post('cancel',ref=hand)
        self.post('accept',ref=hand,ok=False)
        self.post('deposit', 2000)
        self.assertEqual(self.balance(),{'bank':(2000,0),'owner':(1000,0),'staff':(2000,0)})
        self.assertEqual(self.read('totals')[0]['receivedMinor'],5000)
        self.assertEqual(self.read('sales',sale='B')[0]['dueMinor'],15000)

    def test_revocation_custody_and_shift_boundary(self):
        self.post('policy',target='managers')
        self.post('collect',5000,self.staff,sale='B')
        self.assertEqual(self.read('shift',self.staff)[0]['incomingMinor'],5000)
        self.post('count',4990,self.staff,note='short')
        hand=self.post('handover',2000,self.staff,target='owner')
        self.post('recoverCash',3000,source='staff',note='received',ok=False)
        self.db.execute("UPDATE kb_invitation SET revoked=unixepoch() WHERE member='staff'")
        self.assertEqual(self.read('shift',self.staff),[])
        self.assertEqual(next(r['canRecover'] for r in self.read('accounts') if r['id']=='staff'),1)
        self.post('recoverCash',3001,source='staff',note='received',ok=False)
        self.post('recoverCash',3000,source='staff',ok=False)
        self.post('recoverCash',3000,source='staff',note='received')
        self.post('accept',ref=hand)
        self.assertEqual(self.balance()['staff'],(0,0))
        self.assertEqual(self.read('shift')[0]['incomingMinor'],5000)
        self.post('count',4970,note='short')
        self.post('deposit',1000)
        shift=self.read('shift')[0]
        self.assertIsNotNone(shift.pop('since'))
        self.assertEqual(shift,dict(openingMinor=5000,incomingMinor=0,outgoingMinor=1000,expectedMinor=4000))
        self.assertEqual(self.read('totals')[0]['receivedMinor'],5000)

    def test_cash_reservation_cannot_be_spent_or_refunded(self):
        self.post('grant', target='staff')
        self.post('collect',5000,sale='A')
        self.post('handover',4000,target='staff')
        self.post('refund',2000,source='owner',sale='A',note='refund',ok=False)
        self.post('expense',2000,source='owner',note='flight',ok=False)
        self.post('deposit',2000,ok=False)
        self.post('deposit',1000)
        self.assertEqual(self.balance()['owner'],(4000,4000))

    def test_supplier_payables_and_settlement(self):
        self.post('opening',40000,target='bank',note='verified')
        self.post('opening',40000,target='bank',note='again',ok=False)
        self.post('invoice',10000,group='OTHER',note='hotel',ok=False)
        inv=self.post('invoice',10000,group='GROUP',note='hotel 23')
        self.assertEqual(self.read('totals')[0]['payableMinor'],10000)
        self.post('settle',7000,ref=inv,source='bank')
        self.assertEqual(self.read('pending')[0]['amountMinor'],3000)
        self.assertEqual(self.read('pending')[0]['expectedMinor'],10000)
        self.post('settle',3001,ref=inv,source='bank',ok=False)
        self.post('cancel',ref=inv,ok=False)
        self.post('settle',3000,ref=inv,source='bank')
        self.post('settle',1,ref=inv,source='bank',ok=False)
        self.post('expense',1000,source='bank',group='GROUP',note='bus')
        inv=self.post('invoice',7500,note='duplicate')
        self.post('cancel',ref=inv)
        self.assertEqual(self.read('totals')[0]['payableMinor'],0)
        self.assertEqual(self.read('totals')[0]['receivedMinor'],0)
        self.assertEqual(self.read('groups')[0]['expenseMinor'],11000)
        self.assertEqual(self.read('totals')[0]['expenseMinor'],11000)
        self.assertEqual(self.balance()['bank'],(29000,0))

    def test_cash_count_covers_accumulated_receipts_above_single_transaction_limit(self):
        self.post('opening',500000000,target='owner',note='prior balance')
        self.post('collect',1000,sale='A')
        self.post('count',500001000)
        self.assertEqual(self.read('shift')[0]['openingMinor'],500001000)
        self.assertEqual(self.read('totals')[0]['receivedMinor'],1000)

    def test_reconciliation_immutable_log(self):
        self.post('count',0)
        self.post('collect',5000,sale='A')
        self.post('count',4900,ok=False)
        self.post('count',4900,note='Short by one dollar')
        self.assertEqual(self.read('entries')[0]['expectedMinor'],5000)
        self.assertEqual(self.balance()['owner'],(5000,0))
        for sql in ['DELETE FROM kb_fin_event','UPDATE kb_fin_event SET amount=0']:
            with self.assertRaises(sqlite3.IntegrityError):self.db.execute(sql)
        self.assertEqual(self.db.execute('PRAGMA foreign_key_check').fetchall(), [])

    def test_membership_tenant_device_and_finance_isolation(self):
        self.post('opening',5000,target='bank',note='internal')
        self.post('grant',target='staff',actor=self.staff,ok=False)
        self.post('policy',target='hybrid',actor=self.staff,ok=False)
        self.post('expense',200,note='internal',source='bank',actor=self.staff,ok=False)
        self.post('opening',5000,target='owner',actor=self.staff,note='internal',ok=False)
        self.post('request',100,sale='A',actor=self.staff,ok=False)
        self.post('bankReceipt',500,sale='B',note='bank reference')
        self.assertEqual(self.read('entries',self.staff)[0]['note'],'')
        self.assertEqual(len(self.read('entries',self.staff)),1)
        self.assertEqual(self.read('groups',self.staff),[])
        self.assertEqual(self.read('totals',self.staff),[])
        self.assertEqual([s['id'] for s in self.read('sales',self.staff)],['B'])
        self.assertEqual(self.read('sales',self.staff,sale='A'),[])
        self.assertEqual(self.read('sales',group='OTHER'),[])
        self.db.execute("INSERT INTO kb_org(id,owner,request_key,initial_hash,name,slug) VALUES ('other','staff','x','x','Other','other')")
        self.post('collect',500,self.staff,org='other',sale='A',ok=False)
        self.assertEqual(self.read('entries',self.staff,org='other'),[])
        wrong=(self.second[0],self.owner[1])
        for role in (wrong,self.staff):
            self.post('collect',500,role,sale='A',ok=False)
        self.db.execute("UPDATE kb_invitation SET revoked=unixepoch() WHERE member='staff'")
        for key in ('access','entries','pending','accounts','groups','sales','members','totals'):
            self.assertEqual(self.read(key,self.staff),[])
        self.post('request',500,self.staff,sale='B',ok=False)
        self.db.execute("UPDATE kb_org SET legal='suspended' WHERE id='agency'")
        self.assertEqual(self.read('access'),[])
        self.post('collect',500,sale='A',ok=False)

    def test_provisional_manager_cannot_approve_finances(self):
        self.db.execute("""INSERT INTO kb_draft(org,payload,version) VALUES('agency','{"ownerPending":true}',1)""")
        self.assertEqual(self.read('access')[0]['owner'],0)
        self.assertEqual(self.read('totals'),[])
        self.post('policy',target='hybrid',ok=False)
        self.post('grant',target='staff',ok=False)
        self.post('collect',500,sale='A',ok=False)

    def test_unreserved_sale_and_sandbox_do_not_enter_receipts(self):
        self.db.execute("INSERT INTO kb_active_pay VALUES('agency','A','tenant',4000,'{}')")
        self.fixture.new('draft',self.owner)
        self.post('collect',500,sale='draft',ok=False)
        self.assertEqual(self.read('totals')[0]['receivedMinor'],0)
        self.assertEqual(self.read('groups')[0]['count'],2)
        self.assertEqual(self.read('groups')[0]['totalMinor'],40000)

    def test_over_fifty_operations_have_stable_pages_and_full_totals(self):
        for _ in range(53):self.post('collect',1,sale='A')
        page=self.read('entries')
        self.assertEqual(len(page),51)
        more=self.read('entries',offset=50)
        self.assertEqual(len(more),3)
        self.assertEqual(page[50],more[0])
        self.assertEqual(self.read('totals')[0]['receivedMinor'],53)
        self.assertEqual(self.read('groups')[0]['dueMinor'],39947)

if __name__ == '__main__':
    unittest.main()
