"""Local Business HTTP test using two owner devices and a separate hotel organization."""
import time
import uuid


def exercise(call, org, a, phone, other, hotel, hotel_org):
    def ident():
        return str(uuid.uuid4())

    def put(kind, model):
        path = org + '/planning/' + kind + '/' + model['id']
        return call('PUT', path, dict(plan=model, expectedRevision=model['revision']), a)['plan']

    now = int(time.time()) - 978307200
    product = put('product', dict(
        id=ident().upper(), revision=0, updatedAt=now, archived=False, name='Hybrid 09',
        category='Comfort', source='mixed', origin='Tashkent', makkahNights=9, madinahNights=4,
        flightPlan='Group flight', makkahHotelPlan='Makkah', madinahHotelPlan='Madinah',
        transportPlan='Bus', visaPlan='Visa', guidePlan='Meeting', inclusions='Guide',
        mealPlan='Breakfast', conditions='Contract', currency='USD', targetPrice='1500'))
    path = org + '/departures'
    room = dict(single=0, twin=25, triple=0, quad=0)

    def departure(days):
        return put('departure', dict(
            id=ident().upper(), revision=0, updatedAt=now, archived=False, product=product,
            name='Hybrid 09 ' + str(days), startDate=now + 86400 * days, endDate=now + 86400 * (days+14),
            salesDeadline=now + 86400 * (days-10), minimum=10, maximum=50, targetPrice='1500',
            flightResource='Flight', hotelResource='Rooms', transferResource='Bus', visaResource='Visa',
            guideResource='Guide', responsibleRole='Operator', directSales=True,
            capacityPlan=dict(makkah=room, madinah=room, vehicles=[dict(id=ident(),count=1,seats=50)],
                              flightSeats=50, returnSeats=50)))

    def command(day, amount, member):
        groups = [dict(id=ident(), name=name, seats=25) for name in ['One', 'Two']]
        def task(who, part, route, group):
            return dict(id=ident(), title=part, route=route, component=part, dueDay=day-7,
                        serviceDay=day, status='todo', assigneeID=who['id'], memberToken=who['token'],
                        groupID=group['id'], assignmentValid=True)
        return dict(expectedRevision=0, planRevision=1, mode='hybrid', budgetMinor=amount, currency='USD',
                    groups=groups, tasks=[task(member, 'flight', 'manual', groups[0]),
                                           task(owner, 'hotel', 'iumrah', groups[1])])

    vendor='/api/business/v1/organizations/'+hotel_org+'/supply'
    api=org+'/payables'
    buyer=org+'/supply'
    def call09(mode,**params):
        return call('POST','/__test/pay09',dict(mode=mode,**params))
    call09('reset',org=org.split('/')[-1],supplier=hotel_org)
    def orders(days):
        dep=departure(days)
        url=path+'/'+dep['id']
        data=call('GET',url,headers=a)
        nonlocal owner
        owner=next(m for m in data['members'] if m['role']=='owner')
        day=data['departure']['startDay']
        saved=call('PUT',url,command(day,300000,owner),a)
        return dep['id'],day,[x['id'] for x in saved['groups']]
    owner=None
    trips=[orders(140),orders(146)]
    day=trips[0][1]
    stock=dict(id=ident(),revision=0,component='hotel',code='M09-ROOM',title='Hotel 09',unit='room_night',
               currency='USD',capacity=40,tariffMinor=20000,startDay=day,endDay=day+15,releaseDays=3,
               paymentDays=7,cancelDays=4,depositBps=2500,holdMinutes=30,published=True,archived=False,exceptions=[])
    listed=call('POST',vendor+'/catalog',stock,hotel)['stock']
    def supply(action,spec,**values):
        quote=call('POST',buyer+'/preview',spec,a)['quote']
        return call('POST',buyer,dict(id=ident(),action=action,spec=spec,token=quote['token'],**values),a)['order']
    flight=supply('record',dict(departure=trips[0][0],startDay=day,endDay=day,groupID=trips[0][2][0],quantity=1,
                 component='flight',source='manual',manualName='Manual Airline',manualUnit='person',
                 manualTariffMinor=15000,manualCurrency='USD'),reference='Air-ticket-09')
    hotels=[]
    for dep,day,groups in trips:
        o=supply('hold',dict(departure=dep,groupID=groups[1],quantity=1,component='hotel',source='catalog',
                              startDay=day,endDay=day,listingID=listed['id'],listingRevision=1))
        sent=call('POST',buyer+'/'+o['id'],dict(id=ident(),revision=o['revision'],action='submit'),a)['order']
        confirmed=call('POST',vendor+'/'+o['id'],dict(id=ident(),revision=sent['revision'],action='confirm',
                                                     reference='ROOM-'+o['id']),hotel)['order']
        assert confirmed['quote']['totalMinor']==20000 and confirmed['quote']['depositMinor']==5000
        hotels.append(o['id'])
    def read():
        book=call('GET',api,headers=phone)
        assert '_pin' not in str(book) and 'fixture-09-secret' not in str(book)
        return book
    call('GET',api,headers=other,status=403)
    call('GET',api,headers=hotel,status=403)
    start=read()
    def submit(action,expect=200,**values):
        cmd=dict(id=ident(),revision=read()['revision'],action=action,**values)
        r=call('POST',api,cmd,a,status=expect)
        if expect==200:
            replay=call('POST',api,cmd,phone)
            assert replay['revision']==r['revision'] and replay['bankMinor']==r['bankMinor']
        return cmd['id'],r
    def share(order,n):
        return dict(orderID=order,amountMinor=n)
    today=(start['now']+10800)//86400
    ticket=next(x for x in start['orders'] if x['id']==flight['id'])
    initial=call('GET',org+'/finance',headers=a)['totals']
    submit('invoice',409,orderIDs=[flight['id'],hotels[0]],number='Wrong',dueDay=today,channel='manual')
    submit('invoice',orderIDs=[flight['id']],number='TICKET',dueDay=today,channel='manual')
    pay=dict(supplier=ticket['supplier'],channel='manual',account='bank',amountMinor=15000,feeMinor=0,
             recipient=ticket['supplierName'],reference='Flight-09',allocations=[share(flight['id'],15000)])
    submit('pay',422,**dict(pay,recipient='Redirected'))
    _,book=submit('pay',**pay)
    assert book['bankMinor']==start['bankMinor']-15000
    submit('pay',409,**pay)
    assert call09('inspect')['counts']['obligate']==0
    print('PASS Master 09 direct flight paid once, no partner command')
    args=dict(supplier=hotel_org,channel='kepler',account='bank',amountMinor=10000,feeMinor=100,
              recipient='hotel-09',allocations=[])
    submit('pay',422,**dict(args,feeMinor=99))
    call09('loseReserve')
    advance,p=submit('pay',**args)
    assert p['payments'][0]['status']=='preparing'
    assert p['bankMinor']==book['bankMinor']-10100
    _,p=submit('retry',paymentID=advance)
    assert p['payments'][0]['status']=='reserved',call09('inspect')
    call09('unknown')
    submit('reconcile',409,paymentID=advance,statementID=ident())
    bad=call09('mismatch')
    submit('reconcile',409,paymentID=advance,statementID=bad['statementID'])
    ok=call09('debit')
    assert ok['counts']==dict(obligate=1,reserve=1,invalid=0),ok['counts']
    _,p=submit('reconcile',paymentID=advance,statementID=ok['statementID'])
    assert p['payments'][0]['status']=='paid' and p['bankMinor']==book['bankMinor']-10100
    bill,p=submit('invoice',orderIDs=hotels,number='M09',dueDay=today,channel='kepler')
    submit('invoice',409,orderIDs=hotels,number='M09-BIS',dueDay=today,channel='kepler')
    submit('defer',invoiceID=bill,dueDay=today+30,terms='Agreed amendment 9')
    submit('allocate',409,paymentID=advance,allocations=[share(hotels[0],10001)])
    _,p=submit('allocate',paymentID=advance,allocations=[share(x,5000) for x in hotels])
    assert p['bankMinor']==book['bankMinor']-10100 and p['invoices'][0]['paidMinor']==10000
    submit('allocate',409,paymentID=advance,allocations=[share(hotels[1],1)])
    print('PASS Master 09 one deposit, two trips, lost receipt, frozen balance, commission, grouped bill and deferral')
    payment,p=submit('pay',**dict(args,amountMinor=30000,feeMinor=300,allocations=[share(x,15000) for x in hotels]))
    assert p['invoices'][0]['heldMinor']==30000
    _,p=submit('reconcile',paymentID=payment,statementID=call09('debit')['statementID'])
    assert p['invoices'][0]['paidMinor']==40000
    refund,p=submit('refund',paymentID=payment,orderID=hotels[0],amountMinor=500)
    assert p['payments'][0]['refundedMinor']==0
    statement=call09('refund',id=refund,amountMinor=500)
    _,p=submit('reconcileRefund',paymentID=payment,refundID=refund,statementID=statement['statementID'])
    assert p['bankMinor']==start['bankMinor']-15000-40400+500
    assert p['invoices'][0]['refundedMinor']==500 and p['payments'][0]['refundedMinor']==500
    final=call('GET',org+'/finance',headers=a)['totals']
    for field in ('receivedMinor','refundedMinor'):
        assert initial[field]==final[field]
    assert final['expenseMinor']-initial['expenseMinor']==54900
    print('PASS Master 09 supplier refund distinguished from family payments, fee and invoice applied once')
