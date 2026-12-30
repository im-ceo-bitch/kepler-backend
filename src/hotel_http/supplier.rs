//! Fixed-origin LiteAPI client. A room offer must have come from the supplier before prebooking.
use super::s;
use crate::nuitee_quote_http::{read, Cached};
use futures_util::future::{select, Either};
use kepler_hotel::nuitee::{liteapi as map, text, Stay};
use serde_json::{json, Value};
use std::{collections::BTreeSet, time::Duration};
use wasm_bindgen::JsValue;
use worker::{
    AbortController, D1Database, Delay, Env, Fetch, Headers, Method, Request, RequestInit,
    RequestRedirect,
};
type Outcome<T> = Result<T, &'static str>;
const STORE:&str="INSERT INTO nuitee_hotel_cache(key,payload,updated_at,expires_at) VALUES(?1,?2,?3,?4) ON CONFLICT(key) DO UPDATE SET payload=excluded.payload,updated_at=excluded.updated_at,expires_at=excluded.expires_at WHERE excluded.updated_at>=nuitee_hotel_cache.updated_at";
const LEASE:&str="INSERT INTO nuitee_hotel_cache(key,payload,updated_at,expires_at) SELECT ?1,?2,?3,?4 WHERE (SELECT COUNT(*) FROM nuitee_hotel_cache WHERE key>='room-lease:v3:' AND key<'room-lease:v3;' AND expires_at>?3)<4 AND (?5=1 OR (SELECT COUNT(*) FROM nuitee_hotel_cache WHERE key>='room-lease:v3:' AND key<'room-lease:v3;' AND expires_at>?3 AND payload LIKE 'catalogue:%')<3) ON CONFLICT(key) DO UPDATE SET payload=excluded.payload,updated_at=excluded.updated_at,expires_at=excluded.expires_at WHERE nuitee_hotel_cache.expires_at<=?3 RETURNING key";
const FAIL: &str = "NUITEE_CACHE_UNAVAILABLE";
fn now() -> f64 {
    js_sys::Date::now()
}
fn num(n: f64) -> JsValue {
    JsValue::from_f64(n)
}
fn credential(env: &Env) -> Outcome<String> {
    if !crate::client_runtime::live(env) {
        return Err("NUITEE_NOT_CONFIGURED");
    }
    env.secret("NUITEE_API_KEY")
        .ok()
        .map(|v| v.to_string().trim().to_owned())
        .filter(|v| !v.is_empty())
        .ok_or("NUITEE_NOT_CONFIGURED")
}
pub fn sandbox(env: &Env) -> Outcome<bool> {
    Ok(credential(env)?.starts_with("sand_"))
}
async fn save(db: &D1Database, key: &str, data: Value, ttl: u32) -> Outcome<Cached> {
    let updated = now();
    db.prepare(STORE)
        .bind(&[
            s(key),
            s(&data.to_string()),
            num(updated),
            num(updated + ttl as f64 * 1000.),
        ])
        .map_err(|_| FAIL)?
        .run()
        .await
        .map_err(|_| FAIL)?;
    Ok(Cached {
        data,
        updated,
        fresh: true,
    })
}
fn make(key: &str, url: &str, body: Option<Value>) -> worker::Result<Request> {
    let headers = Headers::new();
    headers.set("x-api-key", key)?;
    headers.set("accept", "application/json")?;
    let mut init = RequestInit::new();
    if let Some(body) = body {
        headers.set("content-type", "application/json")?;
        init.with_method(Method::Post)
            .with_body(Some(s(&body.to_string())));
    }
    init.with_headers(headers)
        .with_redirect(RequestRedirect::Error);
    Request::new_with_init(url, &init)
}
async fn call(env: &Env, db: &D1Database, path: &str, body: Option<Value>) -> Outcome<Value> {
    let key = credential(env)?;
    if read(db, "provider:cooldown:v1", now())
        .await?
        .is_some_and(|v| v.fresh)
    {
        return Err("NUITEE_RATE_LIMIT");
    }
    let host = if path == "/rates/prebook" {
        "book"
    } else {
        "api"
    };
    let timeout = if body.is_some() { 45 } else { 22 };
    let req = make(
        &key,
        &format!("https://{host}.liteapi.travel/v3.0{path}"),
        body,
    )
    .map_err(|_| "NUITEE_REQUEST_FAILED")?;
    let controller = AbortController::default();
    let signal = controller.signal();
    let work = Box::pin(async {
        let mut res = Fetch::Request(req)
            .send_with_signal(&signal)
            .await
            .map_err(|_| "NUITEE_NETWORK")?;
        let status = res.status_code();
        let retry = res
            .headers()
            .get("retry-after")
            .ok()
            .flatten()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(60)
            .clamp(1, 3600);
        if res
            .headers()
            .get("content-length")
            .ok()
            .flatten()
            .and_then(|v| v.parse::<usize>().ok())
            .is_some_and(|n| n > 8_388_608)
        {
            return Err("NUITEE_INVALID_RESPONSE");
        }
        let bytes = res.bytes().await.map_err(|_| "NUITEE_NETWORK")?;
        if bytes.len() > 8_388_608 {
            return Err("NUITEE_INVALID_RESPONSE");
        }
        let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Ok((status, retry, value))
    });
    let timer = Box::pin(Delay::from(Duration::from_secs(timeout)));
    let (status, retry, value) = match select(work, timer).await {
        Either::Left((out, _)) => out?,
        Either::Right((_, p)) => {
            controller.abort();
            drop(p);
            return Err("NUITEE_TIMEOUT");
        }
    };
    let code = &value["error"]["code"];
    if status == 429 || code == 4290 || code == "4290" {
        save(db, "provider:cooldown:v1", json!(true), retry).await?;
        return Err("NUITEE_RATE_LIMIT");
    }
    if (code == 2001 || code == "2001") && path.starts_with("/hotels/") {
        return Ok(json!({"data":[],"explicitUnavailable":true}));
    }
    if code == 4011 || code == "4011" {
        return Err("NUITEE_SUPPLIER_TIMEOUT");
    }
    if !(200..300).contains(&status) || !value["error"].is_null() || value["data"].is_null() {
        return Err("NUITEE_INVALID_RESPONSE");
    }
    Ok(value)
}
pub async fn prebook(env: &Env, db: &D1Database, offer: &str) -> Outcome<Value> {
    let mut raw = call(
        env,
        db,
        "/rates/prebook",
        Some(json!({"offerId":offer,"usePaymentSdk":false})),
    )
    .await?;
    Ok(raw["data"].take())
}
pub async fn catalog(env: &Env, db: &D1Database, city: &str) -> Outcome<Cached> {
    // Coalesce paginated refreshes across isolates as well as within one request.
    let lease = format!("catalog-lease:v1:{city}");
    let token = kepler_identity::random_hex_32().ok_or("NUITEE_BUSY")?;
    let start = now();
    let acquired=db.prepare("INSERT INTO nuitee_hotel_cache(key,payload,updated_at,expires_at) VALUES(?1,?2,?3,?4) ON CONFLICT(key) DO UPDATE SET payload=excluded.payload,updated_at=excluded.updated_at,expires_at=excluded.expires_at WHERE nuitee_hotel_cache.expires_at<=?3 RETURNING key")
        .bind(&[s(&lease),s(&token),num(start),num(start+300000.)]).map_err(|_|FAIL)?.first::<Value>(None).await.map_err(|_|FAIL)?;
    if acquired.is_none() {
        return Err("NUITEE_BUSY");
    }
    let outcome = load_catalog(env, db, city).await;
    if let Ok(stmt) = db
        .prepare("DELETE FROM nuitee_hotel_cache WHERE key=?1 AND payload=?2")
        .bind(&[s(&lease), s(&token)])
    {
        let _ = stmt.run().await;
    }
    outcome
}
async fn load_catalog(env: &Env, db: &D1Database, city: &str) -> Outcome<Cached> {
    if let Some(latest) = read(db, &format!("catalog:v3:{city}"), now())
        .await?
        .filter(|v| v.fresh)
    {
        return Ok(latest);
    }
    let names = match city {
        "makkah" => ["Makkah", "Mecca"],
        "madinah" => ["Medina", "Madinah"],
        _ => return Err("INVALID_CITY"),
    };
    let mut seen = BTreeSet::new();
    let mut items = Vec::new();
    for name in names {
        let mut offset = 0;
        let mut received = BTreeSet::new();
        let mut total = None;
        for page in 0..50 {
            let result = call(
                env,
                db,
                &format!("/data/hotels?countryCode=SA&cityName={name}&limit=200&offset={offset}"),
                None,
            )
            .await?;
            let rows = result["data"].as_array().ok_or("NUITEE_INVALID_CATALOG")?;
            total = map::number(&result["total"])
                .or_else(|| map::number(&result["pagination"]["total"]))
                .or_else(|| map::number(&result["meta"]["total"]))
                .map(|n| n as usize)
                .or(total);
            if rows.is_empty() {
                break;
            }
            let prev = received.len();
            for row in rows {
                let id = text(row, "id");
                if !id.is_empty() {
                    received.insert(id.to_owned());
                }
                if let Some(item) = map::item(row) {
                    if seen.insert(id.to_owned()) {
                        items.push(item)
                    }
                }
            }
            if received.len() == prev {
                return Err("NUITEE_CATALOG_REPEATED_PAGE");
            }
            offset += rows.len();
            if total.is_some_and(|n| offset >= n) {
                break;
            }
            if page == 49 {
                return Err("NUITEE_CATALOG_PAGE_LIMIT");
            }
        }
        if total.is_some_and(|n| received.len() < n) {
            return Err("NUITEE_CATALOG_INCOMPLETE");
        }
    }
    if items.is_empty() {
        return Err("NUITEE_CATALOG_EMPTY");
    }
    let sort = |h: &Value, k: &str| h[k].as_f64().unwrap_or(0.);
    items.sort_by(|a, b| {
        sort(b, "stars")
            .total_cmp(&sort(a, "stars"))
            .then_with(|| sort(b, "rating").total_cmp(&sort(a, "rating")))
            .then_with(|| text(a, "id").cmp(text(b, "id")))
    });
    save(
        db,
        &format!("catalog:v3:{city}"),
        Value::Array(items),
        7 * 86400,
    )
    .await
}
pub async fn descriptions(
    env: &Env,
    db: &D1Database,
    key: &str,
    id: &str,
    language: &str,
    offset: Option<u32>,
) -> Outcome<Cached> {
    let lang = if language == "uz-cyrl" {
        "uz"
    } else {
        language
    };
    let (value, ttl) = if let Some(offset) = offset {
        let raw = call(
            env,
            db,
            &format!("/data/reviews?hotelId={id}&language={lang}&limit=10&offset={offset}"),
            None,
        )
        .await?;
        (
            map::reviews(&raw, id, offset).ok_or("NUITEE_REVIEWS_INVALID")?,
            86400,
        )
    } else {
        let raw = call(
            env,
            db,
            &format!("/data/hotel?hotelId={id}&language={lang}"),
            None,
        )
        .await?;
        (
            map::detail(&raw["data"], id).ok_or("NUITEE_HOTEL_NOT_FOUND")?,
            7 * 86400,
        )
    };
    save(db, key, value, ttl).await
}
pub async fn minimums(
    env: &Env,
    db: &D1Database,
    city: &str,
    stay: &Stay,
    hotels: &[Value],
) -> Outcome<(Cached, bool)> {
    let ids: Vec<_> = hotels.iter().map(|v| text(v, "id")).collect();
    let mut merged = Vec::new();
    let mut updated = now();
    let mut fresh = true;
    let mut explicit = true;
    for ids in ids.chunks(200) {
        let key = map::minimum_key(stay, city, ids);
        let old = read(db, &key, now())
            .await?
            .filter(|p| p.data.is_array() && (0.0..21_600_000.).contains(&(now() - p.updated)));
        let cached = if old.as_ref().is_some_and(|p| p.fresh) {
            explicit = false;
            old.unwrap()
        } else {
            match call(
                env,
                db,
                "/hotels/min-rates",
                Some(map::request(stay, ids, false)),
            )
            .await
            {
                Ok(raw) => {
                    let data = map::minimums(&raw, ids)?;
                    explicit &= raw["explicitUnavailable"] == true;
                    if data.as_array().is_some_and(|a| !a.is_empty()) {
                        save(db, &key, data, 900).await?
                    } else {
                        Cached {
                            data,
                            fresh: true,
                            updated: now(),
                        }
                    }
                }
                Err(e) => {
                    explicit = false;
                    old.ok_or(e)?
                }
            }
        };
        updated = updated.min(cached.updated);
        fresh &= cached.fresh;
        merged.extend(
            cached
                .data
                .as_array()
                .ok_or("NUITEE_INVALID_MINIMUMS")?
                .iter()
                .cloned(),
        );
    }
    Ok((
        Cached {
            data: Value::Array(merged),
            updated,
            fresh,
        },
        explicit,
    ))
}
pub async fn rates(
    env: &Env,
    db: &D1Database,
    stay: &Stay,
    id: &str,
    interactive: bool,
    force: bool,
) -> Outcome<(Cached, bool, bool)> {
    let key = stay.rates_key(id);
    let lease = format!("room-lease:v3:{key}");
    let token = format!(
        "{}:{}",
        if interactive { "detail" } else { "catalogue" },
        kepler_identity::random_hex_32().ok_or("NUITEE_BUSY")?
    );
    let stamp = now();
    let locked = db
        .prepare(LEASE)
        .bind(&[
            s(&lease),
            s(&token),
            num(stamp),
            num(stamp + 75000.),
            num(if interactive { 1. } else { 0. }),
        ])
        .map_err(|_| FAIL)?
        .first::<Value>(None)
        .await
        .map_err(|_| FAIL)?;
    if locked.is_none() {
        return Err("NUITEE_BUSY");
    }
    let result = async {
        if !force {
            if let Some(c) = read(db, &key, now()).await?.filter(|c| {
                c.fresh
                    && (0.0..300000.).contains(&(now() - c.updated))
                    && c.data.as_array().is_some_and(|a| !a.is_empty())
            }) {
                return Ok((c, true, true));
            }
        }
        let raw = call(
            env,
            db,
            "/hotels/rates",
            Some(map::request(stay, &[id], true)),
        )
        .await?;
        let data = map::offers(&raw, id)?;
        let explicit = raw["explicitUnavailable"] == true;
        let offers = data.as_array().is_some_and(|a| !a.is_empty());
        let value = if offers || explicit {
            save(db, &key, data, if offers { 300 } else { 60 }).await?
        } else {
            Cached {
                data,
                fresh: true,
                updated: now(),
            }
        };
        Ok((value, offers || explicit, false))
    }
    .await;
    if let Ok(del) = db
        .prepare("DELETE FROM nuitee_hotel_cache WHERE key=?1 AND payload=?2")
        .bind(&[s(&lease), s(&token)])
    {
        let _ = del.run().await;
    }
    result
}
