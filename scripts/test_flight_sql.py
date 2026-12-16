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
HUB=dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT/'src/flight_hub_http.rs').read_text()))
class FlightHubSQL(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.db.executescript((ROOT/'tests/fixtures/flight-hub-schema.sql').read_text());self.addCleanup(self.db.close)
        self.day=self.db.execute("SELECT date('now','+5 hours','+1 day')").fetchone()[0];self.now=self.db.execute("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')").fetchone()[0]
        self.key='HY|HY335|TAS|JED|'+self.day
        for f,o,d,key in [('f','TAS','JED',self.key),('segment','TAS','DOH','HY|HY123|TAS|DOH|'+self.day)]:
            self.db.execute('INSERT INTO flights(id,flight_key,airline_code,flight_number,origin,destination,departure_date,departure_at,arrival_at,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?)',(f,key,'HY','HY335',o,d,self.day,self.day+'T01:00:00Z',self.day+'T06:00:00Z',self.now,self.now))
        self.db.execute('INSERT INTO flight_offers(id,flight_id,provider,amount_minor,currency,price_scope,checked_at,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?)',('offer','f','ignav',10000,'USD','api_observed_not_bookable',self.now,self.now,self.now))
        self.db.execute('INSERT INTO price_history(id,offer_id,amount_minor,currency,observed_at,provider) VALUES(?,?,?,?,?,?)',('h','offer',9000,'USD',self.now,'ignav'))
    def sql(self,k,*a):return self.db.execute(HUB[k],a).fetchall()
    def test_public_window_and_itinerary_routes(self):
        self.assertEqual(self.db.execute('SELECT COUNT(*) FROM flights f WHERE '+HUB['FLIGHT_WHERE']).fetchone(),(2,));self.assertEqual(self.db.execute('SELECT id FROM flight_itineraries WHERE '+HUB['ITINERARY_WHERE']).fetchall(),[('direct:f',)])
    def test_offer_and_previous_price(self):
        row=self.sql('FLIGHT_OFFERS','f')[0];self.assertEqual(row[2],10000);self.assertEqual(row[-1],9000);self.assertEqual(self.sql('FLIGHT_OFFERS','segment'),[])
    def test_itinerary_detail(self):
        self.assertEqual(self.sql('SEGMENTS','direct:f')[0][:2],(0,'through'));self.assertEqual(len(self.sql('ITINERARY_OFFERS','direct:f')),1);self.assertEqual(self.sql('BUNDLES','direct:f'),[])
    def test_counts_and_status(self):
        self.assertEqual(self.sql('COUNTS')[0],(2,1,0,0,1));self.assertEqual(self.sql('TRACKED'),[('HY',2)]);self.assertEqual(self.sql('SEARCH_RUNS'),[]);self.assertEqual(self.sql('LAST_RUNS'),[])
    def test_history_scoped(self):
        self.assertEqual(self.sql('HISTORY_FLIGHT',self.key)[0][0],'f');self.assertEqual(len(self.sql('HISTORY_OFFERS','f')),1);self.assertEqual(len(self.sql('HISTORY_OBSERVATIONS','f')),1);self.assertEqual(self.sql('HISTORY_EVENTS','f'),[]);self.assertEqual(self.sql('HISTORY_ATTEMPTS',self.key),[]);self.assertEqual(self.sql('HISTORY_OBSERVATIONS','segment'),[])
    def test_discoveries_expired_linked_other_source(self):
        for key,source,expiry,linked in [('active','aviasales_data','2099-01-01',None),('old','aviasales_data','2000-01-01',None),('linked','aviasales_data','2099-01-01','direct:f'),('other','ignav_discovery','2099-01-01',None)]:
            self.db.execute('INSERT INTO flight_discovery_cache(source,discovery_key,origin,destination,departure_date,observed_at,expires_at,linked_itinerary_id) VALUES(?,?,?,?,?,?,?,?)',(source,key,'TAS','JED',self.day,self.now,expiry,linked))
        data=self.db.execute(HUB['DISCOVERY_SELECT']+' WHERE '+HUB['DISCOVERY_WHERE']).fetchall();self.assertEqual([r[0] for r in data],['active'])
    def test_pagination_bound_parameters(self):
        w=HUB['FLIGHT_WHERE']+' AND f.origin=?';self.assertEqual(self.db.execute('SELECT f.id FROM flights f WHERE '+w+' ORDER BY f.departure_date,f.departure_at,f.flight_key LIMIT ? OFFSET ?',('TAS',1,1)).fetchall().__len__(),1);self.assertEqual(self.db.execute('SELECT f.id FROM flights f WHERE '+w,("' OR 1=1 --",)).fetchall(),[])
if __name__=='__main__':unittest.main(verbosity=2)
