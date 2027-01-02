"""Generate disposable synthetic inputs for EMPTY pilot databases. No network or production dependencies."""
from datetime import datetime, timedelta, timezone
import hashlib
import json
from pathlib import Path
import secrets
import sqlite3
import sys

BOOKING = 'IUM-2099-ABCDEFG'
UTC = timezone.utc
TAS = timezone(timedelta(hours=5))
JED = timezone(timedelta(hours=3))


def stamp(date):
    return date.isoformat(timespec='seconds').replace('+00:00', 'Z')


def compact(data):
    return json.dumps(data, ensure_ascii=False, separators=(',', ':'))


def insert(table, **fields):
    # Values are generated here. Quote text as SQLite literals, not shell fragments.
    with sqlite3.connect(':memory:') as db:
        values = [db.execute('SELECT quote(?)', (v,)).fetchone()[0] for v in fields.values()]
    return f"INSERT INTO {table} ({','.join(fields)}) VALUES ({','.join(values)});\n"


def generate(folder, now):
    folder.mkdir(mode=0o700, parents=True, exist_ok=False)
    token = secrets.token_urlsafe(32)
    digest = hashlib.sha256(token.encode('ascii')).hexdigest()
    issued = int(now.timestamp())
    now = now.astimezone(UTC).replace(second=0, microsecond=0)
    created = stamp(now)
    departure = (now - timedelta(minutes=250)).astimezone(TAS)
    arrival = (now + timedelta(hours=1)).astimezone(JED)
    pickup = arrival + timedelta(minutes=30)
    estimate = arrival + timedelta(hours=1)
    start = str(departure.date())
    end = str(arrival.date() + timedelta(days=5))
    payload = {
        'planId': 'pilot', 'totalUsd': 0, 'perPilgrimUsd': 0, 'flight': 'HY335',
        'input': dict(startDate=start, endDate=end, **{'from': 'Tashkent'}, originCode='TAS',
                      arrivalAirportCode='JED', includeMadinah=False,
                      travelers=dict(adults=1, children=0, infants=0, rooms=1)),
        'route': dict(originCode='TAS', outboundDestination='JED', returnOrigin='JED'),
        'stay': dict(totalDays=(arrival.date()-departure.date()).days + 6,
                     totalNights=5, makkahCheckIn=str(arrival.date()), makkahCheckOut=end, makkahNights=5),
        'hotelNames': dict(makkah='Demo · Wadi', madinah=''),
        'generatorTrace': dict(
            outbound=dict(airline='Demo', flightNumbers='HY335', origin='TAS', destination='JED',
                          departureAt=stamp(departure), arrivalAt=stamp(arrival), source='pilot', stops=0),
            makkahHotel=dict(hotelId='pilot-wadi', hotelName='Demo · Wadi', city='Makkah'))
    }
    bookings = insert('bookings', id=BOOKING, access_token_hash=digest, status='IN_TRIP',
                      created_at=created, updated_at=created, lang='ru', plan_id='pilot',
                      total_cents=0, per_pilgrim_cents=0, traveler_count=1, rooms=1,
                      origin_code='TAS', outbound_destination='JED', return_origin='JED',
                      start_date=start, end_date=end, payload_json=compact(payload))
    bookings += insert('pilot_guest_access', booking_id=BOOKING, token_hash=digest,
                       issued_at=issued, expires_at=issued + 1200)
    hotels = insert('pilgrims', id=10000201)
    hotels += insert('pilgrim_trips', id='pilot-trip', booking_id=BOOKING, booking_number=3456,
                     pilgrim_id=10000201, status='in_trip', start_date=start, end_date=end)
    item = BOOKING + '-hotel-transfer'
    hotels += insert('booking_itinerary_items', id=item, booking_id=BOOKING, date_local=str(pickup.date()),
                     title='Demo · JED → Wadi', location='JED', icon='car', created_at=created, updated_at=created)
    hotels += insert('booking_itinerary_times_v3', booking_id=BOOKING, item_id=item,
                     time_local=pickup.strftime('%H:%M'))
    hotels += insert('booking_itinerary_execution_v3', booking_id=BOOKING, item_id=item,
                     state='planned', updated_by='pilot', updated_at=created)
    snapshot = dict(
        number='HY335', status='EnRoute', lastUpdatedUtc=stamp(now - timedelta(minutes=5)),
        departure=dict(airport=dict(iata='TAS'), scheduledTime=dict(local=stamp(departure))),
        arrival=dict(airport=dict(iata='JED'), scheduledTime=dict(local=stamp(arrival)),
                     revisedTime=dict(local=stamp(estimate), utc=stamp(estimate.astimezone(UTC)))))
    flights = insert('pilot_flight_observations', number='HY335', date_local=start,
                     time_local=departure.strftime('%H:%M'), origin='TAS', destination='JED',
                     observed_at=stamp(now - timedelta(minutes=2)), payload_json=compact([snapshot]))
    for name, sql in [('HOTELS', hotels), ('BOOKINGS', bookings), ('FLIGHTS', flights)]:
        (folder / f'demo-{name}.sql').write_text(sql)
    # Written locally with a private mode, never printed or bundled.
    access = folder / 'guest.txt'
    access.touch(mode=0o600, exist_ok=False)
    access.write_text(f'{BOOKING}\n{token}\n')


if __name__ == '__main__':
    if len(sys.argv) != 2:
        raise SystemExit('Usage: python3 -B demo.py NEW_PRIVATE_DIRECTORY')
    generate(Path(sys.argv[1]).resolve(), datetime.now(UTC))
