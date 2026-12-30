/**
 * Orchestrates a deliberately fixed, synthetic departure through Master 02–10.
 * ctx.call invokes the bundled Rust service, with server-selected principals.
 * No client-supplied URLs, statements, file data, prices or customer details.
 * Money is always in USD cents. Dates for the trip clock are Makkah civil days.
 */
import { pages } from './trip-pages.mjs'

const DAY = 86400
const APPLE_EPOCH = 978307200
const PRICE = 150000
const PREPAYMENT = 50000
const GUEST = 'Aziz Karimov'
const SERVICES = [
  ['flight', 'Перелёт', 46000],
  ['hotel', 'Отели Мекки и Медины', 21000],
  ['visa', 'Виза', 12500],
  ['transfer', 'Автобус', 5500],
  ['guide', 'Сопровождение гида', 6000],
  ['meal', 'Питание', 6000],
  ['ziyarat', 'Зиярат', 3000],
]

function ensure(condition, code) {
  if (!condition) throw new Error('TRIP_' + code)
}

function supplierRoute(mode, component) {
  return mode === 'iumrah' || (mode === 'hybrid' && component === 'hotel') ? 'iumrah' : 'manual'
}

class Trip {
  constructor(ctx) {
    this.ctx = ctx
    this.state = ctx.state
    this.t = this.state.trip ??= {}
    this.view = this.state.view
    this.org = this.state.org
    this.mode = this.state.mode
    this.sales = this.org + '/active-sales'
    this.finance = this.org + '/finance'
    this.payables = this.org + '/payables'
    this.buyer = this.org + '/supply'
    this.seller = '/api/business/v1/organizations/' + this.state.supplier + '/supply'
  }

  get journey() { return this.org + '/journey/' + this.t.departure }
  get salePath() { return this.sales + '/' + this.t.sale }
  get work() { return this.org + '/departures/' + this.t.departure }
  get closePath() { return this.org + '/departure-close/' + this.t.departure }
  get fulfillment() { return this.work + '/fulfillment' }
  get day() { return this.view.startDay }
  get uzDay() { return Math.floor((this.ctx.now + 18000) / DAY) }

  id() { return this.ctx.uuid() }
  read(path, actor = 'owner') { return this.ctx.call('GET', path, null, actor) }
  put(path, body) { return this.ctx.call('PUT', path, body) }
  post(path, body, actor = 'owner') { return this.ctx.call('POST', path, body, actor) }

  async entry(kind, amountMinor, note, fields = {}) {
    const {revision} = await this.read(this.finance + '/revision')
    return this.post(this.finance + '/entries', {id: this.id(), revision, kind, amountMinor, note, ...fields})
  }

  async schedule(path, fields) {
    const {revision} = await this.read(this.journey + '/page/0')
    return this.put(this.journey + path, {expectedRevision: revision, ...fields})
  }

  async plan() {
    const now = this.ctx.now - APPLE_EPOCH
    const create = async (kind, payload) => {
      const id = this.id().toUpperCase()
      const plan = {id, revision: 0, updatedAt: now, archived: false, ...payload}
      const answer = await this.put(this.org + '/planning/' + kind + '/' + id, {plan, expectedRevision: 0})
      return answer.plan
    }
    const product = await create('product', {
      name: 'Комфорт', category: 'Comfort', source: 'mixed', origin: 'Ташкент',
      makkahNights: 2, madinahNights: 1, flightPlan: 'Ташкент — Джидда, Медина — Ташкент',
      makkahHotelPlan: 'Мекка', madinahHotelPlan: 'Медина', transportPlan: 'Автобус',
      visaPlan: 'Виза', guidePlan: 'Встреча в аэропорту', inclusions: 'Сопровождение гида',
      mealPlan: 'Завтраки', ziyaratPlan: 'Зиярат', conditions: 'Учебный выезд',
      currency: 'USD', targetPrice: String(PRICE / 100)
    })
    const rooms = {single: 0, twin: 25, triple: 0, quad: 0}
    const dep = await create('departure', {
      name: 'Комфорт · Ташкент', product, startDate: now + DAY * 45, endDate: now + DAY * 49,
      salesDeadline: now + DAY * 35, minimum: 1, maximum: 50, targetPrice: product.targetPrice,
      flightResource: 'Перелёт', hotelResource: 'Двухместный номер', transferResource: 'Автобус',
      visaResource: 'Виза', guideResource: 'Гид', responsibleRole: 'Operator', directSales: true,
      capacityPlan: {makkah: rooms, madinah: rooms, vehicles: [{id: this.id(), count: 1, seats: 50}],
        flightSeats: 50, returnSeats: 50}
    })
    this.t.departure = dep.id
    const {members, departure} = await this.read(this.work)
    const owner = members.find(m => m.role === 'owner')
    const day = departure.startDay
    this.t.group = this.id()
    // Each operational duty has an assigned member. In the managed flow
    // actual supplier orders and issued documents remain separate prerequisites.
    const tasks = SERVICES.map(([component, title]) => ({
      id: this.id(), component, title, route: supplierRoute(this.mode, component),
      dueDay: day - 2, serviceDay: day, status: 'done', assigneeID: owner.id,
      memberToken: owner.token, groupID: this.t.group, assignmentValid: true
    }))
    await this.put(this.work, {
      expectedRevision: 0, planRevision: dep.revision, mode: this.mode, budgetMinor: 120000, currency: 'USD',
      groups: [{id: this.t.group, name: 'Комфорт', seats: 50}], tasks
    })
    const report = await this.read(this.closePath)
    ensure(report.mode === this.mode && report.phase === 'planned', 'PLAN')
    Object.assign(this.view, {startDay: report.startDay, endDay: report.endDay,
      day: Math.floor((this.ctx.now + 10800) / DAY), phase: report.phase})
  }

  async sale() {
    const inventory = await this.read(this.sales + '/inventory')
    const trip = inventory.items.find(row => row.groupID === this.t.departure)
    ensure(trip?.open && trip.available > 0, 'NO_SEAT')
    const {sale} = await this.post(this.sales, {
      id: this.id(), groupID: this.t.departure, groupRevision: trip.groupRevision, party: 1
    })
    this.t.sale = sale.id
    const primary = await this.put(this.salePath + '/contact', {
      expectedRevision: sale.revision,
      contact: {name: GUEST, phone: '+998900000001', backupPhone: '+998900000002',
        email: 'aziz@example.invalid', channels: ['sms'], notificationConsent: true}
    })
    const person = await this.put(this.salePath + '/travelers/1', {
      expectedRevision: primary.sale.revision,
      fields: {firstName: 'Aziz', lastName: 'Karimov', passport: 'DEMO12567', nationality: 'UZB',
        sex: 'M', birth: '1985-03-10', expiry: '2036-02-18', verified: true},
      consent: true, pages: [pages.traveler], scanConsent: true, retentionDays: 30
    })
    ensure(person.sale.totalMinor === PRICE, 'PRICE')
    const checked = await this.put(this.salePath + '/portal', {
      expectedRevision: person.sale.revision, kind: 'uz', confirmed: true,
      amountMinor: person.sale.totalMinor, registration: 'DEMO-123', contract: 'DEMO-456',
      invoice: 'INV-' + this.id().replaceAll('-', ''), day: this.uzDay
    })
    ensure(checked.portal.canReserve, 'RESERVATION')
    await this.put(this.salePath + '/reserve', {expectedRevision: checked.sale.revision})
    await this.schedule('/group/' + this.t.group, {
      bus: 'Автобус 01', meeting: 'Ташкент, терминал 2', meetingAt: this.day * DAY + 10800,
      program: 'Мекка и Медина', guideName: 'Гид группы', guidePhone: '+998900000003', guideConsent: true
    })
    await this.schedule('/person/' + this.t.sale + '/1', {
      makkahHotel: 'Мекка', makkahRoom: '101', madinahHotel: 'Медина', madinahRoom: '201',
      groupID: this.t.group, sharePhone: false
    })
    this.view.reference = sale.id.slice(0, 8).toUpperCase()
  }

  async collect(balance) {
    const before = await this.read(this.salePath)
    const amount = balance ? before.sale.cashDueMinor : PREPAYMENT
    ensure(before.sale.state === 'reserved' && amount === (balance ? PRICE - PREPAYMENT : PREPAYMENT), 'DUE')
    await this.entry('collect', amount, balance ? 'Доплата по брони' : 'Предоплата по брони', {saleID: this.t.sale})
    const detail = await this.read(this.salePath)
    ensure(detail.portal.paidMinor === (balance ? PRICE : PREPAYMENT), 'COLLECT')
    const checked = await this.put(this.salePath + '/portal', {
      expectedRevision: detail.sale.revision, kind: 'payment', confirmed: true,
      amountMinor: detail.portal.paidMinor, receipt: 'PAY-' + this.id().replaceAll('-', ''), day: this.uzDay
    })
    ensure(checked.portal.canFinish, 'RECEIPT')
    await this.project()
  }

  async supplierOrder(component, title, amountMinor) {
    const isHotel = component === 'hotel'
    const unit = isHotel ? 'room_night' : ['flight','visa'].includes(component) ? 'person' : 'group'
    const {stock} = await this.post(this.seller + '/catalog', {
      id: this.id(), revision: 0, component, code: 'DEMO-' + this.view.reference + '-' + component.toUpperCase(),
      title, unit, currency: 'USD', capacity: 50,
      tariffMinor: isHotel ? amountMinor / 3 : amountMinor, startDay: this.day, endDay: this.view.endDay,
      releaseDays: 3, paymentDays: 7, cancelDays: 4, depositBps: component === 'visa' ? 10000 : 2500,
      holdMinutes: 1440, published: true, archived: false, exceptions: []
    }, 'supplier')
    const spec = {
      departure: this.t.departure, groupID: this.t.group, quantity: 1, component,
      source: 'catalog', listingID: stock.id, listingRevision: stock.revision,
      startDay: this.day, endDay: this.day + (isHotel ? 2 : 0)
    }
    const {quote} = await this.post(this.buyer + '/preview', spec)
    ensure(quote.totalMinor === amountMinor && quote.canHold, 'QUOTE')
    const {order} = await this.post(this.buyer, {id: this.id(), action: 'hold', spec, token: quote.token})
    if (this.mode === 'hybrid') {
      const sent = await this.post(this.buyer + '/' + order.id, {
        id: this.id(), revision: order.revision, action: 'submit'
      })
      ensure(sent.order.status === 'pending', 'SUBMIT')
    }
    return order.id
  }

  async externalFlight() {
    const spec = {
      departure: this.t.departure, groupID: this.t.group, quantity: 1, component: 'flight',
      source: 'manual', startDay: this.day, endDay: this.day,
      manualName: 'Авиакомпания', manualUnit: 'person', manualCurrency: 'USD',
      manualTariffMinor: this.view.orders.find(o => o.component === 'flight').amountMinor
    }
    const {quote} = await this.post(this.buyer + '/preview', spec)
    const {order} = await this.post(this.buyer, {
      id: this.id(), action: 'record', spec, token: quote.token, reference: 'DEMO-AIR-' + this.view.reference
    })
    ensure(order.status === 'recorded', 'FLIGHT')
    this.t.externalFlight = order.id
  }

  async order() {
    // The manual supplier sends a single bill with the listed price breakdown.
    // In hybrid mode the airline has its own recorded direct order as well.
    this.view.orders = SERVICES.map(([component, , amountMinor]) => {
      const route = supplierRoute(this.mode, component)
      return {component, route, amountMinor, status: route === 'manual' ? 'recorded' : 'pending'}
    })
    this.t.partners = {}
    if (this.mode === 'hybrid') await this.externalFlight()
    const localAmount = this.view.orders
      .filter(o => o.route === 'manual' && !(this.t.externalFlight && o.component === 'flight'))
      .reduce((sum, item) => sum + item.amountMinor, 0)
    if (localAmount > 0) {
      const invoice = await this.entry('invoice', localAmount, 'Счёт за услуги группы', {groupID: this.t.departure})
      this.t.local = {id: invoice.id, amountMinor: localAmount}
    }
    for (const [component, title, amount] of SERVICES) {
      if (supplierRoute(this.mode, component) === 'iumrah') {
        this.t.partners[component] = await this.supplierOrder(component, title, amount)
      }
    }
    if (this.mode === 'iumrah') {
      const initial = await this.read(this.fulfillment)
      const limited = await this.post(this.fulfillment, {
        id: this.id(), action: 'limit', witness: initial.witness, limitMinor: 110000
      })
      const sent = await this.post(this.fulfillment, {
        id: this.id(), action: 'run', witness: limited.witness
      })
      const issued = sent.services.flatMap(s => s.orders)
      ensure(issued.length === SERVICES.length && issued.every(o => o.status === 'pending'), 'SUBMIT')
    }
  }

  async approve() {
    for (const row of this.view.orders.filter(o => o.route === 'iumrah')) {
      const path = this.seller + '/' + this.t.partners[row.component]
      const {order} = await this.read(path, 'supplier')
      ensure(order.status === 'pending' && order.quote.totalMinor === row.amountMinor, 'PENDING')
      const answer = await this.post(path, {
        id: this.id(), revision: order.revision, action: 'confirm',
        reference: 'DEMO-' + row.component.toUpperCase() + '-' + this.view.reference
      }, 'supplier')
      ensure(answer.order.status === 'confirmed', 'CONFIRM')
      row.status = 'confirmed'
    }
  }

  async pay() {
    if (this.t.local) {
      await this.entry('settle', this.t.local.amountMinor, 'Оплата услуг напрямую', {
        reference: this.t.local.id, source: 'bank'
      })
    }
    if (this.mode !== 'manual') {
      let book = await this.read(this.payables)
      const send = async (action, args) => {
        const id = this.id()
        book = await this.post(this.payables, {id, action, revision: book.revision, ...args})
        return id
      }
      const invoice = (orderIDs, channel, prefix) => send('invoice', {
        orderIDs, channel, number: prefix + '-' + this.view.reference, dueDay: this.day - 7
      })
      if (this.t.externalFlight) {
        const ticket = book.orders.find(o => o.id === this.t.externalFlight)
        ensure(ticket?.mode === 'hybrid', 'ROUTE')
        await invoice([ticket.id], 'manual', 'AIR')
        await send('pay', {
          supplier: ticket.supplier, channel: 'manual', account: 'bank', amountMinor: ticket.totalMinor,
          feeMinor: 0, recipient: ticket.supplierName, reference: 'AIR-' + this.view.reference,
          allocations: [{orderID: ticket.id, amountMinor: ticket.totalMinor}]
        })
        ensure(book.orders.find(o => o.id === ticket.id)?.paidMinor === ticket.totalMinor, 'AIR_PAYMENT')
      }
      const rows = this.view.orders.filter(o => o.route === 'iumrah')
      const orders = rows.map(row => {
        const order = book.orders.find(o => o.id === this.t.partners[row.component])
        ensure(order?.supplier === this.state.supplier && order.totalMinor === row.amountMinor, 'PAYEE')
        return order
      })
      const terms = orders[0].partner
      ensure(terms && orders.every(o => o.partner?.recipient === terms.recipient), 'CHANNEL')
      const allocations = orders.map(o => ({orderID: o.id, amountMinor: o.totalMinor}))
      const amountMinor = allocations.reduce((sum, part) => sum + part.amountMinor, 0)
      const feeMinor = Math.ceil(amountMinor * terms.feeBps / 10000) + terms.fixMinor
      await invoice(orders.map(o => o.id), 'kepler', 'GROUP')
      this.t.transfer = await send('pay', {
        supplier: this.state.supplier, channel: 'kepler', account: 'bank', amountMinor, feeMinor,
        recipient: terms.recipient, allocations
      })
      const transfer = book.payments.find(p => p.id === this.t.transfer)
      ensure(transfer?.status === 'reserved', 'RESERVE')
      this.view.heldMinor = transfer.amountMinor + transfer.feeMinor
    }
    for (const row of this.view.orders) row.status = row.route === 'manual' ? 'paid' : 'reserved'
    await this.project()
  }

  async reconcile() {
    const statementID = await this.ctx.debit(this.t.transfer)
    const {revision} = await this.read(this.payables)
    const book = await this.post(this.payables, {
      id: this.id(), action: 'reconcile', revision, paymentID: this.t.transfer, statementID
    })
    const transfer = book.payments.find(p => p.id === this.t.transfer)
    ensure(transfer?.status === 'paid', 'STATEMENT')
    for (const row of this.view.orders.filter(o => o.route === 'iumrah')) {
      const order = book.orders.find(o => o.id === this.t.partners[row.component])
      ensure(order?.paidMinor === row.amountMinor && order.heldMinor === 0, 'ALLOCATION')
      row.status = 'paid'
    }
    this.view.heldMinor = 0
    this.view.feeMinor = transfer.feeMinor
    await this.project()
  }

  async documents() {
    const path = '/document/' + this.t.sale + '/1/'
    this.t.versions = {}
    for (const kind of ['ticket', 'voucher', 'visa']) {
      const issued = await this.schedule(path + kind, {name: GUEST, verified: true, pages: [pages[kind]]})
      this.t.versions[kind] = issued.revision
    }
    const report = await this.read(this.closePath)
    ensure(report.tickets === 1 && report.visas === 1 && report.vouchers === 1, 'DOCUMENTS')
    if (this.mode === 'iumrah') ensure((await this.read(this.fulfillment)).ready, 'FULFILLMENT')
    this.view.documents = report.tickets + report.visas + report.vouchers
  }

  async transition(action, note, expected) {
    const report = await this.read(this.closePath)
    ensure(!report.blockers.length, 'BLOCKED_' + report.blockers.join('_'))
    const committed = await this.post(this.closePath, {
      id: this.id(), action, revision: report.revision, stamp: report.stamp, note
    })
    ensure(committed.phase === expected, 'TRANSITION')
    this.view.phase = committed.phase
    return committed
  }

  async gather() {
    await this.transition('gather', 'Начало сбора группы', 'gathering')
    await this.schedule('/check/' + this.t.sale + '/1', {attendance: 'present', issue: ''})
    const report = await this.read(this.closePath)
    ensure(report.present === 1 && report.blockers.every(code => code === 'DATE'), 'ATTENDANCE')
    this.view.attended = true
  }

  async move(action) {
    const outbound = action === 'depart'
    this.state.tripDay = outbound ? this.day : this.view.endDay
    const report = await this.transition(action,
      outbound ? 'Группа отправлена' : 'Группа вернулась', outbound ? 'departed' : 'returned')
    if (!outbound) ensure(report.blockers.includes('DEBT'), 'DEBT')
    this.view.day = this.state.tripDay
  }

  async audit() {
    for (const bank of [false, true]) {
      const ledger = await this.read(this.finance)
      const account = bank ? 'bank' : ledger.uid
      const pockets = ledger.pockets.filter(row => row.account === account)
      ensure(pockets.length > 0, 'POCKETS')
      const counts = Object.fromEntries(pockets.map(row => [row.currency, row.amountMinor]))
      const total = pockets.reduce((sum, row) => sum + row.bookMinor, 0)
      await this.entry(bank ? 'bankCheck' : 'count', total, bank ? 'Сверка счёта' : 'Пересчёт кассы', {counts})
    }
    const ledger = await this.read(this.finance)
    for (const account of [ledger.uid, 'bank']) {
      const latest = ledger.checks.find(row => row.account === account)
      ensure(latest?.balanced && !latest.dirty, 'AUDIT')
    }
    const report = await this.project()
    ensure(!report.blockers.length && report.financial.dueMinor === 0, 'NOT_RECONCILED')
  }

  async close() {
    const done = await this.transition('close', 'Остатки сверены, выезд закрыт', 'closed')
    const report = await this.project()
    const cost = this.view.orders.reduce((sum, row) => sum + row.amountMinor, 0) + this.view.feeMinor
    ensure(report.phase === 'closed' && report.financial.expenseMinor === cost &&
      report.financial.paidMinor === PRICE && report.financial.profitMinor === PRICE - cost &&
      done.history[0].profitMinor === report.financial.profitMinor, 'CLOSED_LEDGER')
  }

  async project() {
    const report = await this.read(this.closePath)
    const {totals} = await this.read(this.finance)
    const {paidMinor, expenseMinor} = report.financial
    Object.assign(this.view, {paidMinor, expenseMinor, profitMinor: paidMinor - expenseMinor,
      bankMinor: totals.bankMinor, cashMinor: totals.cashMinor, phase: report.phase})
    return report
  }
}

export async function advance(ctx, action) {
  const trip = new Trip(ctx)
  switch (action) {
    case 'plan': return trip.plan()
    case 'sale': return trip.sale()
    case 'advance': return trip.collect(false)
    case 'order': return trip.order()
    case 'approve': return trip.approve()
    case 'pay': return trip.pay()
    case 'reconcile': return trip.reconcile()
    case 'documents': return trip.documents()
    case 'gather': return trip.gather()
    case 'depart': return trip.move('depart')
    case 'return': return trip.move('return')
    case 'balance': return trip.collect(true)
    case 'audit': return trip.audit()
    case 'close': return trip.close()
    default: throw new Error('TRIP_ACTION')
  }
}
