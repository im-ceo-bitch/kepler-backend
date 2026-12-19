"""Guard against rate changes between the initial read and the final write."""
import sqlite3,unittest
import test_business03_sql as ops
from test_identity_sql import ROOT,HASH

class Rates(unittest.TestCase):
    def setUp(self):
        ops.Ops.setUp(self)
        self.db.executescript((ROOT/'migrations/business04.sql').read_text())
        self.db.execute("INSERT INTO kb_rates VALUES('empty','t','standard',1,4102444800,'{}')")
    def save(self,revision,data='{}'):
        params=(HASH,'fixture-device','empty',0,'{}','owner','owner','unverified',4102444800,'key','','','0','','','standard','t',revision,data)
        return self.db.execute(ops.S['SAVE'],params).fetchall()
    def test_rate_change(self):
        self.db.execute("UPDATE kb_rates SET revision=2")
        self.assertFalse(self.save(1))
        self.assertTrue(self.save(2))
    def test_changed_payload(self):
        self.assertFalse(self.save(1,'{"changed":1}'))
    def test_expiration(self):
        self.db.execute("UPDATE kb_rates SET revision=2,expires=1")
        self.assertFalse(self.save(2))
    def test_monotonic(self):
        with self.assertRaises(sqlite3.IntegrityError):
            self.db.execute("UPDATE kb_rates SET data='[1]'")
    def test_organization(self):
        self.assertFalse(self.db.execute(ops.S['RATE'],('test','t','standard')).fetchall())
