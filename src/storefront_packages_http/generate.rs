//! Build a new public feed entirely from authoritative D1 rows.
use super::*;
use chrono::{DateTime, Duration, SecondsFormat};
use kepler_hotel::storefront::generate::{origin_city, Plan};
const HOTELS:&str="SELECT h.id,h.name,h.city,h.stars,h.rating,h.review_count,hp.nightly_price_usd AS cached_nightly_usd,hpo.nightly_price_usd AS override_nightly_usd,hp.provider,hp.method,hp.status,(SELECT json_group_array(id) FROM (SELECT i.id FROM hotel_images i WHERE i.hotel_id=h.id ORDER BY i.is_cover DESC,i.position,i.id LIMIT 8)) AS images FROM hotels h LEFT JOIN hotel_price_cache hp ON hp.hotel_id=h.id LEFT JOIN hotel_price_overrides hpo ON hpo.hotel_id=h.id WHERE h.status='published' AND (hpo.nightly_price_usd>0 OR (hp.nightly_price_usd>0 AND hp.status='fresh' AND julianday(hp.expires_at)>julianday(?1))) ORDER BY h.rating DESC,h.review_count DESC,h.id LIMIT 500";
const OFFERS:&str="SELECT * FROM curated_flight_offers WHERE published=1 AND outbound_date>=?1 AND currency='USD' AND per_traveler_fare>0 AND ((outbound_origin=?2 AND outbound_destination IN ('JED','MED')) OR (outbound_origin IN ('JED','MED') AND outbound_destination IN (?2,'TAS') AND inbound_origin IS NULL)) ORDER BY outbound_date,priority,per_traveler_fare,id LIMIT 500";
const ROOTS:&str="INSERT INTO storefront_package_snapshots(package_id,entry_mode,payload_json,generated_at,expires_at,parent_package_id) SELECT value->>'$.id',value->>'$.entryMode',value,?2,?3,NULL FROM json_each(?1,'$.items') WHERE 1 ON CONFLICT(package_id) DO UPDATE SET expires_at=max(storefront_package_snapshots.expires_at,excluded.expires_at) WHERE storefront_package_snapshots.parent_package_id IS NULL AND storefront_package_snapshots.payload_json=excluded.payload_json RETURNING package_id";
fn identifier(v: &Value) -> String {
    let h = kepler_identity::sha256_hex(&v.to_string());
    format!(
        "{:010}",
        u64::from_str_radix(&h[..16], 16).expect("sha256 hex") % 10_000_000_000
    )
}
pub(super) async fn build(
    env: &Env,
    db: &D1Database,
    kind: &str,
    origin: &str,
    now: i64,
    stamp: &str,
) -> Result<Option<(Vec<Value>, String)>> {
    if origin_city(origin).is_none() {
        return Ok(None);
    }
    let source = env.d1("HOTELS_DB")?;
    let Some(utc) = DateTime::from_timestamp_millis(now) else {
        return Ok(None);
    };
    let local = utc + Duration::hours(5);
    let first = (local + Duration::days(3)).date_naive().to_string();
    let Some(midnight) = (local + Duration::days(1))
        .date_naive()
        .and_hms_opt(0, 0, 0)
    else {
        return Ok(None);
    };
    let expires =
        (midnight.and_utc() - Duration::hours(5)).to_rfc3339_opts(SecondsFormat::Millis, true);
    let rows = source
        .prepare(OFFERS)
        .bind(&[s(&first), s(origin)])?
        .all()
        .await?
        .results::<Value>()?;
    let options = rows
        .iter()
        .filter_map(|row| {
            let mut option = kepler_flight::public_recommendation(row, now)?;
            for prefix in ["outbound", "inbound"] {
                let leg = &option[prefix];
                if leg.is_null() && row[format!("{prefix}_origin")].is_null() {
                    continue;
                }
                if leg["origin"] != row[format!("{prefix}_origin")]
                    || leg["destination"] != row[format!("{prefix}_destination")]
                    || text(leg, "departure_at").get(..10) != row[format!("{prefix}_date")].as_str()
                {
                    return None;
                }
            }
            option["fare"] = row["per_traveler_fare"].clone();
            Some(option)
        })
        .collect::<Vec<_>>();
    if options.is_empty() {
        return Ok(None);
    }
    let hotels = source
        .prepare(HOTELS)
        .bind(&[s(stamp)])?
        .all()
        .await?
        .results::<Value>()?;
    let base_url = format!("https://{}", env.var("KEPLER_CLIENT_HOST")?);
    let plan = Plan {
        flights: &options,
        hotels: &hotels,
        origin,
        hotel_first: kind == "hotel-first",
        base_url: &base_url,
        now,
        quote: |i| kepler_pricing::calculate(i, true, "").ok(),
        identifier,
    };
    let items = plan.build();
    if items.is_empty() {
        return Ok(None);
    }
    let mut seen = std::collections::BTreeSet::new();
    if items.iter().any(|v| !seen.insert(text(v, "id"))) {
        return Err(worker::Error::RustError(
            "Duplicate public identifier".into(),
        ));
    }
    let page = json!({"items":items,"expectedItemCount":items.len()}).to_string();
    if page.len() > 1_950_000 {
        return Err(worker::Error::RustError("Storefront cache capacity".into()));
    }
    let rows = db
        .prepare(ROOTS)
        .bind(&[s(&page), s(stamp), s(&expires)])?
        .all()
        .await?
        .results::<Value>()?;
    if rows.len() != items.len() {
        return Err(worker::Error::RustError(
            "Conflicting public identifier".into(),
        ));
    }
    let key = format!("ios:rust:v1:{kind}:{origin}");
    db.prepare(SAVE_PAGE)
        .bind(&[s(&key), s(&page), s(stamp), s(&expires)])?
        .run()
        .await?;
    Ok(Some((items, expires)))
}
