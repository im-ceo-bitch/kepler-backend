"""Exercise the compiled Worker against isolated local D1 bindings without credentials."""
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor
from urllib.request import Request
import sys, time, hashlib,json,secrets,sqlite3,subprocess,tempfile,uuid
from local_runtime import free_port,local_env,local_worker,open_local
from smoke_client_runtime import schema, EXTRA, ROOT

def key(): return secrets.token_hex(32)
def sha(v): return hashlib.sha256(v.encode()).hexdigest()
def digest(kind,v): return sha('iumrah.family.v2.'+kind+':'+v)
OWNER,USER,OTHER=[key() for _ in range(3)]
FIRST,SECOND='IUM-2099-FIRST','IUM-2099-SECOND'
EXPIRED=key()
TRAVEL='IUM-2099-TRAVEL'
SENDER,MEMBER,FLYER,STAYER,LEGACY,LEGACY_OBSERVER,LEGACY_GRANT=[key() for _ in range(7)]
def seed(name):
    ddl=schema(name)
    for i,booking in enumerate((FIRST,SECOND,'IUM-2099-CANCEL','IUM-2099-OLD')):
        if name=='BOOKINGS':
            status='CANCELLED' if i==2 else 'BOOKING_CONFIRMED'
            end='2001-01-01' if i==3 else '2099-02-15'
            ddl+=f"""
            INSERT INTO bookings(id,access_token_hash,status,created_at,updated_at,lang,plan_id,total_cents,per_pilgrim_cents,
            traveler_count,rooms,origin_code,outbound_destination,return_origin,start_date,end_date,payload_json)
            VALUES('{booking}','{sha(key())}','{status}','2026','2026','ru','private-plan',1000,1000,1,1,'TAS','JED','JED',
            '2099-02-01','{end}','{{"passport":"private-document"}}');"""
    if name=='HOTELS':
        for i,token in enumerate((OWNER,USER,OTHER),1):
            ddl+=f"""
            INSERT INTO pilgrims(id,first_name,last_name) VALUES({i},'Pilgrim','Private');
            INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at)
            VALUES('{sha(token)}',{i},'2025','2099-10-10T00:00:00.000Z','2025');"""
        for i,booking in enumerate((FIRST,SECOND,'IUM-2099-CANCEL','IUM-2099-OLD')):
            ddl+=f"INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id,status) VALUES('t{i}','{booking}',1,'booking_confirmed');"
        ddl+=f"""
        INSERT INTO iumrah_client_account_emails VALUES (2,'test@example.org','test@example.org','2025','2025');
        INSERT INTO iumrah_client_account_phones VALUES (3,'+998901234567','+998901234567','2025','2025');
        INSERT INTO family_invitations_v2(id,code_hash,owner_id,booking_id,state,created_ms,changed_ms,expires_ms)
        VALUES('{key()}','{digest("invite",EXPIRED)}',1,'{FIRST}','issued',1,1,2);
        """
    from test_family_home import home_seed
    return ddl + permissions_fixture(name) + home_seed(name)

def permissions_fixture(name):
    if name=='BOOKINGS':
        from datetime import datetime, timedelta, timezone
        today=datetime.now(timezone.utc)
        start=(today-timedelta(days=9)).date().isoformat()
        end=(today+timedelta(days=9)).date().isoformat()
        snapshot=json.dumps({
            'passports':['PRIVATE-DOCUMENT'],'pilgrimProfile':{'phone':'PRIVATE-CONTACT'},
            'generatorTrace':{
                'outbound':{'airline':'Unverified Airways','flightNumbers':'AA101','candidateId':'PRIVATE-TOKEN'},
                'inbound':{'airline':'Flynas','flightNumbers':'XY234','departureAt':end+'T07:02:00Z','arrivalAt':end+'T10:00:00Z','origin':'JED','destination':'TAS'}},
            'stay':{'makkahNights':4,'makkahCheckOut':end+'T03:00:00+03:00'},
            'customization':{'esim':True,'accompaniment':True,'preferredGuideID':'PRIVATE-GUIDE'},
            'includedServices':['visa','transfers','PRIVATE'],
            'tripSummary':{'version':'trip-summary-v2','currency':'USD','totalUsd':1000,'servicesSubtotalUsd':900,
             'components':[{'code':'flight','amountUsd':650,'label':'PRIVATE-COST','supplierCostUsd':20},
                           {'code':'makkah_hotel','amountUsd':240},{'code':'transfers','amountUsd':10}]},
            'batteryPercent':17,'location':{'latitude':3,'longitude':4}
        }).replace("'","''")
        return f"""
            INSERT INTO bookings(id,access_token_hash,status,created_at,updated_at,lang,plan_id,total_cents,per_pilgrim_cents,
            traveler_count,rooms,origin_code,outbound_destination,return_origin,start_date,end_date,payload_json,makkah_hotel)
            VALUES('{TRAVEL}','{sha(key())}','IN_TRIP','2026','2026','ru','PRIVATE-PLAN',100000,50000,2,1,'TAS','JED','JED',
            '{start}','{end}','{snapshot}','Al Safa');
            INSERT INTO booking_events(booking_id,status,actor_type,actor_id,note,created_at)
            VALUES ('{TRAVEL}','IN_TRIP','manager','PRIVATE-MANAGER','PRIVATE-NOTE','{start}');"""
    if name!='HOTELS': return ''
    sql=''
    for i,token in enumerate((SENDER,MEMBER,FLYER,STAYER,LEGACY),4):
        sql+=f"""
          INSERT INTO pilgrims(id,first_name,last_name) VALUES({i},'Traveller','PRIVATE');
          INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,expires_at,last_used_at)
          VALUES('{sha(token)}',{i},'2025','2099-12-10T00:00:00.000Z','2025');
          INSERT INTO iumrah_client_account_emails VALUES ({i},'user{i}@example.org','user{i}@example.org','2025','2025');"""
    return sql+f"""
        INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id,status) VALUES('shared','{TRAVEL}',4,'in_trip');
        INSERT INTO family_participants_v3(booking_id,booking_owner_id,participant_id,verified_ms) VALUES('{TRAVEL}',4,5,1);
        INSERT INTO trip_flights(booking_id,direction,flight_number,airline_name,departure_airport_iata,arrival_airport_iata,
          scheduled_departure_utc,scheduled_arrival_utc,verified_at,status,verification_key)
          VALUES ('{TRAVEL}','outbound','HY 333','Uzbekistan Airways','TAS','JED','2025-01-01T09:00:00Z','2025-01-01T14:00:00Z',
                  '2025-01-01T14:01:00Z','landed','PRIVATE-VERIFICATION');
        INSERT INTO family_observers_v2(id,account_id,created_ms,activated_ms) VALUES('{LEGACY_OBSERVER}',8,1,1);
        INSERT INTO family_invitations_v2(id,code_hash,owner_id,booking_id,state,created_ms,changed_ms,expires_ms,observer_id)
          VALUES('{LEGACY_GRANT}','{sha(key())}',4,'{TRAVEL}','active',1,1,2,'{LEGACY_OBSERVER}');
        INSERT INTO family_permissions_v3(invitation_id,policy_json,edited_ms) VALUES('{LEGACY_GRANT}',
            '{{"rights":["status","route"],"duration":"trip","locationPaused":false}}',1);"""

def permissions_test(call):
    def policy(*rights,duration='trip',stop=False):
        return dict(rights=list(rights),duration=duration,locationPaused=stop)

    def invite(user,grant,owner=SENDER,error=None):
        return call('issue',owner,bookingID=TRAVEL,requestKey=key(),adult=True,label='Label PRIVATE',
                    contact=f'user{user}@example.org',access=grant,error=error)

    def take(inv,recipient):
        preview=call('preview',recipient,code=inv['code'])['item']
        assert preview['access']==inv['item']['access'] and preview['revision']==inv['item']['revision']
        assert not set(preview)&{'label','bookingID','maskedContact','details','startDate','endDate','tripStatus','validUntil'}
        return call('accept',recipient,adult=True,code=inv['code'],revision=preview['revision'])['item']

    def inbox(actor):
        data=call('list',actor)['received']
        assert 'PRIVATE' not in json.dumps(data)
        assert all(not set(item)&{'label','bookingID','maskedContact','owner_id','account_id'} for item in data)
        return {item['id']:item for item in data}

    def update(row,grant,paused=False,error=None,owner=SENDER):
        return call('update',owner,id=row['id'],revision=row['revision'],access=grant,paused=paused,
                    label='Changed PRIVATE',error=error).get('item')

    def point(row,owner=SENDER,error=None,**other):
        pos=dict(measuredAt=time.time_ns()//1_000_000,latitude=21.425,longitude=39.826,accuracyMeters=7)
        return call('position',owner,id=row['id'],revision=row['revision'],error=error,**(pos|other))

    linked=call('list',MEMBER)['personalTrips']
    assert len(linked)==1 and linked[0]['bookingID']==TRAVEL
    assert set(linked[0])=={'bookingID','startDate','endDate'}
    assert 'personalTrips' not in call('list',FLYER)
    old=inbox(LEGACY)[LEGACY_GRANT]
    assert old['tripStatus']=='IN_TRIP' and 'startDate' in old and 'details' not in old
    for grant in (policy('flights','pay'),policy('history'),policy('battery'),policy('hotels','hotels'),
                  policy('guide',stop=True),policy('status',duration='forever'),policy()):
        invite(6,grant,error='INVALID_ACCESS')
    invite(6,policy('flights'),owner=MEMBER,error='OWNER_REQUIRED')
    # Shared booking, two different recipients and two independent adult subjects.
    first=invite(6,policy('flights'))
    assert first['item']['label']=='Label PRIVATE'
    flyer=take(first,FLYER)
    assert set(flyer['details'])=={'flights'}
    assert not set(flyer)&{'tripStatus','startDate','endDate','validUntil'}
    assert flyer['details']['flights'][0]==dict(direction='outbound',number='HY333',airline='Uzbekistan Airways',
                  updatedAt='2025-01-01T14:01:00Z',status='landed')
    assert set(flyer['details']['flights'][1])=={'number','direction','airline'}
    assert inbox(FLYER)[flyer['id']]==flyer
    for action in ('events','history','notifications'):
        call(action,FLYER,id=flyer['id'],access=policy('location','saveTemplate','notifications'),error='ACCESS_DENIED')
    call('template',FLYER,id=flyer['id'],purpose='save',revision=flyer['revision'],error='ACCESS_DENIED')
    point(flyer,error='ACCESS_DENIED')
    grant=policy('hotels','location',duration='week')
    stay=take(invite(7,grant),STAYER)
    assert 0 < stay['validUntil']-time.time()*1000 <= 7*86_400_000+1000
    assert stay['details']==dict(hotels=[dict(city='makkah',name='Al Safa')])
    point(stay,error='ACCESS_DENIED',batteryPercent=97)
    point(stay,error='INVALID_REQUEST',latitude=95)
    point(stay,error='INVALID_REQUEST',measuredAt=1)
    point(stay)
    visible=inbox(STAYER)[stay['id']]['details']
    assert set(visible)=={'hotels','location'} and visible['location']['latitude']==21.425
    assert 'batteryPercent' not in visible['location']
    assert inbox(FLYER)[flyer['id']]==flyer
    call('events',STAYER,id=flyer['id'],error='WRONG_RECIPIENT')
    # Another participant may share only their own point, not the reservation.
    personal=take(invite(6,policy('location','history','battery'),owner=MEMBER),FLYER)
    update(personal,policy('status','location'),owner=MEMBER,error='OWNER_REQUIRED')
    update(personal,policy('flights'),error='OWNER_REQUIRED')
    point(personal,owner=MEMBER,batteryPercent=62,latitude=21.50)
    point(personal,owner=MEMBER,batteryPercent=64,latitude=21.51,measuredAt=time.time_ns()//1_000_000+1)
    history=call('history',FLYER,id=personal['id'])['history']
    assert len(history)==2 and all('batteryPercent' not in x for x in history)
    individuals=inbox(FLYER)
    assert set(individuals)=={flyer['id'],personal['id']}
    assert individuals[flyer['id']]==flyer and individuals[personal['id']]['details']==dict(location=history[-1] | {'batteryPercent':64})
    assert inbox(STAYER)[stay['id']]['details']==visible
    print('PASS: independently verified adult subjects, disjoint flight/hotel/location grants, private previews')
    # A policy edit or pause withdraws all stale positions in the same mutation.
    local_pause=update(stay,policy('hotels','location',stop=True,duration='week'))
    assert local_pause['validUntil']==stay['validUntil']
    update(stay,grant,error='ACCESS_CHANGED')
    point(stay,error='ACCESS_CHANGED')
    point(local_pause,error='ACCESS_DENIED')
    assert inbox(STAYER)[stay['id']]['details']==stay['details']
    resumed=update(local_pause,grant)
    assert inbox(STAYER)[stay['id']]['details']==stay['details']
    point(resumed)
    paused=update(resumed,grant,paused=True)
    assert inbox(STAYER)[stay['id']]['paused'] and 'details' not in inbox(STAYER)[stay['id']]
    point(paused,error='ACCESS_DENIED')
    narrow=update(paused,policy('signals','checkIn'))
    assert 'details' not in inbox(STAYER)[stay['id']]
    call('revoke',SENDER,id=narrow['id'])
    assert not inbox(STAYER) and inbox(FLYER)[flyer['id']]==flyer
    print('PASS: expiry cap, stale edits, per-recipient pause, erasure, signals without location and isolated revocation')
    wide=policy('route','flights','nextEvents','notifications','total','breakdown','saveTemplate')
    newer=update(flyer,wide)
    itinerary=inbox(FLYER)[flyer['id']]
    fields=itinerary['details']
    assert set(fields)=={'route','flights','totalCents','events','breakdown','places'}
    assert fields['totalCents']==100000 and fields['breakdown']==[dict(code='flights',amountCents=65000)]
    assert [e['kind'] for e in fields['events']]==['departure','arrival']
    assert all(e['phase']=='next' for e in fields['events'])
    call('events',FLYER,id=flyer['id'],revision=flyer['revision'],error='ACCESS_CHANGED')
    for action in ('events','notifications'):
        assert call(action,FLYER,id=flyer['id'])[action]==fields['events']
    # Every export reauthorizes one purpose and one consent revision.
    def export(item,purpose='save',actor=FLYER,error=None,**extra):
        return call('template',actor,id=item['id'],purpose=purpose,revision=item['revision'],error=error,**extra)
    export(flyer,error='ACCESS_CHANGED')
    export(newer,actor=STAYER,error='WRONG_RECIPIENT')
    export(newer,actor=None,error='WRONG_RECIPIENT')
    export(newer,actor=FLYER,device=key(),error='INVALID_REQUEST')
    export(newer,access=wide,error='INVALID_REQUEST')
    export(newer,bookingID=SECOND,error='INVALID_REQUEST')
    export(newer,purpose='duplicate',error='INVALID_REQUEST')
    call('template',FLYER,id=newer['id'],purpose='save',error='ACCESS_CHANGED')
    call('template',FLYER,id=newer['id'],revision=newer['revision'],error='INVALID_REQUEST')
    result=export(newer)
    assert set(result)=={'ok','template','canRepeat'} and result['canRepeat'] is False
    template=result['template']
    assert set(template)=={'route','flights','nights'} and template['nights']==18
    assert not any(s in json.dumps(template) for s in ('PRIVATE','2025','At','status','Cents','Al Safa','location'))
    export(newer,'repeat',error='ACCESS_DENIED')
    repeat=update(newer,policy('hotels','repeatTrip'))
    assert export(repeat,'repeat')==dict(ok=True,canRepeat=True,template=dict(hotels=[dict(city='makkah',name='Al Safa')]))
    export(repeat,error='ACCESS_DENIED')
    for action in ('events','notifications'):
        call(action,FLYER,id=flyer['id'],error='ACCESS_DENIED')
    assert inbox(FLYER)[flyer['id']]['details']==dict(hotels=[dict(city='makkah',name='Al Safa')])
    print('PASS: event and notification scope, opaque prices, distinct save and repeat consent')

    empty=update(repeat,policy('status','total','saveTemplate','repeatTrip'))
    export(empty,error='TEMPLATE_EMPTY')
    export(empty,'repeat',error='TEMPLATE_EMPTY')
    allowed=policy('saveTemplate','repeatTrip','route','hotels','flights','transfers','guide','extras',
                   'location','battery','nextEvents','signals','notifications')
    both=update(empty,allowed)
    point(both,batteryPercent=65)
    call('signal',SENDER,id=both['id'],revision=both['revision'],kind='arrived')
    before=inbox(FLYER)[both['id']]
    assert not {'totalCents','breakdown'} & set(before['details'])
    assert set(before['details']) >= {'events','location','signal'}
    saved=export(both)
    assert saved==export(both,'repeat')==export(both)
    assert saved==dict(ok=True,canRepeat=True,template={
        'route':['TAS','JED','JED'],'nights':18,
        'flights':[
            dict(direction='outbound',number='HY333',airline='Uzbekistan Airways',origin='TAS',destination='JED'),
            dict(direction='inbound',number='XY234',airline='Flynas',origin='JED',destination='TAS')],
        'hotels':[dict(city='makkah',name='Al Safa',nights=4)],
        'transfers':['transfer'],'guide':True,'extras':['visa','esim']})
    assert before==inbox(FLYER)[both['id']]
    paused=update(both,allowed,paused=True)
    export(both,'repeat',error='ACCESS_CHANGED')
    export(paused,error='ACCESS_DENIED')
    export(paused,'repeat',error='ACCESS_DENIED')
    route=update(paused,policy('route','saveTemplate'))
    assert export(route)==dict(ok=True,canRepeat=False,template=dict(route=['TAS','JED','JED'],nights=18))
    export(route,'repeat',error='ACCESS_DENIED')
    call('revoke',SENDER,id=flyer['id'])
    export(route,error='ACCESS_DENIED')
    assert set(inbox(FLYER))=={personal['id']}
    call('revoke',MEMBER,id=personal['id'])
    assert not inbox(FLYER)
    print('PASS: read-only template exports, zero original price/data, stale, pause, forged, empty and revoked requests')
    # No silent acceptance of changed consent, anonymous upgrades never
    # restore the original wider policy or the previous location.
    forwarded=call('issue',SENDER,bookingID=TRAVEL,requestKey=key(),adult=True,access=wide)
    guest=key()
    fresh=update(forwarded['item'],policy('flights',duration='day'))
    call('issue',SENDER,bookingID=TRAVEL,requestKey=key(),replacing=fresh['id'],revision=1,adult=True,access=wide,error='ACCESS_CHANGED')
    call('issue',SENDER,bookingID=TRAVEL,requestKey=forwarded['code'],adult=True,access=wide,error='INVITE_USED')
    call('accept',device=guest,code=forwarded['code'],adult=True,revision=1,error='ACCESS_CHANGED')
    call('list',device=guest,error='SESSION_INVALID')
    pending=call('accept',device=guest,code=forwarded['code'],adult=True,revision=fresh['revision'])['item']
    assert not set(pending)&{'label','details','tripStatus','startDate','validUntil'}
    new=update(fresh,policy('hotels',duration='day'))
    assert new['validUntil']==fresh['validUntil']
    call('confirm',SENDER,id=pending['id'],revision=fresh['revision'],code=pending['verificationCode'],error='ACCESS_CHANGED')
    call('confirm',SENDER,id=pending['id'],revision=new['revision'],code=pending['verificationCode'])
    granted=call('list',device=guest)['received'][0]
    assert granted['details']==dict(hotels=[dict(city='makkah',name='Al Safa')])
    share=update(new,policy('route','saveTemplate','repeatTrip',duration='day'))
    anonymous=export(share,actor=None,device=guest)
    assert anonymous==dict(ok=True,canRepeat=True,template=dict(route=['TAS','JED','JED'],nights=18))
    granted=call('list',device=guest)['received'][0]
    call('upgrade',STAYER,guest)
    export(share,actor=None,device=guest,error='WRONG_RECIPIENT')
    assert export(share,'repeat',actor=STAYER)==anonymous
    call('list',device=guest,error='SESSION_INVALID')
    assert inbox(STAYER)[granted['id']]==granted
    call('leave',STAYER,id=granted['id'])
    export(share,actor=STAYER,error='ACCESS_DENIED')
    assert not inbox(STAYER)
    print('PASS: stale preview and confirmation, edited anonymous grant retained on upgrade, exit')

def exercise(base):
    url=base+'/api/package/family/invitations'
    def call(action,token=None,device=None,error=None,**body):
        headers={'Content-Type':'application/json'}
        if token:headers['Authorization']='Bearer '+token
        if device: headers['X-Family-Session']=device
        data=json.dumps(dict(action=action,**body)).encode()
        with open_local(Request(url,data=data,headers=headers),12) as r:
            result=json.load(r)
            assert 'no-store' in r.headers.get('Cache-Control','')
            if error:
                assert r.status>=400 and result.get('error')==error,(action,r.status,result.get('error'),error)
            else:
                assert r.status==200 and result.get('ok') is True,(action,r.status,result.get('error'))
            return result
    def issue(bid=FIRST,**kw):
        return call('issue',OWNER,bookingID=bid,requestKey=key(),adult=True,**kw)
    def inbox(device=None,token=None):
        return call('list',token,device)['received']
    def private(item):
        assert not set(item)&{'bookingID','tripStatus','startDate','endDate','owner_id','account_id','maskedContact'}
    def accept(inv,device=None,token=None,**kw):
        return call('accept',token,device,adult=True,code=inv['code'],**kw)
    call('preview',code=EXPIRED,error='INVITE_EXPIRED')
    call('issue',OTHER,bookingID=FIRST,requestKey=key(),adult=True,error='OWNER_REQUIRED')
    call('issue',OWNER,bookingID=FIRST,requestKey=key(),error='AGE_REQUIRED')
    issue('IUM-2099-CANCEL',error='OWNER_REQUIRED')
    issue('IUM-2099-OLD',error='OWNER_REQUIRED')
    x=issue()
    again=call('issue',OWNER,bookingID=FIRST,requestKey=x['code'],adult=True)
    assert x==again
    with open_local(Request(base+'/.well-known/apple-app-site-association'),5) as f:
        assert '/family/invite/*' in f.read().decode()
    with open_local(Request(base+'/family/invite/'+x['code']),5) as f:
        assert f.status==200 and f.headers['referrer-policy']=='no-referrer'
        assert 'iumrah://family/invite/' in f.read().decode()
    for _ in range(2):
        p=call('preview',code=x['code'])['item']
        private(p)
        assert p['state']=='issued' and 'verificationCode' not in p
    guest,stranger=key(),key()
    call('accept',device=guest,code=x['code'],adult=False,error='AGE_REQUIRED')
    call('list',device=guest,error='SESSION_INVALID')
    call('decline',code=x['code'])
    a=accept(x,guest)['item']
    assert a['state']=='pending' and len(a['verificationCode'])==6
    private(a)
    assert inbox(guest)==[a] and accept(x,guest)['item']==a
    accept(x,stranger,error='INVITE_USED')
    call('preview',device=stranger,code=x['code'],error='INVITE_USED')
    call('list',device=stranger,error='SESSION_INVALID')
    call('confirm',OTHER,id=a['id'],code=a['verificationCode'],error='OWNER_REQUIRED')
    bad='999999' if a['verificationCode']!='999999' else '111111'
    call('confirm',OWNER,id=a['id'],code=bad,error='WRONG_CODE')
    assert inbox(guest)==[a]
    call('confirm',OWNER,id=a['id'],code=a['verificationCode'])
    active=inbox(guest)[0]
    assert active['tripStatus']=='BOOKING_CONFIRMED' and active['startDate']=='2099-02-01'
    assert set(active)=={'id','sender','state','expiresAt','addressed','tripStatus','startDate','endDate','revision','access','paused','validUntil'}
    assert 'private' not in json.dumps(active)
    issue(replacing=a['id'],error='INVITE_USED')
    assert inbox(guest)==[active]
    private(call('preview',device=guest,code=x['code'])['item'])
    print('PASS: anonymous acceptance, preview, idempotency, expiry, ownership and verification')
    call('upgrade',key(),guest,error='ACCOUNT_REQUIRED')
    assert inbox(guest)==[active]
    call('upgrade',USER,guest)
    call('upgrade',USER,guest)
    call('upgrade',OTHER,guest,error='SESSION_CONFLICT')
    call('list',device=guest,error='SESSION_INVALID')
    assert inbox(token=USER)==[active] and inbox(token=OTHER)==[]
    call('revoke',USER,id=a['id'],error='OWNER_REQUIRED')
    call('revoke',OWNER,id=a['id'])
    assert inbox(token=USER)==[]
    accept(x,token=USER,error='INVITE_UNAVAILABLE')
    y=issue(contact='Test@Example.org')
    for token,expected in [(None,'required'),(OTHER,'mismatch'),(USER,'verified')]:
        p=call('preview',token,code=y['code'])['item']
        assert p['match']==expected
        private(p)
    accept(y,key(),error='VERIFIED_CONTACT_REQUIRED')
    accept(y,token=OTHER,error='WRONG_RECIPIENT')
    call('decline',OTHER,code=y['code'],error='WRONG_RECIPIENT')
    assert accept(y,token=USER)['item']['state']=='active'
    z=issue(SECOND,contact='+998901234567')
    call('decline',OTHER,code=z['code'])
    accept(z,token=OTHER,error='INVITE_UNAVAILABLE')
    z=issue(SECOND,contact='+998901234567',replacing=z['item']['id'])
    phone=accept(z,token=OTHER)['item']
    assert phone['state']=='active' and phone['addressed']
    call('leave',OTHER,id=phone['id'])
    assert not inbox(token=OTHER)
    print('PASS: existing account activation, email, phone, decline, leave, revoke')
    w=issue(SECOND)
    v=issue(SECOND,replacing=w['item']['id'])
    accept(w,key(),error='INVITE_UNAVAILABLE')
    d=key()
    pending=accept(v,d)['item']
    call('upgrade',USER,d)
    assert len(inbox(token=USER))==2
    call('confirm',OWNER,id=pending['id'],code=pending['verificationCode'])
    assert len([r for r in inbox(token=USER) if r['state']=='active'])==2
    call('list',device=d,error='SESSION_INVALID')
    q=issue()
    def race(k):
        with open_local(Request(url,data=json.dumps({'action':'accept','code':q['code'],'adult':True}).encode(),
          headers={'Content-Type':'application/json','X-Family-Session':k}),12) as f:
            return (f.status,json.load(f),k)
    with ThreadPoolExecutor(2) as pool: results=list(pool.map(race,[key(),key()]))
    assert sorted(x[0] for x in results)==[200,409],[x[0] for x in results]
    _,answer,winner=next(x for x in results if x[0]==200)
    call('upgrade',USER,winner)
    assert len(inbox(token=USER))==2 and all(r['state']=='active' for r in inbox(token=USER))
    print('PASS: reissue, cross-installation merge, concurrent acceptance and duplicate grants')

    permissions_test(call)
    from test_family_care import verify_family_care
    verify_family_care(call, OWNER, OTHER, SECOND)
    from test_family_home import verify_home
    verify_home(call)

def main():
    with tempfile.TemporaryDirectory() as folder:
        tmp=Path(folder)
        env=local_env(tmp)
        state=tmp/'state'
        config=ROOT/('.family-'+uuid.uuid4().hex+'.generated.json')
        cfg=json.loads((ROOT/'wrangler.json').read_text())
        cfg.pop('build')
        cfg['vars']={'KEPLER_CLIENT_MODE':'rust-v1','KEPLER_CLIENT_HOST':'127.0.0.1','KEPLER_IDENTITY_PROVIDER_MODE':'live-v1'}
        cfg['d1_databases']=[{'binding':name+'_DB','database_name':'ios-'+name.lower(),'database_id':str(uuid.uuid4())} for name in EXTRA]
        config.write_text(json.dumps(cfg))
        try:
            for name in EXTRA:
                ddl=seed(name)
                with sqlite3.connect(':memory:') as conn: conn.executescript(ddl)
                f=tmp/(name+'.sql')
                f.write_text(ddl)
                subprocess.run(['wrangler','d1','execute','ios-'+name.lower(),'--local','--config',str(config),'--persist-to',str(state),'--file',str(f)],cwd=ROOT,env=env,check=True,stdout=subprocess.DEVNULL,timeout=90)
            with local_worker(ROOT,config,state,env,free_port(),tmp/'worker.log',client=True) as base:
                exercise(base)
                if len(sys.argv)==3 and sys.argv[1]=='--swift':
                    payload=json.dumps(dict(port=base.rsplit(':',1)[1],owner=OWNER,other=OTHER,sender=SENDER,travel=TRAVEL))
                    subprocess.run([sys.argv[2]],text=True,input=payload,check=True,timeout=65)
        finally: config.unlink(missing_ok=True)
if __name__=='__main__': main()
