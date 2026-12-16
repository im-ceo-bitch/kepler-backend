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


OTP_SQL=dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT/'src/otp_login_http.rs').read_text()))
OTP_LOGIN_SQL=dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT/'src/login.rs').read_text()))
class OtpLoginSQL(unittest.TestCase):
    pid=123456; email='fixture@example.invalid'; phone='+998901234567'; dh=hashlib.sha256(DEVICE_SECRET.encode()).hexdigest()
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.db.execute('PRAGMA foreign_keys=ON');fixture_data(self.db);self.addCleanup(self.db.close)
        for pid in (self.pid,654321):self.db.execute('INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,password_iterations,activated_at,password_updated_at,failed_attempts) VALUES(?,?,?,?,?,?,?)',(pid,V['salt'],V['passwordDigest'],100000,PAST,PAST,3))
        self.db.execute('INSERT INTO iumrah_client_account_emails VALUES(?,?,?,?,?)',(self.pid,self.email,self.email,PAST,PAST));self.db.execute('UPDATE pilgrims SET phone=? WHERE id=?',(' +998 (90) 123-45-67',self.pid));self.db.commit()
    def sql(self,key,*args):return self.db.execute(OTP_SQL[key],args)
    def shared(self,key,*args):return self.db.execute(OTP_LOGIN_SQL[key],args)
    def identity(self,kind):return self.phone if kind=='SMS' else self.email
    def table(self,kind):return 'iumrah_client_'+('sms' if kind=='SMS' else 'email')+'_challenges'
    def challenge(self,kind):return 'sms-login-test' if kind=='SMS' else 'challenge-login-test'
    def create(self,kind,id=None,ip='ip',at=NOW):
        v=self.identity(kind);return self.sql(kind+'_CREATE',id or self.challenge(kind),self.pid,v,v,'salt','hash',FUTURE,at,ip,PAST).fetchone()
    def issue(self,kind,token='new-token',installation=INSTALL,secret=None,**kw):
        secret=secret or self.dh;id=kw.get('id',self.challenge(kind));value=self.identity(kind);now=kw.get('now',NOW);pid=self.pid
        with self.db:
            self.sql(kind+'_ISSUE',token,now,FUTURE,id,pid,kw.get('hash','hash'),kw.get('salt','salt'),kw.get('iterations',100000),value,value,installation,secret)
            if kind=='SMS':
                self.sql('SMS_PROFILE',pid,value,now,token);self.sql('SMS_CONSUME_OTHER',now,pid,id,token);self.sql('SMS_LINK',pid,value,value,now,token).fetchall()
            self.sql(kind+'_CONSUME',now,id,pid,token)
            self.shared('UPSERT_DEVICE','new-device-'+token,pid,installation,secret,'iPhone','iPhone','iOS','','','ru',now,token)
            self.shared('RETIRE',now,pid,token,installation);self.shared('ROTATE',token,now,pid,installation);self.shared('BIND','new-session-'+token,token,pid,now,installation,secret)
            self.sql('DEVICE_LOCATION','Tashkent','Tashkent','UZ',pid,token);self.sql('SESSION_LOCATION','Tashkent','Tashkent','UZ',pid,token);self.sql('SUCCESS',now,pid,token);self.sql('AUDIT','audit-'+token,'phone_sign_in' if kind=='SMS' else 'email_sign_in',now,token,pid)
            return self.shared('FINISH',token,pid,installation,secret).fetchone()
    def test_email_success_rotate_and_replay(self):
        self.assertIsNotNone(self.create('EMAIL'));self.assertEqual(self.issue('EMAIL')[0],self.pid);self.assertIsNone(self.issue('EMAIL','replay'));self.assertEqual(self.db.execute('SELECT revoked_at FROM iumrah_account_sessions WHERE token_hash=?',(HASH,)).fetchone()[0],NOW);self.assertEqual(self.db.execute('SELECT failed_attempts FROM iumrah_accounts WHERE pilgrim_id=?',(self.pid,)).fetchone()[0],3);self.assertEqual(self.db.execute('SELECT event_type FROM iumrah_client_security_audit').fetchone()[0],'email_sign_in')
    def test_location_preserved(self):
        self.create('EMAIL');self.issue('EMAIL');self.assertEqual(self.db.execute('SELECT last_city,last_region,last_country FROM iumrah_client_devices WHERE id="fixture-device"').fetchone(),('Tashkent','Tashkent','UZ'));self.assertEqual(self.db.execute('SELECT last_city,last_region,last_country FROM iumrah_client_session_bindings WHERE token_hash="new-token"').fetchone(),('Tashkent','Tashkent','UZ'))
    def test_legacy_phone_unique_link(self):
        self.assertEqual(self.sql('SMS_OWNER',self.phone).fetchone()[0],self.pid);self.assertIsNotNone(self.create('SMS'));self.assertEqual(self.issue('SMS')[0],self.pid);self.assertEqual(self.db.execute('SELECT phone_normalized FROM iumrah_client_account_phones').fetchone()[0],self.phone);self.assertEqual(self.db.execute('SELECT phone FROM pilgrims WHERE id=?',(self.pid,)).fetchone()[0],self.phone);self.assertIsNone(self.issue('SMS','replay'))
    def test_verified_phone_does_not_relink(self):
        self.db.execute('INSERT INTO iumrah_client_account_phones VALUES(?,?,?,?,?)',(self.pid,self.phone,self.phone,PAST,PAST));self.assertIsNotNone(self.create('SMS'));self.assertIsNotNone(self.issue('SMS'));self.assertEqual(self.db.execute('SELECT verified_at FROM iumrah_client_account_phones').fetchone()[0],PAST)
    def test_phone_ambiguous(self):
        self.db.execute('UPDATE pilgrims SET phone=? WHERE id=654321',(self.phone,));self.assertIsNone(self.sql('SMS_OWNER',self.phone).fetchone());self.assertIsNone(self.create('SMS'))
    def test_phone_conflicting_verified_identity(self):
        self.db.execute('INSERT INTO iumrah_client_account_phones VALUES(?,?,?,?,?)',(self.pid,'+998909999999','+998909999999',PAST,PAST));self.assertIsNone(self.sql('SMS_OWNER',self.phone).fetchone());self.assertIsNone(self.create('SMS'))
    def test_verified_email_required(self):
        self.db.execute('DELETE FROM iumrah_client_account_emails');self.db.execute('UPDATE pilgrims SET email=? WHERE id=?',(self.email,self.pid));self.assertIsNone(self.sql('EMAIL_OWNER',self.email).fetchone());self.assertIsNone(self.create('EMAIL'))
    def test_email_cross_purpose(self):
        self.create('EMAIL','contact-test');self.assertIsNone(self.sql('EMAIL_READ','contact-test',NOW).fetchone());self.assertIsNone(self.issue('EMAIL',id='contact-test'));self.create('EMAIL');contact=dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT/'src/contact_http.rs').read_text()));self.assertIsNone(self.db.execute(contact['EMAIL_READ'],(self.challenge('EMAIL'),self.pid,NOW)).fetchone())
    def test_expired_or_changed_identity(self):
        self.create('EMAIL');self.assertIsNone(self.issue('EMAIL',now=FUTURE));self.db.execute('UPDATE iumrah_client_account_emails SET email_normalized=? WHERE pilgrim_id=?',('other@example.invalid',self.pid));self.assertIsNone(self.issue('EMAIL'));self.create('SMS');self.db.execute('UPDATE pilgrims SET phone=? WHERE id=?',('+998909999999',self.pid));self.assertIsNone(self.issue('SMS'))
    def test_wrong_device_does_not_consume(self):
        self.create('EMAIL');self.assertIsNone(self.issue('EMAIL',secret='wrong'));self.assertIsNotNone(self.sql('EMAIL_READ',self.challenge('EMAIL'),NOW).fetchone());self.assertIsNotNone(self.issue('EMAIL'))
    def test_challenge_version_recheck(self):
        self.create('EMAIL');self.assertIsNone(self.issue('EMAIL',hash='wrong'));self.assertIsNone(self.issue('EMAIL',salt='wrong'));self.assertIsNone(self.issue('EMAIL',iterations=1));self.assertIsNotNone(self.issue('EMAIL'))
    def test_attempt_limit(self):
        self.create('EMAIL');self.create('SMS');
        for kind in ('EMAIL','SMS'):
            for _ in range(6):self.sql(kind+'_BAD',self.challenge(kind),NOW,'hash')
            self.assertEqual(self.db.execute(f'SELECT attempts,consumed_at FROM {self.table(kind)}').fetchone(),(5,NOW));self.assertIsNone(self.issue(kind))
    def test_rate_limit(self):
        for kind in ('EMAIL','SMS'):
            for i in range(5):self.assertIsNotNone(self.create(kind,self.challenge(kind)+str(i)))
            self.assertIsNone(self.create(kind,self.challenge(kind)+'6'))
    def test_provider_failure(self):
        for kind in ('EMAIL','SMS'):
            self.create(kind);self.sql(kind+'_CANCEL',NOW,self.challenge(kind));self.assertIsNone(self.issue(kind))
    def test_transaction_rollback(self):
        self.create('SMS');self.db.execute("CREATE TRIGGER fail_link BEFORE INSERT ON iumrah_client_account_phones BEGIN SELECT RAISE(ABORT,'fixture failure'); END");self.db.commit()
        with self.assertRaises(sqlite3.IntegrityError):self.issue('SMS')
        self.assertIsNotNone(self.sql('SMS_READ',self.challenge('SMS'),NOW).fetchone());self.assertIsNone(self.db.execute("SELECT token_hash FROM iumrah_account_sessions WHERE token_hash='new-token'").fetchone());self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_client_account_phones').fetchone()[0],0)

# Run the actual SQL literals used by the new Rust registration/recovery handlers.
REG = dict(re.findall(r'pub const (\w+): &str =\s*"([^"\n]+)";', (ROOT/'src/registration_http.rs').read_text()))
PR = dict(re.findall(r'pub const (\w+): &str =\s*"([^"\n]+)";', (ROOT/'src/primary_recovery_http.rs').read_text()))
REG_LOGIN = dict(re.findall(r'pub const (\w+): &str =\s*"([^"\n]+)";', (ROOT/'src/login.rs').read_text()))
REG_CRED = dict(re.findall(r'pub const (\w+): &str =\s*"([^"\n]+)";', (ROOT/'src/credential_http.rs').read_text()))
class RegistrationSQL(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.db.execute('PRAGMA foreign_keys=ON');self.db.executescript((FIX/'hotels-schema.sql').read_text());self.db.executescript((FIX/'bookings-schema.sql').read_text());self.addCleanup(self.db.close)
        self.pid=1;self.db.execute("INSERT INTO pilgrims(id,first_name,last_name,email,phone) VALUES(1,'Old','Name','new@example.invalid','+998901111111'),(2,'Other','Name','other@example.invalid','+998901222222')")
        self.db.execute("INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id) VALUES('t','booking-a',1)")
        self.db.commit()
    def sql(self,k,*a):return self.db.execute(REG[k],a)
    def contact(self,kind):return 'new@example.invalid' if kind=='EMAIL' else '+998901111111'
    def purpose(self,kind,booking=False):return 'verify_email' if kind=='EMAIL' else ('activate_account' if booking else 'register_phone')
    def cid(self,kind,booking=False):return ('challenge-' if kind=='EMAIL' else 'sms-')+('activate-' if booking else 'register-')+'fixture'
    def create(self,kind,booking=False,cid=None,pid=None):
        v=self.contact(kind);return self.sql(kind+'_CREATE',cid or self.cid(kind,booking),self.purpose(kind,booking),pid if pid is not None else (None if kind=='EMAIL' and not booking else self.pid),v,v,'salt','hash',FUTURE,NOW,'ip',PAST).fetchone()
    def guard(self,kind,booking=False,**kw):
        v=self.contact(kind);return self.sql(kind+'_GUARD',kw.get('pid',self.pid),kw.get('now',NOW),kw.get('audit','marker'),'account_created',INSTALL,kw.get('secret','dh'),int(not booking),kw.get('cid',self.cid(kind,booking)),kw.get('purpose',self.purpose(kind,booking)),kw.get('owner',None if kind=='EMAIL' and not booking else self.pid),v,v,kw.get('hash','hash'),kw.get('salt','salt'),kw.get('iterations',100000),'booking-a' if booking else None).fetchone()
    def finish(self,kind,booking=False):
        v=self.contact(kind);pid=self.pid
        with self.db:
            if not self.guard(kind,booking):return None
            self.sql(kind+'_LINK',pid,v,v,NOW,'marker');self.sql(kind+'_PROFILE',pid,v,NOW,'marker');self.sql(kind+'_CONSUME',NOW,self.cid(kind,booking),pid,'marker');self.sql('UPSERT_PASSWORD',pid,'password-salt','password-hash',NOW,'marker');self.sql('ISSUE','new-token',pid,NOW,FUTURE,'marker')
            self.db.execute(REG_LOGIN['UPSERT_DEVICE'],('new-device',pid,INSTALL,'dh','iPhone','iPhone','iOS','','','',NOW,'new-token'))
            self.db.execute(REG_LOGIN['BIND'],('session-new','new-token',pid,NOW,INSTALL,'dh'));self.sql('PRIMARY',INSTALL,pid,'new-token');self.sql('AUDIT_SESSION','session-new','marker',pid,'new-token')
            return self.db.execute(REG_LOGIN['FINISH'],('new-token',pid,INSTALL,'dh')).fetchone()
    def test_email_registration_and_replay(self):
        self.assertIsNotNone(self.create('EMAIL'));self.assertIsNotNone(self.finish('EMAIL'));self.assertIsNone(self.guard('EMAIL',audit='again'));self.assertEqual(self.db.execute('SELECT is_primary FROM iumrah_client_devices').fetchone(),(1,))
    def test_sms_registration_and_replay(self):
        self.assertIsNotNone(self.create('SMS'));self.assertIsNotNone(self.finish('SMS'));self.assertIsNone(self.guard('SMS',audit='again'));self.assertEqual(self.db.execute('SELECT phone_normalized FROM iumrah_client_account_phones').fetchone(),(self.contact('SMS'),))
    def test_booking_email_activation(self):
        self.assertIsNotNone(self.create('EMAIL',True));self.assertIsNotNone(self.finish('EMAIL',True));self.assertIsNone(self.guard('EMAIL',True,audit='again'))
    def test_booking_sms_activation(self):
        self.assertIsNotNone(self.create('SMS',True));self.assertIsNotNone(self.finish('SMS',True));self.assertIsNone(self.guard('SMS',True,audit='again'))
    def test_booking_direct(self):
        self.assertIsNone(self.sql('ACCOUNT_GUARD',1,NOW,'bad','activate',INSTALL,'dh','wrong-booking').fetchone());self.assertIsNotNone(self.sql('ACCOUNT_GUARD',1,NOW,'ok','activate',INSTALL,'dh','booking-a').fetchone());self.sql('UPSERT_PASSWORD',1,'salt','hash',NOW,'ok');self.assertIsNone(self.sql('ACCOUNT_GUARD',1,NOW,'again','activate',INSTALL,'dh','booking-a').fetchone())
    def test_changed_trip_mapping(self):
        self.create('EMAIL',True);self.db.execute('UPDATE pilgrim_trips SET pilgrim_id=2 WHERE booking_id=\'booking-a\'');self.assertIsNone(self.guard('EMAIL',True))
    def test_expired_challenge(self):
        self.create('EMAIL');self.assertIsNone(self.guard('EMAIL',now=FUTURE))
    def test_otp_version_changed(self):
        self.create('EMAIL');self.assertIsNone(self.guard('EMAIL',hash='wrong'));self.assertIsNone(self.guard('EMAIL',salt='wrong'));self.assertIsNone(self.guard('EMAIL',iterations=99))
    def test_no_cross_account_sms(self):
        self.create('SMS');self.assertIsNone(self.guard('SMS',pid=2,owner=2))
    def test_no_cross_purpose(self):
        self.create('EMAIL',True);self.assertIsNone(self.guard('EMAIL',cid=self.cid('EMAIL',True)));self.create('SMS');self.assertIsNone(self.guard('SMS',True,cid=self.cid('SMS'),purpose='activate_account'))
    def test_collision_at_confirm(self):
        self.create('EMAIL');self.db.execute('INSERT INTO iumrah_client_account_emails VALUES(2,?,?,?,?)',(self.contact('EMAIL'),self.contact('EMAIL'),NOW,NOW));self.assertIsNone(self.guard('EMAIL'))
    def test_rate_limit(self):
        for i in range(5):self.assertIsNotNone(self.create('EMAIL',cid=f'challenge-register-{i}'))
        self.assertIsNone(self.create('EMAIL',cid='challenge-register-6'))
    def test_attempt_limit(self):
        self.create('SMS');
        for _ in range(6):self.sql('SMS_BAD',self.cid('SMS'),self.purpose('SMS'),NOW,'hash')
        self.assertIsNone(self.guard('SMS'));self.assertEqual(self.db.execute('SELECT attempts FROM iumrah_client_sms_challenges').fetchone(),(5,))
    def test_provider_failure(self):
        self.create('EMAIL');self.sql('EMAIL_CANCEL',NOW,self.cid('EMAIL'));self.assertIsNone(self.guard('EMAIL'))
    def test_transaction_rollback(self):
        self.create('EMAIL');self.db.execute("CREATE TRIGGER fail_account BEFORE INSERT ON iumrah_accounts BEGIN SELECT RAISE(ABORT,'fixture failure'); END");self.db.commit()
        with self.assertRaises(sqlite3.IntegrityError):self.finish('EMAIL')
        self.assertIsNotNone(self.sql('EMAIL_READ',self.cid('EMAIL'),'verify_email',NOW).fetchone());self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_client_account_emails').fetchone(),(0,))
    def test_reusable_profile(self):
        self.assertEqual(self.sql('EMAIL_REUSE',self.contact('EMAIL')).fetchall(),[(1,)]);self.sql('EMAIL_NEW',self.contact('EMAIL'),'New','Name','New Name',NOW);self.assertEqual(len(self.sql('EMAIL_REUSE',self.contact('EMAIL')).fetchall()),2)
    def test_referral(self):
        code='IUMR-'+'A'*24;self.db.execute('INSERT INTO iumrah_referral_codes VALUES(2,?,?)',(code,NOW));self.sql('REFERRAL',1,NOW,code);self.sql('REFERRAL',1,NOW,code);self.sql('REFERRAL',2,NOW,code);self.assertEqual(self.db.execute('SELECT invitee_id,referrer_id,reward_usd FROM iumrah_referrals').fetchall(),[(1,2,100)])

class PrimaryRecoverySQL(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.db.execute('PRAGMA foreign_keys=ON');fixture_data(self.db);self.addCleanup(self.db.close);self.pid=123456;self.email='fixture@example.invalid';self.phone='+998901111111';self.db.execute('INSERT INTO iumrah_client_account_emails VALUES(?,?,?,?,?)',(self.pid,self.email,self.email,PAST,PAST));self.db.execute('INSERT INTO iumrah_client_account_phones VALUES(?,?,?,?,?)',(self.pid,self.phone,self.phone,PAST,PAST));self.db.commit()
    def sql(self,k,*a):return self.db.execute(PR[k],a)
    def create(self,kind):
        val=self.email if kind=='EMAIL' else self.phone;purpose='verify_email' if kind=='EMAIL' else 'verify_phone';cid='challenge-recovery-fixture' if kind=='EMAIL' else 'sms-recovery-fixture';self.db.execute(REG[kind+'_CREATE'],(cid,purpose,self.pid,val,val,'salt','hash',FUTURE,NOW,'ip',PAST));return cid
    def mark(self,kind,**kw):
        val=self.email if kind=='EMAIL' else self.phone;cid='challenge-recovery-fixture' if kind=='EMAIL' else 'sms-recovery-fixture';return self.sql(kind+'_MARK',kw.get('audit','recover'),self.pid,kw.get('now',NOW),'primary_recovery_completed',kw.get('token',HASH),'fixture-binding','fixture-device',kw.get('secret',hashlib.sha256(DEVICE_SECRET.encode()).hexdigest()),cid,kw.get('hash','hash'),'salt',100000,val).fetchone()
    def test_email_one_use(self):
        cid=self.create('EMAIL');self.assertIsNotNone(self.mark('EMAIL'));self.sql('EMAIL_CONSUME',NOW,cid,self.pid,'recover');self.assertIsNone(self.mark('EMAIL',audit='second'))
    def test_sms_contact_changed(self):
        self.create('SMS');self.db.execute('UPDATE iumrah_client_account_phones SET phone_normalized=\'+998909999999\' WHERE pilgrim_id=?',(self.pid,));self.assertIsNone(self.mark('SMS'))
    def test_invalid_device(self):
        self.create('EMAIL');self.assertIsNone(self.mark('EMAIL',secret='wrong'));self.assertIsNone(self.mark('EMAIL',token=OTHER_HASH));self.assertIsNone(self.mark('EMAIL',hash='wrong'))
    def test_revoked_session(self):
        self.create('EMAIL');self.db.execute('UPDATE iumrah_account_sessions SET revoked_at=? WHERE token_hash=?',(NOW,HASH));self.assertIsNone(self.mark('EMAIL'))
    def test_proof_issue(self):
        self.create('EMAIL');self.assertIsNotNone(self.mark('EMAIL'));self.db.execute(REG_CRED['ISSUE_PROOF'],('proof','proof-hash',self.pid,'fixture-binding',NOW,FUTURE,'recover'));self.assertEqual(self.db.execute('SELECT proof_hash FROM iumrah_client_security_proofs').fetchone(),('proof-hash',))
    def test_contact_cannot_read_recovery(self):
        contact=dict(re.findall(r'pub const (\w+): &str =\s*"([^"\n]+)";', (ROOT/'src/contact_http.rs').read_text()))
        for kind in ('EMAIL','SMS'):
            cid=self.create(kind);self.assertIsNone(self.db.execute(contact[kind+'_READ'],(cid,self.pid,NOW)).fetchone())

# Direct execution of the new Rust SQL constants, not a duplicated implementation.
STAFF_SQL=dict(re.findall(r'pub const (\w+): &str =\s*"([^"\n]+)";', (ROOT/'src/staff_recovery_http.rs').read_text()))
PUBLIC_SQL=dict(re.findall(r'pub const (\w+):\s*&str\s*=\s*"([^"\n]+)";', (ROOT/'src/public_identity_http.rs').read_text()))
class StaffRecoverySQL(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.addCleanup(self.db.close)
        self.db.executescript((FIX/'bookings-schema.sql').read_text());self.db.execute(STAFF_SQL['INIT']);self.now=1800000000000
    def issue(self,t=None,challenge='a',digest='hash'):
        t=self.now if t is None else t
        return self.db.execute(STAFF_SQL['ISSUE'],(challenge,digest,t+600000,t,t-3600000,t,t-3600000,t-60000,t-3600000)).fetchall()
    def finish(self,t=None,challenge='a',digest='hash'):
        return self.db.execute(STAFF_SQL['FINISH'],('salt','password-hash',challenge,digest,self.now if t is None else t)).fetchall()
    def test_issue_once_per_minute(self):
        self.assertEqual(self.issue(),[(1,)]);self.assertEqual(self.issue(self.now+59999),[]);self.assertEqual(self.issue(self.now+60000),[(1,)])
    def test_five_per_hour(self):
        for i in range(5):self.assertEqual(self.issue(self.now+i*60000),[(1,)])
        self.assertEqual(self.issue(self.now+300000),[]);self.assertEqual(self.issue(self.now+3600000),[(1,)])
    def test_rotate_and_replay(self):
        self.issue();self.assertEqual(self.finish(),[(1,)]);self.assertEqual(self.finish(),[]);self.assertEqual(self.db.execute('SELECT credential_version,password_hash,challenge_id FROM staff_recovery_state').fetchone(),(1,'password-hash',None))
    def test_expired(self):
        self.issue();self.assertEqual(self.finish(self.now+600000),[])
    def test_wrong_digest(self):
        self.issue();self.assertEqual(self.finish(digest='wrong'),[])
    def test_attempt_limit(self):
        self.issue()
        for i in range(7):self.db.execute(STAFF_SQL['ATTEMPT'],('a',self.now))
        self.assertEqual(self.db.execute('SELECT attempts FROM staff_recovery_state').fetchone(),(5,));self.assertEqual(self.finish(),[])
    def test_replaced_challenge(self):
        self.issue();self.issue(self.now+60000,'b');self.assertEqual(self.finish(),[]);self.assertEqual(self.finish(self.now+60000,'b'),[(1,)])
    def test_old_delivery_failure_preserves_new(self):
        self.issue();self.issue(self.now+60000,'b');self.db.execute(STAFF_SQL['CLEAR'],('a',));self.assertEqual(self.finish(self.now+60000,'b'),[(1,)])
    def test_delivery_failure_invalidates(self):
        self.issue();self.db.execute(STAFF_SQL['CLEAR'],('a',));self.assertEqual(self.finish(),[])
    def test_transaction_rollback(self):
        self.issue();self.db.commit();self.finish();self.db.rollback();self.assertEqual(self.db.execute('SELECT credential_version FROM staff_recovery_state').fetchone(),(0,));self.assertEqual(self.finish(),[(1,)])
class PublicIdentitySQL(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.addCleanup(self.db.close);fixture_data(self.db)
    def test_public_projection(self):
        cur=self.db.execute(PUBLIC_SQL['PILGRIM'],(123456,));self.assertEqual([d[0] for d in cur.description],['id','first_name','last_name','display_name']);self.assertEqual(cur.fetchone()[0],123456)
    def test_public_missing(self):self.assertIsNone(self.db.execute(PUBLIC_SQL['PILGRIM'],(999999,)).fetchone())
    def test_owner_only_twenty_latest(self):
        for i in range(25):self.db.execute('INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id,updated_at) VALUES(?,?,?,?)',(f't{i}',f'b{i}',123456,f'2026-12-{i+1:02}'))
        self.db.execute("INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id,updated_at) VALUES('other','other',654321,'2099-01-01')")
        rows=self.db.execute(PUBLIC_SQL['TRIPS'],(123456,)).fetchall();self.assertEqual(len(rows),20);self.assertEqual(rows[0][0],'b24');self.assertEqual(rows[-1][0],'b5');self.assertNotIn('other',[r[0] for r in rows])
# Booking-bound phone verification: actual Rust SQL, not a simulated HTTP handler.
BP = dict(re.findall(r'pub const (\w+): &str =\s*"([^"\n]+)";', (ROOT/'src/booking_phone_http.rs').read_text()))
class BookingPhoneSQL(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.db.execute('PRAGMA foreign_keys=ON');self.db.executescript((FIX/'hotels-schema.sql').read_text());self.addCleanup(self.db.close)
        self.db.execute("INSERT INTO pilgrims(id,first_name) VALUES(1,'Fixture'),(2,'Other')")
        self.db.execute("INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id) VALUES('t','b',1)")
        self.phone='+998901234567';self.cid='sms-booking-test';self.create();self.db.commit()
    def create(self,cid=None,owner=1,expires=FUTURE,purpose='verify_phone'):
        return self.db.execute(REG['SMS_CREATE'],(cid or self.cid,purpose,owner,self.phone,self.phone,'salt','hash',expires,NOW,'ip',PAST)).fetchone()
    def guard(self,**kw):
        return self.db.execute(BP['CONFIRM_GUARD'],(kw.get('audit','marker'),kw.get('now',NOW),kw.get('pid',1),kw.get('booking','b'),kw.get('cid',self.cid),self.phone,self.phone,kw.get('hash','hash'),kw.get('salt','salt'),100000)).fetchone()
    def finish(self):
        with self.db:
            if not self.guard():return False
            self.db.execute(REG['SMS_LINK'],(1,self.phone,self.phone,NOW,'marker'));self.db.execute(REG['SMS_PROFILE'],(1,self.phone,NOW,'marker'));self.db.execute(BP['CONSUME_VERIFIED'],(NOW,self.cid,1,'marker'));self.db.execute(REG['SMS_CONSUME'],(NOW,self.cid,1,'marker'))
        return True
    def test_confirm_and_replay(self):
        self.assertTrue(self.finish());self.assertEqual(self.db.execute(BP['STATUS'],(1,)).fetchone(),(self.phone,NOW));self.assertIsNone(self.guard(audit='replay'));self.assertEqual(self.db.execute('SELECT phone FROM pilgrims WHERE id=1').fetchone(),(self.phone,));self.assertEqual(self.db.execute('SELECT provider_status FROM iumrah_client_sms_challenges WHERE id=?',(self.cid,)).fetchone(),('verified',))
    def test_wrong_booking_or_owner(self):
        self.assertIsNone(self.guard(booking='other'));self.assertIsNone(self.guard(pid=2));self.db.execute("UPDATE pilgrim_trips SET pilgrim_id=2");self.assertIsNone(self.guard())
    def test_wrong_scope(self):
        self.create('sms-recovery-fixture');self.create('sms-contact-fixture');self.assertIsNone(self.guard(cid='sms-recovery-fixture'));self.assertIsNone(self.guard(cid='sms-contact-fixture'))
    def test_expiry_and_digest(self):
        self.assertIsNone(self.guard(now=FUTURE));self.assertIsNone(self.guard(hash='wrong'));self.assertIsNone(self.guard(salt='wrong'))
    def test_active_account_protected(self):
        self.db.execute("INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,password_iterations,activated_at,password_updated_at) VALUES(1,'s','h',100000,?,?)",(NOW,NOW));self.assertIsNone(self.guard());self.assertIsNone(self.db.execute(BP['UNESTABLISHED'],(1,'b')).fetchone())
    def test_cannot_replace_verified_number(self):
        self.db.execute('INSERT INTO iumrah_client_account_phones VALUES(1,?,?,?,?)',('+998901111111','+998901111111',NOW,NOW));self.assertIsNone(self.guard())
    def test_collision(self):
        self.db.execute('INSERT INTO iumrah_client_account_phones VALUES(2,?,?,?,?)',(self.phone,self.phone,NOW,NOW));self.assertIsNone(self.guard())
    def test_rollback(self):
        self.db.execute("CREATE TRIGGER fail_phone BEFORE INSERT ON iumrah_client_account_phones BEGIN SELECT RAISE(ABORT,'test'); END");self.db.commit()
        with self.assertRaises(sqlite3.IntegrityError):self.finish()
        self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_client_security_audit').fetchone(),(0,));self.assertIsNone(self.db.execute('SELECT consumed_at FROM iumrah_client_sms_challenges WHERE id=?',(self.cid,)).fetchone()[0])
BS = dict(re.findall(r'pub const (\w+): &str =\s*"([^"\n]+)";', (ROOT/'src/booking_session_http.rs').read_text()))
class BookingSessionSQL(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.db.execute('PRAGMA foreign_keys=ON');self.db.executescript((FIX/'hotels-schema.sql').read_text());self.db.executescript((FIX/'booking-contact-proof-schema.sql').read_text());self.addCleanup(self.db.close)
        self.db.execute("INSERT INTO pilgrims(id,first_name) VALUES(1,'Fixture'),(2,'Other')");self.db.execute("INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id) VALUES('t','b',1)");self.email='fixture@example.invalid';self.phone='+998901234567';self.hash='proof-hash'
        for kind,field,contact in [('EMAIL','email',self.email),('SMS','phone',self.phone)]:
            self.db.execute(f'INSERT INTO iumrah_guest_booking_{field}_challenges(id,{field},salt,code_hash,created_at,expires_at,verified_at,verification_token_hash,proof_expires_at,consumed_at,booking_id) VALUES(?,?,?,?,?,?,?,?,?,?,?)',(kind,contact,'s','h',PAST,FUTURE,PAST,self.hash,FUTURE,PAST,'b'))
        self.db.commit()
    def sql(self,key,*args):return self.db.execute(BS[key],args)
    def contact(self,kind):return self.email if kind=='EMAIL' else self.phone
    def guard(self,kind,pid=1,context=1,active=False,marker='a',proof=None):return self.sql(kind+'_GUARD',marker,NOW,pid,'b',context,self.contact(kind),INSTALL,'device-hash',int(active),proof or self.hash).fetchone()
    def claim(self,kind):self.sql(kind+'_CLAIM',1,self.contact(kind),NOW,'b')
    def account(self,pid):self.db.execute('INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,password_iterations,activated_at,password_updated_at) VALUES(?,?,?,?,?,?)',(pid,'old-salt','old-hash',100000,NOW,NOW))
    def test_both_proof_channels(self):
        for kind in ('EMAIL','SMS'):
            self.assertEqual(self.sql(kind+'_PROOF',self.hash,'b',NOW).fetchone(),(self.contact(kind),));self.assertIsNone(self.sql(kind+'_PROOF',self.hash,'other',NOW).fetchone());self.assertIsNone(self.sql(kind+'_PROOF',self.hash,'b',FUTURE).fetchone());self.claim(kind);self.assertIsNotNone(self.guard(kind,marker=kind));self.assertIsNone(self.guard(kind,marker='wrong-'+kind,proof='wrong'))
    def test_unverified_proof_blocks(self):
        self.claim('EMAIL');self.db.execute('UPDATE iumrah_guest_booking_email_challenges SET consumed_at=NULL');self.assertIsNone(self.guard('EMAIL'))
    def test_cross_account_conflict(self):
        self.account(1);self.account(2);self.db.execute('INSERT INTO iumrah_client_account_emails VALUES(2,?,?,?,?)',(self.email,self.email,NOW,NOW));self.assertIsNone(self.guard('EMAIL',pid=2,active=True))
    def test_existing_other_owner_if_provisional(self):
        self.account(2);self.db.execute('INSERT INTO iumrah_client_account_emails VALUES(2,?,?,?,?)',(self.email,self.email,NOW,NOW));self.assertIsNotNone(self.guard('EMAIL',pid=2,active=True))
    def test_claim_never_replaces_existing_credential(self):
        self.claim('EMAIL');self.account(1);self.assertIsNotNone(self.guard('EMAIL',active=True));self.sql('NEW_ACCOUNT',1,'new','new',NOW,'a');self.assertEqual(self.db.execute('SELECT password_hash FROM iumrah_accounts').fetchone(),('old-hash',));self.sql('EMAIL_PROFILE',1,self.email,NOW,'a');self.assertEqual(self.db.execute('SELECT email FROM pilgrims WHERE id=1').fetchone(),('',))
    def test_new_profile_and_session(self):
        self.claim('SMS');self.assertIsNotNone(self.guard('SMS'));self.sql('SMS_PROFILE',1,self.phone,NOW,'a');self.sql('NEW_ACCOUNT',1,'salt','hash',NOW,'a');self.db.execute(REG['ISSUE'],('new-token',1,NOW,FUTURE,'a'));self.assertEqual(self.db.execute('SELECT phone FROM pilgrims WHERE id=1').fetchone(),(self.phone,));self.assertEqual(self.db.execute('SELECT pilgrim_id FROM iumrah_account_sessions').fetchone(),(1,))
    def test_audit_records_actual_binding_after_rotation(self):
        self.claim('SMS');self.assertIsNotNone(self.guard('SMS'));self.sql('NEW_ACCOUNT',1,'salt','hash',NOW,'a');self.db.execute(REG['ISSUE'],('new-token',1,NOW,FUTURE,'a'));self.db.execute('INSERT INTO iumrah_client_devices(id,pilgrim_id,installation_id,secret_hash,created_at,first_seen_at,last_seen_at) VALUES(?,?,?,?,?,?,?)',('d',1,INSTALL,'device-hash',NOW,NOW,NOW));self.db.execute('INSERT INTO iumrah_client_session_bindings(session_id,token_hash,pilgrim_id,device_id,created_at,last_seen_at) VALUES(?,?,?,?,?,?)',('existing-binding','new-token',1,'d',NOW,NOW));self.sql('AUDIT_BINDING','wrong-token',1,'a');self.assertEqual(self.db.execute('SELECT actor_session_id,target_session_id FROM iumrah_client_security_audit WHERE id="a"').fetchone(),(None,None));self.sql('AUDIT_BINDING','new-token',1,'a');self.assertEqual(self.db.execute("SELECT actor_session_id,target_session_id FROM iumrah_client_security_audit WHERE id='a'").fetchone(),('existing-binding','existing-binding'))
    def test_device_conflict(self):
        self.claim('EMAIL');self.db.execute('INSERT INTO iumrah_client_devices(id,pilgrim_id,installation_id,secret_hash,created_at,first_seen_at,last_seen_at) VALUES(?,?,?,?,?,?,?)',('d',1,INSTALL,'wrong',NOW,NOW,NOW));self.assertIsNone(self.guard('EMAIL'))
    def test_account_race(self):
        self.claim('EMAIL');self.assertIsNone(self.guard('EMAIL',active=True));self.db.execute('UPDATE pilgrim_trips SET pilgrim_id=2');self.assertIsNone(self.guard('EMAIL'))
# Execute the actual provider-independent D1 statements for both providers.
OAUTH = dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT/'src/oauth_http.rs').read_text()))
class OAuthSQL(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.db.execute('PRAGMA foreign_keys=ON');fixture_data(self.db);self.addCleanup(self.db.close)
        self.secret=hashlib.sha256(DEVICE_SECRET.encode()).hexdigest()
        self.db.execute('INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,activated_at,password_updated_at) VALUES(123456,?,?,?,?)',('salt','hash',PAST,PAST))
        self.db.execute('INSERT INTO iumrah_client_account_emails VALUES(123456,?,?,?,?)',('owner@example.invalid','owner@example.invalid',PAST,PAST))
    def sql(self,provider,key,*args):return self.db.execute(OAUTH[key].replace('@p@',provider),args)
    def sign_guard(self,provider,subject='external',pid=123456,email='owner@example.invalid',created=0,secret=None,marker='audit'):
        return self.sql(provider,'SIGN_GUARD',marker,provider+'_sign_in',NOW,pid,subject,created,email,INSTALL,secret or self.secret).fetchone()
    def link_guard(self,provider,subject='external',email='',marker='audit'):
        return self.sql(provider,'LINK_GUARD',marker,provider+'_id_linked',NOW,123456,HASH,'fixture-device',self.secret,subject,email).fetchone()
    def test_replay_and_provider_isolation(self):
        for provider in ('apple','google'):
            self.assertEqual(self.sql(provider,'CONSUME','digest',NOW).fetchone(),('digest',))
            self.assertIsNone(self.sql(provider,'CONSUME','digest',NOW).fetchone())
    def test_purge_legacy_assertions(self):
        for provider in ('apple','google'):
            self.sql(provider,'CONSUME','expired',PAST);self.sql(provider,'CONSUME','active',NOW);self.sql(provider,'PURGE','2025-01-01')
            self.assertEqual(self.db.execute(f'SELECT token_hash FROM iumrah_client_{provider}_assertions').fetchall(),[('active',)])
    def test_email_match_required_for_first_link(self):
        for p in ('apple','google'):
            self.assertIsNone(self.sign_guard(p,email='other@example.invalid'))
            self.assertIsNone(self.sign_guard(p,email=''))
            self.assertIsNotNone(self.sign_guard(p,marker=p))
    def test_existing_subject_does_not_require_email(self):
        for p in ('apple','google'):
            self.db.execute(f'INSERT INTO iumrah_client_{p}_links VALUES(?,?,?,?)',('external',123456,PAST,PAST))
            self.assertIsNotNone(self.sign_guard(p,email='',marker=p))
    def test_link_conflict_never_moves_owner(self):
        for p in ('apple','google'):
            self.db.execute(f'INSERT INTO iumrah_client_{p}_links VALUES(?,?,?,?)',('external',654321,PAST,PAST))
            self.assertIsNone(self.sign_guard(p));self.assertIsNone(self.link_guard(p))
            self.sql(p,'WRITE_LINK','external',123456,NOW,'missing')
            self.assertEqual(self.sql(p,'SUBJECT','external').fetchone(),(654321,))
    def test_one_subject_per_account(self):
        for p in ('apple','google'):
            self.db.execute(f'INSERT INTO iumrah_client_{p}_links VALUES(?,?,?,?)',('original',123456,PAST,PAST))
            self.assertIsNone(self.sign_guard(p));self.assertIsNone(self.link_guard(p))
    def test_link_requires_primary_device(self):
        self.db.execute('UPDATE iumrah_client_devices SET is_primary=0')
        for p in ('apple','google'):self.assertIsNone(self.link_guard(p))
    def test_link_requires_current_session(self):
        self.db.execute('UPDATE iumrah_account_sessions SET revoked_at=? WHERE token_hash=?',(NOW,HASH))
        for p in ('apple','google'):self.assertIsNone(self.link_guard(p))
    def test_email_collision(self):
        self.db.execute('INSERT INTO iumrah_client_account_emails VALUES(654321,?,?,?,?)',('other@example.invalid','other@example.invalid',PAST,PAST))
        for p in ('apple','google'):self.assertIsNone(self.link_guard(p,email='other@example.invalid'))
    def test_existing_device_secret_mismatch(self):
        for p in ('apple','google'):self.assertIsNone(self.sign_guard(p,secret='wrong'))
    def test_link_and_email_never_overwrite_existing_email(self):
        for p in ('apple','google'):
            self.assertIsNotNone(self.link_guard(p,email='new@example.invalid',marker=p))
            self.sql(p,'WRITE_LINK','external',123456,NOW,p)
            self.sql(p,'ADD_EMAIL',123456,'new@example.invalid',NOW,p)
            self.sql(p,'EMAIL_PROFILE',123456,'new@example.invalid',NOW,p)
            self.assertEqual(self.sql(p,'SUBJECT','external').fetchone(),(123456,))
            self.assertEqual(self.db.execute('SELECT email_normalized FROM iumrah_client_account_emails WHERE pilgrim_id=123456').fetchone(),('owner@example.invalid',))
    def test_reauth_requires_matching_subject_and_device(self):
        for p in ('apple','google'):
            self.db.execute(f'INSERT INTO iumrah_client_{p}_links VALUES(?,?,?,?)',('external',123456,PAST,PAST))
            args=(p,'contact_change_authorized_'+p,NOW,123456,HASH,'fixture-device',self.secret)
            self.assertIsNone(self.sql(p,'REAUTH_GUARD',*args,'different').fetchone())
            self.assertIsNotNone(self.sql(p,'REAUTH_GUARD',*args,'external').fetchone())
    def test_new_account_atomic_guard_and_session(self):
        for p,pid in [('apple',771001),('google',771002)]:
            email=p+'@example.invalid';self.db.execute('INSERT INTO pilgrims(id,email) VALUES(?,?)',(pid,email))
            self.assertIsNotNone(self.sign_guard(p,pid=pid,email=email,created=1,marker=p))
            self.sql(p,'ADD_EMAIL',pid,email,NOW,p);self.sql(p,'NEW_ACCOUNT',pid,'salt','password-hash',NOW,p);self.sql(p,'WRITE_LINK','external',pid,NOW,p)
            self.db.execute(REG['ISSUE'],(p+'-token',pid,NOW,FUTURE,p))
            self.assertEqual(self.sql(p,'SUBJECT','external').fetchone(),(pid,))
            self.assertEqual(self.db.execute('SELECT pilgrim_id FROM iumrah_account_sessions WHERE token_hash=?',(p+'-token',)).fetchone(),(pid,))
            self.assertIsNone(self.sign_guard(p,pid=pid,email=email,created=1,marker=p+'2'))
    def test_cleanup_does_not_delete_trip_or_active_account(self):
        self.db.execute("INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id) VALUES('t','b',654321)")
        self.sql('apple','CLEANUP',654321);self.sql('apple','CLEANUP',123456)
        self.assertEqual(self.db.execute('SELECT COUNT(*) FROM pilgrims').fetchone(),(2,))

# Exercise the exact booking activation and ownership SQL in the existing CI suite.
from test_booking_identity_sql import BookingIdentity

if __name__=='__main__': unittest.main(verbosity=2)

