"""Synthetic forms for the local compiled Worker, no portal request."""
import time
import uuid

def verify(call,path,a,detail):
    sale = detail['sale']
    assert not detail['portal']['canReserve']
    endpoint = path + '/portal'
    rev = sale['revision']
    amount = sale['totalMinor']
    command = dict(expectedRevision=rev, kind='uz', confirmed=True, amountMinor=amount,
                   registration='REG-123',contract='DOC-456',invoice='INV-'+uuid.uuid4().hex,
                   day=int((time.time()+18000)//86400))
    if detail['portal']['region']=='uz':
        call('PUT',endpoint,dict(expectedRevision=rev,kind='other',confirmed=True,amountMinor=amount),a,status=422)
    call('PUT',endpoint,dict(command,confirmed=False),a,status=422)
    call('PUT',endpoint,dict(command,amountMinor=amount+1),a,status=422)
    updated=call('PUT',endpoint,command,a)
    assert updated['sale']['revision']==rev+1 and updated['portal']['canReserve']
    assert updated['portal']['documents']['invoice']==command['invoice']
    call('PUT',endpoint,command,a,status=409)
    return updated

def verify_payment(call,path,a,detail):
    assert detail['sale']['state']=='reserved'
    paid=detail['portal']['paidMinor']
    assert paid>0 and not detail['portal']['canFinish']
    command=dict(expectedRevision=detail['sale']['revision'],kind='payment',confirmed=True,
                 amountMinor=paid,receipt='PAY-'+uuid.uuid4().hex,day=int((time.time()+18000)//86400))
    call('PUT',path+'/portal',dict(command,amountMinor=paid+1),a,status=422)
    updated=call('PUT',path+'/portal',command,a)
    assert updated['portal']['canFinish'] and updated['portal']['payment']['receipt']==command['receipt']
    return updated
