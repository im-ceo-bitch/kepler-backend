"""Exercise the exact released SQL and additive schema on SQLite, with two devices."""
import json,re,unittest,sqlite3,hashlib,time
from pathlib import Path
import test_native_business_onboarding as base
from test_identity_sql import PAST,FUTURE
ROOT=Path(__file__).resolve().parents[1]
SOURCE=(ROOT/'src/active_sale_http.rs').read_text()
PAY=(ROOT/'src/active_sale_pay.rs').read_text()
def const(source,key):
    return re.search(r'const '+key+r':&str="([^"]+)";',source).group(1)
def scope_sql(prefix):
    return re.search(r'format!\("('+re.escape(prefix)+r'[^"]+)"\)',SOURCE).group(1).replace('{OWN}',const(SOURCE,'OWN'))
def install_balance(db):
    # Preserve the pre-inventory schema in this fixture. All statements up
    # to the balance view are additive and independent of later trip tables.
    ddl=(ROOT/'migrations/business20_collection.sql').read_text()
    db.executescript(ddl.split('-- Cases and statement postings',1)[0])

class ActiveSaleSQL(base.NativeBusiness):
    def setUp(self):
        super().setUp()
        self.create(); self.invite()
        self.runq('ACCEPT',(base.hashed('token'),),self.b)
        ddl=(ROOT/'migrations/business11_active_sale.sql').read_text()
        self.db.executescript(ddl); self.db.executescript(ddl)
        ddl=(ROOT/"migrations/business12_connect.sql").read_text()
        self.db.executescript(ddl); self.db.executescript(ddl)
        self.db.executescript((ROOT/"migrations/business13_finance.sql").read_text())
        self.db.executescript((ROOT/"migrations/business14_departure_operations.sql").read_text())
        self.db.executescript((ROOT/"migrations/business26_team_permissions.sql").read_text())
        install_balance(self.db)
        self.db.execute("INSERT INTO kb_planning(org,kind,id,revision,payload,changed) VALUES('agency','departure','GROUP',1,'{}',unixepoch())")
        self.db.execute("INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at) VALUES('third',123456,?,?,?)",(PAST,FUTURE,PAST))
        self.db.execute("INSERT INTO iumrah_client_devices(id,pilgrim_id,installation_id,secret_hash,created_at,first_seen_at,last_seen_at,is_primary) VALUES('device3',123456,'install3','secret3',?,?,?,0)",(PAST,PAST,PAST))
        self.db.execute("INSERT INTO iumrah_client_session_bindings(session_id,token_hash,pilgrim_id,device_id,created_at,last_seen_at) VALUES('sess3','third',123456,'device3',?,?)",(PAST,PAST))
        self.c=('third','install3:secret3')
    # parent tests use their own bootstrap; run these only with the Active Sale fixture.
    def new(self,id,user=None,party=2,cap=3):
        day=int((time.time()+10800)//86400)
        self.db.execute(const(SOURCE,'CREATE'),(*(user or self.a),'agency',id,'GROUP','1','product','Comfort','Comfort',str(day+20),str(day+10),str(party),'10000',str(cap)))
    def traveler(self,id,rev,slot,user=None):
        return self.db.execute(const(SOURCE,'TRAVELER'),(*(user or self.a),'agency',id,str(rev),str(slot),'v1:synthetic-fields','v1:synthetic-document')).fetchall()
    def get(self,id,user=None):
        return self.db.execute(scope_sql('SELECT s.*,f.paid AS cash_paid'),(*(user or self.a),'agency',id)).fetchall()
    def reserve(self,id,rev,user=None):
        return self.db.execute(const(SOURCE,'RESERVE'),(*(user or self.a),'agency',id,str(rev))).fetchall()
    def contact(self,id,rev,user=None):
        return self.db.execute(scope_sql('UPDATE kb_active_sale AS s SET contact='),(*(user or self.a),'agency',id,str(rev),'v1:test-contact')).fetchall()
    def test_active_sale_status_read_is_private_and_role_scoped(self):
        def status(user,org='agency',sale='sale-a'):
            cursor=self.db.execute(const(SOURCE,'STATUS'),(*user,org,sale))
            return [dict(zip([col[0] for col in cursor.description],row)) for row in cursor]
        self.new('sale-a')
        self.contact('sale-a',1)
        row=status(self.a)[0]
        self.assertEqual(row,status(self.c)[0])
        self.assertEqual((row['id'],row['revision'],row['has_contact']),('sale-a',2,1))
        self.assertNotIn('contact',row)
        self.assertNotIn('v1:test-contact',row.values())
        self.assertEqual(status(self.b),status(self.b,sale='absent'))
        self.assertIsNone(status(self.b)[0]['id'])
        self.assertEqual(status(self.a,org='other'),[])
        self.assertEqual(status((self.c[0],self.a[1])),[])
        self.new('sale-b',user=self.b,party=1)
        self.assertEqual(status(self.b,sale='sale-b')[0]['id'],'sale-b')
        self.runq('CHANGE',('agency','invite','2','viewer'))
        self.assertEqual(status(self.b,sale='sale-b'),[])
        self.db.execute("UPDATE iumrah_client_devices SET revoked_at='now' WHERE id='device3'")
        self.assertEqual(status(self.c),[])
        self.assertEqual(status(self.a),[row])

    def test_active_sale_device_scope_and_optimistic_revision(self):
        self.new('sale-a')
        self.assertEqual(self.get('sale-a'),self.get('sale-a',self.c))
        self.assertEqual(self.get('sale-a',self.b),[])
        self.assertEqual(self.get('sale-a',(self.c[0],self.a[1])),[])
        self.assertEqual(self.contact('sale-a',1,self.b),[])
        self.assertEqual(self.contact('sale-a',1,self.c),[('sale-a',)])
        self.assertEqual(self.traveler('sale-a',1,1),[])
        self.assertEqual(self.traveler('sale-a',2,1),[(1,)])
        self.assertEqual(self.traveler('sale-a',3,2,self.c),[(2,)])
        self.assertEqual(self.db.execute("SELECT revision FROM kb_active_sale WHERE id='sale-a'").fetchone(),(4,))
        self.db.execute("UPDATE iumrah_client_devices SET revoked_at='now' WHERE id='device3'")
        self.assertEqual(self.get('sale-a',self.c),[])
        self.assertEqual(self.traveler('sale-a',4,1,self.c),[])
        self.assertEqual(self.traveler('sale-a',4,1,self.a),[(1,)])
    def test_active_sale_capacity_and_payment_pin(self):
        for i,u in [('sale-a',self.a),('sale-b',self.b)]:
            self.new(i,u)
            self.assertEqual(self.reserve(i,1,u),[])
            self.contact(i,1,u);self.traveler(i,2,1,u);self.traveler(i,3,2,u)
        self.assertEqual(self.reserve('sale-a',4),[('sale-a',)])
        self.assertEqual(self.reserve('sale-b',4,self.b),[])
        self.assertEqual(self.traveler('sale-a',5,1),[])
        sql=const(PAY,'PIN')
        self.db.execute(sql,(*self.b,'agency','sale-a','tenant','10','bad'))
        self.assertEqual(self.db.execute('SELECT count(*) FROM kb_active_pay').fetchone(),(0,))
        self.db.execute(sql,(*self.a,'agency','sale-a','tenant','10','pinned'))
        self.db.execute(sql,(*self.c,'agency','sale-a','tenant','20','changed'))
        self.assertEqual(self.db.execute('SELECT deposit,contract FROM kb_active_pay').fetchone(),(10,'pinned'))
    def test_active_sale_group_revision_and_cancel_scrubs(self):
        self.new('sale-a'); self.new('sale-a'); self.assertEqual(self.db.execute('SELECT count(*) FROM kb_active_sale').fetchone(),(1,))
        self.contact('sale-a',1);self.traveler('sale-a',2,1);self.traveler('sale-a',3,2)
        self.db.execute("UPDATE kb_planning SET revision=2 WHERE id='GROUP'")
        self.assertEqual(self.reserve('sale-a',4),[])
        sql=scope_sql("UPDATE kb_active_sale AS s SET state='cancelled'")
        self.assertEqual(self.db.execute(sql,(*self.b,'agency','sale-a','4')).fetchall(),[])
        self.assertEqual(self.db.execute(sql,(*self.c,'agency','sale-a','4')).fetchall(),[('sale-a',)])
        self.assertEqual(self.db.execute('SELECT state,contact FROM kb_active_sale').fetchone(),('cancelled',None))
        self.assertEqual(self.db.execute('SELECT count(*) FROM kb_active_traveler').fetchone(),(0,))
    def test_pdf_version_transaction_scope_and_cancel(self):
        self.new('sale-a'); self.contact('sale-a',1)
        sql=re.search(r'format!\("(INSERT INTO kb_active_pdf[^"]+)"\)',SOURCE).group(1).replace('{OWN}',const(SOURCE,'OWN'))
        guarded=const(SOURCE,'TRAVELER').replace(' ON CONFLICT(org,sale,slot)', ' AND EXISTS(SELECT 1 FROM kb_active_pdf p WHERE p.org=s.org AND p.sale=s.id AND p.slot=CAST(?6 AS INTEGER) AND p.version=s.revision+1) ON CONFLICT(org,sale,slot)')
        def save(user, rev):
            args=(*user,'agency','sale-a',str(rev),'1')
            with self.db:
                a=self.db.execute(sql,(*args,'2','1000','digest','v2:cipher')).fetchall()
                b=self.db.execute(guarded,(*args,'v1:fields','')).fetchall()
            return a,b
        self.assertEqual(save(self.b,2),([],[]))
        self.assertEqual(save(self.a,2),([(3,)],[(1,)]))
        self.assertEqual(save(self.c,2),([],[]))
        self.assertEqual(save(self.c,3),([(4,)],[(1,)]))
        self.assertEqual(self.db.execute('SELECT version FROM kb_active_pdf ORDER BY version').fetchall(),[(3,),(4,)])
        self.db.execute(scope_sql("UPDATE kb_active_sale AS s SET state='cancelled'"),(*self.a,'agency','sale-a','4'))
        self.assertEqual(self.db.execute('SELECT count(*) FROM kb_active_pdf').fetchone(),(0,))
    def test_connect_atomic_issue_one_invite_and_provider_claim(self):
        src=(ROOT/'src/active_sale_connect.rs').read_text()
        self.new('sale-a');self.contact('sale-a',1);self.traveler('sale-a',2,1);self.traveler('sale-a',3,2)
        self.reserve('sale-a',4)
        def issue(user, invite):
            args=(*user,'agency','sale-a',invite)
            with self.db:
                self.db.execute(const(src,'ISSUE'),(*args,'hash-'+invite,'v1:cipher'))
                for channel in ['sms','email']:
                    self.db.execute(const(src,'ENQUEUE'),(*args,channel,invite+'-'+channel))
        issue(self.b,'denied')
        issue(self.a,'invite1')
        issue(self.c,'invite2')
        self.assertEqual(self.db.execute('SELECT id FROM kb_connect_invite').fetchall(),[('invite1',)])
        self.assertEqual(self.db.execute('SELECT channel FROM kb_connect_delivery ORDER BY channel').fetchall(),[('email',),('sms',)])
        def claim(user, channel): return self.db.execute(const(src,'CLAIM'),(*user,'agency','sale-a','invite1',channel)).fetchall()
        self.assertEqual(claim(self.b,'sms'),[])
        self.assertEqual(claim(self.c,'sms'),[('invite1-sms',)])
        self.assertEqual(claim(self.a,'sms'),[])
        self.db.execute(const(src,'COMPLETE'),('agency','sale-a','invite1','invite1-sms','accepted','123'))
        self.assertEqual(claim(self.a,'sms'),[])
        self.db.execute("UPDATE kb_connect_invite SET revoked=unixepoch()")
        self.assertEqual(claim(self.a,'email'),[])
        issue(self.a,'invite3')
        self.assertEqual(self.db.execute('SELECT count(*) FROM kb_connect_invite').fetchone(),(2,))
    def test_connect_expiry_claim_and_scope(self):
        src=(ROOT/'src/active_sale_connect.rs').read_text()
        self.new('sale-a');self.contact('sale-a',1);self.traveler('sale-a',2,1);self.traveler('sale-a',3,2)
        self.reserve('sale-a',4)
        a=(*self.a,'agency','sale-a','one')
        self.db.execute(const(src,'ISSUE'),(*a,'hash1','cipher'))
        self.db.execute(const(src,'ENQUEUE'),(*a,'sms','attempt'))
        self.db.execute("UPDATE kb_connect_invite SET expires=unixepoch()-1")
        self.assertEqual(self.db.execute(const(src,'CLAIM'),(*a,'sms')).fetchall(),[])
        self.db.execute("UPDATE kb_connect_invite SET expires=unixepoch()+3600,claimed=unixepoch()")
        self.db.execute(const(src,'ISSUE'),(*self.c,'agency','sale-a','two','hash2','cipher'))
        self.assertEqual(self.db.execute('SELECT count(*) FROM kb_connect_invite').fetchone(),(1,))
        self.assertEqual(self.db.execute(const(src,'CLAIM'),(*a,'sms')).fetchall(),[])
    def test_active_sale_manifest_and_private_crypto(self):
        m=json.loads((ROOT/'migrations/business-additive-release.json').read_text())
        for migration in m['migrations']: self.assertEqual(migration['sha256'],hashlib.sha256((ROOT/'migrations'/migration['file']).read_bytes()).hexdigest())
        crypto=(ROOT/'src/active_sale_crypto.rs').read_text()
        for term in ['AES-GCM','getRandomValues','additionalData','KEPLER_ACTIVE_SALE_DOC_KEY']: self.assertIn(term,crypto)
        self.assertIn('money_movement_enabled"]==false',PAY)
        self.assertIn('/financial-review',PAY)
        self.assertNotIn('/v1/payment-intents',PAY)
# Prevent inherited fixture tests from running twice with a different setup.
for name in dir(base.NativeBusiness):
    if name.startswith('test_'): setattr(ActiveSaleSQL,name,None)
if __name__=='__main__':unittest.main()
