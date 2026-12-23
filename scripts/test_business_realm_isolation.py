import sqlite3,unittest
from test_native_business_onboarding import constants, source_migration
from test_identity_sql import NOW, PAST, FUTURE, INSTALL
REG=constants('registration_http.rs')
LOGIN=constants('login.rs')
REC=constants('recovery_http.rs')
CREDS=constants('credential_http.rs')
MAIL='shared@example.invalid'
class BusinessRealm(unittest.TestCase):
    def setUp(self):
        self.business=sqlite3.connect(':memory:')
        self.customer=sqlite3.connect(':memory:')
        for db in (self.business,self.customer):
            self.addCleanup(db.close)
            db.execute('PRAGMA foreign_keys=ON')
            db.executescript(source_migration('business_identity.sql') if db is self.business else source_migration('baseline/HOTELS_DB.sql'))
        for name in ('business02.sql','business09.sql','business10.sql'):self.business.executescript(source_migration(name))
        self.customer.execute('INSERT INTO pilgrims(id,email) VALUES(1,?)',(MAIL,))
        self.customer.execute("INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,activated_at,password_updated_at) VALUES(1,'c-salt','client-password',?,?)",(NOW,NOW))
        self.customer.execute('INSERT INTO iumrah_client_account_emails VALUES(1,?,?,?,?)',(MAIL,MAIL,NOW,NOW))
    def register(self):
        db=self.business;cid='challenge-register-one'
        self.assertIsNone(db.execute(REG['EMAIL_COLLISION'],(MAIL,None)).fetchone())
        self.assertEqual(db.execute(REG['EMAIL_CREATE'],(cid,'verify_email',None,MAIL,MAIL,'salt','codehash',FUTURE,NOW,'ip',PAST)).fetchone(),(cid,))
        pid=db.execute(REG['EMAIL_NEW'],(MAIL,'New','Business','New Business',NOW)).fetchone()[0]
        args=(pid,NOW,'audit','created',INSTALL,'dh',1,cid,'verify_email',None,MAIL,MAIL,'codehash','salt',100000,None)
        self.assertEqual(db.execute(REG['BUSINESS_EMAIL_GUARD'],args).fetchone(),('audit',))
        for key,params in [('EMAIL_LINK',(pid,MAIL,MAIL,NOW,'audit')),('EMAIL_PROFILE',(pid,MAIL,NOW,'audit')),('EMAIL_CONSUME',(NOW,cid,pid,'audit')),('UPSERT_PASSWORD',(pid,'b-salt','business-password',NOW,'audit')),('ISSUE',('business-token',pid,NOW,FUTURE,'audit'))]:db.execute(REG[key],params)
        db.execute(LOGIN['UPSERT_DEVICE'],('b-device',pid,INSTALL,'dh','iPhone','phone','iOS','','','',NOW,'business-token'))
        db.execute(LOGIN['BIND'],('b-session','business-token',pid,NOW,INSTALL,'dh'))
        self.assertIsNotNone(db.execute(LOGIN['FINISH'],('business-token',pid,INSTALL,'dh')).fetchone())
        self.assertIsNone(db.execute(REG['BUSINESS_EMAIL_GUARD'],(*args[:2],'replay',*args[3:])).fetchone())
        return pid
    def test_same_email_recovery_and_replay(self):
        pid=self.register();db=self.business
        self.assertEqual(db.execute(LOGIN['EMAIL_ID'],(MAIL,)).fetchone(),(pid,))
        self.assertEqual(self.customer.execute(LOGIN['CREDENTIAL'],(1,)).fetchone()[1],'client-password')
        self.assertEqual(db.execute(LOGIN['CREDENTIAL'],(pid,)).fetchone()[1],'business-password')
        self.assertIsNone(self.customer.execute(LOGIN['FINISH'],('business-token',1,INSTALL,'dh')).fetchone())
        self.assertEqual(db.execute(REC['CREATE'],('recover-one',pid,MAIL,MAIL,'rs','rh',100000,FUTURE,NOW,'ip',PAST)).fetchone(),('recover-one',))
        args=('reset-audit',NOW,'recover-one',pid,'rh','rs',100000)
        self.assertEqual(db.execute(REC['MARK_RESET'],args).fetchone(),('reset-audit',))
        db.execute(CREDS['CHANGE'],('new-salt','new-password',100000,NOW,pid,'reset-audit'))
        db.execute(REC['CONSUME_ALL'],(NOW,pid,'reset-audit'))
        db.execute(REC['REVOKE_ALL'],(NOW,pid,'reset-audit'))
        db.execute(REC['CLEAR_PRIMARY'],(pid,'reset-audit'))
        db.execute(CREDS['REVOKE_PROOFS'],(NOW,pid,'reset-audit'))
        self.assertIsNone(db.execute(REC['MARK_RESET'],('again',*args[1:])).fetchone())
        self.assertEqual(db.execute(LOGIN['CREDENTIAL'],(pid,)).fetchone()[1],'new-password')
        self.assertEqual(self.customer.execute(LOGIN['CREDENTIAL'],(1,)).fetchone()[1],'client-password')
        self.assertIsNone(db.execute(LOGIN['FINISH'],('business-token',pid,INSTALL,'dh')).fetchone())
        self.assertEqual(db.execute('PRAGMA foreign_key_check').fetchall(),[])
    def test_dedicated_auth_dispatched_before_organization_prefix(self):
        from pathlib import Path
        source=(Path(__file__).resolve().parents[1]/'src/lib.rs').read_text()
        self.assertLess(source.index('native_business_release::auth_path(&path)'),source.index('path.starts_with(super::organization_http::ROOT)'))
    def test_no_customer_tables_in_business(self):
        tables={r[0] for r in self.business.execute("SELECT name FROM sqlite_schema WHERE type='table'")}
        self.assertFalse(tables & {'hotels','bookings','pilgrim_trips','business_staff_sessions'})
        self.assertEqual(self.business.execute('SELECT realm FROM kb_identity_realm').fetchone(),('business-v1',))
        self.assertEqual(self.customer.execute("SELECT count(*) FROM sqlite_schema WHERE name='kb_identity_realm'").fetchone(),(0,))
if __name__=='__main__':unittest.main()
