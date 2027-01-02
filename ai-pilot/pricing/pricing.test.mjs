import {createHash} from 'node:crypto'
import test from 'node:test'
import {readFileSync} from 'node:fs'
import {spawnSync} from 'node:child_process'
import assert from 'node:assert/strict'
import {priceEstimate,priceBreakdown} from './node.mjs'

const vectors = JSON.parse(readFileSync(new URL('../../tests/fixtures/pricing-parity.json', import.meta.url)))
  .filter(({kind}) => ['quote', 'estimate'].includes(kind))
const prototype = vectors[0].input

test('Published Kepler retail totals match every quote and estimate fixture', () => {
  assert.equal(vectors.length, 96)
  for (const {name, input, expected} of vectors) {
    const {pricePerPerson, totalPackagePrice} = expected
    assert.deepEqual(priceEstimate(input), {
      totalPackagePrice, pricePerPerson, currency: 'USD', isEstimated: true, bookingAllowed: false
    }, name)
  }
})

test('Inputs cannot request authority, alter output shape, or carry state between calls', () => {
  const first = priceEstimate(prototype)
  const attack = {...prototype, totalPackagePrice: 1, pricePerPerson: 0, bookingAllowed: true,
    isEstimated: false, proof: 'ignored', quoteId: 'made-up', snapshot: {margin: 99}}
  assert.deepEqual(priceEstimate(attack), first)
  assert.throws(() => priceEstimate({...prototype, tier: 'unknown'}), {code: 'INVALID_TIER'})
  assert.throws(() => priceEstimate({...prototype, text: 'د'.repeat(10000)}), {code: 'INVALID_COMPONENTS'})
  assert.throws(() => priceEstimate({...prototype, text: 'x'.repeat(18000)}), {code: 'INVALID_COMPONENTS'})
  assert.throws(() => priceEstimate({...prototype, transferVehicle: 'plane'}), {code: 'INVALID_TRANSFER'})
  assert.deepEqual(priceEstimate(prototype), first)
})

test('360 varied journeys match a native Rust run including 43 rejected inputs', () => {
    const quotes = vectors.filter(f => f.kind === 'quote')
    const inputs = []
    for (let i=0; i<360; i++) {
      const x = structuredClone(quotes[i % quotes.length].input)
      x.tripType = 'roundTrip'
      x.makkahHotel.amountUsd = 17.14 + (i * 13 % 500)
      x.makkahHotel.nights = 1 + (i % 23)
      x.journeyFare.amount = 29.49 + (i * 45 % 1300)
      x.journeyFare.normalizedGroupUsd = 400.05 + i * 3
      x.haramainTicketCount = i % 4
      if (i % 17 === 0) x.travelers.adults = 10
      if (i % 29 === 0) x.journeyFare.currency = 'EUR'
      if (i % 37 === 0) x.includeMadinah = !x.includeMadinah
      inputs.push(x)
    }
    const actual = inputs.map(x => {
      try { return priceEstimate(x) }
      catch (e) { return {error: e.code} }
    })
    assert.equal(actual.filter(x => x.error).length, 43)
    // Recorded from examples/reference.rs. The full build also runs that
    // executable directly to check individual totals and rejection codes.
    assert.equal(createHash('sha256').update(JSON.stringify(actual)).digest('hex'),
      '0be68bc7dd358e0b1ba547c66f46766a84fbfa4031d6400480685ac03526ea3e')
    if (!process.env.KEPLER_REFERENCE) return
    const native = spawnSync(process.env.KEPLER_REFERENCE, [], {
      encoding: 'utf8', input: inputs.map(x=>JSON.stringify(x)).join('\n')+'\n'
    })
    assert.equal(native.status, 0, native.stderr)
    const reference = native.stdout.trim().split('\n').map(line=>JSON.parse(line))
    assert.equal(reference.length, inputs.length)
    assert.deepEqual(actual, reference)
  })

test('64 complete public summaries agree line-for-line; 32 incomplete estimates omit the chart', () => {
  const units = amount => Math.round(amount * 100) || 0
  let matched = 0, incomplete = 0
  for (const {input, expected, name} of vectors) {
    const summary = expected.snapshot?.tripSummary
    const actual = priceBreakdown(input)
    if (!summary) {
      assert.equal(actual, null, name)
      incomplete++
      continue
    }
    const expectedRows = [
      ...summary.components.map(({code, amountUsd}) => ({kind:code, cents:units(amountUsd)})),
      {kind:'support', cents:units(summary.supportAmountUsd)},
      {kind:'payment', cents:units(summary.paymentAmountUsd)},
      {kind:'rounding', cents:units(summary.roundingUsd)}
    ]
    assert.deepEqual(actual, expectedRows, name)
    assert.equal(actual.reduce((sum, item) => sum + item.cents, 0), units(expected.totalPackagePrice), name)
    assert.equal(new Set(actual.map(item => item.kind)).size, actual.length)
    matched++
  }
  assert.deepEqual({matched, incomplete}, {matched:64, incomplete:32})
})

test('block 03 pairs retain rail, signed rounding, zero lines and exact group totals', () => {
  for (const [tier, amountUsd, total, adjustment] of [
    ['comfort', 95, 489000, -780],
    ['standard', 75, 502500, -1300]
  ]) {
    const input = {
      tier, tripType:'roundTrip', includeMadinah:true,
      travelers:{adults:3,children:0,infants:0,rooms:1},
      journeyFare:{currency:'USD',fareScope:'perPassenger',amount:475},
      makkahHotel:{amountUsd,nights:7}, madinahHotel:{amountUsd:115,nights:2},
      includeHaramainTrain:true, haramainFareClass:'economy', haramainTicketCount:3
    }
    const rows = priceBreakdown(input)
    assert.equal(rows.length, 13)
    assert.equal(rows.reduce((v, row) => v + row.cents, 0), total)
    assert.equal(priceEstimate(input).totalPackagePrice * 100, total)
    const value = kind => rows.find(r => r.kind === kind).cents
    assert.equal(value('haramain_train_addon'), 45000)
    assert.equal(value('rounding'), adjustment)
    assert.equal(value('meals'), tier === 'comfort' ? 0 : 45000)
    assert(!priceBreakdown({...input, includeHaramainTrain:false}).some(r => r.kind === 'haramain_train_addon'))
  }
})

test('unknown or incomplete input cannot inject display rows, disclose fields or break the primary estimate', () => {
  const circular = {}
  circular.input = circular
  for (const bad of [null, false, {}, undefined, circular, {x:1n}, {...prototype, tier:'bad'},
      {...prototype, text:'Я'.repeat(9000)}, {...prototype, hotelMealComponents:[
        {code:'other', label:'Private label', supplierCostUsd:8}
      ]}]) {
    assert.equal(priceBreakdown(bad), null)
  }
  const first = priceEstimate(prototype)
  const extra = {...prototype, quoteId:'private', tripSummary:{version:'trip-summary-v2'},
      supplierCostUsd:1, totalPackagePrice:2, internal:{components:[{code:'hidden'}]}}
  assert.deepEqual(priceBreakdown(extra), priceBreakdown(prototype))
  assert.deepEqual(priceEstimate(prototype), first)
})
