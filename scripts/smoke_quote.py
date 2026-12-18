#!/usr/bin/env python3
"""Synthetic D1 + real compiled WASM quote, commit and Smart Data HTTP checks."""
import base64, copy, datetime, hashlib, json, re, subprocess, tempfile, urllib.request
from pathlib import Path
from local_runtime import local_env,local_worker,free_port,open_local
from smoke_identity import build_seed
ROOT=Path(__file__).resolve().parents[1]; FIX=ROOT/'tests/fixtures'
KEY=base64.urlsafe_b64encode(bytes(range(32))).decode().rstrip('=')
TOKEN='quote-owner-fixture-token-123456'
def sql(v):return "'"+str(v).replace("'","''")+"'"
def encoded(v):return json.dumps(v,separators=(',',':'))
# Node crypto is already required by Wrangler. No Python pip dependency.
def crypt(mode,value,expires='2099-01-01T00:00:00Z'):
    code="""const c=require('node:crypto'),fs=require('node:fs');const v=JSON.parse(fs.readFileSync(0,'utf8')),key=Buffer.from(v.key,'base64url');
if(v.mode==='seal'){const iv=c.randomBytes(12),cipher=c.createCipheriv('aes-256-gcm',key,iv);const p=Buffer.from(JSON.stringify({v:1,issuedAt:'2026-01-01T00:00:00Z',expiresAt:v.expires,snapshot:v.value}));process.stdout.write(JSON.stringify('q1.'+iv.toString('base64url')+'.'+Buffer.concat([cipher.update(p),cipher.final(),cipher.getAuthTag()]).toString('base64url')));}
else {const [tag,iv,data]=v.value.split('.');if(tag!=='q1')throw Error('invalid seal');const b=Buffer.from(data,'base64url'),dec=c.createDecipheriv('aes-256-gcm',key,Buffer.from(iv,'base64url'));dec.setAuthTag(b.subarray(-16));process.stdout.write(Buffer.concat([dec.update(b.subarray(0,-16)),dec.final()]));}"""
    return json.loads(subprocess.check_output(['node','-e',code],input=encoded(dict(mode=mode,value=value,expires=expires,key=KEY)).encode()))
def booking(s):
    p=s['selectedPricingInputs'];c=s['context'];contract=s.get('bookingContract',{})
    return {'totalUsd':s['totals']['publicTotalUsd'],'perPilgrimUsd':s['totals']['publicPricePerPilgrimUsd'],'planId':c['tier'],'input':{'travelers':c['travelers'],'includeMadinah':c['includeMadinah']},'selection':{'makkahHotelId':p['makkahHotel']['hotelId'],'madinahHotelId':(p['madinahHotel'] or {}).get('hotelId')},'stay':{'makkahNights':p['makkahHotel']['nights'],'madinahNights':(p['madinahHotel'] or {}).get('nights',0)},'route':{'originCode':'TAS','outboundDestination':'JED'},'generatorTrace':{'quoteId':s['quoteId'],**contract.get('schedule',{})}}
def main():
    with tempfile.TemporaryDirectory(prefix='kepler-quote-') as tmp:
        tmp=Path(tmp);env=local_env(tmp);config=ROOT/'.kepler-quote.generated.json';state=tmp/'state'
        flight=json.loads((FIX/'flight-parity.json').read_text());build_seed(tmp,flight)
        snap=json.loads((FIX/'pricing-parity.json').read_text())[0]['expected']['snapshot']
        snap['quoteId']='quote-legacy-fixture';one=copy.deepcopy(snap);one['quoteId']='quote-strict-fixture'
        one['bookingContract']={'legs':[{'origin':'TAS','destination':'JED','departureDate':'2099-01-01'}],'schedule':{'outbound':{'origin':'TAS','destination':'JED','departureAt':'2099-01-01T10:00:00+05:00','arrivalAt':'2099-01-01T14:00:00+03:00'},'inbound':None},'makkahRoomId':None,'madinahRoomId':None}
        b=booking(snap);b['generatorTrace']={} # legacy persisted booking without quote id
        p=booking(one);bad=copy.deepcopy(p);bad['generatorTrace']['outbound']['departureAt']='2099-01-01T12:00:00+05:00'
        ids=['IUM-2026-AAAAAAA','IUM-2026-BBBBBBB','IUM-2026-CCCCCCC','IUM-2026-DDDDDDD']
        with (tmp/'bookings.sql').open('a') as f:
            for id,data in zip(ids,[b,b,p,bad]):
                f.write("INSERT INTO bookings(id,access_token_hash,status,created_at,updated_at,lang,plan_id,total_cents,per_pilgrim_cents,traveler_count,rooms,origin_code,outbound_destination,return_origin,start_date,end_date,payload_json) VALUES("+','.join(map(sql,[id,hashlib.sha256(TOKEN.encode()).hexdigest(),'PAID','2026-01-01','2026-01-01','en','economy',100,100,1,1,'TAS','JED','TAS','2099-01-01','2099-01-06',encoded(data)]))+");\n")
        with (tmp/'hotels.sql').open('a') as f:
            for id in [ids[0],ids[2],ids[3]]:
                f.write(f"INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id) VALUES('{id}','{id}',123456);\n")
        # Smart Data fixture month deliberately relative to execution date.
        today=datetime.date.today(); start=(today.replace(day=1)+datetime.timedelta(days=32)).replace(day=1); month=start.strftime('%Y-%m'); next_month=(start+datetime.timedelta(days=32)).replace(day=1).strftime('%Y-%m')
        a=start+datetime.timedelta(days=2);z=a+datetime.timedelta(days=6)
        def smart_entry(o,d,m,rows):
            url=f'https://api.travelpayouts.com/aviasales/v3/prices_for_dates?origin={o}&destination={d}&departure_at={m}&currency=usd&sorting=price&unique=false&direct=true&one_way=true&limit=100&page=1'
            return {'url':url,'body':encoded({'success':True,'currency':'usd','data':rows})}
        def row(o,d,at):
            return {'origin':o,'destination':d,'departure_at':str(at)+'T10:00:00+05:00','airline':'HY','flight_number':'335','duration':360,'transfers':0,'price':200}
        sf=[smart_entry('TAS','JED',month,[row('TAS','JED',a)]),smart_entry('JED','TAS',month,[row('JED','TAS',z)]),smart_entry('JED','TAS',next_month,[])]
        def avia_entry(o,d,day,rows,ret=None):
            url=f'https://api.travelpayouts.com/aviasales/v3/prices_for_dates?origin={o}&destination={d}&departure_at={day}&currency=usd&sorting=price&unique=false&direct=false&one_way={str(ret is None).lower()}&limit=100&page=1'
            if ret:url+=f'&return_at={ret}'
            return {'url':url,'body':encoded({'success':True,'currency':'usd','data':rows})}
        r1=row('TAS','JED',a);r2=row('JED','TAS',z);r2['flight_number']='336';r2['departure_at']=str(z)+'T15:00:00+03:00'
        rt={**r1,'return_at':r2['departure_at'],'price':350,'duration_back':360}
        af=[avia_entry('TAS','JED',a,[r1]),avia_entry('JED','TAS',z,[r2]),avia_entry('TAS','JED',a,[rt],z)]
        with (tmp/'hotels.sql').open('a') as f:
            legs=[{'origin':'TAS','destination':'JED','departure_at':str(a)+'T10:00:00+05:00','arrival_at':str(a)+'T14:00:00+03:00'},
                  {'origin':'JED','destination':'TAS','departure_at':str(z)+'T15:00:00+03:00','arrival_at':str(z)+'T23:00:00+05:00'}]
            for id,ls in [('fixture-roundtrip',legs),('fixture-return',[legs[1]])]:
                fields={'id':id,'source_candidate_id':id,'outbound_origin':ls[0]['origin'],'outbound_destination':ls[0]['destination'],'outbound_date':ls[0]['departure_at'][:10],'airline_codes_json':'["HY"]','airline_names_json':'["Fixture"]','flight_numbers_json':'["HY335"]','itinerary_json':encoded({'legs':ls}),'total_fare':300,'per_traveler_fare':300,'currency':'USD','traveler_count':1,'observed_at':'2026-12-01','created_at':'2026-12-01','updated_at':'2026-12-01','published':1}
                f.write('INSERT INTO curated_flight_offers('+','.join(fields)+') VALUES('+','.join(sql(v) for v in fields.values())+');\n')
            # Replace the synthetic search-cache itinerary with a verified priced fare.
            it={'id':'ignav-fixture-quote','price':{'amount':157,'currency':'USD','status':'verified'},'fare_scope':'perPassenger','legs':[{'origin':'TAS','destination':'JED','departure_at':'2099-01-02T12:00:00+05:00','arrival_at':'2099-01-02T16:00:00+03:00'}]}
            f.write('UPDATE flight_search_cache SET response_json='+sql(encoded({'ok':True,'source':'ignav','itineraries':[it]}))+" WHERE outbound_date='2099-01-02';\n")
            f.write('CREATE TABLE IF NOT EXISTS nuitee_hotel_cache(key TEXT PRIMARY KEY,payload TEXT NOT NULL,updated_at INTEGER NOT NULL,expires_at INTEGER NOT NULL);\n')
            import time
            now=int(time.time()*1000)
            for key,value in [('catalog:v3:makkah',[{'id':'fixture-nuitee','stars':4}]),(f'rates:v2:fixture-nuitee:{a}:{z}:2::UZ:USD',[{'offerId':'offer-1','roomId':'room-1','price':100,'currency':'USD','mealPlan':'BB'}])]:
                f.write(f"INSERT INTO nuitee_hotel_cache VALUES({sql(key)},{sql(encoded(value))},{now},{now+86400000});\n")
        nf={'mode':'production','prebooks':[{'request':{'offerId':'offer-1','usePaymentSdk':False},'response':{'data':{'hotelId':'fixture-nuitee','currency':'USD','price':420,'prebookId':'prebook-1'}}}]}
        cfg=json.loads((ROOT/'wrangler.json').read_text());cfg.pop('build');cfg['name']='kepler-quote-local';cfg['vars']={'KEPLER_HOTEL_FIXTURE_MODE':'local-fixtures-v1','KEPLER_FLIGHT_FIXTURE_MODE':'local-fixtures-v1','PACKAGE_QUOTE_SEAL_KEY':KEY,'KEPLER_SMART_DATA_FIXTURE':encoded(sf),'KEPLER_AVIASALES_QUOTE_FIXTURE':encoded(af),'KEPLER_NUITEE_QUOTE_FIXTURE':encoded(nf)}
        cfg['d1_databases']=[{'binding':'HOTELS_DB','database_name':'kepler-quote-hotels','database_id':'00000000-0000-4000-8000-000000000015'},{'binding':'BOOKINGS_DB','database_name':'kepler-quote-bookings','database_id':'00000000-0000-4000-8000-000000000016'}]
        assert not config.exists();config.write_text(json.dumps(cfg))
        try:
            for name in ['hotels','bookings']:
                subprocess.run(['wrangler','d1','execute','kepler-quote-'+name,'--local','--persist-to',str(state),'--config',str(config),'--file',str(tmp/(name+'.sql'))],cwd=ROOT,env=env,check=True,timeout=90)
            with local_worker(ROOT,config,state,env,free_port(),tmp/'worker.log') as base:
                checks=0
                def req(path,status,body,token=None):
                    nonlocal checks
                    headers={'Content-Type':'application/json'}
                    if token:headers['X-Booking-Token']=token
                    r=urllib.request.Request(base+path,method='POST',headers=headers,data=encoded(body).encode())
                    with open_local(r,timeout=15) as res:
                        data=json.loads(res.read());assert res.status==status,(path,res.status,status,data);checks+=1
                        return data
                path='/api/package/quote'
                raw={'tier':'economy','tripType':'oneWay','includeMadinah':False,'travelers':{'adults':2,'children':0,'infants':0,'rooms':1},'flight':{'providerItineraryId':'curated:published-fixture','legs':[{'origin':'TAS','destination':'JED','departureDate':'2099-01-01'}]},'hotels':{'makkah':{'hotelId':'fixture-hotel','nights':5}},'totalPackagePrice':1}
                quote=req(path,200,raw)['quote']
                assert re.fullmatch(r'server-[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}',quote['quoteId'])
                assert quote['totalPackagePrice']>1 and quote['pricePerPerson']*2==quote['totalPackagePrice'] and quote['bookingAllowed']
                envelope=crypt('open',quote['quoteProof']);private=envelope['snapshot']
                assert private['quoteId']==quote['quoteId'] and private['tripSummary']==quote['tripSummary']
                assert private['selectedPricingInputs']['journeyFare']['normalizedGroupUsd']==222
                assert private['selectedPricingInputs']['makkahHotel']['amountUsd']==90
                assert private['bookingContract']['legs']==raw['flight']['legs']
                assert 'supplierCostUsd' not in encoded(quote) and 'snapshot' not in quote
                wrong=copy.deepcopy(raw);wrong['flight']['legs'][0]['departureDate']='2099-01-02'
                req(path,400,wrong)
                wrong=copy.deepcopy(raw);wrong['travelers']['adults']=6
                blocked=req(path,200,wrong)['quote'];assert not blocked['bookingAllowed'] and blocked['roomPolicy']['requiresAdultException']
                dated=copy.deepcopy(raw);dated['tripType']='roundTrip';dated['flight']['legs']=[{'origin':'TAS','destination':'JED','departureDate':str(a)},{'origin':'JED','destination':'TAS','departureDate':str(z)}]
                for provider,expected in [(f'aviasales:rt:TAS:JED:{a}:{z}:HY:335:HY:336',700),(f'aviasales:pair:TAS:JED:{a}:{z}:HY:335:HY:336',800),(f'mixed:aviasales:ow:TAS:JED:{a}:-:HY:335:-:-~curated:fixture-return',1000),('curated:fixture-roundtrip',600)]:
                    dated['flight']['providerItineraryId']=provider
                    result=req(path,200,dated)['quote']
                    snap2=crypt('open',result['quoteProof'])['snapshot']
                    assert snap2['selectedPricingInputs']['journeyFare']['normalizedGroupUsd']==expected,(provider,snap2['selectedPricingInputs']['journeyFare'])
                dated['flight']['providerItineraryId']=f'aviasales:rt:TAS:JED:{a}:{z}:HY:335:HY:999'
                assert req(path,400,dated)['error']=='AVIASALES_RETURN_IDENTITY_UNVERIFIED'
                ign=copy.deepcopy(raw);ign['flight']['providerItineraryId']='ignav-fixture-quote';ign['flight']['legs'][0]['departureDate']='2099-01-02'
                iq=req(path,200,ign)['quote'];assert crypt('open',iq['quoteProof'])['snapshot']['selectedPricingInputs']['journeyFare']['normalizedGroupUsd']==314
                dated['flight']['providerItineraryId']='curated:fixture-roundtrip';dated['hotels']['makkah']={'hotelId':'fixture-nuitee','roomId':'room-1','nights':6}
                dated['nuiteeRooms']=[{'id':'selection-1','city':'makkah','hotelId':'fixture-nuitee','roomId':'room-1','offerId':'offer-1','adults':2,'children':[],'checkin':str(a),'checkout':str(z),'meals':{'dinner':True},'price':1,'prebookId':'client-fake'}]
                nq=req(path,200,dated)['quote'];ns=crypt('open',nq['quoteProof'])['snapshot']
                assert nq['resolvedTier']=='standard' and nq['stayPlan']['source']=='selectedSupplierStays'
                assert ns['nuiteeRooms'][0]['prebookId']=='prebook-1' and ns['selectedPricingInputs']['makkahHotel']['amountUsd']==70 and ns['supplierReservationConfirmed']==False
                assert 'prebook-1' not in encoded(nq) and ns['nuiteeRooms'][0]['includedMeals']['breakfast']
                wrong=copy.deepcopy(dated);wrong['nuiteeRooms'][0]['offerId']='unobserved'
                assert req(path,400,wrong)['error']=='NUITEE_SELECTED_RATE_EXPIRED'
                wrong=copy.deepcopy(dated);wrong['nuiteeRooms'][0]['adults']=1
                assert req(path,400,wrong)['error']=='NUITEE_OCCUPANCY_MISMATCH'
                def commit(id,s,status,token=TOKEN,expires='2099-01-01T00:00:00Z'):
                    return req(path+'/commit/'+id,status,{'quoteProof':crypt('seal',s,expires)},token)
                commit(ids[0],snap,404,'wrong-owner-token-123456789')
                req(path+'/commit/'+ids[0],400,{'quoteProof':'invalid'},TOKEN)
                commit(ids[0],snap,409,expires='2020-01-01T00:00:00Z')
                assert commit(ids[0],snap,200)['disposition']=='committed'
                assert commit(ids[0],snap,200)['disposition']=='idempotent'
                conflict=copy.deepcopy(snap);conflict['quoteId']='other-quote'
                assert commit(ids[0],conflict,409)['error']=='PRICING_REPORT_ALREADY_COMMITTED'
                assert commit(ids[1],snap,202)['pending']
                assert commit(ids[1],snap,202)['pending']
                assert commit(ids[1],conflict,409)['error']=='PRICING_REPORT_PENDING_CONFLICT'
                altered=copy.deepcopy(snap);altered['totals']['publicTotalUsd']+=1
                assert commit(ids[1],altered,409)['error']=='BOOKING_QUOTE_TOTAL_MISMATCH'
                assert commit(ids[2],one,200)['disposition']=='committed'
                assert commit(ids[3],one,409)['error']=='BOOKING_QUOTE_FLIGHT_MISMATCH'
                data=req('/api/package/smart/plan',200,{'origin':'TAS','month':month,'durationDays':7,'both':False,'firstCity':'JED','source':'data'})
                assert len(data['dataPairs'])==1 and data['dataPairs'][0]['stops']==0 and data['dataPairs'][0]['deviation']==0
                print(f'PASS: quote/commit/Smart Data HTTP {checks} requests, real WASM and D1')
        finally:config.unlink(missing_ok=True)
if __name__=='__main__':main()
