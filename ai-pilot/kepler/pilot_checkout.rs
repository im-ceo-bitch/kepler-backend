//! Private service binding only. All writes target fresh pilot databases.
//! Reuse the existing quote, claim, checkout and trip projection. External
//! delivery and subscription insertion are omitted in the staged copy.
use crate::{
    booking_identity as identity, client_booking_http as checkout, hotel_trip_http,
    quote_gateway_http as quote,
};
use checkout::{fail, field as text, s};
use chrono::{DateTime, Duration, NaiveDate, SecondsFormat, Utc};
use kepler_identity::{random_hex_32, sha256_hex};
use kepler_package::guest;
use kepler_pricing::{booking_quote, seal};
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{D1Database, Env, Error, Method, Request, RequestInit, Response, Result};

fn n(v: i64) -> JsValue {
    JsValue::from_f64(v as f64)
}
fn bad() -> Error {
    Error::RustError("PILOT_RECORD".into())
}
fn stamp(t: i64) -> Option<String> {
    Some(DateTime::<Utc>::from_timestamp(t, 0)?.to_rfc3339_opts(SecondsFormat::Millis, true))
}
fn uuid() -> Result<String> {
    let h = random_hex_32().ok_or_else(bad)?;
    Ok(format!(
        "{}-{}-4{}-{}{}-{}",
        &h[..8],
        &h[8..12],
        &h[13..16],
        char::from(b"89ab"[usize::from_str_radix(&h[16..17], 16).map_err(|_| bad())? & 3]),
        &h[17..20],
        &h[20..32]
    ))
}
fn uuid4(v: &str) -> bool {
    guest::uuid(v)
        && v.as_bytes()[14] == b'4'
        && b"89ab".contains(&v.as_bytes()[19])
        && !v.bytes().any(|b| b.is_ascii_uppercase())
}
fn valid_id(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 180
        && !v.contains("..")
        && v.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.~-".contains(&c))
}
fn leg(data: &Value, number: &str, from: &str, to: &str, day: &str) -> Option<Value> {
    let dep = data["dep"].as_i64()?;
    let arr = data["arr"].as_i64()?;
    let dep_stamp = stamp(dep)?;
    if !valid_id(text(data, "id"))
        || number.is_empty()
        || number.len() > 48
        || !number
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b" -".contains(&b))
        || arr <= dep
        || arr > dep.checked_add(172800)?
        || data["stops"].as_i64().is_none_or(|n| !(0..=3).contains(&n))
        || booking_quote::airport_day(&dep_stamp, from).as_deref() != Some(day)
    {
        return None;
    }
    Some(
        json!({"origin":from,"destination":to,"candidateId":data["id"],"flightNumbers":number,
        "airline":text(data,"carrier"),"departureAt":dep_stamp,"arrivalAt":stamp(arr)?,
        "stops":data["stops"],"durationMinutes":(arr-dep)/60,"source":"pilot"}),
    )
}
fn build(body: &Value, quote_id: &str) -> Option<(Value, Value)> {
    let o = &body["offer"];
    let details = &body["item"];
    let mut input = body["input"].clone();
    let tr = input["travelers"].clone();
    let start = text(o, "start");
    let end = text(o, "end");
    let from = text(o, "origin");
    let arriving = text(o, "destination");
    let back = text(o, "returnOrigin");
    let first = NaiveDate::parse_from_str(start, "%Y-%m-%d").ok()?;
    let last = NaiveDate::parse_from_str(end, "%Y-%m-%d").ok()?;
    let nights = (last - first).num_days();
    let mk = o["makkahNights"].as_i64()?;
    let md = o["medinaNights"].as_i64()?;
    let both = md > 0;
    let med_first = arriving == "MED";
    let cities = &details["stays"];
    let a = &cities[0];
    let b = &cities[1];
    let adults = tr["adults"].as_u64()?;
    let rooms = tr["rooms"].as_u64()?;
    let count = adults
        .checked_add(tr["children"].as_u64()?)?
        .checked_add(tr["infants"].as_u64()?)?;
    let tier = match a["stars"].as_u64()? {
        5 => "luxury",
        4 => "comfort",
        1..=3 => "standard",
        _ => return None,
    };
    if !(1..=30).contains(&nights)
        || !(1..=30).contains(&mk)
        || !(0..=29).contains(&md)
        || mk + md != nights
        || !matches!(
            (arriving, back, both),
            ("JED", "JED", false) | ("JED", "MED", true) | ("MED", "JED", true)
        )
        || !matches!(
            from,
            "TAS" | "SKD" | "BHK" | "UGC" | "NMA" | "FEG" | "NCU" | "TMJ" | "KSQ" | "AZN" | "NAV"
        )
        || !uuid4(text(o, "id"))
        || details["id"] != o["id"]
        || input["includeMadinah"] != both
        || input["tripType"] != "roundTrip"
        || input["tier"] != tier
        || input["journeyFare"]["currency"] != "USD"
        || input["journeyFare"]["fareScope"] != "perPassenger"
        || !input["includeHaramainTrain"].is_boolean()
        || (input["includeHaramainTrain"] == true && !both)
        || (!both && !input["madinahHotel"].is_null())
        || input["haramainFareClass"] != "economy"
        || !["adults", "rooms", "children", "infants"]
            .iter()
            .all(|k| o[*k] == tr[*k])
        || count > 9
        || rooms > adults
        || adults < 1
        || rooms < 1
        || adults > rooms * 5
        || tr["infants"].as_u64()? > adults
        || cities.as_array()?.len() != if both { 2 } else { 1 }
        || details["legs"].as_array()?.len() != 2
        || a["city"] != "Makkah"
        || !valid_id(text(a, "id"))
        || text(o, "makkahHotel").is_empty()
        || input["makkahHotel"]["nights"] != mk
        || (both
            && (b["city"] != "Madinah"
                || !valid_id(text(b, "id"))
                || text(o, "medinaHotel").is_empty()
                || input["madinahHotel"]["nights"] != md))
    {
        return None;
    }
    for h in cities.as_array()? {
        let capacity = h["capacity"].as_u64()?;
        if !(1..=12).contains(&capacity) || capacity * rooms < count {
            return None;
        }
    }
    input["makkahHotel"]["hotelId"] = a["id"].clone();
    if both {
        input["madinahHotel"]["hotelId"] = b["id"].clone()
    }
    // A separate full quote is required. Never promote an estimated payload.
    let priced = kepler_pricing::calculate(&input, false, quote_id).ok()?;
    if guest::cents(&priced["totalPackagePrice"])? != o["totalCents"].as_i64()?
        || guest::cents(&priced["pricePerPerson"])? != o["perPersonCents"].as_i64()?
    {
        return None;
    }
    let mut snap = priced["snapshot"].clone();
    let out = leg(
        &details["legs"][0],
        text(o, "outbound"),
        from,
        arriving,
        start,
    )?;
    let home = leg(&details["legs"][1], text(o, "inbound"), back, from, end)?;
    if out["arrivalAt"]
        .as_str()
        .and_then(|ts| booking_quote::airport_day(ts, arriving))
        .as_deref()
        != Some(start)
        || details["legs"][0]["arr"].as_i64()? >= details["legs"][1]["dep"].as_i64()?
        || out["stops"].as_i64()? + home["stops"].as_i64()? != o["stops"].as_i64()?
    {
        return None;
    }
    let boundary = first
        .checked_add_signed(Duration::days(if med_first { md } else { mk }))?
        .to_string();
    let med_in = both.then_some(if med_first { start } else { &boundary });
    let med_out = both.then_some(if med_first { &boundary } else { end });
    let stay = json!({"totalDays":nights+1,"totalNights":nights,"makkahNights":mk,"madinahNights":md,
        "makkahCheckIn":if med_first{&boundary}else{start},"makkahCheckOut":if med_first{end}else{&boundary},
        "madinahCheckIn":med_in,"madinahCheckOut":med_out});
    let policy = json!({"firstCity":if med_first{"Madinah"}else{"Makkah"}});
    snap["bookingContract"] = json!({"stayPolicy":policy,"stayPlan":stay,
        "legs":[{"origin":from,"destination":arriving,"departureDate":start},
        {"origin":back,"destination":from,"departureDate":end}],"schedule":{"outbound":out,"inbound":home}});
    snap["pilot"] = json!(true);
    let hotel = |record: &Value, name: &str| {
        json!({"hotelId":record["id"],"hotelName":name,
        "city":record["city"],"roomName":record["room"]})
    };
    let services = if input["includeHaramainTrain"] == true {
        vec!["haramain_train_addon"]
    } else {
        Vec::<&str>::new()
    };
    let payload = json!({"planId":tier,"totalUsd":priced["totalPackagePrice"],"perPilgrimUsd":priced["pricePerPerson"],
        "pilgrimProfile":{"firstName":"Demo","lastName":"Pilgrim"},
        "input":{"startDate":start,"endDate":end,"originCode":from,"arrivalAirportCode":arriving,
                 "from":from,"includeMadinah":both,"travelers":tr,"preferredPlan":tier,"flightTripType":"roundTrip"},
        "route":{"originCode":from,"outboundDestination":arriving,"returnOrigin":back},
        "stay":stay,"stayPolicy":policy,"selection":{"flightId":out["candidateId"],"makkahHotelId":a["id"],"madinahHotelId":b["id"]},
        "hotelNames":{"makkah":o["makkahHotel"],"madinah":text(o,"medinaHotel")},
        "flight":format!("{} · {}",text(o,"outbound"),text(o,"inbound")),"includedServices":services,
        "generatorTrace":{"quoteId":quote_id,"outbound":out,"inbound":home,"makkahHotel":hotel(a,text(o,"makkahHotel")),
             "madinahHotel":both.then(||hotel(b,text(o,"medinaHotel")))}});
    booking_quote::verify_booking(&payload, &snap, false).ok()?;
    guest::payload(&payload, &snap).ok()?;
    Some((payload, snap))
}

fn fingerprint(body: &Value) -> String {
    let mut exact = json!([body["offer"], body["item"], body["input"], body["locale"]]);
    exact.sort_all_objects();
    sha256_hex(&exact.to_string())
}

const FIND: &str =
    "SELECT *,unixepoch() AS checked_at FROM pilot_checkout WHERE request_id=?1 AND subject=?2";
const RESERVE: &str = "INSERT INTO pilot_checkout
 (request_id,subject,quote_id,fingerprint,locale,booking,sealed,expires)
 SELECT ?1,?2,?3,?4,?5,?6,?7,?8 WHERE unixepoch()<?8 ON CONFLICT(request_id) DO NOTHING";
const CONFIRM: &str = "UPDATE pilot_checkout SET confirmed=unixepoch()
 WHERE request_id=?1 AND subject=?2 AND fingerprint=?3 AND quote_id=?4 AND expires=?5
 AND confirmed IS NULL AND expires>unixepoch()";
const DEMO:&str="INSERT INTO iumrah_guest_booking_email_challenges
 (id,email,salt,code_hash,created_at,expires_at,verified_at,verification_token_hash,proof_expires_at)
 VALUES(?1,?2,?3,?4,?5,?6,?5,?7,?6) ON CONFLICT(id) DO NOTHING";
const GRANT: &str = "INSERT INTO pilot_guest_access (booking_id,token_hash,issued_at,expires_at)
 SELECT id,access_token_hash,?3,?4 FROM bookings WHERE id=?1 AND access_token_hash=?2
 AND status='AVAILABILITY_CHECK' AND unixepoch()<?4 ON CONFLICT(booking_id) DO NOTHING";
const FINISH: &str = "UPDATE pilot_checkout SET booking_id=?1 WHERE request_id=?2 AND subject=?3
 AND confirmed IS NOT NULL AND booking_id IS NULL AND confirmed+3600>unixepoch()";
pub const SCOPE: &str = "SELECT 1 AS present FROM pilot_checkout WHERE booking_id=?1 AND subject=?2
 AND confirmed<=unixepoch() AND confirmed+3600>unixepoch()";

async fn lookup(db: &D1Database, rid: &str, subject: &str) -> Result<Option<Value>> {
    db.prepare(FIND)
        .bind(&[s(rid), s(subject)])?
        .first::<Value>(None)
        .await
}

pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    let path = req.path();
    let action = match path.as_str() {
        "/booking/v1/prepare" => "prepare",
        "/booking/v1/commit" => "commit",
        "/booking/v1/recover" => "recover",
        _ => return fail(404, "missing"),
    };
    let Ok(body) = checkout::read_body(&mut req, 32768).await? else {
        return fail(400, "invalid");
    };
    let rid = text(&body, "requestId");
    let subject = text(&body, "subject");
    let locale = text(&body, "locale");
    if body["v"] != 1
        || !uuid4(rid)
        || !guest::proof(subject)
        || body.as_object().is_none_or(|b| {
            b.len()
                != match action {
                    "recover" => 3,
                    "prepare" => 8,
                    _ => 10,
                }
        })
    {
        return fail(400, "invalid");
    }
    let (now, _) = quote::clock()?;
    let time = now.timestamp();
    let Ok(key) = quote::key(env, true) else {
        return fail(503, "unavailable");
    };
    let hotels = env.d1("HOTELS_DB")?;
    let bookings = env.d1("BOOKINGS_DB")?;
    let fingerprint = fingerprint(&body);
    let expires = body["expiresAt"].as_i64().unwrap_or(0);
    if action == "prepare" {
        if !matches!(
            locale,
            "ru" | "uz" | "uz-cyrl" | "en" | "ar" | "tr" | "ms" | "id"
        ) || body.get("confirmed").is_some()
            || body.get("quoteId").is_some()
        {
            return fail(400, "invalid");
        }
        if expires <= time
            || expires > time + 300
            || body["offer"]["expiresAt"]
                .as_i64()
                .is_none_or(|t| t < expires)
        {
            return fail(410, "expired");
        }
        let qid = uuid()?;
        let Some((draft, snap)) = build(&body, &qid) else {
            return fail(409, "changed");
        };
        let sealed = seal::seal(&snap, &key, now).map_err(|_| bad())?;
        hotels
            .prepare(RESERVE)
            .bind(&[
                s(rid),
                s(subject),
                s(&qid),
                s(&fingerprint),
                s(locale),
                s(&draft.to_string()),
                s(&sealed),
                n(expires),
            ])?
            .run()
            .await?;
    }
    let Some(mut row) = lookup(&hotels, rid, subject).await? else {
        return fail(404, "missing");
    };
    if action != "recover" && text(&row, "fingerprint") != fingerprint {
        return fail(409, "conflict");
    }
    let draft: Value = serde_json::from_str(text(&row, "booking")).map_err(|_| bad())?;
    let total = guest::cents(&draft["totalUsd"]).ok_or_else(bad)?;
    let each = guest::cents(&draft["perPilgrimUsd"]).ok_or_else(bad)?;
    let qid = text(&row, "quote_id").to_owned();
    if action == "prepare" {
        if row["expires"].as_i64().is_none_or(|t| t <= time) {
            return fail(410, "expired");
        }
        if !row["confirmed"].is_null() {
            return fail(409, "conflict");
        }
        return Response::from_json(&json!({"ok":true,"quoteId":qid,"expiresAt":row["expires"],
             "totalCents":total,"perPersonCents":each,"currency":"USD"}));
    }
    if action == "commit" {
        if body["confirmed"] != true
            || body["quoteId"] != qid
            || body["expiresAt"] != row["expires"]
        {
            return fail(409, "conflict");
        }
        hotels
            .prepare(CONFIRM)
            .bind(&[s(rid), s(subject), s(&fingerprint), s(&qid), n(expires)])?
            .run()
            .await?;
        row = lookup(&hotels, rid, subject).await?.ok_or_else(bad)?;
    }
    let Some(issued) = row["confirmed"].as_i64() else {
        return if action == "recover" {
            fail(404, "missing")
        } else {
            fail(410, "expired")
        };
    };
    let deadline = issued + 3600;
    // D1 may have crossed a second since the initial clock sample.
    // Confirmation, expiry and this check share the database clock.
    let checked_at = row["checked_at"].as_i64().ok_or_else(bad)?;
    if issued > checked_at || checked_at >= deadline {
        return fail(410, "expired");
    }
    // This proof is scoped to one explicitly confirmed synthetic subject.
    // It cannot be supplied by the app and is never stored in cleartext.
    let receipt = kepler_identity::guest::receipt;
    let proof = sha256_hex(&receipt(&key, "pilot-checkout-v1", rid, subject));
    let mut id = text(&row, "booking_id").to_owned();
    if id.is_empty() {
        let mail = format!("pilgrim-{rid}@example.invalid");
        let salt = random_hex_32().ok_or_else(bad)?;
        hotels
            .prepare(DEMO)
            .bind(&[
                s(rid),
                s(&mail),
                s(&salt),
                s(&sha256_hex(&salt)),
                s(&stamp(issued).ok_or_else(bad)?),
                s(&stamp(deadline).ok_or_else(bad)?),
                s(&sha256_hex(&proof)),
            ])?
            .run()
            .await?;
        let packet = json!({"lang":row["locale"],"booking":draft,"quoteProof":row["sealed"],
            "notificationIntent":{"event":"booking_created","requestID":rid,
              "verificationToken":proof,"contactChannel":"email","contact":mail}});
        let mut init = RequestInit::new();
        init.with_method(Method::Post)
            .with_body(Some(s(&packet.to_string())));
        let request =
            Request::new_with_init("https://kepler-internal.invalid/api/bookings", &init)?;
        let mut response = checkout::dispatch(request, env).await?;
        let result = response.json::<Value>().await?;
        id = text(&result["booking"], "id").to_owned();
        if result["ok"] != true
            || id.is_empty()
            || result["accessToken"] != receipt(&key, &id, rid, &proof)
        {
            return fail(503, "unavailable");
        }
        bookings
            .prepare(GRANT)
            .bind(&[
                s(&id),
                s(&sha256_hex(text(&result, "accessToken"))),
                n(issued),
                n(deadline),
            ])?
            .run()
            .await?;
        hotels
            .prepare(FINISH)
            .bind(&[s(&id), s(rid), s(subject)])?
            .run()
            .await?;
    }
    let token = receipt(&key, &id, rid, &proof);
    let allowed = hotels
        .prepare(SCOPE)
        .bind(&[s(&id), s(subject)])?
        .first::<Value>(None)
        .await?
        .is_some();
    if !allowed
        || hotels
            .prepare(identity::TOMBSTONE)
            .bind(&[s(&id)])?
            .first::<Value>(None)
            .await?
            .is_some()
    {
        return fail(404, "missing");
    }
    let Some(grant) = bookings
        .prepare(include_str!("order-guest.sql"))
        .bind(&[s(&id), s(&sha256_hex(&token))])?
        .first::<Value>(None)
        .await?
    else {
        return fail(410, "expired");
    };
    let Some(authorized) = identity::authorize_booking(&bookings, &id, &token).await? else {
        return fail(404, "missing");
    };
    let Some(saved) = identity::read_trip(&hotels, &id).await? else {
        return fail(503, "unavailable");
    };
    let mut booking = kepler_package::checkout::public_booking(authorized.data);
    if let Some(fields) = booking.as_object_mut() {
        fields.remove("pilgrimProfile");
        fields.remove("customization");
    }
    let mut trip = hotel_trip_http::trip_map(&saved);
    if let Some(fields) = trip.as_object_mut() {
        fields.remove("internalNotes");
    }
    if booking["id"] != id
        || booking["status"] != "AVAILABILITY_CHECK"
        || booking["generatorTrace"]["quoteId"] != qid
        || guest::cents(&booking["totalUsd"]) != Some(total)
        || guest::cents(&booking["perPilgrimUsd"]) != Some(each)
        || trip["bookingID"] != id
        || trip["status"] != "availability_check"
        || trip["bookingNumber"].as_u64().is_none_or(|n| n == 0)
    {
        return fail(503, "unavailable");
    }
    Response::from_json(
        &json!({"ok":true,"bookingID":id,"quoteId":qid,"booking":booking,"trip":trip,
        "observedAt":grant["observedAt"],"pilotExpiresAt":grant["pilotExpiresAt"],"accessToken":token,
        "totalCents":total,"perPersonCents":each,"currency":"USD"}),
    )
}
