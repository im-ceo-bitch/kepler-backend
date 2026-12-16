#!/usr/bin/env python3
"""Execute new Rust SQL constants against canonical fixture DDL; not WASM."""
import hashlib
import re
import sqlite3
import unittest
from test_identity_sql import fixture_data, ROOT, FIX, HASH, OTHER_HASH, NOW, PAST, FUTURE, DEVICE_SECRET


def sql(path):
    return dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT / path).read_text()))

LINK = sql('src/account_links_http.rs')
FLIGHT = sql('src/flight_search_http.rs')
SECRET = hashlib.sha256(DEVICE_SECRET.encode()).hexdigest()


class AccountLinks(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(':memory:')
        self.addCleanup(self.db.close)
        self.db.execute('PRAGMA foreign_keys=ON')
        fixture_data(self.db)
        for provider in ('apple','google'):
            self.db.executemany(f'INSERT INTO iumrah_client_{provider}_links VALUES(?,?,?,?)', [(provider+'-1',123456,PAST,PAST),(provider+'-2',654321,PAST,PAST)])
        self.db.commit()

    def unlink(self, provider='apple', owner=123456, token=HASH, secret=SECRET, event=None):
        event=event or provider+'_unlinked'
        with self.db:
            allowed=self.db.execute(LINK['AUTHORIZE_UNLINK'],('audit-'+provider,event,NOW,owner,token,'fixture-device',secret)).fetchall()
            self.db.execute(LINK['UNLINK_'+provider.upper()],(owner,'audit-'+provider))
        return allowed

    def remaining(self,provider='apple'):
        return self.db.execute(f'SELECT pilgrim_id FROM iumrah_client_{provider}_links ORDER BY pilgrim_id').fetchall()

    def test_apple(self):
        self.assertEqual(self.unlink(),[('audit-apple',)])
        self.assertEqual(self.remaining(),[(654321,)])
        self.assertEqual(self.remaining('google'),[(123456,),(654321,)])

    def test_google(self):
        self.assertEqual(self.unlink('google'),[('audit-google',)])
        self.assertEqual(self.remaining('google'),[(654321,)])

    def test_other_owner(self):
        self.assertEqual(self.unlink(owner=654321),[])
        self.assertEqual(self.remaining(),[(123456,),(654321,)])

    def test_other_token(self):
        self.assertEqual(self.unlink(token=OTHER_HASH),[])
        self.assertEqual(self.remaining(),[(123456,),(654321,)])

    def test_wrong_secret(self):
        self.assertEqual(self.unlink(secret='wrong'),[])
        self.assertEqual(self.remaining(),[(123456,),(654321,)])

    def test_demoted(self):
        self.db.execute('UPDATE iumrah_client_devices SET is_primary=0')
        self.assertEqual(self.unlink(),[])
        self.assertEqual(self.remaining(),[(123456,),(654321,)])

    def test_revoked_device(self):
        self.db.execute('UPDATE iumrah_client_devices SET revoked_at=?',(NOW,))
        self.assertEqual(self.unlink(),[])
        self.assertEqual(self.remaining(),[(123456,),(654321,)])

    def test_revoked_session(self):
        self.db.execute('UPDATE iumrah_account_sessions SET revoked_at=? WHERE token_hash=?',(NOW,HASH))
        self.assertEqual(self.unlink(),[])
        self.assertEqual(self.remaining(),[(123456,),(654321,)])

    def test_expired_session(self):
        self.db.execute('UPDATE iumrah_account_sessions SET expires_at=? WHERE token_hash=?',(NOW,HASH))
        self.assertEqual(self.unlink(),[])
        self.assertEqual(self.remaining(),[(123456,),(654321,)])

    def test_wrong_audit_event(self):
        self.unlink(event='google_unlinked')
        self.assertEqual(self.remaining(),[(123456,),(654321,)])


class FlightCache(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.addCleanup(self.db.close)
        self.db.executescript((FIX/'flight-schema.sql').read_text())
        self.db.execute('INSERT INTO flight_search_cache VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',('key','{}','{}','TAS','JED','2099-01-02',None,None,None,'a2-c0-s0-l0','economy',PAST,PAST,FUTURE,'2099-01-02'))

    def read(self,key='key',now=NOW,day='2026-12-15'):
        return self.db.execute(FLIGHT['CACHE_READ'],(key,now,day)).fetchone()

    def test_hit(self): self.assertIsNotNone(self.read())
    def test_miss(self): self.assertIsNone(self.read(key='unknown'))
    def test_expired(self): self.assertIsNone(self.read(now=FUTURE))
    def test_departed(self): self.assertIsNone(self.read(day='2099-01-03'))
    def test_injection(self): self.assertIsNone(self.read(key="' OR 1=1 --"))

if __name__=='__main__': unittest.main(verbosity=2)
