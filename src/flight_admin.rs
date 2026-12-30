//! Authenticated Package Engine flight curation. The package-admin router
//! verifies staff sessions before entering this module.
use crate::client_booking_http::{fail, field, read_body, s};
use crate::flight_search_http::{fetch_endpoint, upstream_error, usage, FareEndpoint};
use kepler_flight::ignav::curation as rules;
use serde_json::{json, Value};
use worker::{D1Database as Db, Delay, Env, Request, Response, Result};

const LIST:&str="SELECT * FROM curated_flight_offers WHERE outbound_date>=?1 ORDER BY published DESC, priority, outbound_date, per_traveler_fare LIMIT 300";
const REMOVE: &str = "DELETE FROM curated_flight_offers WHERE id=?1";
const LEGACY:&str="SELECT id,itinerary_json,offer_type,journey_role,fingerprint,updated_at FROM curated_flight_offers WHERE outbound_date=?1 AND coalesce(inbound_date,'')=coalesce(?2,'') LIMIT 1000";
const REPAIR:&str="UPDATE curated_flight_offers SET offer_type=?1,journey_role=?2,fingerprint=?3 WHERE id=?4 AND updated_at=?5 AND itinerary_json=?6";
// Resolve the existing physical product inside the INSERT to close the
// read/insert race when two staff members publish the same route concurrently.
const SAVE:&str="INSERT INTO curated_flight_offers (
 id,source_candidate_id,source_provider,outbound_origin,outbound_destination,inbound_origin,inbound_destination,outbound_date,inbound_date,cabin_class,
 airline_codes_json,airline_names_json,flight_numbers_json,itinerary_json,total_fare,per_traveler_fare,currency,traveler_count,observed_at,
 published,priority,created_by,created_at,updated_at,offer_type,journey_role,fingerprint)
 VALUES(coalesce((SELECT id FROM curated_flight_offers WHERE fingerprint=?1 OR
 (source_candidate_id=?2 AND outbound_date=?3 AND coalesce(inbound_date,'')=coalesce(?4,''))
 ORDER BY CASE WHEN fingerprint=?1 THEN 0 ELSE 1 END,created_at,id LIMIT 1),?5),
 ?2,?6->>'$.itinerary.source',?6->>'$.itinerary.legs[0].origin',?6->>'$.itinerary.legs[0].destination',
 ?6->>'$.itinerary.legs[1].origin',?6->>'$.itinerary.legs[1].destination',?3,?4,?6->>'$.itinerary.cabin_class',
 ?6->'$.airlineCodes',?6->'$.airlineNames',?6->'$.flightNumbers',?6->'$.itinerary',?6->>'$.itinerary.price.amount',
 (1.0*(?6->>'$.itinerary.price.amount'))/(?6->>'$.travelerCount'),?6->>'$.itinerary.price.currency',?6->>'$.travelerCount',?6->>'$.itinerary.observed_at',
 ?6->>'$.published',?6->>'$.priority',?7,?8,?8,?6->>'$.itinerary.offer_type',?6->>'$.itinerary.journey_role',?1)
 ON CONFLICT(id) DO UPDATE SET source_candidate_id=excluded.source_candidate_id,source_provider=excluded.source_provider,
 outbound_origin=excluded.outbound_origin,outbound_destination=excluded.outbound_destination,inbound_origin=excluded.inbound_origin,inbound_destination=excluded.inbound_destination,
 outbound_date=excluded.outbound_date,inbound_date=excluded.inbound_date,cabin_class=excluded.cabin_class,airline_codes_json=excluded.airline_codes_json,
 airline_names_json=excluded.airline_names_json,flight_numbers_json=excluded.flight_numbers_json,itinerary_json=excluded.itinerary_json,total_fare=excluded.total_fare,
 per_traveler_fare=excluded.per_traveler_fare,currency=excluded.currency,traveler_count=excluded.traveler_count,observed_at=excluded.observed_at,published=excluded.published,
 priority=excluded.priority,created_by=excluded.created_by,updated_at=excluded.updated_at,offer_type=excluded.offer_type,journey_role=excluded.journey_role,fingerprint=excluded.fingerprint RETURNING *";
fn view(row: &Value) -> Value {
    let values = |k| serde_json::from_str::<Vec<String>>(field(row, k)).unwrap_or_default();
    let itinerary: Value = serde_json::from_str(field(row, "itinerary_json")).unwrap_or_default();
    let mut result = json!({"id":row["id"],"itinerary":itinerary,"published":row["published"]==1,"airlineCodes":values("airline_codes_json"),"airlineNames":values("airline_names_json"),"flightNumbers":values("flight_numbers_json")});
    for (key, col) in [
        ("sourceCandidateID", "source_candidate_id"),
        ("sourceProvider", "source_provider"),
        ("outboundOrigin", "outbound_origin"),
        ("outboundDestination", "outbound_destination"),
        ("inboundOrigin", "inbound_origin"),
        ("inboundDestination", "inbound_destination"),
        ("outboundDate", "outbound_date"),
        ("inboundDate", "inbound_date"),
        ("cabinClass", "cabin_class"),
        ("totalFare", "total_fare"),
        ("perTravelerFare", "per_traveler_fare"),
        ("currency", "currency"),
        ("travelerCount", "traveler_count"),
        ("observedAt", "observed_at"),
        ("priority", "priority"),
        ("createdBy", "created_by"),
        ("createdAt", "created_at"),
        ("updatedAt", "updated_at"),
        ("offerType", "offer_type"),
        ("journeyRole", "journey_role"),
        ("fingerprint", "fingerprint"),
    ] {
        result[key] = row[col].clone()
    }
    if let Some(normalized) = rules::normalize(&result["itinerary"]) {
        result["offerType"] = normalized["offer_type"].clone();
        result["journeyRole"] = normalized["journey_role"].clone();
        result["fingerprint"] = json!(rules::fingerprint(&normalized));
    }
    result
}
async fn save(db: &Db, payload: &Value, actor: &str, stamp: &str) -> Result<Response> {
    let record = match rules::record(payload) {
        Ok(v) => v,
        Err(code) => return fail(400, code),
    };
    let out = field(&record, "outboundDate");
    let back = field(&record, "inboundDate");
    let fingerprint = field(&record, "fingerprint");
    let existing = db
        .prepare(LEGACY)
        .bind(&[s(out), s(back)])?
        .all()
        .await?
        .results::<Value>()?;
    for row in existing {
        if row["fingerprint"] == fingerprint {
            break;
        }
        let Ok(raw) = serde_json::from_str::<Value>(field(&row, "itinerary_json")) else {
            continue;
        };
        let Some(v) = rules::normalize(&raw) else {
            continue;
        };
        if rules::fingerprint(&v) == fingerprint {
            db.prepare(REPAIR)
                .bind(&[
                    s(field(&v, "offer_type")),
                    s(field(&v, "journey_role")),
                    s(fingerprint),
                    s(field(&row, "id")),
                    s(field(&row, "updated_at")),
                    s(field(&row, "itinerary_json")),
                ])?
                .run()
                .await?;
            break;
        }
    }
    let Some(uuid) = crate::active_sale_crypto::uuid() else {
        return fail(503, "ENTROPY_UNAVAILABLE");
    };
    let id = format!("curated-{uuid}");
    let user = actor.trim().chars().take(180).collect::<String>();
    let args = [
        s(fingerprint),
        s(field(&record["itinerary"], "id")),
        s(out),
        record["inboundDate"]
            .as_str()
            .map_or(wasm_bindgen::JsValue::NULL, s),
        s(&id),
        s(&record.to_string()),
        s(&user),
        s(stamp),
    ];
    let Some(row) = db.prepare(SAVE).bind(&args)?.first::<Value>(None).await? else {
        return fail(503, "CURATED_FLIGHT_SAVE_FAILED");
    };
    Response::from_json(&json!({"ok":true,"offer":view(&row)}))
}
struct Choices {
    offers: Vec<Value>,
    raw: usize,
    broad: bool,
}
impl Choices {
    fn requests(&self) -> usize {
        1 + usize::from(self.broad)
    }
}
struct Search<'a> {
    key: &'a str,
    db: &'a Db,
    body: &'a Value,
    observed: &'a str,
    now: i64,
}
impl Search<'_> {
    async fn fetch(&self, index: Option<usize>, broad: bool) -> std::result::Result<Choices, u16> {
        let body = rules::provider_body(self.body, index, broad).to_string();
        for attempt in 0..3 {
            let endpoint = if index.is_none() {
                FareEndpoint::RoundTrip
            } else {
                FareEndpoint::OneWay
            };
            let status = match fetch_endpoint(self.key, &body, endpoint).await {
                Ok((code, data)) if (200..300).contains(&code) => {
                    let _ = usage(self.db, self.observed).await;
                    if !data.is_object()
                        || (!data["itineraries"].is_null() && !data["itineraries"].is_array())
                    {
                        return Err(0);
                    }
                    let raw = data["itineraries"].as_array().map_or(0, Vec::len);
                    let offers =
                        rules::candidates(self.body, &data, index, self.observed, self.now);
                    return Ok(Choices { offers, raw, broad });
                }
                Ok((code, _)) | Err(code) => code,
            };
            if !matches!(status, 0 | 424 | 503) || attempt == 2 {
                return Err(status);
            }
            Delay::from(std::time::Duration::from_millis(350 * (attempt + 1))).await;
        }
        Err(0)
    }
    async fn candidates(&self, index: Option<usize>) -> std::result::Result<Choices, u16> {
        let first = self.fetch(index, false).await?;
        if first.offers.is_empty() && self.body["airlines_include"].is_array() {
            self.fetch(index, true).await
        } else {
            Ok(first)
        }
    }
    async fn run(&self) -> std::result::Result<Value, u16> {
        let b = self.body;
        let mut outbound = self.candidates(Some(0)).await?;
        let mut diagnostics = json!({"mode":b["curation_mode"],"provider_requests":outbound.requests(),"raw_itineraries_by_leg":[outbound.raw],"usable_itineraries_by_leg":[outbound.offers.len()],"broad_airline_fallback_by_leg":[outbound.broad],"dedicated_round_trip_count":0,"paired_one_way_count":0});
        let offers = if b["curation_mode"] == "round_trip" {
            let back = self.candidates(Some(1)).await?;
            let paired = rules::pair(&outbound.offers, &back.offers, self.observed);
            let reverse = rules::reverse(b);
            let mut round = if reverse {
                self.candidates(None).await?
            } else {
                Choices {
                    offers: vec![],
                    raw: 0,
                    broad: false,
                }
            };
            let count =
                outbound.requests() + back.requests() + if reverse { round.requests() } else { 0 };
            diagnostics = json!({"mode":if reverse{"round_trip_compare"}else{"open_jaw_one_way_pairing"},"provider_requests":count,"raw_itineraries_by_leg":[outbound.raw,back.raw],"usable_itineraries_by_leg":[outbound.offers.len(),back.offers.len()],"broad_airline_fallback_by_leg":[outbound.broad,back.broad],"dedicated_round_trip_count":round.offers.len(),"paired_one_way_count":paired.len(),"round_trip_available":reverse,"dedicated_round_trip_raw":round.raw,"round_trip_broad_airline_fallback":round.broad});
            round.offers.extend(paired);
            rules::sort(&mut round.offers);
            round.offers.truncate(50);
            round.offers
        } else {
            outbound.offers.truncate(40);
            outbound.offers
        };
        let nonstop = b["legs"]
            .as_array()
            .is_some_and(|legs| legs.iter().all(|v| v["max_stops"] == 0));
        Ok(
            json!({"ok":true,"source":"ignav","observed_at":self.observed,"legs":b["legs"],"itineraries":offers,"filters":{"nonstop":nonstop,"airlines_include":b["airlines_include"].as_array().cloned().unwrap_or_default(),"allow_self_transfer":b["allow_self_transfer"]},"diagnostics":diagnostics}),
        )
    }
}
pub async fn dispatch(mut req: Request, env: &Env, actor: &str) -> Result<Response> {
    if actor.trim().is_empty() {
        return fail(401, "UNAUTHORIZED");
    }
    let Ok(db) = env.d1("HOTELS_DB") else {
        return fail(503, "HOTELS_DB_NOT_CONFIGURED");
    };
    let (utc, stamp) = crate::quote_gateway_http::clock()?;
    let path = req.path();
    let op = path
        .strip_prefix("/api/admin/package/flights/")
        .unwrap_or("");
    match (op, req.method()) {
        ("curated", worker::Method::Get) => {
            let rows = db
                .prepare(LIST)
                .bind(&[s(&stamp[..10])])?
                .all()
                .await?
                .results::<Value>()?;
            Response::from_json(
                &json!({"ok":true,"offers":rows.iter().map(view).collect::<Vec<_>>()}),
            )
        }
        ("curated", worker::Method::Post) => {
            let body = match read_body(&mut req, 256 * 1024).await? {
                Ok(v) => v,
                Err(r) => return Ok(r),
            };
            save(&db, &body, actor, &stamp).await
        }
        ("curation-search", worker::Method::Post) => {
            let Some(key) = env
                .secret("IGNAV_API_KEY")
                .ok()
                .map(|v| v.to_string().trim().to_owned())
                .filter(|s| !s.is_empty())
            else {
                return fail(503, "FLIGHT_PROVIDER_NOT_CONFIGURED");
            };
            let raw = match read_body(&mut req, 16_384).await? {
                Ok(v) => v,
                Err(r) => return Ok(r),
            };
            let now = utc.timestamp_millis();
            let body = match rules::request(&raw, now) {
                Ok(v) => v,
                Err(code) => return fail(400, code),
            };
            let search = Search {
                key: &key,
                db: &db,
                body: &body,
                observed: &stamp,
                now,
            };
            match search.run().await {
                Ok(v) => Response::from_json(&v),
                Err(code) => upstream_error(code),
            }
        }
        ("curated" | "curation-search", _) => fail(405, "METHOD_NOT_ALLOWED"),
        _ => {
            let Some(id) = op
                .strip_prefix("curated/")
                .filter(|s| !s.is_empty() && !s.contains('/'))
            else {
                return fail(404, "NOT_FOUND");
            };
            if req.method() != worker::Method::Delete {
                return fail(405, "METHOD_NOT_ALLOWED");
            }
            let id = url::form_urlencoded::parse(
                format!("id={}", id.replace('+', "%2B").replace('&', "%26")).as_bytes(),
            )
            .next()
            .map(|(_, v)| v.trim().to_string())
            .unwrap_or_default();
            if id.is_empty()
                || id.len() > 180
                || id.contains('/')
                || id.chars().any(char::is_control)
            {
                return fail(400, "INVALID_CURATED_FLIGHT_ID");
            }
            db.prepare(REMOVE).bind(&[s(&id)])?.run().await?;
            Response::from_json(&json!({"ok":true,"deletedID":id}))
        }
    }
}
