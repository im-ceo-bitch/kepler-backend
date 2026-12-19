"""SQLite checks of the exact planning statements shipped in the Rust adapter."""
import json
from pathlib import Path
import re
import sqlite3
import unittest

ROOT = Path(__file__).resolve().parents[1]
SOURCE = (ROOT / "src/operator_planning_http.rs").read_text()

def sql(name):
    return re.search(r'pub const ' + name + r':&str="(.*?)";', SOURCE, re.S).group(1)

class PlanningSQL(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(":memory:")
        self.db.executescript("""
        PRAGMA foreign_keys=ON;
        CREATE TABLE kb_org(id TEXT PRIMARY KEY, legal TEXT NOT NULL);
        CREATE TABLE kb_actor(hash TEXT PRIMARY KEY,device TEXT NOT NULL);
        CREATE TABLE kb_access(hash TEXT,org TEXT,role TEXT,PRIMARY KEY(hash,org));
        INSERT INTO kb_org VALUES('a','verified'),('b','verified');
        INSERT INTO kb_actor VALUES('owner-a','d1'),('owner-b','d2'),('reader','d3'),('operator','d4');
        INSERT INTO kb_access VALUES('owner-a','a','owner'),('owner-b','b','owner'),
           ('reader','a','viewer'),('operator','a','operator');
        """)
        self.db.executescript((ROOT/"migrations/business09.sql").read_text())
    def save(self, owner='owner-a', device='d1', org='a', kind='product', id='id', rev=0,
             payload=None, product='', snapshot='', history='0'):
        if payload is None: payload=json.dumps({"id":id,"revision":rev+1,"name":"Safa"},separators=(',',':'))
        return self.db.execute(sql("UPSERT"),(owner,device,org,kind,id,str(rev),payload,product,snapshot,history)).fetchone()
    def test_org_isolation_and_role(self):
        self.assertEqual(self.save(),(1,))
        self.assertEqual(self.db.execute(sql("LIST"),("owner-b","d2","b")).fetchall(),[])
        self.assertEqual(self.db.execute(sql("LIST"),("owner-b","d2","a")).fetchall(),[])
        self.assertIsNone(self.save(owner='owner-b',device='d2',org='a',id='evil'))
        self.assertIsNone(self.save(owner='reader',device='d3',id='evil'))
        self.assertIsNone(self.save(device='d2',id='bad-device'))
    def test_revision_fence(self):
        self.assertEqual(self.save(),(1,))
        self.assertEqual(self.save(rev=1),(2,))
        self.assertIsNone(self.save(rev=1))
        self.assertIsNone(self.save(rev=0))
        self.assertEqual(self.db.execute(sql("CURRENT"),("owner-a","d1","a","product","id")).fetchone()[0],2)
    def test_departure_product_snapshot_race(self):
        self.assertEqual(self.save(),(1,))
        snapshot=self.db.execute("SELECT payload FROM kb_planning").fetchone()[0]
        self.assertIsNone(self.save(kind='departure',id='trip',product='wrong',snapshot=snapshot))
        self.assertEqual(self.save(kind='departure',id='trip',product='id',snapshot=snapshot),(1,))
        self.save(rev=1)
        self.assertIsNone(self.save(kind='departure',id='trip2',product='id',snapshot=snapshot))
        self.assertEqual(self.save(kind='departure',id='trip',rev=1,history='1'),(2,))
        self.assertIsNone(self.save(kind='departure',id='trip3',history='1'))
    def test_revocation_and_suspension(self):
        self.assertEqual(self.save(owner='operator',device='d4'),(1,))
        self.db.execute("DELETE FROM kb_access WHERE hash='operator'")
        self.assertIsNone(self.save(owner='operator',device='d4',rev=1))
        self.db.execute("UPDATE kb_org SET legal='suspended' WHERE id='a'")
        self.assertIsNone(self.save(rev=1))
        self.assertEqual(self.db.execute(sql("LIST"),("owner-a","d1","a")).fetchall(),[])
    def test_byte_quota(self):
        self.db.executemany("INSERT INTO kb_planning VALUES('a','product',?,1,?,0)",[(str(i),json.dumps({"x":"a"*60000})) for i in range(14)])
        self.assertIsNone(self.save(id='large',payload=json.dumps({'x':'a'*65000})))
        self.assertEqual(self.save(id='0',rev=1),(2,))
    def test_limit_enforced_at_write(self):
        self.db.executemany("INSERT INTO kb_planning VALUES('a','product',?,1,'{}',0)",[(str(i),) for i in range(500)])
        self.assertIsNone(self.save(id='extra'))
        self.assertEqual(self.save(id='1',rev=1),(2,))

class ActualActorSchema(unittest.TestCase):
    def test_actual_elevation_and_device_revocation(self):
        import tempfile
        from smoke_business03 import seed
        from test_identity_sql import HASH,V
        db=sqlite3.connect(":memory:")
        self.addCleanup(db.close)
        db.execute("PRAGMA foreign_keys=ON")
        with tempfile.TemporaryDirectory() as tmp:
            path=Path(tmp)/"seed.sql";seed(path);db.executescript(path.read_text())
        db.executescript((ROOT/"migrations/business09.sql").read_text())
        source=(ROOT/"src/organization_http.rs").read_text()
        elevate=re.search(r'const ELEVATE:&str="(.*?)";',source,re.S).group(1)
        db.execute(elevate,(HASH,"fixture-device",123456,V["passwordDigest"]))
        args=(HASH,"fixture-device","empty","product","id","0",'{"name":"test","revision":1}',"","","0")
        self.assertEqual(db.execute(sql("UPSERT"),args).fetchone(),(1,))
        db.execute("UPDATE kb_elevation SET until_s=0")
        self.assertEqual(db.execute(sql("LIST"),(HASH,"fixture-device","empty")).fetchall(),[])
        args=(HASH,"fixture-device","empty","product","id","1",'{"name":"changed","revision":2}',"","","0")
        self.assertIsNone(db.execute(sql("UPSERT"),args).fetchone())

if __name__=="__main__":
    unittest.main()
