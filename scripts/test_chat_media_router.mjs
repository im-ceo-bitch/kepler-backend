// R03: exercise the shipped dispatcher with local handler spies. Neither the
// native Rust handler nor object storage is simulated as evidence of access.
import assert from 'node:assert/strict'
import {readFile} from 'node:fs/promises'
import {test} from 'node:test'

const source=await readFile(new URL('../deploy/kepler-client-release.mjs',import.meta.url),'utf8')
const start=source.indexOf('const host =')
assert.ok(start>0)
const spies=`
const common={fetch(){return new Response('shared',{status:404})}}
class client {
  constructor(ctx,env){this.ctx=ctx;this.env=env}
  async fetch(request) {
    this.ctx.record(request,this.env)
    return new Response('native',{status:this.ctx.status,
      headers:{'cache-control':'private, no-store','x-content-type-options':'nosniff'}})
  }
}
`
const {default:router}=await import('data:text/javascript;base64,'+
  Buffer.from(spies+source.slice(start)).toString('base64'))
const host='https://iumrah-backend.helloiumrah.workers.dev'
const base='/api/catalog/hotels/client/chats/'
const marker={'X-Iumrah-Client':'ios-rust-2.1'}
const environment={HOTELS_DB:{},BOOKINGS_DB:{},FLIGHTS_DB:{},HOTELS_MEDIA:{},
  PACKAGE_QUOTE_SEAL_KEY:'fixture',IUMRAH_SESSION_SECRET:'fixture'}

async function dispatch(path,headers=marker,status=200,method='GET',env=environment) {
  const visits=[]
  const request=new Request(host+path,{method,headers})
  const result=await router.fetch(request,env,{status,record:(req,bindings)=>visits.push({req,bindings})})
  return {request,result,visits}
}

test('R03 account and booking photos use the mobile dispatcher with their original credential',async()=>{
  for (const [scope,proof] of [['account',{Authorization:'Bearer local-test'}],
    ['IUM-2099-ABCDEFG',{'X-Booking-Token':'local-test'}]]) {
    const {request,result,visits}=await dispatch(base+scope+'/media/photo-1',{...marker,...proof})
    assert.equal(await result.text(),'native')
    assert.equal(visits.length,1)
    assert.equal(visits[0].req,request)
    assert.equal(visits[0].bindings.HOTELS_MEDIA,environment.HOTELS_MEDIA)
    assert.equal(result.headers.get('x-iumrah-api'),'ios-rust-2.1')
    assert.equal(result.headers.get('cache-control'),'private, no-store')
    assert.equal(result.headers.get('x-content-type-options'),'nosniff')
  }
})

test('R03 native refusals and missing bindings do not fall back to shared handling',async()=>{
  const path=base+'account/media/photo-1'
  for (const status of [401,403,404]) {
    const {result}=await dispatch(path,{'User-Agent':'iumrah-ios-beta/0.26'},status)
    assert.equal(await result.text(),'native')
    assert.equal(result.status,status)
  }
  const {result,visits}=await dispatch(path,marker,200,'GET',{})
  assert.equal(result.status,503)
  assert.equal(visits.length,0)
})

test('R03 keeps web and unrelated paths outside the new mobile GET selector',async()=>{
  const path=base+'account/media/photo-1'
  for (const [p,h,m] of [[path,{},'GET'],[path,{...marker,Origin:'https://example.test'},'GET'],
    [path,marker,'POST'],[path+'/other',marker,'GET'],[path+'%2Fother',marker,'GET']]) {
    const {visits}=await dispatch(p,h,200,m)
    assert.equal(visits.length,0)
  }
  for(const p of [base+'account/messages','/api/catalog/hotels/client/trips/abc/media/photo-1']) {
    assert.equal((await dispatch(p)).visits.length,1)
  }
})

test('R03 actual media SQL denies an unlinked trip and one awaiting object cleanup',async()=>{
  const {DatabaseSync}=await import('node:sqlite')
  const care=await readFile(new URL('../src/client_care_http.rs',import.meta.url),'utf8')
  const scopes=await readFile(new URL('../src/chat_paging.rs',import.meta.url),'utf8')
  const active=care.match(/const ACTIVE_TRIP: &str = r#"([\s\S]*?)"#;/)[1]
  const lookup=care.match(/"(SELECT booking_id,content_type,object_key,byte_size FROM business_chat_attachments [^"]+)"/)[1]
  const account=scopes.match(/Self::Account\(_\) => "(\(booking_id=\?.+?)"/)[1]
  const booking=scopes.match(/Self::Booking\(_\) => "(booking_id=\?)"/)[1]
  const db=new DatabaseSync(':memory:')
  try {
    db.exec(`
      CREATE TABLE pilgrim_trips(pilgrim_id INTEGER, booking_id TEXT, status TEXT);
      CREATE TABLE booking_tombstones(booking_id TEXT);
      CREATE TABLE business_chat_attachments(id TEXT, booking_id TEXT,content_type TEXT,object_key TEXT,byte_size INTEGER);
      INSERT INTO pilgrim_trips VALUES(1,'T1','confirmed'),(1,'T2','confirmed'),(2,'T3','confirmed');
      INSERT INTO business_chat_attachments VALUES('A1','T1','image/jpeg','chat/T1/A1.jpg',321);
      INSERT INTO business_chat_attachments VALUES('A2','care-pilgrim:1','image/png','chat/care-pilgrim:1/A2.png',123);
    `)
    const byAccount=db.prepare(lookup.replace('{predicate}',account))
    const byBooking=db.prepare(lookup.replace('{predicate}',booking))
    const photo=(user,id='A1')=>byAccount.get('care-pilgrim:'+user,String(user),id)?.object_key
    assert.equal(photo(1),'chat/T1/A1.jpg')
    assert.equal(photo(2),undefined)
    assert.equal(byBooking.get('T1','A1').object_key,photo(1))
    assert.equal(byBooking.get('T2','A1'),undefined)
    db.exec("DELETE FROM pilgrim_trips WHERE booking_id='T1'")
    assert.equal(photo(1),undefined)
    db.exec("INSERT INTO pilgrim_trips VALUES(1,'T1','confirmed'); INSERT INTO booking_tombstones VALUES('T1')")
    assert.ok(db.prepare(active).get('1','')) // T2 still authorizes account chat.
    assert.equal(photo(1),undefined)
    assert.equal(byBooking.get('T1','A1'),undefined)
    assert.equal(photo(1,'A2'),'chat/care-pilgrim:1/A2.png')
  } finally {db.close()}
})
