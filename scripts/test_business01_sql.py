"""SQLite integration of the exact statements invoked in the WASM handler."""
import re, sqlite3, unittest, time
from test_identity_sql import ROOT, FIX

SQL = dict(re.findall(r'const (\w+):\s*&str\s*=\s*"([^"]+)";', (ROOT/'src/business_http.rs').read_text()))
DDL = (ROOT/'migrations/business01.sql').read_text()

class Devices(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(':memory:')
        self.addCleanup(self.db.close)
        self.q = self.db.execute
        self.q('pragma foreign_keys=on')
        self.db.executescript((FIX/'bookings-schema.sql').read_text()+DDL+DDL)
        self.q("INSERT INTO staff_recovery_state(id) VALUES(1)")

    def issue(self,c,owner='owner',age=0):
        t=int(time.time())-age
        self.q('INSERT INTO kb_grant(cookie_hash,owner,version,issued,expires) VALUES(?,?,0,?,?)',(c,owner,t,t+604800))

    def bind(self,c,i,proof='proof'):
        with self.db:
            self.q(SQL['DEVICE'],('d'+c,i,proof,c))
            self.q(SQL['BIND'],(c,'t'+c,'{}',c,i,proof))
            self.q(SQL['RETIRE'],(c,c,c))
            return self.q(SQL['READ'],(c,'t'+c,i,proof)).fetchone()

    def test_restore(self):
        self.issue('a')
        self.assertEqual(self.bind('a','one')[-2:],(1,1))
        db=sqlite3.connect(':memory:')
        self.addCleanup(db.close)
        self.db.backup(db)
        db.executescript(DDL)
        self.assertTrue(db.execute(SQL['CURRENT'],('a','ta')).fetchone())

    def test_retry_and_proof(self):
        self.issue('a')
        self.bind('a','one')
        self.assertIsNotNone(self.bind('a','one'))
        self.assertIsNone(self.bind('a','two'))
        self.issue('b')
        self.assertIsNone(self.bind('b','one','other'))
        self.assertEqual(len(self.q(SQL['EVENTS'],('a',8)).fetchall()),1)

    def test_scopes(self):
        for c in 'abc':
            self.issue(c,'other' if c=='c' else 'owner')
            self.bind(c,c)
        self.assertEqual(len(self.q(SQL['SESSIONS'],('a',)).fetchall()),2)
        for target,actor in [('a','b'),('c','a'),('b','c')]:
            for k in ('REVOKE','APPROVE'):
                self.assertIsNone(self.q(SQL[k],(target,actor)).fetchone())
        self.assertTrue(self.q(SQL['APPROVE'],('b','a')).fetchone())
        self.q(SQL['OTHERS'],('b',))
        self.assertTrue(self.q(SQL['CURRENT'],('a','ta')).fetchone())
        self.q(SQL['OTHERS'],('a',))
        self.assertIsNone(self.bind('b','b'))
        self.assertTrue(self.q(SQL['CURRENT'],('c','tc')).fetchone())

    def test_expiry_and_recovery(self):
        for age in [301,604801]:
            self.issue(str(age),age=age)
            self.assertIsNone(self.bind(str(age),'one'))
        self.issue('a')
        self.bind('a','one')
        self.q('UPDATE staff_recovery_state SET credential_version=1')
        self.assertIsNone(self.q(SQL['CURRENT'],('a','ta')).fetchone())
        self.assertIsNone(self.bind('a','one'))

    def test_relogin(self):
        self.issue('a')
        self.bind('a','one')
        self.issue('b')
        self.assertEqual(self.bind('b','one')[1],'da')
        self.assertIsNone(self.bind('a','one'))
        self.assertTrue(self.q(SQL['REVOKE'],('b','b')).fetchone())
        self.assertIsNone(self.bind('b','one'))

if __name__ == '__main__':
    unittest.main()
