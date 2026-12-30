"""Master 03 inventory checks. Use the exact shipped SQL with real SQLite locks."""
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import sqlite3
import tempfile
from threading import Barrier
import time
import unittest

import test_active_sale as active

ROOT = Path(__file__).resolve().parents[1]
QUERIES = {p.stem: p.read_text() for p in (ROOT / 'src/sale_inventory').glob('*.sql')}
CREATE = active.const(active.SOURCE, 'CREATE')


class ActiveInventory(unittest.TestCase):
    def setUp(self):
        self.fx = active.ActiveSaleSQL()
        self.fx.setUp()
        self.addCleanup(self.fx.doCleanups)
        self.db = self.fx.db
        self.db.executescript((ROOT/'migrations/business14_departure_operations.sql').read_text())
        self.db.execute("INSERT INTO kb_draft VALUES('agency',?,1) ON CONFLICT(org) DO UPDATE SET payload=excluded.payload",
                        (json.dumps(dict(country='SA')),))
        self.configure(3)
        self.a, self.b, self.c = self.fx.a, self.fx.b, self.fx.c
        self.migration = (ROOT/'migrations/business15_active_sale.sql').read_text()

    def install(self):
        for n in (16,17):
            self.migration += '\n'+next((ROOT/'migrations').glob(f'business{n}_*.sql')).read_text()
        self.db.executescript(self.migration)
        self.db.executescript(self.migration)

    def configure(self, places):
        now = int(time.time())-978307200
        fields = dict(maximum=places, salesDeadline=now+10*86400, startDate=now+20*86400,
                      directSales=True, archived=False, product=dict(currency='USD'))
        self.db.execute("UPDATE kb_planning SET payload=? WHERE id='GROUP'", (json.dumps(fields),))

    def inventory(self, user=None, sale=None):
        args = (*(user or self.a), 'agency')
        if sale is None:
            cursor = self.db.execute(QUERIES['list'], args)
        else:
            cursor = self.db.execute(QUERIES['detail'], (*args, sale))
        row = cursor.fetchone()
        return None if row is None else dict(zip([c[0] for c in cursor.description], row))

    def renew(self, sale, revision, user=None):
        return self.db.execute(QUERIES['renew'], (*(user or self.a), 'agency', sale, str(revision))).fetchone()

    def expire(self, sale):
        self.db.execute("UPDATE kb_sale_hold SET until_s=unixepoch() WHERE sale=?", (sale,))

    def test_real_parallel_writers_compete_for_the_final_seat(self):
        self.install()
        self.fx.new('joint', party=2)
        self.db.commit()
        gate = Barrier(2)
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp)/'inventory.sqlite'
            target = sqlite3.connect(db_path)
            self.db.backup(target)
            target.close()

            def claim(inputs):
                key, user = inputs
                con = sqlite3.connect(db_path, isolation_level=None, timeout=10)
                try:
                    con.execute('PRAGMA foreign_keys=ON')
                    day = int((time.time()+10800)//86400)
                    args = (*user, 'agency', key, 'GROUP', '1', 'product', 'Comfort', 'Comfort',
                            str(day+20), str(day+10), '1', '10000', '3')
                    gate.wait(timeout=10)
                    return con.execute(CREATE, args).rowcount
                finally:
                    con.close()

            with ThreadPoolExecutor(max_workers=2) as pool:
                rows = sorted(pool.map(claim, [('one', self.a), ('two', self.b)]))
            self.assertEqual(rows, [0, 1])
            check = sqlite3.connect(db_path)
            try:
                self.assertEqual(check.execute('SELECT count(*),sum(party) FROM kb_active_sale').fetchone(), (2, 3))
                self.assertEqual(check.execute('SELECT count(*) FROM kb_sale_hold').fetchone(), (2,))
                self.assertEqual(check.execute('PRAGMA foreign_key_check').fetchall(), [])
            finally:
                check.close()

    def test_active_owner_renewal_and_private_inventory(self):
        self.install()
        self.fx.new('joint', party=3)
        self.fx.new('joint', party=3)
        first = self.inventory(self.c, 'joint')
        self.assertEqual(first['held'], 3)
        self.assertEqual(first['reserved'], 0)
        self.assertTrue(898 <= first['expiresAt'] - first['now'] <= 900)
        self.assertIsNone(self.inventory(self.b)['expiresAt'])
        self.assertIsNone(self.inventory(self.b, 'joint'))
        self.assertIsNone(self.renew('joint', 1, self.b))
        self.assertEqual(self.renew('joint', 1, self.c), ('joint',))
        self.assertIsNone(self.renew('joint', 1))
        self.assertEqual(self.inventory(self.a)['held'], 3)
        self.assertEqual(self.db.execute("SELECT revision FROM kb_active_sale").fetchall(), [(2,)])
        self.db.execute("UPDATE iumrah_client_devices SET revoked_at='now' WHERE id='device3'")
        self.assertIsNone(self.renew('joint', 2, self.c))
        self.assertIsNone(self.inventory(self.c))

    def test_legacy_drafts_preserve_forms_but_must_acquire_first(self):
        self.fx.new('legacy', party=1)
        self.fx.contact('legacy', 1)
        self.fx.traveler('legacy', 2, 1)
        self.install()
        self.assertEqual(self.inventory()['held'], 0)
        self.assertEqual(self.fx.reserve('legacy', 3), [])
        self.assertEqual(self.renew('legacy', 3), ('legacy',))
        self.assertEqual(self.fx.reserve('legacy', 4), [('legacy',)])
        actual = self.inventory()
        self.assertEqual((actual['held'], actual['reserved']), (0, 1))
        self.assertIsNone(self.renew('legacy', 5))
        self.assertEqual(self.db.execute('SELECT count(*) FROM kb_sale_hold').fetchone(), (0,))

    def test_expiry_releases_capacity_without_deleting_travelers(self):
        self.install()
        self.fx.new('draft', party=1)
        self.fx.contact('draft', 1)
        self.fx.traveler('draft', 2, 1)
        self.expire('draft')
        self.assertEqual(self.inventory()['held'], 0)
        self.assertIsNone(self.inventory(sale='draft')['expiresAt'])
        self.fx.new('next', self.b, party=3)
        self.assertEqual(self.fx.reserve('draft', 3), [])
        self.assertIsNone(self.renew('draft', 3))
        self.assertEqual(self.db.execute('SELECT count(*) FROM kb_active_traveler').fetchone(), (1,))
        self.db.execute("UPDATE kb_active_sale SET state='cancelled' WHERE id='next'")
        self.assertEqual(self.renew('draft', 3), ('draft',))
        self.assertEqual(self.fx.reserve('draft', 4), [('draft',)])
        self.assertEqual(self.inventory()['reserved'], 1)

    def test_existing_confirmed_party_occupies_inventory_after_upgrade(self):
        self.fx.new('paid', party=2)
        self.fx.contact('paid', 1)
        self.fx.traveler('paid', 2, 1)
        self.fx.traveler('paid', 3, 2)
        self.assertEqual(self.fx.reserve('paid', 4), [('paid',)])
        self.install()
        self.fx.new('oversized', party=2)
        self.assertEqual(self.fx.get('oversized'), [])
        self.fx.new('last', self.b, party=1)
        result = self.inventory()
        self.assertEqual((result['reserved'], result['held']), (2, 1))
        self.assertEqual(self.db.execute("DELETE FROM kb_planning WHERE id='GROUP'").rowcount, 0)

    def test_inventory_fence_preserves_quote_and_rejects_old_revision(self):
        self.install()
        self.fx.new('oversized', party=4, cap=4)
        self.assertFalse(self.fx.get('oversized'))
        self.fx.new('draft', party=1)
        update = "UPDATE kb_planning SET revision=revision+1 WHERE id='GROUP'"
        self.assertEqual(self.db.execute(update).rowcount, 0)
        self.assertEqual(self.db.execute("DELETE FROM kb_planning WHERE id='GROUP'").rowcount, 0)
        self.expire('draft')
        self.assertEqual(self.db.execute(update).rowcount, 1)
        self.assertEqual(self.inventory(sale='draft')['current'], 0)
        self.assertIsNone(self.renew('draft', 1))
        self.fx.new('stale', party=1)
        self.assertFalse(self.fx.get('stale'))


if __name__ == '__main__':
    unittest.main()
