"""Master 09. Independent checks of the D1 cash bridge, without an external bank.

The tested boundary is the verified command journal. These tests append
synthetic events directly so that a missing guard cannot be masked by the API.
"""
import json
import sqlite3
import unittest
from uuid import uuid4

import test_finance04 as finance
import test_master05_close as stage


def uid():
    return str(uuid4())


class SupplierAccounting(unittest.TestCase):
    def setUp(self):
        self.close = stage.DepartureClose()
        self.close.setUp()
        self.addCleanup(self.close.doCleanups)
        self.db = self.close.db
        self.owner = self.close.owner[:3]
        self.payment = uid()

    def finance(self, key):
        args = self.owner + (('', '', '0') if key == 'entries' else ())
        return [dict(row) for row in self.db.execute(finance.SQL[key], args)]

    def pocket(self, account='bank'):
        return next(x for x in self.finance('pockets') if x['account']==account and x['currency']=='USD')

    def clock(self):
        return self.db.execute("SELECT revision FROM kb_fin_clock WHERE org='agency'").fetchone()[0]

    def post(self, kind, amount=0, *, actor='owner', account='bank', fee=0,
             ref=None, allocations=None, entity=None, ident=None, refunded=None):
        entity = entity or self.payment
        money = kind in ('hold', 'pay', 'refund')
        if account == 'bank' and kind in ('pay','refund') and ref is None:
            ref = uid()
        data = dict(id=entity,channel='kepler' if account=='bank' else 'manual',
                    amountMinor=amount,feeMinor=fee,
                    status='held' if kind in ('hold','reserve') else 'paid',
                    refunds=[],allocations=allocations or [])
        if refunded:
            data['_refundOrder'] = refunded
        ident = ident or uid()
        self.db.execute("""INSERT INTO kb_pay_event(org,actor,id,revision,fingerprint,entity,
          kind,account,amount,fee,bank_ref,data)
          SELECT 'agency',?,?,coalesce(max(revision),0)+1,?,?,?,?,?,?,?,?
          FROM kb_pay_event WHERE org='agency'""",
          (actor,ident,'f'*64,entity,kind,account if money else None,amount,fee,ref,json.dumps(data)))
        return ident

    def order(self, price):
        order = uid()
        data = dict(id=order,agency='agency',supplier=None,revision=1,status='recorded',
                    quote=dict(totalMinor=price,currency='USD'))
        self.db.execute("""INSERT INTO kb_supply_log(id,revision,org,actor,command,action,fingerprint,
          agency,departure,group_id,quantity,status,data)
          VALUES(?,1,'agency','owner',?,'record',?,'agency','D','one',1,'recorded',?)""",
          (order,order,'a'*64,json.dumps(data)))
        return order

    @staticmethod
    def line(order, amount, fee=0, refund=0):
        return dict(orderID=order,amountMinor=amount,_fee=fee,refundedMinor=refund)

    def test_reapplying_migration_preserves_open_hold_and_posted_expense(self):
        self.close.event('opening', 30000, target='bank')
        self.post('pay', 2000, fee=100, entity=uid())
        self.post('hold', 21000, fee=300)
        def state():
            return (self.clock(), self.pocket(), self.finance('entries'),
                    self.finance('totals'), list(self.db.execute('SELECT * FROM kb_pay_event ORDER BY seq')))
        before = state()
        migration = (finance.ROOT/'migrations/business21_payables.sql').read_text()
        self.db.executescript(migration)
        self.assertEqual(before, state())
        self.assertEqual(self.pocket()['pendingMinor'], 21300)
        self.assertEqual(self.finance('totals')[0]['expenseMinor'], 2100)
        self.post('pay', 21000, fee=300)
        self.assertEqual(self.pocket()['amountMinor'], 6600)
        self.assertEqual(self.pocket()['pendingMinor'], 0)

    def test_pending_payment_reserves_principal_and_fee_once(self):
        self.close.event('opening',30000,target='bank')
        start = self.clock()
        self.post('hold',21000,fee=300)
        self.assertEqual(self.clock(),start+1)
        self.assertEqual(self.pocket()['amountMinor'],30000)
        self.assertEqual(self.pocket()['pendingMinor'],21300)
        self.assertEqual(self.pocket()['pendingBookMinor'],21300)
        bank = next(x for x in self.finance('accounts') if x['id']=='bank')
        self.assertEqual(bank['pendingMinor'],21300)
        self.close.event('expense',8701,source='bank',ok=False)
        with self.assertRaises(sqlite3.IntegrityError):
            self.post('hold',8701,entity=uid())
        self.close.event('expense',8700,source='bank')
        self.post('pay',21000,fee=300)
        self.assertEqual(self.pocket()['amountMinor'],0)
        self.assertEqual(self.pocket()['pendingMinor'],0)
        self.assertEqual(self.finance('totals')[0]['expenseMinor'],30000)

    def test_reserved_balance_is_unavailable_to_an_online_family_refund(self):
        import test_master08_collection as collection
        capture = collection.Collection()
        capture.setUp()
        self.addCleanup(capture.doCleanups)
        self.db, self.close = capture.db, capture.f
        capture.settled()
        self.post('hold',40000,fee=500)
        capture.put('refundPending')
        ref = 'iu8.refund.'+capture.refund
        capture.put('refunded',refundedMinor=9501,bankReference=ref,ok=False)
        capture.put('refunded',refundedMinor=9500,bankReference=ref)
        self.assertEqual(self.pocket()['amountMinor'],40500)
        self.assertEqual(self.pocket()['pendingMinor'],40500)
        self.post('pay',40000,fee=500)
        self.assertEqual(self.pocket()['amountMinor'],0)
        self.assertEqual(self.close.money()['dueMinor'],0)

    def test_several_holds_remain_protected_while_settling_one(self):
        self.close.event('opening',50000,target='bank')
        self.post('hold',40000)
        other = uid()
        self.post('hold',9000,fee=100,entity=other)
        self.post('pay',40000)
        self.assertEqual(self.pocket()['pendingMinor'],9100)
        with self.assertRaises(sqlite3.IntegrityError):
            self.post('pay',901,entity=uid())
        self.post('pay',9000,fee=100,entity=other)
        self.assertEqual(self.pocket()['amountMinor'],900)
        self.assertEqual(self.pocket()['pendingMinor'],0)

    def test_nonowner_duplicate_reference_and_overdraft_rollback(self):
        self.close.event('opening',30000,target='bank')
        self.post('pay',17000,ref='BANK-123')
        clock = self.clock()
        for kwargs in [dict(actor='staff'),dict(ref='bank-123'),dict(fee=11000)]:
            with self.assertRaises(sqlite3.IntegrityError):
                self.post('pay',3000,entity=uid(),**kwargs)
        with self.assertRaises(sqlite3.IntegrityError):
            self.post('pay',1000)
        self.assertEqual(self.clock(),clock)
        self.assertEqual(self.pocket()['amountMinor'],13000)
        self.assertEqual(self.db.execute("SELECT COUNT(*) FROM kb_pay_event").fetchone()[0],1)

    def test_shared_advance_allocations_do_not_debit_twice(self):
        self.close.event('opening',50000,target='bank')
        first,second = self.order(10000),self.order(20000)
        self.assertEqual(self.finance('totals')[0]['payableMinor'],30000)
        self.post('pay',30000,fee=300)
        self.assertEqual(self.finance('groups')[0]['expenseMinor'],0)
        self.assertEqual(self.finance('totals')[0]['expenseMinor'],30300)
        line = self.line(first,10000,100)
        self.post('allocate',allocations=[line])
        self.assertEqual(self.finance('groups')[0]['expenseMinor'],10100)
        self.assertEqual(self.close.money()['payableMinor'],20000)
        self.post('allocate',allocations=[line,self.line(second,20000,200)])
        self.assertEqual(self.finance('groups')[0]['expenseMinor'],30300)
        self.assertEqual(self.close.money()['payableMinor'],0)
        self.assertEqual(self.pocket()['amountMinor'],19700)
        self.assertEqual([e['kind'] for e in self.finance('entries')],['supplierPayment','opening'])

    def test_refund_separate_from_customer_receivable(self):
        self.close.event('collect',50000,sale='test')
        order = self.order(25000)
        self.post('pay',25000,account='owner',allocations=[self.line(order,25000)])
        self.post('refund',10000,account='owner',refunded=order,
                  allocations=[self.line(order,25000,refund=10000)])
        self.assertEqual(self.pocket('owner')['amountMinor'],35000)
        t = self.finance('totals')[0]
        self.assertEqual((t['receivedMinor'],t['refundedMinor'],t['expenseMinor']),(50000,0,15000))
        day = self.finance('recent')[0]
        self.assertEqual((day['receivedMinor'],day['supplierRefundMinor'],day['refundedMinor']),(50000,10000,0))
        self.assertEqual(self.finance('groups')[0]['expenseMinor'],15000)
        self.assertEqual(self.finance('entries')[0]['kind'],'supplierRefund')
        self.assertEqual(self.close.money()['expenseMinor'],15000)
        self.assertEqual(self.close.money()['paidMinor'],50000)
        self.assertEqual(self.close.money()['dueMinor'],0)
        self.assertEqual(self.close.money()['refundedMinor'],0)
        for amount,entity in [(15001,self.payment),(10,uid())]:
            with self.assertRaises(sqlite3.IntegrityError):
                self.post('refund',amount,account='owner',entity=entity)
        self.assertEqual(self.pocket('owner')['amountMinor'],35000)

    def hybrid(self, unfinished=False):
        plan = self.close.plan
        plan['mode'] = 'hybrid'
        for task in plan['tasks']:
            task['route'] = 'iumrah' if task['component']=='hotel' else 'manual'
            if unfinished and task['component']=='cash':
                task['status'] = 'open'
        self.db.execute('UPDATE kb_departure_ops SET payload=?,revision=revision+1',(json.dumps(plan),))

    def test_hybrid_gather_refuses_to_lock_incomplete_duties(self):
        self.hybrid(unfinished=True)
        self.assertEqual(self.close.read()['openTasks'],1)
        self.assertFalse(self.close.post('gather'))

    def test_hybrid_close_requires_vendor_resolution_and_account_check(self):
        self.hybrid()
        self.close.event('opening',25000,target='bank')
        order = self.order(20000)
        self.close.ready()
        self.close.event('collect',50000,sale='test')
        self.close.count()
        self.close.attest()
        self.assertTrue(self.close.post('return'))
        self.assertTrue(self.close.read()['openOrders'])
        self.assertFalse(self.close.post('close'))
        self.post('pay',20000,fee=200,allocations=[self.line(order,20000,200)])
        self.assertFalse(self.close.read()['openOrders'])
        self.assertEqual(self.close.money()['uncounted'],1)
        self.assertFalse(self.close.post('close'))
        self.db.execute("""INSERT INTO kb_cash_audit(org,id,actor,account,at_seq,expected,actual,note,
            fingerprint,counts,differences) SELECT 'agency',?,'owner','bank',max(seq),4800,4800,
            'bank','checked','[]','[]' FROM kb_fin_event""",(uid(),))
        self.assertEqual(self.close.money()['uncounted'],0)
        self.assertFalse(self.close.post('close',totals=(50000,20000,30000)))
        self.assertTrue(self.close.post('close'))
        event = json.loads(self.close.read()['history'])[0]
        self.assertEqual((event['paidMinor'],event['expenseMinor'],event['profitMinor']),(50000,20200,29800))
