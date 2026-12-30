(() => {
  'use strict';
  const page = document.getElementById('page');
  const notice = document.getElementById('notice');
  let invitation = /^#invite=([A-Za-z0-9_-]{43})$/.exec(location.hash)?.[1];
  history.replaceState(null, '', location.pathname);
  let preview, access, expires, timer, version = 0, waiting = false;
  const names = {ticket:'Авиабилет', visa:'Виза', voucher:'Ваучер'};
  const messages = {
    IDENTITY_MISMATCH:'Сверьте имя, фамилию и номер с паспортом. Если данные верны, обратитесь к менеджеру.',
    INVALID_CODE:'Код неверный или истёк. Проверьте его или запросите новый.',
    CHANNEL_UNAVAILABLE:'Этот способ недоступен. Выберите другой или свяжитесь с менеджером.',
    CODE_UNAVAILABLE:'Не удалось отправить код. Попробуйте другой способ или повторите через минуту.',
    TRY_LATER:'Слишком много запросов. Подождите перед повторной попыткой.',
    DOCUMENT_UNAVAILABLE:'Документ изменился или отозван. Обновите поездку.',
    INVALID_REQUEST:'Проверьте введённые данные.'
  };
  const currency = cents => (cents/100).toLocaleString('ru-RU',{style:'currency',currency:'USD'});
  const date = day => new Date(day*86400000).toLocaleDateString('ru-RU',{dateStyle:'long',timeZone:'UTC'});
  function el(parent, tag, text, cls) {
    const node = document.createElement(tag);
    if (text) node.textContent = text;
    if (cls) node.className = cls;
    parent.append(node);
    return node;
  }
  function action(parent,title,fn,cls) {
    const button = el(parent,'button',title,cls);
    button.type='button';
    button.onclick=()=>run(fn);
    return button;
  }
  function row(parent,label,value) {
    if (!value) return;
    const line=el(parent,'div','','row');
    el(line,'span',label); el(line,'b',value);
  }
  function reset() {
    page.replaceChildren(); notice.textContent='';
    window.scrollTo(0,0);
  }
  function clear(reason) {
    ++version; clearTimeout(timer); waiting=false; access=preview=expires=undefined;
    reset();
    el(page,'h1',reason);
    if (invitation) action(page,'Открыть поездку',open,'primary');
    else el(page,'p','Отсканируйте действующий QR или попросите менеджера прислать новую ссылку.');
  }
  function limit(until) {
    clearTimeout(timer); expires = until*1000;
    timer = setTimeout(expired, Math.max(0,expires-Date.now()));
  }
  function expired() {
    if (preview && Date.now()>=preview.expires*1000) invitation=undefined;
    clear(invitation?'Время просмотра истекло':'Ссылка больше не действует');
  }
  async function request(op,data={},key=invitation) {
    const current=version;
    const controller=new AbortController();
    const timeout=setTimeout(()=>controller.abort(),20000);
    try {
      const response=await fetch('/api/business/v1/trip-access/'+op,{
        method:'POST', mode:'same-origin', credentials:'omit', redirect:'error',
        cache:'no-store',referrerPolicy:'no-referrer',signal:controller.signal,
        headers:{Authorization:'Bearer '+key,'Content-Type':'application/json'},body:JSON.stringify(data)
      });
      const j=await response.json();
      if (current!==version || !response.ok || !j.ok) throw new Error(j.error);
      return j;
    } finally {clearTimeout(timeout)}
  }
  async function run(fn) {
    if (waiting) return;
    const current=version;
    waiting=true; notice.textContent='';
    const controls=page.querySelectorAll('button,select,input');
    controls.forEach(n=>n.disabled=true);
    page.setAttribute('aria-busy','true');
    try {await fn()} catch(e) {
      if (current!==version) return;
      if (e.message==='INVITATION_INACTIVE') {invitation=undefined;clear('Ссылка больше не действует')}
      else if (e.message==='VERIFICATION_REQUIRED') clear('Подтвердите доступ заново');
      else {
        notice.textContent=messages[e.message]||'Не удалось получить данные. Проверьте связь и повторите попытку.';
        notice.scrollIntoView({block:'nearest'});
      }
    } finally {
      if (current===version) {waiting=false;controls.forEach(n=>n.disabled=false)}
      if (!waiting) page.removeAttribute('aria-busy');
    }
  }
  function title() {
    reset(); el(page,'p','Места забронированы','good');
    el(page,'h1',preview.title);
    el(page,'p',date(preview.startDay)+' · '+preview.party+' чел.');
  }
  async function open() {
    try { preview=await request('preview') }
    catch(e) {if (!preview && !page.querySelector('button') && invitation) {
      reset(); el(page,'h1','Моя поездка'); action(page,'Повторить',open,'primary');
    } throw e}
    limit(preview.expires); identity();
  }
  function form(title,copy) {
    const f=el(page,'form'); f.autocomplete='off';
    el(f,'h2',title);el(f,'p',copy);return f;
  }
  function field(f,label,max,kind='input') {
    const n=el(el(f,'label',label),kind);n.required=true;n.autocomplete='off';
    if(kind==='input'){n.maxLength=max;n.spellcheck=false;n.autocapitalize='characters'}
    return n;
  }
  function submit(f,label,fn) {
    el(f,'button',label,'primary').type='submit';
    f.onsubmit=e=>{e.preventDefault();run(fn)};
  }
  function identity() {
    title();
    const f=form('Подтвердите доступ','Укажите данные из паспорта. Вы увидите свои документы и оплату по всей брони.');
    const first=field(f,'Имя',100),last=field(f,'Фамилия',100),passport=field(f,'Номер паспорта',24);
    passport.pattern='[a-zA-Z0-9]{4,24}';
    const channel=field(f,'Куда отправить код',0,'select');
    channel.add(new Option('SMS','sms'));channel.add(new Option('Электронная почта','email'));
    el(f,'small','Отправим код на контакт из брони.');
    submit(f,'Получить код',async()=>{
      const j=await request('challenge',{firstName:first.value.trim(),lastName:last.value.trim(),
        passport:passport.value.trim(),channel:channel.value});
      first.value=last.value=passport.value='';
      confirmCode(j,channel.value);
    });
  }
  function confirmCode(data,channel) {
    title();
    const f=form('Введите код','Проверьте '+(channel==='sms'?'SMS':'почту')+' контактного лица. Код действует 5 минут.');
    const code=field(f,'Код из 6 цифр',6); code.inputMode='numeric';code.autocomplete='one-time-code';code.pattern='[0-9]{6}';
    submit(f,'Открыть поездку',async()=>{
      const j=await request('verify',{challenge:data.challenge,code:code.value});
      access=j.access;limit(j.expires);code.value='';
      title(); action(page,'Загрузить поездку',details,'primary'); await details();
    });
    action(f,'Запросить новый код или изменить данные',identity,'link');
  }
  async function download(doc) {
    const result=await request('document',{kind:doc.kind,version:doc.version},access);
    const raw=atob(result.pdf);
    if(!raw.startsWith('%PDF-') || result.version!==doc.version) throw new Error('DOCUMENT_UNAVAILABLE');
    const file=URL.createObjectURL(new Blob([Uint8Array.from(raw,c=>c.charCodeAt(0))],{type:'application/pdf'}));
    const link=document.createElement('a');link.href=file;link.download='iumrah-'+doc.kind+'.pdf';link.rel='noopener';
    link.click();setTimeout(()=>URL.revokeObjectURL(file),30000);
  }
  async function details() {
    const result=await request('status',{},access);
    const j=result.journey;
    title();limit(result.expires);
    const sum=el(page,'section');
    el(sum,'p',result.dueMinor?'Осталось оплатить':'Бронь оплачена полностью');
    el(sum,'div',currency(result.dueMinor||result.paidMinor),'amount');
    row(sum,'Стоимость поездки',currency(result.totalMinor));row(sum,'Оплачено',currency(result.paidMinor));
    const docs=el(page,'section');el(docs,'h2','Мои документы');
    if (!j?.documents?.length) el(docs,'p','Документы появятся здесь после выдачи.');
    else for(const d of j.documents) if (Object.hasOwn(names,d.kind)) action(docs,names[d.kind]+' · PDF',()=>download(d));
    if (j?.group || j?.bus || j?.meeting || j?.meetingAt || j?.guideName || j?.guidePhone || j?.program) {
      const way=el(page,'section');el(way,'h2',j.group||'Группа');
      row(way,'Автобус',j.bus);row(way,'Место сбора',j.meeting);
      if (j.meetingAt) {
        row(way,'Сбор',new Date(j.meetingAt*1000).toLocaleString('ru-RU',{day:'numeric',month:'long',hour:'2-digit',minute:'2-digit',timeZoneName:'short'}));
      }
      if (j.program) {
        const program=el(way,'div','','programme');
        el(program,'small','Программа');el(program,'p',j.program);
      }
      row(way,'Гид',j.guideName);
      if(/^\+[1-9]\d{8,14}$/.test(j.guidePhone)) el(way,'a','Позвонить гиду').href='tel:'+j.guidePhone;
    }
    if (j?.makkahHotel || j?.madinahHotel) {
      const hotel=el(page,'section');el(hotel,'h2','Проживание');
      row(hotel,'Мекка',[j.makkahHotel,j.makkahRoom].filter(Boolean).join(' · '));
      row(hotel,'Медина',[j.madinahHotel,j.madinahRoom].filter(Boolean).join(' · '));
    }
    action(page,'Обновить',details,'primary');
    action(page,'Завершить просмотр',async()=>{
      const key=access;invitation=undefined;clear('Просмотр завершён');
      await request('logout',{},key);
    },'link');
  }
  document.addEventListener('visibilitychange',()=>{
    if (document.hidden) document.body.hidden = true;
    else {
      if (expires && expires<=Date.now()) expired();
      document.body.hidden = false;
    }
  });
  addEventListener('pageshow',()=>{document.body.hidden=document.hidden});
  addEventListener('pagehide',()=>{invitation=undefined;clear('Просмотр завершён')});
  if (invitation) run(open); else clear('Откройте приглашение');
})();
