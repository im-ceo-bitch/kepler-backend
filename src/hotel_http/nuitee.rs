//! Live inventory uses D1 plus LiteAPI refresh. Never infer
//! sold-out inventory from a cache miss or return expired bookable offers.
use super::{err, s, supplier};
use crate::nuitee_quote_http::{catalog, read, Cached};
use kepler_hotel::nuitee::{detail, hotel_id, language, rates, reviews, text, Page, Stay};
use serde_json::{json, Value};
use worker::{D1Database, Env, Request, Response, Result};

pub fn is_path(path: &str) -> bool {
    matches!(
        path,
        "/api/package/nuitee/hotels"
            | "/api/package/nuitee/hotel"
            | "/api/package/nuitee/reviews"
            | "/api/package/nuitee/rates"
    )
}
const RATES_BY_KEY:&str="SELECT k.key AS hotel_id, c.payload, c.updated_at FROM json_each(?1) k JOIN nuitee_hotel_cache c ON c.key=k.value WHERE c.expires_at>?2 AND c.updated_at BETWEEN (?2-600000) AND ?2";

// Resolve one page of child-sensitive prices in a single indexed query.
// A failure here must leave the independent catalogue usable.
async fn page_minimums(
    db: &D1Database,
    page: &Page,
    stay: &Stay,
    now: f64,
) -> Result<Option<Cached>> {
    if page.hotels.is_empty() || page.hotels.len() > 100 {
        return Ok(None);
    }
    let mut keys = json!({});
    for h in &page.hotels {
        let id = text(h, "id");
        keys[id] = json!(stay.rates_key(id));
    }
    let rows = db
        .prepare(RATES_BY_KEY)
        .bind(&[s(&keys.to_string()), wasm_bindgen::JsValue::from_f64(now)])?
        .all()
        .await?
        .results::<Value>()?;
    let mut values = vec![];
    let mut updated = now;
    for r in rows {
        let Ok(payload) = serde_json::from_str::<Value>(text(&r, "payload")) else {
            continue;
        };
        let Some(mut offer) = rates(&payload, None).and_then(|v| v.into_iter().next()) else {
            continue;
        };
        offer["hotelId"] = r["hotel_id"].clone();
        values.push(offer);
        updated = updated.min(r["updated_at"].as_f64().unwrap_or(now));
    }
    Ok((!values.is_empty()).then_some(Cached {
        data: Value::Array(values),
        fresh: true,
        updated,
    }))
}

async fn list(
    env: &Env,
    input: &Value,
    db: &D1Database,
    sandbox: bool,
    now: f64,
) -> Result<Response> {
    let city = text(input, "city").to_ascii_lowercase();
    if !matches!(city.as_str(), "makkah" | "madinah") {
        return err(400, "INVALID_CITY");
    }
    let stay = match Stay::parse(input, now as i64, true) {
        Ok(v) => v,
        Err(e) => return err(400, e),
    };
    let live = crate::client_runtime::live(env);
    let mut catalog_data = catalog(db, &city, now).await.ok().flatten();
    if live && catalog_data.as_ref().is_none_or(|c| !c.fresh) {
        if let Ok(fresh) = supplier::catalog(env, db, &city).await {
            catalog_data = Some(fresh)
        }
    }
    let Some(c) = catalog_data else {
        return err(503, "NUITEE_CATALOG_UNAVAILABLE");
    };
    let mut page = match Page::parse(input, &c.data) {
        Ok(v) => v,
        Err("NUITEE_CACHE_UNAVAILABLE") => return err(503, "NUITEE_CACHE_UNAVAILABLE"),
        Err(e) => return err(400, e),
    };
    let requested = input["catalogOnly"] != "1";
    let mut prices = None;
    let mut explicit = false;
    if requested && live && !page.hotels.is_empty() {
        if input["ratesOnly"] == "1" {
            prices = page_minimums(db, &page, &stay, now).await.ok().flatten();
        }
        if prices.as_ref().is_none_or(|p| {
            p.data
                .as_array()
                .is_none_or(|v| v.len() != page.hotels.len())
        }) {
            if let Ok((data, unavailable)) =
                supplier::minimums(env, db, &city, &stay, &page.hotels).await
            {
                prices = Some(data);
                explicit = unavailable;
            }
        }
    }
    if requested && !live {
        if let Some(key) = stay.minimum_key(&city) {
            prices =
                read(db, &key, now).await.ok().flatten().filter(|p| {
                    p.data.is_array() && (0.0..21_600_000.).contains(&(now - p.updated))
                });
        }
        if prices.is_none() {
            prices = page_minimums(db, &page, &stay, now).await.ok().flatten();
        }
    }
    let stale = prices.as_ref().is_some_and(|p| !p.fresh);
    let unavailable = requested && !page.hotels.is_empty() && (prices.is_none() || stale);
    page.apply_prices(prices.as_ref().map(|p| &p.data), stale, requested);
    if explicit {
        for h in &mut page.hotels {
            if h["minimumRate"].is_null() {
                h["rateStatus"] = json!("no_availability")
            }
        }
    }
    Response::from_json(&json!({
        "ok":true,"provider":"nuitee","sandbox":sandbox,"city":city,
        "checkin":stay.checkin,"checkout":stay.checkout,"adults":stay.adults,
        "priceType":"room_total","currency":"USD","hotelCatalogStale":!c.fresh,
        "pricesStale":stale,"pricesUpdatedAt":prices.map(|p|p.updated),
        "rateError":unavailable.then_some("RATES_UNAVAILABLE"),
        "hotels":page.hotels,"total":page.total,"nextOffset":page.next
    }))
}

pub async fn dispatch(mut req: Request, env: &Env, db: &D1Database) -> Result<Response> {
    let now = js_sys::Date::now();
    let path = req.path();
    let live = crate::client_runtime::live(env);
    let sandbox = if live {
        if db
            .prepare(crate::nuitee_quote_http::CACHE_SCHEMA)
            .run()
            .await
            .is_err()
        {
            return err(503, "NUITEE_CACHE_UNAVAILABLE");
        }
        match supplier::sandbox(env) {
            Ok(mode) => mode,
            Err(e) => return err(503, e),
        }
    } else {
        env.var("KEPLER_NUITEE_QUOTE_FIXTURE")
            .ok()
            .and_then(|v| serde_json::from_str::<Value>(&v.to_string()).ok())
            .is_none_or(|v| v["mode"] != "production")
    };
    let input: Value = if path.ends_with("/rates") {
        if req
            .headers()
            .get("content-length")?
            .and_then(|v| v.parse::<usize>().ok())
            .is_some_and(|n| n > 16_384)
        {
            return err(413, "REQUEST_TOO_LARGE");
        }
        let bytes = req.bytes().await?;
        if bytes.len() > 16_384 {
            return err(413, "REQUEST_TOO_LARGE");
        }
        let Ok(body) = serde_json::from_slice::<Value>(&bytes) else {
            return err(400, "INVALID_JSON");
        };
        body
    } else {
        req.url()?
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), Value::String(v.into_owned())))
            .collect()
    };
    if path.ends_with("/hotels") {
        return list(env, &input, db, sandbox, now).await;
    }
    let id = text(&input, "hotelId");
    if !hotel_id(id) {
        return err(400, "INVALID_HOTEL_ID");
    }
    let mut listed = false;
    for city in ["makkah", "madinah"] {
        match catalog(db, city, now).await {
            Err(e) => return err(503, e),
            Ok(Some(c))
                if c.data
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|r| r["id"] == id)) =>
            {
                listed = true;
                break;
            }
            _ => {}
        }
    }
    if !listed {
        return err(404, "HOTEL_NOT_IN_CATALOG");
    }
    let lang = language(text(&input, "language"));
    if path.ends_with("/reviews") {
        let Some(offset) = input
            .get("offset")
            .map_or(Some(0), |v| v.as_str()?.parse::<u32>().ok())
            .filter(|n| *n <= 5000)
        else {
            return err(400, "INVALID_OFFSET");
        };
        let key = format!("reviews:v1:{id}:{lang}:{offset}");
        let mut result = read(db, &key, now).await.ok().flatten();
        if live && result.as_ref().is_none_or(|r| !r.fresh) {
            if let Ok(fresh) = supplier::descriptions(env, db, &key, id, &lang, Some(offset)).await
            {
                result = Some(fresh)
            }
        }
        let Some(value) = result.and_then(|c| reviews(&c.data, !c.fresh)) else {
            return err(503, "NUITEE_REVIEWS_UNAVAILABLE");
        };
        return Response::from_json(&value);
    }
    if path.ends_with("/hotel") {
        let mut keys = vec![];
        if lang != "en" {
            keys.push(format!("detail:v5:{id}:{lang}"))
        }
        keys.push(format!("detail:v1:{id}"));
        for (idx, key) in keys.into_iter().enumerate() {
            let mut result = read(db, &key, now).await.ok().flatten();
            if live && idx == 0 && result.as_ref().is_none_or(|r| !r.fresh) {
                if let Ok(fresh) = supplier::descriptions(env, db, &key, id, &lang, None).await {
                    result = Some(fresh)
                }
            }
            if let Some(c) = result {
                if let Some(hotel) = detail(&c.data, id) {
                    return Response::from_json(
                        &json!({"ok":true,"sandbox":sandbox,"stale":!c.fresh||idx>0,"hotel":hotel}),
                    );
                }
            }
        }
        return err(503, "NUITEE_DETAIL_UNAVAILABLE");
    }
    let stay = match Stay::parse(&input, now as i64, false) {
        Ok(v) => v,
        Err(e) => return err(400, e),
    };
    let force = input["forceRefresh"] == true;
    if !live && force {
        return err(503, "NUITEE_REFRESH_UNAVAILABLE");
    }
    let key = stay.rates_key(id);
    let cached = read(db, &key, now).await.ok().flatten().filter(|c| {
        !force
            && c.fresh
            && (0.0..if live { 300000. } else { 600000. }).contains(&(now - c.updated))
    });
    let (c, confirmed, was_cached) = if let Some(c) = cached {
        let confirmed = c.data.as_array().is_some_and(|rows| !rows.is_empty() || live);
        (c, confirmed, true)
    } else if input["cacheOnly"] == true {
        return err(404, "NUITEE_CACHE_MISS");
    } else if live {
        match supplier::rates(env, db, &stay, id, input["priority"] != "catalogue", force).await {
            Ok(value) => value,
            Err(e) => return err(503, e),
        }
    } else {
        return err(503, "NUITEE_RATES_UNAVAILABLE");
    };
    let translation = if lang == "en" {
        None
    } else {
        read(db, &format!("{key}:text:v2:{lang}"), now)
            .await
            .ok()
            .flatten()
            .filter(|c| c.fresh)
    };
    let Some(offers) = rates(&c.data, translation.as_ref().map(|c| &c.data)) else {
        return err(503, "NUITEE_RATES_UNAVAILABLE");
    };
    // A legacy empty cache entry has no evidence of confirmed unavailability.
    let children = input["children"].as_array().cloned().unwrap_or_default();
    Response::from_json(&json!({
        "ok":true,"sandbox":sandbox,"hotelId":id,
        "checkin":stay.checkin,"checkout":stay.checkout,"adults":stay.adults,"children":children,
        "availabilityConfirmed":confirmed,"observedAt":c.updated,"rates":offers,"cached":was_cached
    }))
}
