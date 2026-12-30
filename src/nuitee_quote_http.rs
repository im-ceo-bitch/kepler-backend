//! Nuitee room revalidation. Client-supplied amounts and prebook IDs are never trusted.
use kepler_hotel::nuitee::{stay_dates, Stay};
use kepler_pricing::booking_quote::room_approval_matches;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use wasm_bindgen::JsValue;
use worker::{D1Database, Env, Request};
pub const CACHE_SCHEMA:&str="CREATE TABLE IF NOT EXISTS nuitee_hotel_cache (key TEXT PRIMARY KEY, payload TEXT NOT NULL, updated_at INTEGER NOT NULL, expires_at INTEGER NOT NULL)";
pub const CACHE_READ: &str =
    "SELECT payload, expires_at, updated_at FROM nuitee_hotel_cache WHERE key=?1";
fn t<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn s(v: &str) -> JsValue {
    JsValue::from_str(v)
}
fn tier(stars: u64) -> &'static str {
    if stars <= 2 {
        "economy"
    } else if stars <= 4 {
        "standard"
    } else {
        "luxury"
    }
}
fn board(v: &Value) -> [bool; 3] {
    let b = v.as_str().unwrap_or("").trim().to_lowercase();
    if [
        "room only",
        "no meals",
        "without meals",
        "breakfast not included",
        "without breakfast",
        "no breakfast",
    ]
    .iter()
    .any(|s| b.contains(s))
    {
        return [false; 3];
    }
    let full = matches!(b.as_str(), "fb" | "ai" | "all inclusive" | "full board")
        || b.contains("full board")
        || b.contains("all inclusive")
        || b.contains("all-inclusive")
        || b.contains("allinclusive");
    let half = b == "hb" || b.contains("half board");
    [
        full || half || b == "bb" || b.contains("breakfast"),
        full,
        full || half || b.contains("dinner"),
    ]
}
pub(crate) struct Cached {
    pub data: Value,
    pub fresh: bool,
    pub updated: f64,
}
pub(crate) async fn read(
    db: &D1Database,
    key: &str,
    now: f64,
) -> std::result::Result<Option<Cached>, &'static str> {
    let row = db
        .prepare(CACHE_READ)
        .bind(&[s(key)])
        .map_err(|_| "NUITEE_CACHE_UNAVAILABLE")?
        .first::<Value>(None)
        .await
        .map_err(|_| "NUITEE_CACHE_UNAVAILABLE")?;
    Ok(row.and_then(|r| {
        Some(Cached {
            data: serde_json::from_str(t(&r, "payload")).ok()?,
            fresh: r["expires_at"].as_f64()? > now,
            updated: r["updated_at"].as_f64()?,
        })
    }))
}
pub(crate) async fn catalog(
    db: &D1Database,
    city: &str,
    now: f64,
) -> std::result::Result<Option<Cached>, &'static str> {
    for p in [
        "catalog:v3:",
        "catalog:partial:v3:",
        "catalog:v2:",
        "catalog:v1:",
    ] {
        if let Some(mut v) = read(db, &format!("{p}{city}"), now).await? {
            if p != "catalog:v3:" {
                v.fresh = false
            }
            return Ok(Some(v));
        }
    }
    Ok(None)
}
fn prebook(fixture: &Value, offer: &str, hotel: &str) -> std::result::Result<Value, &'static str> {
    let r = fixture["prebooks"]
        .as_array()
        .and_then(|a| {
            a.iter()
                .find(|r| r["request"] == json!({"offerId":offer,"usePaymentSdk":false}))
        })
        .ok_or("NUITEE_RATE_RECHECK_FAILED")?;
    let current = &r["response"]["data"];
    if r["response"].get("error").is_some_and(|v| !v.is_null()) || current["hotelId"] != hotel {
        return Err("NUITEE_RATE_RECHECK_FAILED");
    }
    Ok(current.clone())
}
fn nights(room: &Value, now: f64) -> Option<u64> {
    stay_dates(t(room, "checkin"), t(room, "checkout"), now as i64).map(u64::from)
}
pub async fn resolve(
    env: &Env,
    values: &Value,
    tr: &Value,
    both: bool,
) -> std::result::Result<Value, &'static str> {
    resolve_selection(env, values, tr, both, false).await
}
/// Only the provisional estimate may omit an entire city. The booking path always
/// requires a complete selection for every destination and room.
pub(crate) async fn estimate(
    env: &Env,
    values: &Value,
    tr: &Value,
    both: bool,
) -> std::result::Result<Value, &'static str> {
    resolve_selection(env, values, tr, both, true).await
}
async fn resolve_selection(
    env: &Env,
    values: &Value,
    tr: &Value,
    both: bool,
    partial: bool,
) -> std::result::Result<Value, &'static str> {
    let live = crate::client_runtime::live(env);
    let fixture: Value = if live {
        Value::Null
    } else {
        if !crate::hotel_http::fixture_enabled(env) {
            return Err("NUITEE_NOT_CONFIGURED");
        }
        env.var("KEPLER_NUITEE_QUOTE_FIXTURE")
            .ok()
            .and_then(|v| serde_json::from_str(&v.to_string()).ok())
            .ok_or("NUITEE_NOT_CONFIGURED")?
    };
    let sandbox = if live {
        crate::hotel_http::supplier::sandbox(env)?
    } else {
        match t(&fixture, "mode") {
            "sandbox" => true,
            "production" => false,
            _ => return Err("NUITEE_NOT_CONFIGURED"),
        }
    };
    let mode = if sandbox { "sandbox" } else { "production" };
    let now = js_sys::Date::now();
    let db = env
        .d1("HOTELS_DB")
        .map_err(|_| "HOTELS_DB_NOT_CONFIGURED")?;
    db.prepare(CACHE_SCHEMA)
        .run()
        .await
        .map_err(|_| "NUITEE_CACHE_UNAVAILABLE")?;
    let values = values
        .as_array()
        .ok_or("NUITEE_ROOM_SELECTION_INCOMPLETE")?;
    let n = tr["rooms"]
        .as_u64()
        .filter(|n| *n > 0 && *n <= values.len() as u64)
        .ok_or("NUITEE_OCCUPANCY_MISMATCH")?;
    let mut cities = if both {
        vec!["makkah", "madinah"]
    } else {
        vec!["makkah"]
    };
    if partial {
        cities.retain(|city| values.iter().any(|room| t(room, "city") == *city));
    }
    if cities.is_empty() {
        return Err("NUITEE_ROOM_SELECTION_INCOMPLETE");
    }
    if values.len() as u64 != n * cities.len() as u64 {
        return Err("NUITEE_ROOM_SELECTION_INCOMPLETE");
    }
    let mut result = json!({});
    let mut selected = vec![];
    let mut meals = vec![];
    let mut highest = 0;
    let mut all_ages: Option<Vec<u64>> = None;
    let mut verified: BTreeMap<String, Value> = BTreeMap::new();
    for city in cities {
        let rooms: Vec<_> = values.iter().filter(|v| v["city"] == city).collect();
        if rooms.len() as u64 != n
            || rooms
                .iter()
                .map(|r| t(r, "id"))
                .collect::<BTreeSet<_>>()
                .len()
                != rooms.len()
            || rooms.iter().any(|r| {
                t(r, "id").is_empty()
                    || t(r, "id").len() > 180
                    || t(r, "id").chars().any(char::is_control)
            })
        {
            return Err("NUITEE_ROOM_SELECTION_INCOMPLETE");
        }
        let r0 = rooms[0];
        let hotel = t(r0, "hotelId");
        if rooms.iter().any(|r| {
            r["hotelId"] != hotel
                || r["checkin"] != r0["checkin"]
                || r["checkout"] != r0["checkout"]
        }) {
            return Err("NUITEE_CITY_SELECTION_MISMATCH");
        }
        let mut ages = Vec::new();
        let mut adults = 0;
        for r in &rooms {
            let a = r["adults"]
                .as_u64()
                .filter(|a| (1..=8).contains(a))
                .ok_or("NUITEE_INVALID_SELECTED_RATE")?;
            adults += a;
            let cs = r["children"]
                .as_array()
                .ok_or("NUITEE_INVALID_SELECTED_RATE")?;
            for c in cs {
                ages.push(
                    c.as_u64()
                        .filter(|a| *a <= 17)
                        .ok_or("NUITEE_OCCUPANCY_MISMATCH")?,
                )
            }
        }
        if Some(adults) != tr["adults"].as_u64()
            || Some(ages.iter().filter(|a| **a >= 2).count() as u64) != tr["children"].as_u64()
            || Some(ages.iter().filter(|a| **a < 2).count() as u64) != tr["infants"].as_u64()
        {
            return Err("NUITEE_OCCUPANCY_MISMATCH");
        }
        ages.sort_unstable();
        if all_ages.as_ref().is_some_and(|v| v != &ages) {
            return Err("NUITEE_OCCUPANCY_MISMATCH");
        }
        all_ages = Some(ages);
        let catalog = catalog(&db, city, now)
            .await?
            .ok_or("HOTEL_NOT_IN_CATALOG")?;
        let found = catalog
            .data
            .as_array()
            .and_then(|a| a.iter().find(|h| h["id"] == hotel))
            .ok_or("HOTEL_NOT_IN_CATALOG")?;
        let stars = found["stars"]
            .as_f64()
            .filter(|s| s.is_finite())
            .map(|s| s.round() as u64)
            .filter(|n| (1..=5).contains(n))
            .unwrap_or(0);
        let commercial = if stars == 0 { 3 } else { stars };
        highest = highest.max(commercial);
        let mut total = 0.;
        for r in rooms {
            let offer = t(r, "offerId");
            let room = t(r, "roomId");
            if offer.is_empty() || offer.len() > 20000 || !r["roomId"].is_string() {
                return Err("NUITEE_INVALID_SELECTED_RATE");
            }
            let n = nights(r, now).ok_or("NUITEE_INVALID_SELECTED_RATE")?;
            let key = Stay::parse(r, now as i64, false)
                .map_err(|_| "NUITEE_INVALID_SELECTED_RATE")?
                .rates_key(hotel);
            let mut original = read(&db, &key, now)
                .await?
                .filter(|v| v.fresh || (sandbox && now - v.updated < 86400000.))
                .and_then(|v| {
                    v.data
                        .as_array()?
                        .iter()
                        .find(|a| a["offerId"] == offer && a["roomId"] == room)
                        .cloned()
                });
            if original.is_none() && sandbox {
                original = read(&db, &format!("{key}:sandbox-quote:v1"), now)
                    .await?
                    .filter(|v| v.fresh)
                    .and_then(|v| {
                        v.data
                            .as_array()?
                            .iter()
                            .find(|a| {
                                a["offerId"] == offer
                                    && a["roomId"] == room
                                    && a["observedAt"]
                                        .as_f64()
                                        .is_some_and(|t| t >= now - 86400000.)
                            })
                            .cloned()
                    });
            }
            let original = original.ok_or("NUITEE_SELECTED_RATE_EXPIRED")?;
            let vk = json!([key, offer, room]).to_string();
            let current = if let Some(v) = verified.get(&vk) {
                v.clone()
            } else {
                let v = if sandbox {
                    let mut v = original.clone();
                    v["hotelId"] = json!(hotel);
                    v
                } else if live {
                    crate::hotel_http::supplier::prebook(env, &db, offer).await?
                } else {
                    prebook(&fixture, offer, hotel)?
                };
                if (!sandbox && t(&v, "prebookId").is_empty())
                    || v["hotelId"] != hotel
                    || v["currency"] != "USD"
                    || !v["price"].as_f64().is_some_and(|p| p.is_finite() && p > 0.)
                {
                    return Err("NUITEE_RATE_RECHECK_FAILED");
                }
                if v["cancellationChanged"] == true || v["boardChanged"] == true {
                    return Err("NUITEE_RATE_TERMS_CHANGED");
                }
                verified.insert(vk, v.clone());
                v
            };
            total += current["price"].as_f64().unwrap();
            let mut included = board(&original["mealPlan"]);
            included[0] |= stars >= 4;
            let choices = [
                included[0] || r["meals"]["breakfast"] == true,
                city == "makkah" && (included[1] || r["meals"]["lunch"] == true),
                included[2] || r["meals"]["dinner"] == true,
            ];
            let people = r["adults"].as_u64().unwrap()
                + r["children"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|a| a.as_u64().unwrap() >= 2)
                    .count() as u64;
            for (i, (meal, label)) in [
                ("breakfast", "Завтрак"),
                ("lunch", "Обед"),
                ("dinner", "Ужин"),
            ]
            .into_iter()
            .enumerate()
            {
                if choices[i] {
                    meals.push(json!({"code":format!("meal_{city}_{}_{meal}",t(r,"id")),"label":format!("{} · {} · {label}{}",if city=="makkah"{"Мекка"}else{"Медина"},t(r,"id"),if included[i]{" · включено"}else{""}),"supplierCostUsd":if included[i]{0}else{(if tier(commercial)=="luxury"{50}else{15})*people*n}}));
                }
            }
            let mut sel = json!({"meals":{"breakfast":choices[0],"lunch":choices[1],"dinner":choices[2]},"includedMeals":{"breakfast":included[0],"lunch":included[1],"dinner":included[2]},"stars":stars,"tariffSource":mode,"supplierReservationConfirmed":false});
            for k in [
                "id", "city", "hotelId", "offerId", "roomId", "checkin", "checkout", "adults",
                "children",
            ] {
                sel[k] = r[k].clone()
            }
            if current.get("prebookId").is_some() {
                sel["prebookId"] = current["prebookId"].clone()
            }
            selected.push(sel);
        }
        let stays = nights(r0, now).ok_or("NUITEE_INVALID_SELECTED_RATE")?;
        result[city] = json!({"hotelId":hotel,"roomId":r0["roomId"],"amountUsd":total/stays as f64/n as f64,"unit":"perRoomNight","nights":stays,"pricingMode":if sandbox{"nuiteeSandbox"}else{"nuiteeRevalidated"}});
    }
    Ok(
        json!({"makkah":result["makkah"],"madinah":result["madinah"],"tier":tier(highest),"rooms":selected,"mealComponents":meals,"supplierMode":mode,"bookingAllowed":!partial}),
    )
}
pub async fn approval(
    req: &Request,
    env: &Env,
    t: &Value,
    rooms: &[Value],
) -> std::result::Result<Option<Value>, &'static str> {
    let id = req
        .headers()
        .get("x-package-id")
        .ok()
        .flatten()
        .unwrap_or_default();
    let token = req
        .headers()
        .get("x-package-owner")
        .ok()
        .flatten()
        .unwrap_or_default();
    let valid = id.len() == 40
        && id.starts_with("PKG-")
        && id[4..]
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'A'..=b'F' | b'-'));
    if !valid
        || token.len() != 64
        || !token
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        return Ok(None);
    }
    let Ok(db) = env.d1("BOOKINGS_DB") else {
        return Ok(None);
    };
    let hash = kepler_identity::sha256_hex(&format!("client-saved-package:v1:{token}"));
    let rows = db
        .prepare(crate::quote_gateway_http::FIND_APPROVAL)
        .bind(&[s(&id), s(&hash)])
        .map_err(|_| "NUITEE_ROOM_APPROVAL_UNAVAILABLE")?
        .all()
        .await
        .map_err(|_| "NUITEE_ROOM_APPROVAL_UNAVAILABLE")?
        .results::<Value>()
        .map_err(|_| "NUITEE_ROOM_APPROVAL_UNAVAILABLE")?;
    for row in rows {
        let saved: Value = serde_json::from_str(row["snapshot_json"].as_str().unwrap_or("{}"))
            .map_err(|_| "NUITEE_ROOM_APPROVAL_UNAVAILABLE")?;
        if room_approval_matches(&saved, &row, t, rooms) {
            return Ok(Some(json!({"packageID":id,"revision":row["revision"]})));
        }
    }
    Ok(None)
}
