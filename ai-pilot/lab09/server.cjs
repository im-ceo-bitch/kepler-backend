'use strict'
// One operator, one disposable session, no remote control or arbitrary Worker proxy.
const http = require('node:http')
const {readFile, lstat} = require('node:fs/promises')
const {randomBytes} = require('node:crypto')
const {join,resolve} = require('node:path')
const {openSession,LabError,requireThat} = require('./session.cjs')

const assets = new Map([['index.html','text/html'],['app.js','text/javascript'],['style.css','text/css']])
const actions = new Map(Object.entries({
  state:[], search:['query','locale'], prepare:['offerId'], cancel:['quoteId'],
  commit:['quoteId','confirmed'], status:['bookingID'], reset:['confirmed']
}))
const policy = [
  "default-src 'none'", "script-src 'self'", "style-src 'self' 'unsafe-inline'",
  "img-src 'self' data:", "connect-src 'self'", "frame-ancestors 'none'",
  "base-uri 'none'", "form-action 'none'", "object-src 'none'"
].join('; ')
const guard = ok=>requireThat(ok,'denied',403)
const found = ok=>requireThat(ok,'missing',404)

async function parse(req,action) {
  requireThat(/^application\/json(?:;\s*charset=utf-8)?$/i.test(req.headers['content-type']||''),'type',415)
  const bytes=[]
  let size=0
  for await (const part of req) {
    size+=part.length
    requireThat(size<=8192,'size',413)
    bytes.push(part)
  }
  let b
  try { b=JSON.parse(Buffer.concat(bytes).toString('utf8')) }
  catch { throw new LabError('invalid') }
  const fields=actions.get(action)
  const keys=action==='state'?fields:['epoch','version',...fields]
  requireThat(b && typeof b==='object' && !Array.isArray(b) &&
    Object.keys(b).every(k=>keys.includes(k)) && keys.every(k=>k==='locale'||Object.hasOwn(b,k)))
  return b
}

async function start(base,studio,port=0) {
  requireThat(Number.isInteger(port) && (port===0 || (port>=1024 && port<=65535)))
  // The browser never receives a device code, service secret, or Kepler token.
  let session=await openSession(resolve(base)), origin, cookie, claimed=false
  let pending=Promise.resolve()
  function run(action,b) {
    // Sequence updates and check version inside the queue, including reset.
    const result=pending.then(async()=>{
      if(action==='reset') {
        const {epoch,version}=session.revision()
        requireThat(epoch===b.epoch && version===b.version,'changed',409)
        requireThat(b.confirmed===true)
        const previous=session
        session=await openSession(resolve(base))
        await previous.close()
        action='state'
      }
      return JSON.stringify(await session.request(action,b))
    })
    pending=result.catch(()=>{})
    return result
  }
  async function handle(req,res) {
    res.setHeader('Cache-Control','no-store')
    res.setHeader('Content-Security-Policy',policy)
    res.setHeader('Cross-Origin-Resource-Policy','same-origin')
    res.setHeader('Referrer-Policy','no-referrer')
    res.setHeader('X-Content-Type-Options','nosniff')
    res.setHeader('X-Frame-Options','DENY')
    res.setHeader('Content-Type','application/json; charset=utf-8')
    const h=req.headers
    guard(origin && req.socket.remoteAddress==='127.0.0.1' && 'http://'+h.host===origin)
    const site=h['sec-fetch-site']
    guard(!site || site==='none' || site==='same-origin')
    const signed=(h.cookie||'').split(';').some(c=>c.trim()===cookie)
    if(req.method==='GET') {
      const name=req.url==='/'?'index.html':req.url.slice(1)
      found(req.url.startsWith('/') && assets.has(name))
      guard(signed || (!claimed && name==='index.html'))
      const file=join(studio,name)
      const content=await (async()=>{
        try { if((await lstat(file)).isFile())return await readFile(file) }
        catch {/* Do not reveal local paths. */}
        throw new LabError('missing',404)
      })()
      if(!signed) {
        guard(!claimed)
        claimed=true
        res.setHeader('Set-Cookie',cookie+'; HttpOnly; SameSite=Strict; Path=/')
      }
      res.setHeader('Content-Type',assets.get(name)+'; charset=utf-8')
      return res.end(content)
    }
    found(req.method==='POST' && req.url.startsWith('/api/'))
    const action=req.url.slice(5)
    found(actions.has(action))
    guard(signed && h.origin===origin && h['x-iumrah-lab']==='09')
    const body=await parse(req,action)
    res.end(await run(action,body))
  }
  const server=http.createServer({requestTimeout:10000,headersTimeout:5000,maxHeaderSize:8192},(req,res)=>{
    handle(req,res).catch(error=>{
      if(res.headersSent || res.destroyed) return
      const known=error instanceof LabError && /^[a-zA-Z0-9_-]{1,64}$/.test(error.code)
      res.statusCode=known?error.status:503
      res.end(JSON.stringify({error:known?error.code:'unavailable'}))
    })
  })
  server.maxConnections=24
  try {
    await new Promise((resolve,reject)=>{
      server.once('error',reject)
      server.listen(port,'127.0.0.1',resolve)
    })
  } catch(error) { await session.close();throw error }
  const bound=server.address().port
  origin='http://127.0.0.1:'+bound
  cookie='iumrah09_'+bound+'='+randomBytes(32).toString('base64url')
  return {origin,counts:()=>session.counts(),async close(){
    await new Promise(done=>{server.close(done);server.closeAllConnections()})
    await pending
    await session.close()
  }}
}

if(require.main===module) {
  const [base,studio,port]=process.argv.slice(2)
  if(!base || !studio) {
    console.error('node server.cjs /path/to/Prebuilt /path/to/Studio [port]')
    process.exitCode=1
  } else start(base,resolve(studio),Number(port||0)).then(lab=>{
    console.log(lab.origin+'/')
    let closing
    const stop=()=>{closing??=lab.close()}
    process.once('SIGINT',stop)
    process.once('SIGTERM',stop)
  }).catch(error=>{
    console.error(error.code==='EADDRINUSE'?'Port in use.':'Local workers failed to start. Check Node, Miniflare and Prebuilt files.')
    process.exitCode=1
  })
}
module.exports={start}
