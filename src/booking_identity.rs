//! Canonical HotelsWorker booking-identity.js persistence primitives.
//! Kept separate from HTTP authorization: the caller must first validate the
//! booking token and the tombstone, then run the original lifecycle pipeline.
use serde_json::Value;
use wasm_bindgen::JsValue;
use worker::{D1Database, Error, Result};

pub const ALLOCATE: &str = "INSERT INTO booking_number_sequence(id,next_number) VALUES(1, COALESCE((SELECT MAX(booking_number)+2 FROM pilgrim_trips),2)) ON CONFLICT(id) DO UPDATE SET next_number=MAX(booking_number_sequence.next_number+1,excluded.next_number) RETURNING next_number-1 AS booking_number";
pub const READ: &str = "SELECT * FROM pilgrim_trips WHERE booking_id=?1 LIMIT 1";
pub const CREATE_PILGRIM: &str = "INSERT INTO pilgrims(first_name,last_name,display_name,phone,email,created_at,updated_at) SELECT ?1,?2,?3,?4,?5,?6,?6 WHERE NOT EXISTS(SELECT 1 FROM pilgrim_trips WHERE booking_id=?7)";
pub const CREATE_TRIP: &str = "INSERT INTO pilgrim_trips(id,booking_id,booking_number,pilgrim_id,status,start_date,end_date,booking_snapshot_json,pricing_snapshot_json,created_at,updated_at) SELECT ?1,?2,?3,last_insert_rowid(),?4,?5,?6,?7,'{}',?8,?8 WHERE NOT EXISTS(SELECT 1 FROM pilgrim_trips WHERE booking_id=?2)";
pub const REPAIR_NUMBER: &str = "UPDATE pilgrim_trips SET booking_number=?1 WHERE booking_id=?2 AND (booking_number IS NULL OR booking_number<=0)";
pub const RECALC: &str = "UPDATE pilgrims SET total_trips=(SELECT COUNT(*) FROM pilgrim_trips WHERE pilgrim_id=?1),last_trip_at=(SELECT MAX(COALESCE(end_date,created_at)) FROM pilgrim_trips WHERE pilgrim_id=?1),updated_at=?2 WHERE id=?1";

fn s(value: &str) -> JsValue { JsValue::from_str(value) }
fn n(value: u64) -> JsValue { JsValue::from_f64(value as f64) }
fn optional(value: Option<&str>) -> JsValue { value.map(s).unwrap_or(JsValue::NULL) }
fn valid_number(value: &Value) -> Option<u64> {
    value.as_u64().filter(|v| *v > 0 && *v <= 9_007_199_254_740_991)
}
fn failure(code: &str) -> Error { Error::RustError(code.into()) }

pub struct BookingIdentity<'a> {
    pub booking_id: &'a str,
    pub trip_id: &'a str,
    pub first_name: &'a str,
    pub last_name: &'a str,
    pub display_name: &'a str,
    pub phone: &'a str,
    pub email: &'a str,
    pub status: &'a str,
    pub start_date: Option<&'a str>,
    pub end_date: Option<&'a str>,
    pub snapshot: &'a str,
    pub now: &'a str,
}

pub async fn allocate_booking_number(db: &D1Database) -> Result<u64> {
    let row = db.prepare(ALLOCATE).first::<Value>(None).await?;
    row.as_ref().and_then(|v| valid_number(&v["booking_number"]))
        .ok_or_else(|| failure("BOOKING_NUMBER_ALLOCATION_FAILED"))
}

pub async fn read_trip(db: &D1Database, booking_id: &str) -> Result<Option<Value>> {
    db.prepare(READ).bind(&[s(booking_id)])?.first::<Value>(None).await
}

pub async fn ensure_booking_identity(db: &D1Database, input: &BookingIdentity<'_>) -> Result<Value> {
    let mut trip = read_trip(db, input.booking_id).await?;
    if trip.is_none() {
        let number = allocate_booking_number(db).await?;
        // The original uses a single D1 batch with connection-local
        // last_insert_rowid(). Reuse the winning trip under concurrent inserts.
        db.batch(vec![
            db.prepare(CREATE_PILGRIM).bind(&[
                s(input.first_name), s(input.last_name),
                s(if input.display_name.is_empty() { "Паломник" } else { input.display_name }),
                s(input.phone), s(input.email), s(input.now), s(input.booking_id),
            ])?,
            db.prepare(CREATE_TRIP).bind(&[
                s(input.trip_id), s(input.booking_id), n(number), s(input.status),
                optional(input.start_date), optional(input.end_date),
                s(input.snapshot), s(input.now),
            ])?,
        ]).await?;
        trip = read_trip(db, input.booking_id).await?;
    }
    if trip.as_ref().is_some_and(|row| valid_number(&row["booking_number"]).is_none()) {
        let number = allocate_booking_number(db).await?;
        db.prepare(REPAIR_NUMBER).bind(&[n(number), s(input.booking_id)])?.run().await?;
        trip = read_trip(db, input.booking_id).await?;
    }
    trip.filter(|row| valid_number(&row["booking_number"]).is_some() && valid_number(&row["pilgrim_id"]).is_some())
        .ok_or_else(|| failure("BOOKING_IDENTITY_NOT_READY"))
}

pub async fn recalc_pilgrim_stats(db: &D1Database, pilgrim_id: u64, now: &str) -> Result<()> {
    if pilgrim_id != 0 {
        db.prepare(RECALC).bind(&[n(pilgrim_id), s(now)])?.run().await?;
    }
    Ok(())
}

// Original post-booking pricing handoff. The committed report is immutable.
pub const PENDING_PRICE: &str = "SELECT quote_id,pricing_version,pricing_snapshot_json FROM pending_package_pricing_reports WHERE booking_id=?1 LIMIT 1";
pub const READ_PRICE: &str = "SELECT id,pricing_snapshot_json FROM pilgrim_trips WHERE booking_id=?1 LIMIT 1";
pub const ATTACH_PRICE: &str = "UPDATE pilgrim_trips SET pricing_snapshot_json=?1,updated_at=?2 WHERE booking_id=?3 AND (pricing_snapshot_json IS NULL OR TRIM(pricing_snapshot_json)='' OR TRIM(pricing_snapshot_json)='{}')";
pub const DELETE_PENDING_PRICE: &str = "DELETE FROM pending_package_pricing_reports WHERE booking_id=?1";

fn object_json(value: Option<&str>) -> Value {
    value.and_then(|s| serde_json::from_str::<Value>(s).ok())
        .filter(Value::is_object).unwrap_or_else(|| serde_json::json!({}))
}

pub async fn apply_pending_package_pricing_report(db: &D1Database, booking_id: &str, now: &str) -> Result<bool> {
    let pending = match db.prepare(PENDING_PRICE).bind(&[s(booking_id)])?.first::<Value>(None).await {
        Ok(value) => value,
        Err(error) if error.to_string().to_lowercase().contains("no such table") => return Ok(false),
        Err(error) => return Err(error),
    };
    let Some(pending) = pending else { return Ok(false); };
    let price = object_json(pending["pricing_snapshot_json"].as_str());
    let raw_id = pending["quote_id"].as_str().unwrap_or("").replace('\0', "");
    let quote_id = kepler_identity::contact::clean(&raw_id, 220);
    if quote_id.is_empty() || price["quoteId"].as_str() != Some(quote_id.as_str()) { return Ok(false); }
    let Some(row) = db.prepare(READ_PRICE).bind(&[s(booking_id)])?.first::<Value>(None).await? else { return Ok(false); };
    let existing = object_json(row["pricing_snapshot_json"].as_str());
    if existing.as_object().is_some_and(|obj| !obj.is_empty()) {
        if existing["quoteId"].as_str() != Some(quote_id.as_str()) { return Ok(false); }
    } else {
        db.prepare(ATTACH_PRICE).bind(&[s(&price.to_string()),s(now),s(booking_id)])?.run().await?;
        let row = db.prepare(READ_PRICE).bind(&[s(booking_id)])?.first::<Value>(None).await?;
        let Some(row) = row else { return Ok(false); };
        let persisted = object_json(row["pricing_snapshot_json"].as_str());
        if persisted["quoteId"].as_str() != Some(quote_id.as_str()) { return Ok(false); }
    }
    db.prepare(DELETE_PENDING_PRICE).bind(&[s(booking_id)])?.run().await?;
    Ok(true)
}

// Reproduce the original lifecycle timer update and payment-review timestamp
// semantics. A pending receipt is not evidence that payment was approved.
pub const PAYMENT_TIMING: &str = "UPDATE pilgrim_trips SET payment_status=CASE WHEN ?1 THEN 'paid' WHEN (SELECT MIN(created_at) FROM booking_payment_receipts WHERE booking_id=pilgrim_trips.booking_id AND review_status='submitted') IS NOT NULL THEN 'receipt_submitted' WHEN ?2>0 THEN 'partially_paid' ELSE 'awaiting_payment' END,payment_received_at=CASE WHEN ?1 THEN CASE WHEN payment_status='paid' THEN COALESCE(payment_received_at,?3) ELSE ?3 END ELSE strftime('%Y-%m-%dT%H:%M:%fZ',(SELECT MIN(created_at) FROM booking_payment_receipts WHERE booking_id=pilgrim_trips.booking_id AND review_status='submitted')) END,payment_confirmation_deadline_at=CASE WHEN ?1 THEN NULL ELSE strftime('%Y-%m-%dT%H:%M:%fZ',(SELECT MIN(created_at) FROM booking_payment_receipts WHERE booking_id=pilgrim_trips.booking_id AND review_status='submitted'),'+10 minutes') END,updated_at=CASE WHEN ?4 THEN ?3 ELSE updated_at END WHERE booking_id=?5 AND status='payment_pending'";
pub const AVAILABILITY_TIMER: &str = "UPDATE pilgrim_trips SET availability_started_at=?1,availability_deadline_at=?2 WHERE booking_id=?3";
pub const PRICE_LOCK_TIMER: &str = "UPDATE pilgrim_trips SET price_lock_started_at=?1,price_lock_expires_at=?2 WHERE booking_id=?3";
pub const CONFIRMATION_TIMER: &str = "UPDATE pilgrim_trips SET payment_confirmation_deadline_at=?1 WHERE booking_id=?2";
pub const DOCUMENTS_TIMER: &str = "UPDATE pilgrim_trips SET documents_started_at=?1,documents_deadline_at=?2 WHERE booking_id=?3";

pub fn normalized_trip_status(raw: &str) -> &'static str {
    match raw.to_ascii_uppercase().as_str() {
        "PAYMENT_PENDING" => "payment_pending",
        "PAID" | "BOOKING_CONFIRMED" => "booking_confirmed",
        "DOCUMENTS_READY" | "READY_TO_TRAVEL" => "ready_to_travel",
        "IN_TRIP" => "in_trip",
        "COMPLETED" => "completed",
        "CANCELLED" => "cancelled",
        _ => "availability_check",
    }
}
fn nonempty(value: &Value) -> Option<&str> { value.as_str().filter(|text| !text.is_empty()) }
fn iso_after(start: &str, offset: f64) -> Result<String> {
    let timestamp = js_sys::Date::parse(start);
    let base = if timestamp.is_finite() { timestamp } else { js_sys::Date::now() };
    js_sys::Date::new(&JsValue::from_f64(base + offset)).to_iso_string().as_string().ok_or_else(|| failure("clock unavailable"))
}

#[derive(Clone, Copy)]
pub struct PaymentTiming { pub paid_cents: i64, pub satisfied: bool }

pub async fn sync_pending_payment_timing(db: &D1Database, booking_id: &str, payment: PaymentTiming, now: &str, touch: bool) -> Result<()> {
    db.prepare(PAYMENT_TIMING).bind(&[
        n(if payment.satisfied {1} else {0}), JsValue::from_f64(payment.paid_cents as f64), s(now), n(if touch {1} else {0}), s(booking_id),
    ])?.run().await?;
    Ok(())
}

/// Input payment must be derived from canonical rewards, approved receipts and
/// reconciliation, never from an untrusted booking payload or client amount.
/// Until the payment foundation is wired, callers must not invoke this for a
/// payment-pending trip requiring payment reconciliation without that input.
pub async fn ensure_trip_lifecycle_timers(db: &D1Database, booking_id: &str, now: &str, payment: Option<PaymentTiming>) -> Result<Option<Value>> {
    let Some(mut trip) = read_trip(db, booking_id).await? else { return Ok(None); };
    let status = normalized_trip_status(trip["status"].as_str().unwrap_or(""));
    if status == "payment_pending" && (nonempty(&trip["payment_received_at"]).is_some() || matches!(trip["payment_status"].as_str(), Some("receipt_submitted" | "paid"))) {
        let payment = payment.ok_or_else(|| failure("PAYMENT_FOUNDATION_REQUIRED"))?;
        sync_pending_payment_timing(db, booking_id, payment, now, false).await?;
        if let Some(updated) = read_trip(db, booking_id).await? { trip = updated; }
    }
    let start = nonempty(&trip["created_at"]).unwrap_or(now);
    if status == "availability_check" && (nonempty(&trip["availability_started_at"]).is_none() || nonempty(&trip["availability_deadline_at"]).is_none()) {
        let started = nonempty(&trip["availability_started_at"]).unwrap_or(start);
        db.prepare(AVAILABILITY_TIMER).bind(&[s(started),s(&iso_after(started, 6.0*60.0*60_000.0)?),s(booking_id)])?.run().await?;
    } else if status == "payment_pending" && nonempty(&trip["payment_received_at"]).is_none() && (nonempty(&trip["price_lock_started_at"]).is_none() || nonempty(&trip["price_lock_expires_at"]).is_none()) {
        let started = nonempty(&trip["price_lock_started_at"]).or_else(|| nonempty(&trip["updated_at"])).unwrap_or(start);
        db.prepare(PRICE_LOCK_TIMER).bind(&[s(started),s(&iso_after(started,30.0*60_000.0)?),s(booking_id)])?.run().await?;
    } else if status == "payment_pending" && trip["payment_status"].as_str() != Some("paid") && nonempty(&trip["payment_confirmation_deadline_at"]).is_none() {
        if let Some(received) = nonempty(&trip["payment_received_at"]) {
            db.prepare(CONFIRMATION_TIMER).bind(&[s(&iso_after(received,10.0*60_000.0)?),s(booking_id)])?.run().await?;
        }
    } else if status == "booking_confirmed" && (nonempty(&trip["documents_started_at"]).is_none() || nonempty(&trip["documents_deadline_at"]).is_none()) {
        let started = nonempty(&trip["documents_started_at"]).or_else(|| nonempty(&trip["updated_at"])).unwrap_or(start);
        db.prepare(DOCUMENTS_TIMER).bind(&[s(started),s(&iso_after(started,24.0*60.0*60_000.0)?),s(booking_id)])?.run().await?;
    }
    read_trip(db, booking_id).await
}

pub const PAYMENT_BOOKING: &str = "SELECT payload_json,total_cents FROM bookings WHERE id=?1 LIMIT 1";
pub const PAYMENT_GIFTS: &str = "SELECT COALESCE(SUM(discount_usd),0) AS n FROM iumrah_friends_redemptions WHERE booking_id=?1 AND status<>'cancelled'";
pub const PAYMENT_CREDITS: &str = "SELECT COALESCE(SUM(-amount_usd),0) AS n FROM iumrah_friends_credit_ledger WHERE booking_id=?1 AND source_type IN ('friends_credit_spend','friends_credit_return')";
pub const PAYMENT_APPROVED: &str = "SELECT COALESCE(SUM(v.amount_cents),0) AS amount FROM booking_receipt_reviews_v3 v JOIN booking_payment_receipts r ON r.id=v.receipt_id AND r.booking_id=v.booking_id WHERE v.booking_id=?1 AND v.decision='approved' AND r.review_status='approved'";
pub const PAYMENT_RECONCILIATION: &str = "SELECT added_cents FROM booking_payment_reconciliation_v3 WHERE booking_id=?1";
pub const PAYMENT_LEGACY: &str = "SELECT COUNT(*) AS n FROM booking_payment_receipts r LEFT JOIN booking_receipt_reviews_v3 v ON v.receipt_id=r.id WHERE r.booking_id=?1 AND r.review_status='approved' AND v.receipt_id IS NULL";

#[derive(Debug, Clone, Copy)]
pub struct FoundationPayment {
    pub due_cents: Option<i64>,
    pub paid_cents: i64,
    pub satisfied: bool,
    pub historical_confirmed: bool,
    pub reconciliation_required: bool,
    pub reconciled: bool,
}
fn js_number(value: &Value) -> f64 {
    match value {
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) if s.trim().is_empty() => 0.0,
        Value::String(s) => s.trim().parse().unwrap_or(f64::NAN),
        Value::Bool(b) => if *b { 1.0 } else { 0.0 },
        Value::Null => 0.0,
        Value::Array(_) => js_number(&Value::String(kepler_identity::legacy_hotel::js_string(value))),
        Value::Object(_) => f64::NAN,
    }
}
fn safe_integer(value: f64) -> Option<i64> {
    if value.is_finite() && value.fract()==0.0 && value.abs()<=9_007_199_254_740_991.0 { Some(value as i64) } else { None }
}
fn booking_total_usd(payload_json: Option<&str>) -> f64 {
    let payload = object_json(payload_json);
    let direct = js_number(&payload["totalUsd"]);
    if direct.is_finite() && direct>0.0 { return direct; }
    let nested = js_number(&payload["booking"]["totalUsd"]);
    if nested.is_finite() && nested>0.0 { nested } else { 0.0 }
}

/// Port of bookingRewardsAmounts + foundationPayment. Both databases are the
/// existing canonical bindings. All payment amounts originate in the server
/// ledger; no amount supplied by an account/booking client is trusted here.
pub async fn foundation_payment(bookings: &D1Database, hotels: &D1Database, booking_id: &str) -> Result<FoundationPayment> {
    let unknown = FoundationPayment { due_cents: None, paid_cents: 0, satisfied: false, historical_confirmed: false, reconciliation_required: false, reconciled: false };
    let Some(booking) = bookings.prepare(PAYMENT_BOOKING).bind(&[s(booking_id)])?.first::<Value>(None).await? else { return Ok(unknown); };
    let Some(total_cents) = (!booking["total_cents"].is_null()).then(|| safe_integer(js_number(&booking["total_cents"]))).flatten().filter(|v| *v >= 0) else { return Ok(unknown); };
    let total = booking_total_usd(booking["payload_json"].as_str());
    let total = if total>0.0 { total } else { total_cents as f64/100.0 };
    let gifts = hotels.prepare(PAYMENT_GIFTS).bind(&[s(booking_id)])?.first::<Value>(None).await?.unwrap_or(Value::Null);
    let credits = hotels.prepare(PAYMENT_CREDITS).bind(&[s(booking_id)])?.first::<Value>(None).await?.unwrap_or(Value::Null);
    let payable = total - (js_number(&gifts["n"]) + js_number(&credits["n"]));
    let due = if payable.is_finite() { safe_integer((payable.max(0.0)*100.0+0.5).floor()) } else { Some(total_cents) };
    let approved = hotels.prepare(PAYMENT_APPROVED).bind(&[s(booking_id)])?.first::<Value>(None).await?.unwrap_or(Value::Null);
    let reconciled = hotels.prepare(PAYMENT_RECONCILIATION).bind(&[s(booking_id)])?.first::<Value>(None).await?;
    let paid_raw = js_number(&approved["amount"]) + reconciled.as_ref().map_or(0.0, |v|js_number(&v["added_cents"]));
    let paid = safe_integer(paid_raw).ok_or_else(|| failure("PAYMENT_LEDGER_INVALID"))?;
    let satisfied = due.is_some_and(|v|v>=0 && paid>=v);
    let trip = read_trip(hotels, booking_id).await?.unwrap_or(Value::Null);
    let historical_confirmed = matches!(normalized_trip_status(trip["status"].as_str().unwrap_or("")), "booking_confirmed"|"ready_to_travel"|"in_trip"|"completed") && !satisfied;
    let legacy = hotels.prepare(PAYMENT_LEGACY).bind(&[s(booking_id)])?.first::<Value>(None).await?.unwrap_or(Value::Null);
    Ok(FoundationPayment { due_cents: due, paid_cents: paid, satisfied, historical_confirmed, reconciliation_required: reconciled.is_none() && (historical_confirmed || js_number(&legacy["n"])>0.0), reconciled: reconciled.is_some() })
}

// Canonical booking GET and grant authorization (core/app/api/bookings/[id]).
pub const AUTHORIZED_BOOKING: &str = "SELECT status,created_at,updated_at,payload_json FROM bookings WHERE id=?1 AND access_token_hash=?2 LIMIT 1";
pub const TOMBSTONE: &str = "SELECT booking_id FROM booking_tombstones WHERE booking_id=?1 LIMIT 1";
pub const HAS_ACCOUNT: &str = "SELECT pilgrim_id FROM iumrah_accounts WHERE pilgrim_id=?1";
pub const UPDATE_IDENTITY: &str = "UPDATE pilgrims SET first_name=CASE WHEN ?1<>'' THEN ?1 ELSE first_name END,last_name=CASE WHEN ?2<>'' THEN ?2 ELSE last_name END,display_name=CASE WHEN ?3<>'' THEN ?3 ELSE display_name END,phone=CASE WHEN ?4<>'' THEN ?4 ELSE phone END,email=CASE WHEN ?5<>'' THEN ?5 ELSE email END,updated_at=?6 WHERE id=?7 AND NOT EXISTS(SELECT 1 FROM iumrah_accounts WHERE pilgrim_id=?7)";
pub const UPDATE_SNAPSHOT: &str = "UPDATE pilgrim_trips SET start_date=COALESCE(?1,start_date),end_date=COALESCE(?2,end_date),booking_snapshot_json=?3,updated_at=?4 WHERE booking_id=?5";
pub const LINK_NEW_TRIP: &str = "INSERT INTO pilgrim_trips(id,booking_id,booking_number,pilgrim_id,status,start_date,end_date,booking_snapshot_json,pricing_snapshot_json,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'{}',?9,?9)";
pub const MOVE_TRIP: &str = "UPDATE pilgrim_trips SET pilgrim_id=?1,updated_at=?2 WHERE booking_id=?3 AND pilgrim_id=?4 AND NOT EXISTS(SELECT 1 FROM iumrah_accounts WHERE pilgrim_id=?4) RETURNING pilgrim_id";
pub const DELETE_ORPHAN: &str = "DELETE FROM pilgrims WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM pilgrim_trips WHERE pilgrim_id=?1) AND NOT EXISTS(SELECT 1 FROM iumrah_accounts WHERE pilgrim_id=?1)";
pub const EMAIL_OWNER: &str = "SELECT pilgrim_id FROM iumrah_client_account_emails WHERE email_normalized=?1 AND verified_at IS NOT NULL";
pub const PHONE_OWNER: &str = "SELECT pilgrim_id FROM iumrah_client_account_phones WHERE phone_normalized=?1 AND verified_at IS NOT NULL";

fn truthy(v:&Value)->bool { match v {Value::Null=>false,Value::Bool(b)=>*b,Value::Number(n)=>n.as_f64().is_some_and(|n|n!=0.0),Value::String(s)=>!s.is_empty(),_=>true} }
fn clean_text(value:&Value,max:usize)->Option<String> {
    if value.is_null(){return None;}
    let text=kepler_identity::legacy_hotel::js_string(value).replace('\0', "");
    let text=kepler_identity::contact::clean(&text,max);
    (!text.is_empty()).then_some(text)
}
fn valid_booking_id(id:&str)->bool {
    let b=id.as_bytes();b.len()==16 && b.starts_with(b"IUM-") && b[4..8].iter().all(u8::is_ascii_digit) && b[8]==b'-' && b[9..].iter().all(|c|c.is_ascii_uppercase()||matches!(*c,b'2'..=b'9'))
}
fn parse_raw_object(raw:&str)->Result<JsValue>{
    let v=js_sys::JSON::parse(raw).map_err(|_|failure("BOOKING_JSON_INVALID"))?;
    if v.is_object() && !v.is_null() && !js_sys::Array::is_array(&v){Ok(v)}else{Ok(js_sys::Object::new().into())}
}
fn raw_string(value:&JsValue)->Result<String>{js_sys::JSON::stringify(value).map_err(|_|failure("BOOKING_JSON_INVALID"))?.as_string().ok_or_else(||failure("BOOKING_JSON_INVALID"))}
fn define_prop(object:&JsValue,key:&JsValue,value:&JsValue)->Result<()> {
    let desc:JsValue=js_sys::Object::new().into();
    for (k,v) in [("value",value.clone()),("enumerable",JsValue::TRUE),("writable",JsValue::TRUE),("configurable",JsValue::TRUE)] {
        js_sys::Reflect::set(&desc,&s(k),&v).map_err(|_|failure("BOOKING_JSON_INVALID"))?;
    }
    // Equivalent to object spread's own-property creation; never invoke an
    // inherited __proto__ setter while merging a booking JSON payload.
    use wasm_bindgen::JsCast;
    let target:&js_sys::Object=object.unchecked_ref();
    let descriptor:&js_sys::Object=desc.unchecked_ref();
    if !js_sys::Reflect::define_property(target,key,descriptor).map_err(|_|failure("BOOKING_JSON_INVALID"))? {return Err(failure("BOOKING_JSON_INVALID"));}
    Ok(())
}
fn set_prop(object:&JsValue,key:&str,value:&JsValue)->Result<()> {define_prop(object,&s(key),value)}
fn deep_scalar(raw:&JsValue,candidates:&[&str])->Result<String>{
    // JSON Object.entries order matters in the original breadth-first search.
    // Use the parsed JS JSON object only as an ordered data representation;
    // traversal and all business decisions are implemented here in Rust.
    use std::collections::VecDeque;
    use wasm_bindgen::JsCast;
    let mut queue=VecDeque::from([(raw.clone(),0usize)]);
    while let Some((value,depth))=queue.pop_front(){
        if depth>4 || value.is_null() || !value.is_object(){continue;}
        let object:js_sys::Object=value.unchecked_into();
        let entries=js_sys::Object::entries(&object);
        for entry in entries.iter(){
            let pair:js_sys::Array=entry.unchecked_into();
            let key=pair.get(0).as_string().unwrap_or_default();let child=pair.get(1);
            if candidates.iter().any(|k|k.eq_ignore_ascii_case(&key)){
                let scalar=child.as_string().or_else(||child.as_f64().and_then(|_|js_sys::JSON::stringify(&child).ok()?.as_string()));
                if let Some(text)=scalar {let text=text.trim();if !text.is_empty(){return Ok(text.to_owned());}}
            }
        }
        for entry in entries.iter(){let pair:js_sys::Array=entry.unchecked_into();let child=pair.get(1);if child.is_object()&&!child.is_null(){queue.push_back((child,depth+1));}}
    }
    Ok(String::new())
}

pub struct AuthorizedBooking {pub data:Value,pub ordered_json:String}

/// Read the original public booking contract directly from its canonical D1
/// binding rather than sending a token to an external HTTP server.
pub async fn authorize_booking(bookings:&D1Database,id:&str,token:&str)->Result<Option<AuthorizedBooking>>{
    use kepler_identity::sha256_hex;
    if !valid_booking_id(id)||!(24..=128).contains(&token.encode_utf16().count()){return Ok(None);}
    let hash=sha256_hex(token);
    let mut row=bookings.prepare(AUTHORIZED_BOOKING).bind(&[s(id),s(&hash)])?.first::<Value>(None).await?;
    if row.is_none(){
        let grant=match bookings.prepare(crate::registration_http::BOOKING_GRANT).bind(&[s(id),s(&hash)])?.first::<Value>(None).await{
            Ok(v)=>v,Err(e) if e.to_string().contains("no such table")=>None,Err(e)=>return Err(e),
        };
        let Some(grant)=grant else{return Ok(None)};
        let source:Value=serde_json::from_str(grant["payload_json"].as_str().unwrap_or("{}")).map_err(|_|failure("BOOKING_JSON_INVALID"))?;
        let p=&source["pilgrimProfile"];
        let guest=p["guestCheckout"].as_bool()==Some(true);
        let valid=match grant["channel"].as_str(){
            Some("email")=>(guest||truthy(&p["emailVerifiedAt"]))&&p["email"].as_str().unwrap_or("").trim().to_lowercase()==grant["contact"].as_str().unwrap_or(""),
            Some("sms")=>(guest||truthy(&p["phoneVerifiedAt"]))&&p["phone"].as_str()==grant["contact"].as_str(),_=>false,
        };
        if !valid{return Ok(None);}
        let Some(primary)=grant["access_token_hash"].as_str() else{return Ok(None)};
        row=bookings.prepare(AUTHORIZED_BOOKING).bind(&[s(id),s(primary)])?.first::<Value>(None).await?;
    }
    let Some(row)=row else{return Ok(None)};
    let raw=parse_raw_object(row["payload_json"].as_str().unwrap_or("{}"))?;
    let status=row["status"].as_str().unwrap_or("");
    let status=if matches!(status,"AVAILABILITY_CHECK"|"PAYMENT_PENDING"|"BOOKING_CONFIRMED"|"READY_TO_TRAVEL"|"IN_TRIP"|"COMPLETED"|"CANCELLED"){status}else{"AVAILABILITY_CHECK"};
    set_prop(&raw,"id",&s(id))?;
    set_prop(&raw,"status",&s(status))?;
    set_prop(&raw,"createdAt",&s(row["created_at"].as_str().unwrap_or("")))?;
    set_prop(&raw,"updatedAt",&s(row["updated_at"].as_str().unwrap_or("")))?;
    let ordered_json=raw_string(&raw)?;
    let data:Value=serde_json::from_str(&ordered_json).map_err(|_|failure("BOOKING_JSON_INVALID"))?;
    Ok(Some(AuthorizedBooking{data,ordered_json}))
}

pub async fn merge_source_booking(bookings:&D1Database,authorized:&AuthorizedBooking,id:&str)->Result<AuthorizedBooking>{
    use wasm_bindgen::JsCast;
    let source=bookings.prepare("SELECT payload_json FROM bookings WHERE id=?1 LIMIT 1").bind(&[s(id)])?.first::<Value>(None).await.ok().flatten();
    let source=source.as_ref().and_then(|v|v["payload_json"].as_str()).unwrap_or("{}");
    let source=parse_raw_object(source).unwrap_or_else(|_|js_sys::Object::new().into());
    let raw=parse_raw_object(&authorized.ordered_json)?;
    let merged:JsValue=js_sys::Object::new().into();
    for value in [&source,&raw]{
        let obj:&js_sys::Object=value.unchecked_ref();
        for entry in js_sys::Object::entries(obj).iter(){let pair:js_sys::Array=entry.unchecked_into();define_prop(&merged,&pair.get(0),&pair.get(1))?;}
    }
    for field in ["pilgrimProfile","selection","hotelNames"]{
        let rv=js_sys::Reflect::get(&raw,&s(field)).map_err(|_|failure("BOOKING_JSON_INVALID"))?;
        let sv=js_sys::Reflect::get(&source,&s(field)).map_err(|_|failure("BOOKING_JSON_INVALID"))?;
        if (rv.is_null()||!rv.is_object())&&!sv.is_undefined()&&!sv.is_null(){set_prop(&merged,field,&sv)?;}
    }
    let ordered_json=raw_string(&merged)?;
    let data=serde_json::from_str(&ordered_json).map_err(|_|failure("BOOKING_JSON_INVALID"))?;
    Ok(AuthorizedBooking{data,ordered_json})
}

fn now_iso()->Result<String>{js_sys::Date::new_0().to_iso_string().as_string().ok_or_else(||failure("clock unavailable"))}
fn trip_uuid()->Result<String>{let id=kepler_identity::contact::challenge_id(false).ok_or_else(||failure("entropy unavailable"))?;Ok(format!("trip-{}",id.strip_prefix("challenge-").unwrap_or(&id)))}

/// Complete canonical lifecycle processing after materializing/claiming a trip.
pub async fn refresh_trip_lifecycle(bookings:&D1Database,hotels:&D1Database,id:&str,now:&str)->Result<Option<Value>>{
    let Some(trip)=read_trip(hotels,id).await? else{return Ok(None)};
    let needs_payment=normalized_trip_status(trip["status"].as_str().unwrap_or(""))=="payment_pending"&&(nonempty(&trip["payment_received_at"]).is_some()||matches!(trip["payment_status"].as_str(),Some("receipt_submitted"|"paid")));
    let payment=if needs_payment{let p=foundation_payment(bookings,hotels,id).await?;Some(PaymentTiming{paid_cents:p.paid_cents,satisfied:p.satisfied})}else{None};
    ensure_trip_lifecycle_timers(hotels,id,now,payment).await
}
pub async fn finish_trip_lifecycle(bookings:&D1Database,hotels:&D1Database,id:&str,now:&str)->Result<Option<Value>>{
    let trip=refresh_trip_lifecycle(bookings,hotels,id,now).await?;
    apply_pending_package_pricing_report(hotels,id,now).await?;
    Ok(trip)
}

/// Materialize the original booking identity only after successful token auth.
/// A missing trip or a missing booking number does not allocate duplicate users.
pub async fn sync_booking_trip(bookings:&D1Database,hotels:&D1Database,authorized:&AuthorizedBooking)->Result<Option<Value>>{
    let raw=&authorized.data;
    let Some(id)=clean_text(&raw["id"],180)else{return Ok(None)};
    let tombstone=hotels.prepare(TOMBSTONE).bind(&[s(&id)])?.first::<Value>(None).await;
    if tombstone.ok().flatten().is_some(){return Ok(None);}
    let now=now_iso()?;
    let effective=merge_source_booking(bookings,authorized,&id).await?;
    let raw=&effective.data;
    let ordered=parse_raw_object(&effective.ordered_json)?;
    let first=deep_scalar(&ordered,&["firstName","first_name","givenName"])?;
    let last=deep_scalar(&ordered,&["lastName","last_name","familyName","surname"])?;
    let explicit=deep_scalar(&ordered,&["clientName","customerName","travelerName","travellerName","fullName","displayName"])?;
    let name=format!("{first} {last}").trim().to_owned();let name=if name.is_empty(){explicit}else{name};
    let email=deep_scalar(&ordered,&["email","emailAddress"])?;
    let phone=deep_scalar(&ordered,&["phone","phoneNumber","mobile","whatsapp"])?;
    let start=clean_text(if truthy(&raw["startDate"]){&raw["startDate"]}else{&raw["input"]["startDate"]},64);
    let end=clean_text(if truthy(&raw["endDate"]){&raw["endDate"]}else{&raw["input"]["endDate"]},64);
    let trip=read_trip(hotels,&id).await?;
    if trip.as_ref().is_none_or(|r|valid_number(&r["booking_number"]).is_none()){
        let new_trip_id=trip_uuid()?;
        ensure_booking_identity(hotels,&BookingIdentity{booking_id:&id,trip_id:&new_trip_id,first_name:&first,last_name:&last,display_name:&name,phone:&phone,email:&email,status:normalized_trip_status(raw["status"].as_str().unwrap_or("")),start_date:start.as_deref(),end_date:end.as_deref(),snapshot:&effective.ordered_json,now:&now}).await?;
    }else if let Some(trip)=trip{
        let pid=valid_number(&trip["pilgrim_id"]).ok_or_else(||failure("BOOKING_IDENTITY_NOT_READY"))?;
        hotels.prepare(UPDATE_IDENTITY).bind(&[s(&first),s(&last),s(&name),s(&phone),s(&email),s(&now),n(pid)])?.run().await?;
        // Preserve snapshot insertion order and the original shallow merge.
        use wasm_bindgen::JsCast;
        let previous=parse_raw_object(trip["booking_snapshot_json"].as_str().unwrap_or("{}" )).unwrap_or_else(|_|js_sys::Object::new().into());
        let ordered_obj:js_sys::Object=ordered.unchecked_into();
        for entry in js_sys::Object::entries(&ordered_obj).iter(){let pair:js_sys::Array=entry.unchecked_into();define_prop(&previous,&pair.get(0),&pair.get(1))?;}
        let snapshot=raw_string(&previous)?;
        hotels.prepare(UPDATE_SNAPSHOT).bind(&[optional(start.as_deref()),optional(end.as_deref()),s(&snapshot),s(&now),s(&id)])?.run().await?;
    }
    let Some(trip)=finish_trip_lifecycle(bookings,hotels,&id,&now).await?else{return Ok(None)};
    let pid=valid_number(&trip["pilgrim_id"]).ok_or_else(||failure("BOOKING_IDENTITY_NOT_READY"))?;
    recalc_pilgrim_stats(hotels,pid,&now).await?;
    Ok(Some(trip))
}

/// Link an existing authenticated pilgrim to a booking that has already passed
/// canonical booking token validation. Returns the original API error codes.
pub async fn link_booking(bookings:&D1Database,hotels:&D1Database,authorized:&AuthorizedBooking,canonical_id:u64)->Result<std::result::Result<Value,(u16,&'static str)>>{
    let raw=&authorized.data;
    let Some(id)=clean_text(&raw["id"],180)else{return Ok(Err((400,"BOOKING_ID_REQUIRED")))};
    let now=now_iso()?;
    let trip=read_trip(hotels,&id).await?;
    if let Some(trip)=trip{
        let old=valid_number(&trip["pilgrim_id"]).ok_or_else(||failure("BOOKING_IDENTITY_NOT_READY"))?;
        if old!=canonical_id{
            if hotels.prepare(HAS_ACCOUNT).bind(&[n(old)])?.first::<Value>(None).await?.is_some(){return Ok(Err((409,"BOOKING_ALREADY_CLAIMED")))}
            let p=&raw["pilgrimProfile"];
            if truthy(&p["emailVerifiedAt"])||truthy(&p["phoneVerifiedAt"]){
                let email=if truthy(&p["emailVerifiedAt"])&&truthy(&p["email"]){hotels.prepare(EMAIL_OWNER).bind(&[s(&kepler_identity::legacy_hotel::js_string(&p["email"]).to_lowercase())])?.first::<Value>(None).await?}else{None};
                let phone=if truthy(&p["phoneVerifiedAt"])&&truthy(&p["phone"]){hotels.prepare(PHONE_OWNER).bind(&[s(&kepler_identity::legacy_hotel::js_string(&p["phone"]))])?.first::<Value>(None).await?}else{None};
                if email.as_ref().and_then(|r|valid_number(&r["pilgrim_id"]))!=Some(canonical_id)&&phone.as_ref().and_then(|r|valid_number(&r["pilgrim_id"]))!=Some(canonical_id){return Ok(Err((403,"BOOKING_CONTACT_MISMATCH")))}
            }
            let moved=hotels.prepare(MOVE_TRIP).bind(&[n(canonical_id),s(&now),s(&id),n(old)])?.first::<Value>(None).await?;
            if moved.is_none(){return Ok(Err((409,"BOOKING_OWNERSHIP_CHANGED")))}
            recalc_pilgrim_stats(hotels,old,&now).await?;
            let _=hotels.prepare(DELETE_ORPHAN).bind(&[n(old)])?.run().await;
        }
    }else{
        let effective=merge_source_booking(bookings,authorized,&id).await?;
        let raw=&effective.data;
        let number=allocate_booking_number(hotels).await?;
        let start=clean_text(&raw["startDate"],64);let end=clean_text(&raw["endDate"],64);
        hotels.prepare(LINK_NEW_TRIP).bind(&[s(&trip_uuid()?),s(&id),n(number),n(canonical_id),s(normalized_trip_status(raw["status"].as_str().unwrap_or(""))),optional(start.as_deref()),optional(end.as_deref()),s(&effective.ordered_json),s(&now)])?.run().await?;
    }
    recalc_pilgrim_stats(hotels,canonical_id,&now).await?;
    let trip=finish_trip_lifecycle(bookings,hotels,&id,&now).await?;
    let number=trip.as_ref().and_then(|r|valid_number(&r["booking_number"]));
    Ok(Ok(serde_json::json!({"ok":true,"pilgrimID":format!("{canonical_id:08}"),"bookingNumber":number,"bookingDisplayNumber":number.map(|n|format!("#{n:04}"))})))
}
