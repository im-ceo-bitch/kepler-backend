"""Check a consented export -> new quote with a real local Worker and synthetic
D1 data. The supplier prebook fixture is loopback-only. No checkout or booking."""
import datetime as dt
import json
import sqlite3
import subprocess
import tempfile
import time
import uuid
from pathlib import Path
from urllib.request import Request

from local_runtime import free_port, local_env, local_worker, open_local
from smoke_client_runtime import ROOT, schema
from smoke_quote import KEY, encoded, sql
from test_family_access import SENDER, FLYER, TRAVEL, key, permissions_fixture

DAY = dt.timedelta(days=1)
TODAY = dt.datetime.now(dt.timezone.utc).date()
TRIPS = [
    ("first", TODAY + 35 * DAY, 7, 360, 420),
    ("later", TODAY + 65 * DAY, 5, 510, 850),
]
HOTEL = "replacement-hotel"


def fixtures():
    now = int(time.time() * 1000)
    prebooks, statements = [], []

    def cache(name, data):
        statements.append(f"INSERT INTO nuitee_hotel_cache(key,payload,updated_at,expires_at) "
                          f"VALUES({sql(name)},{sql(encoded(data))},{now},{now + 86400000});")

    # The source hotel is unavailable. Simulate a selected alternative, with
    # a stay-specific room rate and a distinct provider confirmation each time.
    cache('catalog:v3:makkah', [{'id': HOTEL, 'name': 'Alternative Hotel', 'stars': 3}])
    for tag, start, nights, fare, room_total in TRIPS:
        end = start + nights * DAY
        legs = [
            dict(origin='TAS',destination='JED',departure_at=f'{start}T10:00:00+05:00',
                 arrival_at=f'{start}T14:00:00+03:00'),
            dict(origin='JED',destination='TAS',departure_at=f'{end}T15:00:00+03:00',
                 arrival_at=f'{end}T23:00:00+05:00')
        ]
        fields = dict(id=tag, source_candidate_id=tag, outbound_origin='TAS',
                      outbound_destination='JED', outbound_date=start, inbound_origin='JED',
                      inbound_destination='TAS', inbound_date=end, itinerary_json=encoded({'legs': legs}),
                      total_fare=fare, per_traveler_fare=fare, currency='USD', traveler_count=1,
                      observed_at=TODAY, created_at=TODAY, updated_at=TODAY, published=1)
        statements.append("INSERT INTO curated_flight_offers("+','.join(fields)+") VALUES("+
                          ','.join(map(sql,fields.values()))+");")
        offer = 'offer-' + tag
        cache(f'rates:v2:{HOTEL}:{start}:{end}:1::UZ:USD', [
            dict(offerId=offer, roomId='room', price=100, currency='USD', mealPlan='room only')])
        prebooks.append(dict(request=dict(offerId=offer, usePaymentSdk=False),
                             response=dict(data=dict(hotelId=HOTEL, currency='USD', price=room_total,
                                                     prebookId='prebook-' + tag))))
    return '\n'.join(statements), encoded(dict(mode='production', prebooks=prebooks))


def new_selection(template, trip):
    tag, start, nights = trip[:3]
    origin, destination, return_origin = template['route']
    end = start + nights * DAY
    assert template['nights'] != nights and template['hotels'][0]['name'] == 'Al Safa'
    return {
        'tier':'standard', 'tripType':'roundTrip', 'includeMadinah':False, 'stayPolicy':'balanced',
        'travelers':dict(adults=1, children=0, infants=0, rooms=1),
        'meals':dict(makkahLunch=False, makkahDinner=False, madinahDinner=False),
        'transferVehicle':'carnival', 'haramain':dict(enabled=False, fareClass='economy', ticketCount=0),
        'flight':dict(providerItineraryId='curated:'+tag, cabinClass='economy', infantsInSeat=0, infantsOnLap=0,
                      legs=[dict(origin=origin, destination=destination, departureDate=str(start)),
                            dict(origin=return_origin, destination=origin, departureDate=str(end))]),
        'hotels':dict(makkah=dict(hotelId=HOTEL, roomId='room', nights=nights)),
        'nuiteeRooms':[dict(id='makkah:0', city='makkah', hotelId=HOTEL, offerId='offer-'+tag,
                            roomId='room', checkin=str(start), checkout=str(end), adults=1, children=[],
                            meals=dict(breakfast=False, lunch=False, dinner=False), mealBundleRequested=False)]
    }


def exercise(base):
    def post(path, data, token=None, expected=200):
        headers = {'Content-Type':'application/json', 'X-Iumrah-Client':'ios-rust-2.1'}
        if token:
            headers['Authorization'] = 'Bearer '+token
        with open_local(Request(base+'/api/package/'+path, data=encoded(data).encode(), headers=headers), 30) as res:
            value = json.load(res)
            assert res.status == expected, (path, res.status, value.get('error'))
            return value

    def family(actor, action, expected=200, **args):
        return post('family/invitations', dict(action=action, **args), actor, expected)

    consent = dict(duration='trip', locationPaused=False,
                   rights=['route','hotels','flights','transfers','saveTemplate','repeatTrip'])
    offer = family(SENDER, 'issue', bookingID=TRAVEL, requestKey=key(), adult=True,
                   contact='user6@example.org', access=consent)
    item = family(FLYER, 'accept', code=offer['code'], adult=True, revision=offer['item']['revision'])['item']
    assert 'totalCents' not in item['details'] and 'breakdown' not in item['details']
    export = dict(id=item['id'], revision=item['revision'])
    result = family(FLYER, 'template', purpose='save', **export)
    assert result['canRepeat'] is True and result == family(FLYER, 'template', purpose='repeat', **export)
    template = result['template']
    assert set(template) == {'route','flights','hotels','transfers','nights'}
    family(SENDER, 'revoke', id=item['id'])
    assert family(FLYER, 'template', 403, purpose='repeat', **export)['error'] == 'ACCESS_DENIED'
    assert not family(FLYER, 'list')['received']
    # A saved, authorized copy is independent. The ordinary quote handler
    # receives neither a session nor an identifier for the original trip.
    original, later = [new_selection(template, trip) for trip in TRIPS]
    bad = dict(later, flight=original['flight'])
    assert post('quote', bad, expected=400)['error'] == 'NUITEE_STAY_OUTSIDE_FLIGHTS'
    bad = dict(later, nuiteeRooms=[dict(later['nuiteeRooms'][0], offerId=original['nuiteeRooms'][0]['offerId'])])
    assert post('quote', bad, expected=400)['error'] == 'NUITEE_SELECTED_RATE_EXPIRED'
    prices, keys = [], set()
    for request in [original, later]:
        reply = post('quote', request)['quote']
        assert not any(v in encoded([request, reply]) for v in [
            TRAVEL, item['id'], SENDER, FLYER, 'PRIVATE', 'Al Safa', 'prebook-', 'supplierCostUsd'])
        assert reply['bookingAllowed'] is True and reply['currency'] == 'USD'
        assert reply['quoteProof'] and reply['quoteId'].startswith('server-')
        assert reply['tripSummary']['totalUsd'] == reply['totalPackagePrice']
        assert reply['stayPlan']['makkahCheckIn'] == request['nuiteeRooms'][0]['checkin']
        assert reply['stayPlan']['makkahCheckOut'] == request['nuiteeRooms'][0]['checkout']
        assert reply['pricePerPerson'] == reply['totalPackagePrice'] > 0
        keys.add(reply['quoteId'])
        prices.append(reply['totalPackagePrice'])
    assert len(keys) == 2 and prices[0] < prices[1] and 1000 not in prices
    print('PASS: independent quote after revocation, old fare/room rejected, new totals USD', *prices)


def main():
    with tempfile.TemporaryDirectory(prefix='family-repeat-') as directory:
        tmp = Path(directory)
        env = local_env(tmp)
        state = tmp/'state'
        cfg = json.loads((ROOT/'wrangler.json').read_text())
        cfg.pop('build')
        extra, prebooks = fixtures()
        cfg['vars'] = dict(KEPLER_HOTEL_FIXTURE_MODE='local-fixtures-v1',
                           KEPLER_IDENTITY_FIXTURE_MODE='local-fixtures-v1',
                           KEPLER_FLIGHT_FIXTURE_MODE='local-fixtures-v1',
                           KEPLER_NUITEE_QUOTE_FIXTURE=prebooks, PACKAGE_QUOTE_SEAL_KEY=KEY)
        cfg['d1_databases'] = [
            dict(binding=tag+'_DB',database_name='family-'+tag.lower(),database_id=str(uuid.uuid4()))
            for tag in ('HOTELS','BOOKINGS')]
        config = ROOT/('.family-repeat-'+uuid.uuid4().hex+'.generated.json')
        config.write_text(encoded(cfg))
        try:
            for tag in ('HOTELS','BOOKINGS'):
                ddl = schema(tag) + permissions_fixture(tag) + (extra if tag == 'HOTELS' else '')
                with sqlite3.connect(':memory:') as db:
                    db.executescript(ddl)
                    if tag == 'BOOKINGS':
                        before = db.execute('SELECT * FROM bookings').fetchall()
                f = tmp/(tag+'.sql')
                f.write_text(ddl)
                subprocess.run(['wrangler','d1','execute','family-'+tag.lower(),'--local','--config',str(config),
                                '--persist-to',str(state),'--file',str(f)],cwd=ROOT,env=env,check=True,
                               stdout=subprocess.DEVNULL,timeout=90)
            with local_worker(ROOT, config, state, env, free_port(), tmp/'worker.log') as base:
                exercise(base)
            verified = False
            for f in state.rglob('*.sqlite'):
                with sqlite3.connect(f.as_uri()+'?mode=ro', uri=True) as db:
                    if db.execute("SELECT 1 FROM sqlite_schema WHERE name='bookings'").fetchone():
                        assert db.execute('SELECT * FROM bookings').fetchall() == before
                        verified = True
            assert verified
            print('PASS: original booking unchanged in D1, no new checkout or booking')
        finally:
            config.unlink(missing_ok=True)


if __name__ == '__main__':
    main()
