#!/usr/bin/env python3
"""Execute actual Rust SQL constants in SQLite against canonical table DDL.
These tests do not execute Rust or Cloudflare D1; CI separately exercises workerd.
"""
import hashlib
import json
import re
import sqlite3
import unittest
from pathlib import Path
ROOT = Path(__file__).resolve().parents[1]
FIX = ROOT / 'tests/fixtures'
SQL = dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT/'src/storage.rs').read_text()))
V = json.loads((FIX/'identity-vectors.json').read_text())
NOW='2026-12-15T12:00:00.000Z'
FUTURE='2099-01-01T00:00:00.000Z'
PAST='2020-01-01T00:00:00.000Z'
INSTALL='installation-fixture-123'
DEVICE_SECRET='abcdefghijklmnopqrstuvwxyz012345'
HASH=V['sessionHash']
OTHER_HASH=hashlib.sha256(b'other-fixture-token').hexdigest()

def fixture_data(db):
    db.executescript((FIX/'hotels-schema.sql').read_text())
    db.executemany('INSERT INTO pilgrims(id,first_name,last_name,display_name) VALUES(?,?,?,?)', [(123456,'Тест','Паломник','Псевдоним'),(654321,'Другой','Паломник','')])
    db.executemany('INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at) VALUES(?,?,?,?,?)', [(HASH,123456,PAST,FUTURE,PAST),(OTHER_HASH,654321,PAST,FUTURE,PAST)])
    db.execute('INSERT INTO iumrah_client_devices(id,pilgrim_id,installation_id,secret_hash,created_at,first_seen_at,last_seen_at,is_primary) VALUES(?,?,?,?,?,?,?,1)',('fixture-device',123456,INSTALL,hashlib.sha256(DEVICE_SECRET.encode()).hexdigest(),PAST,PAST,PAST))
    db.execute('INSERT INTO iumrah_client_session_bindings(session_id,token_hash,pilgrim_id,device_id,created_at,last_seen_at) VALUES(?,?,?,?,?,?)',('fixture-binding',HASH,123456,'fixture-device',PAST,PAST))
    db.commit()

class IdentitySQL(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.db.execute('PRAGMA foreign_keys=ON');self.db.row_factory=sqlite3.Row;fixture_data(self.db);self.addCleanup(self.db.close)
    def touch(self,h=HASH,t=NOW): return self.db.execute(SQL['TOUCH_SESSION'],(t,h)).fetchone()
    def revoke(self,h=HASH,t=NOW): return self.db.execute(SQL['REVOKE_SESSION'],(t,h)).fetchone()
    def profile(self,h=HASH,t=NOW): return self.db.execute(SQL['PROFILE'],(h,t)).fetchone()
    def device(self,h=HASH,p=123456,i=INSTALL,t=NOW): return self.db.execute(SQL['DEVICE_PROOF'],(h,p,i,t)).fetchone()
    def test_owner(self): self.assertEqual(self.touch()['pilgrim_id'],123456);self.assertEqual(self.profile()['id'],123456)
    def test_other_owner(self): self.assertEqual(self.profile(OTHER_HASH)['id'],654321)
    def test_unknown_hash(self): self.assertIsNone(self.touch('unknown'));self.assertIsNone(self.profile('unknown'));self.assertIsNone(self.revoke('unknown'))
    def test_expired(self): self.assertIsNone(self.touch(t=FUTURE));self.assertIsNone(self.profile(t=FUTURE));self.assertIsNone(self.revoke(t=FUTURE))
    def test_revoke(self): self.assertEqual(self.revoke()['pilgrim_id'],123456);self.assertIsNone(self.touch());self.assertIsNone(self.profile());self.assertIsNone(self.revoke())
    def test_revoke_other_unaffected(self): self.revoke();self.assertEqual(self.touch(OTHER_HASH)['pilgrim_id'],654321)
    def test_touch_only_owner(self): self.touch();self.assertEqual(self.db.execute('SELECT last_used_at FROM iumrah_account_sessions WHERE token_hash=?',(HASH,)).fetchone()[0],NOW);self.assertEqual(self.db.execute('SELECT last_used_at FROM iumrah_account_sessions WHERE token_hash=?',(OTHER_HASH,)).fetchone()[0],PAST)
    def test_sql_injection(self): self.assertIsNone(self.touch("' OR 1=1 --"));self.assertIsNone(self.revoke("' OR 1=1 --"));self.assertIsNotNone(self.profile())
    def test_device_binding(self): self.assertEqual(self.device()['device_id'],'fixture-device');self.assertEqual(self.device()['is_primary'],1)
    def test_device_cross_account(self): self.assertIsNone(self.device(p=654321));self.assertIsNone(self.device(h=OTHER_HASH,p=654321))
    def test_device_wrong_installation(self): self.assertIsNone(self.device(i='unknown-installation'))
    def test_device_expired_session(self): self.assertIsNone(self.device(t=FUTURE))
    def test_device_revoked_session(self): self.revoke();self.assertIsNone(self.device())
    def test_revoked_device(self): self.db.execute('UPDATE iumrah_client_devices SET revoked_at=?',(NOW,));self.assertIsNone(self.device())
    def test_device_cross_link(self): self.db.execute('UPDATE iumrah_client_devices SET pilgrim_id=654321 WHERE id=?',('fixture-device',));self.assertIsNone(self.device())
    def test_staff_version(self):
        db=sqlite3.connect(':memory:');self.addCleanup(db.close);db.executescript((FIX/'bookings-schema.sql').read_text());self.assertIsNone(db.execute(SQL['STAFF_VERSION']).fetchone());db.execute('INSERT INTO staff_recovery_state(id,credential_version) VALUES(1,2)');self.assertEqual(db.execute(SQL['STAFF_VERSION']).fetchone()[0],2);db.execute('UPDATE staff_recovery_state SET credential_version=3');self.assertEqual(db.execute(SQL['STAFF_VERSION']).fetchone()[0],3)
    def test_schema_unavailable(self):
        db=sqlite3.connect(':memory:');self.addCleanup(db.close)
        with self.assertRaises(sqlite3.OperationalError): db.execute(SQL['STAFF_VERSION'])
    def test_profile_exact_columns(self): self.assertEqual(set(self.profile().keys()),{'id','first_name','last_name','display_name','phone','email','telegram','whatsapp'})
if __name__=='__main__': unittest.main(verbosity=2)
