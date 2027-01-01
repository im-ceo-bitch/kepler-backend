"""Exercise the Rust locator in a local Worker with ephemeral D1 databases."""
from pathlib import Path
from urllib.request import Request
from concurrent.futures import ThreadPoolExecutor
import json, sqlite3, subprocess, tempfile, time, uuid

from local_runtime import free_port, local_env, local_worker, open_local
from smoke_client_runtime import ROOT, EXTRA
from test_family_access import seed, key, SENDER, MEMBER, FLYER, STAYER, TRAVEL


def now():
    return time.time_ns() // 1_000_000


def fixture(tag):
    if tag == 'HOTELS':
        return """
        INSERT INTO hotels(id,slug,name,city,status,latitude,longitude)
        VALUES('internal','private','Al Safa','Makkah','published',21.423,39.824);
        INSERT INTO iumrah_client_account_phones VALUES(4,'+998901234568','PRIVATE','2026','2026');
        INSERT INTO iumrah_client_account_phones VALUES(5,'+998901234569','PRIVATE','','2026');
        """
    if tag == 'BOOKINGS':
        return f"""
        UPDATE bookings SET payload_json=json_set(payload_json,
            '$.selection.makkahHotelId','internal','$.stay.madinahNights',5)
        WHERE id='{TRAVEL}';"""
    return ''


def exercise(base):
    def call(action, actor=SENDER, device=None, error=None, **body):
        headers={'Content-Type':'application/json'}
        if actor:
            headers['Authorization']='Bearer '+actor
        if device:
            headers['X-Family-Session']=device
        data=json.dumps(dict(action=action,**body)).encode()
        with open_local(Request(base+'/api/package/family/invitations',data=data,headers=headers),12) as r:
            result=json.load(r)
            assert 'no-store' in r.headers.get('Cache-Control','')
            assert not any(k in json.dumps(result) for k in ('PRIVATE','internal','key_hash','place_hash','fingerprint'))
            if error:
                assert r.status>=400 and result.get('error')==error,(action,r.status,result,error)
            else:
                assert r.status==200 and result.get('ok') is True,(action,r.status,result)
            return result

    def grant(rights):
        return dict(duration='day',rights=rights)

    def connect(actor, rights, owner=SENDER):
        offer=call('issue',owner,requestKey=key(),adult=True,bookingID=TRAVEL,
                   contact=f'user{6 if actor==FLYER else 7}@example.org',access=grant(rights))
        invitation=call('preview',actor,code=offer['code'])['item']
        assert 'details' not in invitation and 'locationUntil' not in invitation
        item=call('accept',actor,code=offer['code'],adult=True,revision=1)['item']
        return dict(id=item['id'],revision=item['revision'])

    def read(link,actor=FLYER):
        group='sent' if actor==SENDER else 'received'
        return next(i for i in call('list',actor)[group] if i['id']==link['id'])

    def pos(link,session=None,lat=21.423,lon=39.824,accuracy=11,**extra):
        fields=dict(**link,latitude=lat,longitude=lon,accuracyMeters=accuracy,measuredAt=now())
        if session:
            fields['requestKey']=session
        return call('position',**(fields | extra))

    full=['location','history','battery','arrivals','route','flights','hotels','refreshLocation',
          'call','checkIn','signals']
    a=connect(FLYER,full)
    b=connect(STAYER,['location','refreshLocation','arrivals'])
    m=connect(FLYER,['message','signals','checkIn'],MEMBER)
    assert 'details' not in read(m)
    assert 'details' not in read(b,STAYER)
    details=read(a)['details']
    assert details['phone']=='+998901234568'
    assert 'location' not in details and 'arrivals' not in details
    assert {(p['kind'],p['code']) for p in details['places']}=={
        ('airport','TAS'),('airport','JED'),('city','makkah'),('city','madinah'),('hotel','makkah')}
    hotel=next(p for p in details['places'] if p['kind']=='hotel')
    assert hotel['latitude']==21.423 and hotel['name']=='Al Safa'
    print('PASS authorized plans, exact published hotel, verified sender phone and data minimization')

    until=now()+86_400_000
    first,second=key(),key()
    start=dict(**a,requestKey=first,until=until)
    call('startLocation',FLYER,**start,error='OWNER_REQUIRED')
    call('startLocation',**start,latitude=21,error='INVALID_REQUEST')
    call('startLocation',**(start | dict(until=until+120_000)),error='INVALID_REQUEST')
    call('startLocation',MEMBER,**m,requestKey=key(),until=until,error='ACCESS_DENIED')
    assert 'locationUntil' not in read(a)
    with ThreadPoolExecutor(2) as pool:
        responses=list(pool.map(lambda _:call('startLocation',**start),range(2)))
    assert responses[0]==responses[1]
    deadline=responses[0]['locationUntil']
    assert now()<deadline<until and read(a,SENDER)['locationUntil']==deadline
    assert read(a)['locationUntil']==deadline and 'location' not in read(a)['details']
    call('startLocation',**a,requestKey=key(),until=until,error='ACCESS_CHANGED')
    call('startLocation',**b,requestKey=second,until=until)
    pos(a,second,error='ACCESS_CHANGED')
    pos(b,first,error='ACCESS_CHANGED')
    pos(a,first,measuredAt=now()-20_000,error='ACCESS_CHANGED')
    pos(b,second,batteryPercent=88,error='ACCESS_DENIED')
    print('PASS explicit start, concurrent retries, separate keys, grant deadline cap and stale fixes')

    call('ask',STAYER,**a,kind='refresh',error='WRONG_RECIPIENT')
    call('ask',STAYER,**b,kind='checkIn',error='ACCESS_DENIED')
    call('ask',FLYER,**a,kind='refresh')
    call('ask',FLYER,**a,kind='checkIn')
    call('ask',FLYER,**a,kind='refresh',error='RATE_LIMITED')
    assert 'requests' not in read(a) and 'signal' not in read(a)['details']
    requests=read(a,SENDER)['requests']
    assert {r['kind'] for r in requests}=={'checkIn','refresh'}
    call('acknowledge',**a,kind='refresh',at=1)
    assert read(a,SENDER)['requests']==requests
    pos(a,first,accuracy=450,batteryPercent=70)
    assert 'arrivals' not in read(a)['details']
    assert [r['kind'] for r in read(a,SENDER)['requests']]==['checkIn']
    assert 'signal' not in read(a)['details']
    call('signal',**a,kind='help')
    assert read(a)['details']['signal']['kind']=='help' and 'requests' not in read(a,SENDER)
    call('ask',STAYER,**b,kind='refresh')
    request=read(b,SENDER)['requests'][0]
    for _ in range(2):
        call('acknowledge',**b,**request)
    assert 'requests' not in read(b,SENDER)
    call('ask',STAYER,**b,kind='refresh',error='RATE_LIMITED')
    print('PASS consent, throttling, late dismissal, manual help and no automatic safety response')

    pos(a,first,batteryPercent=65)
    near=read(a)['details']['arrivals']
    assert {(e['kind'],e['code']) for e in near}=={('hotel','makkah'),('city','makkah')}
    pos(a,first,batteryPercent=64)
    assert read(a)['details']['arrivals']==near
    pos(a,first,21.6796,39.1565,batteryPercent=63)
    pos(a,first,24.4672,39.6111,batteryPercent=62)
    pos(b,second)
    pos(b,second,24.4672,39.6111)
    present=read(a)['details']
    assert {(e['kind'],e['code']) for e in present['arrivals']}=={
        ('city','madinah'),('city','makkah'),('airport','JED'),('hotel','makkah')}
    assert present['location']['batteryPercent']==62
    assert set(read(b,STAYER)['details'])=={'location'}
    assert 'batteryPercent' not in read(b,STAYER)['details']['location']
    history=call('history',FLYER,**a)['history']
    assert len(history)==5 and all('batteryPercent' not in p for p in history)
    assert [p['measuredAt'] for p in history]==sorted({p['measuredAt'] for p in history})
    assert call('history',FLYER,id=a['id'])['history']==history
    call('history',STAYER,**b,error='ACCESS_DENIED')
    call('history',STAYER,**a,error='WRONG_RECIPIENT')
    print('PASS airport, two cities and hotel proximity, coarse-fix exclusion, deduplication and separated history')

    call('stopLocation',STAYER,**a,requestKey=first,error='OWNER_REQUIRED')
    call('stopLocation',**a,requestKey=second)
    assert read(a)['locationUntil']==deadline
    for _ in range(2):
        call('stopLocation',**a,requestKey=first)
    assert 'locationUntil' not in read(a)
    assert not {'location','arrivals'} & set(read(a)['details'])
    assert not call('history',FLYER,**a)['history']
    assert read(a)['details']['signal']['kind']=='help'
    assert 'location' in read(b,STAYER)['details']
    pos(a,first,error='ACCESS_CHANGED')
    call('startLocation',**start,error='ACCESS_CHANGED')
    late=key()
    call('stopLocation',**a,requestKey=late)
    call('startLocation',**a,requestKey=late,until=until,error='ACCESS_CHANGED')
    newer=key()
    new_deadline=call('startLocation',**a,requestKey=newer,until=until)['locationUntil']
    assert new_deadline!=deadline
    call('stopLocation',**a,until=deadline)
    assert read(a)['locationUntil']==new_deadline
    call('stopLocation',**a,until=new_deadline)
    assert 'locationUntil' not in read(a)
    print('PASS explicit deletion, stale stop isolation, stop before start and second-device stop')

    # Short sessions use the same SQL path as 1/8/24-hour sessions.
    k=key()
    end=now()+1_000
    call('startLocation',**a,requestKey=k,until=end)
    pos(a,k)
    time.sleep(max(0, (end-now())/1000)+0.05)
    assert 'locationUntil' not in read(a) and 'location' not in read(a)['details']
    assert 'arrivals' not in read(a)['details'] and not call('history',FLYER,**a)['history']
    pos(a,k,error='ACCESS_CHANGED')
    pos(a)
    assert len(call('history',FLYER,**a)['history'])==1
    assert 'locationUntil' not in read(a)
    k=key()
    call('startLocation',**a,requestKey=k,until=until)
    pos(a,k)
    call('update',**a,access=grant(full)|dict(locationPaused=True),paused=False)
    assert 'locationUntil' not in read(a)
    assert not set(read(a)['details']) & {'location','arrivals'}
    pos(a,k,error='ACCESS_CHANGED')
    call('history',FLYER,**a,error='ACCESS_CHANGED')
    call('ask',FLYER,id=a['id'],revision=2,kind='refresh',error='ACCESS_DENIED')
    call('revoke',id=b['id'])
    assert call('list',STAYER)['received']==[]
    pos(b,second,error='ACCESS_DENIED')
    call('revoke',id=a['id'])
    print('PASS expiry, stale publisher after pause, revoked audience and history erasure')

    guest=key()
    rights=['location','history','refreshLocation','signals','checkIn','message']
    offer=call('issue',requestKey=key(),adult=True,bookingID=TRAVEL,access=grant(rights))
    pending=call('accept',None,device=guest,adult=True,code=offer['code'],revision=1)['item']
    link=dict(id=pending['id'],revision=1)
    call('ask',None,device=guest,**link,kind='checkIn',error='ACCESS_DENIED')
    call('confirm',**link,code=pending['verificationCode'])
    call('ask',None,device=guest,**link,kind='checkIn')
    call('startLocation',**link,requestKey=k,until=until)
    pos(link,k)
    assert len(call('history',None,device=guest,**link)['history'])==1
    call('upgrade',STAYER,device=guest)
    call('history',None,device=guest,**link,error='WRONG_RECIPIENT')
    assert len(call('history',STAYER,**link)['history'])==1
    call('leave',STAYER,id=link['id'])
    print('PASS unconfirmed invitation, guest request, upgrade, old device retirement and leave')


def main():
    with tempfile.TemporaryDirectory(prefix='family-locator-') as directory:
        tmp=Path(directory)
        env=local_env(tmp)
        state=tmp/'state'
        cfg=json.loads((ROOT/'wrangler.json').read_text())
        cfg.pop('build')
        cfg['vars']=dict(KEPLER_CLIENT_MODE='rust-v1',KEPLER_CLIENT_HOST='127.0.0.1',
                         KEPLER_IDENTITY_PROVIDER_MODE='live-v1')
        cfg['d1_databases']=[dict(binding=name+'_DB',database_name='locator-'+name.lower(),
                                  database_id=str(uuid.uuid4())) for name in EXTRA]
        config=ROOT/('.family-locator-'+uuid.uuid4().hex+'.generated.json')
        config.write_text(json.dumps(cfg))
        try:
            for name in EXTRA:
                ddl=seed(name)+fixture(name)
                f=tmp/(name+'.sql')
                f.write_text(ddl)
                subprocess.run(['wrangler','d1','execute','locator-'+name.lower(),'--local','--config',
                                str(config),'--persist-to',str(state),'--file',str(f)],
                               cwd=ROOT,env=env,check=True,stdout=subprocess.DEVNULL,timeout=90)
            with local_worker(ROOT,config,state,env,free_port(),tmp/'worker.log',client=True) as base:
                exercise(base)
            verified=False
            for f in state.rglob('*.sqlite'):
                with sqlite3.connect(f.as_uri()+'?mode=ro',uri=True) as db:
                    if db.execute("SELECT 1 FROM sqlite_schema WHERE name='family_streams_v6'").fetchone():
                        for table in ('family_points_v3','family_streams_v6','family_stops_v6',
                                      'family_requests_v6','family_arrivals_v6'):
                            sql=f"""SELECT COUNT(*) FROM {table} x JOIN family_invitations_v2 i ON i.id=x.invitation_id
                                    WHERE i.booking_id=?"""
                            assert db.execute(sql,(TRAVEL,)).fetchone()==(0,),table
                        verified=True
            assert verified
            print('PASS physical erasure from the local D1 database')
        finally:
            config.unlink(missing_ok=True)


if __name__=='__main__':
    main()
