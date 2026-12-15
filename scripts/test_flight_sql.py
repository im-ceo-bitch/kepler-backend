#!/usr/bin/env python3
"""Test production-schema Rust SQL on SQLite, not on remote D1."""
import re,sqlite3,unittest,tempfile,concurrent.futures
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
SQL={}
for path in ('src/flight_http.rs','crates/flight/src/lib.rs'):
    SQL.update(dict(re.findall(r'pub const (\w+): &str =\s*"([^\"]+)";', (ROOT/path).read_text())))
DDL=(ROOT/'tests/fixtures/flight-schema.sql').read_text()
class FlightSQL(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.db.executescript(DDL);self.addCleanup(self.db.close)
        for row in [('out','TAS','JED',None,None,'2026-12-16',1,1),('return','MED','TAS',None,None,'2026-12-16',1,2),('pair','TAS','JED','MED','TAS','2026-12-16',1,3),('hidden','TAS','JED',None,None,'2026-12-16',0,0),('different','FEG','JED',None,None,'2026-12-16',1,0),('old','TAS','JED',None,None,'2026-12-01',1,0)]:
            self.db.execute('INSERT INTO curated_flight_offers(id,outbound_origin,outbound_destination,inbound_origin,inbound_destination,outbound_date,published,priority,source_candidate_id,itinerary_json,total_fare,per_traveler_fare,currency,traveler_count,observed_at,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',(*row,'synthetic','{}',100,100,'USD',1,'2026-12-15','2026-12-15','2026-12-15'))
    def ids(self,key,*args):return [r[0] for r in self.db.execute(SQL[key],args)]
    def reserve(self,day='2026-12-15',cap=2,slot='primary',now=1000):return self.db.execute(SQL['QUOTA_RESERVE'],(day,cap,slot,now)).fetchone()
    def test_umrah(self):self.assertEqual(self.ids('CURATED_UMRAH','2026-12-15','2026-12-17','TAS'),['out','return','pair'])
    def test_exact(self):self.assertEqual(self.ids('CURATED_EXACT','TAS','JED',None,None,'2026-12-15','2026-12-17'),['out'])
    def test_pair(self):self.assertEqual(self.ids('CURATED_EXACT','TAS','JED','MED','TAS','2026-12-15','2026-12-17'),['pair'])
    def test_public_no_injection(self):self.assertEqual(self.ids('CURATED_UMRAH','2026-12-15','2026-12-17',"' OR 1=1 --"),[])
    def test_cap(self):self.assertEqual(self.reserve(),(1,));self.assertEqual(self.reserve(),(2,));self.assertIsNone(self.reserve())
    def test_independent_slots(self):self.reserve();self.reserve();self.assertIsNone(self.reserve());self.assertEqual(self.reserve('2026-12-15:backup',1,'backup'),(1,))
    def test_cooldown(self):
        self.db.execute(SQL['QUOTA_COOLDOWN'],('primary',2000));self.assertIsNone(self.reserve());self.assertEqual(self.reserve('2026-12-15:backup',1,'backup'),(1,));self.assertEqual(self.reserve(now=2000),(1,))
    def test_cooldown_monotonic(self):self.db.execute(SQL['QUOTA_COOLDOWN'],('primary',3000));self.db.execute(SQL['QUOTA_COOLDOWN'],('primary',2000));self.assertIsNone(self.reserve(now=2500))
    def test_concurrent_budget(self):
        with tempfile.TemporaryDirectory() as t:
            path=Path(t)/'test.sqlite';db=sqlite3.connect(path);db.executescript(DDL);db.close()
            def reserve(_):
                with sqlite3.connect(path,timeout=10) as db: return db.execute(SQL['QUOTA_RESERVE'],('2026-12-15',5,'primary',1000)).fetchone() is not None
            with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool: results=list(pool.map(reserve,range(32)))
            self.assertEqual(sum(results),5)
if __name__=='__main__':unittest.main(verbosity=2)
