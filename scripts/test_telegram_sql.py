"""Exercise the deployed Telegram schema in memory, including the queue leases."""
import re
import sqlite3
import unittest
from pathlib import Path

ROOT=Path(__file__).resolve().parents[1]
SQL={}
for module in ["bot","notices","consent"]:
    source=(ROOT/f"src/client_integrations_http/telegram/{module}.rs").read_text()
    SQL.update(dict(re.findall(r'const (\w+):\s*&str\s*=\s*"([^"]+)";',source)))
STAMP="2026-12-31T23:59:00.000Z"
WINDOW="2027-01-01T00:00:30.000Z"
LATER="2027-01-01T00:00:31.000Z"
ID="IUM-2026-AAAAAAA"
STATUS="AVAILABILITY_CHECK"


class TelegramSQL(unittest.TestCase):
    def setUp(self):
        self.db=db=sqlite3.connect(":memory:")
        self.addCleanup(db.close)
        db.executescript((ROOT/"migrations/baseline/BOOKINGS_DB.sql").read_text())
        schema=(ROOT/"migrations/local/client_telegram.sql").read_text()
        db.executescript(schema)
        db.executescript(schema)  # replay against an initialized database
        required={row[1]:"x" for row in db.execute("PRAGMA table_info(bookings)") if row[3] and row[4] is None}
        required.update(id=ID,status=STATUS,lang="ru",payload_json="{}")
        fields=','.join(required)
        marks=','.join(['?']*len(required))
        db.execute(f"INSERT INTO bookings({fields}) VALUES({marks})",tuple(required.values()))
        db.execute("INSERT INTO booking_telegram_subscriptions VALUES(?,'91','test',?,NULL)",(ID,STAMP))
        self.enqueue()

    def test_web_ticket_expiry_and_single_use(self):
        db=self.db
        db.execute(SQL["NONCES"])
        db.execute(SQL["TICKETS"])
        db.execute("INSERT INTO telegram_login_nonces VALUES('challenge',?)",(WINDOW,))
        issue=("ticket","97","web",STAMP,LATER,"challenge")
        self.assertIsNone(db.execute(SQL["ISSUE"],(*issue[:3],WINDOW,*issue[4:])).fetchone())
        self.assertEqual(db.execute(SQL["ISSUE"],issue).fetchone(),("ticket",))
        db.execute("DELETE FROM telegram_login_nonces WHERE digest='challenge'")
        self.assertIsNone(db.execute(SQL["ISSUE"],issue).fetchone())
        db.execute("UPDATE bookings SET access_token_hash='owner' WHERE id=?",(ID,))
        args=(ID,"owner",STAMP,"ticket")
        for trial in [(ID,"other",STAMP,"ticket"),(ID,"owner",LATER,"ticket"),(ID,"owner",STAMP,"missing")]:
            self.assertIsNone(db.execute(SQL["WEB_CLAIM"],trial).fetchone())
        self.assertEqual(db.execute("SELECT telegram_id FROM booking_telegram_subscriptions").fetchone(),("91",))
        self.assertEqual(db.execute(SQL["WEB_CLAIM"],args).fetchone(),("97",))
        db.execute("UPDATE telegram_booking_consents SET used_at=? WHERE ticket_hash='ticket'",(STAMP,))
        self.assertIsNone(db.execute(SQL["WEB_CLAIM"],args).fetchone())

    def enqueue(self):
        self.db.execute(SQL['STATUS_SET'],(STAMP,))

    def due(self,now=STAMP):
        return self.db.execute(SQL['PICK'],(now,'')).fetchall()

    def lease(self,now=STAMP,chat="91"):
        return self.db.execute(SQL['LOCK'],("lease:"+WINDOW+":job",ID,STATUS,STAMP,now,chat,STAMP)).fetchone()

    def test_lease_exclusion_and_recovery(self):
        self.enqueue()
        self.assertEqual(len(self.due()),1)
        self.assertEqual(self.lease(),(1,))
        self.assertIsNone(self.lease())
        self.assertFalse(self.due())
        self.assertEqual(len(self.due(LATER)),1)
        self.assertEqual(self.lease(LATER),(2,))

    def test_stale_status(self):
        self.db.execute("UPDATE bookings SET status='IN_TRIP'")
        self.assertIsNone(self.lease())
        self.assertFalse(self.due())
        self.enqueue()
        self.assertEqual([r[1] for r in self.due()],["IN_TRIP"])

    def test_delivery_cap(self):
        self.db.execute("UPDATE booking_telegram_outbox SET attempts=8")
        self.assertFalse(self.due())
        self.assertIsNone(self.lease())

    def test_rebinding(self):
        self.db.execute("UPDATE booking_telegram_subscriptions SET telegram_id='92'")
        self.assertIsNone(self.lease())
        self.assertEqual(self.lease(chat="92"),(1,))

    def test_disabled(self):
        self.db.execute("UPDATE booking_telegram_subscriptions SET disabled_at=?",(STAMP,))
        self.assertIsNone(self.lease())
        self.assertFalse(self.due())

    def test_no_pending_no_claim(self):
        self.db.execute("INSERT INTO booking_telegram_links(token_hash,booking_id,created_at,expires_at) VALUES('h',?,?,?)",(ID,STAMP,WINDOW))
        def claim(when):
            return self.db.execute(SQL['CLAIM'],(when,'claim','h',ID,'encrypted','iv')).rowcount
        self.assertEqual(claim(STAMP),0)
        self.db.execute("INSERT INTO telegram_mini_pending VALUES('h',?,'encrypted','iv','ru',?)",(ID,WINDOW))
        self.assertEqual(claim(WINDOW),0)
        self.assertEqual(claim(STAMP),1)
        self.assertEqual(claim(STAMP),0)

if __name__=="__main__":
    unittest.main()
