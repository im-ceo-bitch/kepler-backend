"""SQLite regressions against exactly the SQL used by Rust in the Worker."""
import json
import sqlite3
import unittest
from pathlib import Path
import test_native_business_onboarding as native

ROOT = Path(__file__).resolve().parents[1]
QUERIES = {p.stem: p.read_text() for p in (ROOT/'src'/'departure_ops').glob('*.sql')}
A = '11111111-1111-4111-A111-111111111111'
B = '22222222-2222-4222-A222-222222222222'
UID = '33333333-3333-4333-a333-333333333333'
PID = '44444444-4444-4444-a444-444444444444'
CID = '55555555-5555-4555-a555-555555555555'
SECRET = 'v2:' + 'abcd' * 24


class DepartureOperations(unittest.TestCase):
    def setUp(self):
        f = native.NativeBusiness()
        f.setUp()
        self.addCleanup(f.doCleanups)
        self.db = f.db
        f.create()
        f.invite()
        f.runq('ACCEPT', (native.hashed('token'),), f.b)
        self.owner = (*f.a, 'agency')
        self.staff = (*f.b, 'agency')
        for name in ['business11_active_sale.sql', 'business12_connect.sql', 'business13_finance.sql',
                     'business14_departure_operations.sql', 'business14_departure_operations.sql',
                     'business15_active_sale.sql','business16_customer_journey.sql','business17_manual_departure.sql',
                     'business18_supplier.sql','business26_team_permissions.sql']:
            self.db.executescript((ROOT/'migrations'/name).read_text())
        self.db.row_factory = sqlite3.Row
        for dep, day in [(A, 21000), (B, 21030)]:
            self.db.execute("INSERT INTO kb_planning VALUES('agency','departure',?,1,?,unixepoch())",
                            (dep, json.dumps(self.plan(day))))
        self.tokens = {r['id']: r['token'] for r in self.query('members',self.owner)}
        assert set(self.tokens) == {'owner','staff'}

    def plan(self, day=21000):
        return dict(startDate=day*86400-978318000, endDate=(day+14)*86400-978318000,
                    name='Comfort departure', product=dict(name='Comfort', id=PID,
                    makkahNights=9, madinahNights=4, mealPlan='Dinner'), maximum=50, archived=False)

    def query(self, name, actor, *args):
        return [dict(row) for row in self.db.execute(QUERIES[name], (*actor,*args)).fetchall()]

    def data(self, amount=5000, who='staff', component='flight'):
        task=dict(id=UID,title='Flight',assigneeID=who,memberToken=self.tokens[who],status='todo',
                  component=component,route='manual',serviceDay=21000,dueDay=20989)
        return dict(mode='manual',budgetMinor=amount,currency='USD',
                    groups=[dict(id=CID,name='First',seats=50)],tasks=[task])

    def save(self, data, dep=A, version=0, plan=1, actor=None, token=None):
        return self.query('save',actor or self.owner,dep,str(version),str(plan),json.dumps(data),
                          token or self.tokens['owner'])

    def update(self, actor=None, dep=A, rev=1, token=None, plan=1):
        return self.query('status',actor or self.staff,dep,str(rev),str(plan),UID,'done',token or self.tokens['staff'])

    def test_independent_copies_and_optimistic_writes(self):
        self.assertEqual(self.query('summary', self.staff, ''), [])
        listing=self.query('summary', self.owner,'')
        self.assertEqual([r['startDay'] for r in listing],[21000,21030])
        self.assertEqual(listing[0]['hasMeals'],1)
        self.assertEqual(listing[0]['hasZiyarat'],0)
        self.assertEqual(self.save(self.data()),[dict(revision=1)])
        self.assertEqual(self.save(self.data()),[])
        self.assertEqual(self.save(self.data(7000,'owner'),dep=B),[dict(revision=1)])
        self.assertEqual(self.save(self.data(10000,'owner'),dep=B,version=1),[dict(revision=2)])
        self.assertEqual(self.update(dep=B),[])
        self.assertEqual(self.query('summary',self.staff,B),[])
        self.assertEqual(self.update(),[dict(revision=2)])
        self.assertEqual(self.update(),[])
        feb,mar = self.query('summary',self.owner,'')
        self.assertIsNone(feb['book'])
        self.assertEqual((feb['doneTasks'],mar['doneTasks']),(1,0))
        for id,amount in [(A,5000),(B,10000)]:
            saved=json.loads(self.query('summary',self.owner,id)[0]['book'])
            self.assertEqual(saved['budgetMinor'],amount)

    def test_authority_rechecked_and_revoked_invitations_cannot_revive(self):
        data=self.data()
        self.assertFalse(self.save(data,actor=self.staff, token=self.tokens['staff']))
        for foreign in [('wrong',*self.owner[1:]),(self.owner[0],self.staff[1],'agency'),(*self.owner[:2],'other')]:
            self.assertFalse(self.save(data,actor=foreign))
            self.assertFalse(self.query('members',foreign))
            self.assertFalse(self.query('summary',foreign,''))
        self.assertTrue(self.save(data))
        self.db.execute("UPDATE kb_invitation SET revoked=unixepoch(),version=version+1 WHERE member='staff'")
        self.assertFalse(self.query('summary',self.staff,A))
        self.assertFalse(self.update())
        self.db.execute("INSERT INTO kb_invitation(id,org,recipient,digest,role,expiry,member,version) VALUES('other','agency','synthetic','different','operator',unixepoch()+86400,'staff',2)")
        self.assertFalse(self.query('summary',self.staff,A))
        self.assertFalse(self.update())
        self.assertFalse(self.save(data,version=1))
        token=self.db.execute("SELECT token FROM kb_departure_member WHERE uid='staff'").fetchone()[0]
        data['tasks'][0]['memberToken']=token
        self.assertTrue(self.save(data,version=1))
        self.assertTrue(self.update(rev=2,token=token))
        self.db.execute("UPDATE kb_org SET legal='suspended'")
        self.assertFalse(self.query('summary',self.owner,A))
        self.assertFalse(self.update(rev=3,token=token))

    def test_pending_custodian_cannot_manage(self):
        self.db.execute("""INSERT INTO kb_draft VALUES('agency','{"ownerPending":1}',1)""")
        self.assertFalse(self.query('members',self.owner))
        token=self.db.execute("SELECT token FROM kb_departure_member WHERE uid='owner'").fetchone()[0]
        self.assertFalse(self.save(self.data(),token=token))

    def test_guide_and_cashier_scope_and_membership_changes(self):
        for i, duty in enumerate(['guide','cashier'],start=3):
            self.db.execute("INSERT INTO kb_team_duty VALUES('agency','invite',?,?,'owner')",(i,duty))
            self.assertFalse(self.query('summary',self.staff,A))
            staff=next(r for r in self.query('members',self.owner) if r['id']=='staff')
            self.assertEqual(staff['version'],i)
            self.tokens['staff']=staff['token']
            self.assertFalse(self.save(self.data(),version=i-3))
            self.assertTrue(self.save(self.data(component='guide' if duty=='guide' else 'cash'), version=i-3))
            self.assertEqual(len(self.query('summary',self.staff,'')),1)
        # Same invite and version, but a cashier revocation must be final.
        for kind in ['revoke','grant']:
            self.db.execute("""INSERT INTO kb_fin_event(org,id,actor,kind,amount,target,note,witness,fingerprint)
                VALUES('agency',?,'owner',?,0,'staff','','invite:4','x')""",(kind,kind))
            self.assertFalse(self.query('summary',self.staff,A))
            self.assertFalse(self.update(rev=2))

    def test_calendar_edit_requires_reconciliation(self):
        self.assertTrue(self.save(self.data()))
        self.db.execute("UPDATE kb_planning SET revision=2 WHERE id=?",(A,))
        self.assertFalse(self.update())
        self.assertFalse(self.query('summary',self.staff,A))
        self.assertEqual(self.query('summary',self.owner,A)[0]['stale'],1)
        self.assertFalse(self.save(self.data(),version=1))
        self.assertTrue(self.save(self.data(),version=1,plan=2))
        self.assertTrue(self.update(rev=2,plan=2))
        self.db.execute("""UPDATE kb_planning SET revision=3,payload=json_set(payload,'$.archived',json('true')) WHERE id=?""",(A,))
        self.assertFalse(self.save(self.data(),version=3,plan=3))

    def test_confirmed_party_guards_capacity_date_product(self):
        self.db.execute("""INSERT INTO kb_active_sale(org,id,actor,group_id,group_revision,product_id,title,category,start_day,deadline_day,party,unit_minor,capacity,state)
          VALUES('agency','sale','owner',?,1,?,'Comfort','Comfort',21000,20990,3,10000,50,'reserved')""",(A,PID))
        def update(plan):
            return self.db.execute("UPDATE kb_planning SET revision=revision+1,payload=? WHERE id=? RETURNING revision",(json.dumps(plan),A)).fetchone()
        self.assertFalse(update(dict(self.plan(),maximum=2)))
        self.assertFalse(update(self.plan(day=21001)))
        self.assertFalse(update(dict(self.plan(),product=dict(id=CID))))
        self.assertEqual(update(dict(self.plan(),maximum=3))[0],2)

    def test_terms_witness_and_snapshot_stability(self):
        self.db.execute("INSERT INTO kb_partner VALUES('agency',?,'Agency airline','flight','',1,0,'owner',1,'owner',1)",(PID,))
        self.db.execute("""INSERT INTO kb_partner_contract VALUES('agency',?,?,'N1','price',20900,21100,0,10,2000,'USD','person',0,1,0,'owner',1,'owner',1,?)""",(CID,PID,SECRET))
        self.assertEqual(self.query('contracts',self.staff,'20900','21100'),[])
        rate=self.query('contracts',self.owner,'21000','21030')[0]
        self.assertNotIn('document',rate)
        self.assertEqual(rate['tariffMinor'],2000)
        data=self.data()
        data['tasks'][0].update(contractID=CID,contractRevision=1,partnerRevision=1,tariff=rate)
        self.assertTrue(self.save(data))
        self.db.execute('UPDATE kb_partner_contract SET tariff_minor=4000,revision=2')
        self.assertFalse(self.save(data,dep=B))
        self.assertTrue(self.save(data,version=1))
        self.db.execute('UPDATE kb_partner SET archived=1,revision=2')
        self.assertEqual(self.query('contracts',self.owner,'21000','21030'),[])
        self.assertTrue(self.save(data,version=2))
        self.assertFalse(self.save(data,dep=B))
        saved=json.loads(self.query('summary',self.owner,A)[0]['book'])
        self.assertEqual(saved['tasks'][0]['tariff']['tariffMinor'],2000)
        self.assertNotIn(SECRET,str(saved))


    def test_joint_edition_scoped_to_agency_and_exact_saved_task(self):
        # Direct log fixtures test the production projections and the write race.
        # The separate Worker smoke generates and checks real signatures.
        from uuid import uuid4
        db = self.db
        db.execute("INSERT INTO kb_org VALUES('supplier','staff','su','hash','Hotel','hotel',1,'verified')")
        db.execute("UPDATE kb_org SET legal='verified' WHERE id='agency'")
        db.execute("INSERT INTO kb_partner VALUES('agency',?,'Hotel','hotel','',1,0,'owner',1,'owner',1)",(PID,))
        db.execute("""INSERT INTO kb_partner_contract VALUES('agency',?,?,'N1','price',20900,21100,0,10,
                       2000,'USD','person',0,1,0,'owner',1,'owner',1,?)""",(CID,PID,SECRET))
        thread = str(uuid4())
        digest = '3d' * 32

        def event(n, action, state, actor, payload, active=0):
            db.execute("""INSERT INTO kb_supplier_log
                (agreement,revision,id,agency,supplier,org,actor,action,state,version,active,payload,fingerprint)
                VALUES(?,?,?,'agency','supplier',?,?,?,?,?,?,?,?)""",
                (thread, n, thread if n==1 else str(uuid4()), actor,
                 'staff' if actor=='supplier' else 'owner', action, state, int(n>2), active,
                 json.dumps(payload), 'a'*64))

        def rates():
            return self.query('contracts',self.owner,'21000','21030')

        invitation = dict(component='hotel',agency=dict(name='Agency',slug='agency',owner='owner'),
                          supplier=dict(name='Hotel',slug='hotel',owner='staff'))
        event(1,'invite','invited','agency',invitation)
        event(2,'join','open','supplier',{})
        terms = dict(number='H-01',kind='quota',unit='room_night',startDay=20900,endDay=21100,
                     currency='USD',tariffMinor=15000,releaseDays=1,paymentDays=5,quota=12)
        event(3,'import','offered','agency',dict(terms=terms,importID=CID))
        event(4,'accept','accepted','supplier',dict(digest=digest))
        signature = dict(digest=digest,signature='a'*86)
        event(5,'sign','accepted','agency',signature)
        self.assertEqual([r['id'] for r in rates()],[CID])
        private = self.data(component='hotel')
        private['tasks'][0].update(contractID=CID,contractRevision=1,partnerRevision=1,tariff=rates()[0])
        event(6,'sign','active','supplier',signature,1)
        self.assertFalse(self.save(private))
        self.assertEqual([r['id'] for r in rates()],[thread])
        self.assertEqual(self.query('contracts',self.staff,'21000','21030'),[])
        self.assertEqual(self.query('contracts',(*self.staff[:2],'supplier'),'21000','21030'),[])
        self.assertEqual(self.query('contracts',self.owner,'21101','21106'),[])
        signed = rates()[0]
        self.assertEqual(signed['supplierOrg'],'supplier')
        self.assertEqual(signed['editionDigest'],digest)
        self.assertNotIn('signature',signed)
        self.assertNotIn(SECRET,str(signed))
        data = self.data(component='hotel')
        task = data['tasks'][0]
        task.update(contractID=thread,contractRevision=1,partnerRevision=1,tariff=signed)
        self.assertFalse(self.save(data))
        task['editionDigest'] = digest
        self.assertTrue(self.save(data))
        db.execute("UPDATE kb_org SET legal='suspended' WHERE id='supplier'")
        self.assertEqual(rates(),[])
        self.assertFalse(self.save(data,dep=B))
        db.execute("UPDATE kb_org SET legal='verified' WHERE id='supplier'")
        self.assertEqual(rates(),[signed])
        event(7,'end','ended','agency',{},1)
        self.assertEqual(rates(),[])
        self.assertFalse(self.save(data,dep=B))
        for change in (dict(groupID=CID),dict(serviceDay=21001),dict(id=PID),
                       dict(tariff=dict(signed,tariffMinor=1))):
            self.assertFalse(self.save(dict(data,tasks=[dict(task,**change)]),version=1))
        self.assertTrue(self.save(data,version=1))
        kept = json.loads(self.query('summary',self.owner,A)[0]['book'])
        self.assertEqual(kept['tasks'][0]['tariff'],signed)


if __name__=='__main__':
    unittest.main()
