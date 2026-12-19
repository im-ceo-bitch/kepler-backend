"""Local offline rehearsal and transactional queue guards. No Cloudflare account."""
import hashlib,sqlite3,subprocess,tempfile,unittest,re,json
from pathlib import Path
from smoke_business03 import seed
from test_identity_sql import ROOT
SQL=dict(re.findall(r'const (\w+):\s*&str\s*=\s*"([^"]+)";',(ROOT/'src/gateway.rs').read_text()))
class Queue(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:')
        self.addCleanup(self.db.close)
        with tempfile.TemporaryDirectory() as tmp:
            path=Path(tmp)/'seed.sql'
            seed(path)
            self.db.executescript(path.read_text())
        self.db.executescript((ROOT/'migrations/business05.sql').read_text()*2)
        self.q=self.db.execute
        self.q("INSERT INTO kb_gateway VALUES('test','pending','tenant','uuid','sandbox','q1',12345,'USD',4102444800)")
        for kind in ['flights','payments']:
            self.q("INSERT INTO kb_job(id,org,booking,service,provider,command) VALUES(?,'test','pending',?,?,'{}')",(kind,kind,kind))
    def claim(self,p):
        return self.q(SQL['CLAIM'],(p,'lease')).fetchone()
    def test_pin_and_lease(self):
        self.assertFalse(self.claim('other'))
        self.assertTrue(self.claim('flights'))
        self.assertFalse(self.claim('flights'))
        self.q("UPDATE kb_job SET lease_until=0 WHERE service='flights'")
        self.assertEqual(self.claim('flights')[1],2)
    def test_stop_at_four(self):
        self.q("UPDATE kb_job SET attempt=4 WHERE service='flights'")
        self.assertFalse(self.claim('flights'))
    def test_no_money_retry(self):
        self.assertFalse(self.claim('payments'))
        self.q("UPDATE kb_job SET state='ok',valid_until=4102444800 WHERE service='flights'")
        self.assertTrue(self.claim('payments'))
        self.q("UPDATE kb_job SET lease_until=0")
        self.assertFalse(self.claim('payments'))
    def test_expiry(self):
        self.q("UPDATE kb_job SET state='ok',valid_until=1 WHERE service='flights'")
        self.assertFalse(self.claim('payments'))
    def test_cancel(self):
        self.q("UPDATE kb_ops SET data=json_set(data,'$.bookings.pending.status','cancelled')")
        self.assertFalse(self.claim('flights'))
    def test_suspended(self):
        self.q("UPDATE kb_org SET legal='suspended'")
        self.assertFalse(self.claim('flights'))
    def test_sandbox_only(self):
        with self.assertRaises(sqlite3.IntegrityError):
            self.q("UPDATE kb_gateway SET environment='production'")
if __name__=='__main__':unittest.main()
