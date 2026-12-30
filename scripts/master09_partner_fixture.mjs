// Local workerd transport only. Never imported by the deployed Worker.
let partnerConfig09=null;
let partner09=null;
const partnerUUID09=n=>'00000000-0000-4000-8000-'+String(n).padStart(12,'0');
function partnerFixture(input){
  const {mode}=input;
  if(mode==='reset'){
    const {org,supplier,feeBps=100,fixMinor=0}=input;
    partnerConfig09={mode:'sandbox-v1',org,tenant:partnerUUID09(901),account_id:partnerUUID09(902),
      host:'payments-staging.iumrah.app',evidence_source:'fixture-bank-09',
      access_id:'fixture-09-id',access_secret:'fixture-09-secret',
      settlement_token:'fixture-09-operator',auditor_token:'fixture-09-auditor',
      suppliers:{[supplier]:{enabled:true,currency:'USD',supplier_ref:'hotel-09',fee_bps:feeBps,fix_minor:fixMinor}}};
    partner09={counts:{obligate:0,reserve:0,invalid:0},events:new Map(),commands:new Map(),
      pairs:new Map(),reports:new Map(),n:910,supplier};
  }
  const s=partner09;
  if(!s)throw Error('Set up isolated supplier first');
  const c=partnerConfig09;
  const pair=s.pairs.get(input.paymentID || s.latest);
  if(mode==='loseReserve')s.loseReserve=true;
  if(mode==='unknown'&&pair)pair.status='unknown';
  if(['mismatch','debit','refund'].includes(mode)){
    if(!pair?.reservation)throw Error('Missing reservation');
    const id=pair.obligation.command.departure_ref;
    const n=Number(pair.obligation.command.money.amount_minor);
    const rule=c.suppliers[s.supplier];
    const fee=Math.ceil(n*rule.fee_bps/10000)+rule.fix_minor;
    const sid=partnerUUID09(++s.n);
    const now=Date.now();
    const iso=offset=>new Date(now+offset).toISOString();
    const ref='statement-'+sid;
    const header={account_id:c.account_id,statement_ref:ref,evidence_source:c.evidence_source,
        from_at:iso(-1500),until_at:iso(0)};
    const line=(evidence_ref,direction,amount,target=null)=>({evidence_ref,direction,
        money:{currency:'USD',amount_minor:String(amount)},occurred_at:iso(-1000),target});
    const target={kind:'reservation',reservation_id:pair.reservation.id,supplier_ref:rule.supplier_ref};
    const lines=mode==='refund'?[line('iu9.r.'+id+'.'+input.id,'credit',input.amountMinor)]:
      [line('iu9.pay.'+id,'debit',mode==='mismatch'?n+1:n,target)];
    if(fee && mode!=='refund')lines.push(line('iu9.fee.'+id,'debit',fee));
    lines.sort((a,b)=>a.evidence_ref<b.evidence_ref?-1:1);
    s.reports.set(sid,{statement:{id:sid,revision:s.n,input:{...header,lines,source_sha256:s.n.toString(16).padStart(64,'0')}},
       summary:{...header,statement_id:sid,revision:s.n,matched:lines.length,blocking:0,
          ready:0,mismatch:0,unrecorded:0,missing_bank:0,reviewed:0},
       rows:lines.map(bank=>({bank,internal:bank,evidence_ref:bank.evidence_ref,status:'matched',action:null}))});
    pair.status='confirmed';
    s.statementID=sid;
  }
  return {tenant:c.tenant,statementID:s.statementID,counts:s.counts,id:s.latest,reservationID:pair?.reservation?.id};
}
async function partnerFetch(req){
  const s=partner09, c=partnerConfig09;
  const fail=()=>{if(s)s.counts.invalid++;return Response.json({error:'invalid_fixture09'},{status:409})};
  const u=new URL(req.url);
  if(!s||u.origin!=='https://'+c.host||u.search||req.redirect!=='manual'
    ||req.headers.get('CF-Access-Client-Id')!==c.access_id
    ||req.headers.get('CF-Access-Client-Secret')!==c.access_secret)return fail();
  const path=u.pathname;
  const token=req.headers.get('Authorization');
  const role=token==='Bearer '+c.settlement_token?'settlement_operator':
             token==='Bearer '+c.auditor_token?'financial_auditor':null;
  if(!role)return fail();
  if(req.method==='GET'&&path==='/v1/context')
      return Response.json({tenant_id:c.tenant,role,api_version:'v1',money_movement_enabled:false});
  if(req.method==='POST'&&path==='/v1/treasury/events'&&role==='settlement_operator'){
    const command=await req.json();
    const key=req.headers.get('Idempotency-Key');
    if(s.commands.has(key)){
      const prior=s.commands.get(key);
      return JSON.stringify(prior.command)===JSON.stringify(command)?Response.json(prior):fail();
    }
    const {kind,money}=command;
    const rule=c.suppliers[s.supplier];
    if(!['obligate','reserve'].includes(kind)||money?.currency!=='USD'||!/^([1-9][0-9]+|[1-9])$/.test(money.amount_minor))return fail();
    const event={id:partnerUUID09(++s.n),revision:s.n,command,audit:{actor_id:partnerUUID09(903),
      request_id:partnerUUID09(904),correlation_id:partnerUUID09(905),created_at:new Date().toISOString()}};
    if(kind==='obligate'){
      const id=command.departure_ref;
      if(s.pairs.has(id)||key!=='iu9.obligate.'+id||command.route!=='iumrah'||command.account_id!==c.account_id
        ||command.supplier_ref!==rule.supplier_ref||command.invoice_ref!=='iu9.pay.'+id
        ||command.terms_ref!=='iu9.terms.'+id||!/^\d{4}-\d{2}-\d{2}$/.test(command.due_on))return fail();
      s.pairs.set(id,{obligation:event});
    }else{
      const id=s.events.get(command.obligation_id)?.command?.departure_ref;
      const pair=s.pairs.get(id);
      if(!pair||pair.reservation||key!=='iu9.reserve.'+id||pair.obligation.command.money.amount_minor!==money.amount_minor)return fail();
      pair.reservation=event;pair.status='reserved';s.latest=id;
    }
    s.counts[kind]++;
    s.commands.set(key,event);s.events.set(event.id,event);
    if(kind==='reserve'&&s.loseReserve){s.loseReserve=false;return Response.json({error:'timeout'},{status:504})}
    return Response.json(event,{status:201});
  }
  if(req.method==='GET'&&role==='financial_auditor'){
    const id=path.split('/').at(-1);
    if(path==='/v1/treasury/statements/'+id&&s.reports.has(id))return Response.json(s.reports.get(id));
    for(const pair of s.pairs.values()){
      const {reservation,obligation,status}=pair;
      if(reservation&&path==='/v1/treasury/reservations/'+reservation.id)return Response.json({reservation,status});
      if(path==='/v1/treasury/obligations/'+obligation.id&&status==='confirmed')
        return Response.json({obligation,paid_minor:obligation.command.money.amount_minor,unknown_minor:'0',
            reserved_minor:'0',unreserved_minor:'0',outstanding_minor:'0',canceled_minor:'0'});
    }
  }
  return fail();
}
