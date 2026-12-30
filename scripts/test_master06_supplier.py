"""Master 06 write guards on real native leases and the cumulative SQL release.

The Rust and local Worker suites separately cover command validation and proof
verification. Here we run the exact SQL after simulating changes between an
authorization read and the guarded INSERT.
"""
import json
from pathlib import Path
import sqlite3
import unittest
from uuid import uuid4

import test_native_business_onboarding as native


ROOT = Path(__file__).resolve().parents[1]
SQL = {p.stem: p.read_text() for p in (ROOT/'src'/'suppliers').glob('*.sql')}
PROOF = 'a3' * 32
SIGNATURE = dict(digest=PROOF, signature='s' * 86)


def uid():
    return str(uuid4())


class SupplierWrites(unittest.TestCase):
    def setUp(self):
        fixture = native.NativeBusiness()
        fixture.setUp()
        self.addCleanup(fixture.doCleanups)
        fixture.create()
        self.db = fixture.db
        migration = ROOT/'migrations'
        manifest = json.loads((migration/'business-additive-release.json').read_text())
        for row in manifest['migrations']:
            self.db.executescript((migration/row['file']).read_text())
        self.db.executescript((migration/'business18_supplier.sql').read_text())
        self.db.row_factory = sqlite3.Row
        self.agency = (*fixture.a, 'agency')
        self.hotel = (*fixture.b, 'supplier')
        self.other = (*fixture.b, 'other')
        self.thread = uid()
        self.db.execute("UPDATE kb_org SET legal='verified' WHERE id='agency'")
        self.db.executemany("INSERT INTO kb_org VALUES(?,'staff',?,'h',?,?,1,'verified')",
                            [('supplier','s','Hotel','hotel'), ('other','o','Other','other')])

    def query(self, sql, session, *args):
        return [dict(r) for r in self.db.execute(SQL[sql], (*session, *args))]

    def invite(self, session=None, **fields):
        data = dict(id=self.thread, action='invite', side='agency', targetSlug='hotel',
                    component='hotel', title='Rooms', publicKey='inviter-key')
        data.update(fields)
        return self.query('invite', session or self.agency, json.dumps(data), PROOF)

    def post(self, session, action, revision, state, version=0, active=0, *, payload=None,
             thread=None, command_id=None):
        data = dict(action=action, id=command_id or uid(), revision=revision, state=state,
                    version=version, active=active, payload=payload or {})
        return self.query('post', session, thread or self.thread, json.dumps(data), PROOF)

    def joined(self):
        self.assertEqual(self.invite(), [dict(revision=1)])
        self.assertEqual(self.post(self.hotel, 'join', 1, 'open', payload=dict(publicKey='hotel-key')),
                         [dict(revision=2)])

    def scope(self, session):
        return self.query('scope', session, self.thread)

    def rates(self):
        return [dict(r) for r in self.db.execute('SELECT * FROM kb_supplier_rates')]

    def test_targeted_invitation_both_directions_and_retries(self):
        self.assertFalse(self.invite(self.hotel, side='supplier', targetSlug='other'))
        self.assertFalse(self.invite(targetSlug='agency'))
        self.assertFalse(self.invite(targetSlug='missing'))
        self.assertTrue(self.invite(self.hotel, side='supplier', targetSlug='agency'))
        self.assertFalse(self.invite(self.hotel, side='supplier', targetSlug='agency'))
        self.assertFalse(self.invite(id=uid()))
        self.assertFalse(self.scope(self.other))
        self.assertFalse(self.query('events', self.other, self.thread))
        self.assertFalse(self.post(self.other, 'join', 1, 'open', payload=dict(publicKey='other')))
        self.assertFalse(self.post(self.hotel, 'join', 1, 'open', payload=dict(publicKey='owner-key')))
        self.assertFalse(self.post(self.agency, 'join', 1, 'open', payload=dict(publicKey='inviter-key')))
        self.assertFalse(self.post(self.agency, 'withdraw', 1, 'withdrawn'))
        self.assertFalse(self.post(self.hotel, 'decline', 1, 'declined'))
        self.assertTrue(self.post(self.agency, 'join', 1, 'open', payload=dict(publicKey='owner-key')))
        scope = self.scope(self.agency)[0]
        self.assertEqual((scope['agencyKey'], scope['supplierKey']), ('owner-key','inviter-key'))
        self.assertEqual([e['revision'] for e in self.query('events',self.hotel,self.thread)], [1,2])

    def test_invite_expiry_boundary_and_redelivery(self):
        now = self.db.execute("SELECT unixepoch()").fetchone()[0]
        self.db.create_function('unixepoch', 0, lambda: now)
        self.assertTrue(self.invite())
        now += 604799
        self.assertEqual(self.scope(self.hotel)[0]['state'], 'invited')
        now += 1
        self.assertEqual(self.scope(self.hotel)[0]['state'], 'expired')
        self.assertFalse(self.post(self.hotel, 'join', 1, 'open', payload=dict(publicKey='new-key')))
        self.assertFalse(self.post(self.agency, 'withdraw', 1, 'withdrawn'))
        self.assertTrue(self.invite(id=uid()))

    def test_duplicate_command_ids_and_stale_writes_leave_log_immutable(self):
        self.joined()
        key = uid()
        self.assertTrue(self.post(self.agency, 'message', 2, 'open', command_id=key))
        self.assertFalse(self.post(self.hotel, 'message', 2, 'open'))
        self.assertFalse(self.post(self.agency, 'message', 3, 'open', command_id=key))
        self.assertFalse(self.post(self.hotel, 'message', 3, 'open', command_id=key))
        for statement in ("UPDATE kb_supplier_log SET payload='{}'", "DELETE FROM kb_supplier_log"):
            with self.assertRaisesRegex(sqlite3.IntegrityError, 'SUPPLIER_EVENT_IMMUTABLE'):
                self.db.execute(statement)
        self.assertEqual(len(self.query('events', self.agency, self.thread)), 3)
        self.assertTrue(self.post(self.hotel, 'end', 3, 'ended'))
        self.assertFalse(self.post(self.agency, 'offer', 4, 'offered', 1))
        self.assertFalse(self.post(self.hotel, 'message', 4, 'ended'))

    def test_owner_change_and_suspension_invalidate_prior_authorization(self):
        self.joined()
        self.assertTrue(self.scope(self.hotel)[0]['intact'])
        self.db.execute("UPDATE kb_org SET legal='suspended' WHERE id='supplier'")
        self.assertFalse(self.scope(self.hotel))
        self.assertFalse(self.scope(self.agency)[0]['intact'])
        self.assertFalse(self.post(self.agency, 'offer', 2, 'offered', 1))
        self.db.execute("INSERT INTO kb_people(uid) VALUES('new-owner')")
        self.db.execute("UPDATE kb_org SET legal='verified',owner='new-owner' WHERE id='supplier'")
        self.assertFalse(self.scope(self.hotel))
        self.assertFalse(self.scope(self.agency)[0]['intact'])
        self.assertFalse(self.post(self.agency, 'offer', 2, 'offered', 1))
        self.assertTrue(self.post(self.agency, 'end', 2, 'ended'))

    def test_admin_revocation_device_and_session_are_checked_again_at_write(self):
        self.joined()
        delegated = (*self.hotel[:2], 'agency')
        self.db.execute("""INSERT INTO kb_invitation
            VALUES('delegated','agency','team@example.invalid','delegated','admin',
                   unixepoch()+86400,'staff',NULL,2)""")
        self.assertEqual(self.scope(delegated)[0]['role'], 'admin')
        self.assertFalse(self.invite(delegated, id=uid(), title='Owner only'))
        self.assertTrue(self.post(delegated, 'offer', 2, 'offered', 1))
        self.assertFalse(self.post(self.hotel, 'accept', 3, 'accepted', 1, payload=dict(digest=PROOF)))
        self.assertFalse(self.post(delegated, 'end', 3, 'ended', 1))
        self.db.execute("UPDATE kb_invitation SET revoked=unixepoch() WHERE id='delegated'")
        self.assertFalse(self.scope(delegated))
        self.assertFalse(self.query('events', delegated, self.thread))
        self.assertFalse(self.post(delegated, 'message', 3, 'offered', 1))
        self.assertFalse(self.post((self.agency[0],self.hotel[1],'agency'), 'end', 3, 'ended', 1))
        self.assertTrue(self.scope(self.agency))
        self.db.execute("UPDATE iumrah_account_sessions SET revoked_at=? WHERE token_hash=?",
                        (native.PAST, self.agency[0]))
        self.assertFalse(self.post(self.agency, 'end', 3, 'ended', 1))
        self.assertFalse(self.scope(self.agency))
        self.assertTrue(self.post(self.hotel, 'end', 3, 'ended', 1))

    def test_same_version_needs_two_distinct_verified_organizations(self):
        self.joined()
        self.assertFalse(self.post(self.hotel,'request',2,'requested'))
        self.assertTrue(self.post(self.agency,'request',2,'requested'))
        self.assertFalse(self.post(self.hotel,'offer',3,'offered',2))
        terms = dict(number='H1', kind='price', unit='person', currency='USD', startDay=20999,
                     endDay=21099, tariffMinor=15000, paymentDays=7, releaseDays=0, quota=0)
        self.assertTrue(self.post(self.hotel,'offer',3,'offered',1,payload=dict(terms=terms)))
        self.assertFalse(self.post(self.hotel,'accept',4,'accepted',1,payload=dict(digest=PROOF)))
        self.assertTrue(self.post(self.agency,'accept',4,'accepted',1,payload=dict(digest=PROOF)))
        self.assertFalse(self.post(self.agency,'sign',5,'active',1,1,payload=SIGNATURE))
        self.assertFalse(self.post(self.hotel,'sign',5,'accepted',1,payload=dict(SIGNATURE,digest='b'*64)))
        self.assertTrue(self.post(self.agency,'sign',5,'accepted',1,payload=SIGNATURE))
        self.assertFalse(self.post(self.agency,'sign',6,'active',1,1,payload=SIGNATURE))
        self.assertEqual(self.rates(), [])
        self.db.execute("UPDATE kb_org SET legal='unverified' WHERE id='supplier'")
        self.assertFalse(self.post(self.hotel,'sign',6,'active',1,1,payload=SIGNATURE))
        self.db.execute("UPDATE kb_org SET legal='verified' WHERE id='supplier'")
        self.assertTrue(self.post(self.hotel,'sign',6,'active',1,1,payload=SIGNATURE))
        self.assertEqual([(r['org'], r['revision'], r['tariffMinor']) for r in self.rates()],
                         [('agency',1,15000)])
        self.assertTrue(self.post(self.hotel,'offer',7,'offered',2,1,payload=dict(terms=dict(terms,tariffMinor=17000))))
        self.assertEqual(self.rates()[0]['tariffMinor'], 15000)
        self.db.execute("UPDATE kb_org SET name='New name' WHERE id='supplier'")
        self.assertFalse(self.scope(self.hotel)[0]['intact'])
        self.assertEqual(self.rates(), [])
        self.assertFalse(self.post(self.agency,'accept',8,'accepted',2,1,payload=dict(digest=PROOF)))

    def test_import_is_revision_scoped_and_never_visible_to_an_unrelated_tenant(self):
        self.joined()
        partner, pdf = uid(), uid()
        document = 'v2:' + 'abc1' * 60
        self.db.execute("INSERT INTO kb_partner VALUES('agency',?,'Hotel','hotel','',1,0,'owner',1,'owner',1)",(partner,))
        self.db.execute("""INSERT INTO kb_partner_contract VALUES('agency',?,?,'N1','price',20900,21100,0,10,
                       2000,'USD','person',0,1,0,'owner',1,'owner',1,?)""",(pdf,partner,document))
        payload = dict(importID=pdf,importRevision=1,pdfSHA256='9'*64)
        self.assertTrue(self.query('import',self.agency,self.thread,pdf,'1'))
        self.assertFalse(self.query('import',self.hotel,self.thread,pdf,'1'))
        self.assertFalse(self.query('original',self.hotel,self.thread,'1'))
        self.db.execute("UPDATE kb_partner_contract SET revision=2 WHERE id=?", (pdf,))
        self.assertFalse(self.post(self.agency,'import',2,'offered',1,payload=payload))
        payload.update(importRevision=2)
        self.assertFalse(self.post(self.hotel,'import',2,'offered',1,payload=payload))
        self.assertTrue(self.post(self.agency,'import',2,'offered',1,payload=payload))
        self.assertFalse(self.query('original',self.other,self.thread,'1'))
        self.assertFalse(self.query('original',self.hotel,self.thread,'2'))
        self.assertEqual(self.query('original',self.hotel,self.thread,'1')[0]['document'], document)
        self.assertEqual(self.query('confirmations',self.agency)[0]['confirmed'], 0)
        self.assertFalse(self.query('confirmations',self.hotel))
        second = uid()
        self.assertTrue(self.invite(id=second, title='Different contract'))
        self.assertTrue(self.post(self.hotel,'join',1,'open',thread=second,payload=dict(publicKey='another-key')))
        self.assertFalse(self.post(self.agency,'import',2,'offered',1,thread=second,payload=payload))


if __name__ == '__main__':
    unittest.main()
