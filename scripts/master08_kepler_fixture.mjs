// Strict in-memory Payments 21 partner for the isolated workerd HTTP rehearsal.
// Contains no production route, no real account and no external fetch.
const fixture08ID = x => '00000000-0000-4000-8000-' + String(x).padStart(12,'0');
const fixture08Roles = {
  travel:'travel_operator', checkout:'checkout_operator', payment:'payment_operator',
  collection:'collection_recorder', refund:'refund_reader',
  settlement:'settlement_operator', auditor:'financial_auditor'
};
let fixture08;
function sandboxConfig(org,group,revision,unit) {
  const end='2099-09-30T12:00:00Z';
  const base=Math.floor(unit*0.8);
  const cfg={
    mode:'sandbox-v1', org, country:'UZ', tenant:fixture08ID(80),
    route_id:fixture08ID(81), account_id:fixture08ID(82),
    host:'payments-sandbox.iumrah.app',evidence_source:'fixture-bank-08',
    access_id:'fixture-access-id-08',access_secret:'fixture-access-secret-08',max_risk_bps:100,
    quotes:{[group]:{revision,final_due_at:end,collection_account_id:fixture08ID(83),components:[
      {service_kind:'hotel',unit_minor:base,reference_id:fixture08ID(84),payable_account_id:fixture08ID(85),
        partner_id:fixture08ID(86),due_at:end},
      {service_kind:'platform_margin',unit_minor:unit-base,reference_id:fixture08ID(87),payable_account_id:fixture08ID(88)}
    ]}}
  };
  for(const [k,v] of Object.entries(fixture08Roles))cfg[k+'_token']='fixture-08-'+v;
  return cfg;
}
function keplerFixture(mode='inspect'){
  if(mode==='reset'||!fixture08){
    fixture08={counts:{receipt:0,attempt:0,plan:0,checkout:0,authorize:0,route:0,capture:0,funding:0,invalid:0},
      keys:new Map(),receipts:[],cases:[],reports:new Map(),mode:'reset',intent:fixture08ID(101),
      audit:{actor_id:fixture08ID(89),correlation_id:fixture08ID(90),request_id:fixture08ID(91),
      created_at:new Date().toISOString()}};
  }
  const st=fixture08, id=fixture08ID, lc=st.life;
  if(mode!=='inspect')st.mode=mode;
  if(['unknown','authorized'].includes(mode)){
    if(!lc || lc.last_operation?.kind!=='authorize')throw new Error('No queued authorization');
    lc.status=mode;
    lc.revision=mode==='unknown'?3:4;
    lc.last_operation.phase=mode==='unknown'?'unknown':'succeeded';
    lc.last_operation.provider_route=id(81);
    if(mode==='authorized'){
      lc.last_operation.provider_operation_id=lc.authorization_provider_id='fixture-auth-08';
      lc.authorized_minor=lc.money.amount_minor;
    }
  }
  if(['captured','mismatch'].includes(mode)){
    if(!lc || lc.last_operation?.kind!=='capture')throw new Error('No queued capture');
    lc.status='captured';lc.revision=7;
    lc.last_operation.phase='succeeded';lc.last_operation.provider_operation_id='fixture-capture-08';
    lc.captured_minor=lc.money.amount_minor;
  }
  if(['dispute','reversed','recovered','refundPending','refunded'].includes(mode)){
    const refund=mode.startsWith('refund'), n=Math.min(refund?500:1000,Math.floor(+lc.captured_minor/5));
    const [status,revision]={dispute:['opened',0],reversed:['debited',1],recovered:['won',2],
      refundPending:['requested',0],refunded:['succeeded',3]}[mode];
    const caseID=id(refund?127:125), kind=refund?'refund':'dispute';
    const money={currency:'USD',amount_minor:String(n)};
    const share=st.attempt.shares.find(x=>+x.amount_minor>=n);
    const request={intent_id:st.intent,money,reason_ref:'fixture08',loss_account_id:null,
      shares:[{component_id:share.component_id,amount_minor:String(n)}],opening_evidence:refund?null:{
        route_id:id(81),payment_ref:'fixture-auth-08',external_ref:'fixture-dispute',evidence_ref:'fixture-opening',
        observed_at:st.audit.created_at,money}};
    const c={id:caseID,kind,request,plan_id:id(103),route_id:id(81),payment_ref:'fixture-auth-08',
      allocations:[{component_id:share.component_id,amount_minor:String(n),liability_minor:String(n),loss_minor:'0'}],audit:st.audit};
    st.cases=st.cases.filter(v=>v.case.id!==caseID);
    st.cases.push({case:c,revision,status,external_ref:refund?(mode==='refunded'?'fixture-refund':null):'fixture-dispute'});
    st.cases.sort((a,b)=>a.case.id.localeCompare(b.case.id));st.caseID=caseID;
    if(refund){st.refundAmount=n;st.refundComponent=share.component_id;}
  }
  if(['captured','mismatch','reversed','recovered','refunded'].includes(mode)){
    const seq={captured:140,mismatch:141,reversed:142,recovered:143,refunded:144}[mode];
    const sid=id(seq),kind={captured:'capture',mismatch:'capture',reversed:'dispute',recovered:'recovery',refunded:'refund'}[mode];
    const key=kind==='capture'?st.intent:st.caseID;
    const n=kind==='capture'?+lc.captured_minor: +st.cases.find(c=>c.case.id===key).case.request.money.amount_minor;
    const stamp=new Date(Date.now()-60000).getTime();
    const iso=offset=>new Date(stamp+offset).toISOString();
    const line={evidence_ref:'iu8.'+kind+'.'+key,direction:['capture','recovery'].includes(kind)?'credit':'debit',
      money:{currency:'USD',amount_minor:String(n+(mode==='mismatch'?1:0))},occurred_at:iso(0),target:null};
    const head={statement_ref:'statement-'+sid,evidence_source:'fixture-bank-08',account_id:id(82),
      from_at:iso(-30000),until_at:iso(30000)};
    const input={...head,source_sha256:seq.toString(16).padStart(64,'0'),lines:[line]};
    const summary={...head,revision:seq,statement_id:sid,matched:1,blocking:0,ready:0,unrecorded:0,mismatch:0,
      missing_bank:0,reviewed:0};
    if(!st.reports.has(sid))st.reports.set(sid,{statement:{id:sid,revision:seq,input,
      audit:{...st.audit,created_at:iso(60000)}},summary,
      rows:[{status:'matched',bank:line,internal:line,evidence_ref:line.evidence_ref,action:null}]});
    st.statementID=sid;
  }
  return {intent:st.intent,caseID:st.caseID,statementID:st.statementID,counts:{...st.counts},mode:st.mode};
}
function fixture08View(st) {
  const {life:lc,contract,attempt}=st;
  const installment=contract.installments[0];
  const allocated=st.fund?+lc.captured_minor:0;
  const active=lc.status!=='captured';
  const refund=st.cases.find(v=>v.case.kind==='refund');
  const refunded=refund?.status==='succeeded'?st.refundAmount:0;
  const reduced=refund?st.refundAmount:0;
  const blocked=st.cases.some(v=>['opened','debited','requested'].includes(v.status));
  const sum=(channel)=>st.receipts.filter(x=>x.channel===channel).reduce((s,v)=>s+(+v.money.amount_minor),0);
  const pending=+lc.captured_minor-allocated;
  const due=+lc.money.amount_minor-allocated;
  const positions=installment.shares.map(share=>{
    const cid=share.component_id,n=+share.amount_minor;
    const rem=+attempt.shares.find(x=>x.component_id===cid).amount_minor;
    const adj=cid===st.refundComponent;
    return {installment_id:installment.id,component_id:cid,original_minor:String(n),
      captured_allocated_minor:String(allocated?rem:0),external_received_minor:String(n-rem),
      reduced_minor:String(adj?reduced:0),...(adj&&refunded?{refunded_minor:String(refunded)}:{}),
      due_minor:String(allocated?0:rem),credit_required_minor:String(adj?reduced-refunded:0)};
  });
  const view={contract:st.proof,positions,service_reports:[],installments:[{installment_id:installment.id,
    confirmed_captured_minor:lc.captured_minor,unallocated_minor:String(pending),
    active_intent_id:active?lc.intent_id:null,overdue:false}]};
  const summary={booking_id:contract.booking_id,currency:'USD',revision:st.receipts.length,
    status:active||blocked||pending?'review':'paid',total_minor:String(+contract.money.amount_minor-reduced),
    cash_minor:String(sum('cash')),external_bank_minor:String(sum('external_bank')),online_minor:String(allocated-refunded),
    active_attempts:active?1:0,returns_blocked:blocked,unallocated_minor:String(pending),due_minor:String(due),
    credit_required_minor:String(reduced-refunded)};
  return {view,summary};
}
async function keplerFetch(req) {
  if(!fixture08)keplerFixture('reset');
  const st=fixture08, id=fixture08ID, url=new URL(req.url), path=url.pathname;
  const fail08=()=>{st.counts.invalid++;return Response.json({error:'invalid-test-request'},{status:409});};
  const headers=req.headers;
  if(url.origin!=='https://payments-sandbox.iumrah.app' || headers.get('cf-access-client-id')!=='fixture-access-id-08' ||
    headers.get('cf-access-client-secret')!=='fixture-access-secret-08')return fail08();
  const role=Object.values(fixture08Roles).find(v=>headers.get('authorization')==='Bearer fixture-08-'+v);
  if(!role)return fail08();
  if(path==='/v1/context'&&req.method==='GET')return Response.json({role,api_version:'v1',
    tenant_id:id(80),money_movement_enabled:false,capabilities:[]});
  const post=req.method==='POST', key=headers.get('idempotency-key');
  if(post!==Boolean(key)||(!post&&req.method!=='GET'))return fail08();
  const request=post?await req.json():null, reqKey=JSON.stringify([role,path,request]);
  if(post&&st.keys.has(key)){
    const prev=st.keys.get(key);
    return reqKey===prev.reqKey?Response.json(prev.reply):fail08();
  }
  function ack(reply,name=null,status=201) {
    if(name)st.counts[name]++;
    st.keys.set(key,{reqKey,reply:JSON.parse(JSON.stringify(reply))});
    return Response.json(reply,{status});
  }
  const audit=st.audit,intent=st.intent;
  if(post&&role==='travel_operator'&&path==='/v1/travel/contracts'){
    if(st.contract || request.money.currency!=='USD' || request.installments.length!==1)return fail08();
    st.contract=request;st.proof={id:request.booking_id,request,audit};
    return ack(st.proof);
  }
  if(!st.contract)return fail08();
  const contract=st.contract, booking_id=contract.booking_id,prefix='/v1/travel/bookings/'+booking_id;
  const payment='/v1/payment-intents/'+intent, plan='/v1/settlement/plans/'+id(103);
  const installment=contract.installments[0],installment_id=installment.id;
  if(post&&role==='collection_recorder'&&path===prefix+'/external-payments'){
    if(!['cash','external_bank'].includes(request.channel)||request.kind!=='receipt' || st.attempt)return fail08();
    st.receipts.push(request);
    return ack({id:id(200+st.receipts.length),booking_id,revision:st.receipts.length,request,
      shares:fixture08Shares(installment,+request.money.amount_minor).filter(x=>+x.amount_minor).map(x=>({...x,installment_id})),audit},'receipt');
  }
  if(post&&role==='travel_operator'&&path===prefix+'/attempts'&&request.installment_id===installment_id){
    const total=+contract.money.amount_minor-st.receipts.reduce((sum,r)=>sum+(+r.money.amount_minor),0);
    const money={currency:'USD',amount_minor:String(total)};
    const shares=fixture08Shares(installment,total);
    const components=shares.map(s=>({...contract.components.find(c=>c.definition.id===s.component_id).definition,
      rule:{kind:'fixed',amount_minor:s.amount_minor}}));
    st.life={intent_id:intent,money,status:'draft',revision:0,authorized_minor:'0',captured_minor:'0',
      released_minor:'0',last_operation:null,authorization_provider_id:null};
    st.attempt={id:id(102),intent_id:intent,booking_id,installment_id,money,shares,
      settlement_plan:{collection_account_id:contract.collection_account_id,components},audit};
    return ack(st.attempt,'attempt');
  }
  if(!st.attempt)return fail08();
  const money=st.attempt.money;
  if(post&&role==='settlement_operator'&&path===payment+'/settlement-plan'){
    if(JSON.stringify(request)!==JSON.stringify(st.attempt.settlement_plan))return fail08();
    return ack({id:id(103),intent_id:intent,booking_id,money,collection_account_id:contract.collection_account_id,
      components:request.components.map(definition=>({definition,initial_budget_minor:definition.rule.amount_minor})),audit},'plan');
  }
  if(post&&role==='checkout_operator'&&path==='/v1/checkout-sessions'&&request.intent_id===intent){
    const now=Date.now();
    st.session={id:id(600+st.counts.checkout),request,money,created_at:new Date(now).toISOString(),expires_at:new Date(now+900000).toISOString()};
    return ack(st.session,'checkout');
  }
  const lc=st.life;
  if(!post&&role==='checkout_operator'&&path==='/v1/checkout-sessions/'+st.session.id){
    return Response.json({session:st.session,status:!lc.revision?'open':'payment_started',payment_status:lc.status,
      observed_at:new Date().toISOString()});
  }
  if(!post&&role==='checkout_operator'&&path==='/v1/checkout-sessions/'+st.session.id+'/payment-methods'){
    return Response.json({session_id:st.session.id,methods:['card'],observed_at:new Date().toISOString()});
  }
  if(role==='payment_operator'){
    if(!post&&path===payment+'/lifecycle')return Response.json(lc);
    if(post&&path===payment+'/lifecycle/commands'){
      const auth=request.kind==='authorize';
      if(auth?lc.status!=='draft':request.kind!=='capture'||lc.status!=='authorized'||
        request.money?.amount_minor!==money.amount_minor||request.money.currency!=='USD')return fail08();
      lc.last_operation={id:id(auth?104:105),kind:request.kind,money,phase:'queued',
        provider_route:auth?null:id(81),provider_operation_id:null};
      lc.status=auth?'awaiting_authorization':'capture_pending';lc.revision++;
      return ack(lc,request.kind,202);
    }
    if(post&&path===payment+'/routing/plan'&&lc.status==='awaiting_authorization'&&request.method==='card'){
      return ack({id:id(106),intent_id:intent,operation_id:lc.last_operation.id,revision:1,request,money,
        environment:'sandbox',created_at:new Date().toISOString(),selected_route_id:id(81),candidates:[]},'route');
    }
  }
  if(!post&&role==='travel_operator'&&path===prefix)return Response.json(fixture08View(st).view);
  if(!post&&role==='travel_operator'&&path===prefix+'/collection-summary')return Response.json(fixture08View(st).summary);
  if(!post&&role==='refund_reader'&&path===payment+'/returns')return Response.json(st.cases);
  if(lc.status==='captured'&&role==='settlement_operator'){
    if(!post&&path===plan+'/funding-evidence')return Response.json({plan_id:id(103),intent_id:intent,currency:'USD',next_after:null,
      entries:[{capture_event_id:id(111),operation_id:lc.last_operation.id,sequence:lc.revision,observed_at:new Date().toISOString(),
        money,allocation:st.fund?'allocated':'unallocated',funding_id:st.fund?.id??null,journal_id:st.fund?.journal_id??null}]});
    if(post&&path===plan+'/funding'&&request.capture_event_id===id(111)){
      if(st.fund)return fail08();
      st.fund={id:id(112),plan_id:id(103),capture_event_id:id(111),money,shares:st.attempt.shares,journal_id:id(113),audit};
      return ack(st.fund,'funding');
    }
    if(!post&&path==='/v1/settlement/funding/'+id(112)&&st.fund)return Response.json(st.fund);
  }
  if(!post&&role==='financial_auditor'&&path.startsWith('/v1/treasury/statements/')){
    const report=st.reports.get(path.split('/').pop());
    if(report)return Response.json(report);
  }
  return fail08();
}
function fixture08Shares(installment,total){
  const sum=installment.shares.reduce((s,v)=>s+(+v.amount_minor),0);
  const entries=installment.shares.map(v=>({component_id:v.component_id,n:total*Number(v.amount_minor)}));
  let rest=total-entries.reduce((s,v)=>s+Math.floor(v.n/sum),0);
  entries.sort((a,b)=>b.n%sum-a.n%sum||a.component_id.localeCompare(b.component_id));
  return entries.map(v=>({component_id:v.component_id,amount_minor:String(Math.floor(v.n/sum)+(rest-->0?1:0))}))
    .sort((a,b)=>a.component_id.localeCompare(b.component_id));
}
