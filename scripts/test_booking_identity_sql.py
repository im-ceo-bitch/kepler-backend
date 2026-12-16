#!/usr/bin/env python3
"""Run the exact Rust booking-identity SQL against isolated SQLite data.
This checks storage semantics, not Rust compilation or real Cloudflare D1.
"""
import re
import sqlite3
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]
SQL = dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT / 'src/booking_identity.rs').read_text()))
NOW = '2026-12-16T10:00:00.000Z'
ACT = dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT / 'src/hotel_booking_account.rs').read_text()))
TRIP = dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT / 'src/hotel_trip_http.rs').read_text()))


class BookingIdentity(unittest.TestCase):
    def setUp(self):
        self.tmp = TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.path = Path(self.tmp.name) / 'fixture.sqlite'
        self.db = sqlite3.connect(self.path)
        self.addCleanup(self.db.close)
        self.db.execute('PRAGMA foreign_keys=ON')
        self.db.executescript((ROOT/'tests/fixtures/hotels-schema.sql').read_text())
        self.db.executescript((ROOT/'tests/fixtures/booking-identity-schema.sql').read_text())
        self.db.commit()
    def allocate(self, db=None):
        db = self.db if db is None else db
        return db.execute(SQL['ALLOCATE']).fetchone()[0]
    def create(self, booking, number, db=None, trip=None, status='availability_check'):
        db = self.db if db is None else db
        with db:
            db.execute(SQL['CREATE_PILGRIM'], ('Test','Person','Test Person','+998000000000','test@example.invalid',NOW,booking))
            db.execute(SQL['CREATE_TRIP'], (trip or 'trip-'+booking,booking,number,status,'2027-01-01','2027-01-08','{"test":true}',NOW))
        return db.execute('SELECT pilgrim_id,booking_number,pricing_snapshot_json FROM pilgrim_trips WHERE booking_id=?',(booking,)).fetchone()
    def test_first_and_next_number(self):
        self.assertEqual(self.allocate(),1)
        self.assertEqual(self.allocate(),2)
    def test_existing_max(self):
        self.create('a',100)
        self.assertEqual(self.allocate(),101)
    def test_atomic_create(self):
        row = self.create('a',self.allocate())
        self.assertEqual(row[1:],(1,'{}'))
        self.assertEqual(self.db.execute('SELECT id FROM pilgrims').fetchall(),[(row[0],)])
    def test_competing_winner_reused(self):
        first=self.create('a',self.allocate())
        other=sqlite3.connect(self.path)
        self.addCleanup(other.close)
        other.execute('PRAGMA foreign_keys=ON')
        second=self.create('a',self.allocate(other),other,trip='other')
        self.assertEqual(first,second)
        self.assertEqual(self.db.execute('SELECT COUNT(*) FROM pilgrims').fetchone(),(1,))
    def test_rollback_no_orphan(self):
        with self.assertRaises(sqlite3.IntegrityError):
            self.create('a',1,status='invalid')
        self.assertEqual(self.db.execute('SELECT COUNT(*) FROM pilgrims').fetchone(),(0,))
    def test_unique_number_conflict_rollback(self):
        self.create('a',1)
        with self.assertRaises(sqlite3.IntegrityError):self.create('b',1)
        self.assertEqual(self.db.execute('SELECT COUNT(*) FROM pilgrims').fetchone(),(1,))
    def test_repair_missing_number_only(self):
        self.create('a',None)
        number=self.allocate()
        self.db.execute(SQL['REPAIR_NUMBER'],(number,'a'))
        self.db.execute(SQL['REPAIR_NUMBER'],(number+1,'a'))
        self.assertEqual(self.db.execute('SELECT booking_number FROM pilgrim_trips').fetchone(),(number,))
    def test_stats_owner_scope(self):
        pid=self.create('a',1)[0]
        other=self.create('b',2)[0]
        self.db.execute(SQL['RECALC'],(pid,NOW))
        self.assertEqual(self.db.execute('SELECT total_trips,last_trip_at FROM pilgrims WHERE id=?',(pid,)).fetchone(),(1,'2027-01-08'))
        self.assertEqual(self.db.execute('SELECT total_trips,last_trip_at FROM pilgrims WHERE id=?',(other,)).fetchone(),(0,None))
    def test_stats_no_trips(self):
        pid=self.create('a',1)[0]
        self.db.execute('DELETE FROM pilgrim_trips WHERE pilgrim_id=?',(pid,))
        self.db.execute(SQL['RECALC'],(pid,NOW))
        self.assertEqual(self.db.execute('SELECT total_trips,last_trip_at FROM pilgrims WHERE id=?',(pid,)).fetchone(),(0,None))

    def test_pricing_snapshot_immutable(self):
        self.create('a',1)
        self.db.execute(SQL['ATTACH_PRICE'],('{"quoteId":"q1"}',NOW,'a'))
        self.db.execute(SQL['ATTACH_PRICE'],('{"quoteId":"q2"}',NOW,'a'))
        self.assertEqual(self.db.execute('SELECT pricing_snapshot_json FROM pilgrim_trips').fetchone(),('{"quoteId":"q1"}',))
    def test_price_attach_owner_scope(self):
        self.create('a',1);self.create('b',2)
        self.db.execute(SQL['ATTACH_PRICE'],('{"quoteId":"q1"}',NOW,'a'))
        self.assertEqual(self.db.execute("SELECT pricing_snapshot_json FROM pilgrim_trips WHERE booking_id='b'").fetchone(),('{}',))
    def test_pending_receipt_timing(self):
        self.create('a',1,status='payment_pending')
        self.db.executemany("INSERT INTO booking_payment_receipts(id,booking_id,review_status,created_at,payment_method,object_key,content_type) VALUES(?,?,?,?,'visa',hex(randomblob(16)),'application/pdf')",[('x','a','submitted',NOW),('y','a','submitted','2026-12-16T10:03:00.000Z'),('z','a','rejected','2026-12-16T09:00:00.000Z')])
        self.db.execute(SQL['PAYMENT_TIMING'],(0,0,NOW,0,'a'))
        self.assertEqual(self.db.execute('SELECT payment_status,payment_received_at,payment_confirmation_deadline_at FROM pilgrim_trips').fetchone(),('receipt_submitted',NOW,'2026-12-16T10:10:00.000Z'))
    def test_approved_payment_clears_deadline(self):
        self.create('a',1,status='payment_pending')
        self.db.execute(SQL['PAYMENT_TIMING'],(1,10000,NOW,0,'a'))
        self.assertEqual(self.db.execute('SELECT payment_status,payment_received_at,payment_confirmation_deadline_at FROM pilgrim_trips').fetchone(),('paid',NOW,None))
    def test_partial_payment_no_receipt(self):
        self.create('a',1,status='payment_pending')
        self.db.execute(SQL['PAYMENT_TIMING'],(0,100,NOW,0,'a'))
        self.assertEqual(self.db.execute('SELECT payment_status,payment_received_at,payment_confirmation_deadline_at FROM pilgrim_trips').fetchone(),('partially_paid',None,None))
    def test_closed_trip_unchanged(self):
        self.create('a',1,status='booking_confirmed')
        self.db.execute(SQL['PAYMENT_TIMING'],(1,100,NOW,1,'a'))
        self.assertEqual(self.db.execute('SELECT payment_status FROM pilgrim_trips').fetchone(),('',))
    def test_availability_timer_scoped(self):
        self.create('a',1);self.create('b',2)
        self.db.execute(SQL['AVAILABILITY_TIMER'],(NOW,'2026-12-16T16:00:00.000Z','a'))
        self.assertEqual(self.db.execute("SELECT availability_started_at,availability_deadline_at FROM pilgrim_trips WHERE booking_id='a'").fetchone(),(NOW,'2026-12-16T16:00:00.000Z'))
        self.assertEqual(self.db.execute("SELECT availability_deadline_at FROM pilgrim_trips WHERE booking_id='b'").fetchone(),(None,))

    def activate(self,pid,booking='a',salt='salt',hash='hash',session='session'):
        with self.db:
            self.db.execute(ACT['ACTIVATE_ACCOUNT'],(pid,salt,hash,100000,NOW,booking)).fetchall()
            self.db.execute(ACT['ACTIVATE_SESSION'],(session,NOW,'2099-01-01',pid,hash,salt,100000,booking))

    def test_activate_and_session(self):
        pid=self.create('a',1)[0]
        self.activate(pid)
        self.assertEqual(self.db.execute('SELECT pilgrim_id FROM iumrah_account_sessions').fetchall(),[(pid,)])
        self.assertEqual(self.db.execute('SELECT password_hash FROM iumrah_accounts').fetchone(),('hash',))
    def test_activate_already_active(self):
        pid=self.create('a',1)[0];self.activate(pid);self.activate(pid,salt='second',hash='second',session='other')
        self.assertEqual(self.db.execute('SELECT token_hash FROM iumrah_account_sessions').fetchall(),[('session',)])
        self.assertEqual(self.db.execute('SELECT password_hash FROM iumrah_accounts').fetchone(),('hash',))
    def test_activate_closed_trip(self):
        pid=self.create('a',1,status='completed')[0];self.activate(pid)
        self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_accounts').fetchone(),(0,))
    def test_activate_wrong_trip(self):
        pid=self.create('a',1)[0];self.create('b',2);self.activate(pid,'b')
        self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_account_sessions').fetchone(),(0,))
    def test_activate_rollback(self):
        pid=self.create('a',1)[0];other=self.create('b',2)[0];self.activate(other,'b')
        with self.assertRaises(sqlite3.IntegrityError):self.activate(pid)
        self.assertEqual(self.db.execute('SELECT pilgrim_id FROM iumrah_accounts').fetchall(),[(other,)])
    def test_move_and_delete_orphan(self):
        old=self.create('a',1)[0];new=self.create('b',2)[0]
        self.db.execute(SQL['MOVE_TRIP'],(new,NOW,'a',old)).fetchall();self.db.execute(SQL['DELETE_ORPHAN'],(old,))
        self.assertEqual(self.db.execute(TRIP['OWN_TRIP'],('a',new)).fetchone()[2],new)
        self.assertIsNone(self.db.execute(TRIP['OWN_TRIP'],('a',old)).fetchone())
        self.assertEqual(len(self.db.execute(TRIP['LIST'],(new,)).fetchall()),2)
    def test_move_claimed_forbidden(self):
        old=self.create('a',1)[0];new=self.create('b',2)[0];self.activate(old)
        self.assertEqual(self.db.execute(SQL['MOVE_TRIP'],(new,NOW,'a',old)).fetchall(),[])
        self.db.execute(SQL['DELETE_ORPHAN'],(old,))
        self.assertIsNotNone(self.db.execute(TRIP['OWN_TRIP'],('a',old)).fetchone())
    def test_esim_owner_scoping(self):
        self.db.executemany("INSERT INTO booking_esims(id,booking_id,created_at,updated_at) VALUES(?,?,?,?)", [('a','booking-a',NOW,NOW),('b','booking-b',NOW,NOW)])
        self.db.execute(TRIP['SYNC_ESIM'],('provider',100,50,50,7,'ready','ready','ready','smdp','activation','lpa',None,None,NOW,'a','booking-b'))
        self.assertEqual(self.db.execute('SELECT total_mb FROM booking_esims WHERE id=\'a\'').fetchone(),(0.0,))
        self.assertIsNone(self.db.execute(TRIP['READ_ESIM'],('a','booking-b')).fetchone())
        self.assertEqual(len(self.db.execute(TRIP['ESIMS'],('booking-a',)).fetchall()),1)

if __name__ == '__main__':unittest.main(verbosity=2)
