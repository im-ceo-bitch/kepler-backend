#!/usr/bin/env python3
"""Execute actual Stage 05–06 Rust SQL on synthetic Business schema. Not Rust execution."""
import re, sqlite3, unittest
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
SQL={}
for f in ['hotel_http.rs','package_http.rs']:
    SQL.update(dict(re.findall(r'pub const (\w+)\s*:\s*&str\s*=\s*"([^"]+)";', (ROOT/'src'/f).read_text())))
class Hotels(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.db.row_factory=sqlite3.Row;self.addCleanup(self.db.close)
        self.db.executescript((ROOT/'tests/fixtures/hotel-catalog-schema.sql').read_text())
        for id,city,stars,rating,status in [('a','Mecca',5,8,'published'),('b','Makkah',5,9,'published'),('c','Medina',4,9,'published'),('draft','Makkah',5,10,'draft'),('empty','Makkah',5,10,'published')]:
            self.db.execute('INSERT INTO hotels(id,slug,name,city,stars,rating,status) VALUES(?,?,?,?,?,?,?)',(id,id,id,city,stars,rating,status))
        for id,rate in [('a',100),('b',120),('c',80),('draft',1)]:self.db.execute('INSERT INTO hotel_price_cache(hotel_id,nightly_price_usd,provider,status) VALUES(?,?,?,?)',(id,rate,'expedia','stale'))
        self.db.execute("INSERT INTO hotel_price_overrides(hotel_id,nightly_price_usd) VALUES('a',90)")
        self.db.execute("INSERT INTO hotel_room_categories(id,hotel_id,category,display_name,max_guests,bed_configuration,position) VALUES('a:DOUBLE','a','DOUBLE','Double Room',2,'1 King Bed',1),('b:DOUBLE','b','DOUBLE','Double Room',2,'1 King Bed',1)")
        self.db.execute("INSERT INTO hotel_rooms(id,hotel_id,name) VALUES('legacy-a','a','Legacy Room')")
        self.db.execute("INSERT INTO primary_hotels(city,star_category,position,hotel_id) VALUES('Mecca',5,1,'a'),('Al Medina',4,1,'c')")
        self.db.execute("INSERT INTO hotel_sources(id,hotel_id,provider,source_url) VALUES('s1','a','booking','https://example.invalid/a'),('s2','a','expedia','https://example.invalid/b'),('s3','b','booking','https://example.invalid/c'),('s4','a','other','https://example.invalid/d')")
    def query(self,key,*args):return self.db.execute(SQL[key],args).fetchall()
    def test_price_precedence(self):r=self.query('COST','a')[0];self.assertEqual((r['cached_nightly_usd'],r['override_nightly_usd']),(100,90))
    def test_cache_stale_retained(self):r=self.query('COST','b')[0];self.assertEqual((r['status'],r['cached_nightly_usd']),('stale',120))
    def test_hidden(self):self.assertFalse(self.query('COST','draft'));self.assertFalse(self.query('PUBLISHED','draft'))
    def test_unknown(self):self.assertFalse(self.query('COST','unknown'))
    def test_no_price(self):self.assertIsNone(self.query('COST','empty')[0]['cached_nightly_usd'])
    def test_room_match(self):self.assertEqual(self.query('CATEGORY_MATCH','a:DOUBLE','a')[0]['id'],'a:DOUBLE')
    def test_cross_hotel(self):self.assertFalse(self.query('CATEGORY_MATCH','b:DOUBLE','a'));self.assertFalse(self.query('LEGACY_MATCH','legacy-a','b'))
    def test_inactive(self):self.db.execute("UPDATE hotel_room_categories SET active=0 WHERE hotel_id='a'");self.assertFalse(self.query('CATEGORY_MATCH','a:DOUBLE','a'));self.assertFalse(self.query('CATEGORIES','a'))
    def test_legacy(self):self.assertEqual(self.query('LEGACY_MATCH','legacy-a','a')[0]['id'],'legacy-a')
    def test_sources(self):self.assertEqual({r['provider'] for r in self.query('SOURCES','a')},{'booking','expedia'});self.assertEqual(len(self.query('SOURCES','b')),1)
    def test_primary_alias(self):self.assertEqual(self.query('PRIMARY','Makkah',5)[0]['hotel_id'],'a');self.assertEqual(self.query('PRIMARY','Madinah',4)[0]['hotel_id'],'c')
    def test_fallback_rating(self):self.assertEqual(self.query('FALLBACK','Makkah',5)[0]['id'],'b')
    def test_fallback_no_price(self):self.db.execute("DELETE FROM hotel_price_cache WHERE hotel_id='b'");self.assertEqual(self.query('FALLBACK','Makkah',5)[0]['id'],'a')
    def test_primary_without_price(self):self.db.execute("DELETE FROM hotel_price_cache WHERE hotel_id='a'");self.db.execute("DELETE FROM hotel_price_overrides WHERE hotel_id='a'");self.assertFalse(self.query('PRIMARY','Makkah',5))
    def test_catalog(self):self.assertEqual({r['id'] for r in self.query('CATALOG','Makkah')},{'a','b','empty'});self.assertEqual({r['id'] for r in self.query('CATALOG','Madinah')},{'c'});self.assertEqual(len(self.query('CATALOG','')),4)
    def test_sql_injection_literal(self):self.assertFalse(self.query('COST',"a' OR 1=1 --"))
class Calendar(unittest.TestCase):
    def setUp(self):
        self.db=sqlite3.connect(':memory:');self.addCleanup(self.db.close);self.db.executescript((ROOT/'tests/fixtures/flight-schema.sql').read_text())
        for key,pax,currency,expiry,price in [('ok','a2-c0-s0-l0','USD','2099-01-02',300),('otherpax','a1-c0-s0-l0','USD','2099-01-02',1),('othercurrency','a2-c0-s0-l0','EUR','2099-01-02',2),('expired','a2-c0-s0-l0','USD','2098-12-31',3)]:
            self.db.execute('INSERT INTO flight_calendar_fares VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',(key,'TAS','JED',None,None,pax,'economy','2099-01-02',None,price*2,price,currency,'2099-01-01','2099-01-01',expiry))
    def q(self,date='2099-01-02',today='2099-01-01'):return self.db.execute(SQL['ONE_WAY'],('TAS','JED','a2-c0-s0-l0',date,today)).fetchall()
    def test_valid(self):self.assertEqual(self.q()[0][0],300)
    def test_past(self):self.assertFalse(self.q(today='2099-01-03'))
    def test_wrong_date(self):self.assertFalse(self.q(date='2099-01-03'))
class BookingShare(unittest.TestCase):
    def setUp(self):
        self.b=sqlite3.connect(':memory:');self.h=sqlite3.connect(':memory:');self.addCleanup(self.b.close);self.addCleanup(self.h.close)
        self.b.execute('PRAGMA foreign_keys=ON')
        for f in ('bookings-schema.sql','booking-share-schema.sql'):self.b.executescript((ROOT/'tests/fixtures'/f).read_text())
        for f in ('hotels-schema.sql','booking-share-operations-schema.sql'):self.h.executescript((ROOT/'tests/fixtures'/f).read_text())
        self.s=dict(re.findall(r'pub const (\w+)\s*:\s*&str\s*=\s*"([^"]+)";', (ROOT/'src/booking_share_http.rs').read_text()))
        self.id='IUM-2026-AB23456';self.now='2026-12-16T00:00:00.000Z';self.future='2099-01-01T00:00:00.000Z'
        self.b.execute("INSERT INTO bookings(id,access_token_hash,status,created_at,updated_at,lang,plan_id,total_cents,per_pilgrim_cents,traveler_count,rooms,origin_code,outbound_destination,return_origin,start_date,end_date,payload_json) VALUES(?, 'owner','paid',?,?,'en','fixture',100,100,1,1,'TAS','MED','JED','2099-01-01','2099-01-05','{}')",(self.id,self.now,self.now))
        self.h.execute("INSERT INTO pilgrims(id,first_name,last_name) VALUES(123456,'Fixture','Owner')")
        self.h.execute("INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id,status) VALUES('share-trip',?,123456,'ready_to_travel')",(self.id,))
        self.h.execute("INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at) VALUES('session',123456,?,?,?)",(self.now,self.future,self.now))
    def q(self,db,key,*args):return db.execute(self.s[key],args).fetchall()
    def create(self,token='digest'):self.q(self.b,'CREATE',token,self.id,self.now,self.future)
    def test_owner(self):self.assertEqual(self.q(self.b,'OWNER_TOKEN',self.id,'owner'),[(self.id,)])
    def test_wrong_owner(self):self.assertFalse(self.q(self.b,'OWNER_TOKEN',self.id,'wrong'))
    def test_session(self):self.assertEqual(self.q(self.h,'SESSION','session',self.now),[(123456,)]);self.assertEqual(self.q(self.h,'LINK',self.id,123456),[(self.id,)])
    def test_session_expired(self):self.assertFalse(self.q(self.h,'SESSION','session',self.future))
    def test_session_revoked(self):self.h.execute("UPDATE iumrah_account_sessions SET revoked_at=?",(self.now,));self.assertFalse(self.q(self.h,'SESSION','session',self.now))
    def test_wrong_link(self):self.assertFalse(self.q(self.h,'LINK',self.id,654321))
    def test_create_load(self):self.create();self.assertEqual(self.q(self.b,'LOAD_SHARE','digest'),[(self.id,self.future,None)]);self.assertFalse(self.q(self.b,'LOAD_SHARE','raw-token'))
    def test_revoke_all(self):self.create();self.create('digest2');self.q(self.b,'REVOKE',self.now,self.id);self.assertEqual(self.q(self.b,'LOAD_SHARE','digest')[0][2],self.now);self.assertEqual(self.q(self.b,'LOAD_SHARE','digest2')[0][2],self.now)
    def test_share_foreign_key(self):
        with self.assertRaises(sqlite3.IntegrityError):self.q(self.b,'CREATE','digest','missing',self.now,self.future)
    def test_booking_deleted(self):self.create();self.b.execute('DELETE FROM bookings WHERE id=?',(self.id,));self.assertFalse(self.q(self.b,'LOAD_SHARE','digest'))
    def test_operational_projection_queries(self):
        self.assertEqual(self.q(self.h,'OPERATION',self.id),[('ready_to_travel',)])
        self.assertEqual(self.q(self.h,'PEOPLE',self.id),[(0,)])
        self.assertFalse(self.q(self.h,'DOCUMENTS',self.id));self.assertFalse(self.q(self.h,'FLIGHTS',self.id))
        self.h.execute("INSERT INTO booking_travelers(id,booking_id,position) VALUES('p1',?,1)",(self.id,))
        self.h.execute("INSERT INTO booking_travel_documents(id,booking_id,document_kind,title,object_key,content_type) VALUES('doc',?,'visa','Private visa','secret-key','application/pdf')",(self.id,))
        self.h.execute("INSERT INTO booking_document_publication_v3 VALUES('doc',?,'published','[\"visa:1\"]')",(self.id,))
        self.assertEqual(self.q(self.h,'PEOPLE',self.id),[(1,)])
        self.assertEqual(self.q(self.h,'DOCUMENTS',self.id),[('visa','published','["visa:1"]')])
if __name__=='__main__':unittest.main()
