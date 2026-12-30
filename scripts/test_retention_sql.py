"""Compile against the repository schema and check expiry boundaries offline."""
import sqlite3
import re
from pathlib import Path
import unittest
root = Path(__file__).resolve().parents[1]

class Retention(unittest.TestCase):
    def test_legacy_cutoffs(self):
        schema = sqlite3.connect(":memory:")
        self.addCleanup(schema.close)
        schema.executescript((root/"migrations/baseline/FLIGHTS_DB.sql").read_text())
        queries = re.findall(r'"(DELETE FROM [^"]+)"',(root/"src/flight_retention.rs").read_text())
        self.assertEqual(len(queries),4)
        tables = {"unmatched_observations":("observed_at",30),"monitor_runs":("checked_at",90),
                  "fare_review_queue":("observed_at",60),"flight_discovery_cache":("expires_at",7)}
        for query in queries:
            schema.execute("EXPLAIN "+query)
            table = query.split()[2]
            column,days=tables.pop(table)
            db = sqlite3.connect(":memory:")
            self.addCleanup(db.close)
            db.execute(f"CREATE TABLE {table}({column} TEXT)")
            for seconds in (-1,0,1):
                db.execute(f"INSERT INTO {table} VALUES(datetime('2026-12-30','-{days} days',?))",(f"{seconds} seconds",))
            db.execute(query.replace("'now'","'2026-12-30'"))
            self.assertEqual(db.execute(f"SELECT rowid FROM {table} ORDER BY rowid").fetchall(),[(2,),(3,)])
        self.assertFalse(tables)

if __name__=="__main__":
    unittest.main()
