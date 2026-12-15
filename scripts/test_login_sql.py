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
if __name__=='__main__':unittest.main(verbosity=2)
