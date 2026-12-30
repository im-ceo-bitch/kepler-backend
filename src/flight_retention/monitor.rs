//! iumrah client scheduled jobs. Times use the trigger instant rather than dispatch latency.
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use kepler_flight::{
    flight_expired,
    sweep::{self, Quote},
};
use kepler_identity::{random_hex_32, sha256_hex};
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{D1Database as Db, D1PreparedStatement as Stmt, Env, Error, Result, ScheduledEvent};
fn s(v: &str) -> JsValue {
    JsValue::from_str(v)
}
fn n(v: i64) -> JsValue {
    JsValue::from_f64(v as f64)
}
fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn id() -> Result<JsValue> {
    random_hex_32()
        .map(|v| s(&v))
        .ok_or_else(|| Error::RustError("random unavailable".into()))
}
fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}
fn now() -> Result<DateTime<Utc>> {
    crate::quote_gateway_http::clock().map(|v| v.0)
}
async fn rows(db: &Db, sql: &str, params: &[JsValue]) -> Result<Vec<Value>> {
    db.prepare(sql)
        .bind(params)?
        .all()
        .await?
        .results::<Value>()
}
async fn page(db: &Db, rows: Vec<Stmt>) -> Result<()> {
    let mut group = vec![];
    for stmt in rows {
        group.push(stmt);
        if group.len() == 40 {
            db.batch(std::mem::take(&mut group)).await?;
        }
    }
    if !group.is_empty() {
        db.batch(group).await?;
    }
    Ok(())
}
async fn expire(db: &Db, at: DateTime<Utc>) -> Result<()> {
    let ms = at.timestamp_millis();
    let timestamp = stamp(at);
    for table in [
        "curated_flight_offers",
        "flight_search_cache",
        "business_flight_sync_feeds",
    ] {
        let (key,projection)=match table{"curated_flight_offers"=>("id","itinerary_json,outbound_date,inbound_date,outbound_origin,inbound_origin,updated_at"),"flight_search_cache"=>("cache_key","response_json,outbound_date,inbound_date,outbound_origin,inbound_origin,fresh_until"),_=>("owner_login","snapshot_json")};
        let mut cursor = String::new();
        loop {
            let results=rows(db,&format!("SELECT {key},{projection} FROM {table} WHERE {key}>?1 ORDER BY {key} LIMIT 100"),&[s(&cursor)]).await?;
            let mut statements = vec![];
            for row in &results {
                cursor = field(row, key).to_owned();
                match table {
                    "curated_flight_offers" => {
                        if flight_expired(row, ms) {
                            statements.push(db.prepare("DELETE FROM curated_flight_offers WHERE id=? AND itinerary_json=? AND updated_at=?").bind(&[s(&cursor),s(field(row,"itinerary_json")),s(field(row,"updated_at"))])?);
                        }
                    }
                    _ => {
                        let cache = table == "flight_search_cache";
                        let raw = field(
                            row,
                            if cache {
                                "response_json"
                            } else {
                                "snapshot_json"
                            },
                        );
                        let mut payload: Value = serde_json::from_str(raw).unwrap_or(Value::Null);
                        let (mut before, mut after) = (0, 0);
                        if let Some(list) =
                            payload[if cache { "itineraries" } else { "flights" }].as_array_mut()
                        {
                            before = list.len();
                            list.retain(|f| !flight_expired(f, ms));
                            after = list.len();
                        }
                        if cache {
                            let until = field(row, "fresh_until");
                            if flight_expired(row, ms)
                                || until <= timestamp.as_str()
                                || (before > 0 && after == 0)
                            {
                                statements.push(db.prepare("DELETE FROM flight_search_cache WHERE cache_key=? AND response_json=? AND fresh_until=?").bind(&[s(&cursor),s(raw),s(until)])?);
                            } else if before > after {
                                statements.push(db.prepare("UPDATE flight_search_cache SET response_json=? WHERE cache_key=? AND response_json=? AND fresh_until=?").bind(&[s(&payload.to_string()),s(&cursor),s(raw),s(until)])?);
                            }
                        } else if before > after {
                            statements.push(db.prepare("UPDATE business_flight_sync_feeds SET snapshot_json=?,flight_count=?,updated_at=? WHERE owner_login=? AND snapshot_json=?").bind(&[s(&payload.to_string()),n(after as i64),s(&timestamp),s(&cursor),s(raw)])?);
                        }
                    }
                }
            }
            page(db, statements).await?;
            if results.len() < 100 {
                break;
            }
        }
    }
    db.prepare("DELETE FROM flight_calendar_fares WHERE outbound_date<?1 OR inbound_date<?1 OR delete_after<?1").bind(&[s(&timestamp[..10])])?.run().await?;
    Ok(())
}

const SAVE_FLIGHT:&str="INSERT INTO flights(id,flight_key,airline_code,flight_number,origin,destination,departure_date,departure_at,arrival_at,schedule_source,schedule_observed_at,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,'ignav',?10,?10,?10) ON CONFLICT(flight_key) DO UPDATE SET departure_at=excluded.departure_at,arrival_at=excluded.arrival_at,schedule_source='ignav',schedule_observed_at=excluded.schedule_observed_at,updated_at=excluded.updated_at WHERE flights.departure_at IS NULL";
async fn import(db: &Db, q: &Quote, at: &str) -> Result<()> {
    let legs = &q.segments;
    let mut statements = Vec::new();
    let v = &q.fare;
    let observed = field(v, "checked_at");
    let cur = field(v, "currency");
    let amount = v["amount_minor"].as_i64().unwrap_or_default();
    let brand = field(v, "fare_brand");
    let bundle = legs.len() > 1;
    for row in legs {
        let mut args = vec![id()?];
        args.extend(
            [
                "key",
                "airline_code",
                "flight_number",
                "origin",
                "destination",
                "departure_date",
                "departure_at",
                "arrival_at",
            ]
            .map(|k| s(field(row, k))),
        );
        args.push(s(observed));
        statements.push(db.prepare(SAVE_FLIGHT).bind(&args)?);
    }
    let root = if bundle {
        let key = format!(
            "segments:{}",
            &sha256_hex(
                &legs
                    .iter()
                    .map(|x| field(x, "key"))
                    .collect::<Vec<_>>()
                    .join(">")
            )[..40]
        );
        statements.push(db.prepare("INSERT OR IGNORE INTO flight_itineraries(id,itinerary_key,origin,destination,departure_date,segment_count,stop_count,detail_status,source,created_at,updated_at) VALUES(?1,?1,?2,?3,?4,?5,?5-1,'complete','ignav',?6,?6)").bind(&[s(&key),s(field(&legs[0],"origin")),s(field(&legs[legs.len()-1],"destination")),s(field(&legs[0],"departure_date")),n(legs.len() as i64),s(at)])?);
        for (i, leg) in legs.iter().enumerate() {
            statements.push(db.prepare("INSERT OR IGNORE INTO flight_itinerary_segments(itinerary_id,segment_order,flight_id,transfer_type) SELECT i.id,?2,f.id,'unknown' FROM flight_itineraries i JOIN flights f ON f.flight_key=?3 WHERE i.itinerary_key=?1").bind(&[s(&key),n(i as i64),s(field(leg,"key"))])?);
        }
        key
    } else {
        field(&legs[0], "key").to_owned()
    };
    let (table, owner, owner_id, history, relation) = if bundle {
        (
            "flight_itinerary_bundle_offers",
            "itinerary_id",
            "(SELECT id FROM flight_itineraries WHERE itinerary_key=?1)",
            "flight_itinerary_bundle_history",
            "bundle_offer_id",
        )
    } else {
        (
            "flight_offers",
            "flight_id",
            "(SELECT id FROM flights WHERE flight_key=?1)",
            "price_history",
            "offer_id",
        )
    };
    let filter=format!("{owner}={owner_id} AND provider='ignav' AND fare_brand=?2 AND currency=?3 AND adults=1 AND children=0 AND infants=0");
    let params = [s(&root), s(brand), s(cur)];
    let previous = db
        .prepare(&format!(
            "SELECT id,amount_minor,checked_at FROM {table} WHERE {filter}"
        ))
        .bind(&params)?
        .first::<Value>(None)
        .await?;
    let (source_col, source_val, source_update) = if bundle {
        (
            ",source_reference",
            ",?8",
            ",source_reference=excluded.source_reference",
        )
    } else {
        ("", "", "")
    };
    let mut args = params.to_vec();
    args.extend([id()?, n(amount), s(observed), s(at)]);
    if bundle {
        args.push(q.reference.as_deref().map(s).unwrap_or(JsValue::NULL));
    }
    statements.push(db.prepare(&format!("INSERT INTO {table}(id,{owner},provider,fare_brand,currency,amount_minor,price_scope,checked_at,created_at,updated_at{source_col}) VALUES(?4,{owner_id},'ignav',?2,?3,?5,'api_observed_not_bookable',?6,?7,?7{source_val}) ON CONFLICT({owner},provider,fare_brand,adults,children,infants,currency) DO UPDATE SET amount_minor=excluded.amount_minor,checked_at=excluded.checked_at,updated_at=excluded.updated_at,price_scope=excluded.price_scope{source_update} WHERE julianday(excluded.checked_at)>julianday({table}.checked_at)")).bind(&args)?);
    statements.push(db.prepare(&format!("INSERT INTO {history}(id,{relation},amount_minor,currency,observed_at,provider) SELECT ?4,o.id,o.amount_minor,o.currency,o.checked_at,'ignav' FROM {table} o WHERE {filter} AND checked_at=?5 AND amount_minor=?6 AND NOT EXISTS(SELECT 1 FROM {history} h WHERE h.{relation}=o.id AND h.amount_minor=o.amount_minor AND julianday(h.observed_at)>=COALESCE((SELECT max(julianday(p.observed_at)) FROM {history} p WHERE p.{relation}=o.id),0))")).bind(&[params[0].clone(),s(brand),s(cur),id()?,s(observed),n(amount)])?);
    if !bundle {
        if let Some(reference) = &q.reference {
            statements.push(db.prepare(&format!("INSERT INTO flight_ignav_references(offer_id,ignav_id,observed_at) SELECT id,?4,checked_at FROM flight_offers WHERE {filter} AND checked_at=?5 AND amount_minor=?6 ON CONFLICT(offer_id) DO UPDATE SET ignav_id=excluded.ignav_id,observed_at=excluded.observed_at")).bind(&[s(&root),s(brand),s(cur),s(reference),s(observed),n(amount)])?);
        }
        if let Some(old) = previous {
            let offer = field(&old, "id");
            let old_amount = old["amount_minor"].as_i64().unwrap_or_default();
            if old_amount != amount {
                let fp = sha256_hex(&format!(
                    "{offer}|{old_amount}|{amount}|{cur}|ignav|{observed}"
                ));
                statements.push(db.prepare("INSERT OR IGNORE INTO flight_price_change_outbox(id,offer_id,previous_amount_minor,new_amount_minor,currency,source,observed_at,event_fingerprint) SELECT ?1,id,?2,amount_minor,currency,'ignav',checked_at,?3 FROM flight_offers WHERE id=?4 AND checked_at=?5 AND amount_minor=?6").bind(&[id()?,n(old_amount),s(&fp[..40]),s(offer),s(observed),n(amount)])?);
            }
        }
    }
    db.batch(statements).await?;
    Ok(())
}
const SEARCH_LEASE:&str="INSERT INTO flight_source_search_runs(source,search_key,searched_at,status) VALUES('ignav',?1,?2,'started') ON CONFLICT(source,search_key) DO UPDATE SET searched_at=excluded.searched_at,status='started' WHERE julianday(flight_source_search_runs.searched_at)<julianday(excluded.searched_at)-0.25 RETURNING search_key";
const CHARGE:&str="INSERT INTO flight_source_search_attempt_log(id,source,search_key,attempted_at) SELECT ?1,'ignav',?2,?3 WHERE (SELECT COUNT(*) FROM flight_source_search_attempt_log WHERE source='ignav' AND attempted_at>=?4)<?5 RETURNING id";
const MISSING:&str="SELECT f.origin||'|'||f.destination||'|'||f.departure_date AS k FROM flights f WHERE f.departure_date BETWEEN ?1 AND date(?1,'+30 days') AND NOT EXISTS(SELECT 1 FROM flight_offers o WHERE o.flight_id=f.id AND o.provider IN ('ignav','centrum','uzbekistan','flynas') AND julianday(o.checked_at)>=julianday('now',CASE WHEN o.provider='ignav' THEN '-4 hours' ELSE '-24 hours' END) AND (o.expires_at IS NULL OR julianday(o.expires_at)>julianday('now'))) GROUP BY f.origin,f.destination,f.departure_date ORDER BY f.departure_date LIMIT 300";
async fn monitor(env: &Env, db: &Db, at: DateTime<Utc>) -> Result<()> {
    let Some(key) = env
        .secret("IGNAV_API_KEY")
        .ok()
        .map(|s| s.to_string().trim().to_string())
        .filter(|x| !x.is_empty())
    else {
        return Ok(());
    };
    let day = (at + Duration::hours(5)).date_naive();
    let start = stamp(day.and_hms_opt(0, 0, 0).unwrap().and_utc() - Duration::hours(5));
    let cap = env
        .var("IGNAV_DAILY_SEARCH_LIMIT")
        .ok()
        .and_then(|x| x.to_string().parse::<i64>().ok())
        .unwrap_or(60)
        .clamp(0, 100);
    let used=db.prepare("SELECT count(*) AS used FROM flight_source_search_attempt_log WHERE source='ignav' AND attempted_at>=?").bind(&[s(&start)])?.first::<Value>(None).await?.and_then(|r|r["used"].as_i64()).unwrap_or(cap);
    if used >= cap {
        return Ok(());
    }
    let history=rows(db,"SELECT search_key,searched_at FROM flight_source_search_runs WHERE source='ignav' AND substr(search_key,9,10)>=?1",&[s(&day.to_string())]).await?.into_iter().map(|x|(field(&x,"search_key").to_string(),field(&x,"searched_at").to_string())).collect();
    let missing = rows(db, MISSING, &[s(&day.to_string())])
        .await?
        .into_iter()
        .map(|x| field(&x, "k").to_string())
        .collect();
    let mut imported = 0;
    let mut failed = 0;
    let mut attempted = 0;
    let mut invalid = 0;
    for query in sweep::plan(day, (cap - used) as usize, &history, &missing) {
        let timestamp = stamp(now()?);
        if db
            .prepare(SEARCH_LEASE)
            .bind(&[s(&query.key), s(&timestamp)])?
            .first::<Value>(None)
            .await?
            .is_none()
        {
            continue;
        }
        if db
            .prepare(CHARGE)
            .bind(&[id()?, s(&query.key), s(&timestamp), s(&start), n(cap)])?
            .first::<Value>(None)
            .await?
            .is_none()
        {
            db.prepare("UPDATE flight_source_search_runs SET status='budget_exhausted' WHERE source='ignav' AND search_key=?1 AND searched_at=?2").bind(&[s(&query.key),s(&timestamp)])?.run().await?;
            break;
        }
        attempted += 1;
        let body=json!({"origin":query.origin,"destination":query.destination,"departure_date":query.date,"adults":1,"cabin_class":"economy"}).to_string();
        let (code, payload) = crate::flight_search_http::fetch_once(&key, &body, true)
            .await
            .unwrap_or_else(|code| (code, Value::Null));
        let mut accepted = 0;
        let state = if matches!(code, 402 | 429) {
            "throttled"
        } else if (200..300).contains(&code) && payload["itineraries"].is_array() {
            let observed = field(&payload, "observed_at");
            let checked = stamp(now()?);
            for item in payload["itineraries"].as_array().unwrap().iter().take(100) {
                let Some(q) = sweep::quote(item, observed, &checked, &query) else {
                    invalid += 1;
                    continue;
                };
                import(db, &q, &checked).await?;
                accepted += 1;
            }
            "ok"
        } else {
            "failed"
        };
        if state != "ok" {
            failed += 1
        }
        imported += accepted;
        db.prepare("UPDATE flight_source_search_runs SET status=?1,items_count=?2,message=?3 WHERE source='ignav' AND search_key=?4 AND searched_at=?5").bind(&[s(state),n(accepted),s(&format!("HTTP_{code}")),s(&query.key),s(&timestamp)])?.run().await?;
        if state == "throttled" || matches!(code, 401 | 403) || failed >= 4 {
            break;
        }
    }
    let status = if failed > 0 {
        "partial"
    } else if attempted == 0 {
        "no_tasks"
    } else if imported == 0 {
        "no_verified_fares"
    } else {
        "ok"
    };
    db.prepare("INSERT INTO monitor_runs(id,provider,checked_at,status,accepted,unmatched,rejected,message) VALUES(?1,'ignav',?2,?3,?4,0,?5,?6)").bind(&[id()?,s(&stamp(now()?)),s(status),n(imported),n(invalid),s(&format!("queries={attempted}, failed={failed}"))])?.run().await?;
    Ok(())
}

async fn send_changes(env: &Env, db: &Db) -> Result<()> {
    if !crate::client_delivery::enabled(env) {
        return Ok(());
    }
    let pending=rows(db,"SELECT e.id,e.previous_amount_minor,e.new_amount_minor,e.currency,e.source,f.flight_key,f.airline_code,f.origin,f.destination,f.departure_date FROM flight_price_change_outbox e JOIN flight_offers o ON o.id=e.offer_id JOIN flights f ON f.id=o.flight_id LEFT JOIN flight_push_delivery d ON d.event_id=e.id WHERE e.delivery_state IN ('pending','failed') AND (d.event_id IS NULL OR julianday(d.lease_until)<julianday('now')) ORDER BY e.observed_at LIMIT 15",&[]).await?;
    for row in pending {
        let t = now()?;
        let lease = stamp(t + Duration::minutes(3));
        let event = field(&row, "id");
        if db.prepare("INSERT INTO flight_push_delivery(event_id,lease_until,attempts,updated_at) VALUES(?1,?2,1,?3) ON CONFLICT(event_id) DO UPDATE SET lease_until=excluded.lease_until,attempts=attempts+1,updated_at=excluded.updated_at WHERE julianday(flight_push_delivery.lease_until)<julianday(?3) RETURNING event_id").bind(&[s(event),s(&lease),s(&stamp(t))])?.first::<Value>(None).await?.is_none(){continue}
        let provider = match field(&row, "source") {
            "centrum" => "Centrum Air Bot",
            "uzbekistan" => "Uzbekistan Airways Bot",
            "flynas" => "Flynas Bot",
            "ignav" => "Ignav",
            _ => field(&row, "airline_code"),
        };
        let currency = field(&row, "currency");
        let format_amount = |k: &str| {
            let amount = row[k].as_i64().unwrap_or(0);
            if matches!(currency, "UZS" | "JPY" | "KRW") {
                format!("{amount} {currency}")
            } else {
                format!("{:.2} {currency}", amount as f64 / 100.)
            }
        };
        let body = format!(
            "{} → {} · {} · {} → {}",
            field(&row, "origin"),
            field(&row, "destination"),
            field(&row, "departure_date"),
            format_amount("previous_amount_minor"),
            format_amount("new_amount_minor")
        );
        let delivered=crate::client_delivery::staff_push(env,&format!("{provider} обновил цену"),&body,&json!({"type":"flight_price_changed","flightKey":row["flight_key"],"eventID":event,"section":"price_history"})).await.unwrap_or_default()>0;
        let retry = if delivered {
            "9999-12-31T00:00:00Z".to_string()
        } else {
            stamp(now()? + Duration::hours(1))
        };
        db.batch(vec![
 db.prepare("UPDATE flight_price_change_outbox SET delivery_state=?1 WHERE id=?2 AND EXISTS(SELECT 1 FROM flight_push_delivery WHERE event_id=?2 AND lease_until=?3)").bind(&[s(if delivered{"delivered"}else{"failed"}),s(event),s(&lease)])?,
 db.prepare("UPDATE flight_push_delivery SET last_error=?1,lease_until=?2,updated_at=?3 WHERE event_id=?4 AND lease_until=?5").bind(&[if delivered{JsValue::NULL}else{s("NOT_DELIVERED")},s(&retry),s(&stamp(now()?)),s(event),s(&lease)])?
 ]).await?;
    }
    Ok(())
}
pub async fn live_tick(event: &ScheduledEvent, env: &Env) -> Result<()> {
    if !crate::client_runtime::live(env) || !event.schedule().is_finite() {
        return Ok(());
    }
    let Some(at) = DateTime::from_timestamp_millis(event.schedule() as i64) else {
        return Ok(());
    };
    let expiry = if event.cron() == "*/5 * * * *" && at.timestamp().rem_euclid(900) < 60 {
        expire(&env.d1("HOTELS_DB")?, at).await
    } else {
        Ok(())
    };
    if super::due(&event.cron(), event.schedule()) {
        let db = env.d1("FLIGHTS_DB")?;
        let retain = db
            .batch(super::QUERIES.iter().map(|q| db.prepare(*q)).collect())
            .await;
        let push = send_changes(env, &db).await;
        let sweep = monitor(env, &db, at).await;
        retain?;
        push?;
        sweep?;
    }
    expiry
}
