"""CAS checks on the deployed D1 payables insert, independent of the HTTP layer."""
import json
from pathlib import Path
import unittest
from uuid import uuid4
import test_master09_cash as base

def uid():
    return str(uuid4())

SQL = {p.stem: p.read_text() for p in (Path(__file__).resolve().parents[1]/'src/payables').glob('*.sql')}

class PayablesGuard(unittest.TestCase):
    def setUp(self):
        self.f=f=base.SupplierAccounting()
        f.setUp()
        self.addCleanup(f.doCleanups)
        self.db=f.db
        self.owner=f.owner
        self.order=f.order(1000)
        self.supplier='local:'+self.order

    def prepare(self,number='B-09'):
        row=self.db.execute(SQL['read'],self.owner).fetchone()
        order=self.db.execute(SQL['orders'],self.owner).fetchone()
        map_id=uid()
        return dict(id=map_id,kind='invoice',amount=0,fee=0,revision=row['revision'],
                    witness={self.order:[order['_orderSeq'],order['_book']]},
                    data=dict(id=map_id,number=number,channel='manual',orderIDs=[self.order],
                              supplier=self.supplier,dueDay=25000))

    def commit(self,cmd,who=None):
        return self.db.execute(SQL['commit'],(who or self.owner)+(json.dumps(cmd),'a'*64)).fetchone()

    def test_unchanged_invoice_line_cannot_be_double_billed(self):
        first=self.prepare()
        stale=self.prepare('other')
        self.assertTrue(self.commit(first))
        self.assertIsNone(self.commit(stale))
        self.assertIsNone(self.commit(self.prepare('another number')))
        self.assertEqual(self.db.execute('SELECT count(*) FROM kb_pay_billed').fetchone()[0],1)

    def test_seat_and_order_clock_checked_again_at_commit(self):
        cmd=self.prepare()
        cmd['witness'][self.order][1]+=1
        self.assertIsNone(self.commit(cmd))
        cmd=self.prepare()
        cmd['witness'][self.order][0]+=1
        self.assertIsNone(self.commit(cmd))
        self.assertIsNone(self.commit(self.prepare(),self.f.close.staff[:3]))
        self.assertTrue(self.commit(self.prepare()))

    def test_enrollment_alone_does_not_allow_unverified_partner(self):
        cmd=self.prepare()
        self.db.execute("INSERT INTO kb_payout_sandbox VALUES ('agency','test',1)")
        cmd['tenant']='test'
        cmd['data']['channel']='kepler'
        self.assertIsNone(self.commit(cmd))
        self.assertFalse(self.db.execute('SELECT 1 FROM kb_pay_event').fetchall())
