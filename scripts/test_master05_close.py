"""Real D1 statements, including writes through the older sales and ledger APIs."""
import json
from pathlib import Path
import sqlite3
import unittest
from uuid import uuid4

import test_master03_portal as portal

ROOT = Path(__file__).resolve().parents[1]
MIGRATIONS = ROOT / 'migrations'
SQL = {p.stem: p.read_text() for p in (ROOT / 'src/departure_close').glob('*.sql')}
BASE = "WITH a AS MATERIALIZED (" + SQL['scope'] + ") "
FIN = (ROOT / 'src/finance/post.sql').read_text()
SEALED = 'v1:' + 'ab'*40


class DepartureClose(unittest.TestCase):
    def setUp(self):
        self.f = f = portal.Portal()
        f.setUp()
        self.addCleanup(f.doCleanups)
        self.db = db = f.db
        db.executescript((MIGRATIONS / 'business16_customer_journey.sql').read_text())
        migration = (MIGRATIONS / 'business17_manual_departure.sql').read_text()
        for _ in range(2):
            db.executescript(migration)
        for script in ['business18_supplier.sql','business19_supply.sql','business20_collection.sql','business21_payables.sql','business22_fulfillment.sql','business23_channels.sql','business24_pilot.sql']:
            db.executescript((MIGRATIONS / script).read_text())
        db.execute("""UPDATE kb_planning SET payload=json_set(payload,'$.name','Comfort',
          '$.startDate',unixepoch()-978307200,'$.endDate',unixepoch()-978307200)""")
        token = db.execute("SELECT token FROM kb_departure_member WHERE uid='owner'").fetchone()[0]
        tasks = [dict(id=k, component=k, status='done', memberToken=token, assigneeID='owner',
                      groupID='one' if k == 'guide' else None)
                 for k in ('guide','flight','hotel','visa','transfer','cash')]
        self.plan = dict(mode='manual',groups=[dict(id='one',name='One',seats=50)], tasks=tasks)
        db.execute("""INSERT INTO kb_departure_ops VALUES('agency','D','departure',1,1,?,'owner',unixepoch())""",
                   (json.dumps(self.plan),))
        f.country('UZ')
        f.new()
        db.execute("INSERT INTO kb_scan_event(org,sale,slot,revision,kind,method) VALUES ('agency','test',1,2,'verified','manual')")
        self.assertTrue(f.record())
        self.assertTrue(f.reserve())
        self.owner = (*f.owner, 'agency', 'D')
        self.staff = (*f.employee, 'agency', 'D')

    def read(self, actor=None, prior=''):
        return self.db.execute(BASE+SQL['read'], (*(actor or self.owner),prior)).fetchone()

    def money(self):
        return json.loads(self.read()['financial'])

    def post(self, action, *, ident=None, reference='', amount='', witness=None, actor=None, totals=None):
        scope = actor or self.owner
        before = self.read(scope)
        if not before:
            return None
        values = ('','','')
        if action == 'close' and before['owner']:
            f = json.loads(before['financial'])
            paid, cost = f['paidMinor'], f['expenseMinor']
            values = totals or (paid,cost,paid-cost)
        params = (witness or before['witness'],ident or str(uuid4()),action,
                  'Statement A',amount,reference,'record',*values)
        return self.db.execute(BASE+SQL['post'], (*scope, *map(str,params))).fetchone()

    def event(self, kind, amount, *, sale='', group='', ref='', source='', target='', ok=True):
        revision = self.db.execute("SELECT revision FROM kb_fin_clock WHERE org='agency'").fetchone()[0]
        ident = str(uuid4())
        self.db.execute(FIN,(*self.owner[:3],str(revision),ident,kind,str(amount),sale,group,
                             ref,target,source,'Statement A','fixture'))
        self.assertEqual(self.db.execute("SELECT count(*) FROM kb_fin_event WHERE id=?",(ident,)).fetchone()[0],int(ok))
        return ident

    def attest(self):
        row = self.f.state()
        self.assertTrue(self.db.execute(portal.SQL['payment'],(*self.f.employee,'agency','test',
            str(row['revision']),SEALED,str(row['paid']),str(row['last_entry']))).fetchone())

    def count(self):
        balance = self.db.execute("SELECT sum(delta) FROM kb_fin_movement WHERE account='owner'").fetchone()[0]
        check = self.event('count',balance)
        self.db.execute("""INSERT INTO kb_cash_audit(org,id,actor,account,at_seq,expected,actual,note,fingerprint,counts,differences)
            SELECT org,id,actor,actor,seq,expected,amount,note,fingerprint,'[]','[]' FROM kb_fin_event WHERE id=?""",(check,))

    def ready(self):
        self.db.execute("""INSERT INTO kb_journey_group(org,departure,group_id,details,guide_binding,editor)
         SELECT org,departure,group_id,?,binding,'owner' FROM kb_journey_schedule""",(SEALED,))
        self.db.execute("""INSERT INTO kb_journey_person(org,departure,sale,slot,group_id,lodging,share,attendance,editor)
         VALUES ('agency','D','test',1,'one',?,1,'present','owner')""",(SEALED,))
        for kind in ('ticket','voucher','visa'):
            self.db.execute("""INSERT INTO kb_journey_document(org,departure,sale,slot,kind,version,pages,cipher,editor)
                VALUES ('agency','D','test',1,?,1,1,?,'owner')""",(kind,'v2:'+'ab'*48))
        summary = self.read()
        for name in ('people','travelers','verified','assigned','present','tickets','vouchers','visas','groups'):
            self.assertEqual(summary[name],1,name)
        self.assertEqual(len(json.loads(summary['meetings'])),1)
        for name in ('missingGuide','missingService','issues','openTasks','unassigned','stale'):
            self.assertEqual(summary[name],0,name)
        self.assertTrue(self.post('gather'))
        self.assertTrue(self.post('depart'))

    def test_debt_invoice_settlement_and_independent_return(self):
        self.ready()
        self.event('collect',40000,sale='test')
        bill = self.event('invoice',15000,group='D')
        self.event('settle',5000,ref=bill,source='owner')
        self.event('expense',2500,group='D',source='owner')
        self.assertTrue(self.post('return'))
        self.assertEqual(self.read()['phase'],'returned')
        self.assertEqual(self.db.execute('SELECT share FROM kb_journey_person').fetchone()[0],0)
        self.assertIsNone(self.db.execute('SELECT guide_binding FROM kb_journey_group').fetchone()[0])
        f = self.money()
        self.assertEqual((f['paidMinor'],f['expenseMinor'],f['payableMinor']),(40000,7500,10000))
        self.assertEqual(f['saleIDs'], ['test'])
        self.assertEqual(f['invoices'],[dict(id=bill,note='Statement A',remainingMinor=10000)])
        self.assertEqual(f['debts'],[dict(saleID='test',dueMinor=10000)])
        self.assertFalse(self.post('close'))
        self.event('settle',10000,ref=bill,source='owner')
        self.count()
        self.attest()
        self.assertFalse(self.money()['openInvoices'])
        self.assertFalse(self.post('close'))   # family debt alone
        self.event('collect',10000,sale='test')
        self.assertEqual(self.money()['review'],1)
        self.assertFalse(self.post('close'))
        self.attest()
        self.assertEqual(self.money()['uncounted'],1)
        self.assertFalse(self.post('close'))
        self.count()
        self.assertFalse(self.money()['uncounted'])
        more = self.event('invoice',5000,group='D')
        self.assertFalse(self.post('close'))   # unpaid invoice alone
        self.event('cancel',0,ref=more)
        self.assertFalse(self.post('close',totals=(51000,17500,33500)))
        self.assertTrue(self.post('close'))
        first = json.loads(self.read()['history'])[0]
        self.assertEqual((first['paidMinor'],first['expenseMinor'],first['profitMinor']),(50000,17500,32500))
        self.assertEqual(self.read()['phase'],'closed')
        self.event('expense',1,source='owner',group='D',ok=False)
        self.event('invoice',1,group='D',ok=False)
        self.event('refund',1,sale='test',source='owner',ok=False)
        self.assertTrue(self.post('reopen'))
        self.event('expense',500,source='owner',group='D')
        self.count()
        self.assertTrue(self.post('close'))
        history = json.loads(self.read()['history'])
        self.assertEqual(history[0]['profitMinor'],32000)
        self.assertEqual(history[2],first)

    def test_admin_scope_idempotency_and_reassignment(self):
        self.assertIsNone(self.read(self.staff))
        self.assertIsNone(self.read((*self.owner[:2],'wrong','D')))
        self.assertTrue(self.post('dispute',ident='bill',reference='test',amount=400))
        self.assertFalse(self.post('dispute',ident='bill',reference='test',amount=400))
        self.assertFalse(self.post('refundDue',amount=20,reference='other'))
        self.assertEqual(self.read(prior='bill')['prior'],'record')
        self.db.execute("UPDATE kb_invitation SET role='admin',version=version+1 WHERE member='staff'")
        staff = self.read(self.staff,'bill')
        self.assertIsNone(staff['financial'])
        self.assertIsNone(staff['prior'])
        self.assertEqual(json.loads(staff['history']),[])
        self.assertFalse(self.post('resolve',reference='bill',actor=self.staff))
        self.assertFalse(self.post('refundDue',amount=200,actor=self.staff))
        self.assertTrue(self.post('gather',actor=self.staff))
        before = self.read(self.staff)
        self.db.execute("UPDATE kb_invitation SET role='operator',version=version+1 WHERE member='staff'")
        self.assertIsNone(self.read(self.staff))
        self.assertFalse(self.db.execute(BASE+SQL['post'],(*self.staff,before['witness'],'x','depart',
                          'test','','','hash','','','')).fetchone())
        self.assertTrue(self.post('resolve',reference='bill'))
        self.assertFalse(self.post('resolve',reference='bill'))
        for operation in ('DELETE FROM kb_close_event',"UPDATE kb_close_event SET note='replace'"):
            with self.assertRaises(sqlite3.IntegrityError):
                self.db.execute(operation)

    def test_issue_refund_pending_handover_and_witness(self):
        self.ready()
        self.assertTrue(self.post('return'))
        self.event('collect',50000,sale='test')
        self.attest()
        self.count()
        stale = self.read()['witness']
        self.event('grant',0,target='staff')
        handover = self.event('handover',1000,target='staff')
        self.assertEqual(self.money()['pendingCash'],1)
        self.assertFalse(self.post('close'))
        self.event('cancel',0,ref=handover)
        self.assertFalse(self.post('close',witness=stale))
        self.assertTrue(self.post('refundDue',ident='issue',amount=300,reference='test'))
        self.assertFalse(self.post('close'))
        self.event('refund',300,sale='test',source='owner')
        self.assertTrue(self.post('resolve',reference='issue'))
        self.assertEqual(self.money()['refundedMinor'],300)
        self.assertEqual(self.money()['dueMinor'],300)
        self.assertFalse(self.post('close'))
        self.event('collect',300,sale='test')
        self.attest()
        self.count()
        self.assertTrue(self.post('close'))

    def test_stale_clocks_and_old_endpoints(self):
        self.f.new('hold')
        old = self.read()['witness']
        self.db.execute("UPDATE kb_departure_ops SET revision=revision+1")
        self.assertFalse(self.post('gather',witness=old))
        self.assertFalse(self.post('return'))
        self.ready()
        for sql in (
            "UPDATE kb_planning SET revision=revision+1",
            """UPDATE kb_departure_ops SET payload=json_set(payload,'$.mode','hybrid')""",
            """UPDATE kb_departure_ops SET payload=json_remove(payload,'$.tasks[0]')""",
            "UPDATE kb_journey_person SET group_id='another'",
            "UPDATE kb_active_traveler SET data='other' WHERE sale='test'",
            "UPDATE kb_active_sale SET party=2 WHERE id='test'",
            "UPDATE kb_active_sale SET state='reserved' WHERE id='hold'",
            "INSERT INTO kb_active_sale SELECT org,'shadow',actor,group_id,group_revision,product_id,title,category,start_day,deadline_day,party,unit_minor,capacity,revision,'draft',contact,changed FROM kb_active_sale WHERE id='test'"
        ):
            self.assertFalse(self.db.execute(sql+' RETURNING 1').fetchone(),sql)
        self.assertTrue(self.db.execute("UPDATE kb_active_sale SET state='cancelled' WHERE id='hold' RETURNING id").fetchone())
        old = self.read()['witness']
        self.db.execute("UPDATE kb_journey_person SET attendance='present'")
        self.assertFalse(self.post('return',witness=old))
        self.assertTrue(self.post('return'))
        self.assertFalse(self.db.execute("UPDATE kb_journey_person SET share=1 RETURNING share").fetchone())
        self.assertTrue(self.db.execute("UPDATE kb_active_traveler SET document=NULL WHERE sale='test' RETURNING 1").fetchone())

    def test_worker_sql_limits_and_required_services(self):
        if hasattr(self.db, 'setlimit'):
            self.db.setlimit(sqlite3.SQLITE_LIMIT_COMPOUND_SELECT, 5)
            self.db.setlimit(sqlite3.SQLITE_LIMIT_FUNCTION_ARG, 32)
        self.ready()
        self.assertTrue(self.post('return'))
        self.assertFalse(self.post('close'))
        self.assertEqual(self.money()['saleIDs'], ['test'])

    def test_explicit_duty_and_included_tasks_for_every_used_group(self):
        self.db.execute("""INSERT INTO kb_journey_person(org,departure,sale,slot,group_id,lodging,share,attendance,editor)
         VALUES ('agency','D','test',1,'one',?,0,'present','owner')""", (SEALED,))
        self.assertEqual(self.read()['missingService'], 0)
        self.db.execute("""UPDATE kb_planning SET payload=json_set(payload,
             '$.product.mealPlan','Breakfast','$.product.ziyaratPlan','Included')""")
        self.assertEqual(self.read()['missingService'], 1)
        duty = self.plan['tasks'][0]
        for kind in ['meal','ziyarat']:
            self.plan['tasks'].append(dict(duty,id=kind,component=kind,groupID='one'))
        self.db.execute("UPDATE kb_departure_ops SET payload=?,revision=revision+1",(json.dumps(self.plan),))
        self.assertEqual(self.read()['missingService'], 0)
        self.db.execute("""UPDATE kb_departure_ops SET payload=json_set(payload,
             '$.tasks[0].memberToken','retired'),revision=revision+1""")
        self.assertEqual(self.read()['missingGuide'], 1)
        self.assertEqual(self.read()['unassigned'], 1)

    def test_mode_and_role_limits(self):
        self.db.execute("""UPDATE kb_departure_ops SET payload=json_set(payload,'$.mode','hybrid')""")
        self.assertFalse(self.post('gather'))
        self.assertFalse(self.post('refundDue',amount=500))
        self.db.execute("""UPDATE kb_departure_ops SET payload=json_set(payload,'$.mode','manual')""")
        self.db.execute("""UPDATE kb_invitation SET role='admin',version=version+1 WHERE member='staff'""")
        self.ready()
        self.assertTrue(self.post('return',actor=self.staff))
        self.event('collect',50000,sale='test')
        self.attest()
        self.count()
        self.assertFalse(self.post('close',actor=self.staff))
        self.assertTrue(self.post('close'))
        self.assertFalse(self.post('reopen',actor=self.staff))
        self.assertEqual(len(json.loads(self.read(self.staff)['history'])),3)


if __name__ == '__main__':
    unittest.main()
