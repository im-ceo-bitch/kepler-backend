"""Access invariants on the same database and migrations as cash and the portal."""
import unittest
import test_master04_delivery as delivery

class Grant(unittest.TestCase):
    def setUp(self):
        seeded=delivery.Delivery()
        seeded.setUp()
        self.addCleanup(seeded.doCleanups)
        self.db=seeded.db
        self.db.execute("""INSERT INTO kb_trip_proof(challenge,org,sale,invite,slot,traveler_version,access_hash,access_until)
          VALUES(?,'agency','test','one',1,2,?,unixepoch()+1200)""",('a'*64,'b'*64))
        self.assertTrue(self.exists())

    def exists(self):
        return bool(self.db.execute("SELECT 1 FROM kb_trip_verified WHERE access_hash=?",('b'*64,)).fetchone())

    def test_expired_link_closes_even_a_new_grant(self):
        self.db.execute("UPDATE kb_connect_invite SET created=unixepoch()-200000,expires=unixepoch()-1")
        self.assertFalse(self.exists())
        self.assertIsNone(self.db.execute('SELECT * FROM kb_trip_open').fetchone())

    def test_expired_session_does_not_disable_family_link(self):
        self.db.execute("UPDATE kb_trip_proof SET access_until=unixepoch()")
        self.assertFalse(self.exists())
        self.assertIsNotNone(self.db.execute('SELECT * FROM kb_trip_open').fetchone())

    def test_new_passenger_revision_does_not_inherit_authorization(self):
        self.db.execute('UPDATE kb_active_traveler SET revision=revision+1')
        self.assertFalse(self.exists())

    def test_revoke_purges_session_and_reopening_cannot_restore_it(self):
        self.db.execute("UPDATE kb_connect_invite SET revoked=unixepoch()")
        self.assertFalse(self.exists())
        self.assertIsNone(self.db.execute("SELECT * FROM kb_trip_proof").fetchone())
        self.db.execute('UPDATE kb_connect_invite SET revoked=NULL')
        self.assertFalse(self.exists())

    def test_verified_view_excludes_personal_data_and_scan(self):
        fields=set(self.db.execute('SELECT * FROM kb_trip_verified').fetchone().keys())
        self.assertFalse(fields.intersection({'contact','document','data','token_cipher','ciphertext'}))

if __name__=='__main__': unittest.main()
