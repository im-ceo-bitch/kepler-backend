//! Guest configurator status and non-bookable estimates from trusted inputs.
use crate::{
    client_booking_http::{fail, field, read_body, s},
    quote_gateway_http as quote,
};
use chrono::NaiveDate;
use serde_json::{json, Value};
use worker::{Env, Request, Response, Result};

pub fn is_path(path: &str) -> bool {
    matches!(
        path,
        "/api/package/health" | "/health" | "/api/package/estimate"
    )
}
pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    let estimate_path = req.path() == "/api/package/estimate";
    let verb = if estimate_path { "POST" } else { "GET" };
    if req.method().to_string() != verb {
        let mut r = fail(405, "METHOD_NOT_ALLOWED")?;
        r.headers_mut().set("allow", verb)?;
        return Ok(r);
    }
    if !estimate_path {
        return health(env).await;
    }
    if !crate::client_runtime::live(env) && !crate::hotel_http::fixture_enabled(env) {
        return fail(503, "PACKAGE_PREVIEW_DISABLED");
    }
    let body = match read_body(&mut req, 65536).await? {
        Ok(v) => v,
        Err(r) => return Ok(r),
    };
    match estimate(env, &body).await {
        Ok(v) => Response::from_json(&json!({"ok":true,"estimate":v})),
        Err(e) => fail(
            if e.ends_with("_UNAVAILABLE") || e.ends_with("_NOT_CONFIGURED") {
                503
            } else {
                400
            },
            e,
        ),
    }
}

async fn health(env: &Env) -> Result<Response> {
    let hotels = env.d1("HOTELS_DB");
    let bookings = env.d1("BOOKINGS_DB");
    let mut value = json!({"ok":true,"service":"iumrah-package-engine","hotelsDbConfigured":hotels.is_ok(),"bookingsDbConfigured":bookings.is_ok(),
    "primaryHotelConfigCount":0,"primaryHotelsReady":false,"roomCategoriesReady":false,"bookingRoomColumnsReady":false,
    "quoteSealingMode":if quote::key(env,true).is_ok(){"dedicated"}else if quote::key(env,false).is_ok(){"derived"}else{"unavailable"},
    "flightProvider":"ignav","flightDiscoveryProvider":"aviasales-data","smsProvider":"devsms"});
    for (key, setting) in [
        ("flightProviderConfigured", "IGNAV_API_KEY"),
        ("flightDiscoveryConfigured", "TRAVELPAYOUTS_API_TOKEN"),
        ("smsProviderConfigured", "DEVSMS_API_TOKEN"),
        ("telegramBotConfigured", "IUMRAH_TELEGRAM_BOT_TOKEN"),
        ("nuiteeConfigured", "NUITEE_API_KEY"),
    ] {
        value[key] = json!(!quote::setting(env, setting).trim().is_empty());
    }
    if let Ok(db) = bookings {
        let row=db.prepare("SELECT COUNT(*) AS n FROM pragma_table_info('bookings') WHERE name IN ('makkah_room_id','makkah_room_name','makkah_room_category')").first::<Value>(None).await?;
        value["bookingRoomColumnsReady"] = json!(row.is_some_and(|r| r["n"] == 3));
    }
    if let Ok(db) = hotels {
        let (_, stamp) = quote::clock()?;
        let rows=db.prepare("SELECT LOWER(p.city) AS city, COUNT(*) AS n FROM primary_hotels p JOIN hotels h ON h.id=p.hotel_id JOIN hotel_price_cache hp ON hp.hotel_id=h.id
       WHERE h.status='published' AND hp.status='fresh' AND hp.nightly_price_usd IS NOT NULL AND hp.expires_at>?1 GROUP BY LOWER(p.city)").bind(&[s(&stamp)])?.all().await?.results::<Value>()?;
        let count = |city: &str| {
            rows.iter()
                .filter(|r| r["city"] == city)
                .filter_map(|r| r["n"].as_u64())
                .sum::<u64>()
        };
        let m = count("makkah") + count("mecca");
        let d = count("madinah") + count("medina");
        value["primaryHotelConfigCount"] = json!(m + d);
        value["primaryHotelConfigByCity"] = json!({"Makkah":m,"Madinah":d});
        value["primaryHotelsReady"] = json!(m > 0);
        let n = db
            .prepare("SELECT COUNT(*) AS n FROM hotel_room_categories WHERE active=1")
            .first::<Value>(None)
            .await?
            .and_then(|v| v["n"].as_u64())
            .unwrap_or(0);
        value["roomCategoryCount"] = json!(n);
        value["roomCategoriesReady"] = json!(n > 0);
    }
    Response::from_json(&value)
}
async fn estimate(env: &Env, b: &Value) -> std::result::Result<Value, &'static str> {
    let adults = b["adults"]
        .as_u64()
        .filter(|n| (1..=9).contains(n))
        .ok_or("INVALID_TRAVELERS")?;
    let rooms = b["roomCount"]
        .as_u64()
        .filter(|n| (1..=9).contains(n))
        .ok_or("INVALID_ROOMS")?;
    let both = b["includeMadinah"].as_bool().ok_or("INVALID_SCOPE")?;
    let tr = json!({"adults":adults,"children":0,"infants":0,"rooms":rooms});
    let legs = b["flights"]
        .as_array()
        .filter(|v| v.len() <= 2)
        .ok_or("INVALID_FLIGHT_LEG")?;
    let stays = b["rooms"].as_array().ok_or("INVALID_ROOMS")?;
    let vehicle = field(b, "transferVehicle");
    if legs.is_empty() && stays.is_empty() && vehicle.is_empty() {
        return Err("EMPTY_ESTIMATE");
    }
    let date = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| "INVALID_TRIP_DATE");
    let start = date(field(b, "start"))?;
    let end = date(field(b, "end"))?;
    if end < start || (end - start).num_days() > 180 {
        return Err("INVALID_TRIP_DATE");
    }
    let (now, stamp) = quote::clock().map_err(|_| "CLOCK_UNAVAILABLE")?;
    let db = env
        .d1("HOTELS_DB")
        .map_err(|_| "HOTELS_DB_NOT_CONFIGURED")?;
    let mut total = 0.;
    let mut pair = false;
    let mut schedule = json!({});
    for (i, leg) in legs.iter().enumerate() {
        let id = field(leg, "identity");
        if !(id.starts_with("curated:") || id.starts_with("aviasales:")) || id.len() > 240 {
            return Err("INVALID_FLIGHT_IDENTITY");
        }
        if i == 1 && pair {
            if legs[0]["identity"] != leg["identity"] {
                return Err("PAIRED_FARE_CONFLICT");
            }
            break;
        }
        let (fare, flight) = crate::quote_http::resolve_flight(
            env,
            &db,
            b,
            id,
            std::slice::from_ref(leg),
            &tr,
            &stamp,
            now.timestamp_millis(),
        )
        .await?;
        total += fare["normalizedGroupUsd"]
            .as_f64()
            .filter(|v| *v > 0.)
            .ok_or("INVALID_FLIGHT_FARE")?;
        pair = flight["inbound"].is_object();
        if pair {
            if i != 0 {
                return Err("PAIRED_FARE_CONFLICT");
            }
            schedule = flight;
        } else {
            schedule[if i == 0 { "outbound" } else { "inbound" }] = flight["outbound"].clone()
        }
    }
    if !legs.is_empty() {
        if pair && legs.len() == 1 {
            let one = json!({"outbound":schedule["outbound"]});
            if kepler_package::quote_flights::check_schedule(&one, legs).is_err() {
                kepler_package::quote_flights::check_schedule(
                    &json!({"outbound":schedule["inbound"]}),
                    legs,
                )?;
            }
        } else {
            kepler_package::quote_flights::check_schedule(&schedule, legs)?;
        }
        for leg in legs {
            let d = date(field(leg, "departureDate"))?;
            if d < start || d > end {
                return Err("FLIGHT_OUTSIDE_TRIP");
            }
        }
    }
    let missing = json!({"amountUsd":0,"nights":0,"pricingMode":"estimateUnselected"});
    let supplier = if stays.is_empty() {
        json!({"tier":"economy","makkah":missing,"madinah":if both{missing.clone()}else{Value::Null}})
    } else {
        for room in stays {
            let arrive = date(field(room, "checkin"))?;
            let depart = date(field(room, "checkout"))?;
            if arrive < start || depart > end || depart <= arrive {
                return Err("STAY_OUTSIDE_TRIP");
            }
        }
        let mut selected = crate::nuitee_quote_http::estimate(env, &b["rooms"], &tr, both).await?;
        if selected["makkah"].is_null() {
            selected["makkah"] = missing.clone();
        }
        if both && selected["madinah"].is_null() {
            selected["madinah"] = missing.clone();
        }
        selected
    };
    let train = &b["haramain"];
    let tickets = train["ticketCount"]
        .as_u64()
        .filter(|n| *n <= adults)
        .ok_or("INVALID_TICKET_COUNT")?;
    let input = json!({"tier":supplier["tier"],"tripType":if pair||legs.len()==2{"roundTrip"}else{"oneWay"},
 "includeMadinah":both,"travelers":tr,"transferVehicle":vehicle,
 "hotelMealComponents":supplier["mealComponents"],"makkahHotel":supplier["makkah"],"madinahHotel":supplier["madinah"],
 "includeHaramainTrain":both&&!vehicle.is_empty()&&train["enabled"]==true,
 "haramainTicketCount":tickets,"haramainFareClass":train["fareClass"],
 "journeyFare":{"currency":"USD","fareScope":"totalParty","normalizedGroupUsd":total}});
    let mut result = kepler_pricing::calculate(&input, true, "")?;
    result["pairedFareIncluded"] = json!(pair);
    result["provisionalTier"] = json!(stays.is_empty());
    Ok(result)
}
