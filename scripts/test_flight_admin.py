"""Exercise package flight administration against an isolated empty D1-compatible schema."""
import json
from pathlib import Path
import re
import sqlite3
import unittest

ROOT = Path(__file__).resolve().parents[1]
SOURCE = (ROOT / 'src/flight_admin.rs').read_text()
QUERIES = dict(re.findall(r'const (\w+):\s*&str\s*=\s*"([^"]+)";', SOURCE))
AT = '2099-01-01T00:00:00Z'
LATER = '2099-01-02T00:00:00Z'
DAY = '2099-03-01'


class FlightAdmin(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(':memory:')
        self.db.row_factory = sqlite3.Row
        for path in ('baseline/HOTELS_DB.sql', 'local/client_hotels_tables.sql'):
            self.db.executescript((ROOT / 'migrations' / path).read_text())

    def tearDown(self):
        self.db.close()

    def save(self, key, provider, amount, stamp=AT, fingerprint='unique', published=1, paired=False):
        legs = [{'origin': 'TAS', 'destination': 'JED'}]
        if paired:
            legs.append({'origin': 'MED', 'destination': 'TAS'})
        record = {
            'itinerary': {
                'source': 'ignav', 'legs': legs, 'cabin_class': 'economy',
                'observed_at': stamp, 'id': provider,
                'price': {'amount': amount, 'currency': 'USD', 'status': 'unverified'},
                'offer_type': 'paired_one_way' if paired else 'one_way',
                'journey_role': 'complete' if paired else 'outbound',
            },
            'airlineCodes': ['HY'], 'airlineNames': ['Airline'], 'flightNumbers': ['HY 335'],
            'travelerCount': 2, 'published': published, 'priority': 3,
        }
        inbound_day = '2099-03-08' if paired else None
        return self.db.execute(QUERIES['SAVE'], (
            fingerprint, provider, DAY, inbound_day, key,
            json.dumps(record), 'staff', stamp,
        )).fetchone()

    def test_dedup_preserves_first_identity(self):
        first = self.save('a', 'first', 605)
        self.assertEqual(first['per_traveler_fare'], 302.5)
        self.assertIsNone(first['inbound_date'])
        updated = self.save('b', 'new-provider-id', 701, LATER, published=0)
        self.assertEqual(updated['id'], 'a')
        self.assertEqual(updated['published'], 0)
        self.assertEqual(updated['created_at'], AT)
        self.assertEqual(updated['updated_at'], LATER)
        self.assertEqual(updated['per_traveler_fare'], 350.5)
        self.assertEqual(json.loads(updated['airline_codes_json']), ['HY'])
        self.assertEqual(json.loads(updated['itinerary_json'])['price']['status'], 'unverified')
        self.assertEqual(len(self.db.execute(QUERIES['LIST'], (DAY,)).fetchall()), 1)
        self.assertEqual(len(self.db.execute(QUERIES['LIST'], ('2099-03-02',)).fetchall()), 0)
        self.db.execute(QUERIES['REMOVE'], ('a',))
        self.assertEqual(self.db.execute('SELECT count(*) FROM curated_flight_offers').fetchone()[0], 0)

    def test_legacy_normalization_race_and_paired_identity(self):
        old = self.save('a', 'first', 501)
        legacy = self.db.execute(QUERIES['LEGACY'], (DAY, None)).fetchone()
        self.assertEqual(legacy['id'], old['id'])
        repaired = ('one_way', 'outbound', 'new-fingerprint', 'a', AT, legacy['itinerary_json'])
        self.assertEqual(self.db.execute(QUERIES['REPAIR'], repaired).rowcount, 1)
        updated = self.save('b', 'first', 601, LATER, fingerprint='changed')
        self.assertEqual(updated['id'], 'a')
        self.assertEqual(self.db.execute(QUERIES['REPAIR'], repaired).rowcount, 0)
        paired = self.save('c', 'first', 809, LATER, fingerprint='pair', paired=True)
        self.assertEqual(paired['id'], 'c')
        self.assertEqual(paired['inbound_origin'], 'MED')
        self.assertEqual(paired['offer_type'], 'paired_one_way')
        self.assertEqual(paired['per_traveler_fare'], 404.5)


if __name__ == '__main__':
    unittest.main()
