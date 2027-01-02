"""Exercise the pilot source generator and exact D1 statements offline."""
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import sqlite3
import tempfile
import unittest
import build
import demo

HERE = Path(__file__).resolve().parent


class PrivatePilot(unittest.TestCase):
    def setUp(self):
        workspace = tempfile.TemporaryDirectory()
        self.addCleanup(workspace.cleanup)
        self.base = Path(workspace.name)
        self.output = self.base / 'private'
        demo.generate(self.output, datetime.now(timezone.utc))
        self.dbs = {}
        for dbname in build.EXTRA:
            db = sqlite3.connect(':memory:')
            self.addCleanup(db.close)
            db.row_factory = sqlite3.Row
            db.execute('PRAGMA foreign_keys=ON')
            db.executescript(build.schema(dbname))
            if dbname == 'HOTELS':
                db.executescript((HERE / 'catalog-demo.sql').read_text())
            db.executescript((self.output / f'demo-{dbname}.sql').read_text())
            self.assertEqual(db.execute('PRAGMA foreign_key_check').fetchall(), [])
            self.dbs[dbname] = db

    def test_isolation_of_stage_and_packaging(self):
        base = build.ROOT / 'src/lib.rs'
        original = base.read_bytes()
        src = self.base / 'source'
        build.stage(src)
        self.assertEqual(base.read_bytes(), original)
        self.assertNotIn('#[event(', (src / 'src/lib.rs').read_text())
        edge = (src / 'src/edge.rs').read_text()
        self.assertEqual(edge.count('#[event(fetch)]'), 1)
        for marker in ('scheduled', 'sync_booking_trip', 'refresh_trip_lifecycle',
                       'request_detail(', 'Fetch::', '.run()', 'booking_checkout_http::dispatch'):
            self.assertNotIn(marker, edge)
        self.assertIn('booking::TOMBSTONE', edge)
        code = (src / 'src/client_booking_http.rs').read_text()
        for marker in ('quote::attach(', 'booking_identity::sync_booking_trip(',
                       'booking_quote::verify_booking(', 'ios_booking_claims', 'seal::unseal(',
                       'bookings.prepare(INSERT)', 'bookings.prepare(INITIAL_EVENT)'):
            self.assertIn(marker, code)
        for marker in ('guest_contact_http::subscribe(', 'registration', 'notification_sound::',
                       'pushDeviceToken', 'booking_creation_delivery_v1', 'Fetch::'):
            self.assertNotIn(marker, code)
        self.assertIn('guest_contact_http::subscribe(', (build.ROOT / 'src/client_booking_http.rs').read_text())
        self.assertEqual((src / 'src/pilot_checkout.rs').read_bytes(), (HERE / 'pilot_checkout.rs').read_bytes())
        self.assertIn('pub(crate) const ITINERARY:', (src / 'src/booking_checkout_http.rs').read_text())
        # This test exercises packaging policy alone, never claims a Wasm build.
        (src / 'build').mkdir()
        (src / 'build/index.js').write_text("import './index_bg.wasm';")
        (src / 'build/index_bg.wasm').write_bytes(b'\0asm\1\0\0\0')
        out = self.base / 'release'
        build.package(src, out)
        config = json.loads((out / 'wrangler.json').read_text())
        self.assertEqual(config['name'], 'kepler-ai-private')
        self.assertFalse(any(config[k] for k in ['workers_dev', 'preview_urls', 'routes']))
        self.assertEqual(config['triggers']['crons'], [])
        self.assertNotIn('d1_databases', config)
        self.assertNotIn('guest.txt', (out / 'SHA256SUMS').read_text())
        for line in (out / 'SHA256SUMS').read_text().splitlines():
            checksum, filename = line.split('  ')
            self.assertEqual(hashlib.sha256((out / filename).read_bytes()).hexdigest(), checksum)
        with self.assertRaises(RuntimeError):
            build.package(src, out)

    def test_private_write_scope_and_deadline(self):
        db = self.dbs['HOTELS']
        lines = (HERE / 'pilot_checkout.rs').read_text()
        def sql(name):
            return re.search(r'const ' + name + r':\s*&str\s*=\s*"(.*?)"', lines, re.S).group(1)
        rid, owner, quote, digest = 'x'*36, 'e'*64, 'z'*36, 'f'*64
        deadline = db.execute('SELECT unixepoch()+300').fetchone()[0]
        args = [rid, owner, quote, digest, 'ru', '{}', 'sealed', deadline]
        self.assertEqual(db.execute(sql('RESERVE'), args).rowcount, 1)
        self.assertEqual(db.execute(sql('RESERVE'), args).rowcount, 0)
        self.assertIsNone(db.execute(sql('FIND'), [rid, digest]).fetchone())
        self.assertEqual(db.execute(sql('FINISH'), ['id', rid, owner]).rowcount, 0)
        self.assertEqual(db.execute(sql('CONFIRM'), [rid, owner, digest, quote, deadline + 1]).rowcount, 0)
        self.assertEqual(db.execute(sql('CONFIRM'), [rid, owner, digest, quote, deadline]).rowcount, 1)
        self.assertEqual(db.execute(sql('CONFIRM'), [rid, owner, digest, quote, deadline]).rowcount, 0)
        self.assertEqual(db.execute(sql('FINISH'), ['id', rid, owner]).rowcount, 1)
        self.assertIsNotNone(db.execute(sql('SCOPE'), ['id', owner]).fetchone())
        self.assertIsNone(db.execute(sql('SCOPE'), ['id', digest]).fetchone())
        db.execute('UPDATE pilot_checkout SET confirmed=unixepoch()-3600')
        self.assertIsNone(db.execute(sql('SCOPE'), ['id', owner]).fetchone())

    def test_catalog_and_itinerary_use_real_kepler_sql(self):
        hotels = self.dbs['HOTELS']
        hotels.execute('PRAGMA query_only=ON')
        catalog = re.search(r'pub const CATALOG: &str = "(.*?)";',
                            (build.ROOT / 'src/hotel_http.rs').read_text()).group(1)
        self.assertEqual([r['id'] for r in hotels.execute(catalog, ['Makkah'])], ['pilot-safa','pilot-wadi'])
        self.assertEqual([r['id'] for r in hotels.execute(catalog, ['Madinah'])], ['pilot-noor'])
        query = re.search(r'const ITINERARY: &str = r#"(.*?)"#;',
                          (build.ROOT / 'src/booking_checkout_http.rs').read_text(), re.S).group(1)
        pickup, = list(hotels.execute(query, [demo.BOOKING]))
        self.assertEqual(pickup['executionState'], 'planned')
        self.assertEqual(pickup['id'], demo.BOOKING+'-hotel-transfer')
        self.assertEqual(pickup['location'], 'JED')
        self.assertEqual(list(hotels.execute(query, ['other'])), [])

    def test_guest_scope_expiry_and_revocation(self):
        path = self.output / 'guest.txt'
        self.assertEqual(path.stat().st_mode & 0o777, 0o600)
        booking, token = path.read_text().splitlines()
        self.assertRegex(token, r'^[A-Za-z0-9_-]{43}$')
        self.assertNotIn(token, (self.output / 'demo-BOOKINGS.sql').read_text())
        db = self.dbs['BOOKINGS']
        sql = (HERE / 'guest.sql').read_text()
        digest = hashlib.sha256(token.encode()).hexdigest()
        def get(key=booking, proof=digest):
            return db.execute(sql, (key, proof)).fetchone()
        self.assertIsInstance(get()['pilotExpiresAt'], int)
        self.assertTrue(get()['observedAt'].endswith('Z'))
        self.assertIsNone(get(key='other'))
        self.assertIsNone(get(proof='0' * 64))
        for update in ["UPDATE bookings SET status='CANCELLED'",
                       "UPDATE bookings SET access_token_hash='rotated'",
                       "UPDATE pilot_guest_access SET revoked_at=unixepoch()",
                       "UPDATE pilot_guest_access SET issued_at=unixepoch()-1200, expires_at=unixepoch()",
                       "UPDATE pilot_guest_access SET issued_at=unixepoch()+500"]:
            db.execute('SAVEPOINT revoked')
            db.execute(update)
            self.assertIsNone(get())
            db.execute('ROLLBACK TO revoked')
            db.execute('RELEASE revoked')
        hotel = self.dbs['HOTELS']
        tombstone = re.search(r'pub const TOMBSTONE: &str = "(.*?)";',
                              (build.ROOT / 'src/booking_identity.rs').read_text()).group(1)
        self.assertIsNone(hotel.execute(tombstone, (booking,)).fetchone())
        hotel.execute("INSERT INTO booking_tombstones(booking_id) VALUES(?)", (booking,))
        self.assertIsNotNone(hotel.execute(tombstone, (booking,)).fetchone())

    def test_observation_identity_and_staleness(self):
        db = self.dbs['FLIGHTS']
        sql = (HERE / 'flight.sql').read_text()
        keys = tuple(db.execute('SELECT number,date_local,time_local,origin,destination FROM pilot_flight_observations').fetchone())
        result = db.execute(sql, keys).fetchone()
        self.assertEqual(json.loads(result['payload_json'])[0]['status'], 'EnRoute')
        for i in range(5):
            self.assertIsNone(db.execute(sql, keys[:i]+('other',)+keys[i+1:]).fetchone())
        for modifier in ('-31 minutes', '+1 minute'):
            db.execute("UPDATE pilot_flight_observations SET observed_at=datetime('now',?)", (modifier,))
            self.assertIsNone(db.execute(sql, keys).fetchone())

    def test_handover_across_midnight(self):
        out = self.base / 'midnight'
        demo.generate(out, datetime(2027, 1, 1, 19, 45, tzinfo=timezone.utc))
        with sqlite3.connect(':memory:') as db:
            db.executescript(build.schema('HOTELS'))
            db.executescript((out / 'demo-HOTELS.sql').read_text())
            self.assertEqual(db.execute('SELECT date_local FROM booking_itinerary_items').fetchone()[0], '2027-01-02')
            self.assertEqual(db.execute('SELECT time_local FROM booking_itinerary_times_v3').fetchone()[0], '00:15')


if __name__ == '__main__':
    unittest.main(verbosity=2)
