//! Registry adapter for iOS Hotel First / Flight First. Public pages contain
//! only server-issued root offers. A customized snapshot never enters a feed.
mod generate;
use crate::client_booking_http::{enabled, fail, field as text, read_body, s};
use kepler_hotel::storefront::{config, matches_parent, mode, package_id, snapshot};
use serde_json::{json, Value};
use worker::{D1Database, Env, Request, Response, Result};

const ROOT: &str = "/api/storefront/packages";
const FIND:&str="SELECT package_id,entry_mode,payload_json,generated_at,expires_at FROM storefront_package_snapshots WHERE package_id=?1 AND julianday(expires_at)>julianday(?2) AND julianday(generated_at)<=julianday(?2)";
const REGISTRY:&str="SELECT package_id,entry_mode,payload_json,generated_at,expires_at FROM storefront_package_snapshots WHERE parent_package_id IS NULL AND entry_mode=?1 AND julianday(expires_at)>julianday(?2) AND julianday(generated_at)<=julianday(?2) AND CASE WHEN json_valid(payload_json) THEN coalesce(json_extract(payload_json,'$.originCode'),json_extract(payload_json,'$.package.originCode')) END=?3 ORDER BY generated_at DESC,package_id LIMIT 501";
const CACHE:&str="SELECT payload_json,generated_at,expires_at,item_count,is_complete FROM storefront_package_cache WHERE julianday(expires_at)>julianday(?1) AND julianday(generated_at)<=julianday(?1) AND CASE WHEN json_valid(payload_json) THEN coalesce(json_extract(payload_json,'$.items[0].entryMode'),json_extract(payload_json,'$[0].entryMode')) END=?2 AND CASE WHEN json_valid(payload_json) THEN coalesce(json_extract(payload_json,'$.items[0].originCode'),json_extract(payload_json,'$[0].originCode')) END=?3 ORDER BY generated_at DESC LIMIT 1";
const SAVE_PAGE:&str="INSERT INTO storefront_package_cache(cache_key,payload_json,generated_at,expires_at,item_count,is_complete) VALUES (?1,?2,?3,?4,json_array_length(?2,'$.items'),1) ON CONFLICT(cache_key) DO UPDATE SET payload_json=excluded.payload_json,generated_at=excluded.generated_at,expires_at=excluded.expires_at,item_count=excluded.item_count,is_complete=excluded.is_complete WHERE excluded.generated_at>=storefront_package_cache.generated_at";
const SAVE_CHILD:&str="INSERT INTO storefront_package_snapshots(package_id,entry_mode,payload_json,generated_at,expires_at,parent_package_id) SELECT ?1,entry_mode,?2,?3,expires_at,package_id FROM storefront_package_snapshots WHERE package_id=?4 AND expires_at=?5 AND julianday(expires_at)>julianday(?3) AND payload_json=?6 ON CONFLICT(package_id) DO NOTHING RETURNING package_id";

fn suffix(path: &str) -> &str {
    path.strip_prefix("/api/storefront/packages/")
        .unwrap_or_default()
}
pub fn is_path(path: &str) -> bool {
    path == ROOT || suffix(path) == "snapshot" || package_id(suffix(path))
}
fn unpack(row: &Value, now: i64) -> Option<Value> {
    let v = serde_json::from_str::<Value>(text(row, "payload_json")).ok()?;
    let p = snapshot(v.get("package").unwrap_or(&v), now)?;
    (p["id"] == row["package_id"] && p["entryMode"] == row["entry_mode"]).then_some(p)
}
fn envelope(item: &Value, created: &str, expires: &str) -> Result<Response> {
    Response::from_json(
        &json!({"ok":true,"package":item,"generatedAt":created,"expiresAt":expires,"expired":false}),
    )
}
async fn page(
    env: &Env,
    db: &D1Database,
    kind: &str,
    origin: &str,
    limit: usize,
    refresh: bool,
    now: i64,
    stamp: &str,
) -> Result<Response> {
    if !mode(kind) || kepler_flight::valid_airport(origin).is_none() || !(1..=500).contains(&limit)
    {
        return fail(400, "INVALID_STOREFRONT_QUERY");
    }
    let mut items = vec![];
    let mut generated = stamp.to_owned();
    let mut expires = None::<String>;
    let mut complete = false;
    let mut expected = None;
    let mut failed = 0;
    let mut cursor = 0;
    let live = crate::client_runtime::live(env);
    if live || !refresh {
        if let Some(row) = db
            .prepare(CACHE)
            .bind(&[s(stamp), s(kind), s(origin)])?
            .first::<Value>(None)
            .await?
        {
            if let Ok(v) = serde_json::from_str::<Value>(text(&row, "payload_json")) {
                let mut ids = std::collections::BTreeSet::new();
                if let Some(rows) = v.get("items").unwrap_or(&v).as_array() {
                    items = rows
                        .iter()
                        .filter_map(|p| snapshot(p, now))
                        .filter(|p| {
                            p["originCode"] == origin
                                && p["entryMode"] == kind
                                && ids.insert(p["id"].clone().to_string())
                        })
                        .take(500)
                        .collect();
                    complete = row["is_complete"] == 1 && items.len() == rows.len();
                    expected = v["expectedItemCount"].as_u64();
                    failed = v["failedHotelCount"].as_u64().unwrap_or_default();
                    cursor = v["nextRefreshCursor"].as_u64().unwrap_or_default();
                    generated = text(&row, "generated_at").to_owned();
                    expires = Some(text(&row, "expires_at").to_owned());
                }
            }
        }
    }
    if live {
        let old = chrono::DateTime::parse_from_rfc3339(&generated)
            .is_ok_and(|t| now - t.timestamp_millis() > 120_000);
        if items.is_empty() || !complete || (refresh && old) {
            if let Some((built, until)) = generate::build(env, db, kind, origin, now, stamp).await?
            {
                items = built;
                generated = stamp.to_owned();
                expires = Some(until);
                complete = true;
                expected = Some(items.len() as u64);
                failed = 0;
                cursor = 0;
            } else if refresh {
                return fail(503, "STOREFRONT_REFRESH_UNAVAILABLE");
            }
        }
    } else if items.is_empty() {
        let rows = db
            .prepare(REGISTRY)
            .bind(&[s(kind), s(stamp), s(origin)])?
            .all()
            .await?
            .results::<Value>()?;
        generated = stamp.to_owned();
        expires = None;
        for row in rows.iter().take(500) {
            if let Some(item) = unpack(row, now) {
                let until = text(row, "expires_at");
                if expires.as_deref().is_none_or(|e| until < e) {
                    expires = Some(until.to_owned())
                }
                items.push(item);
            }
        }
        if refresh && items.is_empty() {
            return fail(503, "STOREFRONT_REFRESH_UNAVAILABLE");
        }
        // Rebuild the local mobile index exclusively from active registry rows.
        // This operation cannot create missing suppliers, variants or departures.
        complete = !items.is_empty() && items.len() == rows.len();
        if refresh && complete {
            let key = format!("ios:registry:v1:{kind}:{origin}");
            let payload = json!({"items":items});
            db.prepare(SAVE_PAGE)
                .bind(&[
                    s(&key),
                    s(&payload.to_string()),
                    s(stamp),
                    s(expires.as_deref().unwrap_or_default()),
                ])?
                .run()
                .await?;
        }
        if refresh && !complete {
            return fail(503, "STOREFRONT_REFRESH_INCOMPLETE");
        }
    }
    let total = items.len();
    items.truncate(limit);
    let state = if total == 0 {
        "miss"
    } else if complete {
        "fresh"
    } else {
        "partial"
    };
    let mut result = json!({"ok":true,"cacheState":state,"generatedAt":(total>0).then_some(generated),"expiresAt":expires,
        "itemCount":items.len(),"totalItemCount":total,"expectedItemCount":expected,"complete":complete,
        "failedHotelCount":failed,"nextRefreshCursor":cursor,"refreshRecommended":!complete});
    if !refresh {
        result["items"] = Value::Array(items)
    }
    Response::from_json(&result)
}

async fn share(
    env: &Env,
    db: &D1Database,
    body: &Value,
    now: i64,
    stamp: &str,
) -> Result<Response> {
    let proposal = &body["package"];
    // Flight-first shares may omit the parent ID. Resolve an existing
    // published offer by its complete selection, never by client totals.
    let row = if body["parentPackageId"].is_null() {
        let kind = text(proposal, "entryMode");
        let origin = text(proposal, "originCode");
        if !mode(kind) || kepler_flight::valid_airport(origin).is_none() {
            return fail(400, "INVALID_STOREFRONT_QUERY");
        }
        let choices = db
            .prepare(REGISTRY)
            .bind(&[s(kind), s(stamp), s(origin)])?
            .all()
            .await?
            .results::<Value>()?;
        let Some(base) = choices
            .into_iter()
            .find(|r| unpack(r, now).is_some_and(|p| matches_parent(&p, proposal)))
        else {
            return fail(409, "SERVER_PACKAGE_ID_REQUIRED");
        };
        base
    } else {
        let id = text(body, "parentPackageId");
        if !package_id(id) {
            return fail(400, "INVALID_PACKAGE_ID");
        }
        let Some(base) = db
            .prepare(FIND)
            .bind(&[s(id), s(stamp)])?
            .first::<Value>(None)
            .await?
        else {
            return fail(404, "PACKAGE_NOT_FOUND");
        };
        base
    };
    let parent = text(&row, "package_id");
    let Some(mut item) = unpack(&row, now) else {
        return fail(409, "PACKAGE_UNAVAILABLE");
    };
    if !matches_parent(&item, proposal) {
        return fail(409, "PACKAGE_SELECTION_CHANGED");
    }
    let Some(c) = config(&proposal["configuration"]) else {
        return fail(400, "INVALID_PACKAGE_CONFIGURATION");
    };
    let hotels = env.d1("HOTELS_DB")?;
    let out = text(&item, "outboundOfferId");
    let back = text(&item, "inboundOfferId");
    let mut fare = 0.;
    for (index, id) in [out, back].into_iter().enumerate() {
        let Some(f) = hotels
            .prepare(crate::flight_catalog_http::PUBLISHED)
            .bind(&[s(id)])?
            .first::<Value>(None)
            .await?
        else {
            return fail(409, "PACKAGE_FLIGHT_UNAVAILABLE");
        };
        if kepler_flight::flight_expired(&f, now) || f["currency"] != "USD" {
            return fail(409, "PACKAGE_FLIGHT_UNAVAILABLE");
        }
        let (leg, key, date) = if index == 0 {
            ("outbound", "outbound", "startDate")
        } else if out == back {
            ("inbound", "inbound", "endDate")
        } else {
            ("inbound", "outbound", "endDate")
        };
        if f[format!("{key}_origin")] != item[leg]["origin"]
            || f[format!("{key}_destination")] != item[leg]["destination"]
            || f[format!("{key}_date")] != item[date]
            || (out != back && !f["inbound_origin"].is_null())
        {
            return fail(409, "PACKAGE_FLIGHT_CHANGED");
        }
        if index == 0 || out != back {
            let Some(price) = f["per_traveler_fare"]
                .as_f64()
                .filter(|n| n.is_finite() && *n > 0.)
            else {
                return fail(409, "PACKAGE_FLIGHT_UNAVAILABLE");
            };
            fare += price;
        }
    }
    let both = item["kind"] == "makkah-madinah";
    let total = item["totalNights"].as_u64().unwrap_or_default();
    let dn = item["madinahNights"].as_u64().unwrap_or(0);
    let mn = item["makkahNights"]
        .as_u64()
        .unwrap_or(total.saturating_sub(dn));
    if mn == 0
        || mn.checked_add(dn) != Some(total)
        || both != (dn > 0)
        || (!both && (c["haramainEnabled"] == true || !c["madinahRoomId"].is_null()))
    {
        return fail(409, "PACKAGE_STAY_UNAVAILABLE");
    }
    let mut pricing = json!({"tier":item["tier"],"tripType":"roundTrip","includeMadinah":both,"travelers":c,"meals":c,
        "transferVehicle":c["transferVehicle"],"includeHaramainTrain":c["haramainEnabled"],"haramainFareClass":c["haramainFareClass"],"haramainTicketCount":c["haramainTicketCount"],
        "journeyFare":{"currency":"USD","fareScope":"perPassenger","amount":fare}});
    for (city, nights) in [("makkah", mn), ("madinah", dn)] {
        if nights == 0 {
            continue;
        }
        let hotel = text(&item, &format!("{city}HotelId"));
        let room = c[format!("{city}RoomId")].as_str();
        let Ok(cost) = crate::hotel_http::cost(env, hotel, room, nights as u32).await? else {
            return fail(409, "PACKAGE_HOTEL_UNAVAILABLE");
        };
        pricing[format!("{city}Hotel")] = cost;
    }
    let Ok(quote) = kepler_pricing::calculate(&pricing, true, "") else {
        return fail(409, "PACKAGE_PRICE_UNAVAILABLE");
    };
    for k in [
        "pricePerPerson",
        "totalPackagePrice",
        "currency",
        "isEstimated",
    ] {
        item[k] = quote[k].clone()
    }
    item["configuration"] = c;
    for _ in 0..4 {
        let Some(random) = kepler_identity::random_hex_32() else {
            return fail(503, "PACKAGE_ID_UNAVAILABLE");
        };
        let Ok(n) = u64::from_str_radix(&random[..16], 16) else {
            return fail(503, "PACKAGE_ID_UNAVAILABLE");
        };
        let id = format!("{:010}", n % 10_000_000_000);
        item["id"] = json!(id);
        let expires = text(&row, "expires_at");
        let saved = db
            .prepare(SAVE_CHILD)
            .bind(&[
                s(&id),
                s(&item.to_string()),
                s(stamp),
                s(parent),
                s(expires),
                s(text(&row, "payload_json")),
            ])?
            .first::<Value>(None)
            .await?;
        if saved.is_some() {
            return envelope(&item, stamp, expires);
        }
    }
    fail(409, "PACKAGE_RETRY_REQUIRED")
}
pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    if !crate::client_runtime::live(env) && !enabled(&req, env) {
        return fail(503, "STOREFRONT_PREVIEW_DISABLED");
    }
    let path = req.path();
    let id = suffix(&path);
    let method = req.method().to_string();
    let allowed = if path == ROOT {
        "GET, POST"
    } else if id == "snapshot" {
        "POST"
    } else {
        "GET"
    };
    if !allowed.split(", ").any(|v| v == method) {
        let mut r = fail(405, "METHOD_NOT_ALLOWED")?;
        r.headers_mut().set("allow", allowed)?;
        return Ok(r);
    }
    let now = js_sys::Date::now() as i64;
    let stamp = js_sys::Date::new_0()
        .to_iso_string()
        .as_string()
        .ok_or_else(|| worker::Error::RustError("clock".into()))?;
    let db = env.d1("BOOKINGS_DB")?;
    if method == "POST" {
        let body = match read_body(&mut req, 65_536).await? {
            Ok(body) => body,
            Err(response) => return Ok(response),
        };
        if id == "snapshot" {
            return share(env, &db, &body, now, &stamp).await;
        }
        if body["cursor"].as_u64().is_none() {
            return fail(400, "INVALID_CURSOR");
        }
        return page(
            env,
            &db,
            text(&body, "mode"),
            &text(&body, "origin").to_ascii_uppercase(),
            500,
            true,
            now,
            &stamp,
        )
        .await;
    }
    if package_id(id) {
        let Some(row) = db
            .prepare(FIND)
            .bind(&[s(id), s(&stamp)])?
            .first::<Value>(None)
            .await?
        else {
            return fail(404, "PACKAGE_NOT_FOUND");
        };
        let Some(p) = unpack(&row, now) else {
            return fail(409, "PACKAGE_UNAVAILABLE");
        };
        return envelope(&p, text(&row, "generated_at"), text(&row, "expires_at"));
    }
    let url = req.url()?;
    let query = |key: &str| {
        url.query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
    };
    let origin = query("origins").unwrap_or_default().to_ascii_uppercase();
    let limit = query("limit")
        .map_or(Some(500), |v| v.parse::<usize>().ok())
        .unwrap_or(0);
    page(
        env,
        &db,
        &query("mode").unwrap_or_default(),
        &origin,
        limit,
        false,
        now,
        &stamp,
    )
    .await
}
