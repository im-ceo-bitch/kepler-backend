"""The actual directory and clock statements, including a pre-migration dataset."""
import unittest
import test_active_sale as fixture

SQL = {p.stem: p.read_text() for p in (fixture.ROOT/'src/sale_workspace').glob('*.sql')}


class EmployeeDirectory(unittest.TestCase):
    def setUp(self):
        fx = fixture.ActiveSaleSQL()
        fx.setUp()
        self.addCleanup(fx.doCleanups)
        self.fx = fx
        self.db = fx.db
        # Make all dates equal so stable ordering depends on the sale and slot.
        for i in range(3):
            key = 'sale'+str(i)
            fx.new(key,party=20,cap=70)
            for slot in range(1,21):
                self.assertTrue(fx.traveler(key,slot,slot))
        self.db.execute('UPDATE kb_active_sale SET changed=100')
        for name in ['business14_departure_operations.sql','business15_active_sale.sql']:
            self.db.executescript((fixture.ROOT/'migrations'/name).read_text())

    def clock(self,user):
        return self.db.execute(SQL['clock'], (*user,'agency')).fetchone()[1]

    def rows(self,user,offset):
        records=self.db.execute(SQL['clients'], (*user,'agency',offset)).fetchall()
        return [(row[1],row[7]) for row in records]

    def test_page_has_a_lookahead_row_and_stable_order(self):
        first = self.rows(self.fx.a,0)
        second = self.rows(self.fx.c,40)
        self.assertEqual((len(first),len(second)),(41,20))
        self.assertEqual(first[40],second[0])
        self.assertEqual(len(set(first[:40]+second)),60)
        self.assertEqual(self.rows(self.fx.b,0),[])
        self.assertEqual(self.rows(('revoked','wrong'),0),[])

    def test_change_clock_follows_one_person_across_sessions(self):
        fx = self.fx
        before = self.clock(fx.a)
        self.assertTrue(fx.contact('sale1',21,fx.c))
        self.assertEqual(self.clock(fx.a),before+1)
        self.assertEqual(self.clock(fx.c),self.clock(fx.a))
        self.assertEqual(self.clock(fx.b),0)
        self.assertEqual(self.rows(fx.a,0)[0],('sale1',1))
        self.assertFalse(fx.contact('sale1',21,fx.a))
        self.assertEqual(self.clock(fx.a),before+1)
        self.db.execute("UPDATE kb_active_sale SET state='cancelled',revision=revision+1,contact=NULL WHERE id='sale1'")
        self.assertEqual(len(self.rows(fx.c,0)),40)
        self.assertGreater(self.clock(fx.a),before+1)

if __name__ == "__main__":
    unittest.main()
