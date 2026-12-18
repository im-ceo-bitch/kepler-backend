#!/usr/bin/env python3
"""Execute exact source SQL against synthetic SQLite. No network or production D1."""
import json,re,sqlite3,unittest
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
def sql(file):
    return {a:b or c for a,b,c in re.findall(r'pub const (\w+)\s*:\s*&str\s*=\s*(?:r#"(.*?)"#|"([^"]*)")\s*;', (ROOT/'src'/file).read_text(),re.S)}
CARE=sql('care_http.rs'); REC=sql('booking_recovery_http.rs'); GRANT=sql('registration_http.rs')['BOOKING_GRANT']
NOW='2026-12-18T10:00:00.000Z'; FUTURE='2026-12-18T12:00:00.000Z'
class Care(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.addCleanup(self.db.close)
        for q in ['SCHEMA','STATUS_INDEX','KEY_INDEX']:self.db.execute(CARE[q])
    def insert(self,request_id='CARE-2026-ABCDEFG',key='aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee',source='ios',phone='123'):
        payload=json.dumps({'clientRequestID':key,'phone':phone},separators=(',',':'))
        args=[request_id,'ru','Test',phone,None,None,'TAS','flexible_month','2027-01',7,None,None,1,0,0,1,'makkahOnly',None,'balanced',4,'comfortable',0,1,1,1,'voice',None,None,payload,NOW,FUTURE,source]
        return self.db.execute(CARE['INSERT'],args).rowcount
    def test_unique_replay(self):
        self.assertEqual(self.insert(),1)
        self.assertEqual(self.insert('CARE-2026-BCDEFGH'),0)
        self.assertEqual(self.db.execute(CARE['EXISTING'],('aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee',)).fetchone()[0],'CARE-2026-ABCDEFG')
    def test_same_key_conflicting_payload_and_source(self):
        self.insert()
        self.assertEqual(self.insert('CARE-2026-BCDEFGH',source='telegram',phone='456'),0)
        row=self.db.execute(CARE['EXISTING'],('aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee',)).fetchone()
        self.assertEqual(row[-1],'ios');self.assertEqual(json.loads(row[-2])['phone'],'123')
    def test_unkeyed(self):
        self.assertEqual(self.insert(key=None),1)
        self.assertEqual(self.insert('CARE-2026-BCDEFGH',key=None),1)
    def test_status_update_and_list(self):
        self.insert()
        self.assertEqual(self.db.execute(CARE['UPDATE'],('IN_REVIEW',FUTURE,'CARE-2026-ABCDEFG')).rowcount,1)
        self.assertEqual(len(self.db.execute(CARE['LIST_STATUS'],('IN_REVIEW',10)).fetchall()),1)
        self.assertEqual(len(self.db.execute(CARE['LIST_STATUS'],('CARE_REQUEST',10)).fetchall()),0)
        self.assertEqual(len(self.db.execute(CARE['LIST'],(1,)).fetchall()),1)
        self.assertEqual(self.db.execute(CARE['UPDATE'],('READY',FUTURE,'absent')).rowcount,0)
class Recovery(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.addCleanup(self.db.close)
        self.db.executescript((ROOT/'tests/fixtures/booking-contact-proof-schema.sql').read_text())
        self.db.executescript((ROOT/'tests/fixtures/bookings-schema.sql').read_text())
        self.db.execute(REC['GRANTS'])
        self.db.execute("CREATE TABLE pilgrim_trips(booking_id TEXT,booking_number INTEGER)")
        self.db.execute("INSERT INTO pilgrim_trips VALUES('IUM-2026-ABCDEFG',12345)")
        self.db.execute("INSERT INTO bookings(id,access_token_hash,status,created_at,updated_at,lang,plan_id,total_cents,per_pilgrim_cents,traveler_count,rooms,origin_code,outbound_destination,return_origin,start_date,end_date,payload_json) VALUES('IUM-2026-ABCDEFG','primary','READY_TO_TRAVEL',?,?,'ru','p',1,1,1,1,'TAS','JED','JED','2027-01-01','2027-01-05','{}')",(NOW,NOW))
    def proof(self,channel,expiry=FUTURE,verified=NOW):
        table='iumrah_guest_booking_'+('email' if channel=='EMAIL' else 'phone')+'_challenges'
        field='email' if channel=='EMAIL' else 'phone'
        self.db.execute(f"INSERT INTO {table}(id,{field},salt,code_hash,created_at,expires_at,verified_at,verification_token_hash,proof_expires_at) VALUES('p','contact','salt','code',?,?,?,'hash',?)",(NOW,FUTURE,verified,expiry))
    def test_email_one_use(self):
        self.proof('EMAIL')
        self.assertEqual(self.db.execute(REC['EMAIL_PROOF'],('hash',NOW)).fetchone(),('contact',))
        self.assertEqual(self.db.execute(REC['EMAIL_CLAIM'],(NOW,'recovery:1','hash',NOW)).rowcount,1)
        self.assertEqual(self.db.execute(REC['EMAIL_CLAIM'],(NOW,'recovery:2','hash',NOW)).rowcount,0)
        self.assertIsNone(self.db.execute(REC['EMAIL_PROOF'],('hash',NOW)).fetchone())
    def test_sms_one_use(self):
        self.proof('SMS')
        self.assertEqual(self.db.execute(REC['SMS_PROOF'],('hash',NOW)).fetchone(),('contact',))
        self.assertEqual(self.db.execute(REC['SMS_CLAIM'],(NOW,'recovery:1','hash',NOW)).rowcount,1)
        self.assertEqual(self.db.execute(REC['SMS_CLAIM'],(NOW,'recovery:2','hash',NOW)).rowcount,0)
    def test_expired_unverified(self):
        self.proof('EMAIL',expiry=NOW);self.proof('SMS',verified=None)
        for c in ['EMAIL','SMS']:
            self.assertIsNone(self.db.execute(REC[c+'_PROOF'],('hash',NOW)).fetchone())
            self.assertEqual(self.db.execute(REC[c+'_CLAIM'],(NOW,'recovery:1','hash',NOW)).rowcount,0)
    def test_grant_revocation_and_primary_rotation(self):
        id='IUM-2026-ABCDEFG';self.db.execute(REC['ISSUE'],(id,'grant','primary','email','contact',NOW))
        self.assertIsNotNone(self.db.execute(GRANT,(id,'grant')).fetchone())
        self.db.execute("UPDATE bookings SET access_token_hash='new' WHERE id=?",(id,))
        self.assertIsNone(self.db.execute(GRANT,(id,'grant')).fetchone())
        self.db.execute("UPDATE bookings SET access_token_hash='primary' WHERE id=?",(id,))
        self.db.execute("UPDATE booking_device_grants_v3 SET revoked_at=?",(NOW,))
        self.assertIsNone(self.db.execute(GRANT,(id,'grant')).fetchone())
    def test_lookup_same_booking(self):
        self.assertEqual(self.db.execute(REC['TRIP_ID'],('IUM-2026-ABCDEFG',)).fetchone(),self.db.execute(REC['TRIP_NUMBER'],(12345,)).fetchone())
        self.assertIsNone(self.db.execute(REC['TRIP_NUMBER'],(12346,)).fetchone())
if __name__=='__main__':unittest.main()
