"""Offline production-contract tests for scheduled tasks and storefront."""
from pathlib import Path
import json
import re
import sqlite3
import unittest

ROOT = Path(__file__).resolve().parents[1]
START, END = '2032-04-04T03:00:00.000Z', '2032-04-11T03:00:00.000Z'


def database(name):
    db = sqlite3.connect(':memory:')
    db.executescript((ROOT / 'migrations/baseline' / f'{name}_DB.sql').read_text())
    db.execute('PRAGMA foreign_keys=ON')
    return db


def constants(path):
    data = (ROOT / 'src' / path).read_text()
    return dict(re.findall(r'const (\w+):\s*&str\s*=\s*"([^"]+)";', data))


report = constants('hotel_report.rs')
jobs = constants('hotel_report/import.rs')
admin = constants('hotel_report/admin.rs')
translate = constants('hotel_report/translation.rs')
feed = constants('storefront_packages_http/generate.rs')
pages = constants('storefront_packages_http.rs')


class Jobs(unittest.TestCase):
    def test_report(self):
        db = database('HOTELS')
        for statement in ('TOTALS','EVENTS','DAILY','PLATFORMS','BY_PLATFORM','SCREENS'):
            db.execute(report[statement],(START,END))
        args = ('task','scheduled_2032-04-11',START,END,40,1)
        self.assertEqual(db.execute(report['CLAIM'],args).fetchone(),('task',))
        self.assertIsNone(db.execute(report['CLAIM'],args).fetchone())
        db.execute(report['FINISH'],('ready','model','{}',None,END,'task'))
        self.assertIsNone(db.execute(report['CLAIM'],args).fetchone())
        self.assertIsNone(db.execute(report['CLAIM'],('task2','scheduled_2032-04-12',START,'2032-04-12T03:00:00Z',41,2)).fetchone())

    def test_jobs(self):
        for room, publish, expected in [(True,1,'published'),(False,1,'failed'),(False,0,'ready')]:
            db = database('HOTELS')
            db.execute("INSERT INTO hotels(id,slug,name,city,lifecycle_state) VALUES('h','test','test','Makkah','importing')")
            if room:
                db.execute("INSERT INTO hotel_rooms(id,hotel_id,name) VALUES('a','h','Room')")
            db.execute("INSERT INTO hotel_import_jobs(id,hotel_id,hotel_name,total_images) VALUES('j','h','Hotel',1)")
            lease = ('rust:task',END,START)
            self.assertTrue(db.execute(jobs['LEASE'],lease).fetchone())
            self.assertIsNone(db.execute(jobs['LEASE'],lease).fetchone())
            keys = ('j','rust:task')
            img=('p','hotels/h/p','provider','https://example.invalid','image/jpeg',1000,0,0,'gallery','Hotel','','hash',*keys,'original-v1')
            db.execute(jobs['IMAGE'],img)
            db.execute(jobs['IMAGE'],img)
            self.assertEqual(db.execute(jobs['PROGRESS'],(1,1,0,END,None,*keys)).fetchone(),('j',))
            db.execute(jobs['COVER'],keys)
            db.execute(jobs['STATE'],(0,publish,END,*keys))
            db.execute(jobs['DONE'],(END,'INTEGRITY',*keys))
            self.assertEqual(db.execute("SELECT lifecycle_state,status FROM hotels").fetchone(), (expected,'published' if expected=='published' else 'draft'))
            self.assertEqual(db.execute("SELECT status FROM hotel_import_jobs").fetchone(),('failed' if expected=='failed' else 'completed',))

    def test_import_interruption(self):
        db = database('HOTELS')
        db.execute("INSERT INTO hotels(id,slug,name,city,lifecycle_state) VALUES('h','test','test','Makkah','importing')")
        db.execute("INSERT INTO hotel_import_jobs(id,hotel_id,hotel_name,total_images,workflow_instance_id) VALUES('j','h','Hotel',2,'owned')")
        self.assertIsNone(db.execute(jobs['LEASE'],('rust:old',START,START)).fetchone())
        db.execute("UPDATE hotel_import_jobs SET workflow_instance_id=NULL")
        self.assertTrue(db.execute(jobs['LEASE'],('rust:old',START,START)).fetchone())
        self.assertTrue(db.execute(jobs['LEASE'],('rust:new',END,END)).fetchone())
        self.assertIsNone(db.execute(jobs['PROGRESS'],(1,1,0,END,None,'j','rust:old')).fetchone())
        db.execute("UPDATE hotel_import_jobs SET cancel_requested_at=?", (END,))
        self.assertIsNone(db.execute(jobs['PROGRESS'],(1,1,0,END,None,'j','rust:new')).fetchone())
        db.execute(jobs['STATE'],(0,1,END,'j','rust:new'))
        self.assertEqual(db.execute("SELECT status,lifecycle_state FROM hotels").fetchone(),('draft','importing'))

    def test_internal_devices_excluded(self):
        db=database('HOTELS')
        db.execute("INSERT INTO intelligence_devices(platform,visitor_id,internal,last_seen) VALUES('ios','internal',1,?)", (END,))
        for visitor in ('internal','client'):
            db.execute("INSERT INTO intelligence_events(event_id,visitor_id,session_id,event_name,platform,occurred_at,created_at) VALUES(?,?,'s','screen_view','ios',?,?)",(visitor,visitor,START,START))
        self.assertEqual(db.execute(report['TOTALS'],(START,END)).fetchone(),(1,1,1))

    def test_admin_lifecycle(self):
        db=database('HOTELS')
        draft = {
            'id':'h', 'name':'Example', 'city':'Makkah', 'description':'Short', 'address':'A',
            'rooms':[{'id':'r','name':'Room','amenities':[],'bathroom':[],'accessibility':[]}],
            'images':[{'url':'https://static.bstatic.com/a.jpg','category':'gallery'}],
            'amenities':['WiFi'], 'nearby':[], 'food':[], 'highlights':[],
            'accessibility':[], 'parkingTransport':[],
            'sources':[{'id':'a','provider':'booking','sourceURL':'https://example.invalid',
                        'nightlyUSD':60,'confidence':0.8}],
        }
        data = json.dumps(draft)
        db.execute(admin['HOTEL'],('h','slug','Example','Makkah',data))
        for name in ('ROOMS','SOURCES','AMENITIES'):
            db.execute(admin[name],('h',data))
        db.execute(admin['RATE'],('h',data,START,END))
        db.execute(admin['JOB'],('j','h',data,1,'key','hash',START))
        self.assertEqual(db.execute(admin['ID'],('key',)).fetchone(),('j',))
        self.assertEqual(db.execute(admin['DUP'],('other','Different','Makkah',json.dumps(draft['sources']))).fetchone(),('h',))
        self.assertEqual(db.execute('SELECT nightly_price_usd FROM hotel_price_cache').fetchone(),(60.0,))
        self.assertIsNone(db.execute(admin['REMOVE'],('j',)).fetchone())
        self.assertEqual(db.execute(admin['CANCEL'],('j',START)).fetchone(),('j',))
        db.execute(admin['CANCEL_HOTEL'],('j',START))
        self.assertEqual(db.execute(admin['RETRY'],('j',END)).fetchone(),('j',))
        db.execute(admin['RETRY_HOTEL'],('j',END))
        self.assertIsNone(db.execute(admin['RETRY'],('j',END)).fetchone())
        fields=admin['FIELDS']
        record=db.execute(f"SELECT {fields} FROM hotel_import_jobs").fetchone()
        self.assertIn('queued',record)
        self.assertEqual(db.execute("SELECT lifecycle_state FROM hotels").fetchone(),('importing',))

    def test_translations_require_published_hotel(self):
        db=database('HOTELS')
        db.execute("INSERT INTO hotels(id,slug,name,city) VALUES('h','test','Example','Makkah')")
        args=('h','ru','rust:hash','{}')
        db.execute(translate['PUT'],args)
        self.assertIsNone(db.execute(translate['GET'],args[:2]).fetchone())
        self.assertIsNone(db.execute(translate['SOURCE'],('h',)).fetchone())
        db.execute("UPDATE hotels SET status='published'")
        self.assertTrue(db.execute(translate['SOURCE'],('h',)).fetchone())
        db.execute(translate['ROOMS'],('h',))
        db.execute(translate['AMENITIES'],('h',))
        db.execute(translate['PUT'],args)
        self.assertEqual(db.execute(translate['GET'],args[:2]).fetchone(),('{}','rust:hash'))

    def test_catalog(self):
        db=database('HOTELS')
        db.executescript((ROOT / 'tests/fixtures/flight-schema.sql').read_text())
        db.execute(feed['OFFERS'],(START,'TAS'))
        db.execute("INSERT INTO hotels(id,slug,name,city,status) VALUES('h','test','Hotel','Makkah','published')")
        self.assertIsNone(db.execute(feed['HOTELS'],(START,)).fetchone())
        db.execute("INSERT INTO hotel_price_overrides(hotel_id,nightly_price_usd) VALUES('h',55)")
        self.assertEqual(db.execute(feed['HOTELS'],(START,)).fetchone()[0],'h')

    def test_roots(self):
        db=database('BOOKINGS')
        item={'entryMode':'hotel-first','originCode':'TAS','id':'1234567890'}
        page=json.dumps({'items':[item]})
        for _ in range(2):
            self.assertEqual(db.execute(feed['ROOTS'],(page,START,END)).fetchall(),[('1234567890',)])
        self.assertEqual(db.execute(feed['ROOTS'],(page.replace('TAS','SKD'),START,END)).fetchall(),[])
        db.execute(pages['SAVE_PAGE'],('test',page,START,END))
        self.assertEqual(db.execute(pages['CACHE'],(START,'hotel-first','TAS')).fetchone()[0],page)


if __name__=='__main__':
    unittest.main()
