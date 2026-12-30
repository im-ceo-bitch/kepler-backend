"""Run the actual Master 07 SQLite statements, including writes on two
connections to the same database. No HTTP, network or production credentials.
"""
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import sqlite3
import tempfile
import threading
import unittest
from uuid import uuid4

import test_native_business_onboarding as native

ROOT = Path(__file__).resolve().parents[1]
SQL = {p.stem: p.read_text() for p in (ROOT/'src'/'supply').glob('*.sql')}
GROUP = '11111111-1111-4111-8111-111111111111'
DAY = 22000
START = DAY * 86400 - 10800
FP = 'e1'*32


def key():
    return str(uuid4())


class SupplyOrders(unittest.TestCase):
    def setUp(self):
        f = native.NativeBusiness()
        f.setUp()
        self.addCleanup(f.doCleanups)
        f.create()
        f.profile()
        self.db = f.db
        manifest = json.loads((ROOT/'migrations/business-additive-release.json').read_text())
        for entry in manifest['migrations']:
            self.db.executescript((ROOT/'migrations'/entry['file']).read_text())
        self.db.executescript((ROOT/'migrations/business19_supply.sql').read_text())
        self.now = START - 60 * 86400
        self.setup_connection(self.db)
        self.buyer = (*f.a,'agency')
        self.vendor = (*f.b,'supplier')
        self.other = (*f.b,'other')
        self.db.execute("UPDATE kb_org SET legal='verified' WHERE id='agency'")
        self.db.executemany("INSERT INTO kb_org VALUES(?,'staff',?,'h',?,?,1,'verified')",
                            [('supplier','s','Hotel','hotel'), ('other','o','Other','other')])
        self.db.executemany('''INSERT INTO kb_pilot_scope VALUES('UZ','agency','supplier',?,?,unixepoch()-1,unixepoch()+604700,?,0)''',
            [(c,m,'a'*64) for c in ('hotel','flight','transfer','meal','guide','visa','ziyarat','other')
                            for m in ('manual','hybrid','iumrah')])
        self.departure = self.depart()
        self.second = self.depart()

    def setup_connection(self, db):
        db.row_factory = sqlite3.Row
        db.execute("PRAGMA foreign_keys=ON")
        db.create_function('unixepoch', 0, lambda: self.now)

    def depart(self):
        dep = key().upper()
        plan = dict(name='Makkah', maximum=50, archived=False, product=dict(id=key()),
                    startDate=DAY*86400-978318000, endDate=(DAY+14)*86400-978318000)
        self.db.execute("INSERT INTO kb_planning VALUES ('agency','departure',?,1,?,unixepoch())",
                        (dep,json.dumps(plan)))
        task = dict(id=key(), component='hotel', status='todo', serviceDay=DAY, assigneeID='owner', memberToken='m')
        book = dict(mode='manual', groups=[dict(id=GROUP,name='A',seats=50)], tasks=[task])
        self.db.execute("""INSERT INTO kb_departure_ops(org,departure,revision,plan_revision,payload,editor,changed)
            VALUES ('agency',?,1,1,?,'owner',unixepoch())""", (dep,json.dumps(book)))
        return dep

    def query(self, name, actor, *args, db=None):
        return [dict(row) for row in (db or self.db).execute(SQL[name], (*actor, *args))]

    def race(self, operations):
        # Independent writers both read the same published inventory before
        # competing on the actual guarded INSERT under SQLite's writer lock.
        self.db.commit()
        with tempfile.TemporaryDirectory() as tmp:
            filename = Path(tmp)/'shared.sqlite'
            shared = sqlite3.connect(filename)
            self.db.backup(shared)
            shared.close()
            start = threading.Barrier(len(operations), timeout=10)

            def submit(fn):
                db = sqlite3.connect(filename, timeout=10, isolation_level=None)
                try:
                    self.setup_connection(db)
                    start.wait()
                    return fn(db)
                finally:
                    db.close()

            with ThreadPoolExecutor(max_workers=len(operations)) as pool:
                results = list(pool.map(submit, operations))
            shared = sqlite3.connect(filename)
            shared.backup(self.db)
            shared.close()
            return results

    def listing(self, **changes):
        product = dict(id=key(), revision=1, supplier='supplier', supplierName='Hotel', code='MKK-TWIN',
                       component='hotel', unit='room_night', currency='USD', title='Twin', capacity=25,
                       tariffMinor=15000, startDay=DAY, endDay=DAY+30, releaseDays=3, cancelDays=2,
                       paymentDays=4, depositBps=1500, holdMinutes=15, published=True,
                       archived=False, exceptions=[])
        product.update(changes)
        return product

    def publish(self, listing, actor=None, db=None):
        return self.query('publish',actor or self.vendor,json.dumps(listing),FP,db=db)

    def product(self, **changes):
        item = self.listing(**changes)
        self.assertEqual(self.publish(item), [dict(revision=1)])
        return item

    def start(self, stock=None, *, action='hold', dep=None, qty=1, start=DAY, end=DAY,
              rate=None, component=None):
        comp = component or (stock or rate or {}).get('component','hotel')
        source = 'contract' if rate else 'catalog' if stock else 'manual'
        spec = dict(departure=dep or self.departure,groupID=GROUP,component=comp,
                    source=source,startDay=start,endDay=end,quantity=qty)
        if stock:
            spec.update(listingID=stock['id'],listingRevision=stock['revision'])
        if rate:
            spec.update(contractID=rate['id'],contractRevision=rate['revision'])
        quota = rate is not None and rate['kind'] != 'price'
        resource = rate or stock or {}
        price = resource.get('tariffMinor',200)
        service = (start+1)*86400 - 10800
        expiry = service - 86400 * max((stock or {}).get('releaseDays',0),
            rate['releaseDays'] if quota and rate['kind']=='quota' else 0)
        days = [dict(day=d,tariffMinor=price) for d in range(start,end+1)]
        q = dict(days=days,unit=resource.get('unit','person'),currency=resource.get('currency','USD'),
                 releaseAt=expiry,cancelAt=service-2*86400,token=FP,totalMinor=price*qty*len(days))
        status = dict(hold='held',request='requested',record='recorded')[action]
        deadline = min(expiry,self.now+900) if stock else None
        if action=='request':
            deadline=min(service,self.now+86400)
        return dict(id=key(), revision=1,agency='agency',agencyName='Agency',
            supplier=stock['supplier'] if stock else None, supplierName='Hotel',spec=spec,
            status=status,created=self.now,changed=self.now,expires=deadline,
            reference='Reservation 10' if action=='record' else None, quote=q,
            quotaBound=quota,rootContract=(rate.get('importID') or rate['id']) if rate else None,
            negotiated=False,events=[dict(action=action,org='agency',created=self.now)])

    def change(self, prior, action, status, reference=None):
        nxt = json.loads(json.dumps(prior))
        actor = 'supplier' if action in ('confirm','quote','reject','refuseCancel','approveCancel') else 'agency'
        nxt['events'].append(dict(action=action,org=actor,created=self.now,reference=reference))
        nxt.update(revision=prior['revision']+1,status=status,changed=self.now)
        if action == 'quote':
            nxt.update(negotiated=True,quotaBound=False,expires=self.now+900)
            nxt['quote']['releaseAt']=(nxt['spec']['startDay']+1)*86400-10800
        elif action != 'submit':
            nxt['expires']=None
        if action=='confirm':
            nxt['reference']=reference
        return nxt

    def send(self, new, actor=None, db=None, **overrides):
        event = new['events'][-1]
        cmd = dict(action=event['action'],id=new['id'] if new['revision']==1 else key(),
                   reference=event.get('reference'),bookRevision=1,planRevision=1)
        cmd.update(overrides)
        if actor is None:
            actor = self.buyer if event['org']=='agency' else self.vendor
        return self.query('commit',actor,json.dumps(new),json.dumps(cmd),FP,db=db)

    def use(self):
        return [tuple(r) for r in self.db.execute(
            "SELECT day,sum(quantity) FROM kb_supply_use GROUP BY day ORDER BY day")]

    def test_two_departures_compete_for_last_room(self):
        item = self.product(capacity=1)
        left = self.start(item,start=DAY,end=DAY+1)
        right = self.start(item,start=DAY+1,end=DAY+2,dep=self.second)
        results = self.race([lambda d: self.send(left,db=d),lambda d: self.send(right,db=d)])
        self.assertEqual(sorted(map(len,results)), [0,1])
        self.assertEqual(len(self.use()),2)
        self.assertIn((DAY+1,1),self.use())
        self.assertEqual(self.db.execute("SELECT count(*) FROM kb_supply_order").fetchone()[0],1)

    def test_rate_override_blackout_and_no_partial_hold(self):
        peak = dict(startDay=DAY+1,endDay=DAY+1,capacity=22,tariffMinor=30000)
        blackout = dict(peak,startDay=DAY+3,endDay=DAY+3,capacity=0)
        stock = self.product(exceptions=[peak,blackout])
        self.assertFalse(self.send(self.start(stock,qty=25,end=DAY+2)))
        self.assertFalse(self.send(self.start(stock,start=DAY+2,end=DAY+3)))
        self.assertEqual(self.use(),[])
        self.assertTrue(self.send(self.start(stock,qty=22,end=DAY+1)))
        self.assertTrue(self.send(self.start(stock,qty=3,dep=self.second)))
        self.assertEqual(self.use(),[(DAY,25),(DAY+1,22)])
        self.assertFalse(self.publish(dict(stock,revision=2,capacity=24)))
        self.assertFalse(self.publish(dict(stock,revision=2,exceptions=[dict(peak,capacity=21)])))
        self.assertFalse(self.publish(dict(stock,revision=2,startDay=DAY+1)))
        updated = dict(stock,revision=2,capacity=30,tariffMinor=16000)
        self.assertTrue(self.publish(updated))
        self.assertFalse(self.send(self.start(stock)))
        self.assertFalse(self.send(self.start(updated,qty=6)))
        self.assertTrue(self.send(self.start(updated,qty=5)))

    def test_hold_expires_even_without_a_scheduled_worker(self):
        stock = self.product(capacity=1)
        order = self.start(stock)
        self.assertTrue(self.send(order))
        self.assertFalse(self.send(order))
        pending = self.change(order,'submit','pending')
        self.assertFalse(self.send(dict(pending,expires=order['expires']+1)))
        self.assertTrue(self.send(pending))
        confirm = self.change(pending,'confirm','confirmed','Hotel voucher')
        self.now=order['expires']-1
        self.assertEqual(self.use(),[(DAY,1)])
        self.now+=1
        self.assertEqual(self.use(),[])
        head = self.db.execute('SELECT * FROM kb_supply_order').fetchone()
        self.assertEqual(head['status'],'expired')
        self.assertEqual(json.loads(head['data'])['status'],'expired')
        self.assertFalse(self.send(confirm))
        self.assertTrue(self.send(self.start(stock,dep=self.second)))

    def test_exact_pilot_scope_and_exit_after_revocation(self):
        stock = self.product(capacity=1)
        held = self.start(stock)
        db = self.db
        db.execute("DELETE FROM kb_pilot_scope WHERE mode<>'manual' OR component<>'hotel'")
        for field, value in [('country','SA'), ('supplier','other'), ('mode','iumrah'), ('agency','other'),
                             ('component','flight'), ('revoked',1), ('enabled_until',self.now),('approved_at',self.now+1)]:
            db.execute("SAVEPOINT wrong_scope")
            db.execute('UPDATE kb_pilot_scope SET '+field+'=?',(value,))
            self.assertFalse(self.send(held), field)
            db.execute("ROLLBACK TO wrong_scope")
            db.execute("RELEASE wrong_scope")
        self.assertTrue(self.send(held))
        db.execute('UPDATE kb_pilot_scope SET revoked=1')
        self.assertFalse(self.send(self.change(held,'submit','pending')))
        self.assertTrue(self.send(self.change(held,'cancel','cancelled')))
        self.assertEqual(self.use(),[])

    def test_supplier_confirmation_and_cancellation(self):
        stock = self.product(capacity=1)
        held = self.start(stock)
        self.assertTrue(self.send(held))
        pending = self.change(held,'submit','pending')
        self.assertFalse(self.send(pending,self.vendor))
        self.assertTrue(self.send(pending))
        self.assertFalse(self.send(self.change(pending,'confirm','confirmed')))
        confirmed = self.change(pending,'confirm','confirmed','Hotel code')
        for actor in (self.buyer,self.other):
            self.assertFalse(self.send(confirmed,actor))
        self.assertTrue(self.send(confirmed))
        self.assertFalse(self.send(self.change(pending,'reject','rejected','Too late')))
        cancel = self.change(confirmed,'cancel','cancelPending')
        self.assertTrue(self.send(cancel))
        self.assertEqual(self.use(),[(DAY,1)])
        refuse = self.change(cancel,'refuseCancel','confirmed','Non refundable')
        self.assertTrue(self.send(refuse))
        self.assertEqual(self.use(),[(DAY,1)])
        retry = self.change(refuse,'cancel','cancelPending')
        self.assertTrue(self.send(retry))
        approve = self.change(retry,'approveCancel','cancelled','Supplier approved')
        self.assertFalse(self.send(approve,self.buyer))
        self.assertTrue(self.send(approve))
        self.assertEqual(self.use(),[])
        self.assertTrue(self.send(self.start(stock)))

    def private(self, kind='quota', quota=5):
        partner, contract = key(),key()
        self.db.execute("""INSERT INTO kb_partner VALUES(
            'agency',?,'Hotel','hotel','',1,0,'owner',1,'owner',1)""",(partner,))
        self.db.execute("""INSERT INTO kb_partner_contract VALUES('agency',?,?,'Local',?,?,?,?,
            7,12000,'USD','room_night',?,1,0,'owner',1,'owner',1,?)""",
            (contract,partner,kind,DAY-30,DAY+30,0 if kind=='price' else 7,quota,'v2:'+'b'*80))
        return self.rate(contract)

    def rate(self, contract):
        return dict(self.db.execute("SELECT * FROM kb_departure_rate WHERE org='agency' AND id=?",
                                    (contract,)).fetchone())

    def signed(self, kind='quota', quota=5, original=None):
        # Use the previous release's real supplier write guards, with opaque
        # synthetic signatures as in test_master06_supplier.py.
        supplier = ROOT/'src/suppliers'
        post = (supplier/'post.sql').read_text()
        thread = key()
        invite = dict(id=thread, action='invite', side='agency', targetSlug='hotel', component='hotel',
                      title='Contract test '+thread, publicKey='key-agency')
        self.assertIsNotNone(self.db.execute((supplier/'invite.sql').read_text(),
                                             (*self.buyer,json.dumps(invite),FP)).fetchone())
        def record(actor, revision, action, status, **payload):
            command = dict(action=action,id=key(),revision=revision,state=status,
                           version=int(revision>1),active=int(status=='active'),payload=payload)
            r = self.db.execute(post,(*actor,thread,json.dumps(command),FP)).fetchone()
            self.assertEqual(r[0],revision+1)

        record(self.vendor,1,'join','open',publicKey='key-hotel')
        terms = dict(number='H1',kind=kind,unit='room_night',currency='USD',startDay=DAY-30,endDay=DAY+30,
                     tariffMinor=12000,paymentDays=7,releaseDays=0 if kind=='price' else 7,quota=quota)
        if original:
            record(self.buyer,2,'import','offered',terms=terms,importID=original['id'],
                   importRevision=original['revision'],pdfSHA256='9'*64)
        else:
            record(self.buyer,2,'offer','offered',terms=terms)
        record(self.vendor,3,'accept','accepted',digest=FP)
        record(self.buyer,4,'sign','accepted',digest=FP,signature='s'*86)
        record(self.vendor,5,'sign','active',digest=FP,signature='t'*86)
        return self.rate(thread)

    def test_import_preserves_previous_quota_consumption_across_two_codes(self):
        original = self.private()
        private_order = self.start(rate=original,action='record',qty=2)
        self.assertTrue(self.send(private_order))
        signed = self.signed(original=original)
        self.assertFalse(self.send(self.start(rate=original,action='record')))
        regular, twin = self.product(), self.product(code='MKK-DOUBLE')
        self.assertFalse(self.send(self.start(regular,qty=4,rate=signed)))
        self.assertTrue(self.send(self.start(regular,qty=3,rate=signed)))
        self.assertFalse(self.send(self.start(twin,qty=1,rate=signed)))
        bypass = self.start(twin,rate=signed)
        self.assertFalse(self.send(dict(bypass,rootContract=key())))
        self.assertFalse(self.send(dict(bypass,quotaBound=False)))
        self.assertTrue(self.send(self.start(twin,qty=25)))
        self.assertTrue(self.send(self.start(regular,qty=22)))
        self.assertFalse(self.send(self.start(regular)))
        allocated = self.db.execute("SELECT sum(quantity) FROM kb_supply_use WHERE contract=?",
                                    (original['id'],)).fetchone()
        self.assertEqual(allocated[0],5)
        self.assertEqual(self.use(),[(DAY,52)])

    def test_quota_and_catalog_compete_for_the_same_physical_rooms(self):
        signed = self.signed()
        stock = self.product(capacity=5)
        one = self.start(stock,qty=4,rate=signed)
        two = self.start(stock,qty=4,dep=self.second)
        counts=self.race([lambda d:self.send(one,db=d),lambda d:self.send(two,db=d)])
        self.assertEqual(sorted(map(len,counts)), [0,1])
        self.assertEqual(self.use(),[(DAY,4)])
        self.assertFalse(self.send(self.start(stock,qty=2,rate=signed)))
        self.assertTrue(self.send(self.start(stock,qty=1)))
        self.assertEqual(self.use(),[(DAY,5)])

    def test_private_catalog_and_explicit_supplement_outside_quota(self):
        signed = self.signed()
        stock = self.product(capacity=8,published=False)
        self.assertFalse(self.send(self.start(stock)))
        self.assertFalse(self.send(self.start(stock,action='request')))
        self.assertTrue(self.send(self.start(stock,rate=signed,qty=5)))
        self.assertFalse(self.send(self.start(stock,rate=signed,qty=1)))
        request = self.start(stock,rate=signed,action='request',qty=3)
        self.assertTrue(self.send(request))
        self.assertEqual(self.use(),[(DAY,5)])
        offered = self.change(request,'quote','quoted')
        self.assertFalse(self.send(offered,actor=self.buyer))
        self.assertTrue(self.send(offered))
        self.assertEqual(self.use(),[(DAY,8)])
        allocated = self.db.execute('SELECT sum(quantity) FROM kb_supply_use WHERE contract IS NOT NULL')
        self.assertEqual(allocated.fetchone()[0],5)
        additional = self.start(stock,rate=signed,action='request')
        self.assertTrue(self.send(additional))
        self.assertFalse(self.send(self.change(additional,'quote','quoted')))
        self.assertTrue(self.send(self.change(additional,'reject','rejected','No rooms')))
        self.assertTrue(self.send(self.change(offered,'submit','pending')))

    def test_price_only_requires_a_quote_and_cannot_skip_capacity(self):
        signed = self.signed('price',0)
        stock = self.product(capacity=0)
        self.assertFalse(self.send(self.start(stock,rate=signed)))
        request = self.start(stock,rate=signed,action='request')
        self.assertTrue(self.send(request))
        quote = self.change(request,'quote','quoted')
        self.assertFalse(self.send(quote))
        self.assertTrue(self.publish(dict(stock,capacity=2,revision=2)))
        self.assertFalse(self.send(quote))
        quote['spec']['listingRevision']=2
        self.assertTrue(self.send(quote))
        self.assertEqual(self.use(),[(DAY,1)])
        regular = self.start(dict(stock,revision=2),rate=signed)
        self.assertFalse(self.send(regular))

    def test_release_boundary_and_external_receipt(self):
        private, guaranteed, price = self.private(),self.private('guarantee'),self.private('price',0)
        self.now=START-6*86400
        self.db.execute("UPDATE kb_pilot_scope SET approved_at=unixepoch(),enabled_until=unixepoch()+3600")
        self.assertFalse(self.send(self.start(rate=private,action='record')))
        self.assertTrue(self.send(self.start(rate=guaranteed,action='record',qty=5)))
        self.assertFalse(self.send(self.start(rate=guaranteed,action='record',qty=1)))
        self.assertTrue(self.send(self.start(rate=price,action='record')))
        external = self.start(action='record')
        self.assertFalse(self.send(dict(external,reference=None)))
        self.assertTrue(self.send(external))
        self.assertFalse(self.send(self.change(external,'cancel','cancelled')))
        self.assertTrue(self.send(self.change(external,'cancel','cancelled','Cancelled off-platform')))
        signed = self.signed()
        stock = self.product()
        self.assertFalse(self.send(self.start(stock,rate=signed)))
        request = self.start(stock,rate=signed,action='request')
        self.assertTrue(self.send(request))
        self.assertTrue(self.send(self.change(request,'quote','quoted')))

    def test_authority_and_duplicate_listing_cannot_be_bypassed(self):
        stock = self.listing()
        self.assertFalse(self.publish(stock,self.buyer))
        self.assertFalse(self.publish(stock,self.other))
        self.assertTrue(self.publish(stock))
        self.assertFalse(self.publish(stock))
        self.assertFalse(self.publish(dict(stock,id=key())))
        self.assertFalse(self.publish(dict(stock,revision=2,code='ANOTHER')))
        self.assertFalse(self.publish(dict(stock,revision=2,currency='SAR')))
        self.assertFalse(self.publish(dict(stock,revision=2,unit='group')))
        held = self.start(stock)
        for identity in (self.other,self.vendor,(*self.vendor[:2],'agency'),
                         (self.buyer[0],self.vendor[1],'agency')):
            self.assertFalse(self.send(held,actor=identity))
        self.db.execute("""INSERT INTO kb_invitation VALUES(
            'adm','agency','a@example.invalid','secret','admin',unixepoch()+86400,'staff',NULL,2)""")
        admin = (*self.vendor[:2],'agency')
        self.assertTrue(self.send(self.start(action='record'),actor=admin))
        self.db.execute("UPDATE kb_invitation SET revoked=unixepoch() WHERE id='adm'")
        self.assertFalse(self.send(held,actor=admin))
        self.db.execute("UPDATE kb_org SET legal='unverified' WHERE id='supplier'")
        self.assertFalse(self.send(held))
        self.assertFalse(self.publish(dict(stock,revision=2)))
        self.db.execute("UPDATE kb_org SET legal='verified' WHERE id='supplier'")
        self.assertTrue(self.send(held))
        self.db.execute("UPDATE iumrah_account_sessions SET revoked_at=? WHERE token_hash=?",
                        (native.PAST,self.buyer[0]))
        self.assertFalse(self.send(self.change(held,'submit','pending')))
        for table in ('kb_supply_log','kb_supply_catalog'):
            for statement in (f'UPDATE {table} SET fingerprint=?',f'DELETE FROM {table} WHERE fingerprint=?'):
                with self.assertRaisesRegex(sqlite3.IntegrityError,'IMMUTABLE_SUPPLY_'):
                    self.db.execute(statement,(FP,))

    def test_flights_calendar_group_revision_and_night_boundaries(self):
        flight = self.product(component='flight',unit='person',code='HY335')
        self.assertFalse(self.send(self.start(flight,end=DAY+1)))
        self.assertFalse(self.send(self.start(flight,start=DAY-1)))
        self.assertFalse(self.send(self.start(flight,start=DAY+15,end=DAY+15)))
        arrival = self.start(flight,start=DAY+14,end=DAY+14)
        self.assertFalse(self.send(arrival,planRevision=2))
        self.assertFalse(self.send(arrival,bookRevision=2))
        self.assertFalse(self.send(dict(arrival,spec=dict(arrival['spec'],groupID=key()))))
        self.assertTrue(self.send(arrival))
        hotel = self.product()
        self.assertFalse(self.send(self.start(hotel,start=DAY+14,end=DAY+14)))
        self.assertFalse(self.send(self.start(hotel,start=DAY+13,end=DAY+14)))
        self.assertTrue(self.send(self.start(hotel,start=DAY+13,end=DAY+13)))
        self.db.execute("UPDATE kb_planning SET revision=2 WHERE id=?",(self.second,))
        self.assertFalse(self.send(self.start(hotel,dep=self.second),planRevision=2))
        self.assertFalse(self.send(self.start(hotel,dep=self.second)))

    def test_departure_fences_only_while_decisions_remain(self):
        def depart():
            return self.db.execute("""INSERT INTO kb_close_event
                 (org,departure,revision,id,actor,action,phase,note,fingerprint)
                 VALUES('agency',?,1,?,'owner','depart','departed','test',?) RETURNING revision""",
                 (self.departure,key(),FP)).fetchall()
        def alter():
            return self.db.execute("""UPDATE kb_planning SET revision=revision+1,
                 payload=json_set(payload,'$.startDate',json_extract(payload,'$.startDate')+86400)
                 WHERE id=? RETURNING revision""",(self.departure,)).fetchall()
        def remove_group():
            return self.db.execute("""UPDATE kb_departure_ops SET revision=revision+1,
                 payload=json_set(payload,'$.groups[0].id',?)
                 WHERE departure=? RETURNING revision""",(key(),self.departure)).fetchall()
        req = self.start(self.product(),action='request')
        self.assertTrue(self.send(req))
        self.assertFalse(depart())
        self.assertFalse(alter())
        self.assertFalse(remove_group())
        self.assertTrue(self.send(self.change(req,'reject','rejected','Unavailable')))
        self.assertTrue(remove_group())
        self.assertTrue(alter())
        self.assertTrue(depart())

    def test_cancellation_boundary_and_release_after_supplier_rejection(self):
        item = self.product(capacity=1)
        held = self.start(item)
        pending = self.change(held,'submit','pending')
        confirmed = self.change(pending,'confirm','confirmed','Confirmation')
        for order in [held,pending,confirmed]:
            self.assertTrue(self.send(order))
        self.now = confirmed['quote']['cancelAt']
        self.db.execute("UPDATE kb_pilot_scope SET approved_at=unixepoch(),enabled_until=unixepoch()+3600")
        self.assertFalse(self.send(self.change(confirmed,'cancel','cancelPending')))
        self.assertEqual(self.use(),[(DAY,1)])
        late = self.start(item,start=DAY+1,end=DAY+1)
        late['expires']=self.now+900
        late['quote']['releaseAt']=self.now+900
        self.assertFalse(self.send(late)) # The listing release deadline has passed.
        second = self.start(item,start=DAY+5,end=DAY+5)
        waiting = self.change(second,'submit','pending')
        for order in [second,waiting]:
            self.assertTrue(self.send(order))
        self.assertTrue(self.send(self.change(waiting,'reject','rejected','Unavailable')))
        self.assertEqual(self.use(),[(DAY,1)])

    def test_last_second_capacity_change_is_atomic_against_a_buyer(self):
        item = self.product(capacity=7)
        held = self.start(item,qty=5)
        change = dict(item,revision=2,capacity=2)
        results = self.race([lambda d:self.send(held,db=d),lambda d:self.publish(change,db=d)])
        self.assertEqual(sorted(map(len,results)),[0,1])
        stock = self.db.execute("SELECT revision FROM kb_supply_stock WHERE id=?",(item['id'],)).fetchone()
        self.assertEqual((stock[0],self.use()),(1,[(DAY,5)]) if results[0] else (2,[]))

    def test_publication_permissions_visibility_and_usage_queries(self):
        private = self.product(published=False,capacity=1)
        public = self.product(code='MKK-TRIPLE')
        def visible(actor):
            return {json.loads(r['data'])['id'] for r in self.query('catalog',actor,'0')}
        self.assertEqual(visible(self.buyer),{public['id']})
        self.assertEqual(visible(self.vendor),{private['id'],public['id']})
        self.assertEqual(visible(self.other),set())
        signed = self.signed()
        self.assertEqual(visible(self.buyer),{private['id'],public['id']})
        self.assertTrue(self.send(self.start(private,rate=signed)))
        def usage(item, actor):
            return self.query('usage',(item['id'],actor[2],signed['id']),str(DAY),str(DAY))
        self.assertEqual(usage(private,self.buyer), [dict(day=DAY,physical=1,allocated=1)])
        self.assertEqual(usage(public,self.buyer), [dict(day=DAY,physical=0,allocated=1)])
        self.assertEqual(usage(public,self.other), [])
        self.db.execute("UPDATE kb_org SET legal='suspended' WHERE id='supplier'")
        self.assertEqual(visible(self.buyer),set())
        self.assertEqual(visible(self.vendor),set())

    def test_same_hotel_different_room_type_is_not_the_same_contract(self):
        standard = self.signed()
        deluxe = self.signed()
        wrong = self.listing(contractIDs=[key()])
        self.assertFalse(self.publish(wrong))
        twin = self.product(published=False, contractIDs=[standard['id']])
        other = self.product(code="DLX", contractIDs=[deluxe['id']])
        self.assertFalse(self.send(self.start(twin, rate=deluxe)))
        self.assertFalse(self.send(self.start(other, rate=standard)))
        self.assertTrue(self.send(self.start(other, rate=deluxe)))
        self.assertTrue(self.send(self.start(twin, rate=standard)))
        self.assertTrue(self.send(self.start(other)))
        self.assertFalse(self.send(self.start(twin)))
        # Another company of the same agency owner cannot see our private
        # resource or the agreement that applies to the public listing.
        self.db.execute("INSERT INTO kb_org VALUES('sibling','owner','sib','h','Sister','sibling',1,'verified')")
        sibling = (*self.buyer[:2], 'sibling')
        offers = [json.loads(row['data']) for row in self.query('catalog',sibling,'0')]
        self.assertEqual([x['id'] for x in offers],[other['id']])
        self.assertEqual(offers[0]['contractIDs'],[])
        self.assertEqual(set(json.loads(x['data'])['id'] for x in self.query('catalog',self.buyer,'0')),
                         {twin['id'],other['id']})

    def test_next_season_can_replace_historical_nights_only(self):
        stock = self.product()
        held = self.start(stock,end=DAY+1)
        pending = self.change(held,'submit','pending')
        confirmed = self.change(pending,'confirm','confirmed','Invoice 22')
        for order in [held,pending,confirmed]:
            self.assertTrue(self.send(order))
        next_season = dict(stock,revision=2,startDay=DAY+60,endDay=DAY+90)
        self.now=START+2*86400-1
        self.assertFalse(self.publish(next_season))
        self.now+=1
        self.assertTrue(self.publish(next_season))
        self.assertEqual(self.use(),[(DAY,1),(DAY+1,1)])
        data = self.db.execute('SELECT data FROM kb_supply_order WHERE id=?',(held['id'],)).fetchone()
        self.assertEqual(json.loads(data[0]),confirmed)

    def test_company_identity_change_requires_republication(self):
        item = self.product()
        held = self.start(item)
        self.db.execute("UPDATE kb_org SET name='Hotel LLC' WHERE id='supplier'")
        self.db.execute("UPDATE kb_company_verification SET status='verified' WHERE org='supplier'")
        self.assertFalse(self.send(held))
        self.assertFalse(self.send(dict(held,supplierName='Hotel LLC')))
        self.assertFalse(self.publish(dict(item,revision=2)))
        item.update(revision=2,supplierName='Hotel LLC')
        self.assertTrue(self.publish(item))
        self.assertFalse(self.send(held))
        changed = dict(self.start(item),supplierName='Hotel LLC')
        self.assertTrue(self.send(changed))
        self.assertFalse(self.send(dict(self.start(item),supplierName='Hotel LLC',agencyName='Other')))

    def test_no_new_cancel_request_after_close(self):
        booked = self.start(action='record')
        self.assertTrue(self.send(booked))
        # Master 09 makes even an off-platform reservation a supplier
        # liability. Confirm this fixture actually closes a paid trip.
        amount = booked['quote']['totalMinor']
        payment = key()
        data = dict(id=payment,channel='manual',status='paid',amountMinor=amount,feeMinor=0,
                    allocations=[dict(orderID=booked['id'],amountMinor=amount,refundedMinor=0,_fee=0)])
        self.db.execute("""INSERT INTO kb_fin_event(org,id,actor,kind,amount,target,note,fingerprint)
             VALUES('agency',?,'owner','opening',?,'owner','test',?)""",(key(),amount,FP))
        self.db.execute("""INSERT INTO kb_pay_event(org,actor,id,revision,fingerprint,entity,kind,
             account,amount,fee,data) VALUES('agency','owner',?,1,?,?,'pay','owner',?,0,?)""",
             (payment,FP,payment,amount,json.dumps(data)))
        self.db.execute("""INSERT INTO kb_cash_audit(org,id,actor,account,at_seq,expected,actual,
             note,fingerprint,counts,differences) SELECT 'agency',?,'owner','owner',max(seq),0,0,
             'test',?,'[]','[]' FROM kb_fin_event""",(key(),FP))
        self.assertTrue(self.db.execute("""INSERT INTO kb_close_event
             (org,departure,revision,id,actor,action,phase,note,fingerprint,paid,expense,profit)
             VALUES('agency',?,1,?,'owner','close','closed','test',?,0,?,?) RETURNING revision""",
             (self.departure,key(),FP,amount,-amount)).fetchone())
        self.assertFalse(self.send(self.change(booked,'cancel','cancelled','Cancelled off-platform')))
        self.assertFalse(self.send(self.start(action='record')))


if __name__=='__main__':
    unittest.main()
