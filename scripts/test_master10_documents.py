"""Publication, read fences and delivery using the same SQL as the Worker."""
import json
import unittest
from uuid import uuid4

import test_master04_ops as journey
import test_master04_delivery as notices


class GroupDocuments(unittest.TestCase):
    def setUp(self):
        self.trip = f = journey.Journey()
        f.setUp()
        self.addCleanup(f.doCleanups)
        self.db = f.db
        self.db.execute("UPDATE kb_org SET legal='verified' WHERE id='agency'")
        self.db.execute("UPDATE kb_company_verification SET status='verified' WHERE org='agency'")
        self.db.execute("INSERT INTO kb_org VALUES('hotel','staff','supplier','h','Hotel','hotel',1,'verified')")
        f.plan['mode'] = 'iumrah'
        f.plan['groups'][0]['seats'] = 2
        f.plan['groups'][1]['seats'] = 48
        token = self.db.execute("SELECT token FROM kb_departure_member WHERE uid='owner'").fetchone()[0]
        f.plan['tasks'] = [
            dict(id=str(uuid4()), groupID=g, component=k, memberToken=token, assigneeID='owner',
                 serviceDay=24000, dueDay=23990, status='done', route='iumrah')
            for g in ('one', 'two') for k in ('flight', 'hotel', 'visa')]
        self.assertTrue(f.save_plan())

    def assign(self, group='one', sale='test'):
        self.assertTrue(self.trip.runsql('person', self.trip.admin, sale, '1', group, journey.SEALED, '0'))

    def order(self, kind='flight', group='one'):
        key = str(uuid4())
        item = dict(id=key, revision=0, agency='agency', agencyName='Agency',
                    supplier='hotel', supplierName='Hotel',
                    spec=dict(departure='D', groupID=group, component=kind, source='catalog',
                              quantity=2, startDay=24000, endDay=24000, listingID=str(uuid4())),
                    quote=dict(days=[dict(day=24000,priceMinor=100)],totalMinor=200, currency='USD', token='x'*64,
                               unit='room_night' if kind=='hotel' else 'person'))
        self.change(item, 'hold', 'held')
        selected = dict(id=key, revision=1, token=item['quote']['token'], command=str(uuid4()), fee=0)
        self.db.execute("""INSERT INTO kb_fulfillment_event(org,departure,revision,id,actor,action,
            fingerprint,payload)
            SELECT 'agency','D',coalesce(max(revision),0)+1,?,'owner','run',?,?
            FROM kb_fulfillment_event WHERE org='agency' AND departure='D'""",
            (str(uuid4()), 'c'*64, json.dumps(dict(orders=[selected]))))
        pending = self.db.execute("SELECT data FROM kb_supply_order WHERE id=?",(key,)).fetchone()[0]
        return json.loads(pending)

    def change(self, item, action='confirm', status='confirmed'):
        item.update(revision=item['revision'] + 1, status=status)
        if status == 'confirmed':
            item['reference'] = 'REF-'+item['id']
        buyer = action in ('hold', 'submit', 'cancel')
        self.db.execute("""INSERT INTO kb_supply_log(id,revision,org,actor,command,action,
          fingerprint,agency,supplier,departure,group_id,listing,quantity,status,expires,data)
          VALUES(?,?,?,?,?,?,'0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef',
          'agency','hotel','D',?,?,2,?,unixepoch()+600,?)""",
          (item['id'], item['revision'], 'agency' if buyer else 'hotel', 'owner' if buyer else 'staff',
           item['id'] if action=='hold' else str(uuid4()), action, item['spec']['groupID'],
           item['spec']['listingID'], status, json.dumps(item)))
        return item

    def issue(self, kind='ticket', sale='test', witness=None):
        rows = self.trip.runsql('issue', self.trip.admin, sale, '1', kind, '1', journey.PDF,
                                'values', witness=witness)
        if rows:
            self.assertEqual(rows[0]['issuedRevision'], self.trip.scope(self.trip.admin)['revision'])
            return str(rows[0]['version'])

    def read(self, version, kind='ticket', sale='test', slot='1'):
        return self.db.execute(journey.SQL['document'], ('agency',sale,slot,kind,version)).fetchone()

    def index(self):
        row = self.db.execute(journey.SQL['public'], ('agency','test','1')).fetchone()
        return {d['kind']:d['version'] for d in json.loads(row['documents'])}

    def staff(self):
        return self.trip.runsql('people', self.trip.admin, '0')[0]

    def test_only_matching_group_confirmation_releases_each_kind(self):
        self.assertEqual(json.loads(self.staff()['allowed']), [])
        self.assertFalse(self.issue())
        self.change(self.order('flight','two'))
        self.assign()
        self.assertFalse(self.issue())
        order = self.order()
        self.assertFalse(self.issue())
        old = self.trip.args(self.trip.admin)
        self.change(order)
        self.assertFalse(self.issue(witness=old))
        self.assertEqual(json.loads(self.staff()['allowed']), ['ticket'])
        self.assertFalse(self.issue('voucher'))
        self.assertFalse(self.issue('visa'))
        version = self.issue()
        self.assertTrue(version)
        self.assertFalse(self.issue())
        for doc, kind in [('voucher','hotel'),('visa','visa')]:
            self.change(self.order(kind))
            self.assertTrue(self.issue(doc))
        self.assertEqual(set(self.index()), {'ticket','voucher','visa'})
        self.assertFalse(self.read(version, slot='2'))
        self.assertFalse(self.read(version, sale='another'))
        self.assertFalse(self.read(version, kind='visa'))

    def test_one_family_two_issued_pdfs_are_never_interchangeable(self):
        self.db.execute("UPDATE kb_active_sale SET party=2 WHERE org='agency' AND id='test'")
        self.db.execute("INSERT INTO kb_active_traveler VALUES('agency','test',2,'other',NULL,2)")
        self.db.execute("""INSERT INTO kb_scan_event(org,sale,slot,revision,kind,method)
           VALUES ('agency','test',2,2,'verified','manual')""")
        self.assign()
        self.assertTrue(self.trip.runsql('person', self.trip.admin, 'test','2','one',journey.SEALED,'0'))
        self.change(self.order())
        first = self.issue()
        self.assertTrue(self.read(first))
        self.assertFalse(self.read(first, slot='2'))
        self.assertFalse(self.trip.runsql('issue', self.trip.admin,'test','2','ticket','1',journey.PDF,'values'))
        row = self.trip.runsql('issue', self.trip.admin,'test','2','ticket','1',journey.PDF+'AB','other')[0]
        second = str(row['version'])
        self.assertFalse(self.read(second))
        self.assertEqual(self.read(second,slot='2')['cipher'], journey.PDF+'AB')
        self.assertEqual(self.read(first)['cipher'], journey.PDF)
        self.assertTrue(self.trip.runsql('revoke', self.trip.admin,'test','2','ticket',second))
        self.assertFalse(self.read(second,slot='2'))
        self.assertTrue(self.read(first))

    def test_cancel_withdraws_only_affected_file_and_reissue_has_new_binding(self):
        self.assign()
        ticket = self.change(self.order())
        self.change(self.order('hotel'))
        current = self.issue()
        voucher = self.issue('voucher')
        self.assertTrue(self.read(current))
        self.change(ticket,'cancel','cancelPending')
        self.assertFalse(self.read(current))
        self.assertEqual(self.index(), {'voucher':int(voucher)})
        self.assertTrue(self.read(voucher,'voucher'))
        self.assertFalse(self.issue())
        self.change(ticket,'approveCancel','cancelled')
        self.change(self.order())
        self.assertFalse(self.read(current))
        new = self.issue()
        self.assertGreater(int(new), int(current))
        self.assertFalse(self.read(current))
        self.assertTrue(self.read(new))
        self.assertEqual(self.db.execute("""SELECT count(*) FROM kb_journey_document_log
            WHERE kind='ticket' AND version=? AND action='revoke'""",(current,)).fetchone()[0], 1)

    def test_move_back_does_not_restore_old_slot_or_group_authority(self):
        self.assign()
        self.change(self.order())
        self.change(self.order(group='two'))
        old = self.issue()
        self.assertTrue(self.read(old))
        self.assign('two')
        self.assertFalse(self.read(old))
        self.assign('one')
        self.assertFalse(self.read(old))
        fresh = self.issue()
        self.assertTrue(self.read(fresh))
        self.db.execute("UPDATE kb_active_traveler SET revision=revision+1")
        self.assertFalse(self.read(fresh))
        self.assertFalse(self.issue())
        self.assertFalse(self.index())

    def test_old_upload_is_quarantined_after_enabling_managed_mode(self):
        self.trip.plan['mode']='hybrid'
        self.assertTrue(self.trip.save_plan())
        self.assertIsNone(self.staff()['allowed'])
        old = self.issue()
        self.assertTrue(self.read(old))
        self.trip.plan['mode']='iumrah'
        self.assertTrue(self.trip.save_plan())
        self.assertFalse(self.read(old))
        self.assign()
        self.change(self.order())
        self.assertFalse(self.index())
        self.assertTrue(self.issue())

    def test_lost_verification_also_fences_pending_notifications(self):
        actor = (*self.trip.f.employee, "agency", "test", "one")
        self.db.execute(notices.CONNECT["ISSUE"], (*actor, "token-hash", "cipher"))
        self.db.execute(notices.CONNECT["ENQUEUE"], (*actor, "sms", "id-sms"))
        self.db.execute("UPDATE kb_connect_delivery SET state='accepted'")
        self.assign()
        self.change(self.order())
        version = self.issue()
        self.db.execute("UPDATE kb_connect_job SET due=unixepoch()-1 WHERE topic='document'")
        jobs = lambda: self.db.execute(notices.SQL['due'], ('["agency"]',)).fetchall()
        job = next(r for r in jobs() if r['topic']=='document')
        clock = self.trip.scope(self.trip.admin)['revision']
        self.db.execute("UPDATE kb_org SET legal='suspended' WHERE id='hotel'")
        self.assertGreater(self.trip.scope(self.trip.admin)['revision'], clock)
        self.assertFalse(self.read(version))
        self.assertFalse(self.index())
        self.assertFalse(json.loads(self.staff()['documents']))
        self.assertFalse([r for r in jobs() if r['topic']=='document'])
        self.assertFalse(self.db.execute(notices.SQL['claim_doc'], notices.Delivery().guard(job)).fetchone())
