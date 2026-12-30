"""Real local Worker, two owner sessions, separate supplier and a synthetic traveler."""
import time
from uuid import uuid4
from master03_sale_smoke import JPEG
import master03_portal_smoke


def key():
    return str(uuid4())


def exercise(call, org, a, phone, other, seller, supplier, *, isolated=False):
    def read(path, actor=a):
        return call('GET',path,headers=actor)

    def plan(kind, **model):
        data=dict(model, id=key().upper(), revision=0, updatedAt=now, archived=False)
        return call('PUT', org+'/planning/'+kind+'/'+data['id'],dict(plan=data,expectedRevision=0),a)['plan']

    if isolated:
        call('POST','/__test/pay09',dict(mode='reset',org=org.split('/')[-1],supplier=supplier))
    now=int(time.time())-978307200
    product=plan('product',name='Managed 10',category='Comfort',source='mixed',origin='Tashkent',
        makkahNights=2,madinahNights=1,flightPlan='Flights',makkahHotelPlan='One',madinahHotelPlan='Two',
        transportPlan='Bus',visaPlan='Visa',guidePlan='Meeting',inclusions='Guide',mealPlan='Lunch',
        ziyaratPlan='Visit',conditions='Group agreement',currency='USD',targetPrice='1500')
    rooms=dict(single=0,twin=25,triple=0,quad=0)
    dep=plan('departure',name='Full service',product=product,startDate=now+86400*180,endDate=now+86400*184,
        salesDeadline=now+86400*165,minimum=1,maximum=50,targetPrice='1500',flightResource='Trip',
        hotelResource='Rooms',transferResource='Bus',visaResource='Visa',guideResource='Guide',
        responsibleRole='Operator',directSales=True,
        capacityPlan=dict(makkah=rooms,madinah=rooms,vehicles=[dict(id=key(),count=1,seats=50)],flightSeats=50,returnSeats=50))['id']
    path=org+'/departures/'+dep
    api=path+'/fulfillment'
    close=org+'/departure-close/'+dep
    data=read(path)
    owner=next(m for m in data['members'] if m['role']=='owner')
    day=data['departure']['startDay']
    group=key()
    kinds=['flight','hotel','visa','transfer','guide','meal','ziyarat']
    tasks=[dict(id=key(),title=k,route='iumrah',component=k,dueDay=day-2,serviceDay=day,
        status='done',assigneeID=owner['id'],memberToken=owner['token'],groupID=group,assignmentValid=True) for k in kinds]
    call('PUT',path,dict(expectedRevision=0,planRevision=1,mode='iumrah',budgetMinor=30000000,currency='USD',
        groups=[dict(id=group,name='Team 10',seats=50)],tasks=tasks),a)
    call('GET',api,headers=other,status=403)
    call('GET',api,headers=seller,status=403)
    initial=read(api)
    assert len(initial['services'])==7 and not initial['ready']
    assert all(not s['confirmed'] and s['assignee'] for s in initial['services'])
    def execute(action,snapshot,status=200,**kwargs):
        cmd=dict(id=key(),witness=snapshot['witness'],action=action,**kwargs)
        d=call('POST',api,cmd,a,status=status)
        if status==200:
            again=call('POST',api,cmd,phone)
            assert again['witness']==d['witness']
            call('POST',api,dict(cmd,action='limit',limitMinor=25) if action!='approve' else dict(cmd,orderID=key()),phone,status=409)
        return d
    execute('limit',initial,409,limitMinor=30000001)
    cap=execute('limit',initial,limitMinor=100)
    execute('limit',initial,409,limitMinor=500)
    roots=org+'/active-sales'
    inventory=next(i for i in read(roots+'/inventory')['items'] if i['groupID']==dep)
    sale=call('POST',roots,dict(id=key(),groupID=dep,groupRevision=inventory['groupRevision'],party=1),a)['sale']
    sale_path=roots+'/'+sale['id']
    contact=dict(name='Sample Family',phone='+998901234567',backupPhone='+998901234568',
       email='managed@example.invalid',channels=['sms'],notificationConsent=True)
    person=call('PUT',sale_path+'/contact',dict(expectedRevision=sale['revision'],contact=contact),phone)
    fields=dict(firstName='Sample',lastName='Guest',passport='DEMO12345',nationality='UZB',sex='M',
                birth='1985-03-10',expiry='2036-02-18',verified=True)
    person=call('PUT',sale_path+'/travelers/1',dict(expectedRevision=person['sale']['revision'],fields=fields,
                consent=True,pages=[JPEG],scanConsent=True,retentionDays=30),a)
    person=master03_portal_smoke.verify(call,sale_path,a,person)
    call('PUT',sale_path+'/reserve',dict(expectedRevision=person['sale']['revision']),phone)
    journey=org+'/journey/'+dep
    def update(part,status=200,**data):
        rev=read(journey+'/page/0')['revision']
        return call('PUT',journey+part,dict(data,expectedRevision=rev),a,status=status)
    update('/group/'+group,bus='Bus 10',meeting='Gate A',meetingAt=day*86400+3600,program='Arrival',
           guideName='Test Guide',guidePhone='+998900000001',guideConsent=True)
    update('/person/'+sale['id']+'/1',makkahHotel='One',makkahRoom='101',madinahHotel='Two',
           madinahRoom='201',groupID=group,sharePhone=False)
    doc='/document/'+sale['id']+'/1/'
    proof=dict(name='Sample Guest',verified=True,pages=[JPEG])
    update(doc+'ticket',409,**proof)
    blocked=read(close)
    assert blocked['blockers'] and blocked['mode']=='iumrah'
    call('POST',close,dict(id=key(),action='gather',revision=blocked['revision'],stamp=blocked['stamp'],note='Too early'),a,status=409)
    print('PASS Master 10 task completion alone authorizes neither assembly nor personal ticket')
    buyer=org+'/supply'
    vendor='/api/business/v1/organizations/'+supplier+'/supply'
    def add(k,price,deposit=0,suffix=''):
        unit='room_night' if k=='hotel' else 'person' if k in ('flight','visa') else 'group'
        listing=dict(id=key(),revision=0,component=k,code='M10-'+k.upper()+suffix,title='Group '+k,unit=unit,currency='USD',
          capacity=50,tariffMinor=price,startDay=day,endDay=day+5,releaseDays=3,paymentDays=7,
          cancelDays=200 if k=='guide' else 4,depositBps=deposit,holdMinutes=60,published=True,archived=False,exceptions=[])
        stock=call('POST',vendor+'/catalog',listing,seller)['stock']
        spec=dict(departure=dep,groupID=group,quantity=1,component=k,source='catalog',startDay=day,
            endDay=day+2 if k=='hotel' else day,listingID=stock['id'],listingRevision=1)
        q=call('POST',buyer+'/preview',spec,a)['quote']
        item=call('POST',buyer,dict(id=key(),action='request' if k=='hotel' else 'hold',spec=spec,token=q['token']),a)['order']
        if k=='hotel':
            item=call('POST',vendor+'/'+item['id'],dict(id=key(),revision=1,action='quote',tariffMinor=price+300),seller)['order']
        return item
    held={k:add(k,1000,10000 if k=='visa' else 0) for k in kinds}
    costly=add('transfer',10000000,10000,'-LARGE')
    def lines(d):
        return {o['id']:o for s in d['services'] for o in s['orders']}
    def line(d,k):
        return lines(d)[held[k]['id']]
    current=read(api)
    assert all(o['issue']=='limit' for o in lines(current).values()),[o['issue'] for o in lines(current).values()]
    call('POST',buyer+'/'+held['flight']['id'],dict(id=key(),revision=1,action='submit'),a,status=409)
    snap=execute('limit',current,limitMinor=20000000)
    assert line(snap,'hotel')['issue']=='price' and line(snap,'guide')['issue']=='cancellation'
    assert lines(snap)[costly['id']]['issue']=='funds'
    first=execute('run',snap)
    assert line(first,'flight')['status']=='pending' and line(first,'hotel')['status']=='quoted'
    def confirm(k):
        item=read(vendor+'/'+held[k]['id'],seller)['order']
        call('POST',vendor+'/'+item['id'],dict(id=key(),revision=item['revision'],action='confirm',reference='OK-'+k),seller)
    confirm('flight')
    current=read(api)
    assert line(current,'flight')['reference']=='OK-flight' and not current['ready']
    assert line(current,'hotel')['issue']=='price'
    for k in ['hotel','guide']:
        current=execute('approve',current,orderID=held[k]['id'])
    current=execute('run',current)
    assert line(current,'flight')['status']=='confirmed'
    assert lines(current)[costly['id']]['status']=='held'
    call('POST',buyer+'/'+costly['id'],dict(id=key(),revision=1,action='cancel'),a)
    print('PASS Master 10 cap, lost/repeated response, higher hotel price, cancellation terms and shortage preserve issued flight')
    for k in kinds[1:]:
        confirm(k)
    current=read(api)
    assert not current['ready'] and all(s['confirmed'] for s in current['services'])
    versions={k:update(doc+k,**proof)['revision'] for k in ['ticket','voucher','visa']}
    before=read(api,phone)
    assert not before['ready'] and line(before,'visa')['issue']=='deposit'
    pay=org+'/payables'
    def send(action,**args):
        command=dict(id=key(),action=action,revision=read(pay)['revision'],**args)
        answer=call('POST',pay,command,a)
        assert call('POST',pay,command,phone)['revision']==answer['revision']
        return command['id']
    visa=held['visa']['id']
    send('invoice',orderIDs=[visa],number='M10-VISA',dueDay=day-7,channel='kepler')
    transfer=send('pay',supplier=supplier,channel='kepler',account='bank',amountMinor=1000,feeMinor=10,
                  recipient='hotel-09',allocations=[dict(orderID=visa,amountMinor=1000)])
    reserved=read(api,phone)
    assert not reserved['ready'] and line(reserved,'visa')['issue']=='payment'
    statement=call('POST','/__test/pay09',dict(mode='debit'))['statementID']
    send('reconcile',paymentID=transfer,statementID=statement)
    done=read(api,phone)
    assert line(done,'visa')['paidMinor']==1000 and done['bankMinor']==before['bankMinor']-1010
    print('PASS Master 10 deposit blocks readiness through reservation and unlocks only after matching payment and fee')
    assert done['ready'] and all(o['issue']=='ready' for o in lines(done).values())
    assert done['committedMinor']==9999 and done['assigned']==done['people']==1
    report=read(close)
    assert not report['blockers'],report['blockers']
    assembling=call('POST',close,dict(id=key(),action='gather',revision=report['revision'],stamp=report['stamp'],note='All services'),a)
    assert assembling['phase']=='gathering'
    regroup=call('POST',close,dict(id=key(),action='regroup',revision=assembling['revision'],stamp=assembling['stamp'],note='Room change'),a)
    assert regroup['phase']=='planned'
    flight=line(done,'flight')['id']
    booked=read(buyer+'/'+flight)['order']
    call('POST',buyer+'/'+flight,dict(id=key(),revision=booked['revision'],action='cancel'),a)
    assert not read(api)['ready']
    call('GET',journey+doc+'ticket/'+str(versions['ticket']),headers=phone,status=404)
    assert read(journey+doc+'visa/'+str(versions['visa']),phone)['pdf']
    print('PASS Master 10 approved seven services, verified individual PDFs, assembly, return to preparation and isolated revocation')
