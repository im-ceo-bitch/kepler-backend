//! Client checkout. Booking access is checked before private storage or ledger reads.
use crate::{booking_identity as booking, storage::Storage};
use kepler_identity::{bearer, sha256_hex};
use kepler_package::checkout::{self, settlement, Action};
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{D1Database, Env, Error, Request, Response, Result};

const PEOPLE: &str = "SELECT traveler_count,payload_json FROM bookings WHERE id=?1";
const TRAVELERS: &str = r#"SELECT position,traveler_type AS travelerType,relationship,
 first_name AS firstName,middle_name AS middleName,last_name AS lastName,gender,
 date_of_birth AS dateOfBirth,place_of_birth AS placeOfBirth,nationality,
 residence_country AS residenceCountry,passport_number AS passportNumber,
 passport_issue_date AS passportIssueDate,passport_expiry_date AS passportExpiryDate,
 passport_issuing_country AS passportIssuingCountry,phone,email,emergency_name AS emergencyName,
 emergency_phone AS emergencyPhone,emergency_relation AS emergencyRelation,
 COALESCE(passport_object_key,'')<>'' AS hasPassport,completed
 FROM booking_travelers WHERE booking_id=?1 ORDER BY position"#;
const SAVE: &str = r#"INSERT INTO booking_travelers(id,booking_id,position,traveler_type,
 relationship,first_name,middle_name,last_name,gender,date_of_birth,place_of_birth,nationality,
 residence_country,passport_number,passport_issue_date,passport_expiry_date,passport_issuing_country,
 phone,email,emergency_name,emergency_phone,emergency_relation)
 SELECT ?3,?1,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23
 WHERE EXISTS (SELECT 1 FROM pilgrim_trips WHERE booking_id=?1 AND pilgrim_id=?2
   AND status IN ('availability_check','payment_pending'))
 AND NOT EXISTS(SELECT 1 FROM booking_tombstones WHERE booking_id=?1)
 ON CONFLICT(booking_id,position) DO UPDATE SET
 relationship=excluded.relationship,first_name=excluded.first_name,middle_name=excluded.middle_name,
 last_name=excluded.last_name,gender=excluded.gender,date_of_birth=excluded.date_of_birth,
 place_of_birth=excluded.place_of_birth,nationality=excluded.nationality,residence_country=excluded.residence_country,
 passport_number=excluded.passport_number,passport_issue_date=excluded.passport_issue_date,
 passport_expiry_date=excluded.passport_expiry_date,passport_issuing_country=excluded.passport_issuing_country,
 phone=excluded.phone,email=excluded.email,emergency_name=excluded.emergency_name,
 emergency_phone=excluded.emergency_phone,emergency_relation=excluded.emergency_relation,
 completed=COALESCE(passport_object_key,'')<>'',updated_at=excluded.updated_at
 RETURNING completed"#;
const OLD_PHOTO:&str="SELECT passport_object_key,updated_at FROM booking_travelers WHERE booking_id=?1 AND position=?2";
const PHOTO: &str = r#"UPDATE booking_travelers SET passport_object_key=?4,passport_content_type=?5,completed=1,
 updated_at=?6 WHERE booking_id=?1 AND position=?3 AND updated_at=?7 AND passport_object_key IS ?8
 AND first_name<>'' AND last_name<>'' AND passport_number<>'' AND passport_expiry_date>substr(?6,1,10)
 AND EXISTS(SELECT 1 FROM pilgrim_trips WHERE booking_id=?1 AND pilgrim_id=?2 AND status IN ('availability_check','payment_pending'))
 AND NOT EXISTS(SELECT 1 FROM booking_tombstones WHERE booking_id=?1) RETURNING id"#;
const PAYMENT:&str="SELECT visa_card_number,visa_holder,payme_qr_object_key,humo_card_number,humo_holder,instructions,updated_at FROM booking_payment_instructions WHERE booking_id=?1";
const RECEIPTS: &str = r#"SELECT r.id,r.payment_method AS paymentMethod,r.note,r.review_status AS reviewStatus,
 r.created_at AS createdAt,r.content_type AS contentType,v.reason AS reviewReason,
 CASE WHEN r.review_status='approved' AND v.decision='approved' THEN v.amount_cents/100.0 END AS amountUsd
 FROM booking_payment_receipts r LEFT JOIN booking_receipt_reviews_v3 v
 ON v.receipt_id=r.id AND v.booking_id=r.booking_id WHERE r.booking_id=?1 ORDER BY r.created_at DESC,r.id"#;
const SUBMIT: &str = r#"INSERT INTO booking_payment_receipts(id,booking_id,payment_method,object_key,content_type,byte_size,created_at)
 SELECT ?3,?1,?4,?5,?6,?7,?8 FROM pilgrim_trips t JOIN booking_payment_instructions p ON p.booking_id=t.booking_id
 WHERE t.booking_id=?1 AND t.pilgrim_id=?2 AND t.status='payment_pending'
 AND p.updated_at=?9 AND t.payment_received_at IS NULL AND t.payment_status NOT IN ('paid','receipt_submitted')
 AND (t.price_lock_expires_at IS NULL OR julianday(t.price_lock_expires_at)>julianday(?8))
 AND NOT EXISTS(SELECT 1 FROM booking_payment_receipts WHERE booking_id=?1 AND review_status='submitted')
 AND NOT EXISTS(SELECT 1 FROM booking_tombstones WHERE booking_id=?1)
 AND NOT EXISTS(SELECT 1 FROM booking_cancel_request_v3 WHERE booking_id=?1)

 AND CASE ?4 WHEN 'visa' THEN p.visa_card_number WHEN 'humo' THEN p.humo_card_number
 WHEN 'payme' THEN p.payme_qr_object_key ELSE '' END<>'' RETURNING id"#;
const DOCUMENTS: &str = r#"SELECT d.id,d.document_kind AS documentKind,d.title,d.content_type AS contentType,
 d.created_at AS createdAt,d.booking_reference AS bookingReference,p.slots_json AS slots,
 COALESCE(p.publication_status,'published') AS publicationStatus
 FROM booking_travel_documents d LEFT JOIN booking_document_publication_v3 p ON p.document_id=d.id
 WHERE d.booking_id=?1 AND (p.document_id IS NULL OR (p.booking_id=?1 AND p.publication_status='published'))
 ORDER BY d.created_at DESC,d.id"#;
const DOCUMENT_FILE: &str = r#"SELECT d.object_key,d.content_type,d.byte_size FROM booking_travel_documents d
 LEFT JOIN booking_document_publication_v3 p ON p.document_id=d.id WHERE d.booking_id=?1 AND d.id=?2
 AND (p.document_id IS NULL OR (p.booking_id=?1 AND p.publication_status='published'))"#;
const RECEIPT_FILE:&str="SELECT object_key,content_type,byte_size FROM booking_payment_receipts WHERE booking_id=?1 AND id=?2";
const QR_FILE:&str="SELECT payme_qr_object_key AS object_key,payme_qr_content_type AS content_type FROM booking_payment_instructions WHERE booking_id=?1";
const CERTIFICATES:&str="SELECT position,id,name,issued_at AS issuedAt FROM booking_umrah_certificates_v3 WHERE booking_id=?1 ORDER BY position";
const ITINERARY: &str = r#"SELECT i.id,i.booking_id AS bookingID,i.date_local AS dateLocal,i.sort_order AS sortOrder,
 i.title,i.subtitle,i.icon,i.location,i.notes,i.created_at AS createdAt,i.updated_at AS updatedAt,
 t.time_local AS timeLocal,t.end_time_local AS endTimeLocal,e.state AS executionState
 FROM booking_itinerary_items i LEFT JOIN booking_itinerary_times_v3 t ON t.booking_id=i.booking_id AND t.item_id=i.id
 LEFT JOIN booking_itinerary_execution_v3 e ON e.booking_id=i.booking_id AND e.item_id=i.id
 WHERE i.booking_id=?1 ORDER BY i.date_local,i.sort_order,i.id"#;
const FEEDBACK:&str="SELECT rating,comment,created_at AS createdAt FROM booking_travel_feedback_v3 WHERE booking_id=?1";
const REVIEW: &str = r#"INSERT INTO booking_travel_feedback_v3(booking_id,rating,comment,created_at)
 SELECT ?1,?3,?4,?5 WHERE EXISTS(SELECT 1 FROM pilgrim_trips WHERE booking_id=?1 AND pilgrim_id=?2 AND status='completed')
 AND NOT EXISTS(SELECT 1 FROM booking_tombstones WHERE booking_id=?1)
 ON CONFLICT(booking_id) DO NOTHING RETURNING rating,comment,created_at AS createdAt"#;
const CANCELLED: &str = "SELECT created_at FROM booking_cancel_request_v3 WHERE booking_id=?1";
const CANCEL: &str = r#"INSERT INTO booking_cancel_request_v3(booking_id,created_at)
 SELECT ?1,?3 WHERE EXISTS(SELECT 1 FROM pilgrim_trips WHERE booking_id=?1 AND pilgrim_id=?2 AND status IN
 ('availability_check','payment_pending','booking_confirmed','ready_to_travel'))
 AND NOT EXISTS(SELECT 1 FROM booking_tombstones WHERE booking_id=?1)
 ON CONFLICT(booking_id) DO NOTHING"#;
const REFUNDED: &str =
    "SELECT COALESCE(SUM(amount_cents),0) AS cents FROM booking_refunds_v3 WHERE booking_id=?1";
const PUBLICATIONS: &str = r#"SELECT d.document_kind,p.slots_json,p.publication_status,p.updated_at
 FROM booking_document_publication_v3 p JOIN booking_travel_documents d ON d.id=p.document_id AND d.booking_id=p.booking_id
 WHERE p.booking_id=?1"#;
const STATES:&str="SELECT requirement_key,state,updated_at FROM booking_document_requirement_state_v3 WHERE booking_id=?1";
const VISA_AUDIT: &str = r#"SELECT target_id,action FROM booking_operations_audit_v3
 WHERE booking_id=?1 AND action IN ('document_requirement_submitted','document_requirement_refused') ORDER BY created_at,id"#;
const COUNT_TRAVELERS: &str = "SELECT COUNT(*) AS count FROM booking_travelers WHERE booking_id=?1";
const PICKUP: &str = r#"SELECT i.date_local,t.time_local FROM booking_itinerary_items i JOIN booking_itinerary_times_v3 t
 ON t.booking_id=i.booking_id AND t.item_id=i.id
 WHERE i.booking_id=?1 AND i.id=?1||'-hotel-transfer'
 AND EXISTS(SELECT 1 FROM booking_operations_audit_v3 WHERE booking_id=?1 AND action='itinerary_saved')
 ORDER BY i.date_local,i.sort_order LIMIT 1"#;
const RETAIN_PHOTO: &str = r#"SELECT 1 AS referenced WHERE EXISTS(SELECT 1 FROM iumrah_security_submissions WHERE passport_object_key=?1)
 OR EXISTS(SELECT 1 FROM booking_travelers WHERE passport_object_key=?1)"#;
const SAVE_SNAPSHOT: &str = r#"UPDATE pilgrim_trips SET booking_snapshot_json=?3,updated_at=?4
 WHERE booking_id=?1 AND pilgrim_id=?2 AND booking_snapshot_json=?5
 AND NOT EXISTS(SELECT 1 FROM booking_tombstones WHERE booking_id=?1) RETURNING *"#;

fn s(v: &str) -> JsValue {
    JsValue::from_str(v)
}
fn n(v: u64) -> JsValue {
    JsValue::from_f64(v as f64)
}
fn st(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn random_id() -> Result<String> {
    let v = kepler_identity::contact::challenge_id(false)
        .ok_or_else(|| Error::RustError("entropy unavailable".into()))?;
    Ok(v.trim_start_matches("challenge-").to_owned())
}
fn reply(body: Value) -> Result<Response> {
    let mut r = Response::from_json(&body)?;
    r.headers_mut().set("cache-control", "private, no-store")?;
    Ok(r)
}
fn fail(status: u16, code: &str) -> Result<Response> {
    Ok(reply(json!({"ok":false,"error":code}))?.with_status(status))
}
async fn row(db: &D1Database, sql: &str, args: &[JsValue]) -> Result<Option<Value>> {
    db.prepare(sql).bind(args)?.first::<Value>(None).await
}
async fn rows(db: &D1Database, sql: &str, id: &str) -> Result<Vec<Value>> {
    db.prepare(sql)
        .bind(&[s(id)])?
        .all()
        .await?
        .results::<Value>()
}
fn valid_length(req: &Request, max: usize) -> Result<Option<usize>> {
    Ok(req
        .headers()
        .get("content-length")?
        .and_then(|x| x.parse::<usize>().ok())
        .filter(|v| (1..=max).contains(v)))
}
async fn body(req: &mut Request, max: usize) -> Result<Option<Value>> {
    let Some(len) = valid_length(req, max)? else {
        return Ok(None);
    };
    let data = req.bytes().await?;
    Ok(if data.len() == len {
        serde_json::from_slice(&data).ok()
    } else {
        None
    })
}
async fn types(bookings: &D1Database, id: &str) -> Result<Option<Vec<&'static str>>> {
    let Some(data) = row(bookings, PEOPLE, &[s(id)]).await? else {
        return Ok(None);
    };
    let Ok(payload) = serde_json::from_str::<Value>(st(&data["payload_json"])) else {
        return Ok(None);
    };
    Ok(checkout::composition(
        &payload,
        data["traveler_count"].as_u64().unwrap_or(0),
    ))
}
async fn requirements(db: &D1Database, id: &str, snapshot: &Value) -> Result<Vec<Value>> {
    let bound = |sql: &str| db.prepare(sql).bind(&[s(id)]);
    let data = db
        .batch(vec![
            bound(COUNT_TRAVELERS)?,
            bound(PUBLICATIONS)?,
            bound(STATES)?,
            bound(VISA_AUDIT)?,
        ])
        .await?;
    if data.len() != 4 {
        return Err(Error::RustError("Missing document state".into()));
    }
    let saved = data[0]
        .results::<Value>()?
        .first()
        .and_then(|r| r["count"].as_u64())
        .unwrap_or(0);
    Ok(settlement::requirements(
        snapshot,
        saved,
        &data[1].results::<Value>()?,
        &data[2].results::<Value>()?,
        &data[3].results::<Value>()?,
    ))
}

async fn refund_preview(
    bookings: &D1Database,
    db: &D1Database,
    id: &str,
    status: &str,
    trip: &Value,
) -> Result<Response> {
    let Some(record) = row(bookings, PEOPLE, &[s(id)]).await? else {
        return fail(404, "BOOKING_NOT_FOUND");
    };
    let payload: Value = serde_json::from_str(st(&record["payload_json"])).unwrap_or_default();
    let snapshot: Value =
        serde_json::from_str(st(&trip["booking_snapshot_json"])).unwrap_or_default();
    let p = booking::foundation_payment(bookings, db, id).await?;
    let refunds = row(db, REFUNDED, &[s(id)]).await?.unwrap_or_default();
    let Some(refunded) = refunds["cents"].as_i64().filter(|v| *v >= 0) else {
        return fail(409, "REFUND_LEDGER_INVALID");
    };
    let requested = row(db, CANCELLED, &[s(id)]).await?.unwrap_or_default();
    let pickup = row(db, PICKUP, &[s(id)]).await?.unwrap_or_default();
    let docs = requirements(db, id, &snapshot).await?;
    let start = payload["input"]["startDate"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(st(&snapshot["input"]["startDate"]));
    let ctx = settlement::Context {
        ledger: settlement::Ledger {
            due: p.due_cents,
            paid: p.paid_cents,
            refunded,
            satisfied: p.satisfied,
            reconciliation_required: p.reconciliation_required,
        },
        status,
        now_ms: js_sys::Date::now() as i64,
        requested_at: st(&requested["created_at"]),
        start,
        pickup_date: st(&pickup["date_local"]),
        pickup_time: st(&pickup["time_local"]),
        requirements: &docs,
    };
    reply(settlement::preview(&payload["tripSummary"], ctx))
}

pub fn is_path(path: &str) -> bool {
    checkout::route(path).is_some()
}

pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    use Action::*;
    let path = req.path();
    let Some((id, action)) = checkout::route(&path) else {
        return fail(404, "NOT_FOUND");
    };
    if req.method().to_string() != action.method() {
        let mut r = fail(405, "METHOD_NOT_ALLOWED")?;
        r.headers_mut().set("allow", action.method())?;
        return Ok(r);
    }
    if !crate::client_booking_http::enabled(&req, env) {
        return fail(503, "IDENTITY_PREVIEW_DISABLED");
    }
    let storage = Storage::new(env);
    let db = storage.hotels()?;
    let bookings = storage.bookings()?;
    let now = js_sys::Date::new_0()
        .to_iso_string()
        .as_string()
        .ok_or_else(|| Error::RustError("clock unavailable".into()))?;
    let auth = req.headers().get("authorization")?.unwrap_or_default();
    let account = if let Some(t) = bearer(&auth) {
        storage.account(&sha256_hex(t), &now).await?
    } else {
        None
    };
    let owner = if let Some(a) = account {
        row(&db, crate::hotel_trip_http::OWN_TRIP, &[s(id), n(a.id)]).await?
    } else {
        None
    };
    if action.account_only() && owner.is_none() {
        return fail(403, "BOOKING_OWNER_REQUIRED");
    }
    let proof = if owner.is_none() || matches!(action, Booking | Sync) {
        let token = req.headers().get("x-booking-token")?.unwrap_or_default();
        let Some(valid) = booking::authorize_booking(&bookings, id, &token).await? else {
            return fail(403, "BOOKING_PROOF_INVALID");
        };
        Some(valid)
    } else {
        None
    };
    if row(&db, booking::TOMBSTONE, &[s(id)]).await?.is_some() {
        return fail(410, "BOOKING_GONE");
    }
    if action == Booking {
        let Some(valid) = proof else {
            return fail(403, "BOOKING_PROOF_INVALID");
        };
        return reply(json!({"booking":checkout::public_booking(valid.data)}));
    }
    let profile = if action == Sync {
        let Some(input) = body(&mut req, 256 * 1024).await? else {
            return fail(400, "INVALID_SYNC");
        };
        let mut patch = json!({});
        if !checkout::merge_profile(&mut patch, &input) {
            return fail(400, "INVALID_PROFILE");
        }
        input
    } else {
        Value::Null
    };
    let account_owner = owner.is_some();
    let trip = if let Some(p) = proof.as_ref().filter(|_| action == Sync) {
        booking::sync_booking_trip(&bookings, &db, p).await?
    } else if let Some(owned) = owner {
        Some(owned)
    } else if let Some(t) = booking::read_trip(&db, id).await? {
        Some(t)
    } else if let Some(p) = proof.as_ref() {
        booking::sync_booking_trip(&bookings, &db, p).await?
    } else {
        None
    };
    let Some(trip) = trip else {
        return fail(404, "BOOKING_NOT_FOUND");
    };
    let Some(pid) = trip["pilgrim_id"].as_u64().filter(|v| *v > 0) else {
        return fail(409, "BOOKING_IDENTITY_NOT_READY");
    };
    let status = booking::normalized_trip_status(st(&trip["status"]));
    match action {
        Booking => fail(404, "NOT_FOUND"),
        Sync => {
            let old = st(&trip["booking_snapshot_json"]);
            let Ok(mut snapshot) = serde_json::from_str::<Value>(old) else {
                return fail(409, "INVALID_SNAPSHOT");
            };
            if !checkout::merge_profile(&mut snapshot, &profile) {
                return fail(400, "INVALID_PROFILE");
            }
            let Some(saved) = row(
                &db,
                SAVE_SNAPSHOT,
                &[s(id), n(pid), s(&snapshot.to_string()), s(&now), s(old)],
            )
            .await?
            else {
                return fail(409, "BOOKING_CHANGED");
            };
            let mut trip = crate::hotel_trip_http::trip_map(&saved);
            if let Some(object) = trip.as_object_mut() {
                object.remove("internalNotes");
            }
            reply(json!({"ok":true,"trip":trip}))
        }
        Itinerary => {
            let items = rows(&db, ITINERARY, id).await?;
            reply(
                json!({"ok":true,"bookingID":id,"timezone":"Asia/Riyadh","managed":!items.is_empty(),"items":items}),
            )
        }
        Feedback => {
            let Some(input) = body(&mut req, 16384).await? else {
                return fail(400, "INVALID_FEEDBACK");
            };
            let Some(rating) = input["rating"].as_u64().filter(|v| (1..=5).contains(v)) else {
                return fail(400, "INVALID_RATING");
            };
            let Some(comment) = input["comment"]
                .as_str()
                .map(str::trim)
                .filter(|v| v.chars().count() <= 2000 && !v.contains('\0'))
            else {
                return fail(400, "INVALID_COMMENT");
            };
            let Some(saved) = row(
                &db,
                REVIEW,
                &[s(id), n(pid), n(rating), s(comment), s(&now)],
            )
            .await?
            else {
                return fail(409, "FEEDBACK_UNAVAILABLE");
            };
            reply(json!({"ok":true,"feedback":saved}))
        }
        Cancel => {
            db.prepare(CANCEL)
                .bind(&[s(id), n(pid), s(&now)])?
                .run()
                .await?;
            let Some(record) = row(&db, CANCELLED, &[s(id)]).await? else {
                return fail(409, "CANCELLATION_UNAVAILABLE");
            };
            reply(json!({"ok":true,"cancellationRequestedAt":record["created_at"]}))
        }
        Refund => refund_preview(&bookings, &db, id, status, &trip).await,
        Checkout => {
            let active = row(&db, booking::HAS_ACCOUNT, &[n(pid)]).await?.is_some();
            // iOS retries with the bearer session on 403. Booking proofs alone
            // must not disclose a linked account's passport and payment data.
            if active && !account_owner {
                return fail(403, "BOOKING_OWNER_REQUIRED");
            }
            checkout_view(
                &bookings,
                &db,
                id,
                pid,
                status,
                active,
                account_owner,
                &trip,
            )
            .await
        }
        Traveler(pos) => {
            let Some(input) = body(&mut req, 32768)
                .await?
                .and_then(|b| checkout::form(&b, &now[..10]))
            else {
                return fail(400, "INVALID_TRAVELER");
            };
            let Some(kinds) = types(&bookings, id).await? else {
                return fail(409, "INVALID_BOOKING_PARTY");
            };
            let Some(kind) = kinds.get((pos - 1) as usize) else {
                return fail(404, "TRAVELER_NOT_FOUND");
            };
            let mut args = vec![s(id), n(pid), s(&random_id()?), n(pos), s(kind)];
            args.extend(checkout::FORM_KEYS.map(|key| s(st(&input[key]))));
            let Some(saved) = row(&db, SAVE, &args).await? else {
                return fail(409, "TRAVELER_LOCKED");
            };
            let mut result = checkout::traveler(&input, pos, kind);
            result["completed"] = json!(saved["completed"] == 1);
            result["hasPassport"] = result["completed"].clone();
            reply(json!({"ok":true,"traveler":result}))
        }
        Receipt | Passport(_) => {
            upload(
                &mut req, &storage, &db, &bookings, id, pid, action, status, &now,
            )
            .await
        }
        Qr if status != "payment_pending" => fail(409, "PAYMENT_NOT_PENDING"),
        Qr | ReceiptFile(_) | Document(_) => download(&storage, &db, id, action).await,
    }
}

async fn checkout_view(
    bookings: &D1Database,
    db: &D1Database,
    id: &str,
    pid: u64,
    status: &str,
    active: bool,
    owner: bool,
    trip: &Value,
) -> Result<Response> {
    let Some(kinds) = types(bookings, id).await? else {
        return fail(409, "INVALID_BOOKING_PARTY");
    };
    let saved = if owner {
        rows(db, TRAVELERS, id).await?
    } else {
        vec![]
    };
    let people = kinds
        .iter()
        .enumerate()
        .map(|(i, kind)| {
            let pos = (i + 1) as u64;
            let item = saved
                .iter()
                .find(|v| v["position"] == pos)
                .unwrap_or(&Value::Null);
            checkout::traveler(item, pos, kind)
        })
        .collect::<Vec<_>>();
    let review = booking::foundation_payment(bookings, db, id).await?;
    let snapshot: Value =
        serde_json::from_str(st(&trip["booking_snapshot_json"])).unwrap_or_default();
    let requirements = if owner {
        requirements(db, id, &snapshot).await?
    } else {
        vec![]
    };
    let instructions = if owner && status == "payment_pending" && !review.satisfied {
        row(db, PAYMENT, &[s(id)]).await?.unwrap_or_default()
    } else {
        Value::Null
    };
    let base = format!("/api/catalog/hotels/client/trips/{id}");
    let qr = !st(&instructions["payme_qr_object_key"]).is_empty();
    let payment = json!({
        "visaCardNumber":st(&instructions["visa_card_number"]),"visaHolder":st(&instructions["visa_holder"]),
        "hasPaymeQR":qr,"paymeQRURL":qr.then(||format!("{base}/media/payment-qr")),
        "humoCardNumber":st(&instructions["humo_card_number"]),"humoHolder":st(&instructions["humo_holder"]),
        "instructions":st(&instructions["instructions"])
    });
    let mut receipts = if owner {
        rows(db, RECEIPTS, id).await?
    } else {
        vec![]
    };
    for item in &mut receipts {
        let extension = match st(&item["contentType"]) {
            "application/pdf" => "pdf",
            "image/png" => "png",
            "image/webp" => "webp",
            "image/heic" | "image/heif" => "heic",
            _ => "jpg",
        };
        item["filename"] = json!(format!("payment-receipt-{}.{extension}", st(&item["id"])));
        item["url"] = json!(format!("{base}/media/receipt-{}", st(&item["id"])));
    }
    let mut docs = if owner {
        rows(db, DOCUMENTS, id).await?
    } else {
        vec![]
    };
    for item in &mut docs {
        item["url"] = json!(format!("{base}/media/document-{}", st(&item["id"])));
        item["slots"] =
            json!(serde_json::from_str::<Vec<String>>(st(&item["slots"])).unwrap_or_default());
    }
    let certificates = if owner {
        rows(db, CERTIFICATES, id).await?
    } else {
        vec![]
    };
    let feedback = row(db, FEEDBACK, &[s(id)]).await?;
    let cancellation = row(db, CANCELLED, &[s(id)]).await?.unwrap_or_default();
    reply(json!({
        "ok":true,"iumrahID":format!("{pid:08}"),"accountActive":active,"status":status,
        "travelers":people,"payment":payment,"receipts":receipts,"documents":docs,
        "feedback":feedback,"certificates":certificates,"documentRequirements":requirements,
        "cancellationRequestedAt":if status=="cancelled"{Value::Null}else{cancellation["created_at"].clone()},
        "paymentReview":{"dueCents":review.due_cents,"paidCents":review.paid_cents,
            "satisfied":review.satisfied,"historicalConfirmed":review.historical_confirmed,
            "reconciled":review.reconciled,"reconciliationRequired":review.reconciliation_required}
    }))
}

async fn upload(
    req: &mut Request,
    storage: &Storage<'_>,
    db: &D1Database,
    bookings: &D1Database,
    id: &str,
    pid: u64,
    action: Action<'_>,
    status: &str,
    now: &str,
) -> Result<Response> {
    let Some(len) = valid_length(req, 10_000_000)? else {
        return fail(413, "UPLOAD_SIZE_INVALID");
    };
    let mime = req
        .headers()
        .get("content-type")?
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let payment_method = req.headers().get("x-payment-method")?.unwrap_or_default();
    let previous = match action {
        Action::Passport(pos) => {
            if !matches!(status, "availability_check" | "payment_pending") {
                return fail(409, "TRAVELER_LOCKED");
            }
            if !types(bookings, id)
                .await?
                .is_some_and(|v| v.len() >= pos as usize)
            {
                return fail(404, "TRAVELER_NOT_FOUND");
            }
            let Some(prior) = row(db, OLD_PHOTO, &[s(id), n(pos)]).await? else {
                return fail(409, "SAVE_TRAVELER_FIRST");
            };
            prior
        }
        Action::Receipt => {
            if status != "payment_pending" {
                return fail(409, "PAYMENT_NOT_PENDING");
            }
            let payment = booking::foundation_payment(bookings, db, id).await?;
            if payment.satisfied
                || payment.reconciliation_required
                || !payment.due_cents.is_some_and(|x| x > 0)
            {
                return fail(409, "PAYMENT_BLOCKED");
            }
            let field = match payment_method.as_str() {
                "visa" => "visa_card_number",
                "humo" => "humo_card_number",
                "payme" => "payme_qr_object_key",
                _ => return fail(400, "INVALID_PAYMENT_METHOD"),
            };
            let details = row(db, PAYMENT, &[s(id)]).await?.unwrap_or_default();
            if st(&details[field]).trim().is_empty() {
                return fail(409, "PAYMENT_METHOD_UNAVAILABLE");
            }
            details
        }
        _ => return fail(404, "NOT_FOUND"),
    };
    let bytes = req.bytes().await?;
    if bytes.len() != len {
        return fail(400, "UPLOAD_INCOMPLETE");
    }
    let Some(ext) = checkout::image_extension(&mime, &bytes) else {
        return fail(415, "INVALID_IMAGE");
    };
    let item = random_id()?;
    let prefix = if action == Action::Receipt {
        "receipts"
    } else {
        "passports"
    };
    // Keep the receipt ID unchanged. Only these object keys are enqueued
    // by the iOS cron, so receipts already sent by the web app stay separate.
    let marker = if action == Action::Receipt { "ios-" } else { "" };
    let key = format!("private/{prefix}/{id}/{marker}{item}.{ext}");
    let bucket = storage.hotel_media()?;
    let metadata = worker::HttpMetadata {
        content_type: Some(mime.clone()),
        cache_control: Some("private, no-store".to_owned()),
        ..Default::default()
    };
    bucket
        .put(&key, bytes)
        .http_metadata(metadata)
        .execute()
        .await?;
    let saved = if let Action::Passport(pos) = action {
        let prior = previous["passport_object_key"]
            .as_str()
            .map(s)
            .unwrap_or(JsValue::NULL);
        row(
            db,
            PHOTO,
            &[
                s(id),
                n(pid),
                n(pos),
                s(&key),
                s(&mime),
                s(now),
                s(st(&previous["updated_at"])),
                prior,
            ],
        )
        .await?
    } else {
        row(
            db,
            SUBMIT,
            &[
                s(id),
                n(pid),
                s(&item),
                s(&payment_method),
                s(&key),
                s(&mime),
                n(len as u64),
                s(now),
                s(st(&previous["updated_at"])),
            ],
        )
        .await?
    };
    // Compensate only when the conditional insert definitely lost. Ambiguous
    // D1 failures must never destroy an already-committed receipt.
    if saved.is_none() {
        bucket.delete(&key).await?;
        return fail(409, "BOOKING_CHANGED");
    }
    if action == Action::Receipt {
        // An uploaded image is a request for review, never proof of payment.
        let p = booking::foundation_payment(bookings, db, id).await?;
        booking::sync_pending_payment_timing(
            db,
            id,
            booking::PaymentTiming {
                paid_cents: p.paid_cents,
                satisfied: p.satisfied,
            },
            now,
            true,
        )
        .await?;
        return reply(json!({"ok":true,"id":item,"reviewStatus":"submitted"}));
    }
    let old = st(&previous["passport_object_key"]);
    // An older passport image may still be referenced by a submitted identity check.
    if (old.starts_with(&format!("passports/{id}/"))
        || old.starts_with(&format!("private/passports/{id}/")))
        && old != key
        && matches!(row(db, RETAIN_PHOTO, &[s(old)]).await, Ok(None))
    {
        let _ = bucket.delete(old).await;
    }
    reply(json!({"ok":true,"hasPassport":true}))
}

async fn download(
    storage: &Storage<'_>,
    db: &D1Database,
    id: &str,
    action: Action<'_>,
) -> Result<Response> {
    let file = match action {
        Action::Qr => row(db, QR_FILE, &[s(id)]).await?,
        Action::Document(item) => row(db, DOCUMENT_FILE, &[s(id), s(item)]).await?,
        Action::ReceiptFile(item) => row(db, RECEIPT_FILE, &[s(id), s(item)]).await?,
        _ => None,
    };
    let Some(record) = file else {
        return fail(404, "MEDIA_NOT_FOUND");
    };
    let key = st(&record["object_key"]);
    if !checkout::allowed_media_key(action, id, key) {
        return fail(404, "MEDIA_NOT_FOUND");
    }
    let Some(object) = storage.hotel_media()?.get(key).execute().await? else {
        return fail(404, "MEDIA_NOT_FOUND");
    };
    if object.size() == 0
        || object.size() > 24 * 1024 * 1024
        || record["byte_size"]
            .as_u64()
            .is_some_and(|v| v > 0 && v != object.size())
    {
        return fail(409, "INVALID_MEDIA_SIZE");
    }
    let db_mime = st(&record["content_type"])
        .split(';')
        .next()
        .unwrap_or_default()
        .trim();
    let meta = object.http_metadata();
    let r2_mime = meta
        .content_type
        .as_deref()
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim();
    let mime = match db_mime {
        "" | "application/octet-stream" => r2_mime,
        other => other,
    };
    let mime = match mime {
        "image/jpg" => "image/jpeg",
        "" if action == Action::Qr => "image/png",
        other => other,
    };
    let bytes = object
        .body()
        .ok_or_else(|| Error::RustError("media unavailable".into()))?
        .bytes()
        .await?;
    let pdf = matches!(action, Action::Document(_) | Action::ReceiptFile(_))
        && mime == "application/pdf"
        && bytes.starts_with(b"%PDF-");
    if !pdf && checkout::image_extension(mime, &bytes).is_none() {
        return fail(415, "INVALID_MEDIA");
    }
    let bytes_len = bytes.len();
    let mut r = Response::from_bytes(bytes)?;
    r.headers_mut().set("content-type", mime)?;
    r.headers_mut()
        .set("content-length", &bytes_len.to_string())?;
    r.headers_mut().set("referrer-policy", "no-referrer")?;
    r.headers_mut()
        .set("content-security-policy", "default-src 'none'; sandbox")?;
    r.headers_mut().set("x-content-type-options", "nosniff")?;
    r.headers_mut().set("cache-control", "private, no-store")?;
    Ok(r)
}
