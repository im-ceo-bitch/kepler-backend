#!/usr/bin/env python3
"""Exercise the client supplier SQL against empty local SQLite schemas."""
import sqlite3
import unittest
from pathlib import Path
import re
ROOT = Path(__file__).resolve().parents[1]
monitor = (ROOT / "src/flight_retention/monitor.rs").read_text()
supplier = (ROOT / "src/hotel_http/supplier.rs").read_text()


def query(text, prefix):
    return next(q for q in re.findall(r'"([^"\n]+)"', text) if q.startswith(prefix))


def database(name):
    db = sqlite3.connect(":memory:")
    db.executescript((ROOT / "migrations/baseline" / (name + "_DB.sql")).read_text())
    db.execute("PRAGMA foreign_keys=ON")
    return db


class SupplierSQL(unittest.TestCase):
    def test_hotel_write(self):
        db = database("HOTELS")
        store = query(supplier, "INSERT INTO nuitee_hotel_cache(key,payload,updated_at,expires_at) VALUES")
        db.execute(store, ("k", "new", 20, 40))
        db.execute(store, ("k", "old", 19, 39))
        self.assertEqual(db.execute("SELECT payload FROM nuitee_hotel_cache").fetchone(), ("new",))

    def test_room_search(self):
        db = database("HOTELS")
        lease = query(supplier, "INSERT INTO nuitee_hotel_cache(key,payload,updated_at,expires_at) SELECT")
        def take(i, now=1, user=0):
            key = f"room-lease:v3:{i}"
            token = ("detail:" if user else "catalogue:") + str(i)
            return db.execute(lease,(key,token,now,now+100,user)).fetchone()
        self.assertTrue(take(0))
        self.assertFalse(take(0, user=1))
        self.assertTrue(take(1))
        self.assertTrue(take(2))
        self.assertFalse(take(3))
        self.assertTrue(take(3, user=1))
        self.assertFalse(take(4, user=1))
        self.assertTrue(take(0, 101))

    def test_quota(self):
        db = database("FLIGHTS")
        lease = query(monitor, "INSERT INTO flight_source_search_runs")
        charge = query(monitor, "INSERT INTO flight_source_search_attempt_log")
        start = "2026-12-30T19:00:00Z"
        self.assertTrue(db.execute(lease,("route", start)).fetchone())
        self.assertFalse(db.execute(lease,("route","2026-12-30T20:00:00Z")).fetchone())
        self.assertTrue(db.execute(lease,("route","2026-12-31T02:00:00Z")).fetchone())
        self.assertTrue(db.execute(charge,("a", "route",start,start,1)).fetchone())
        self.assertFalse(db.execute(charge,("b", "route2",start,start,1)).fetchone())

    def test_import(self):
        db = database("FLIGHTS")
        save = query(monitor, "INSERT INTO flights(")
        timestamp="2027-01-01T10:00:00Z"
        db.execute(save, ("f","key","HY","HY335","TAS","JED","2027-01-10","2027-01-10T10:00:00Z","2027-01-10T15:00:00Z",timestamp))
        db.execute(query(monitor, "INSERT OR IGNORE INTO flight_itineraries("), ("bundle","TAS","JED","2027-01-10",2,timestamp))
        db.execute(query(monitor, "INSERT OR IGNORE INTO flight_itinerary_segments"), ("bundle",0,"key"))
        for bundle in (False,True):
            if bundle:
                table,owner,owner_id,history,relation="flight_itinerary_bundle_offers","itinerary_id","(SELECT id FROM flight_itineraries WHERE itinerary_key=?1)","flight_itinerary_bundle_history","bundle_offer_id"
                source_col,source_val,source_update=",source_reference",",?8",",source_reference=excluded.source_reference"
            else:
                table,owner,owner_id,history,relation="flight_offers","flight_id","(SELECT id FROM flights WHERE flight_key=?1)","price_history","offer_id"
                source_col,source_val,source_update="","",""
            predicate=query(monitor,"{owner}={owner_id}").format(**locals())
            fields=dict(locals(),filter=predicate)
            upsert=query(monitor,"INSERT INTO {table}").format(**fields)
            log=query(monitor,"INSERT INTO {history}").format(**fields)
            for seq,amount in enumerate([100,100,130]):
                key="bundle" if bundle else "key"
                at=f"2027-01-01T1{seq}:00:00Z"
                db.execute(upsert,(key,"economy","USD","offer",amount,at,at)+(("ref",) if bundle else ()))
                db.execute(log,(key,"economy","USD",str(seq),at,amount))
                if not bundle:
                    db.execute(query(monitor,"INSERT INTO flight_ignav_references").format(**fields),(key,"economy","USD","ref",at,amount))
            self.assertEqual(db.execute(f"SELECT amount_minor FROM {history} ORDER BY observed_at").fetchall(),[(100,),(130,)])
            self.assertEqual(db.execute(f"SELECT count(*) FROM {table}").fetchone(),(1,))

    def test_static_sql(self):
        db = database("FLIGHTS")
        hotels = database("HOTELS")
        hotels.executescript((ROOT / "tests/fixtures/flight-schema.sql").read_text())
        for sql in re.findall(r'"((?:INSERT |DELETE |UPDATE |SELECT )[^"\n]*)"',monitor):
            if "{" in sql or sql.startswith("(SELECT"): continue
            target = hotels if any(k in sql for k in ("curated_flight_offers","business_flight_sync_feeds","flight_calendar_fares","flight_search_cache")) else db
            count=max([int(x) for x in re.findall(r"\?(\d+)",sql)] or [sql.count("?")])
            target.execute("EXPLAIN "+sql,[None]*count)

if __name__=="__main__":
    unittest.main()
