"""Execute the same journey SQL as the Worker with separate native sessions."""
import json
from pathlib import Path
import unittest

import test_master03_portal as portal

ROOT = Path(__file__).resolve().parents[1]
SQL = {p.stem:p.read_text() for p in (ROOT/'src/journey_ops').glob('*.sql')}
SCOPED = f"WITH a AS (SELECT * FROM ({SQL['scope']}) {SQL['guard']} "
SEALED = 'v1:' + 'ab'*48
PDF = 'v2:' + 'abcd'*32


class Journey(unittest.TestCase):
    def setUp(self):
        self.f = f = portal.Portal()
        f.setUp()
        self.addCleanup(f.doCleanups)
        self.db = db = f.db
        migration = ROOT/'migrations/business16_customer_journey.sql'
        for _ in range(2):
            db.executescript(migration.read_text())
        db.executescript((ROOT/'migrations/business17_manual_departure.sql').read_text())
        db.executescript((ROOT/'migrations/business26_team_permissions.sql').read_text())
        for number in range(18, 23):
            db.executescript(next((ROOT/'migrations').glob(f'business{number}_*.sql')).read_text())
        self.admin = (*f.owner, 'agency', 'D', 'staff')
        self.operator = (*f.employee, 'agency', 'D', 'staff')
        self.guide = (*f.employee, 'agency', 'D', 'guide')
        self.token = db.execute("SELECT token FROM kb_departure_member WHERE uid='staff'").fetchone()[0]
        self.plan = dict(groups=[dict(id='one',name='One',seats=1),dict(id='two',name='Two',seats=49)],
                         tasks=[dict(groupID='one',component='guide',memberToken=self.token,assigneeID='staff',status='todo')])
        db.execute("INSERT INTO kb_departure_ops VALUES('agency','D','departure',1,1,?,'owner',unixepoch())",
                   (json.dumps(self.plan),))
        f.country('Узбекистан')
        f.new()
        db.execute("INSERT INTO kb_scan_event(org,sale,slot,revision,kind,method) VALUES ('agency','test',1,2,'verified','manual')")
        self.assertTrue(f.record())
        self.assertTrue(f.reserve())

    def scope(self, actor):
        return self.db.execute(SQL['scope'], actor).fetchone()

    def args(self, actor):
        current=self.scope(actor)
        return (*actor,current['token'],str(current['revision']))

    def runsql(self, command, actor, *args, witness=None):
        return self.db.execute(SCOPED+SQL[command], (*(witness or self.args(actor)),*args)).fetchall()

    def save_plan(self):
        return self.db.execute("UPDATE kb_departure_ops SET payload=?,revision=revision+1 RETURNING revision",
                               (json.dumps(self.plan),)).fetchone()

    def test_scope_consent_and_issue(self):
        self.assertEqual([r['group_id'] for r in self.runsql('groups',self.guide)],['one'])
        self.assertEqual(len(self.runsql('groups',self.admin)),2)
        self.assertFalse(self.runsql('people',self.guide,'0'))
        self.assertFalse(self.runsql('person',self.guide,'test','1','one',SEALED,'0'))
        self.assertFalse(self.runsql('group',self.operator,'one',SEALED,'1'))
        self.assertFalse(self.runsql('group',self.admin,'two',SEALED,'1'))
        self.assertTrue(self.runsql('group',self.admin,'one',SEALED,'1'))
        self.assertTrue(self.runsql('person',self.operator,'test','1','one',SEALED,'0'))
        person = self.runsql('people',self.guide,'0')[0]
        self.assertIsNone(person['contact'])
        self.assertEqual(person['documents'],'[]')
        self.assertTrue(self.runsql('person',self.admin,'test','1','one',SEALED,'1'))
        self.assertEqual(self.runsql('people',self.guide,'0')[0]['contact'],'sealed')
        self.assertTrue(self.runsql('check',self.guide,'test','1','absent',SEALED))
        self.assertFalse(self.runsql('check',self.guide,'test','1','present',''))
        self.assertFalse(self.runsql('check',self.operator,'test','1','present',''))
        self.assertTrue(self.runsql('check',self.guide,'test','1','present',SEALED))
        self.assertEqual(self.runsql('target',self.admin,'test','1')[0]['issue'],SEALED)
        self.assertFalse(self.runsql('person',self.admin,'test','1','two',SEALED,'1'))
        self.assertTrue(self.runsql('check',self.admin,'test','1','present',''))
        self.assertTrue(self.runsql('person',self.admin,'test','1','two',SEALED,'0'))
        self.assertFalse(self.runsql('people',self.guide,'0'))
        self.assertFalse(self.runsql('check',self.guide,'test','1','present',''))
        self.assertEqual(self.runsql('people',self.admin,'0')[0]['attendance'],'unknown')

    def test_reservation_capacity_stale_and_reassignment(self):
        self.f.new('second')
        self.assertTrue(self.db.execute(portal.SQL['record'], (*self.f.employee, 'agency','second','2','uz',SEALED,'c'*64,'50000')).fetchone())
        self.assertFalse(self.runsql('person',self.admin,'second','1','one',SEALED,'1'))
        self.db.execute("UPDATE kb_active_sale SET state='reserved',revision=revision+1 WHERE id='second'")
        old = self.args(self.admin)
        self.assertTrue(self.runsql('person',self.admin,'test','1','one',SEALED,'0'))
        self.assertFalse(self.runsql('person',self.admin,'second','1','two',SEALED,'1',witness=old))
        self.assertFalse(self.runsql('person',self.admin,'second','1','one',SEALED,'1'))
        self.assertTrue(self.runsql('person',self.admin,'second','1','two',SEALED,'1'))
        self.assertEqual(len(self.runsql('people',self.guide,'0')),1)
        self.plan['groups'][0]['id']='third'
        self.assertIsNone(self.save_plan())
        self.plan['groups'][0]['id']='one'
        self.plan['tasks'][0]['groupID']='two'
        old = self.args(self.guide)
        self.assertTrue(self.save_plan())
        self.assertFalse(self.runsql('check',self.guide,'test','1','present','',witness=old))
        self.assertEqual(self.runsql('people',self.guide,'0')[0]['id'],'second')
        self.plan['tasks'][0]['groupID']=None
        self.assertTrue(self.save_plan())
        self.assertIsNone(self.scope(self.guide))

    def test_explicit_guide_duty_cannot_inherit_personal_sales(self):
        self.assertTrue(self.runsql('person',self.admin,'test','1','one',SEALED,'1'))
        self.assertTrue(self.runsql('issue',self.operator,'test','1','ticket','1',PDF,'values'))
        self.db.execute("INSERT INTO kb_team_duty VALUES ('agency','invite',3,'guide','owner')")
        self.assertIsNone(self.scope(self.guide))
        self.assertIsNone(self.scope(self.operator))
        member = self.db.execute("SELECT * FROM kb_departure_member WHERE uid='staff'").fetchone()
        self.assertEqual((member['guide'],member['role']),(1,'viewer'))
        self.plan['tasks'][0]['memberToken']=member['token']
        self.assertTrue(self.save_plan())
        for actor in (self.guide,self.operator):
            self.assertEqual(self.scope(actor)['mode'],'guide')
            self.assertFalse(self.runsql('person',actor,'test','1','two',SEALED,'1'))
            self.assertFalse(self.runsql('issue',actor,'test','1','voucher','1',PDF,'values'))
            roster=self.runsql('people',actor,'0')
            self.assertEqual(len(roster),1)
            self.assertEqual(roster[0]['documents'],'[]')
        self.assertTrue(self.runsql('check',self.guide,'test','1','present',''))

    def test_revoked_membership_and_consent(self):
        self.assertTrue(self.runsql('group',self.admin,'one',SEALED,'1'))
        self.assertTrue(self.runsql('person',self.admin,'test','1','one',SEALED,'1'))
        public=lambda:self.db.execute(SQL['public'],('agency','test','1')).fetchone()
        before=public()
        self.assertTrue(before['binding'] and before['guide_binding']==before['binding'])
        self.assertTrue(set(before.keys()).isdisjoint({'contact','data','issue','attendance','actor'}))
        old = self.args(self.guide)
        self.db.execute("UPDATE kb_invitation SET revoked=unixepoch(),version=version+1 WHERE member='staff'")
        self.assertIsNone(self.scope(self.guide))
        self.assertIsNone(self.scope(self.operator))
        self.assertFalse(self.runsql('check',self.guide,'test','1','absent','',witness=old))
        self.assertIsNone(public()['binding'])
        self.assertGreater(self.scope(self.admin)['revision'],int(old[-1]))

    def test_changed_duty_removes_guide_and_contact(self):
        self.assertTrue(self.runsql('group',self.admin,'one',SEALED,'1'))
        old = self.args(self.guide)
        self.db.execute("""INSERT INTO kb_fin_event(org,id,actor,kind,amount,target,note,witness,fingerprint)
             VALUES('agency','cash','owner','grant',0,'staff','cashier','invite:2','sealed')""")
        self.assertIsNone(self.scope(self.guide))
        self.assertGreater(self.scope(self.admin)['revision'],int(old[-1]))
        self.assertIsNone(self.runsql('groups',self.admin)[0]['binding'])

    def test_issue_and_exact_version_revocation(self):
        cmd=('test','1','ticket','2',PDF,'values')
        self.assertFalse(self.runsql('issue',self.guide,*cmd))
        self.assertFalse(self.runsql('issue',self.admin,*cmd[:-1],'stale'))
        version=str(self.runsql('issue',self.operator,*cmd)[0]['version'])
        self.assertEqual(self.scope(self.admin)['revision'],int(version))
        self.assertFalse(self.runsql('issue',self.admin,*cmd))
        read=lambda *a:self.db.execute(SQL['document'],a).fetchone()
        self.assertEqual(read('agency','test','1','ticket',version)['cipher'],PDF)
        for ids in [('other','test','1','ticket'),('agency','wrong','1','ticket'),
                    ('agency','test','2','ticket'),('agency','test','1','visa')]:
            self.assertIsNone(read(*ids,version))
        self.assertFalse(self.runsql('revoke',self.guide,'test','1','ticket',version))
        self.assertTrue(self.runsql('revoke',self.admin,'test','1','ticket',version))
        self.assertIsNone(read('agency','test','1','ticket',version))
        after=str(self.runsql('issue',self.admin,*cmd)[0]['version'])
        self.assertGreater(int(after),int(version))
        self.assertFalse(self.runsql('revoke',self.admin,'test','1','ticket',version))
        self.assertIsNone(read('agency','test','1','ticket',version))
        self.assertTrue(read('agency','test','1','ticket',after))
        self.db.execute("UPDATE kb_planning SET revision=revision+1 WHERE id='D'")
        self.assertIsNone(self.scope(self.admin)['revision'])
        self.assertIsNone(read('agency','test','1','ticket',after))


if __name__=='__main__':
    unittest.main()
