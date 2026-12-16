#!/usr/bin/env python3
"""Execute the actual Rust login SQL with transactional SQLite fixtures; no Rust runtime claim."""
import hashlib, re, sqlite3, unittest
from test_identity_sql import fixture_data, ROOT, V, HASH, OTHER_HASH, NOW, FUTURE, PAST, INSTALL, DEVICE_SECRET
SQL=dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT/'src/login.rs').read_text()))
PID=123456; PASSWORD=V['passwordDigest']; SALT=V['salt']; ITER=100000
NEW='a'*64; DH=hashlib.sha256(DEVICE_SECRET.encode()).hexdigest(); LOCK='2026-12-15T12:15:00.000Z'
class LoginSQL(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.db.execute('PRAGMA foreign_keys=ON');fixture_data(self.db);self.addCleanup(self.db.close)
        self.db.execute('INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,password_iterations,activated_at,password_updated_at) VALUES(?,?,?,?,?,?)',(PID,SALT,PASSWORD,ITER,PAST,PAST));self.db.commit()
    def call(self,key,*args):return self.db.execute(SQL[key],args)
    def issue(self,hash=PASSWORD,secret=DH,installation=INSTALL,token=NEW):
        with self.db:
            self.call('ISSUE',token,NOW,FUTURE,PID,hash,SALT,ITER,installation,secret)
            self.call('UPSERT_DEVICE','new-device',PID,installation,secret,'iPhone','iPhone','iOS','','','ru',NOW,token)
            self.call('RETIRE',NOW,PID,token,installation)
            self.call('ROTATE',token,NOW,PID,installation)
            self.call('BIND','new-session',token,PID,NOW,installation,secret)
            self.call('SUCCESS',NOW,PID,token)
            self.call('AUDIT','audit-'+token,NOW,token,PID)
            return self.call('FINISH',token,PID,installation,secret).fetchone()
    def fail(self,now=NOW):return self.call('FAILED',LOCK,PID,PASSWORD,SALT,ITER,now).fetchone()
    def old(self):return self.db.execute('SELECT revoked_at FROM iumrah_account_sessions WHERE token_hash=?',(HASH,)).fetchone()[0]
    def test_rotation(self):
        self.assertEqual(self.issue()[0],PID);self.assertEqual(self.old(),NOW)
        self.assertEqual(self.db.execute('SELECT session_id FROM iumrah_client_session_bindings WHERE token_hash=?',(NEW,)).fetchone()[0],'fixture-binding')
        self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_client_security_audit').fetchone()[0],1)
    def test_other_untouched(self):self.issue();self.assertIsNone(self.db.execute('SELECT revoked_at FROM iumrah_account_sessions WHERE token_hash=?',(OTHER_HASH,)).fetchone()[0])
    def test_password_changed(self):self.assertIsNone(self.issue(hash='old'));self.assertIsNone(self.old());self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_account_sessions').fetchone()[0],2)
    def test_device_conflict(self):self.assertIsNone(self.issue(secret='wrong'));self.assertIsNone(self.old());self.assertEqual(self.db.execute('SELECT secret_hash FROM iumrah_client_devices').fetchone()[0],DH)
    def test_new_device(self):self.assertEqual(self.issue(installation='other-installation-123456')[0],PID);self.assertIsNone(self.old());self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_client_devices').fetchone()[0],2)
    def test_lockout(self):
        for _ in range(5):self.assertEqual(self.fail(),(None,))
        self.assertEqual(self.fail(),(LOCK,));self.assertIsNone(self.fail());self.assertIsNone(self.issue());self.assertIsNone(self.old())
    def test_password_success_clears_attempts(self):self.fail();self.issue();self.assertEqual(self.db.execute('SELECT failed_attempts,locked_until FROM iumrah_accounts WHERE pilgrim_id=?',(PID,)).fetchone(),(0,None))
    def test_rollback(self):
        self.db.execute('INSERT INTO iumrah_client_security_audit(id,pilgrim_id,event_type,created_at) VALUES(?,?,?,?)',('audit-'+NEW,PID,'fixture',NOW));self.db.commit()
        with self.assertRaises(sqlite3.IntegrityError):self.issue()
        self.assertIsNone(self.old());self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_account_sessions').fetchone()[0],2)
    def test_verified_email(self):
        self.db.execute('INSERT INTO iumrah_client_account_emails VALUES(?,?,?,?,?)',(PID,'fixture@example.invalid','fixture@example.invalid',PAST,PAST));self.assertEqual(self.call('EMAIL_ID','fixture@example.invalid').fetchone(),(PID,));self.assertIsNone(self.call('EMAIL_ID','other@example.invalid').fetchone())
    def test_no_audit_failed_issue(self):self.issue(hash='old');self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_client_security_audit').fetchone()[0],0)
# Legacy HotelsWorker route shares credentials but deliberately issues an unbound session.
LEGACY=dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT/'src/hotel_account_http.rs').read_text()))
class LegacyHotelSQL(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.db.execute('PRAGMA foreign_keys=ON');fixture_data(self.db);self.addCleanup(self.db.close)
        self.db.execute('INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,password_iterations,activated_at,password_updated_at) VALUES(?,?,?,?,?,?)',(PID,SALT,PASSWORD,ITER,PAST,PAST));self.db.commit()
    def issue(self,password=PASSWORD,now=NOW):
        with self.db:
            self.db.execute(LEGACY['LEGACY_ISSUE'],(NEW,now,FUTURE,PID,password,SALT,ITER))
            self.db.execute(LEGACY['LEGACY_SUCCESS'],(now,PID,NEW))
            return self.db.execute('SELECT pilgrim_id FROM iumrah_account_sessions WHERE token_hash=?',(NEW,)).fetchone()
    def profile(self,token=HASH,pid=PID,now=NOW):
        return self.db.execute(LEGACY['LEGACY_PROFILE'],('New','Name','New Name','123','email@example.invalid','tg','wa',now,pid,token)).fetchone()
    def test_issue(self):
        self.assertEqual(self.issue(),(PID,));self.assertIsNone(self.db.execute('SELECT session_id FROM iumrah_client_session_bindings WHERE token_hash=?',(NEW,)).fetchone())
    def test_stale_password(self):self.assertIsNone(self.issue('stale'))
    def test_locked(self):self.db.execute('UPDATE iumrah_accounts SET locked_until=?',(FUTURE,));self.assertIsNone(self.issue())
    def test_success_resets_lock(self):
        self.db.execute('UPDATE iumrah_accounts SET failed_attempts=3');self.issue();self.assertEqual(self.db.execute('SELECT failed_attempts,last_login_at FROM iumrah_accounts').fetchone(),(0,NOW))
    def test_profile(self):self.assertEqual(self.profile(),(PID,'New','Name','New Name','123','email@example.invalid','tg','wa'))
    def test_profile_owner(self):self.assertIsNone(self.profile(pid=654321));self.assertIsNone(self.profile(token=OTHER_HASH))
    def test_profile_revoked(self):self.db.execute('UPDATE iumrah_account_sessions SET revoked_at=? WHERE token_hash=?',(NOW,HASH));self.assertIsNone(self.profile())
    def test_profile_expired(self):self.assertIsNone(self.profile(now=FUTURE))
    def test_profile_keeps_verified_contact(self):
        self.db.execute('INSERT INTO iumrah_client_account_emails VALUES(?,?,?,?,?)',(PID,'verified@example.invalid','verified@example.invalid',PAST,PAST));self.profile();self.assertEqual(self.db.execute('SELECT email_normalized FROM iumrah_client_account_emails WHERE pilgrim_id=?',(PID,)).fetchone(),('verified@example.invalid',))
    def test_rollback(self):
        try:
            with self.db:self.profile();raise RuntimeError('rollback')
        except RuntimeError:pass
        self.assertEqual(self.db.execute('SELECT first_name FROM pilgrims WHERE id=?',(PID,)).fetchone(),('Тест',))

# Extract the SQL guard literals and statements used by the Rust erasure route.
ERASURE_SOURCE=(ROOT/'src/hotel_account_delete.rs').read_text()
ERASURE_GUARDS=re.findall(r'"((?:NOT )?EXISTS\(SELECT 1 FROM (?:pilgrim_trips|iumrah_security_submissions|iumrah_account_sessions)[^"]+\))"\.to_owned\(\)',ERASURE_SOURCE)
assert len(ERASURE_GUARDS)==3,ERASURE_GUARDS
class ErasureSQL(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.db.execute('PRAGMA foreign_keys=ON');fixture_data(self.db);self.addCleanup(self.db.close)
        self.db.executescript((ROOT/'tests/fixtures/hotel-account-erasure-schema.sql').read_text());self.db.execute("INSERT INTO business_chat_threads(booking_id) VALUES('care-pilgrim:123456'),('account:00123456'),('account:00654321')");self.db.commit()
    def erase(self):
        checks=[];tables=[]
        for (table,) in self.db.execute("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name"):
            cols={r[1] for r in self.db.execute(f'PRAGMA table_info("{table}")')}
            if any(p in table for p in ('friends','referral','ledger','payment')):
                for c in cols.intersection(('pilgrim_id','referrer_pilgrim_id','redeemer_pilgrim_id','invitee_id','referrer_id')):checks.append(f'NOT EXISTS(SELECT 1 FROM "{table}" WHERE "{c}"=?1)')
            if (table.startswith(('iumrah_client_','iumrah_account','iumrah_security_','iumrah_identity_')) or table=='client_notification_devices') and 'pilgrim_id' in cols and table!='iumrah_account_sessions':tables.append(table)
        guard=' AND '.join(ERASURE_GUARDS+checks)
        args=(PID,HASH,NOW)
        with self.db:
            for table in ('business_chat_messages','business_chat_attachments','business_chat_threads'):
                self.db.execute(f'DELETE FROM {table} WHERE booking_id IN (?4,?5) AND {guard}',(*args,'care-pilgrim:123456','account:00123456'))
            for table in tables:self.db.execute(f'DELETE FROM "{table}" WHERE pilgrim_id=?1 AND {guard}',args)
            return self.db.execute(f'DELETE FROM pilgrims WHERE id=?1 AND {guard} RETURNING id',args).fetchall()
    def test_erasure(self):
        self.assertEqual(self.erase(),[(PID,)]);self.assertIsNone(self.db.execute('SELECT pilgrim_id FROM iumrah_account_sessions WHERE token_hash=?',(HASH,)).fetchone());self.assertEqual(self.db.execute('SELECT id FROM pilgrims').fetchall(),[(654321,)]);self.assertEqual(self.db.execute('SELECT booking_id FROM business_chat_threads').fetchall(),[('account:00654321',)])
    def test_trip(self):self.db.execute("INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id) VALUES('trip','booking',123456)");self.assertEqual(self.erase(),[])
    def test_referral_history(self):self.db.execute('INSERT INTO iumrah_referrals(invitee_id,referrer_id,created_at) VALUES(654321,123456,?)',(PAST,));self.assertEqual(self.erase(),[])
    def test_revoked(self):self.db.execute('UPDATE iumrah_account_sessions SET revoked_at=? WHERE token_hash=?',(NOW,HASH));self.assertEqual(self.erase(),[])
    def test_security_review(self):self.db.execute("INSERT INTO iumrah_security_submissions(id,booking_id,pilgrim_id,created_at,updated_at) VALUES('kyc','booking',123456,?,?)",(PAST,PAST));self.assertEqual(self.erase(),[])
    def test_protected_rows_untouched(self):
        self.db.execute("INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id) VALUES('trip','booking',123456)");self.assertEqual(self.erase(),[]);self.assertEqual(self.db.execute('SELECT COUNT(*) FROM business_chat_threads').fetchone(),(3,));self.assertIsNotNone(self.db.execute('SELECT id FROM iumrah_client_devices WHERE pilgrim_id=123456').fetchone())

if __name__=='__main__':unittest.main(verbosity=2)
