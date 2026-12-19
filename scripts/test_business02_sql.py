"""SQLite tests for the statements shipped in the WASM module."""
import re,sqlite3,unittest
from test_identity_sql import ROOT,V,HASH,PAST,fixture_data
SQL=dict(re.findall(r'const (\w+):\s*&str\s*=\s*"([^"]+)";',(ROOT/'src/organization_http.rs').read_text()))
ddl=(ROOT/'migrations/business02.sql').read_text()
class Access(unittest.TestCase):
    def setUp(self):
        db=self.db=sqlite3.connect(':memory:')
        self.addCleanup(db.close)
        db.execute('PRAGMA foreign_keys=ON')
        fixture_data(db)
        db.executescript(ddl+ddl)
        db.execute('INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,password_iterations,activated_at,password_updated_at) VALUES(?,?,?,?,?,?)',(123456,V['salt'],V['passwordDigest'],V['iterations'],PAST,PAST))
        db.execute("INSERT INTO iumrah_client_account_emails VALUES(123456,'a@example.invalid','a@example.invalid',?,?)",(PAST,PAST))
        self.runq('PERSON','self',123456)
        self.runq('ELEVATE',HASH,'fixture-device',123456,V['passwordDigest'])
        self.assertTrue(self.runq('CREATE',HASH,'org','key','hash','title','slug'))
    def runq(self,key,*args):
        return self.db.execute(SQL[key],args).fetchall()
    def test_expired_invite(self):
        self.runq('PERSON','other',654321)
        self.db.execute("INSERT INTO kb_org(id,owner,request_key,initial_hash,name,slug) VALUES('external','other','key','hash','other','other')")
        self.db.execute("INSERT INTO kb_invitation(id,org,recipient,digest,role,expiry) VALUES('guest','external','a@example.invalid','expired','admin',0)")
        self.assertFalse(self.runq('ACCEPT',HASH,'expired'))
    def test_reissue(self):
        args=[HASH,'org','first','b@example.invalid','d1','viewer']
        self.assertTrue(self.runq('INVITE',*args))
        args[2]='next'
        args[4]='d2'
        self.assertFalse(self.runq('INVITE',*args))
        self.db.execute('UPDATE kb_invitation SET expiry=0')
        self.assertTrue(self.runq('INVITE',*args))
        self.assertFalse(self.db.execute("SELECT 1 FROM kb_invitation WHERE digest='d1'").fetchone())
    def test_invalidations(self):
        for sql in ["UPDATE kb_elevation SET until_s=0","UPDATE iumrah_client_devices SET is_primary=0","UPDATE iumrah_account_sessions SET revoked_at='now'","UPDATE iumrah_client_account_emails SET email_normalized='changed'","UPDATE iumrah_accounts SET password_updated_at='new'"]:
            self.db.execute('SAVEPOINT reset')
            self.db.execute(sql)
            self.assertFalse(self.runq('LIST',HASH))
            self.assertFalse(self.runq('EDIT',HASH,'org','Other','updated',1))
            self.db.execute('ROLLBACK TO reset')
    def test_restore(self):
        self.db.commit()
        other=sqlite3.connect(':memory:')
        self.addCleanup(other.close)
        self.db.backup(other)
        other.executescript(ddl)
        self.assertEqual(other.execute(SQL['LIST'],(HASH,)).fetchall(),self.runq('LIST',HASH))
