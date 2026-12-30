"""Guarded decision journal, independent of the HTTP parser."""
from pathlib import Path
import json
import unittest
from uuid import uuid4
import test_master07_supply as source

SQL = {p.stem:p.read_text() for p in (Path(__file__).resolve().parents[1]/'src/fulfillment').glob('*.sql')}

def uid():
    return str(uuid4())

class ManagedOrders(unittest.TestCase):
    def setUp(self):
        self.f=source.SupplyOrders()
        self.f.setUp()
        self.addCleanup(self.f.doCleanups)
        self.db=self.f.db
        self.scope=(*self.f.buyer,self.f.departure)
        token=self.db.execute("SELECT token FROM kb_departure_member WHERE org='agency' AND uid='owner'").fetchone()[0]
        self.db.execute("""UPDATE kb_departure_ops SET payload=json_set(payload,
          '$.mode','iumrah','$.budgetMinor',300000,'$.currency','USD','$.tasks[0].memberToken',?,
          '$.tasks[0].route','iumrah','$.tasks[0].dueDay',?) WHERE departure=?""",(token,source.DAY-3,self.f.departure))
        self.db.execute("INSERT INTO kb_payout_sandbox VALUES ('agency','sandbox',1)")
        self.stock=self.f.product()
        self.assertIsNotNone(self.commit('limit',self.data(limitMinor=140000)))

    def get(self,sql):
        return [dict(r) for r in self.db.execute(SQL[sql],self.scope)]

    def data(self,**args):
        d=self.get('scope')[0]
        return {**{k:d[k] for k in ['uid','plan','book','changes','decision','serial','tenant']},**args}

    def commit(self,op,d,actor=None):
        return self.db.execute(SQL['commit'],(*(actor or self.scope),uid(),op,'a'*64,json.dumps(d))).fetchone()

    def hold(self,**kwargs):
        item=self.f.start(self.stock,**kwargs)
        item['quote'].update(paymentAt=source.START,depositMinor=1000,commitmentMinor=0)
        self.assertTrue(self.f.send(item))
        return item

    def line(self,item):
        return dict(id=item['id'],token=source.FP,revision=1,amount=item['quote']['totalMinor'],
                    due=False,fee=0,command=uid())

    def test_same_budget_two_devices_and_supplier_cannot_sign(self):
        d=self.data(limitMinor=90000)
        self.assertIsNone(self.commit('limit',d,(*self.f.vendor,self.f.departure)))
        self.assertIsNone(self.commit('limit',dict(d,limitMinor=300001)))
        self.assertTrue(self.commit('limit',d))
        self.assertIsNone(self.commit('limit',dict(d,limitMinor=45000)))
        self.assertEqual(self.get('scope')[0]['limitMinor'],90000)

    def test_old_supply_route_cannot_submit_or_record_manual(self):
        item=self.hold()
        self.assertFalse(self.f.send(self.f.change(item,'submit','pending')))
        self.assertFalse(self.f.send(self.f.start(action='record')))
        self.assertEqual(self.get('orders')[0]['status'],'held')

    def test_two_offers_commit_together_only_while_live(self):
        one,two=self.hold(),self.hold()
        d=self.data(orders=[self.line(one),self.line(two)])
        self.assertIsNone(self.commit('run',dict(d,orders=[self.line(one),dict(self.line(two),amount=2)])))
        self.assertEqual([v['status'] for v in self.get('orders')],['held','held'])
        self.assertTrue(self.commit('run',d))
        self.assertIsNone(self.commit('run',d))
        self.assertEqual([v['status'] for v in self.get('orders')],['pending','pending'])
        pending=json.loads(self.db.execute('SELECT data FROM kb_supply_order WHERE id=?',(one['id'],)).fetchone()[0])
        self.assertTrue(self.f.send(self.f.change(pending,'confirm','confirmed','ID-1')))
        self.assertFalse(any(x['confirmed'] for x in self.get('service')))
        self.assertEqual(self.get('scope')[0]['ready'],0)

    def test_revoked_managed_scope_cannot_use_earlier_holds(self):
        items=[self.hold(),self.hold()]
        event=self.data(orders=[self.line(item) for item in items])
        self.db.execute("UPDATE kb_pilot_scope SET revoked=1 WHERE mode='iumrah'")
        for action in ('approve','run'):
            self.assertFalse(self.commit(action,event))
        self.assertEqual([v['status'] for v in self.get('orders')],['held','held'])

    def test_expired_or_revoked_assignment_rolls_back(self):
        item=self.hold()
        event=self.data(orders=[self.line(item)])
        self.f.now+=901
        self.assertFalse(self.commit('run',event))
        self.f.now-=901
        self.db.execute("UPDATE kb_departure_ops SET payload=json_set(payload,'$.tasks[0].memberToken','old') WHERE departure=?",(self.f.departure,))
        self.assertFalse(self.commit('run',self.data(orders=[self.line(item)])))
        self.assertEqual(self.get('orders')[0]['status'],'held')

    def test_wrong_or_changed_decision_cannot_consume_held_offer(self):
        item=self.hold()
        before=self.data(orders=[self.line(item)])
        self.hold()
        self.assertFalse(self.commit('run',before))
        self.assertFalse(self.commit('run',self.data(orders=[dict(self.line(item),token='other')])))
        self.assertEqual([v['status'] for v in self.get('orders')],['held','held'])

    def test_documented_deferral_changes_balance_deadline_only(self):
        item=self.hold()
        self.assertTrue(self.commit('run',self.data(orders=[self.line(item)])))
        pending=json.loads(self.db.execute('SELECT data FROM kb_supply_order WHERE id=?',(item['id'],)).fetchone()[0])
        self.assertTrue(self.f.send(self.f.change(pending,'confirm','confirmed','ID-2')))
        invoice=uid()
        def insert(kind,revision,terms,day):
            payload=dict(id=invoice,number='INV-10',supplier='supplier',orderIDs=[item['id']],
                         channel='kepler',terms=terms,dueDay=day)
            self.db.execute("""INSERT INTO kb_pay_event(org,actor,id,revision,fingerprint,entity,
                kind,account,amount,fee,bank_ref,data)
                VALUES('agency','owner',?,?,?, ?,?,NULL,0,0,NULL,?)""",
                (uid(),revision,source.FP,invoice,kind,json.dumps(payload)))
        insert('invoice',1,'',source.DAY+3)
        self.assertEqual(self.get('orders')[0]['paymentAt'],source.START)
        insert('defer',2,'Accepted by both parties',source.DAY+7)
        row=self.get('orders')[0]
        self.assertEqual(row['depositMinor'],1000)
        self.assertEqual(row['paymentAt'],source.START+8*86400)
        self.assertEqual(row['paidMinor'],0)
