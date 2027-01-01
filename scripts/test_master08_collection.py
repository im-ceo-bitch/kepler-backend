"""Exercise deployed SQLite statements with independent device leases and cash entries."""
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import sqlite3
import tempfile
from threading import Barrier
import unittest
from uuid import uuid4

import test_master05_close as base
from test_identity_sql import FUTURE, PAST

ROOT = Path(__file__).resolve().parents[1]
SQL = {p.stem:p.read_text() for p in (ROOT/'src/collection').glob('*.sql')}
TENANT = str(uuid4())


class Collection(unittest.TestCase):
    def setUp(self):
        self.f = f = base.DepartureClose()
        f.setUp()
        self.addCleanup(f.doCleanups)
        self.db = f.db
        self.db.executescript((ROOT/'migrations/business20_collection.sql').read_text())
        self.db.execute("INSERT INTO kb_collection_sandbox VALUES('agency',?,1)",(TENANT,))
        self.owner = (*f.owner[:3], 'test')
        self.staff = (*f.staff[:3], 'test')
        self.uid = str(uuid4())
        self.intent = str(uuid4())
        self.session = str(uuid4())
        self.dispute = str(uuid4())
        self.refund = str(uuid4())
        self.credit = 'iu8.capture.' + self.intent

    def read(self, actor=None):
        return self.db.execute(SQL['read'], actor or self.owner).fetchone()

    def build(self, state, actor=None, command=None, rev=None, **patch):
        s = self.read(actor)
        d = json.loads(s['data']) if s['data'] else dict(
            id=self.uid, revision=0, tenant=TENANT, amountMinor=s['total']-s['paid'],
            onlineMinor=0, refundedMinor=0, postings=[], returns=[], country='UZ',contract={'id':self.uid})
        credit, debit = d['onlineMinor'], d['refundedMinor']
        custom = 'postings' in patch
        d.update(revision=d['revision']+1, status=state)
        if state=='open':
            d.update(intent=self.intent, session=self.session, tokenHash='a'*64, expiresAt=s['now']+300)
        d.update(patch)
        value = d['onlineMinor']-credit-d['refundedMinor']+debit
        if state=='refunded' and value<0 and 'reducedMinor' not in patch:
            d['reducedMinor']=s['reductionMinor']-value
        if value and not custom:
            d['capturedMinor']=d['amountMinor']
            ref=d.get('bankReference')
            if value<0 and 'returns' not in patch:
                key = self.refund if state=='refunded' else self.dispute
                d['returns'].append(dict(id=key,revision=1,
                    kind='refund' if key==self.refund else 'dispute',
                    status='succeeded' if key==self.refund else 'debited', amountMinor=-value))
            elif value>0 and credit>0 and 'returns' not in patch:
                for item in d['returns']:
                    if item['id']==self.dispute:
                        item.update(revision=2,status='recovered')
            d['postings'].append(dict(statement=str(uuid4()),reference=ref,source='test',
              sha256='a'*64, occurredAt='2026-04-28T06:00:00Z',amountMinor=abs(value),
              direction='credit' if value>0 else 'debit'))
        return (*(actor or self.owner), json.dumps(d),command or str(uuid4()),'fp',str(rev or s['revision']))

    def put(self, state, *, ok=True, **kwargs):
        args = self.build(state, **kwargs)
        hit = self.db.execute(SQL['commit'],args).fetchone()
        self.assertEqual(bool(hit), ok, (state, args[4]))
        return args

    def opened(self, **changes):
        self.put('preparing')
        return self.put('open', **changes)

    def settled(self, n=50000):
        self.opened()
        self.put('captured')
        self.put('settled', onlineMinor=n, bankReference=self.credit)

    def test_advance_and_online_balance_with_statement_once(self):
        # Three family members, $1,500 per traveler, $3,000 cash.
        self.db.execute("UPDATE kb_active_sale SET party=3, unit_minor=150000 WHERE id='test'")
        for slot in (2,3):
            self.db.execute("INSERT INTO kb_active_traveler VALUES ('agency','test',?,'verified',NULL,3)",(slot,))
        self.assertTrue(self.f.f.record(version=self.read()['revision'], amount=450000))
        mid = self.f.event('collect',300000,sale='test')
        s = self.read()
        self.assertEqual((s['total'],s['paid'],s['canCreate']),(450000,300000,1))
        self.assertEqual(json.loads(s['receipts'])[0]['id'],mid)
        self.opened()
        self.put('review')
        self.assertEqual(self.read()['paid'],300000)
        self.put('captured')
        self.assertEqual(self.read()['paid'],300000)
        args=self.put('settled', onlineMinor=150000, bankReference=self.credit)
        self.assertFalse(self.db.execute(SQL['commit'],args).fetchone())
        prior=self.db.execute(SQL['prior'],(*self.owner,args[5])).fetchone()
        self.assertEqual((prior['uid'], prior['fingerprint']),('owner','fp'))
        self.put('settled')
        self.assertEqual(len(json.loads(self.read()['receipts'])),1)
        self.assertEqual(self.f.money()['dueMinor'],0)
        self.assertEqual(self.f.money()['paidMinor'],450000)
        self.assertFalse(self.f.money()['reconcile'])
        self.assertEqual(dict(self.db.execute("SELECT account,book FROM kb_cash_pocket")),
                         dict(owner=300000,bank=150000))
        self.assertFalse(self.f.f.state()['reconciled'])
        self.f.attest()
        self.assertTrue(self.f.f.state()['reconciled'])

    def test_historical_cash_wins_over_stale_checkout(self):
        stale=self.build('preparing')
        self.f.event('collect',43000,sale='test')
        self.assertFalse(self.db.execute(SQL['commit'],stale).fetchone())
        self.put('preparing',amountMinor=50000,ok=False)
        self.put('preparing')
        for kind in ('request','bankReceipt','collect'):
            self.f.event(kind,1,sale='test',ok=False)
        self.f.event('refund',300,sale='test',source='owner',ok=False)
        self.put('review')
        self.f.event('collect',7000,sale='test',ok=False)
        self.put('failed')
        self.f.event('collect',7000,sale='test')
        self.assertEqual(self.read()['paid'],50000)
        self.put('open',ok=False)

    def test_settlement_requires_a_new_verified_reference_and_lease(self):
        self.opened()
        self.put('settled',onlineMinor=50000,ok=False)
        self.put('settled',onlineMinor=50000,bankReference='?',ok=False)
        self.put('settled',onlineMinor=49999,bankReference=self.credit,ok=False)
        self.put('captured',onlineMinor=50000,bankReference=self.credit,ok=False)
        self.put('settled',onlineMinor=50000,bankReference=self.credit,intent=str(uuid4()),ok=False)
        old=self.build('review',actor=self.staff)
        self.db.execute("UPDATE kb_invitation SET revoked=unixepoch() WHERE member='staff'")
        self.assertFalse(self.db.execute(SQL['commit'],old).fetchone())
        self.assertIsNone(self.read(self.staff))
        self.assertEqual(self.read()['paid'],0)

    def test_no_second_checkout_or_cross_tenant_binding(self):
        self.put('preparing',tenant=str(uuid4()),ok=False)
        self.opened()
        self.put('review',id=str(uuid4()),ok=False)
        self.put('review',tenant=str(uuid4()),ok=False)
        self.put('review',intent=str(uuid4()),ok=False)
        self.put('review',amountMinor=49000,ok=False)
        self.db.execute("INSERT INTO kb_active_pay VALUES('agency','test',?,0,'{}')",(TENANT,))
        self.assertEqual(self.read()['legacy'],0)
        self.assertFalse(self.read((*self.owner[:2],'other','test')))
        self.assertFalse(self.read((self.owner[0],self.staff[1],'agency','test')))
        for cmd in ('DELETE FROM kb_collection_log', "UPDATE kb_collection_log SET data='{}'"):
            with self.assertRaises(sqlite3.IntegrityError):
                self.db.execute(cmd)

    def test_legacy_plan_wins(self):
        self.db.execute("INSERT INTO kb_active_pay VALUES('agency','test',?,0,'{}')",(TENANT,))
        self.assertEqual(self.read()['legacy'],1)
        self.assertEqual(self.read()['canCreate'],0)
        self.put('preparing',ok=False)

    def test_token_renewal_and_start_fence(self):
        self.opened(expiresAt=1)
        def lookup(token):
            return self.db.execute(SQL['public'],(self.uid,token)).fetchone()
        self.assertFalse(lookup('b'*64))
        self.assertEqual(lookup('a'*64)['id'],'test')
        self.put('open',session=str(uuid4()),tokenHash='b'*64)
        self.assertFalse(lookup('a'*64))
        self.assertTrue(lookup('b'*64))
        self.put('open',session=str(uuid4()),tokenHash='c'*64,ok=False)
        self.db.execute('UPDATE kb_collection_sandbox SET enabled=0')
        self.assertFalse(lookup('b'*64))
        self.put('review',ok=False)

    def test_expired_checkout_started_cannot_rotate(self):
        self.opened(expiresAt=1)
        self.db.execute('INSERT INTO kb_collection_start VALUES(?,?,1)',(self.uid,self.session))
        self.put('open',session=str(uuid4()),tokenHash='b'*64,ok=False)

    def test_refund_and_lost_dispute_recovery_are_monotone(self):
        self.settled()
        self.put('refundPending')
        self.put('refunded',refundedMinor=8000,bankReference='iu8.refund.'+self.refund,actor=self.staff,ok=False)
        self.put('refunded',refundedMinor=8000,bankReference='iu8.refund.'+self.refund)
        self.assertEqual(self.f.money()['dueMinor'],0)
        self.assertEqual(self.f.money()['refundedMinor'],8000)
        self.put('refunded',refundedMinor=7000,bankReference='iu8.dispute.'+self.dispute,ok=False)
        self.put('settled',onlineMinor=58000,bankReference='iu8.dispute.'+self.dispute,ok=False)
        self.put('dispute')
        self.assertEqual(self.f.money()['dueMinor'],0)
        self.put('reversed',refundedMinor=12000,bankReference='iu8.dispute.'+self.dispute)
        self.assertEqual(self.f.money()['dueMinor'],4000)
        self.put('settled',onlineMinor=54000,bankReference='iu8.recovery.'+self.dispute)
        self.assertEqual(self.f.money()['dueMinor'],0)
        self.assertEqual(self.f.money()['paidMinor'],42000)
        self.assertFalse(self.f.money()['reconcile'])
        self.assertEqual(dict(self.db.execute("SELECT account,book FROM kb_cash_pocket")),dict(bank=42000))
        self.assertEqual(json.loads(self.read()['receipts']),[])
        self.put('refunded',refundedMinor=62000,bankReference='STMT-5',ok=False)
        self.f.event('refund',1,sale='test',source='bank',ok=False)

    def test_currency_pocket_and_statement_guard(self):
        self.f.event('collect',30000,sale='test')
        self.settled(20000)
        self.f.event('refund',5000,sale='test',source='owner')
        self.f.event('refund',30000,sale='test',source='bank',ok=False)
        self.put('refunded',refundedMinor=5000,bankReference='stmt-1',ok=False)
        self.f.event('expense',18000,source='bank',group='D')
        self.put('refundPending')
        self.put('refunded',refundedMinor=5000,bankReference='iu8.refund.'+self.refund,ok=False)
        self.assertEqual(self.f.money()['paidMinor'],45000)
        self.assertTrue(self.f.read()['openPayments'])

    def test_bank_reference_conflicts_with_manual_post(self):
        eid=self.f.event('bankReceipt',100,sale='test')
        self.db.execute("""INSERT INTO kb_cash_book(org,id,currency,native_minor,bank_ref)
          VALUES('agency',?,'USD',100,?)""",(eid,self.credit.upper()))
        self.opened()
        self.put('settled',onlineMinor=49900,bankReference=self.credit,ok=False)
        self.assertEqual(self.read()['paid'],100)

    def test_checkout_rechecks_live_duties_on_commit_and_replay(self):
        def assign(mask):
            self.db.execute("""INSERT INTO kb_team_assignment(org,invitation_id,version,mask,explicit_duties,issuer)
                SELECT org,id,version+1,?,1,'owner' FROM kb_invitation
                WHERE org='agency' AND member='staff' AND revoked IS NULL""", (mask,))

        assign(2)
        request = self.build('preparing', actor=self.staff)
        assign(4)
        self.assertFalse(self.read(self.staff))
        self.assertFalse(self.db.execute(SQL['commit'], request).fetchone())
        assign(2)
        accepted = self.put('preparing', actor=self.staff)
        replay = (*self.staff, accepted[5])
        self.assertTrue(self.db.execute(SQL['prior'], replay).fetchone())
        refresh = self.build('open', actor=self.staff)
        for mask in (9, 12, 8):
            assign(mask)
            self.assertFalse(self.read(self.staff))
            self.assertFalse(self.db.execute(SQL['prior'], replay).fetchone())
            self.assertFalse(self.db.execute(SQL['commit'], refresh).fetchone())
        self.assertEqual(json.loads(self.read()['data'])['status'], 'preparing')

    def test_cashier_needs_full_live_request_and_active_grant(self):
        self.db.execute("UPDATE kb_invitation SET role='viewer',version=version+1 WHERE member='staff'")
        self.f.event('policy',0,target='cashier')
        self.f.event('grant',0,target='staff')
        self.assertFalse(self.read(self.staff))
        small=self.f.event('request',1000,sale='test')
        self.assertFalse(self.read(self.staff)['canCreate'])
        self.put('preparing',actor=self.staff,ok=False)
        self.f.event('cancel',0,ref=small)
        large=self.f.event('request',50000,sale='test')
        self.put('preparing',actor=self.staff)
        self.put('open',actor=self.staff)
        self.f.event('cancel',0,ref=large,ok=False)
        self.f.event('collect',50000,sale='test',ref=large,ok=False)
        self.put('settled',onlineMinor=50000,bankReference=self.credit)
        self.assertIsNone(self.read()['request_id'])
        self.assertEqual(self.read()['paid'],50000)
        self.assertEqual(self.read(self.staff)['canRefresh'],0)
        self.f.event('revoke',0,target='staff')
        self.assertFalse(self.read(self.staff))

    def test_close_waits_for_review_and_closed_is_fenced(self):
        self.f.ready()
        self.settled()
        self.assertTrue(self.f.post('return'))
        self.f.attest()
        self.db.execute("""INSERT INTO kb_cash_audit(org,id,actor,account,at_seq,expected,actual,note,
            fingerprint,counts,differences) SELECT 'agency',?,'owner','bank',max(seq),50000,50000,
            'bank','checked','[]','[]' FROM kb_fin_event""",(str(uuid4()),))
        self.put('dispute')
        self.assertTrue(self.f.read()['openPayments'])
        self.assertFalse(self.f.post('close'))
        self.put('settled')
        self.assertFalse(self.f.read()['openPayments'])
        self.assertTrue(self.f.post('close'))
        self.assertEqual(self.read()['canRefresh'],0)
        self.put('refundPending',ok=False)
        self.assertTrue(self.f.post('reopen'))
        self.put('refundPending')

    def test_bank_replay_from_two_devices_posts_exactly_once(self):
        self.opened()
        self.db.execute("""INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at)
           VALUES('desktop',123456,?,?,?)""",(PAST,FUTURE,PAST))
        self.db.execute("""INSERT INTO iumrah_client_devices(id,pilgrim_id,installation_id,secret_hash,
           created_at,first_seen_at,last_seen_at,is_primary)
           VALUES('mac',123456,'install3','proof3',?,?,?,0)""",(PAST,PAST,PAST))
        self.db.execute("""INSERT INTO iumrah_client_session_bindings(session_id,token_hash,pilgrim_id,device_id,
           created_at,last_seen_at) VALUES('desk','desktop',123456,'mac',?,?)""",(PAST,PAST))
        desktop=('desktop','install3:proof3','agency','test')
        args = [self.build('settled', onlineMinor=50000, bankReference=self.credit, actor=a)
                for a in (self.owner,desktop)]
        self.db.commit()
        with tempfile.TemporaryDirectory() as path:
            filename=Path(path)/'agency.db'
            copy=sqlite3.connect(filename)
            self.db.backup(copy)
            copy.close()
            gate=Barrier(2)
            def post(q):
                conn=sqlite3.connect(filename, isolation_level=None)
                try:
                    conn.execute("PRAGMA foreign_keys=ON")
                    gate.wait(timeout=10)
                    return bool(conn.execute(SQL['commit'],q).fetchall())
                finally:
                    conn.close()
            with ThreadPoolExecutor(2) as pool:
                self.assertEqual(sorted(pool.map(post,args)),[False,True])
            copy=sqlite3.connect(filename)
            try:
                self.assertEqual(copy.execute("SELECT paid FROM kb_fin_sale").fetchone(),(50000,))
                self.assertEqual(copy.execute("SELECT count(*) FROM kb_cash_book").fetchone(),(1,))
            finally:
                copy.close()

    def test_postings_are_append_only_and_bound_to_booking(self):
        self.opened()
        self.put('review',contract=dict(id='other'),ok=False)
        self.put('review',external=['phantom'],ok=False)
        self.put('review',accountID='wrong',ok=False)
        self.put('settled',onlineMinor=50000,bankReference=self.credit,postings=[],ok=False)
        self.put('settled',onlineMinor=50000,bankReference=self.credit,actor=self.staff,ok=False)
        self.put('settled',onlineMinor=50000,bankReference=self.credit)
        current=json.loads(self.read()['data'])
        current['postings'][0]['source']='changed'
        self.put('settled',postings=current['postings'],ok=False)
        self.put('settled',postings=[],ok=False)
        self.assertEqual(self.read()['paid'],50000)
        self.assertFalse(self.read()['blocked'])
        self.put('settled',issue='CHECK_REQUIRED')
        self.assertTrue(self.read()['blocked'])
        self.put('settled',issue=None)
        self.assertFalse(self.read()['blocked'])

    def test_dispute_recovery_cannot_unlock_another_open_return(self):
        self.settled()
        self.put('reversed',refundedMinor=4000,bankReference='iu8.dispute.'+self.dispute)
        current=json.loads(self.read()['data'])
        self.assertTrue(self.read()['blocked'])
        returns=current['returns']
        returns[0].update(status='won', revision=2)
        self.put('settled',returns=returns)
        self.assertTrue(self.read()['blocked'])
        self.assertTrue(self.f.read()['openPayments'])
        returns.append(dict(kind='refund',status='approved',amountMinor=900,id=self.refund,revision=1))
        self.put('refundPending',returns=returns)
        returns[0].update(status='recovered',revision=3)
        self.put('settled',onlineMinor=54000,bankReference='iu8.recovery.'+self.dispute,returns=returns)
        self.assertTrue(self.read()['blocked'])
        self.assertTrue(self.f.read()['openPayments'])
        self.put('settled',returns=[],ok=False)
        returns[1].update(status='failed',revision=2)
        self.put('settled',returns=returns)
        self.assertFalse(self.read()['blocked'])
        self.assertFalse(self.f.read()['openPayments'])

    def test_cash_portion_cannot_refund_processor_money(self):
        self.f.event('collect',1000,sale='test')
        self.settled(49000)
        self.f.event('refund',1001,sale='test',source='bank',ok=False)
        self.f.event('refund',1000,sale='test',source='owner')
        self.f.event('refund',1,sale='test',source='bank',ok=False)
        self.assertEqual(self.read()['paid'],49000)
        self.assertEqual(self.f.money()['dueMinor'],1000)

    def test_journal_collision_rolls_every_leg_back(self):
        self.opened()
        self.db.execute("""CREATE TRIGGER fail_book BEFORE INSERT ON kb_cash_book
                          BEGIN SELECT RAISE(ABORT,'fixture conflict'); END;""")
        with self.assertRaises(sqlite3.IntegrityError):
            self.put('settled', onlineMinor=50000, bankReference=self.credit)
        self.assertEqual(self.read()['paid'],0)
        self.assertEqual(json.loads(self.read()['data'])['status'],'open')
        self.assertEqual(self.db.execute('SELECT count(*) FROM kb_fin_event').fetchone()[0],0)

    def test_final_dispute_loss_requires_bank_evidence(self):
        self.settled()
        case = dict(id=self.dispute,kind='dispute',status='lost',amountMinor=10000,revision=2)
        self.put('dispute',returns=[case])
        self.assertTrue(self.read()['blocked'])
        self.assertEqual(self.read()['paid'],50000)
        self.put('reversed',refundedMinor=10001,bankReference='iu8.dispute.'+self.dispute,
                 returns=[case],ok=False)
        self.put('reversed',refundedMinor=10000,bankReference='iu8.dispute.'+self.dispute,
                 returns=[case])
        self.assertFalse(self.read()['blocked'])
        self.assertEqual(self.read()['paid'],40000)
        self.assertEqual(self.f.money()['dueMinor'],10000)

    def test_voluntary_price_reduction_affects_every_balance_once(self):
        self.f.event('collect',30000,sale='test')
        self.settled(20000)
        self.put('refundPending',reducedMinor=8000)
        self.assertEqual(self.read()['reductionMinor'],0)
        self.assertEqual(self.f.money()['totalMinor'],50000)
        ref='iu8.refund.'+self.refund
        for insufficient in (None,0,2000):
            self.put('refunded',refundedMinor=8000,reducedMinor=insufficient,bankReference=ref,ok=False)
        self.put('refunded',refundedMinor=8000,reducedMinor=8000,bankReference=ref)
        self.put('refunded')
        snapshot=self.read()
        self.assertEqual((snapshot['total'],snapshot['reductionMinor'],snapshot['paid']),(50000,8000,42000))
        self.assertEqual(self.f.money()['totalMinor'],42000)
        self.assertEqual(self.f.money()['debts'],[])
        for query in ('sales','groups'):
            sql=(ROOT/'src/finance'/f'{query}.sql').read_text()
            args=self.owner[:3]+(('', '', '0') if query=='sales' else ())
            row=self.db.execute(sql,args).fetchone()
            self.assertEqual((row['paidMinor'],row['totalMinor'],row['dueMinor']),(42000,42000,0))
        # A second case needs a cumulative Travel reduction.
        self.refund=str(uuid4())
        ref='iu8.refund.'+self.refund
        self.put('refunded',refundedMinor=10000,reducedMinor=8000,bankReference=ref,ok=False)
        self.put('refunded',refundedMinor=10000,reducedMinor=10000,bankReference=ref)
        self.assertEqual(self.f.money()['totalMinor'],40000)
        self.assertEqual(self.f.money()['dueMinor'],0)
        for kind in ('collect','bankReceipt','request'):
            self.f.event(kind,1,sale='test',ok=False)
        self.db.execute("""INSERT INTO kb_fin_event(org,id,actor,kind,amount,sale,group_id,target,note,fingerprint)
             VALUES('agency',?,'owner','collect',1,'test','D','owner','legacy','fp')""",(str(uuid4()),))
        self.assertEqual(self.read()['paid'],40000)

    def test_full_refund_zero_balance_closes_after_real_bank_check(self):
        self.f.ready()
        self.settled()
        self.assertTrue(self.f.post('return'))
        self.put('refunded',refundedMinor=50000,reducedMinor=50000,bankReference='iu8.refund.'+self.refund)
        money=self.f.money()
        self.assertEqual((money['paidMinor'],money['totalMinor'],money['dueMinor']),(0,0,0))
        self.assertFalse(self.f.post('close'))
        self.db.execute("""INSERT INTO kb_cash_audit(org,id,actor,account,at_seq,expected,actual,note,
            fingerprint,counts,differences) SELECT 'agency',?,'owner','bank',max(seq),0,0,
            'bank','checked','[]','[]' FROM kb_fin_event""",(str(uuid4()),))
        self.assertTrue(self.f.post('close'))
