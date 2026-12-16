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
# Added to test_identity_sql.py so the existing CI quality gate executes it.
CONTACT = dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT/'src/contact_http.rs').read_text()))
class ContactSQL(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.db.execute('PRAGMA foreign_keys=ON');fixture_data(self.db);self.addCleanup(self.db.close)
        self.secret=hashlib.sha256(DEVICE_SECRET.encode()).hexdigest();self.pid=123456;self.proof='proof-hash';self.session='fixture-binding';self.now=NOW
        self.db.execute('INSERT INTO iumrah_client_security_proofs(id,proof_hash,pilgrim_id,session_id,purpose,created_at,expires_at) VALUES(?,?,?,?,?,?,?)',('proof1',self.proof,self.pid,self.session,'contact_change',PAST,FUTURE))
        self.db.commit()
    def run_sql(self,name,args):return self.db.execute(CONTACT[name],args)
    def address(self,kind):return 'new@example.invalid' if kind=='EMAIL' else '+998901234567'
    def table(self,kind):return 'iumrah_client_email_challenges' if kind=='EMAIL' else 'iumrah_client_sms_challenges'
    def contacts(self,kind):return 'iumrah_client_account_emails' if kind=='EMAIL' else 'iumrah_client_account_phones'
    def create(self,kind,id='challenge1',**overrides):
        vals=dict(id=id,pid=self.pid,normalized=self.address(kind),display=self.address(kind),salt='salt',hash='digest',expires=FUTURE,now=self.now,ip='ip',token=HASH,device='fixture-device',secret=self.secret,proof=self.proof,since=PAST)
        vals.update(overrides);return self.run_sql(kind+'_CREATE',tuple(vals.values())).fetchone()
    def confirm(self,kind,id='challenge1',audit='audit1',**overrides):
        vals=dict(audit=audit,pid=self.pid,normalized=self.address(kind),display=self.address(kind),id=id,hash='digest',salt='salt',now=self.now,iterations=100000,token=HASH,device='fixture-device',secret=self.secret,proof=self.proof)
        vals.update(overrides);link=(vals['pid'],vals['normalized'],vals['display'],vals['now'],vals['audit'])
        with self.db:
            got=self.run_sql(kind+'_AUTHORIZE',tuple(vals.values())).fetchone()
            self.run_sql(kind+'_LINK',link);self.run_sql(kind+'_PROFILE',(vals['pid'],vals['display'],vals['now'],vals['audit']));self.run_sql(kind+'_CONSUME',(vals['pid'],vals['now'],vals['audit'])+((vals['id'],) if kind=='SMS' else ())); self.run_sql('PROOF_CONSUME',(vals['now'],vals['proof'],vals['pid'],self.session,vals['audit']))
        return got
    def test_both_contact_types(self):
        for kind in ('EMAIL','SMS'):
            with self.subTest(kind=kind):
                self.db.execute('UPDATE iumrah_client_security_proofs SET consumed_at=NULL');self.assertEqual(self.create(kind,id=kind),(kind,))
                self.run_sql(kind+'_START_AUDIT',('start-'+kind,self.pid,self.session,self.now,kind))
                self.assertEqual(self.confirm(kind,id=kind,audit='done-'+kind),('done-'+kind,))
                self.assertEqual(self.db.execute(f'SELECT * FROM {self.contacts(kind)}').fetchone()[1:3],(self.address(kind),self.address(kind)))
                field='email' if kind=='EMAIL' else 'phone';self.assertEqual(self.db.execute(f'SELECT {field} FROM pilgrims WHERE id=?',(self.pid,)).fetchone()[0],self.address(kind))
                self.assertIsNone(self.run_sql(kind+'_READ',(kind,self.pid,self.now)).fetchone());self.assertIsNone(self.confirm(kind,id=kind,audit='replay-'+kind))
                self.assertIsNotNone(self.db.execute('SELECT consumed_at FROM iumrah_client_security_proofs').fetchone()[0])
    def test_rate_limit_per_account_ip_destination(self):
        for kind in ('EMAIL','SMS'):
            for i in range(5):self.assertIsNotNone(self.create(kind,id=f'{kind}-{i}',normalized=self.address(kind)+str(i),display=self.address(kind)+str(i),ip=str(i)))
            self.assertIsNone(self.create(kind,id=f'{kind}-6',ip='another'))
    def test_reject_wrong_proof_and_device_at_creation(self):
        for kind in ('EMAIL','SMS'):
            for key in ('proof','token','device','secret'):self.assertIsNone(self.create(kind,**{key:'bad'}))
    def test_otp_attempts_and_owner(self):
        for kind in ('EMAIL','SMS'):
            self.assertIsNotNone(self.create(kind));self.assertIsNone(self.run_sql(kind+'_READ',('challenge1',654321,self.now)).fetchone())
            for i in range(5):self.run_sql(kind+'_BAD',('challenge1',self.pid,self.now,'digest'))
            self.run_sql(kind+'_BAD',('challenge1',self.pid,self.now,'digest'))
            self.assertEqual(self.db.execute(f'SELECT attempts,consumed_at FROM {self.table(kind)}').fetchone(),(5,self.now));self.assertIsNone(self.confirm(kind))
    def test_wrong_challenge_hash_salt_and_iterations(self):
        for kind in ('EMAIL','SMS'):
            self.assertIsNotNone(self.create(kind))
            for key,value in [('hash','bad'),('salt','bad'),('iterations',99999),('normalized','other'),('display','other'),('proof','wrong'),('token','wrong'),('device','wrong'),('secret','wrong'),('id','wrong')]:
                self.assertIsNone(self.confirm(kind,**{key:value}));self.assertEqual(self.db.execute(f'SELECT count(*) FROM {self.contacts(kind)}').fetchone()[0],0)
    def test_revocation_and_expiry_after_read(self):
        for kind in ('EMAIL','SMS'):
            self.assertIsNotNone(self.create(kind));self.db.execute('UPDATE iumrah_account_sessions SET revoked_at=? WHERE token_hash=?',(self.now,HASH));self.assertIsNone(self.confirm(kind));self.db.execute('UPDATE iumrah_account_sessions SET revoked_at=NULL WHERE token_hash=?',(HASH,));self.db.execute('UPDATE iumrah_client_security_proofs SET expires_at=?',(self.now,));self.assertIsNone(self.confirm(kind));self.db.execute('UPDATE iumrah_client_security_proofs SET expires_at=?',(FUTURE,));self.db.execute(f'UPDATE {self.table(kind)} SET expires_at=?',(self.now,));self.assertIsNone(self.confirm(kind))
    def test_cross_account_collision(self):
        for kind in ('EMAIL','SMS'):
            self.assertIsNotNone(self.create(kind));self.db.execute(f'INSERT INTO {self.contacts(kind)} VALUES(?,?,?,?,?)',(654321,self.address(kind),self.address(kind),PAST,PAST));self.assertIsNotNone(self.run_sql(kind+'_COLLISION',(self.address(kind),self.pid)).fetchone());self.assertIsNone(self.confirm(kind));self.assertEqual(self.db.execute(f'SELECT pilgrim_id FROM {self.contacts(kind)}').fetchone()[0],654321)
    def test_delivery_failure_cancels_challenge(self):
        for kind in ('EMAIL','SMS'):
            self.assertIsNotNone(self.create(kind));self.run_sql(kind+'_CANCEL',(self.now,'challenge1'));self.assertIsNone(self.run_sql(kind+'_READ',('challenge1',self.pid,self.now)).fetchone());self.assertIsNone(self.confirm(kind))
        self.assertEqual(self.db.execute('SELECT provider_status FROM iumrah_client_sms_challenges').fetchone()[0],'failed')
    def test_sms_delivery_metadata(self):
        self.assertIsNotNone(self.create('SMS'));self.run_sql('SMS_DELIVERED',('provider-id','request-id','sent','challenge1'));self.assertEqual(self.db.execute('SELECT provider_sms_id,provider_request_id,provider_status FROM iumrah_client_sms_challenges').fetchone(),('provider-id','request-id','sent'));self.assertIsNotNone(self.confirm('SMS'));self.assertEqual(self.db.execute('SELECT provider_status FROM iumrah_client_sms_challenges').fetchone()[0],'sent')
    def test_proof_is_one_use_across_email_and_sms(self):
        self.assertIsNotNone(self.create('EMAIL'));self.assertIsNotNone(self.create('SMS'));self.assertIsNotNone(self.confirm('EMAIL'));self.assertIsNone(self.confirm('SMS',audit='audit2'));self.assertEqual(self.db.execute('SELECT count(*) FROM iumrah_client_account_phones').fetchone()[0],0)
    def test_link_failure_rolls_back_audit_proof_and_challenge(self):
        self.assertIsNotNone(self.create('EMAIL'));self.db.execute("CREATE TRIGGER fail_link BEFORE INSERT ON iumrah_client_account_emails BEGIN SELECT RAISE(ABORT,'fixture failure'); END");self.db.commit()
        with self.assertRaises(sqlite3.IntegrityError):self.confirm('EMAIL')
        self.assertIsNone(self.db.execute('SELECT id FROM iumrah_client_security_audit').fetchone());self.assertIsNone(self.db.execute('SELECT consumed_at FROM iumrah_client_security_proofs').fetchone()[0]);self.assertIsNotNone(self.run_sql('EMAIL_READ',('challenge1',self.pid,self.now)).fetchone())

if __name__=='__main__': unittest.main(verbosity=2)

