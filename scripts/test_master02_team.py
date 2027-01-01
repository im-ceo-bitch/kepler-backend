"""Real SQLite migration and native membership statements, with verified accounts."""
import json
import sqlite3
import unittest

import test_finance04 as finance
import test_native_business_onboarding as fixture


class TeamTests(unittest.TestCase):
    def setUp(self):
        self.fx = fixture.NativeBusiness()
        self.fx.setUp()
        self.addCleanup(self.fx.doCleanups)
        self.db = self.fx.db
        self.q = self.fx.runq
        self.staff = self.fx.b
        plan = json.loads(fixture.source_migration('business-additive-release.json'))
        for migration in plan['migrations']:
            self.db.executescript(fixture.source_migration(migration['file']))
        self.db.row_factory = sqlite3.Row
        self.fx.create()

    def status(self):
        return self.db.execute("SELECT role,cashier,guide,version,witness FROM kb_team_access "
                               "WHERE org='agency' AND uid='staff'").fetchone()[:]

    def invite(self, role, targeted=False):
        args = ('agency', 'staff-code', fixture.hashed(role))
        if targeted:
            self.q('INVITE', (*args[:2], 'user1@example.invalid', args[2], 'viewer'))
        else:
            self.q('INVITE_CODE', (*args, 'viewer'))
        self.q('TEAM_NEW_DUTY', (*args, role))
        self.q('TEAM_ASSERT', (*args, role))
        self.assertEqual(self.q('TEAM_MEMBERS', ('agency',))[0]['assignedRole'], role)
        self.assertEqual(self.q('TEAM_MEMBERS', ('agency',), self.staff), [])
        self.assertFalse(self.db.execute("SELECT 1 FROM kb_fin_event").fetchall())
        token = (args[2],)
        preview = self.q('TEAM_INVITATION_PREVIEW', token, self.staff)[0]
        self.assertEqual((preview['role'], preview['assignedRole']), ('viewer', role))
        self.assertFalse(self.q('TEAM_INVITATION_PREVIEW', token))
        return token

    def issue_set(self, mask, user=None, name='combo', target=None):
        base = 'admin' if mask & 1 else 'operator' if mask & 6 else 'viewer'
        args = ('agency', name, fixture.hashed(name))
        with self.db:
            if target:
                self.q('INVITE', (*args[:2], target, args[2], base), user)
            else:
                self.q('INVITE_CODE', (*args, base), user)
            self.q('TEAM_NEW_SET', (*args, str(mask), '1'), user)
        return args[2:]

    def test_all_assignments_preview_accept_change_and_revoke(self):
        for mask in range(1, 32):
            with self.subTest(mask=mask):
                name = f'combo{mask}'
                token = self.issue_set(mask, name=name,
                                       target='user1@example.invalid' if mask % 2 else None)
                self.assertEqual(self.q('TEAM_MEMBERS', ('agency',))[0]['dutyMask'], mask)
                self.assertEqual(self.q('TEAM_INVITATION_PREVIEW', token, self.staff)[0]['dutyMask'], mask)
                self.assertFalse(self.q('TEAM_CHANGE_SET', ('agency', name, '1', '2', '1')))
                self.assertFalse(self.q('TEAM_DIRECTORY', user=self.staff))
                self.assertFalse(self.q('ACCEPT', token))
                self.assertTrue(self.q('ACCEPT', token, self.staff))
                self.assertFalse(self.q('ACCEPT', token, self.staff))
                self.assertEqual(self.q('TEAM_ACCEPTED', token, self.staff)[0]['dutyMask'], mask)
                self.assertFalse(self.q('TEAM_ACCEPTED', token))
                self.assertEqual(self.q('TEAM_DIRECTORY', user=self.staff)[0]['dutyMask'], mask)
                flags = self.db.execute('SELECT admin,sales,booking,cashier,guide,explicit_duties '
                                        'FROM kb_team_permissions WHERE uid=?', ('staff',)).fetchone()
                self.assertEqual(flags[:], tuple((mask >> i) & 1 for i in range(5)) + (1,))
                changed = ('agency', name, '2', str(32-mask), '1')
                self.assertFalse(self.q('TEAM_CHANGE_SET', changed, self.staff))
                receipt = self.q('TEAM_CHANGE_SET', changed)[0]
                self.assertEqual((receipt['version'], receipt['dutyMask']), (3, 32-mask))
                self.assertFalse(self.q('TEAM_CHANGE_SET', changed))
                self.assertEqual(self.q('TEAM_DIRECTORY', user=self.staff)[0]['dutyMask'], 32-mask)
                self.assertTrue(self.q('REVOKE', ('agency', name, '3')))
                self.assertFalse(self.q('TEAM_DIRECTORY', user=self.staff))
                self.assertFalse(self.q('TEAM_ACCEPTED', token, self.staff))

    def test_legacy_rows_and_finance_revocation(self):
        self.fx.invite('admin')
        self.q('ACCEPT', (fixture.hashed('token'),), self.staff)
        flags = self.db.execute("SELECT admin,sales,booking,explicit_duties FROM kb_team_permissions "
                                "WHERE uid='staff'").fetchone()
        self.assertEqual(flags[:], (1, 1, 1, 0))
        self.q('TEAM_CHANGE_SET', ('agency', 'invite', '2', '24', '1'))
        self.assertEqual(self.status(), ('viewer', 1, 1, 3, 'invite:3'))
        self.db.execute("""INSERT INTO kb_fin_event(org,id,actor,kind,amount,target,note,fingerprint)
                           VALUES('agency','stop','owner','revoke',0,'staff','','test')""")
        self.assertEqual(self.q('TEAM_DIRECTORY', user=self.staff)[0]['dutyMask'], 16)
        self.assertEqual(self.q('TEAM_MEMBERS', ('agency',))[0]['dutyMask'], 16)
        self.assertEqual(self.status(), ('viewer', 0, 1, 3, 'invite:3'))

    def test_company_admin_cannot_create_peers_promote_or_revoke_self_or_peers(self):
        token = self.issue_set(1)
        self.q('ACCEPT', token, self.staff)
        self.assertTrue(self.q('TEAM_MEMBERS', ('agency',), self.staff))
        self.assertFalse(self.q('INVITE_CODE', ('agency','admin-offer','bad','admin'), self.staff))
        self.assertFalse(self.q('INVITE', ('agency','admin-offer','user0@example.invalid','bad','viewer'),
                                self.staff))
        self.assertFalse(self.q('DRAFT', ('agency',), self.staff))
        for name, role in [('coworker','operator'), ('peer','admin')]:
            self.db.execute('INSERT INTO kb_people(uid) VALUES(?)', (name,))
            self.db.execute("""INSERT INTO kb_invitation(id,org,recipient,digest,role,expiry,member,version)
                             VALUES(?1,'agency','code:'||?1,?1,?2,unixepoch()+3600,?1,2)""", (name, role))
        for name in ('combo','peer'):
            self.assertFalse(self.q('TEAM_CHANGE_SET', ('agency',name,'2','6','1'), self.staff))
            self.assertFalse(self.q('REVOKE', ('agency',name,'2'), self.staff))
        self.assertFalse(self.q('TEAM_CHANGE_SET', ('agency','coworker','2','31','1'), self.staff))
        self.assertTrue(self.q('TEAM_CHANGE_SET', ('agency','coworker','2','12','1'), self.staff))
        self.assertTrue(self.q('REVOKE', ('agency','coworker','3'), self.staff))
        self.issue_set(24, user=self.staff, name='delegated')
        self.q('TEAM_CHANGE_SET', ('agency','combo','2','2','1'))
        self.assertIsNotNone(self.db.execute("SELECT revoked FROM kb_invitation WHERE id='delegated'")
                             .fetchone()[0])
        self.assertFalse(self.q('TEAM_MEMBERS', ('agency',), self.staff))

    def test_failed_assignment_rolls_back_invite_and_reissue_does_not_restore_old_grants(self):
        self.db.commit()
        with self.assertRaises(sqlite3.IntegrityError), self.db:
            self.q('INVITE_CODE', ('agency','bad','bad','operator'))
            self.q('TEAM_NEW_SET', ('agency','bad','bad','1','1'))
        self.assertFalse(self.q('TEAM_MEMBERS', ('agency',)))
        old = self.issue_set(31, name='expired', target='user1@example.invalid')
        self.db.execute("UPDATE kb_invitation SET expiry=unixepoch()-1 WHERE id='expired'")
        token = self.issue_set(4, name='fresh', target='user1@example.invalid')
        self.assertFalse(self.q('ACCEPT', old, self.staff))
        self.q('ACCEPT', token, self.staff)
        self.assertEqual(self.q('TEAM_DIRECTORY', user=self.staff)[0]['dutyMask'], 4)
        self.assertEqual(self.status(), ('operator', 0, 0, 2, 'fresh:2'))
        self.assertFalse(self.db.execute("SELECT 1 FROM kb_fin_event").fetchall())

    def test_token_privacy_email_binding_and_closed_company(self):
        # A legacy address with a code-like local part is still an address.
        restricted = self.issue_set(2, name='named', target='code:person@example.invalid')
        self.assertFalse(self.q('TEAM_INVITATION_PREVIEW', restricted, self.staff))
        self.assertFalse(self.q('ACCEPT', restricted, self.staff))
        token = self.issue_set(7, name='private', target='user1@example.invalid')
        for row in (self.q('TEAM_MEMBERS', ('agency',))[0],
                    self.q('TEAM_INVITATION_PREVIEW', token, self.staff)[0]):
            self.assertTrue(set(row.keys()).isdisjoint({'digest', 'token', 'invitationToken', 'issuer'}))
        self.db.execute("UPDATE kb_org SET legal='suspended'")
        self.assertFalse(self.q('TEAM_INVITATION_PREVIEW', token, self.staff))
        self.assertFalse(self.q('ACCEPT', token, self.staff))
        self.assertFalse(self.q('TEAM_MEMBERS', ('agency',)))
        self.assertFalse(self.q('REVOKE', ('agency', 'private', '1')))
        self.assertFalse(self.q('INVITE_CODE', ('agency','unauthorized','unavailable','viewer')))
        self.db.execute("UPDATE kb_org SET legal='unverified'")
        self.assertTrue(self.q('ACCEPT', token, self.staff))
        self.db.execute("UPDATE kb_org SET legal='suspended'")
        self.assertFalse(self.q('TEAM_ACCEPTED', token, self.staff))
        self.assertFalse(self.q('TEAM_DIRECTORY', user=self.staff))
        self.assertFalse(self.q('TEAM_CHANGE_SET', ('agency','private','2','2','1')))

    def test_pending_custodian_cannot_assign_and_wrong_device_cannot_claim(self):
        self.db.execute("""INSERT INTO kb_draft VALUES('agency','{"ownerPending":true}',1)""")
        self.assertFalse(self.q('INVITE_CODE', ('agency','ordinary','digest','viewer')))
        self.assertFalse(self.q('INVITE', ('agency','direct','user1@example.invalid','digest','operator')))
        args = ('agency','handoff',fixture.hashed('handoff'))
        self.q('OWNER_OFFER', args)
        self.q('TEAM_BIND_OWNER', (*args, 'user1@example.invalid'))
        self.assertFalse(self.q('TEAM_MEMBERS', ('agency',)))
        self.assertFalse(self.q('ACCEPT', args[2:], self.staff))
        self.assertFalse(self.q('TEAM_INVITATION_PREVIEW', args[2:], (self.staff[0], self.fx.a[1])))
        self.db.execute("UPDATE kb_org SET legal='suspended'")
        self.assertFalse(self.q('TEAM_OWNER_INBOX', ('agency',)))
        self.assertFalse(self.q('OWNER_REVOKE', ('agency','handoff','1')))
        self.assertFalse(self.q('TEAM_INVITATION_PREVIEW', args[2:], self.staff))

    def test_cashier_uses_witness_and_is_not_operator(self):
        token = self.invite('cashier', targeted=True)
        receipt = self.q('ACCEPT', token, self.staff)[0]
        self.assertEqual(receipt['role'], 'viewer')
        self.assertEqual(self.q('ACCEPT', token, self.staff), [])
        self.assertEqual(self.q('ACCEPTED', token, self.staff)[0][:], receipt[:])
        self.assertFalse(self.q('ACCEPTED', token))
        self.assertFalse(self.q('TEAM_INVITATION_PREVIEW', token, self.staff))
        self.assertEqual(self.status(), ('viewer', 1, 0, 2, 'staff-code:2'))
        member = self.q('TEAM_MEMBERS', ('agency',))[0]
        self.assertEqual(member['memberEmail'], 'user1@example.invalid')
        self.assertEqual(member['assignedRole'], 'cashier')
        directory = self.q('TEAM_DIRECTORY', user=self.staff)[0]
        self.assertEqual(directory['cashierAssigned'], 1)
        self.assertEqual(directory['membershipWitness'], 'staff-code:2')
        self.assertEqual(self.db.execute("SELECT COUNT(*) FROM kb_fin_event WHERE kind='grant'").fetchone()[0], 1)
        self.assertIsNone(self.fx.plan(self.staff))
        args = ('agency', 'staff-code', '2', 'guide')
        self.assertFalse(self.q('TEAM_CHANGE_DUTY', args, self.staff))
        self.assertEqual(self.q('TEAM_CHANGE_DUTY', args)[0]['version'], 3)
        self.assertFalse(self.q('TEAM_CHANGE_DUTY', args))
        self.assertEqual(self.status(), ('viewer', 0, 1, 3, 'staff-code:3'))
        self.assertEqual(self.q('TEAM_DIRECTORY', user=self.staff)[0]['guideAssigned'], 1)
        self.assertFalse(self.db.execute("SELECT 1 FROM kb_fin_access WHERE uid='staff'").fetchall())
        self.q('CHANGE', ('agency', 'staff-code', '3', 'operator'))
        self.assertEqual(self.status(), ('operator', 0, 0, 4, 'staff-code:4'))
        self.q('TEAM_CHANGE_DUTY', ('agency', 'staff-code', '4', 'cashier'))
        self.assertEqual(self.status(), ('viewer', 1, 0, 5, 'staff-code:5'))
        self.q('REVOKE', ('agency', 'staff-code', '5'))
        self.assertFalse(self.q('ACCEPTED', token, self.staff))
        self.assertFalse(self.q('TEAM_DIRECTORY', user=self.staff))
        self.assertFalse(self.q('TEAM_MEMBERS', ('agency',)))
        self.q('INVITE_CODE', ('agency', 'second', fixture.hashed('second'), 'viewer'))
        self.q('ACCEPT', (fixture.hashed('second'),), self.staff)
        self.assertEqual(self.status(), ('viewer', 0, 0, 2, 'second:2'))

    def test_pending_and_revoked_code(self):
        token = self.invite('guide')
        self.assertFalse(self.q('TEAM_CHANGE_DUTY', ('agency', 'staff-code', '1', 'cashier')))
        self.assertTrue(self.q('REVOKE', ('agency', 'staff-code', '1')))
        self.assertFalse(self.q('TEAM_INVITATION_PREVIEW', token, self.staff))
        self.assertFalse(self.q('ACCEPT', token, self.staff))

    def test_guide_no_finance_or_sales(self):
        token = self.invite('guide')
        self.q('ACCEPT', token, self.staff)
        self.assertEqual(self.status(), ('viewer', 0, 1, 2, 'staff-code:2'))
        self.assertFalse(self.db.execute("SELECT 1 FROM kb_fin_access WHERE uid='staff'").fetchall())
        self.assertIsNone(self.fx.plan(self.staff))
        self.q('CHANGE', ('agency', 'staff-code', '2', 'viewer'))
        self.assertEqual(self.status(), ('viewer', 0, 0, 3, 'staff-code:3'))

    def test_cash_only_member_collects_requested_amount_after_owner_enables_policy(self):
        ledger = finance.Finance04()
        ledger.setUp()
        self.addCleanup(ledger.doCleanups)
        ledger.db.executescript(fixture.source_migration('business14_departure_operations.sql'))
        member = ledger.fixture
        request = ledger.post('request', 1000, sale='A')
        member.runq('TEAM_CHANGE_DUTY', ('agency', 'invite', '2', 'cashier'))
        self.assertFalse(member.get('B', ledger.staff))
        self.assertFalse(ledger.read('access', ledger.staff)[0]['canCollect'])
        self.assertFalse(ledger.read('sales', ledger.staff))
        ledger.post('collect', 1000, ledger.staff, sale='A', ref=request, ok=False)
        ledger.post('policy', target='cashier')
        access = ledger.read('access', ledger.staff)[0]
        self.assertTrue(access['canCollect'])
        self.assertFalse(access['owner'] or access['canRequest'])
        self.assertEqual([row['id'] for row in ledger.read('sales', ledger.staff)], ['A'])
        ledger.post('collect', 999, ledger.staff, sale='A', ref=request, ok=False)
        ledger.post('collect', 1000, ledger.staff, sale='B', ok=False)
        ledger.post('collect', 1000, ledger.staff, sale='A', ref=request)
        ledger.post('collect', 1000, ledger.staff, sale='A', ref=request, ok=False)
        self.assertEqual(ledger.balance()['staff'][0], 1000)
        ledger.post('revoke', target='staff')
        self.assertFalse(ledger.read('access', ledger.staff))
        self.assertEqual(member.runq('TEAM_MEMBERS', ('agency',))[0]['assignedRole'], 'viewer')
        ledger.post('recoverCash', 1000, source='staff', note='Returned to owner')
        self.assertEqual(ledger.balance()['staff'][0], 0)

    def test_verified_owner_and_single_handoff(self):
        self.assertFalse(self.q('OWNER_OFFER', ('agency', 'invalid', fixture.hashed('invalid'))))
        payload = dict(name='Agency', slug='agency', country='UZ', currency='UZS', email='', phone='',
                       workspace=dict(city='Tashkent', accent='#101010', logo=''), ownerPending=True)
        self.q('INIT_WORKSPACE', ('request-uuid', 'same-hash', 'agency', json.dumps(payload)))
        self.assertEqual(self.db.execute("SELECT role,pending FROM kb_team_access").fetchone()[:], ('operator', 1))
        bad = ('agency', 'wrong', fixture.hashed('wrong'))
        self.q('OWNER_OFFER', bad)
        self.q('TEAM_BIND_OWNER', (*bad, 'unrelated@example.invalid'))
        self.q('TEAM_ASSERT', (*bad, 'owner'))
        self.assertFalse(self.q('TEAM_INVITATION_PREVIEW', bad[2:], self.staff))
        self.assertFalse(self.q('TEAM_OWNER_KEEP_MANAGER', (bad[2], 'manager', fixture.hashed('manager')), self.staff))
        self.assertEqual(self.q('TEAM_OWNER_INBOX', ('agency',))[0]['boundEmail'], 'unrelated@example.invalid')
        self.q('OWNER_REVOKE', ('agency', 'wrong', '1'))
        args = ('agency', 'correct', fixture.hashed('correct'))
        self.q('OWNER_OFFER', args)
        self.q('TEAM_BIND_OWNER', (*args, 'user1@example.invalid'))
        self.q('TEAM_ASSERT', (*args, 'owner'))
        token = args[2:]
        self.assertEqual(self.q('TEAM_INVITATION_PREVIEW', token, self.staff)[0]['assignedRole'], 'owner')
        self.assertFalse(self.q('OWNER_OFFER', ('agency', 'extra', fixture.hashed('extra'))))
        self.q('TEAM_OWNER_KEEP_MANAGER', (*token, 'manager', fixture.hashed('manager')), self.staff)
        self.q('OWNER_TRANSFER', (*token, 'manager'), self.staff)
        for key in ('OWNER_MARK_INVITE', 'OWNER_CLOSE_SETUP', 'OWNER_CLEAR_REVIEW', 'OWNER_ASSERT'):
            self.q(key, token, self.staff)
        self.assertEqual(self.q('TEAM_DIRECTORY')[0]['role'], 'operator')
        self.assertEqual(self.q('TEAM_DIRECTORY', user=self.staff)[0]['role'], 'owner')
        self.assertEqual(self.q('OWNER_ACCEPTED', token, self.staff)[0]['role'], 'owner')
        self.assertFalse(self.q('OWNER_OFFER', ('agency', 'extra', fixture.hashed('extra')), self.staff))
        self.assertFalse(self.db.execute("SELECT 1 FROM kb_team_access WHERE pending=1").fetchall())
        def access(account):
            return self.db.execute(finance.SQL['access'], (*account, 'agency')).fetchone()
        self.assertFalse(access(self.fx.a)['owner'])
        self.assertTrue(access(self.staff)['owner'])


if __name__ == '__main__':
    unittest.main()
