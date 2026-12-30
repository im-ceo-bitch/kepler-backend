"""Stage 1: exercise production SQL, transaction boundaries, role/device isolation."""
import json, sqlite3, unittest
from test_native_business_onboarding import NativeBusiness, SQL, hashed, native_plan

class Stage1(NativeBusiness):
    def setUp(self):
        super().setUp()
        from test_native_business_onboarding import source_migration
        for migration in ('business11_active_sale.sql','business12_connect.sql','business13_finance.sql'):
            self.db.executescript(source_migration(migration))
    def bootstrap(self):
        self.create()
        payload = {"name":"Agency","slug":"agency","country":"UZ","currency":"UZS","email":"","phone":"","workspace":{"city":"Tashkent","accent":"#101010","logo":""},"ownerPending":True}
        self.runq("INIT_WORKSPACE",("request-uuid","same-hash","agency",json.dumps(payload)))
        self.assertEqual(self.runq("FAST_LIST")[0][-2:],("admin",1))
        self.assertEqual(len(self.runq("PENDING_MANAGER",("agency",))),1)
        self.assertEqual(self.runq("INVITE_CODE",("agency","bad",hashed("bad"),"admin")),[])
        self.assertEqual(self.plan(),(1,))
    def test_assisted_setup_handoff_and_retry(self):
        self.bootstrap()
        digest=hashed("owner-code")
        self.assertEqual(self.runq("OWNER_OFFER",("agency","owner-invite",digest))[0][1],"owner")
        self.assertEqual(self.runq("OWNER_OFFER",("agency","duplicate",hashed("duplicate"))),[])
        self.assertEqual(self.runq("INVITATION_PREVIEW",(digest,)),[])
        self.assertEqual(self.runq("INVITATION_PREVIEW",(digest,),self.b)[0][:3],("agency","Agency","owner"))
        self.assertEqual(self.runq("ACCEPT",(digest,),self.b),[])
        self.db.execute("SAVEPOINT claim")
        self.runq("OWNER_KEEP_MANAGER",(digest,"manager-member",hashed("manager")),self.b)
        self.runq("OWNER_TRANSFER",(digest,"manager-member"),self.b)
        self.runq("OWNER_MARK_INVITE",(digest,),self.b)
        self.runq("OWNER_CLOSE_SETUP",(digest,),self.b)
        self.runq("OWNER_CLEAR_REVIEW",(digest,),self.b)
        self.runq("OWNER_ASSERT",(digest,),self.b)
        self.db.execute("RELEASE claim")
        self.assertEqual(self.runq("FAST_LIST")[0][-2:],("operator",0))
        self.assertEqual(self.runq("FAST_LIST",user=self.b)[0][-2:],("owner",0))
        self.assertEqual(self.runq("OWNER_ACCEPTED",(digest,),self.b)[0][1:3],("agency","owner"))
        self.assertEqual(self.runq("OWNER_ACCEPTED",(digest,)),[])
        self.assertEqual(self.runq("OWNER_OFFER",("agency","extra",hashed("extra"))),[])
        self.assertEqual(self.runq("INVITATION_PREVIEW",(digest,),self.b),[])
        self.assertEqual(self.plan(rev=1),(2,))
        self.assertEqual(len(self.runq("TEAM",("agency",),self.b)),1)
    def test_revocation_and_incomplete_handoff(self):
        self.bootstrap(); digest=hashed("owner-code")
        self.runq("OWNER_OFFER",("agency","owner-invite",digest))
        self.assertEqual(self.runq("OWNER_REVOKE",("agency","owner-invite","1"),self.b),[])
        self.assertEqual(len(self.runq("OWNER_REVOKE",("agency","owner-invite","1"))),1)
        self.assertEqual(self.runq("INVITATION_PREVIEW",(digest,),self.b),[])
        self.db.execute("SAVEPOINT failed")
        with self.assertRaises(sqlite3.IntegrityError): self.runq("OWNER_ASSERT",(digest,),self.b)
        self.db.execute("ROLLBACK TO failed"); self.db.execute("RELEASE failed")
        self.assertEqual(self.runq("FAST_LIST")[0][-2:],("admin",1))
        self.assertEqual(self.runq("FAST_LIST",user=self.b),[])
    def test_regular_staff_preview(self):
        self.create(); self.runq("INVITE_CODE",("agency","staff-code",hashed("staff"),"operator"))
        self.assertEqual(self.runq("INVITATION_PREVIEW",(hashed("staff"),),self.b)[0][:3],("agency","Agency","operator"))
        self.assertEqual(self.runq("ACCEPT",(hashed("staff"),),self.b)[0][1:3],("agency","operator"))

if __name__ == "__main__": unittest.main()
