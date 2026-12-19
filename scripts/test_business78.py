from pathlib import Path
import sqlite3,unittest,tempfile,zipfile,json
from rehearse_business08 import plan,WORKFLOWS,CONTRACT,scan,residual
ROOT=Path(__file__).resolve().parents[1]
class Cleanup(unittest.TestCase):
    def setUp(self):
        self.scope=json.loads((CONTRACT/'scope08.json').read_text())
    def test_exact_scope(self):
        self.assertEqual(len(self.scope),544)
        self.assertEqual(len(plan(dict(self.scope,**{'Sources/test.swift':'other'}),self.scope)),544)
    def test_changed(self):
        for key in [next(iter(WORKFLOWS)),next(k for k in self.scope if k.startswith('Backend/'))]:
            with self.assertRaises(ValueError):plan(dict(self.scope,**{key:'edited'}),self.scope)
    def test_extra(self):
        with self.assertRaises(ValueError):plan(dict(self.scope,**{'Backend/new.sql':'1'}),self.scope)
    def test_missing(self):
        stale=self.scope.copy()
        del stale[next(iter(stale))]
        with self.assertRaises(ValueError):plan(stale,self.scope)
    def test_protected(self):
        bad=dict(self.scope,**{'Sources/App.swift':'1'})
        with self.assertRaises(ValueError):plan(bad,bad)
    def test_symlink(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d)
            (root/'test').symlink_to(root)
            with self.assertRaises(ValueError):scan(root)
    def test_embedded(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d)
            with zipfile.ZipFile(root/'old.zip','w') as z:z.writestr('app/Backend/worker.js','')
            (root/'ci.py').write_text('Backend/path')
            self.assertEqual(residual(root,scan(root)),dict(embedded_backend={'old.zip':1},dependencies=['ci.py']))
class Inbox(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:')
        self.addCleanup(self.db.close)
        self.db.execute('PRAGMA foreign_keys=ON')
        for path in ('baseline/HOTELS_DB','business07','business07'):
            self.db.executescript((ROOT/f'migrations/{path}.sql').read_text())
    def test_orphan(self):
        with self.assertRaises(sqlite3.IntegrityError):
            self.db.execute("INSERT INTO kb_chat_outbox VALUES('x',1,'held')")
    def test_duplicate_and_cascade(self):
        self.db.execute("INSERT INTO business_chat_threads(booking_id) VALUES('b')")
        self.db.execute("INSERT INTO business_chat_messages(id,booking_id,sender_type,body) VALUES('m','b','staff','test')")
        self.db.execute("INSERT INTO kb_chat_outbox(message_id,created_at) VALUES('m',1)")
        self.assertEqual(self.db.execute('SELECT state FROM kb_chat_outbox').fetchone(),('held',))
        with self.assertRaises(sqlite3.IntegrityError):self.db.execute("INSERT INTO kb_chat_outbox VALUES('m',2,'held')")
        self.db.execute("DELETE FROM business_chat_threads WHERE booking_id='b'")
        self.assertEqual(self.db.execute('SELECT count(*) FROM kb_chat_outbox').fetchone(),(0,))
    def test_sound_separation(self):
        for env,mode in [('development','system'),('production','iumrah')]:
            self.db.execute("INSERT INTO notification_sound_preferences_v1 VALUES('t','a',?,?,1)",(env,mode))
        self.assertEqual(self.db.execute('SELECT count(*) FROM notification_sound_preferences_v1').fetchone(),(2,))
if __name__=='__main__':unittest.main()
