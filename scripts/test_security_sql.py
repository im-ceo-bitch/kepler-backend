#!/usr/bin/env python3
import sqlite3,unittest,re,hashlib
from test_identity_sql import fixture_data, ROOT, HASH, OTHER_HASH, NOW, PAST, FUTURE, DEVICE_SECRET
SQL=dict(re.findall(r'pub const (\w+): &str =\s*"([^"]+)";', (ROOT/'src/security_http.rs').read_text()))
DH=hashlib.sha256(DEVICE_SECRET.encode()).hexdigest(); SECOND='b'*64
class SecuritySQL(unittest.TestCase):
 def setUp(self):
  self.db=sqlite3.connect(':memory:');self.db.execute('PRAGMA foreign_keys=ON');fixture_data(self.db);self.addCleanup(self.db.close)
  self.db.execute('INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at) VALUES(?,?,?,?,?)',(SECOND,123456,PAST,FUTURE,PAST))
  self.db.execute('INSERT INTO iumrah_client_session_bindings(session_id,token_hash,pilgrim_id,device_id,created_at,last_seen_at) VALUES(?,?,?,?,?,?)',('second-session',SECOND,123456,None,PAST,PAST))
  self.db.execute('INSERT INTO iumrah_client_session_bindings(session_id,token_hash,pilgrim_id,device_id,created_at,last_seen_at) VALUES(?,?,?,?,?,?)',('other-session',OTHER_HASH,654321,None,PAST,PAST));self.db.commit()
 def terminate(self,target='second-session',hash=HASH,secret=DH):
  with self.db:
   result=self.db.execute(SQL['TERMINATE'],(NOW,123456,target,hash,'fixture-device',secret)).fetchall()
   self.db.execute(SQL['AUDIT_IF_CHANGED'],('audit-'+target,123456,'fixture-binding',target,NOW));return result
 def test_primary(self):self.assertEqual(self.terminate(),[(SECOND,)]);self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_client_security_audit').fetchone()[0],1)
 def test_cross_account(self):self.assertEqual(self.terminate('other-session'),[]);self.assertEqual(self.db.execute('SELECT COUNT(*) FROM iumrah_client_security_audit').fetchone()[0],0)
 def test_nonprimary(self):self.db.execute('UPDATE iumrah_client_devices SET is_primary=0');self.assertEqual(self.terminate(),[]);self.assertEqual(self.terminate('fixture-binding'),[(HASH,)])
 def test_wrong_secret(self):self.assertEqual(self.terminate(secret='wrong'),[])
 def test_revoked_actor(self):self.db.execute('UPDATE iumrah_account_sessions SET revoked_at=? WHERE token_hash=?',(NOW,HASH));self.assertEqual(self.terminate(),[])
 def test_revoked_device(self):self.db.execute('UPDATE iumrah_client_devices SET revoked_at=?',(NOW,));self.assertEqual(self.terminate(),[])
 def test_list_owner(self):self.assertEqual([r[0] for r in self.db.execute(SQL['SESSION_LIST'],(123456,NOW,HASH))],['fixture-binding','second-session'])
 def test_list_after_revoke(self):self.terminate();self.assertEqual([r[0] for r in self.db.execute(SQL['SESSION_LIST'],(123456,NOW,HASH))],['fixture-binding'])
 def test_expiry(self):self.db.execute('UPDATE iumrah_account_sessions SET expires_at=? WHERE token_hash=?',(PAST,SECOND));self.assertEqual(self.terminate(),[])
if __name__=='__main__':unittest.main(verbosity=2)
