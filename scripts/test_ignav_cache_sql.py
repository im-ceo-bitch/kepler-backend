#!/usr/bin/env python3
"""Execute the actual Rust SQL against isolated SQLite D1 schema."""
import re
import sqlite3
import unittest
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
SQL=dict(re.findall(r'pub const (\w+):\s*&str\s*=\s*"([^"]+)";', (ROOT/'src/flight_search_http.rs').read_text()))
SQL.update(dict(re.findall(r'pub const (\w+):\s*&str\s*=\s*"([^"]+)";', (ROOT/'src/flight_catalog_http.rs').read_text())))
T0='2026-12-16T08:00:00.000Z'
T1='2026-12-16T08:00:35.000Z'
T2='2026-12-16T08:01:10.000Z'
T3='2026-12-16T08:01:45.000Z'
class Cache(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:')
        self.db.executescript((ROOT/'tests/fixtures/flight-schema.sql').read_text())
        self.addCleanup(self.db.close)
    def execute(self,name,*values):
        return self.db.execute(SQL[name],values).fetchall()
    def acquire(self,expiry=T1,now=T0,key='k'):
        return self.execute('ACQUIRE',key,expiry,now)
    def cache(self,observed=T0,body='{}',fresh=T3):
        self.execute('CACHE_WRITE','k','{}',body,'TAS','JED','2099-01-02',None,None,None,'a2-c0-s0-l0','economy',observed,observed,fresh,'2099-01-02')
    def calendar(self,observed=T0,price=400):
        self.execute('CALENDAR_WRITE','c','TAS','JED',None,None,'a2-c0-s0-l0','economy','2099-01-02',None,price,price/2,'USD',observed,observed,'2099-01-02')
    def test_exclusive_acquire(self):
        self.assertEqual(self.acquire(),[(T1,)])
        self.assertEqual(self.acquire(T2,T0),[])
    def test_expired_takeover(self):
        self.acquire();self.assertEqual(self.acquire(T2,T1),[(T2,)])
    def test_renew_owned(self):
        self.acquire();self.assertEqual(self.execute('RENEW',T2,'k',T1,T0),[(T2,)])
    def test_renew_expired(self):
        self.acquire();self.assertEqual(self.execute('RENEW',T2,'k',T1,T1),[])
    def test_stale_owner_cannot_renew(self):
        self.acquire();self.acquire(T2,T1);self.assertEqual(self.execute('RENEW',T3,'k',T1,T1),[])
    def test_stale_release_preserves_new_owner(self):
        self.acquire();self.acquire(T2,T1);self.execute('RELEASE','k',T1)
        self.assertEqual(self.db.execute('SELECT expires_at FROM flight_search_locks').fetchone(),(T2,))
    def test_release_owned(self):
        self.acquire();self.execute('RELEASE','k',T1);self.assertEqual(self.acquire(T2,T0),[(T2,)])
    def test_independent_keys(self):
        self.acquire();self.assertEqual(self.acquire(key='other'),[(T1,)])
    def test_usage_counts(self):
        self.execute('USAGE','2026-12',T0);self.execute('USAGE','2026-12',T1);self.execute('USAGE','2026-12',T0)
        self.assertEqual(self.db.execute('SELECT successful_requests,first_success_at,last_success_at FROM ignav_api_usage_monthly').fetchone(),(3,T0,T1))
    def test_monthly_usage_isolation(self):
        self.execute('USAGE','2026-12',T0);self.execute('USAGE','2027-01','2027-01-01T00:00:00.000Z')
        self.assertEqual(self.db.execute('SELECT SUM(successful_requests),COUNT(*) FROM ignav_api_usage_monthly').fetchone(),(2,2))
    def test_cache_freshness(self):
        self.cache();self.assertTrue(self.execute('CACHE_READ','k',T0,'2026-12-16'));self.assertFalse(self.execute('CACHE_READ','k',T3,'2026-12-16'))
    def test_cache_departed(self):
        self.cache();self.assertFalse(self.execute('CACHE_READ','k',T0,'2099-01-03'))
    def test_cache_order(self):
        self.cache(T1,'new');self.cache(T0,'old');self.assertEqual(self.db.execute('SELECT response_json FROM flight_search_cache').fetchone(),('new',))
    def test_cache_replace(self):
        self.cache(T0,'old');self.cache(T1,'new');self.assertEqual(self.db.execute('SELECT response_json FROM flight_search_cache').fetchone(),('new',))
    def test_invalid_cache_cas(self):
        self.cache(T0,'bad');self.cache(T1,'new');self.execute('CACHE_INVALID','k','bad',T3);self.assertEqual(self.db.execute('SELECT response_json FROM flight_search_cache').fetchone(),('new',));self.execute('CACHE_INVALID','k','new',T3);self.assertEqual(self.db.execute('SELECT COUNT(*) FROM flight_search_cache').fetchone(),(0,))
    def test_calendar_latest_not_historical_minimum(self):
        self.calendar(T0,100);self.calendar(T1,400);self.calendar(T0,50)
        self.assertEqual(self.db.execute('SELECT min_total_fare,min_per_traveler_fare,observed_at FROM flight_calendar_fares').fetchone(),(400,200,T1))
    def test_batch_rollback(self):
        with self.assertRaises(sqlite3.IntegrityError):
            with self.db:
                self.cache();self.calendar();self.db.execute('INSERT INTO flight_calendar_fares(calendar_key) VALUES(?)',('bad',))
        self.assertEqual(self.db.execute('SELECT COUNT(*) FROM flight_search_cache').fetchone(),(0,));self.assertEqual(self.db.execute('SELECT COUNT(*) FROM flight_calendar_fares').fetchone(),(0,))
    def test_cleanup_search_expiry(self):
        self.cache();self.execute('CLEAN_SEARCH',T2,'2026-12-16');self.assertEqual(self.db.execute('SELECT COUNT(*) FROM flight_search_cache').fetchone(),(1,));self.execute('CLEAN_SEARCH',T3,'2026-12-16');self.assertEqual(self.db.execute('SELECT COUNT(*) FROM flight_search_cache').fetchone(),(0,))
    def test_cleanup_departed(self):
        self.cache();self.calendar();self.execute('CLEAN_SEARCH',T0,'2099-01-03');self.execute('CLEAN_CALENDAR','2099-01-03');self.assertEqual(self.db.execute('SELECT COUNT(*) FROM flight_search_cache').fetchone(),(0,));self.assertEqual(self.db.execute('SELECT COUNT(*) FROM flight_calendar_fares').fetchone(),(0,))
    def test_cleanup_calendar_and_locks_boundaries(self):
        self.calendar();self.acquire();self.execute('CLEAN_CALENDAR','2099-01-02');self.execute('CLEAN_LOCKS',T0);self.assertEqual(self.db.execute('SELECT COUNT(*) FROM flight_calendar_fares').fetchone(),(1,));self.assertEqual(self.db.execute('SELECT COUNT(*) FROM flight_search_locks').fetchone(),(1,));self.execute('CLEAN_LOCKS',T1);self.assertEqual(self.db.execute('SELECT COUNT(*) FROM flight_search_locks').fetchone(),(0,));self.execute('CLEAN_CALENDAR','2099-01-03');self.assertEqual(self.db.execute('SELECT COUNT(*) FROM flight_calendar_fares').fetchone(),(0,))
if __name__=='__main__':unittest.main()
