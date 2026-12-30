"""Only called inside the local synthetic Worker test environment."""
import base64
import uuid


def fixture_pdf():
    data = b'%PDF-1.4\n'
    offsets = []
    for i, obj in enumerate((b'<< /Type /Catalog /Pages 2 0 R >>',
                             b'<< /Type /Pages /Count 1 /Kids [3 0 R] >>',
                             b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << >> >>'), 1):
        offsets.append(len(data))
        data += str(i).encode() + b' 0 obj\n' + obj + b'\nendobj\n'
    xref = len(data)
    data += b'xref\n0 4\n0000000000 65535 f \n'
    for pos in offsets:
        data += f'{pos:010d} 00000 n \n'.encode()
    data += b'trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n' + str(xref).encode() + b'\n%%EOF\n'
    return base64.b64encode(data).decode()


def exercise(call,org,a,b):
    directory = org + '/partners'
    p = str(uuid.uuid4())
    c = str(uuid.uuid4())
    partner = directory + '/' + p
    contract = partner + '/contracts/' + c
    pdf = fixture_pdf()
    company = dict(name='Test Hotel',contact='Front desk',kind='hotel',revision=0,archived=False)
    rate = dict(number='SMOKE-1',revision=0,partnerRevision=1,kind='quota',startDay=20000,
                endDay=20364,paymentDays=12,releaseDays=5,quota=25,tariffMinor=17900,currency='SAR',
                unit='room_night',archived=False)
    call('GET',directory,headers=b,status=403)
    call('PUT',partner,company,b,status=403)
    assert call('PUT',partner,company,a)['revision']==1
    call('PUT',partner,company,a,status=409)
    call('PUT',contract,rate,a,status=422)
    call('PUT',contract,dict(rate,pdf='YWJjZA=='),a,status=422)
    call('PUT',contract,dict(rate,pdf=pdf,quota=0),a,status=422)
    assert call('PUT',contract,dict(rate,pdf=pdf),a)['id']==c
    call('PUT',contract,dict(rate,revision=1,pdf=pdf),a,status=422)
    next_terms=dict(rate,revision=1,tariffMinor=23400)
    assert call('PUT',contract,next_terms,a)['revision']==2
    call('PUT',contract,next_terms,a,status=409)
    result=call('GET',directory,headers=a)
    saved=next(x for x in result['contracts'] if x['id']==c)
    assert saved['tariffMinor']==23400 and saved['author'] and saved['archived'] is False and 'document' not in saved
    assert call('GET',contract+'/pdf',headers=a)['pdf']==pdf
    call('GET',contract+'/pdf',headers=b,status=403)
    assert call('PUT',partner,dict(company,revision=1,archived=True),a)['revision']==2
    call('PUT',contract,dict(rate,revision=2,partnerRevision=2),a,status=409)
    assert call('GET',contract+'/pdf',headers=a)['pdf']==pdf
