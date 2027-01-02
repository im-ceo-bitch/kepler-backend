// A fetch implementation can ignore Request.signal while waiting for headers.
// Release the caller immediately, then discard any eventual response.
export async function untilAbort(signal,operation,discard) {
  signal.throwIfAborted()
  let stop
  const cancel=new Promise((_,reject)=>{
    stop=()=>reject(signal.reason)
    signal.addEventListener('abort',stop,{once:true})
  })
  try {
    const pending=Promise.resolve().then(()=>{
      signal.throwIfAborted()
      return operation()
    }).then(value=>{
      if(signal.aborted) {
        discard?.(value)
        throw signal.reason
      }
      return value
    })
    return await Promise.race([cancel,pending])
  } finally { signal.removeEventListener('abort',stop) }
}

export const discardResponse=r=>r?.body?.cancel().catch(()=>{})
export const fetchHeaders=(signal,start)=>untilAbort(signal,start,discardResponse)

// Bound the size before buffering and preserve the original bytes of authorized
// guest reads. Reject a truncated body on cancellation, even after valid JSON.
export async function boundedBytes(response,signal,maxBytes) {
  if(!response.body || Number(response.headers.get('content-length'))>maxBytes || signal.aborted) {
    discardResponse(response)
    throw Error('response unavailable')
  }
  const reader=response.body.getReader()
  const cancel=()=>reader.cancel().catch(()=>{})
  signal.addEventListener('abort',cancel,{once:true})
  try {
    let bytes=new Uint8Array(Math.min(maxBytes,4096)),used=0
    for (;;) {
      const {done,value}=await reader.read()
      signal.throwIfAborted()
      if (done) return bytes.subarray(0,used)
      if (used+value.byteLength>maxBytes) throw Error('response size')
      if (used+value.byteLength>bytes.length) {
        const expanded=new Uint8Array(Math.min(maxBytes,Math.max(bytes.length*2,used+value.byteLength)))
        expanded.set(bytes)
        bytes=expanded
      }
      bytes.set(value,used)
      used+=value.byteLength
    }
  } catch(error) {
    cancel()
    throw error
  } finally {
    signal.removeEventListener('abort',cancel)
    reader.releaseLock()
  }
}

export async function withDeadline(parent,ms,task) {
  parent.throwIfAborted()
  const controller=new AbortController()
  const timeout=setTimeout(()=>controller.abort(),ms)
  const stop=()=>controller.abort(parent.reason)
  parent.addEventListener('abort',stop,{once:true})
  try {return await untilAbort(controller.signal,()=>task(controller.signal))}
  finally {
    parent.removeEventListener('abort',stop)
    clearTimeout(timeout)
  }
}

export async function privateJSON(binding,url,options,parent,ms,maxBytes) {
  return withDeadline(parent,ms,async signal=>{
    const request=new Request(url,{...options,signal})
    const response=await fetchHeaders(signal,()=>binding.fetch(request))
    if (response.redirected || response.headers.get('content-type')?.split(';')[0].trim().toLowerCase()!=='application/json') {
      discardResponse(response)
      throw Error('invalid private response')
    }
    const raw=await boundedBytes(response,signal,maxBytes)
    return {ok:response.ok,value:JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(raw))}
  })
}
