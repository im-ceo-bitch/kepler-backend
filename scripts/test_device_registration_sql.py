#!/usr/bin/env python3
"""Execute Rust registration statements together against original D1 table DDL.
No claim of Rust/WASM execution: this suite validates SQL and transactional behavior.
"""
import hashlib
import re
import sqlite3
import unittest
from test_identity_sql import ROOT, fixture_data, HASH, OTHER_HASH, NOW, PAST, FUTURE, INSTALL, DEVICE_SECRET

SQL = dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT/'src/device_registration_http.rs').read_text()))
SECURITY = dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT/'src/security_http.rs').read_text()))
SECRET = hashlib.sha256(DEVICE_SECRET.encode()).hexdigest()
NEW_SECRET = hashlib.sha256(b'a'*32).hexdigest()
NEW_INSTALL = 'installation-fixture-456'

class Registration(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(':memory:')
        self.db.execute('PRAGMA foreign_keys=ON')
        fixture_data(self.db)
        self.addCleanup(self.db.close)

    def session(self, token, owner=123456, expires=FUTURE):
        self.db.execute('INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at) VALUES(?,?,?,?,?)',(token,owner,PAST,expires,PAST))
        self.db.commit()

    def register(self, token=HASH, owner=123456, install=INSTALL, secret=SECRET, name='Renamed iPhone', device='new-device', session='new-session', now=NOW):
        common=(token,owner,now,install,secret)
        loc=('Tashkent','Tashkent','UZ')
        with self.db:
            changed=self.db.execute(SQL['REGISTER_DEVICE'],common+(device,name,'iPhone','iOS','27','1.0','ru')+loc).fetchall()
            self.db.execute(SQL['RETIRE_DUPLICATES'],common)
            self.db.execute(SQL['UPDATE_CURRENT'],common+loc)
            self.db.execute(SQL['ROTATE_EXISTING'],common+loc)
            self.db.execute(SQL['CREATE_BINDING'],common+loc+(session,))
            finished=self.db.execute(SQL['REGISTRATION_FINISH'],common).fetchall()
        if not changed:
            self.assertFalse(finished)
            return self.db.execute(SQL['REGISTRATION_ERROR'],common).fetchone()[0]
        self.assertEqual(len(changed),1)
        self.assertEqual(len(finished),1)
        return finished[0][0]

    def snapshot(self):
        return tuple(tuple(self.db.execute('SELECT * FROM '+t+' ORDER BY 1')) for t in ('iumrah_client_devices','iumrah_client_session_bindings','iumrah_account_sessions'))

    def test_existing_registration_keeps_primary_and_id(self):
        self.assertEqual(self.register(),'fixture-binding')
        self.assertEqual(self.db.execute('SELECT id,is_primary,name,last_city,last_region,last_country FROM iumrah_client_devices').fetchone(),('fixture-device',1,'Renamed iPhone','Tashkent','Tashkent','UZ'))
        self.assertEqual(self.db.execute('SELECT last_city,last_region,last_country FROM iumrah_client_session_bindings').fetchone(),('Tashkent','Tashkent','UZ'))

    def test_repeat_idempotent(self):
        self.assertEqual(self.register(),'fixture-binding')
        self.assertEqual(self.register(),'fixture-binding')
        self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_client_devices').fetchone()[0],1)
        self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_client_session_bindings').fetchone()[0],1)

    def test_new_device(self):
        self.session('new-token')
        self.assertEqual(self.register('new-token',install=NEW_INSTALL,secret=NEW_SECRET),'new-session')
        self.assertEqual(self.db.execute('SELECT id,is_primary FROM iumrah_client_devices ORDER BY id').fetchall(),[('fixture-device',1),('new-device',0)])
        self.assertIsNone(self.db.execute('SELECT revoked_at FROM iumrah_account_sessions WHERE token_hash=?',(HASH,)).fetchone()[0])

    def test_unbound_legacy_handle_preserved(self):
        self.session('new-token')
        self.db.execute('INSERT INTO iumrah_client_session_bindings(session_id,token_hash,pilgrim_id,device_id,created_at,last_seen_at) VALUES(?,?,?,?,?,?)',('legacy-handle','new-token',123456,None,PAST,PAST))
        self.db.commit()
        self.assertEqual(self.register('new-token',install=NEW_INSTALL,secret=NEW_SECRET),'legacy-handle')

    def test_new_token_same_installation_rotates_logical_session(self):
        self.session('new-token')
        self.assertEqual(self.register('new-token'),'fixture-binding')
        self.assertEqual(self.db.execute('SELECT token_hash,device_id FROM iumrah_client_session_bindings').fetchone(),('new-token','fixture-device'))
        self.assertEqual(self.db.execute('SELECT revoked_at FROM iumrah_account_sessions WHERE token_hash=?',(HASH,)).fetchone()[0],NOW)
        self.assertIsNone(self.db.execute('SELECT revoked_at FROM iumrah_account_sessions WHERE token_hash=?',(OTHER_HASH,)).fetchone()[0])

    def test_wrong_secret_no_mutation(self):
        before=self.snapshot();self.assertEqual(self.register(secret=NEW_SECRET),'DEVICE_ID_CONFLICT');self.assertEqual(self.snapshot(),before)

    def test_existing_token_cannot_rebind(self):
        before=self.snapshot();self.assertEqual(self.register(install=NEW_INSTALL,secret=NEW_SECRET),'SESSION_ALREADY_BOUND');self.assertEqual(self.snapshot(),before)

    def test_other_account_no_mutation(self):
        before=self.snapshot();self.assertEqual(self.register(token=OTHER_HASH),'ACCOUNT_SESSION_INVALID');self.assertEqual(self.snapshot(),before)

    def test_forged_token_no_mutation(self):
        before=self.snapshot();self.assertEqual(self.register(token="' OR 1=1 --"),'ACCOUNT_SESSION_INVALID');self.assertEqual(self.snapshot(),before)

    def test_expired_token_no_mutation(self):
        self.db.execute('UPDATE iumrah_account_sessions SET expires_at=? WHERE token_hash=?',(PAST,HASH));self.db.commit()
        before=self.snapshot();self.assertEqual(self.register(),'ACCOUNT_SESSION_INVALID');self.assertEqual(self.snapshot(),before)

    def test_revoked_token_no_mutation(self):
        self.db.execute('UPDATE iumrah_account_sessions SET revoked_at=? WHERE token_hash=?',(NOW,HASH));self.db.commit()
        before=self.snapshot();self.assertEqual(self.register(),'ACCOUNT_SESSION_INVALID');self.assertEqual(self.snapshot(),before)

    def test_other_account_same_installation_is_independent(self):
        self.assertEqual(self.register(token=OTHER_HASH,owner=654321,secret=NEW_SECRET),'new-session')
        self.assertEqual(self.db.execute('SELECT pilgrim_id,is_primary FROM iumrah_client_devices ORDER BY pilgrim_id').fetchall(),[(123456,1),(654321,0)])

    def test_atomic_rollback_when_binding_insert_fails(self):
        self.session('new-token')
        before=self.snapshot()
        with self.assertRaises(sqlite3.IntegrityError):self.register('new-token',install=NEW_INSTALL,secret=NEW_SECRET,session='fixture-binding')
        self.assertEqual(self.snapshot(),before)

    def test_corrupt_cross_owner_binding_denied(self):
        self.db.execute('UPDATE iumrah_client_session_bindings SET pilgrim_id=654321 WHERE token_hash=?',(HASH,));self.db.commit()
        before=self.snapshot();self.assertEqual(self.register(),'SESSION_ALREADY_BOUND');self.assertEqual(self.snapshot(),before)

    def test_expired_previous_token_revoked_when_rotated(self):
        self.db.execute('UPDATE iumrah_account_sessions SET expires_at=? WHERE token_hash=?',(PAST,HASH));self.db.commit()
        self.session('new-token')
        self.assertEqual(self.register('new-token'),'fixture-binding')
        self.assertEqual(self.db.execute('SELECT revoked_at FROM iumrah_account_sessions WHERE token_hash=?',(HASH,)).fetchone()[0],NOW)

    def overview_proof(self, secret=SECRET, now=NOW):
        return (123456,now,HASH,'fixture-device',secret)

    def test_legacy_overview_preserves_unbound_sessions(self):
        self.session('legacy-token')
        proof=self.overview_proof()
        self.assertEqual(self.db.execute(SECURITY['LEGACY_SESSIONS'],proof).fetchall(),[('legacy-token',)])
        self.db.execute(SECURITY['LEGACY_HANDLE'],proof+('legacy-handle','legacy-token'))
        self.assertEqual(self.db.execute('SELECT device_id,created_at,last_seen_at FROM iumrah_client_session_bindings WHERE session_id=?',('legacy-handle',)).fetchone(),(None,PAST,PAST))
        self.assertEqual(self.db.execute(SECURITY['LEGACY_SESSIONS'],proof).fetchall(),[])
        self.db.execute(SECURITY['LEGACY_HANDLE'],proof+('other-handle','legacy-token'))
        self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_client_session_bindings WHERE token_hash=?',('legacy-token',)).fetchone()[0],1)
        self.db.execute(SECURITY['LEGACY_HANDLE'],proof+('cross-owner-handle',OTHER_HASH))
        self.assertIsNone(self.db.execute('SELECT session_id FROM iumrah_client_session_bindings WHERE token_hash=?',(OTHER_HASH,)).fetchone())

    def add_binding(self, session, token, device):
        self.db.execute('INSERT INTO iumrah_client_session_bindings(session_id,token_hash,pilgrim_id,device_id,created_at,last_seen_at) VALUES(?,?,?,?,?,?)',(session,token,123456,device,PAST,PAST));self.db.commit()

    def test_overview_dedup_preserves_current_even_if_older(self):
        self.session('duplicate-token');self.add_binding('duplicate-handle','duplicate-token','fixture-device')
        self.db.execute('UPDATE iumrah_account_sessions SET last_used_at=? WHERE token_hash=?',(NOW,'duplicate-token'))
        self.db.execute(SECURITY['COLLAPSE_DUPLICATES'],self.overview_proof())
        self.assertEqual(self.db.execute('SELECT revoked_at FROM iumrah_account_sessions WHERE token_hash=?',('duplicate-token',)).fetchone()[0],NOW)
        self.assertIsNone(self.db.execute('SELECT revoked_at FROM iumrah_account_sessions WHERE token_hash=?',(HASH,)).fetchone()[0])
        self.assertIsNone(self.db.execute('SELECT revoked_at FROM iumrah_account_sessions WHERE token_hash=?',(OTHER_HASH,)).fetchone()[0])

    def test_overview_dedup_other_device_keeps_latest(self):
        self.session('other-device-token');self.register('other-device-token',install=NEW_INSTALL,secret=NEW_SECRET)
        self.session('old-other-device-token');self.add_binding('old-other-device-handle','old-other-device-token','new-device')
        self.db.execute('UPDATE iumrah_account_sessions SET last_used_at=? WHERE token_hash=?',(NOW,'other-device-token'))
        self.db.execute(SECURITY['COLLAPSE_DUPLICATES'],self.overview_proof())
        self.assertEqual(self.db.execute('SELECT revoked_at FROM iumrah_account_sessions WHERE token_hash=?',('old-other-device-token',)).fetchone()[0],NOW)
        self.assertIsNone(self.db.execute('SELECT revoked_at FROM iumrah_account_sessions WHERE token_hash=?',('other-device-token',)).fetchone()[0])

    def test_overview_repairs_require_live_device_proof(self):
        self.session('legacy-token');self.session('duplicate-token');self.add_binding('duplicate-handle','duplicate-token','fixture-device')
        for proof in (self.overview_proof(secret='wrong'),self.overview_proof(now=FUTURE),(654321,NOW,HASH,'fixture-device',SECRET)):
            before=self.snapshot()
            self.assertEqual(self.db.execute(SECURITY['LEGACY_SESSIONS'],proof).fetchall(),[])
            self.db.execute(SECURITY['LEGACY_HANDLE'],proof+('legacy-handle','legacy-token'))
            self.db.execute(SECURITY['COLLAPSE_DUPLICATES'],proof)
            self.assertEqual(self.snapshot(),before)

if __name__=='__main__':unittest.main(verbosity=2)
