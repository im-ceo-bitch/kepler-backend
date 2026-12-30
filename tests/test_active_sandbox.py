"""Check actual D1 statements against the existing Business fixture, offline."""
import hashlib
import json
import re
import sqlite3
import sys
import unittest
from pathlib import Path
from uuid import uuid4

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import test_master05_close as close

SQL = {p.stem: p.read_text() for p in (ROOT / "src/active_sandbox").glob("*.sql")}
CLOCK = (ROOT / "src/sale_workspace/clock.sql").read_text()
HTTP = (ROOT / "src/active_sale_http.rs").read_text()
OWN = re.search(r'const OWN:&str="([^"]+)"', HTTP)[1]
LIVE = re.search(r'format!\("(SELECT s.id,s.group_id[^"]+)"', HTTP)[1].replace("{OWN}", OWN)
LIST = re.search(r'format!\("(SELECT \* FROM \(\{live\}[^"]+)"', HTTP)[1].replace("{live}", LIVE)
MIGRATION = "business25_active_sandbox.sql"
DDL = (ROOT / "migrations" / MIGRATION).read_text()


class ActiveSandbox(unittest.TestCase):
    def setUp(self):
        fx = close.DepartureClose()
        fx.setUp()
        self.addCleanup(fx.doCleanups)
        self.db = fx.db
        self.owner = fx.owner[:3]
        self.actor = fx.staff[:3]
        self.sale = 'f17e5a1e' + str(uuid4())[8:]
        self.keys = (*self.actor, self.sale)
        self.assertEqual(self.db.execute(CLOCK, self.actor).fetchone()["hasSandbox"], 0)
        self.assertTrue(self.db.execute(LIST.replace("{isolated}", ""), self.actor).fetchall())
        self.db.executescript(DDL)
        self.db.executescript(DDL)
        self.assertEqual(self.db.execute(CLOCK, self.actor).fetchone()["hasSandbox"], 1)

    def clock(self, user):
        return self.db.execute(CLOCK, user).fetchone()["revision"]

    def create(self, mode="hybrid", party=2):
        self.db.execute(SQL["create"], (*self.keys, mode, str(party)))

    def read(self, command=""):
        return self.db.execute(SQL["read"], (*self.keys, command)).fetchone()

    def commit(self, revision, action, amount="", slot="", ident=None, keys=None):
        key = ident or str(uuid4())
        values = (*(keys or self.keys), key, str(revision), action, str(amount), str(slot))
        result = self.db.execute(SQL["commit"], values).fetchone()
        return result and result["id"]

    def test_additive_and_immutable_boundaries(self):
        manifest = json.loads((ROOT / 'migrations/business-additive-release.json').read_bytes())
        self.assertIn(dict(file=MIGRATION, sha256=hashlib.sha256(DDL.encode()).hexdigest()), manifest['migrations'])
        before = self.clock(self.actor)
        self.create()
        self.create()
        self.assertEqual(self.clock(self.actor), before+1)
        self.assertEqual(self.read()["revision"], 1)
        self.assertIsNone(self.db.execute(SQL['status'], (*self.owner, self.sale)).fetchone())
        self.assertIsNone(self.commit(1, "contact", keys=(*self.owner, self.sale)))
        self.assertIsNone(self.commit(1, "contact", keys=("invalid", *self.keys[1:])))
        command = self.commit(1, "contact")
        self.assertTrue(command)
        self.assertIsNone(self.commit(1, "cancel"))
        self.assertIsNone(self.commit(2, "cancel", ident=command))
        self.assertEqual(self.clock(self.actor), before+2)
        self.assertEqual(json.loads(self.read(command)["receipt"])["action"], "contact")
        self.db.execute("UPDATE kb_invitation SET role='viewer' WHERE member='staff'")
        self.assertIsNone(self.read())
        self.assertIsNone(self.commit(2, "cancel"))

    def test_mixed_feed_and_cancellation(self):
        self.create()
        self.assertTrue(self.commit(1,"contact"))
        self.assertTrue(self.commit(2,"verify",slot=1))
        self.assertIsNone(self.commit(3,"verify",slot=1))
        rows = self.db.execute(SQL["clients"], (*self.actor, "0")).fetchall()
        self.assertEqual(len(rows),2)
        demo = next(r for r in rows if r['id']==self.sale)
        self.assertIsNone(demo['data'])
        self.assertEqual(demo['slot'],1)
        rows = self.db.execute(LIST.replace("{isolated}",SQL["list"]), self.actor).fetchall()
        self.assertEqual(rows[0]['mode'], 'hybrid')
        self.assertEqual(rows[0]['cash_due'], 300000)
        self.assertEqual(rows[1]['id'], 'test')
        self.assertTrue(self.commit(3,'cancel'))
        self.assertEqual(self.read()['state'],'cancelled')
        self.assertIsNone(self.commit(4,'reserve'))
        self.assertEqual(len(self.db.execute(SQL["clients"], (*self.actor, "0")).fetchall()),1)

    def test_isolated_settlements(self):
        baseline = {k:list(self.db.execute("SELECT * FROM "+k)) for k in
                    ("kb_active_sale","kb_active_traveler","kb_fin_event","kb_fin_clock","kb_sale_hold")}
        for mode, steps in [
            ("manual", ["direct"]),
            ("hybrid", ["direct","order","confirm","pay","reconcile"]),
            ("iumrah", ["order","confirm","pay","reconcile"]),
        ]:
            self.sale = 'f17e5a1e' + str(uuid4())[8:]
            self.keys = (*self.actor, self.sale)
            self.create(mode, 1)
            actions = ["contact","verify","reserve","cash"]+steps+["documents","gather","depart","return","online","audit","close"]
            for rev, action in enumerate(actions,1):
                amount = {"cash":50000,"online":100000}.get(action,"")
                self.assertTrue(self.commit(rev, action, amount=amount, slot=1 if action=='verify' else ""))
            row = self.read()
            self.assertEqual(row['phase'], "closed")
            self.assertEqual(row['cash_due'],0)
            self.assertEqual([e['revision'] for e in json.loads(row['history'])], list(range(2,len(actions)+2)))
            self.assertIsNone(self.commit(len(actions)+1,"online",amount=1))
        totals = dict(self.db.execute(SQL['finance'], self.actor).fetchone())
        self.assertEqual(totals,dict(revision=self.clock(self.actor),bookings=3,closed=3,totalMinor=450000,
                                     cashMinor=150000,onlineMinor=300000,dueMinor=0,directMinor=179000,
                                     platformMinor=121000,feeMinor=1210))
        self.assertEqual(self.db.execute(SQL['finance'], self.owner).fetchone()["bookings"],0)
        for k, data in baseline.items():
            self.assertEqual(self.db.execute("SELECT * FROM "+k).fetchall(), data)


if __name__ == "__main__":
    unittest.main()
