"""Execute the shipped Rust SQL constants on canonical SQLite schema, no fake API.

Run after extraction with Python stdlib. The separate smoke script exercises
compiled WASM when worker-build/Wrangler are available.
"""
import hashlib,json,re,sqlite3,unittest
from pathlib import Path
from test_identity_sql import ROOT,V,PAST,FUTURE,fixture_data,HASH,OTHER_HASH,INSTALL,DEVICE_SECRET
from test_business09_sql import sql as planning_sql

def constants(file):
    return dict(re.findall(r'pub const (\w+):\s*&str\s*=\s*"([^"]+)";',(ROOT/'src'/file).read_text()))
SQL=constants('company_onboarding_http.rs')
AUTH=constants('native_business_release.rs')
LOGIN=constants('login.rs')
def hashed(v):return hashlib.sha256(v.encode()).hexdigest()
def source_migration(name):return (ROOT/'migrations'/name).read_text()
def native_plan(name):return planning_sql(name).replace('kb_access','kb_native_access').replace('kb_actor','kb_native_actor')

class NativeBusiness(unittest.TestCase):
    def setUp(self):
        db=self.db=sqlite3.connect(':memory:')
        self.addCleanup(db.close)
        db.execute("PRAGMA foreign_keys=ON")
        fixture_data(db)
        for n,pid in enumerate((123456,654321)):
            email=f'user{n}@example.invalid'
            db.execute('INSERT INTO iumrah_client_account_emails VALUES(?,?,?,?,?)',(pid,email,email,PAST,PAST))
            db.execute('INSERT INTO iumrah_accounts(pilgrim_id,password_salt,password_hash,password_iterations,activated_at,password_updated_at) VALUES(?,?,?,?,?,?)',(pid,V['salt'],V['passwordDigest'],V['iterations'],PAST,PAST))
        db.execute("UPDATE iumrah_client_devices SET is_primary=0 WHERE pilgrim_id=123456")
        self.install2=INSTALL+'-other'
        db.execute('INSERT INTO iumrah_client_devices(id,pilgrim_id,installation_id,secret_hash,created_at,first_seen_at,last_seen_at,is_primary) VALUES(?,?,?,?,?,?,?,0)',('dev2',654321,self.install2,hashed(DEVICE_SECRET),PAST,PAST,PAST))
        db.execute("INSERT INTO iumrah_client_session_bindings(session_id,token_hash,pilgrim_id,device_id,created_at,last_seen_at) VALUES(?,?,?,?,?,?)",('binding2',OTHER_HASH,654321,'dev2',PAST,PAST))
        for name in ['business02.sql','business09.sql','business10.sql','business10.sql']:
            db.executescript(source_migration(name))
        self.a=(HASH,INSTALL+':'+hashed(DEVICE_SECRET))
        self.b=(OTHER_HASH,self.install2+':'+hashed(DEVICE_SECRET))
        db.execute(SQL['PERSON'],(*self.a,'owner'))
        db.execute(SQL['PERSON'],(*self.b,'staff'))
    def runq(self,key,args=(),user=None):
        return self.db.execute(SQL[key],(*(user or self.a),*args)).fetchall()
    def create(self):
        return self.runq('CREATE',('agency','request-uuid','same-hash','Agency','agency'))
    def profile(self,ver=0,legal='Agency LLC'):
        return self.runq('SAVE',('agency',json.dumps({'name':'Agency','country':'UZ','legalName':legal,'slug':'agency'}),str(ver)))
    def invite(self,role='operator'):
        return self.runq('INVITE',('agency','invite','user1@example.invalid',hashed('token'),role))
    def plan(self,user=None,rev=0,plan_id='product'):
        return self.db.execute(native_plan('UPSERT'),(*(user or self.a),'agency','product',plan_id,str(rev),json.dumps({'id':plan_id,'revision':rev+1}),"","","0")).fetchone()
    def test_live_organization_lookup_distinguishes_realm_and_session(self):
        source=(ROOT/'src/company_onboarding_http.rs').read_text()
        template=re.search(r'let lookup=format!\("([^"]+)"\);',source).group(1)
        lookup=template.format(realm=AUTH['BUSINESS_REALM'],IDENTITY=SQL['IDENTITY'])
        with self.assertRaises(sqlite3.OperationalError):
            self.db.execute(lookup,self.a)
        self.db.execute("CREATE TABLE kb_identity_realm(realm TEXT PRIMARY KEY)")
        self.db.execute("INSERT INTO kb_identity_realm VALUES('other')")
        self.assertIsNone(self.db.execute(lookup,self.a).fetchone())
        self.db.execute("INSERT INTO kb_identity_realm VALUES('business-v1')")
        self.assertEqual(self.db.execute(lookup,self.a).fetchall(),self.runq('ACTOR'))
        self.assertEqual(self.db.execute(lookup,(self.a[0],self.b[1])).fetchone(),(None,None))
        self.db.execute("DELETE FROM kb_people WHERE uid='owner'")
        uid,deadline=self.db.execute(lookup,self.a).fetchone()
        self.assertIsNone(uid)
        self.assertIsNotNone(deadline)

    def test_access_bootstrap_and_resume_match_current_actor(self):
        self.db.execute("DELETE FROM kb_people WHERE uid='staff'")
        pending=self.runq('IDENTITY',user=self.b)[0]
        self.assertIsNone(pending[0])
        self.assertEqual(self.runq('ACTOR',user=self.b),[])
        self.runq('PERSON',('rejoined',),self.b)
        self.runq('PERSON',('concurrent',),self.b)
        resumed=self.runq('IDENTITY',user=self.b)
        self.assertEqual(resumed,[('rejoined',pending[1])])
        self.assertEqual(resumed,self.runq('ACTOR',user=self.b))
        self.assertEqual(self.runq('IDENTITY',user=(self.b[0],self.a[1])),[])
        self.db.execute("UPDATE iumrah_accounts SET locked_until=? WHERE pilgrim_id=654321",(FUTURE,))
        self.assertEqual(self.runq('IDENTITY',user=self.b),[])
        self.assertEqual(self.db.execute(AUTH['PERSONAL_PREFLIGHT'],self.b).fetchone(),(1,))
        self.assertEqual(self.runq('IDENTITY'),self.runq('ACTOR'))
        self.db.execute("UPDATE iumrah_accounts SET locked_until=NULL WHERE pilgrim_id=654321")
        self.assertEqual(self.runq('IDENTITY',user=self.b),resumed)
        self.db.execute("UPDATE iumrah_account_sessions SET revoked_at=? WHERE token_hash=?",(PAST,self.b[0]))
        self.assertEqual(self.runq('IDENTITY',user=self.b),[])
        self.assertIsNone(self.db.execute(AUTH['PERSONAL_PREFLIGHT'],self.b).fetchone())

    def test_passwordless_stable_person_and_secondary_device(self):
        self.assertEqual(self.runq('ACTOR')[0][0],'owner')
        self.runq('PERSON',('new-id',))
        self.assertEqual(self.runq('ACTOR')[0][0],'owner')
        self.assertEqual(self.db.execute('SELECT count(*) FROM kb_elevation').fetchone()[0],0)
        self.assertEqual(self.db.execute('SELECT is_primary FROM iumrah_client_devices WHERE pilgrim_id=123456').fetchone()[0],0)
    def test_create_retry_only_exact_request(self):
        row=self.create()[0]
        self.assertEqual(row[0:3],('agency','Agency','agency'))
        self.assertEqual(self.runq('CREATE',('new-id','request-uuid','same-hash','Agency','agency'))[0],row)
        self.assertEqual(self.runq('CREATE',('new-id','request-uuid','changed','Different','different')),[])
        self.assertEqual(self.runq('CREATE',('new-id','new-key','duplicate','Different','agency'),self.b),[])
        self.assertEqual(self.runq('LIST')[0][-2:],('unverified','owner'))
        self.assertEqual(self.runq('LIST',user=self.b),[])
    def test_invitation_bound_to_verified_email_and_retry(self):
        self.create();self.assertEqual(len(self.invite()),1)
        self.assertEqual(self.runq('ACCEPT',(hashed('token'),)),[])
        self.assertEqual(self.runq('ACCEPT',(hashed('token'),),self.b)[0][1:3],('agency','operator'))
        self.assertEqual(self.runq('ACCEPT',(hashed('token'),),self.b),[])
        self.assertEqual(self.runq('ACCEPTED',(hashed('token'),),self.b)[0][1:3],('agency','operator'))
        self.assertEqual(self.runq('LIST',user=self.b)[0][-1],'operator')
        self.assertEqual(self.runq('TEAM',('agency',),self.b),[])
        self.assertEqual(self.runq('INVITE',('agency','malicious','user0@example.invalid','digest','admin'),self.b),[])
        self.assertEqual(self.runq('CHANGE',('agency','invite','2','viewer'))[0][1],'viewer')
        self.assertIsNone(self.plan(user=self.b))
        self.assertEqual(self.runq('REVOKE',('agency','invite','3'))[0][1],4)
        self.assertEqual(self.runq('LIST',user=self.b),[])
        self.assertEqual(self.runq('ACCEPTED',(hashed('token'),),self.b),[])
    def test_invite_expiry_and_foreign_device(self):
        self.create();self.invite()
        self.db.execute('UPDATE kb_invitation SET expiry=0')
        self.assertEqual(self.runq('ACCEPT',(hashed('token'),),self.b),[])
        self.assertEqual(len(self.invite('admin')),1)
        self.assertEqual(self.runq('ACCEPT',(hashed('token'),),(self.b[0],self.a[1])),[])
    def test_all_verification_states_can_plan(self):
        self.create();self.profile();self.assertEqual(self.plan(),(1,))
        for rev,state in enumerate(('unverified','under_review','verified','rejected'),1):
            self.db.execute('INSERT INTO kb_company_verification(org,status) VALUES(?,?) ON CONFLICT(org) DO UPDATE SET status=excluded.status',('agency',state))
            self.assertEqual(self.runq('LIST')[0][-2],state)
            self.assertEqual(self.plan(rev=rev),(rev+1,))
            self.assertEqual(len(self.runq('DRAFT',('agency',))),1)
        self.db.execute("UPDATE kb_org SET legal='suspended' WHERE id='agency'")
        self.assertIsNone(self.plan(rev=5))
        self.assertEqual(self.runq('LIST'),[])
    def test_profile_and_review_reset_atomically(self):
        self.create();self.profile()
        self.db.execute("INSERT INTO kb_company_verification(org,status) VALUES('agency','verified')")
        self.assertEqual(self.profile(1),[(2,)])
        self.assertEqual(self.runq('LIST')[0][-2],'verified')
        self.assertEqual(self.profile(2,'Different LLC'),[(3,)])
        self.assertEqual(self.runq('LIST')[0][-2],'unverified')
        self.db.execute("UPDATE kb_company_verification SET status='under_review'")
        self.assertEqual(self.runq('EDIT',('agency','Different','different','1'))[0][-1],2)
        self.assertEqual(self.runq('LIST')[0][-2],'unverified')
        self.assertEqual(self.profile(0),[])
    def test_session_revocation_expiry_verification_lock_and_device(self):
        self.create()
        for q in ("UPDATE iumrah_account_sessions SET expires_at='2000-01-01' WHERE pilgrim_id=123456",
                  "UPDATE iumrah_account_sessions SET revoked_at='now' WHERE pilgrim_id=123456",
                  "UPDATE iumrah_client_devices SET revoked_at='now' WHERE pilgrim_id=123456",
                  "UPDATE iumrah_client_devices SET secret_hash='rotated' WHERE pilgrim_id=123456",
                  "UPDATE iumrah_accounts SET locked_until='2099-01-01' WHERE pilgrim_id=123456",
                  "DELETE FROM iumrah_client_account_emails WHERE pilgrim_id=123456"):
            with self.subTest(q=q):
                self.db.execute('SAVEPOINT trial');self.db.execute(q)
                self.assertEqual(self.runq('LIST'),[])
                self.assertEqual(self.runq('EDIT',('agency','Hacker','hack','1')),[])
                self.assertIsNone(self.plan())
                self.db.execute('ROLLBACK TO trial');self.db.execute('RELEASE trial')
        self.assertEqual(self.runq('ACTOR',user=(HASH,self.b[1])),[])
    def test_logout_checks_device_and_invalidates_company(self):
        self.create()
        self.assertEqual(self.db.execute(AUTH['LOGOUT'],(HASH,self.b[1])).fetchall(),[])
        self.assertEqual(self.db.execute(AUTH['LOGOUT'],self.a).fetchall(),[(123456,)])
        self.assertEqual(self.runq('LIST'),[])
        self.assertIsNone(self.plan())
    def test_cross_company_plan_and_revision(self):
        self.create()
        self.assertEqual(self.plan(),(1,))
        self.assertIsNone(self.plan(rev=0))
        self.assertIsNone(self.plan(user=self.b,plan_id='attack'))
        self.assertEqual(self.db.execute(native_plan('LIST'),(*self.b,'agency')).fetchall(),[])
    def test_login_email_rotation_atomic_gate(self):
        args=('newsession',PAST,FUTURE,123456,V['passwordDigest'],V['salt'],V['iterations'],INSTALL,hashed(DEVICE_SECRET),'user0@example.invalid')
        self.db.execute("UPDATE iumrah_client_account_emails SET email_normalized='rotated@example.invalid' WHERE pilgrim_id=123456")
        self.db.execute(LOGIN['NATIVE_EMAIL_ISSUE'],args)
        self.assertFalse(self.db.execute("SELECT 1 FROM iumrah_account_sessions WHERE token_hash='newsession'").fetchone())
        self.db.execute(LOGIN['NATIVE_EMAIL_ISSUE'],args[:-1]+('rotated@example.invalid',))
        self.assertTrue(self.db.execute("SELECT 1 FROM iumrah_account_sessions WHERE token_hash='newsession'").fetchone())
    def test_rate_bucket_and_cleanup(self):
        for i in range(15):
            self.assertEqual(self.db.execute(AUTH['RATE'],('key',)).fetchone()[0],i+1)
        self.assertEqual(self.db.execute(AUTH['RATE'],('key',)).fetchone()[0],16)
        self.db.execute("UPDATE kb_native_auth_rate SET window_s=unixepoch()-901 WHERE key='key'")
        self.assertEqual(self.db.execute(AUTH['RATE'],('key',)).fetchone()[0],1)
        self.db.execute("UPDATE kb_native_auth_rate SET window_s=unixepoch()-1900")
        self.db.execute(AUTH['RATE_CLEAN'])
        self.assertEqual(self.db.execute('SELECT count(*) FROM kb_native_auth_rate').fetchone()[0],0)
    def test_fresh_schema_deleted_identity_does_not_transfer_company(self):
        self.create()
        for table in ('iumrah_client_session_bindings','iumrah_client_devices','iumrah_account_sessions','iumrah_client_account_emails','iumrah_accounts'):
            self.db.execute(f'DELETE FROM {table} WHERE pilgrim_id=123456')
        self.db.execute('DELETE FROM pilgrims WHERE id=123456')
        self.assertIsNone(self.db.execute("SELECT pid FROM kb_people WHERE uid='owner'").fetchone()[0])
        self.assertEqual(self.db.execute('SELECT owner FROM kb_org').fetchone()[0],'owner')
        self.assertEqual(self.runq('LIST'),[])
    def test_workspace_atomic_creation_and_one_company(self):
        brand={"name":"Agency","slug":"agency","country":"UZ","currency":"UZS","email":"business@example.invalid","phone":"+998901234567","workspace":{"city":"Tashkent","accent":"#125633","logo":"sample"}}
        body=json.dumps(brand)
        with self.db:
            self.assertEqual(len(self.create()),1)
            self.assertEqual(self.runq('INIT_WORKSPACE',('request-uuid','same-hash','agency',body)),[])
            self.assertEqual(self.runq('WORKSPACE_RECEIPT',('request-uuid','same-hash'))[0][0],'agency')
        self.assertEqual(self.runq('LIST')[0][-3:],(1,'unverified','owner'))
        self.assertEqual(self.runq('CREATE',('another','new-request','new-hash','Another','another')),[])
        self.assertEqual(self.runq('INIT_WORKSPACE',('request-uuid','different-hash','agency',body)),[])
        self.assertEqual(self.runq('WORKSPACE_RECEIPT',('request-uuid','different-hash')),[])
        self.assertEqual(self.db.execute(SQL['DOMAIN_AVAILABLE'],('agency',)).fetchone(),(0,))
        self.assertEqual(self.db.execute(SQL['DOMAIN_AVAILABLE'],('newagency',)).fetchone(),(1,))
        self.assertEqual(self.runq('EDIT',('agency','Agency','another','1')),[])
        self.assertEqual(self.runq('WORKSPACE',('agency',),self.b),[])
        self.assertEqual(json.loads(self.runq('WORKSPACE',('agency',))[0][1])['accent'],'#125633')
        self.assertEqual(len(self.create()),1)
        self.assertEqual(self.runq('INIT_WORKSPACE',('request-uuid','same-hash','agency',body)),[])
        self.assertEqual(self.runq('WORKSPACE',('agency',))[0][0],1)

    def test_code_invitation_single_use_role_and_brand_access(self):
        self.create()
        self.assertEqual(len(self.runq('INVITE_CODE',('agency','codeid','codehash','operator'))),1)
        self.assertEqual(self.runq('ACCEPT',('codehash',)),[])
        self.assertEqual(self.runq('INVITE_CODE',('agency','forbidden','bad','admin'),self.b),[])
        self.assertEqual(self.runq('ACCEPT',('codehash',),self.b)[0][1:3],('agency','operator'))
        self.assertEqual(self.runq('ACCEPT',('codehash',),self.b),[])
        self.assertEqual(self.runq('ACCEPTED',('codehash',),self.b)[0][1:3],('agency','operator'))
        self.assertEqual(self.runq('CREATE',('new','key','hash','Other','other'),self.b),[])
        self.assertEqual(self.runq('INVITE_CODE',('agency','code2','codehash2','viewer'))[0][0],'code2')
        self.assertEqual(self.runq('ACCEPT',('codehash2',),self.b),[])
        self.assertEqual(self.runq('REVOKE',('agency','codeid','2'))[0][1],3)
        self.assertEqual(self.runq('ACCEPTED',('codehash',),self.b),[])
        self.db.execute("UPDATE kb_invitation SET expiry=0 WHERE id='code2'")
        self.assertEqual(self.runq('ACCEPT',('codehash2',),self.b),[])

    def test_brand_version_preserves_legal_and_role_boundaries(self):
        self.create()
        self.profile()
        self.db.execute("INSERT INTO kb_company_verification(org,status) VALUES('agency','verified')")
        brand={"name":"","slug":"","country":"UZ","currency":"UZS","email":"agency@example.invalid","phone":"+998901234567","workspace":{"city":"Tashkent","accent":"#FFFFFF","logo":"sample"}}
        body=json.dumps(brand)
        self.assertEqual(self.runq('SAVE_WORKSPACE',('agency',body,'1','agency')),[(2,)])
        self.assertEqual(self.runq('LIST')[0][-2],'verified')
        self.assertEqual(json.loads(self.runq('DRAFT',('agency',))[0][1])['legalName'],'Agency LLC')
        self.assertEqual(self.runq('SAVE_WORKSPACE',('agency',body,'1','agency')),[])
        self.assertEqual(self.runq('SAVE_WORKSPACE',('agency',body,'2','wrong-slug')),[])
        self.assertEqual(self.profile(2),[(3,)])
        self.assertEqual(json.loads(self.runq('DRAFT',('agency',))[0][1])['workspace']['accent'],'#FFFFFF')
        self.runq('INVITE_CODE',('agency','invite','digest','viewer'))
        self.runq('ACCEPT',('digest',),self.b)
        self.assertEqual(json.loads(self.runq('WORKSPACE',('agency',),self.b)[0][1])['email'],'')
        self.assertEqual(self.runq('SAVE_WORKSPACE',('agency',body,'3','agency'),self.b),[])
        self.assertEqual(self.runq('DRAFT',('agency',),self.b),[])

    def test_badge_and_native_gate_are_not_public_mutations(self):
        router=(ROOT/'src/company_onboarding_http.rs').read_text()
        self.assertIn('exact(&body,&["name","slug","requestID","workspace","domainRoot","creatorRole"])',router)
        self.assertIn('exact(&body,&["name","slug","version"])',router)
        self.assertIn('COMMERCIAL_MODULE_UNAVAILABLE',router)
        self.assertEqual(router.count('UPDATE kb_company_verification'),1)
        self.assertIn("UPDATE kb_company_verification SET status='unverified'",SQL['OWNER_CLEAR_REVIEW'])
        self.assertIn("i.digest=?3",SQL['OWNER_CLEAR_REVIEW'])
        self.assertIn("i.member=a.uid",SQL['OWNER_CLEAR_REVIEW'])
        self.assertIn('PRODUCTION_READY: bool = false',(ROOT/'src/lib.rs').read_text())
    def test_schema_backup_restores_members_and_review(self):
        self.create();self.invite()
        self.runq('ACCEPT',(hashed('token'),),self.b)
        self.db.execute("INSERT INTO kb_company_verification(org,status) VALUES('agency','verified')")
        self.db.commit()
        with sqlite3.connect(':memory:') as backup:
            self.db.backup(backup)
            backup.executescript(source_migration('business10.sql'))
            self.assertEqual(backup.execute(SQL['LIST'],self.a).fetchone()[-2:],
                             ('verified','owner'))
            self.assertEqual(backup.execute(SQL['LIST'],self.b).fetchone()[-2:],
                             ('verified','operator'))

if __name__=="__main__":unittest.main()
