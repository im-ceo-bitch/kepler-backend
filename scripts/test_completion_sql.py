#!/usr/bin/env python3
"""Execute exact Rust SQL constants against synthetic D1-compatible SQLite schemas."""
import hashlib, re, sqlite3, unittest
from test_identity_sql import fixture_data, ROOT, HASH, OTHER_HASH, NOW, PAST, FUTURE, DEVICE_SECRET
from pathlib import Path
SQL={}
for name in ['credential_http','flight_catalog_http','recovery_http']:
    SQL.update(dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT/'src'/f'{name}.rs').read_text())))
DH=hashlib.sha256(DEVICE_SECRET.encode()).hexdigest()
class Credential(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.db.execute('PRAGMA foreign_keys=ON');fixture_data(self.db);self.addCleanup(self.db.close)
        self.db.execute('INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,password_iterations,activated_at,password_updated_at) VALUES(?,?,?,?,?,?)',(123456,'old-salt','old-hash',100000,PAST,PAST))
        self.db.execute('INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at) VALUES(?,?,?,?,?)',('b'*64,123456,PAST,FUTURE,PAST))
        self.db.commit()
    def authorize(self,audit='audit1',credential='old-hash',secret=DH,token=HASH,pid=123456):
        return self.db.execute(SQL['AUTHORIZE'],(audit,'password_changed',NOW,pid,credential,'old-salt',100000,token,'fixture-device',secret)).fetchall()
    def change(self,audit='audit1'):
        self.db.execute(SQL['CHANGE'],('new-salt','new-hash',100000,NOW,123456,audit));self.db.execute(SQL['REVOKE_OTHERS'],(NOW,123456,HASH,audit));self.db.execute(SQL['REVOKE_PROOFS'],(NOW,123456,audit))
    def test_change(self):
        with self.db:
            self.assertEqual(self.authorize(),[('audit1',)]);self.change()
        self.assertEqual(self.db.execute('SELECT password_hash FROM iumrah_accounts').fetchone()[0],'new-hash');self.assertEqual(self.db.execute('SELECT token_hash FROM iumrah_account_sessions WHERE revoked_at IS NOT NULL').fetchall(),[('b'*64,)])
    def test_wrong_secret(self):self.assertEqual(self.authorize(secret='wrong'),[]);self.change();self.assertEqual(self.db.execute('SELECT password_hash FROM iumrah_accounts').fetchone()[0],'old-hash')
    def test_other_account(self):self.assertEqual(self.authorize(token=OTHER_HASH),[])
    def test_stale_credential(self):self.assertEqual(self.authorize(credential='changed'),[])
    def test_revoked_session(self):self.db.execute('UPDATE iumrah_account_sessions SET revoked_at=? WHERE token_hash=?',(NOW,HASH));self.assertEqual(self.authorize(),[])
    def test_locked(self):self.db.execute('UPDATE iumrah_accounts SET locked_until=?',(FUTURE,));self.assertEqual(self.authorize(),[])
    def test_rollback(self):
        try:
            with self.db:
                self.authorize();self.change();raise RuntimeError('failure')
        except RuntimeError:pass
        self.assertEqual(self.db.execute('SELECT password_hash FROM iumrah_accounts').fetchone()[0],'old-hash');self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_client_security_audit').fetchone()[0],0)
    def test_proof_rotation(self):
        self.assertEqual(self.authorize(),[('audit1',)])
        self.db.execute(SQL['ISSUE_PROOF'],('p1','h1',123456,'fixture-binding',NOW,FUTURE,'audit1'))
        self.db.execute(SQL['OLD_PROOF'],(NOW,123456,'fixture-binding','audit1'))
        self.db.execute(SQL['ISSUE_PROOF'],('p2','h2',123456,'fixture-binding',NOW,FUTURE,'audit1'))
        self.assertEqual(self.db.execute('SELECT id FROM iumrah_client_security_proofs WHERE consumed_at IS NULL').fetchall(),[('p2',)])
        self.change();self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_client_security_proofs WHERE consumed_at IS NULL').fetchone()[0],0)
    def test_proof_not_issued_without_marker(self):self.db.execute(SQL['ISSUE_PROOF'],('p1','h1',123456,'fixture-binding',NOW,FUTURE,'missing'));self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_client_security_proofs').fetchone()[0],0)
    def test_promotion(self):
        self.db.execute('UPDATE iumrah_client_devices SET is_primary=0');self.authorize();self.db.execute(SQL['DEMOTE'],(123456,'fixture-device','audit1'));self.db.execute(SQL['PROMOTE'],(123456,'fixture-device','audit1'));self.assertEqual(self.db.execute('SELECT is_primary FROM iumrah_client_devices WHERE id=?',('fixture-device',)).fetchone()[0],1)
class Calendar(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.addCleanup(self.db.close);self.db.executescript((ROOT/'tests/fixtures/flight-schema.sql').read_text())
        for key,origin,pax,delete_after,price in [('ok','TAS','a1-c0-s0-l0','2099-01-05',100),('other','NMA','a1-c0-s0-l0','2099-01-05',1),('expired','TAS','a1-c0-s0-l0','2098-12-31',2),('pax','TAS','a2-c0-s0-l0','2099-01-05',3)]:
            self.db.execute('INSERT INTO flight_calendar_fares VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',(key,origin,'JED',None,None,pax,'economy','2099-01-02',None,price,price,'USD','2099-01-01','2099-01-01',delete_after))
        for id,published,role in [('ok',1,'complete'),('hidden',0,'complete'),('out',1,'outbound')]:
            self.db.execute('INSERT INTO curated_flight_offers(id,source_candidate_id,outbound_origin,outbound_destination,outbound_date,itinerary_json,total_fare,per_traveler_fare,currency,traveler_count,observed_at,created_at,updated_at,published,journey_role) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',(id,'source','TAS','JED','2099-01-02','{}',80,80,'USD',1,'2099-01-01','2099-01-01','2099-01-01',published,role))
    def cache(self,selected=None):return self.db.execute(SQL['CALENDAR_CACHE'],('TAS','JED',None,None,'a1-c0-s0-l0','economy','2099-01-01','2099-01-03',selected,'2099-01-01')).fetchall()
    def test_filter(self):self.assertEqual(len(self.cache()),1);self.assertEqual(self.cache()[0][3],100)
    def test_selected(self):self.assertEqual(self.cache('2099-01-03'),[])
    def test_curated(self):rows=self.db.execute(SQL['CALENDAR_CURATED'],(3,'TAS','JED',None,None,'economy','2099-01-01','2099-01-03',None)).fetchall();self.assertEqual(len(rows),1);self.assertEqual(rows[0][2],240)
    def test_storefront(self):self.assertEqual([r[0] for r in self.db.execute(SQL['STOREFRONT'],('2099-01-01',300))],['ok','out']);self.assertEqual(len(list(self.db.execute(SQL['STOREFRONT'],('2099-01-01',1)))),1)
    def test_published(self):self.assertIsNone(self.db.execute(SQL['PUBLISHED'],('hidden',)).fetchone());self.assertIsNotNone(self.db.execute(SQL['PUBLISHED'],('ok',)).fetchone())
class Recovery(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.db.execute('PRAGMA foreign_keys=ON');fixture_data(self.db);self.addCleanup(self.db.close)
        self.db.execute('INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,password_iterations,activated_at,password_updated_at) VALUES(?,?,?,?,?,?)',(123456,'old-salt','old-hash',100000,PAST,PAST))
        self.db.execute('INSERT INTO iumrah_client_account_emails VALUES(?,?,?,?,?)',(123456,'fixture@example.invalid','fixture@example.invalid',PAST,PAST));self.db.commit()
    def create(self,id='challenge-a',email='fixture@example.invalid',ip='ip-hash',expiry=FUTURE):
        return self.db.execute(SQL['CREATE'],(id,123456,email,email,'salt','code-hash',100000,expiry,NOW,ip,PAST)).fetchall()
    def mark(self,id='challenge-a',audit='audit-reset'):
        return self.db.execute(SQL['MARK_RESET'],(audit,NOW,id,123456,'code-hash','salt',100000)).fetchall()
    def reset(self,audit='audit-reset'):
        self.db.execute(SQL['CHANGE'],('new-salt','new-hash',100000,NOW,123456,audit));self.db.execute(SQL['CONSUME_ALL'],(NOW,123456,audit));self.db.execute(SQL['REVOKE_ALL'],(NOW,123456,audit));self.db.execute(SQL['CLEAR_PRIMARY'],(123456,audit));self.db.execute(SQL['REVOKE_PROOFS'],(NOW,123456,audit))
    def test_rate(self):
        for i in range(5):self.assertEqual(self.create(str(i)),[(str(i),)])
        self.assertEqual(self.create('sixth'),[])
    def test_owner(self):self.assertEqual(self.create(email='other@example.invalid'),[])
    def test_expired(self):self.create(expiry=PAST);self.assertEqual(self.mark(),[])
    def test_wrong_attempts(self):
        self.create()
        for _ in range(8):self.db.execute(SQL['BAD_CODE'],(NOW,'challenge-a','code-hash'))
        self.assertEqual(self.db.execute('SELECT attempts,consumed_at FROM iumrah_client_email_challenges').fetchone(),(5,NOW));self.assertEqual(self.mark(),[])
    def test_email_changed(self):self.create();self.db.execute("UPDATE iumrah_client_account_emails SET email_normalized='changed@example.invalid'");self.assertEqual(self.mark(),[])
    def test_reset_and_replay(self):
        self.create();self.create('challenge-b');self.db.commit()
        with self.db:self.assertEqual(self.mark(),[('audit-reset',)]);self.reset()
        self.assertEqual(self.mark(audit='audit-replay'),[]);self.assertEqual(self.mark('challenge-b','audit-other'),[])
        self.assertEqual(self.db.execute('SELECT password_hash FROM iumrah_accounts').fetchone()[0],'new-hash');self.assertEqual(self.db.execute('SELECT is_primary FROM iumrah_client_devices').fetchone()[0],0)
        self.assertEqual(self.db.execute('SELECT token_hash FROM iumrah_account_sessions WHERE revoked_at IS NOT NULL').fetchall(),[(HASH,)])
    def test_delivery_cancel(self):self.create();self.db.execute(SQL['CANCEL'],(NOW,'challenge-a'));self.assertEqual(self.mark(),[])
    def test_read_only_verified(self):self.create();self.assertIsNotNone(self.db.execute(SQL['READ'],('challenge-a',NOW)).fetchone());self.db.execute(SQL['CANCEL'],(NOW,'challenge-a'));self.assertIsNone(self.db.execute(SQL['READ'],('challenge-a',NOW)).fetchone())
    def test_reset_rollback(self):
        self.create();self.db.commit()
        try:
            with self.db:self.mark();self.reset();raise RuntimeError('fail')
        except RuntimeError:pass
        self.assertIsNotNone(self.db.execute(SQL['READ'],('challenge-a',NOW)).fetchone());self.assertEqual(self.db.execute('SELECT password_hash FROM iumrah_accounts').fetchone()[0],'old-hash')
# Booking control: execute the exact Rust SQL against isolated fixture D1 schemas.
CONTROL=(ROOT/'src/booking_control_http.rs').read_text()
SQL.update(dict(re.findall(r'pub const (\w+):\s*&str\s*=\s*"([^"]+)";', CONTROL)))
class BookingControl(unittest.TestCase):
    bid='IUM-2026-ABC2345'
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.addCleanup(self.db.close);self.db.execute('PRAGMA foreign_keys=ON');fixture_data(self.db)
        self.db.executescript((ROOT/'tests/fixtures/booking-identity-schema.sql').read_text())
        self.db.execute("INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id,status) VALUES('trip',?,123456,'payment_pending')",(self.bid,))
    def sql(self,name,args):return self.db.execute(SQL[name],args)
    def test_lock_acquire_release(self):
        self.assertEqual(self.sql('LOCK',(self.bid,'A',300,0)).rowcount,1)
        self.assertEqual(self.sql('LOCK',(self.bid,'B',301,1)).rowcount,0)
        self.assertEqual(self.sql('UNLOCK',(self.bid,'B')).rowcount,0)
        self.assertEqual(self.sql('LOCK',(self.bid,'B',600,300)).rowcount,1)
        self.assertEqual(self.sql('UNLOCK',(self.bid,'A')).rowcount,0)
        self.assertEqual(self.sql('UNLOCK',(self.bid,'B')).rowcount,1)
    def test_historical_payment_is_visible_after_reset(self):
        self.db.execute("INSERT INTO booking_status_history(id,booking_id,old_status,new_status) VALUES('h',?,'booking_confirmed','availability_check')",(self.bid,))
        self.assertEqual(self.sql('PAYMENT_HISTORY',(self.bid,)).fetchall(),[('booking_confirmed','availability_check')])
        self.assertFalse(self.sql('PAYMENT_HISTORY',('other',)).fetchall())
    def test_tombstone_preserves_recorded_amounts(self):
        self.db.execute("INSERT INTO iumrah_friends_credit_ledger VALUES('issued',123456,-100,'historical','issued',?,?)",(self.bid,PAST))
        self.db.execute("INSERT INTO booking_payment_receipts(id,booking_id,payment_method,object_key,content_type) VALUES('r',?,'visa','obj','image/jpeg')",(self.bid,))
        self.assertEqual(self.sql('TOMBSTONE_INSERT',(self.bid,)).rowcount,1)
        self.assertEqual(self.sql('TOMBSTONE_INSERT',(self.bid,)).rowcount,0)
        self.assertEqual(self.db.execute("SELECT amount_usd FROM iumrah_friends_credit_ledger WHERE booking_id=?",(self.bid,)).fetchall(),[(-100,)])
        self.assertEqual(self.db.execute("SELECT id FROM booking_payment_receipts WHERE booking_id=?",(self.bid,)).fetchall(),[('r',)])
    def test_payload_compare_and_swap(self):
        db=sqlite3.connect(':memory:');self.addCleanup(db.close);db.executescript((ROOT/'tests/fixtures/bookings-schema.sql').read_text())
        db.execute("INSERT INTO bookings(id,access_token_hash,status,created_at,updated_at,lang,plan_id,total_cents,per_pilgrim_cents,traveler_count,rooms,origin_code,outbound_destination,return_origin,start_date,end_date,payload_json) VALUES(?, 'hash','NEW',?,?,'ru','p',1,1,1,1,'TAS','JED','JED','2026-01-01','2026-01-05','{}')",(self.bid,PAST,PAST))
        self.assertEqual(db.execute(SQL['CAS'],('{"x":1}',NOW,self.bid,'{}','wrong','NEW')).fetchall(),[])
        self.assertEqual(db.execute(SQL['CAS'],('{"x":1}',NOW,self.bid,'{}','hash','NEW')).fetchall(),[(self.bid,)])
        self.assertEqual(db.execute(SQL['CAS'],('{"y":2}',NOW,self.bid,'{}','hash','NEW')).fetchall(),[])
        self.assertEqual(db.execute(SQL['SOURCE_DELETE'],(self.bid,'wrong')).rowcount,0)
        db.execute("UPDATE bookings SET status='PAID'")
        self.assertEqual(db.execute(SQL['SOURCE_DELETE'],(self.bid,'hash')).rowcount,0)
if __name__=='__main__':unittest.main(verbosity=2)
