// Synthetic rows for an empty in-memory Kepler HOTELS schema only.
// Capture one timestamp for both calls so a Tashkent midnight cannot move a search.
'use strict'
const day = (nowMs, offset) => new Date(nowMs + 5 * 3600000 + offset * 86400000).toISOString().slice(0, 10)

function query(nowMs = Date.now()) {
  return {
    origin: 'TAS', start: day(nowMs, 30), end: day(nowMs, 39),
    adults: 3, children: 0, infants: 0, rooms: 1, route: 'makkahFirst',
    medinaNights: 2, direct: true, train: true
  }
}

function seedSQL(nowMs = Date.now()) {
  const q = query(nowMs)
  const transfer = day(nowMs, 37)
  const checked = new Date(nowMs - 60000).toISOString()
  const expires = new Date(nowMs + 3600000).toISOString()
  const sql = []
  const value = v => typeof v === 'number' ? String(v) : "'" + v.replaceAll("'", "''") + "'"
  function insert(table, row) {
    sql.push('INSERT INTO ' + table + ' (' + Object.keys(row).join(',') + ') VALUES (' +
      Object.values(row).map(value).join(',') + ')')
  }
  for (const [id, name, city, stars, price] of [
    ['pilot-wadi', 'Demo · Wadi', 'Makkah', 4, 95],
    ['pilot-safa', 'Demo · Safa', 'Makkah', 3, 75],
    ['pilot-noor', 'Demo · Noor', 'Madinah', 5, 115]
  ]) {
    const makkah = city === 'Makkah'
    const nights = makkah ? 7 : 2
    insert('hotels', {id, slug:id, name, city, stars, status:'published', lifecycle_state:'published'})
    insert('hotel_amenities', {hotel_id:id,amenity:'Free Wi-Fi',position:0})
    if (id!=='pilot-safa') insert('hotel_amenities', {hotel_id:id,amenity:'Parking',position:1})
    insert('hotel_room_categories', {
      id:id+'-triple', hotel_id:id, category:'TRIPLE', display_name:'Demo · Triple', max_guests:3,
      bed_configuration:'3 single', position:1, active:1
    })
    insert('hotel_price_cache', {
      hotel_id:id, price_basis:'nightly', nightly_price_usd:price, quote_total_usd:price*nights,
      quote_check_in:makkah?q.start:transfer, quote_check_out:makkah?transfer:q.end,
      quote_nights:nights, quote_adults:q.adults, quote_rooms:q.rooms, status:'fresh',
      fetched_at:checked, expires_at:expires
    })
  }
  const fare = 475
  const flight = {
    id:'demo-itinerary', observed_at:checked,
    price:{currency:'USD', status:'verified', amount:fare*q.adults},
    legs:[
      {origin:'TAS', destination:'JED', flight_number:'DM101', airline:'Demo Air', baggage:'20 kg', stops:0,
        departure_at:q.start+'T08:00:00+05:00', arrival_at:q.start+'T11:30:00+03:00'},
      {origin:'MED', destination:'TAS', flight_number:'DM102', airline:'Demo Air', stops:0,
        departure_at:q.end+'T11:00:00+03:00', arrival_at:q.end+'T17:45:00+05:00'}
    ]
  }
  insert('curated_flight_offers', {
    id:'pilot-pair', source_candidate_id:'demo-candidate', source_provider:'ignav',
    outbound_origin:'TAS', outbound_destination:'JED', outbound_date:q.start,
    inbound_origin:'MED', inbound_destination:'TAS', inbound_date:q.end,
    itinerary_json:JSON.stringify(flight), total_fare:flight.price.amount, per_traveler_fare:fare,
    currency:'USD', traveler_count:q.adults, observed_at:checked, published:1,
    created_at:checked, updated_at:checked
  })
  return sql
}

module.exports = { seedSQL, query }
