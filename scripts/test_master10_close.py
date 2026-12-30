"""Isolate the D1 managed lifecycle at the supplier proof and gate boundary.

Only the two upstream supplier projections are controlled in this in-memory
fixture. The roster, membership, document pins, postings, cash audits, lifecycle
SQL and guards are the same statements used by the Worker.
"""
import json
import sqlite3
import unittest
from uuid import uuid4

import test_master05_close as lifecycle


class ManagedDeparture(unittest.TestCase):
    def setUp(self):
        c = self.close = lifecycle.DepartureClose()
        c.setUp()
        self.addCleanup(c.doCleanups)
        db = self.db = c.db
        if hasattr(db, 'setlimit'):
            db.setlimit(sqlite3.SQLITE_LIMIT_FUNCTION_ARG, 32)
            db.setlimit(sqlite3.SQLITE_LIMIT_COMPOUND_SELECT, 5)
        db.executescript("""
          DROP VIEW kb_fulfillment_gate;
          DROP VIEW kb_fulfillment_proof;
          CREATE TABLE kb_fulfillment_gate(org,departure,ready,revision);
          CREATE TABLE kb_fulfillment_proof(org,departure,group_id,component,proof);
          INSERT INTO kb_fulfillment_gate VALUES('agency','D',0,1),('other','D',1,2),('agency','E',1,3);
          UPDATE kb_planning SET payload=json_set(payload,'$.product.mealPlan','Breakfast',
                     '$.product.ziyaratPlan','Included');
        """)
        day = db.execute('SELECT (unixepoch()+10800)/86400').fetchone()[0]
        self.plan = dict(c.plan,mode='iumrah',budgetMinor=100000,currency='USD')
        self.plan['tasks'] = [dict(c.plan['tasks'][0],id=str(uuid4()),component=k,route='iumrah',
                                   serviceDay=day,dueDay=day-1,title=k)
                              for k in ('guide','flight','hotel','transfer','meal','visa','ziyarat')]
        self.assertTrue(self.save())
        db.execute("""INSERT INTO kb_journey_group(org,departure,group_id,details,guide_binding,editor)
          SELECT org,departure,group_id,?,binding,'owner' FROM kb_journey_schedule""",(lifecycle.SEALED,))
        db.execute("""INSERT INTO kb_journey_person(org,departure,sale,slot,group_id,lodging,share,attendance,editor)
          VALUES ('agency','D','test',1,'one',?,1,'unknown','owner')""",(lifecycle.SEALED,))

    def save(self):
        return self.db.execute("""UPDATE kb_departure_ops SET payload=?,revision=revision+1
            WHERE org='agency' AND departure='D' RETURNING revision""",(json.dumps(self.plan),)).fetchone()

    def supplier(self, ready):
        self.db.execute("""UPDATE kb_fulfillment_gate SET ready=?,revision=revision+1
                          WHERE org='agency' AND departure='D'""",(int(ready),))

    def issue(self, kind, version=1):
        self.assertIsNotNone(self.db.execute("""INSERT INTO kb_journey_document(org,departure,sale,slot,
              kind,version,pages,cipher,editor) VALUES('agency','D','test',1,?,?,1,?,'owner') RETURNING version""",
              (kind,version,'v2:'+'ab'*48)).fetchone())

    def prepare(self):
        self.supplier(True)
        for component,kind in [('flight','ticket'),('hotel','voucher'),('visa','visa')]:
            self.db.execute("INSERT INTO kb_fulfillment_proof VALUES('agency','D','one',?,'confirmed')",
                            (component,))
            self.issue(kind)
        self.assertTrue(self.close.read()['managedReady'])

    def test_tasks_cannot_substitute_for_supply_or_documents(self):
        c = self.close
        self.assertTrue(c.read()['tasksFinished'])
        self.assertFalse(c.read()['managedReady'])
        self.assertFalse(c.post('gather'))
        self.assertFalse(c.post('regroup'))
        self.supplier(True)
        self.assertFalse(c.post('gather'))
        self.prepare()
        self.plan['tasks'][1]['memberToken']='retired'
        self.assertTrue(self.save())
        self.assertEqual(c.read()['unassigned'],1)
        self.assertFalse(c.post('gather'))

    def test_complete_managed_trip_and_close(self):
        c = self.close
        self.prepare()
        self.assertTrue(c.post('gather'))
        self.assertFalse(c.post('depart'))
        self.db.execute("UPDATE kb_journey_person SET attendance='present'")
        self.supplier(False)
        self.assertFalse(c.post('depart'))
        self.supplier(True)
        self.assertTrue(c.post('depart'))
        self.assertFalse(c.post('regroup'))
        self.assertTrue(c.post('return'))
        self.assertFalse(c.post('close'))
        c.event('collect',50000,sale='test')
        c.event('expense',7000,group='D',source='owner')
        c.attest()
        self.assertFalse(c.post('close'))
        c.count()
        self.assertTrue(c.post('close'))
        self.assertEqual(json.loads(c.read()['history'])[0]['profitMinor'],43000)
        self.assertFalse(c.post('regroup'))
        self.assertTrue(c.post('reopen'))
        self.assertEqual(c.read()['phase'],'returned')

    def test_revocation_new_approval_and_reassignment(self):
        c = self.close
        self.prepare()
        old = c.read()['witness']
        self.supplier(True)
        self.assertFalse(c.post('gather',witness=old))
        self.db.execute("""INSERT INTO kb_journey_document_log(org,departure,sale,slot,kind,version,action,actor)
                          VALUES('agency','D','test',1,'ticket',1,'revoke','owner')""")
        self.assertEqual(c.read()['tickets'],0)
        self.assertFalse(c.post('gather'))
        self.issue('ticket',2)
        self.db.execute("UPDATE kb_invitation SET role='admin',version=version+1 WHERE member='staff'")
        self.assertTrue(c.post('gather',actor=c.staff))
        self.assertFalse(c.post('regroup',actor=c.staff))
        self.assertIsNone(c.read(c.staff)['financial'])
        self.plan['mode']='manual'
        self.assertIsNone(self.save())
        self.plan['mode']='iumrah'
        self.assertTrue(c.post('regroup'))
        self.assertEqual(c.read()['phase'],'planned')
        self.assertEqual(json.loads(c.read()['history'])[0]['action'],'regroup')
        self.assertEqual(len(json.loads(c.read(c.staff)['history'])),1)
        self.assertTrue(self.save())
        self.assertTrue(c.post('gather'))

    def test_changed_proof_resets_ticket_count_for_same_traveler(self):
        self.prepare()
        self.assertTrue(self.close.post('gather'))
        self.db.execute("UPDATE kb_journey_person SET attendance='present'")
        self.db.execute("UPDATE kb_fulfillment_proof SET proof='reissued' WHERE component='flight'")
        counts = self.close.read()
        self.assertEqual((counts['tickets'],counts['visas'],counts['vouchers']),(0,1,1))
        self.assertFalse(self.close.post('depart'))
        self.issue('ticket',2)
        self.assertTrue(self.close.post('depart'))


class ManagedIntegration(unittest.TestCase):
    """Use the actual service, decision, document, and financial projections together."""

    def test_seven_services_need_funding_and_audited_final_ledger(self):
        import test_master10_documents as documents
        import test_master09_cash as cash

        journal = cash.SupplierAccounting()
        journal.setUp()
        self.addCleanup(journal.doCleanups)
        c, db = journal.close, journal.db
        upstream = documents.GroupDocuments()
        upstream.db = db
        db.execute("UPDATE kb_org SET legal='verified' WHERE id='agency'")
        db.execute("UPDATE kb_company_verification SET status='verified' WHERE org='agency'")
        db.execute("INSERT INTO kb_org VALUES('hotel','staff','supplier','h','Hotel','hotel',1,'verified')")
        db.execute("""UPDATE kb_planning SET payload=json_set(payload,
          '$.product.mealPlan','Breakfast','$.product.ziyaratPlan','Included','$.product.makkahNights',1)""")
        plan = dict(c.plan,mode='iumrah',budgetMinor=100000,currency='USD')
        services = ('guide','flight','hotel','transfer','meal','visa','ziyarat')
        plan['tasks'] = [dict(c.plan['tasks'][0],id=str(uuid4()),component=k,route='iumrah',
                              serviceDay=24000,dueDay=23999,title=k) for k in services]
        self.assertTrue(db.execute("""UPDATE kb_departure_ops SET payload=?,revision=revision+1
                WHERE org='agency' AND departure='D' RETURNING revision""",(json.dumps(plan),)).fetchone())
        db.execute("""INSERT INTO kb_fulfillment_event(org,departure,revision,id,actor,action,
                fingerprint,payload) VALUES('agency','D',1,?,'owner','limit',?,?)""",
                   (str(uuid4()), 'c'*64, json.dumps(dict(limitMinor=70000))))
        lines = []
        for component in services:
            item = upstream.order(component)
            item['quote'].update(paymentAt=999999999,depositMinor=100,commitmentMinor=100)
            upstream.change(item)
            lines.append(journal.line(item['id'],200))
        self.assertEqual(db.execute('SELECT count(*) FROM kb_fulfillment_proof').fetchone()[0],7)
        db.execute("""INSERT INTO kb_journey_person(org,departure,sale,slot,group_id,lodging,share,attendance,editor)
            VALUES ('agency','D','test',1,'one',?,1,'present','owner')""",(lifecycle.SEALED,))
        self.assertFalse(c.read()['managedReady'])
        self.assertEqual(c.money()['payableMinor'],1400)
        c.event('opening',10000,target='bank')
        journal.post('pay',1400,allocations=lines)
        self.assertTrue(c.read()['managedReady'])
        db.execute("""INSERT INTO kb_journey_group(org,departure,group_id,details,guide_binding,editor)
          SELECT org,departure,group_id,?,binding,'owner' FROM kb_journey_schedule""",(lifecycle.SEALED,))
        self.assertFalse(c.post('gather'))  # funding alone cannot issue documents
        for kind in ('ticket','voucher','visa'):
            db.execute("""INSERT INTO kb_journey_document(org,departure,sale,slot,kind,version,pages,cipher,editor)
                VALUES ('agency','D','test',1,?,1,1,?,'owner')""",(kind,'v2:'+'ab'*48))
        self.assertTrue(c.post('gather'))
        self.assertTrue(c.post('depart'))
        self.assertTrue(c.post('return'))
        c.event('collect',50000,sale='test')
        c.attest()
        c.count()
        self.assertFalse(c.post('close'))  # bank audit is independent of the cash count
        db.execute("""INSERT INTO kb_cash_audit(org,id,actor,account,at_seq,expected,actual,note,
              fingerprint,counts,differences) SELECT 'agency',?,'owner','bank',max(seq),8600,8600,'test',?,'[]','[]'
              FROM kb_fin_event""",(str(uuid4()),'a'*64))
        self.assertTrue(c.post('close'))
        self.assertEqual(json.loads(c.read()['history'])[0]['profitMinor'],48600)
