"""Exercise the released permissions against the native identity and actual SQL."""
import unittest
from pathlib import Path
import test_master02_team as team

ROOT = Path(__file__).resolve().parents[1]
SANDBOX_CREATE = (ROOT / 'src/active_sandbox/create.sql').read_text()
MEMBERS = (ROOT / 'src/departure_ops/members.sql').read_text()
AGENT = "f17e5a1e-1111-4111-8111-111111111111"


class StaffScope(unittest.TestCase):
    def setUp(self):
        self.fx = team.TeamTests()
        self.addCleanup(self.fx.doCleanups)
        self.fx.setUp()
        self.db = self.fx.db
        self.keys = (*self.fx.staff, 'agency')

    def rows(self, view, keys=None):
        return self.db.execute("SELECT * FROM " + view + " WHERE hash=? AND device=? AND org=?",
                               keys or self.keys).fetchall()

    def test_every_combination_is_enforced_by_native_statements(self):
        for mask in range(1, 32):
            with self.subTest(mask=mask):
                name = f'perm{mask}'
                token = self.fx.issue_set(mask, name=name)
                self.assertTrue(self.fx.q('ACCEPT', token, self.fx.staff))
                sales, booking, cash = (bool(mask & bit) for bit in (2, 4, 8))
                for view, allowed in [('kb_staff_sales', sales), ('kb_staff_planning', sales or booking),
                                      ('kb_staff_partner', booking), ('kb_staff_supplier', booking),
                                      ('kb_fin_permitted', sales or cash)]:
                    self.assertEqual(bool(self.rows(view)), allowed, view)
                    self.assertFalse(self.rows(view, (*self.keys[:2], 'another')), view)
                    self.assertFalse(self.rows(view, (self.keys[0], 'foreign-device', 'agency')), view)
                if sales or booking:
                    self.assertEqual(bool(self.rows('kb_staff_planning')[0]['booking']), booking)
                if booking:
                    self.assertNotEqual(self.rows('kb_staff_supplier')[0]['role'], 'owner')
                members = self.db.execute(MEMBERS, self.keys).fetchall()
                self.assertEqual(bool(members), booking)
                if members:
                    actor = next(m for m in members if m['id'] == 'staff')
                    self.assertEqual(actor['dutyMask'], mask)
                    self.assertEqual(actor['manager'], 1)
                self.assertTrue(self.fx.q('REVOKE', ('agency', name, '2')))
                self.assertFalse(self.rows('kb_staff_departure'))
                self.assertFalse(self.rows('kb_staff_sales'))

    def test_reassignment_preserves_base_role_but_immediately_stops_sales(self):
        token = self.fx.issue_set(2)
        self.fx.q('ACCEPT', token, self.fx.staff)
        self.assertTrue(self.db.execute(SANDBOX_CREATE, (*self.keys, AGENT,'manual','2')).rowcount)
        previous = self.rows('kb_staff_departure')[0]
        self.assertEqual(previous['role'], 'operator')
        self.assertTrue(self.fx.q('TEAM_CHANGE_SET', ('agency','combo','2','4','1')))
        incoming = self.rows('kb_staff_departure')[0]
        self.assertEqual(previous['role'], incoming['role'])
        self.assertNotEqual(previous['token'], incoming['token'])
        self.assertFalse(self.db.execute(SANDBOX_CREATE, (*self.keys, AGENT[:-1]+'2','manual','2')).rowcount)
        self.assertFalse(self.rows('kb_fin_permitted'))
        self.assertTrue(self.rows('kb_staff_partner'))

if __name__ == '__main__':
    unittest.main()
