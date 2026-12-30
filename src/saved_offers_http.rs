//! Private, device-owned package snapshots. A saved selection never reserves
//! inventory. A later booking needs a fresh quote and a separate booking proof.
use crate::{
    booking_identity,
    client_booking_http::{enabled, fail, field, read_body, s},
    quote_gateway_http as quote,
};
use kepler_identity::{random_hex_32, sha256_hex};
use kepler_package::guest;
use kepler_pricing::{booking_quote, seal};
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{D1Database, Env, Error, Request, Response, Result};

// The baseline includes business_offers. These auxiliary tables are created
// only in the local iOS fixture DB on the first save. Room decisions remain
// the responsibility of staff, as in quote_gateway_http::VERIFY_APPROVAL.
const VERSIONS:&str="CREATE TABLE IF NOT EXISTS client_saved_package_versions(package_id TEXT NOT NULL, revision INTEGER NOT NULL, snapshot_json TEXT NOT NULL, PRIMARY KEY(package_id,revision),FOREIGN KEY(package_id) REFERENCES business_offers(id) ON DELETE CASCADE)";
const ROOMS:&str="CREATE TABLE IF NOT EXISTS client_package_room_requests(package_id TEXT NOT NULL, revision INTEGER NOT NULL, adults INTEGER NOT NULL, rooms INTEGER NOT NULL, state TEXT NOT NULL DEFAULT 'pending' CHECK(state IN ('pending','approved','rejected')), note TEXT NOT NULL DEFAULT '', PRIMARY KEY(package_id,revision), FOREIGN KEY(package_id,revision) REFERENCES client_saved_package_versions(package_id,revision) ON DELETE CASCADE)";
const MESSAGES:&str="CREATE TABLE IF NOT EXISTS ios_saved_package_messages(id INTEGER PRIMARY KEY AUTOINCREMENT, package_id TEXT NOT NULL, revision INTEGER NOT NULL, sender TEXT NOT NULL CHECK(sender IN ('client','staff')), body TEXT NOT NULL, request_id TEXT NOT NULL, requested_rooms INTEGER, created_at TEXT NOT NULL, UNIQUE(package_id,request_id), FOREIGN KEY(package_id,revision) REFERENCES client_saved_package_versions(package_id,revision) ON DELETE CASCADE)";
const READ:&str="SELECT id,revision,state,expires_at,snapshot_json,booking_id,last_edit_hash FROM business_offers WHERE request_hash=?1 AND source='client' AND id=?2";
const CREATE: &str = r#"INSERT INTO business_offers(id,request_hash,snapshot_json,total_cents,travelers,lang,updated_at,expires_at,last_edit_hash,token,token_hash,staff_login,source,cost_json,draft_json,created_at)
 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,'','client','{}','{}',?7) ON CONFLICT(request_hash) DO NOTHING"#;
const UPDATE: &str = r#"UPDATE business_offers SET snapshot_json=?3,total_cents=?4,travelers=?5,lang=?6,updated_at=?7,expires_at=?8,last_edit_hash=?9,revision=revision+1
 WHERE id=?1 AND request_hash=?2 AND source='client' AND state='active' AND booking_id IS NULL AND revision=?10 AND expires_at>?7"#;
const VERSION: &str = r#"INSERT INTO client_saved_package_versions(package_id,revision,snapshot_json)
 SELECT id,revision,snapshot_json FROM business_offers WHERE source='client' AND request_hash=?1 AND last_edit_hash=?2 AND revision=?3 AND state='active'
 ON CONFLICT(package_id,revision) DO NOTHING"#;
const REPLAY:&str="SELECT id,revision,state,expires_at,snapshot_json FROM business_offers WHERE request_hash=?1 AND last_edit_hash=?2 AND revision=?3 AND source='client' AND state='active'";
const SEND: &str = r#"INSERT INTO ios_saved_package_messages(package_id,revision,sender,body,request_id,requested_rooms,created_at)
 SELECT id,revision,'client',?4,?5,?6,?7 FROM business_offers
 WHERE id=?1 AND source='client' AND request_hash=?2 AND revision=?3 AND state='active' AND expires_at>?7
 AND (?6 IS NULL OR NOT EXISTS(SELECT 1 FROM client_package_room_requests WHERE package_id=?1 AND revision=?3))
 ON CONFLICT(package_id,request_id) DO NOTHING"#;
const CONFIRM:&str="SELECT id FROM ios_saved_package_messages WHERE package_id=?1 AND revision=?2 AND sender='client' AND body=?3 AND request_id=?4 AND requested_rooms IS ?5";
const ASK: &str = r#"INSERT INTO client_package_room_requests(package_id,revision,adults,rooms)
 SELECT package_id,revision,?3,requested_rooms FROM ios_saved_package_messages
 WHERE package_id=?1 AND request_id=?2 AND requested_rooms IS NOT NULL AND sender='client' AND revision=?4
 ON CONFLICT(package_id,revision) DO NOTHING"#;
const LIST:&str="SELECT * FROM (SELECT id,revision,sender,body,created_at AS createdAt FROM ios_saved_package_messages WHERE package_id=?1 ORDER BY id DESC LIMIT 200) ORDER BY id";
const REQUEST:&str="SELECT revision,adults,rooms,state,note FROM client_package_room_requests WHERE package_id=?1 AND revision=?2";
const LINK: &str = r#"UPDATE business_offers SET booking_id=?4,converted_at=?5,state='converted',updated_at=?5
 WHERE id=?1 AND source='client' AND request_hash=?2 AND revision=?3 AND state='active' AND booking_id IS NULL AND expires_at>?5
 AND EXISTS(SELECT 1 FROM bookings WHERE id=?4 AND status<>'CANCELLED')
 AND NOT EXISTS(SELECT 1 FROM business_offers WHERE booking_id=?4) RETURNING id"#;

fn n(v: i64) -> JsValue {
    JsValue::from_f64(v as f64)
}
fn parse(path: &str) -> Option<(&str, &str)> {
    if path == "/api/offers/saved" {
        return Some(("", "create"));
    }
    let tail = path.strip_prefix("/api/offers/saved/")?;
    let (id, op) = tail.split_once('/').unwrap_or((tail, "snapshot"));
    let key = id.strip_prefix("PKG-")?;
    if !guest::uuid(key) || key != key.to_ascii_uppercase() {
        return None;
    }
    if tail != id && !matches!(op, "thread" | "booking") {
        return None;
    }
    Some((id, op))
}
pub fn is_path(path: &str) -> bool {
    parse(path).is_some()
}
async fn one(db: &D1Database, sql: &str, args: &[JsValue]) -> Result<Option<Value>> {
    db.prepare(sql).bind(args)?.first::<Value>(None).await
}
fn receipt(v: &Value, snap: &Value) -> Result<Response> {
    let mut package = json!({});
    for k in [
        "totalUsd",
        "perPilgrimUsd",
        "input",
        "hotelNames",
        "flight",
        "includedServices",
        "tripSummary",
    ] {
        package[k] = snap[k].clone();
    }
    Response::from_json(
        &json!({"packageID":v["id"],"revision":v["revision"],"status":v["state"],"expiresAt":v["expires_at"],"package":package}),
    )
}
fn entropy() -> Error {
    Error::RustError("entropy unavailable".into())
}

pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    if !enabled(&req, env) {
        return fail(503, "PREVIEW_DISABLED");
    }
    let path = req.path();
    let Some((id, op)) = parse(&path) else {
        return fail(404, "NOT_FOUND");
    };
    let method = req.method().to_string();
    if !matches!(
        (op, method.as_str()),
        ("create" | "booking", "POST") | ("thread", "GET" | "POST") | ("snapshot", "GET" | "PATCH")
    ) {
        return fail(405, "METHOD_NOT_ALLOWED");
    }
    let token = req.headers().get("x-package-owner")?.unwrap_or_default();
    if !guest::proof(&token) {
        return fail(403, "PACKAGE_OWNER_REQUIRED");
    }
    let hash = sha256_hex(&format!("client-saved-package:v1:{token}"));
    let db = env.d1("BOOKINGS_DB")?;
    let (now, stamp) = quote::clock()?;
    let input = if method == "GET" {
        Value::Null
    } else {
        match read_body(
            &mut req,
            if op == "create" || op == "snapshot" {
                512 * 1024
            } else {
                16384
            },
        )
        .await?
        {
            Ok(v) => v,
            Err(e) => return Ok(e),
        }
    };
    let previous = if op == "create" {
        None
    } else {
        let Some(v) = one(&db, READ, &[s(&hash), s(id)]).await? else {
            return fail(404, "PACKAGE_NOT_FOUND");
        };
        if v["state"] != "converted"
            && (v["state"] != "active" || field(&v, "expires_at") <= stamp.as_str())
        {
            return fail(410, "PACKAGE_EXPIRED");
        }
        Some(v)
    };
    let rev = previous
        .as_ref()
        .and_then(|v| v["revision"].as_i64())
        .unwrap_or(0);
    let supplied = input["revision"].as_i64().unwrap_or(0);
    if op == "create" || method == "PATCH" {
        if (op == "create" && !input["revision"].is_null())
            || (method == "PATCH" && (supplied <= 0 || supplied > rev || supplied < rev - 1))
            || supplied == i64::MAX
        {
            return fail(409, "PACKAGE_REVISION_CONFLICT");
        }
        let key = match quote::key(env, true) {
            Ok(v) => v,
            Err(e) => return fail(503, e),
        };
        let snap = match seal::unseal(field(&input, "quoteProof"), &key, now) {
            Ok(v) => v,
            Err(e) => return fail(409, e),
        };
        let b = &input["booking"];
        let t = &snap["context"]["travelers"];
        let approved = if snap["roomApproval"].is_object() {
            quote::verify_approval(
                env,
                &snap["roomApproval"],
                t,
                snap["nuiteeRooms"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
            )
            .await?
        } else {
            false
        };
        let checked = match booking_quote::verify_saved(b, &snap, approved) {
            Ok(v) => v,
            Err(e) => return fail(409, e),
        };
        let verified = &checked["verified"];
        let Some(cents) = guest::cents(&verified["totalUsd"]) else {
            return fail(409, "INVALID_PRICE");
        };
        let contract = &snap["bookingContract"];
        let legs = &contract["legs"];
        let indata = &b["input"];
        let plan = &contract["stayPlan"];
        let text = |v: &Value| {
            v.as_str()
                .is_some_and(|t| t.len() <= 512 && !t.chars().any(char::is_control))
        };
        if !text(&indata["from"])
            || !text(&b["flight"])
            || !text(&b["hotelNames"]["makkah"])
            || !text(&b["hotelNames"]["madinah"])
            || !b["includedServices"]
                .as_array()
                .is_some_and(|v| v.len() <= 100 && v.iter().all(text))
            || !plan.is_object()
            || indata["originCode"] != legs[0]["origin"]
            || indata["arrivalAirportCode"] != legs[0]["destination"]
            || indata["startDate"] != legs[0]["departureDate"]
            || (!legs[1].is_null() && indata["endDate"] != legs[1]["departureDate"])
            || !text(&indata["endDate"])
            || !text(&b["selection"]["flightId"])
        {
            return fail(409, "PACKAGE_SELECTION_MISMATCH");
        }
        let travelers = ["adults", "children", "infants"]
            .iter()
            .map(|k| t[*k].as_i64().unwrap_or(0))
            .sum::<i64>();
        let lang = field(&input, "lang");
        if !(1..=100).contains(&travelers)
            || lang.len() > 16
            || !lang.bytes().all(|v| v.is_ascii_alphabetic() || v == b'-')
        {
            return fail(400, "INVALID_PACKAGE");
        }
        // A saved draft lives until departure. Quote expiry remains independently
        // enforced by the seal whenever a new booking is requested.
        let Some(expiry) = chrono::DateTime::parse_from_rfc3339(field(
            &contract["schedule"]["outbound"],
            "departureAt",
        ))
        .ok()
        .map(|v| {
            v.with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        }) else {
            return fail(409, "DEPARTURE_UNAVAILABLE");
        };
        if expiry <= stamp {
            return fail(410, "PACKAGE_EXPIRED");
        }
        let pricing = &snap["selectedPricingInputs"];
        let mut snapshot = json!({
            "totalUsd":verified["totalUsd"],"perPilgrimUsd":verified["perPilgrimUsd"],"tripSummary":verified["tripSummary"],
            "input":{"startDate":legs[0]["departureDate"],"endDate":indata["endDate"],"from":indata["from"],
                "originCode":legs[0]["origin"],"arrivalAirportCode":legs[0]["destination"],"includeMadinah":snap["context"]["includeMadinah"],"travelers":t},
            "selection":{"flightId":b["selection"]["flightId"],"makkahHotelId":pricing["makkahHotel"]["hotelId"],"madinahHotelId":pricing["madinahHotel"]["hotelId"]},
            "hotelNames":{"makkah":b["hotelNames"]["makkah"],"madinah":b["hotelNames"]["madinah"]},
            "flight":b["flight"],"includedServices":b["includedServices"],"stay":plan
        });
        snapshot.sort_all_objects();
        let packed = snapshot.to_string();
        let digest = sha256_hex(&json!([supplied, lang, packed]).to_string());
        let mut statements = Vec::new();
        if op == "create" {
            for sql in [VERSIONS, ROOMS, MESSAGES] {
                statements.push(db.prepare(sql));
            }
            let opaque = random_hex_32().ok_or_else(entropy)?;
            let unique = kepler_identity::contact::challenge_id(false).ok_or_else(entropy)?;
            let new_id = format!(
                "PKG-{}",
                unique.trim_start_matches("challenge-").to_ascii_uppercase()
            );
            statements.push(db.prepare(CREATE).bind(&[
                s(&new_id),
                s(&hash),
                s(&packed),
                n(cents),
                n(travelers),
                s(lang),
                s(&stamp),
                s(&expiry),
                s(&digest),
                s(&opaque),
                s(&sha256_hex(&opaque)),
            ])?);
        } else {
            statements.push(db.prepare(UPDATE).bind(&[
                s(id),
                s(&hash),
                s(&packed),
                n(cents),
                n(travelers),
                s(lang),
                s(&stamp),
                s(&expiry),
                s(&digest),
                n(supplied),
            ])?);
        }
        statements.push(
            db.prepare(VERSION)
                .bind(&[s(&hash), s(&digest), n(supplied + 1)])?,
        );
        db.batch(statements).await?;
        let Some(v) = one(&db, REPLAY, &[s(&hash), s(&digest), n(supplied + 1)]).await? else {
            return fail(409, "PACKAGE_REVISION_CONFLICT");
        };
        return receipt(&v, &snapshot);
    }
    let Some(v) = previous else {
        return fail(404, "PACKAGE_NOT_FOUND");
    };
    let Ok(snapshot) = serde_json::from_str::<Value>(field(&v, "snapshot_json")) else {
        return fail(409, "PACKAGE_SNAPSHOT_INVALID");
    };
    if op == "snapshot" {
        return receipt(&v, &snapshot);
    }
    if method == "POST" && supplied != rev {
        return fail(409, "PACKAGE_REVISION_CONFLICT");
    }
    if op == "booking" {
        let bid = field(&input, "bookingID");
        let booking_token = req.headers().get("x-booking-token")?.unwrap_or_default();
        let Some(auth) = booking_identity::authorize_booking(&db, bid, &booking_token).await?
        else {
            return fail(403, "BOOKING_PROOF_INVALID");
        };
        if one(
            &env.d1("HOTELS_DB")?,
            booking_identity::TOMBSTONE,
            &[s(bid)],
        )
        .await?
        .is_some()
            || auth.data["status"] == "CANCELLED"
        {
            return fail(409, "BOOKING_UNAVAILABLE");
        }
        if v["booking_id"] == bid && v["state"] == "converted" {
            return Response::from_json(&json!({"ok":true}));
        }
        let b = &auth.data;
        if [
            "startDate",
            "endDate",
            "originCode",
            "arrivalAirportCode",
            "includeMadinah",
            "travelers",
        ]
        .iter()
        .any(|k| b["input"][*k] != snapshot["input"][*k])
            || ["flightId", "makkahHotelId", "madinahHotelId"]
                .iter()
                .any(|k| b["selection"][*k] != snapshot["selection"][*k])
        {
            return fail(409, "BOOKING_SELECTION_MISMATCH");
        }
        if one(&db, LINK, &[s(id), s(&hash), n(rev), s(bid), s(&stamp)])
            .await?
            .is_none()
        {
            return fail(409, "PACKAGE_LINK_CONFLICT");
        }
        return Response::from_json(&json!({"ok":true}));
    }
    if method == "POST" {
        if v["state"] != "active" {
            return fail(409, "PACKAGE_LOCKED");
        }
        let request_id = field(&input, "requestID");
        let msg = field(&input, "body").trim();
        if !guest::uuid(request_id)
            || msg.is_empty()
            || msg.chars().count() > 2000
            || msg.contains('\0')
        {
            return fail(400, "INVALID_MESSAGE");
        }
        let adults = snapshot["input"]["travelers"]["adults"]
            .as_i64()
            .unwrap_or(0);
        let rooms = if input["requestRooms"].is_null() {
            JsValue::NULL
        } else {
            let Some(count) = input["requestRooms"]
                .as_i64()
                .filter(|v| *v > 0 && *v <= adults && adults > v.saturating_mul(5))
            else {
                return fail(400, "INVALID_ROOM_REQUEST");
            };
            n(count)
        };
        db.batch(vec![
            db.prepare(SEND).bind(&[
                s(id),
                s(&hash),
                n(rev),
                s(msg),
                s(request_id),
                rooms.clone(),
                s(&stamp),
            ])?,
            db.prepare(ASK)
                .bind(&[s(id), s(request_id), n(adults), n(rev)])?,
        ])
        .await?;
        if one(&db, CONFIRM, &[s(id), n(rev), s(msg), s(request_id), rooms])
            .await?
            .is_none()
        {
            return fail(409, "MESSAGE_CONFLICT");
        }
    }
    let list = db
        .prepare(LIST)
        .bind(&[s(id)])?
        .all()
        .await?
        .results::<Value>()?;
    let room = one(&db, REQUEST, &[s(id), n(rev)]).await?;
    Response::from_json(&json!({"packageID":id,"revision":rev,"messages":list,"roomRequest":room}))
}
