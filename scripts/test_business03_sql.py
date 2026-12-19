"""Exercise production statements against temporary SQLite with synthetic state."""
import json,re,sqlite3,unittest,tempfile
from pathlib import Path
from smoke_business03 import seed
from test_identity_sql import ROOT,HASH,V

def sql(file):
    return dict(re.findall(r'const (\w+):\s*&str\s*=\s*"([^"]+)";',(ROOT/'src'/file).read_text()))

S=sql('operations.rs')
A=sql('organization_http.rs')
class Ops(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:')
        self.addCleanup(self.db.close)
        self.db.execute('PRAGMA foreign_keys=ON')
        with tempfile.TemporaryDirectory() as tmp:
            path=Path(tmp)/'test.sql'
            seed(path)
            self.db.executescript(path.read_text())
        self.db.executescript((ROOT/'migrations/business03.sql').read_text())
        self.db.execute(A['ELEVATE'],(HASH,'fixture-device',123456,V['passwordDigest']))
        self.db.commit()
    def save(self,rev,nonce,key):
        args=(HASH,'fixture-device','empty',rev,json.dumps({'last':nonce}),'owner','owner','unverified',4102444800,key,'','','0','','','','','0','')
        result=self.db.execute(S['SAVE'],args).fetchall()
        self.db.execute(S['RECEIPT'],('empty','owner',key,'signature','id',rev+1,nonce))
        return result
    def test_stale_writer(self):
        self.assertEqual(self.save(0,'first','one'),[(1,)])
        self.assertFalse(self.save(0,'loser','two'))
        self.assertFalse(self.db.execute(S['PRIOR'],('empty','owner','two')).fetchall())
        self.assertFalse(self.save(1,'repeat','one'))
    def test_atomic_file_failure(self):
        with self.assertRaises(sqlite3.IntegrityError):
            with self.db:
                self.save(0,'first','one')
                for _ in range(2):
                    self.db.execute(S['ATTACH'],('empty','file','payload','first'))
        for table in ('kb_ops','kb_receipts','kb_files'):
            self.assertEqual(self.db.execute(f"SELECT count(*) FROM {table} WHERE org='empty'").fetchone(),(0,))
    def test_invalid_session(self):
        self.db.execute('UPDATE kb_elevation SET until_s=0')
        self.assertFalse(self.save(0,'x','key'))
    def test_backup(self):
        self.save(0,'first','one')
        self.db.commit()
        copy=sqlite3.connect(':memory:')
        self.addCleanup(copy.close)
        self.db.backup(copy)
        copy.executescript((ROOT/'migrations/business03.sql').read_text())
        self.assertEqual(copy.execute(S['PRIOR'],('empty','owner','one')).fetchone(),('signature','id',1))
