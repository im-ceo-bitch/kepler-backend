//! Fixture-only booking mutation endpoints. No external legacy service calls.
use crate::booking_recovery_http;
use kepler_identity::{bearer, random_token, sha256_hex};
use kepler_package::booking_control as policy;
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{D1Database, Env, Request, Response, Result};

pub const LOCK:&str="INSERT INTO booking_mutation_lock_v3(booking_id,token,expires_at) VALUES(?1,?2,?3) ON CONFLICT(booking_id) DO UPDATE SET token=excluded.token,expires_at=excluded.expires_at WHERE booking_mutation_lock_v3.expires_at<=?4";
pub const UNLOCK: &str = "DELETE FROM booking_mutation_lock_v3 WHERE booking_id=?1 AND token=?2";
pub const BOOKING:&str="SELECT id,status,access_token_hash,payload_json,total_cents FROM bookings WHERE id=?1 AND access_token_hash=?2 LIMIT 1";
pub const BY_ID: &str =
    "SELECT id,status,access_token_hash,payload_json,total_cents FROM bookings WHERE id=?1 LIMIT 1";
pub const OWNER: &str = "SELECT * FROM pilgrim_trips WHERE booking_id=?1 LIMIT 1";
pub const IDENTITY:&str="SELECT identity_fingerprint,status FROM iumrah_identity_confirmations WHERE booking_id=?1 LIMIT 1";
pub const CAS:&str="UPDATE bookings SET payload_json=?1,updated_at=?2 WHERE id=?3 AND payload_json=?4 AND access_token_hash=?5 AND status=?6 RETURNING id";
pub const HOTEL_CAS:&str="UPDATE bookings SET makkah_hotel=?7,makkah_room_category=?8,makkah_room_name=?9,makkah_room_id=?10,payload_json=?1,updated_at=?2 WHERE id=?3 AND payload_json=?4 AND access_token_hash=?5 AND status=?6 RETURNING id";
pub const CATEGORY:&str="SELECT display_name,bed_configuration,max_guests FROM hotel_room_categories WHERE hotel_id=?1 AND category=?2 AND active=1 LIMIT 1";
pub const GIFT_ROWS:&str="SELECT gift_token,discount_usd,reward_status FROM iumrah_friends_redemptions WHERE booking_id=?1 AND status<>'cancelled' ORDER BY created_at ASC,id ASC";
pub const BALANCE: &str =
    "SELECT COALESCE(SUM(amount_usd),0) AS n FROM iumrah_friends_credit_ledger WHERE pilgrim_id=?1";
pub const CREDIT_SPEND:&str="INSERT OR IGNORE INTO iumrah_friends_credit_ledger(id,pilgrim_id,amount_usd,source_type,source_id,booking_id,created_at) SELECT ?1,?2,?3,'friends_credit_spend','spend-'||?4,?4,?5 WHERE (SELECT COALESCE(SUM(amount_usd),0) FROM iumrah_friends_credit_ledger WHERE pilgrim_id=?2)>=-?3 AND (SELECT COALESCE(SUM(discount_usd),0) FROM iumrah_friends_redemptions WHERE booking_id=?4 AND status<>'cancelled')-?3<=?6 AND EXISTS(SELECT 1 FROM pilgrim_trips WHERE booking_id=?4 AND pilgrim_id=?2 AND status='payment_pending' AND payment_received_at IS NULL) AND EXISTS(SELECT 1 FROM iumrah_identity_confirmations WHERE booking_id=?4 AND status='confirmed') AND NOT EXISTS(SELECT 1 FROM booking_payment_receipts WHERE booking_id=?4) AND NOT EXISTS(SELECT 1 FROM iumrah_friends_credit_ledger WHERE booking_id=?4 AND source_type='friends_credit_spend') AND NOT EXISTS(SELECT 1 FROM booking_tombstones WHERE booking_id=?4)";
pub const GIFT_INSERT:&str="INSERT OR IGNORE INTO iumrah_friends_redemptions(id,gift_id,gift_token,referrer_pilgrim_id,redeemer_pilgrim_id,booking_id,identity_fingerprint,discount_usd,reward_usd,status,reward_status,created_at) SELECT ?1,g.id,g.gift_token,g.referrer_pilgrim_id,?2,?3,?4,100,100,'pending','pending',?5 FROM iumrah_friends_gifts g WHERE g.gift_token=?6 AND g.status='available' AND g.referrer_pilgrim_id<>?2 AND NOT EXISTS(SELECT 1 FROM iumrah_referrals WHERE invitee_id=?2) AND NOT EXISTS(SELECT 1 FROM iumrah_friends_redemptions WHERE identity_fingerprint=?4 AND booking_id<>?3 AND status<>'cancelled') AND EXISTS(SELECT 1 FROM iumrah_identity_confirmations WHERE booking_id=?3 AND identity_fingerprint=?4 AND status='confirmed') AND (SELECT COALESCE(SUM(discount_usd),0) FROM iumrah_friends_redemptions WHERE booking_id=?3 AND status<>'cancelled')+(SELECT COALESCE(SUM(-amount_usd),0) FROM iumrah_friends_credit_ledger WHERE booking_id=?3 AND source_type IN ('friends_credit_spend','friends_credit_return'))+100<=?7 AND EXISTS(SELECT 1 FROM pilgrim_trips WHERE booking_id=?3 AND pilgrim_id=?2 AND status='payment_pending' AND payment_received_at IS NULL) AND NOT EXISTS(SELECT 1 FROM booking_payment_receipts WHERE booking_id=?3) AND NOT EXISTS(SELECT 1 FROM booking_tombstones WHERE booking_id=?3)";
pub const GIFT_MARK:&str="UPDATE iumrah_friends_gifts SET status='redeemed',redeemed_booking_id=?2,redeemed_at=?3 WHERE gift_token=?4 AND status='available' AND EXISTS(SELECT 1 FROM iumrah_friends_redemptions WHERE id=?1 AND gift_id=iumrah_friends_gifts.id)";
pub const SNAPSHOT:&str="UPDATE bookings SET payload_json=json_set(payload_json,'$.iumrahFriends',json(?1)),updated_at=?2 WHERE id=?3 AND access_token_hash=?4";
fn s(v: &str) -> JsValue {
    JsValue::from_str(v)
}
fn n(v: f64) -> JsValue {
    JsValue::from_f64(v)
}
fn st(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn num(v: &Value) -> f64 {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        .filter(|x| x.is_finite())
        .unwrap_or(0.)
}
fn opt(v: &Value) -> JsValue {
    v.as_str().map(s).unwrap_or(JsValue::NULL)
}
fn now() -> Result<String> {
    js_sys::Date::new_0()
        .to_iso_string()
        .as_string()
        .ok_or_else(|| worker::Error::RustError("clock unavailable".into()))
}
fn error(status: u16, code: &str) -> Result<Response> {
    Ok(Response::from_json(&json!({"ok":false,"error":code}))?.with_status(status))
}
fn id_ok(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 16
        && b.starts_with(b"IUM-")
        && b[4..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'-'
        && b[9..]
            .iter()
            .all(|c| c.is_ascii_uppercase() || matches!(c, b'2'..=b'9'))
}
fn route(path: &str) -> Option<(&str, &str)> {
    let (tail, admin) = if let Some(p) = path.strip_prefix("/api/package/booking/") {
        (p, false)
    } else if let Some(p) = path.strip_prefix("/api/catalog/hotels/client/bookings/") {
        return id_ok(p).then_some((p, "legacy-delete"));
    } else {
        (path.strip_prefix("/api/admin/package/booking/")?, true)
    };
    let (id, op) = tail.split_once('/').unwrap_or((tail, ""));
    if !id_ok(id) {
        return None;
    }
    if admin {
        return op.is_empty().then_some((id, "admin"));
    }
    matches!(
        op,
        "" | "contact" | "customization" | "friends" | "friends/redeem" | "friends/credit"
    )
    .then_some((id, op))
}
pub fn is_path(path: &str, method: &str) -> bool {
    route(path).is_some_and(|(_, op)| !op.is_empty() || method == "PATCH" || method == "DELETE")
}
async fn row(db: &D1Database, sql: &str, args: &[JsValue]) -> Result<Option<Value>> {
    db.prepare(sql).bind(args)?.first::<Value>(None).await
}
async fn rows(db: &D1Database, sql: &str, args: &[JsValue]) -> Result<Vec<Value>> {
    db.prepare(sql).bind(args)?.all().await?.results::<Value>()
}
async fn actor(req: &Request, env: &Env, now: &str) -> Result<Option<u64>> {
    let header = req.headers().get("authorization")?.unwrap_or_default();
    let Some(token) = bearer(&header) else {
        return Ok(None);
    };
    Ok(crate::storage::Storage::new(env)
        .account(&sha256_hex(token), now)
        .await?
        .map(|p| p.id))
}
fn total(row: &Value, p: &Value) -> f64 {
    let direct = num(&p["totalUsd"]);
    let nested = num(&p["booking"]["totalUsd"]);
    if direct > 0. {
        direct
    } else if nested > 0. {
        nested
    } else {
        (num(&row["total_cents"]) / 100.).max(0.)
    }
}
fn parse(row: &Value) -> Result<Value> {
    let p: Value = serde_json::from_str(st(&row["payload_json"]))
        .map_err(|_| worker::Error::RustError("BOOKING_JSON_INVALID".into()))?;
    if !p.is_object() {
        return Err(worker::Error::RustError("BOOKING_JSON_INVALID".into()));
    }
    Ok(p)
}
async fn summary(
    h: &D1Database,
    b: &D1Database,
    id: &str,
    total: f64,
    pid: Option<u64>,
    now: &str,
) -> Result<Value> {
    let identity = row(h, IDENTITY, &[s(id)]).await?;
    let gifts = rows(h, GIFT_ROWS, &[s(id)]).await?;
    let credit = row(h, crate::booking_identity::PAYMENT_CREDITS, &[s(id)]).await?;
    let balance = if let Some(pid) = pid {
        crate::referral_http::reconcile(h, b, pid, now).await?;
        row(h, BALANCE, &[n(pid as f64)])
            .await?
            .map_or(0., |v| num(&v["n"]))
    } else {
        0.
    };
    Ok(policy::summary(
        id,
        total,
        identity.is_some_and(|v| v["status"] == "confirmed"),
        credit.map_or(0., |v| num(&v["n"])),
        balance,
        &gifts,
    ))
}
async fn snapshot(
    b: &D1Database,
    id: &str,
    booking: &Value,
    summary: &Value,
    now: &str,
) -> Result<Response> {
    let p = json!({"totalDiscountUsd":summary["totalDiscountUsd"],"giftDiscountUsd":summary["giftDiscountUsd"],"creditAppliedUsd":summary["creditAppliedUsd"],"payableUsd":summary["payableUsd"],"updatedAt":now});
    let result = b
        .prepare(SNAPSHOT)
        .bind(&[
            s(&p.to_string()),
            s(now),
            s(id),
            s(st(&booking["access_token_hash"])),
        ])?
        .run()
        .await?;
    if result.meta()?.and_then(|m| m.changes) != Some(1) {
        return error(409, "BOOKING_UPDATE_CONFLICT");
    }
    Response::from_json(summary)
}
pub async fn dispatch(req: Request, env: &Env) -> Result<Response> {
    let path = req.path();
    let (id, op) = route(&path).unwrap_or(("", ""));
    let method = req.method().to_string();
    let expected = match op {
        "admin" | "legacy-delete" => "DELETE",
        "friends" => "GET",
        "friends/redeem" | "friends/credit" => "POST",
        "" => "PATCH, DELETE",
        _ => "PATCH",
    };
    if !expected.split(", ").any(|v| v == method) {
        let mut r = error(405, "METHOD_NOT_ALLOWED")?;
        r.headers_mut().set("allow", expected)?;
        return Ok(r);
    }
    if !booking_recovery_http::fixture(env) {
        return error(503, "IDENTITY_PREVIEW_DISABLED");
    }
    let Ok(b) = env.d1("BOOKINGS_DB") else {
        return error(503, "BOOKING_DB_NOT_CONFIGURED");
    };
    if op == "admin" {
        if !crate::care_http::staff(&req, env).await? {
            return error(401, "UNAUTHORIZED");
        }
        return if row(&b, BY_ID, &[s(id)]).await?.is_some() {
            error(409, "USE_CANCELLATION")
        } else {
            error(404, "BOOKING_NOT_FOUND")
        };
    }
    let Ok(h) = env.d1("HOTELS_DB") else {
        return error(503, "HOTELS_DB_NOT_CONFIGURED");
    };
    let now = now()?;
    let account = actor(&req, env, &now).await?;
    let trip = row(&h, OWNER, &[s(id)]).await?;
    if method != "DELETE"
        && row(&h, crate::booking_identity::TOMBSTONE, &[s(id)])
            .await?
            .is_some()
    {
        return error(404, "BOOKING_NOT_FOUND");
    }
    let owner = account.filter(|p| {
        trip.as_ref()
            .is_some_and(|t| t["pilgrim_id"].as_u64() == Some(*p))
    });
    let token = req.headers().get("x-booking-token")?.unwrap_or_default();
    let token = token.trim();
    let mut booking = None;
    if (24..=128).contains(&token.encode_utf16().count()) {
        booking = booking_recovery_http::read(&b, BOOKING, id, &sha256_hex(token)).await?;
    }
    if booking.is_none() && owner.is_some() {
        booking = row(&b, BY_ID, &[s(id)]).await?;
    }
    let Some(booking) = booking else {
        return error(404, "BOOKING_NOT_FOUND");
    };
    if op == "friends" {
        return Response::from_json(
            &summary(&h, &b, id, total(&booking, &parse(&booking)?), owner, &now).await?,
        );
    }
    let lock =
        random_token().ok_or_else(|| worker::Error::RustError("entropy unavailable".into()))?;
    let ms = js_sys::Date::now();
    let locked = h
        .prepare(LOCK)
        .bind(&[s(id), s(&lock), n(ms + 300000.), n(ms)])?
        .run()
        .await?;
    if locked.meta()?.and_then(|m| m.changes) != Some(1) {
        return error(409, "BOOKING_MUTATION_IN_PROGRESS");
    }
    let result = mutate(
        req, env, &h, &b, id, op, &method, &booking, account, owner, &now,
    )
    .await;
    h.prepare(UNLOCK).bind(&[s(id), s(&lock)])?.run().await?;
    result
}
#[allow(clippy::too_many_arguments)]
async fn mutate(
    mut req: Request,
    env: &Env,
    h: &D1Database,
    b: &D1Database,
    id: &str,
    op: &str,
    method: &str,
    authorized: &Value,
    account: Option<u64>,
    owner: Option<u64>,
    now: &str,
) -> Result<Response> {
    // Re-read after acquiring the same per-booking lock used by Business.
    let Some(booking) = row(b, BY_ID, &[s(id)])
        .await?
        .filter(|v| v["access_token_hash"] == authorized["access_token_hash"])
    else {
        return error(409, "BOOKING_UPDATE_CONFLICT");
    };
    let trip = row(h, OWNER, &[s(id)]).await?;
    if owner.is_none() {
        let proof = req.headers().get("x-booking-token")?.unwrap_or_default();
        if booking_recovery_http::read(b, BOOKING, id, &sha256_hex(proof.trim()))
            .await?
            .is_none()
        {
            return error(404, "BOOKING_NOT_FOUND");
        }
    } else if actor(&req, env, now).await? != owner {
        return error(401, "ACCOUNT_SESSION_REQUIRED");
    }
    if owner.is_some()
        && !trip
            .as_ref()
            .is_some_and(|t| t["pilgrim_id"].as_u64() == owner)
    {
        return error(403, "BOOKING_AUTH_INVALID");
    }
    if method == "DELETE" {
        return erase(env, h, b, id, &booking, trip.as_ref(), now).await;
    }
    if row(h, crate::booking_identity::TOMBSTONE, &[s(id)])
        .await?
        .is_some()
    {
        return error(404, "BOOKING_NOT_FOUND");
    }
    let mut payload = parse(&booking)?;
    let total = total(&booking, &payload);
    if req
        .headers()
        .get("content-length")?
        .and_then(|v| v.parse::<usize>().ok())
        .is_some_and(|n| n > 16384)
    {
        return error(413, "REQUEST_TOO_LARGE");
    }
    let bytes = req.bytes().await?;
    if bytes.len() > 16384 {
        return error(413, "REQUEST_TOO_LARGE");
    }
    let body: Value = match serde_json::from_slice::<Value>(&bytes) {
        Ok(v) if v.is_object() => v,
        _ => return error(400, "INVALID_REQUEST"),
    };
    if op.starts_with("friends/") {
        let Some(pid) = owner else {
            return error(
                if account.is_some() { 403 } else { 401 },
                "ACCOUNT_SESSION_REQUIRED",
            );
        };
        let Some(identity) = row(h, IDENTITY, &[s(id)])
            .await?
            .filter(|v| v["status"] == "confirmed" && !st(&v["identity_fingerprint"]).is_empty())
        else {
            return error(409, "IDENTITY_CONFIRMATION_REQUIRED");
        };
        let before = summary(h, b, id, total, owner, now).await?;
        // A retry of an already committed operation is safe and can repair a stale source snapshot.
        let code = if op == "friends/redeem" {
            match policy::gift_code(&body["code"]) {
                Some(code) => Some(code),
                None => return error(400, "FRIENDS_GIFT_INVALID"),
            }
        } else {
            None
        };
        let requested = if body["amountUsd"].is_null() {
            100.
        } else {
            num(&body["amountUsd"])
        };
        if code.is_none() && ![100., 200.].contains(&requested) {
            return error(400, "FRIENDS_CREDIT_AMOUNT_INVALID");
        }
        if code.as_ref().is_some_and(|c| {
            before["appliedGifts"]
                .as_array()
                .is_some_and(|a| a.iter().any(|g| g["code"] == *c))
        }) || code.is_none() && num(&before["creditAppliedUsd"]) > 0.
        {
            return snapshot(b, id, &booking, &before, now).await;
        }
        if booking["status"] != "PAYMENT_PENDING"
            || !trip.as_ref().is_some_and(|t| {
                t["status"] == "payment_pending" && t["payment_received_at"].is_null()
            })
            || row(
                h,
                "SELECT id FROM booking_payment_receipts WHERE booking_id=?1 LIMIT 1",
                &[s(id)],
            )
            .await?
            .is_some()
        {
            return error(409, "FRIENDS_PAYMENT_CLOSED");
        }
        let limit = num(&before["maxDiscountUsd"]);
        let allowance = num(&before["remainingAllowanceUsd"]);
        let random =
            random_token().ok_or_else(|| worker::Error::RustError("entropy unavailable".into()))?;
        if let Some(code) = code {
            if allowance < 100. {
                return error(409, "FRIENDS_DISCOUNT_LIMIT_REACHED");
            }
            if row(
                h,
                "SELECT invitee_id FROM iumrah_referrals WHERE invitee_id=?1",
                &[n(pid as f64)],
            )
            .await?
            .is_some()
            {
                return error(409, "FRIENDS_REFERRAL_ALREADY_ATTRIBUTED");
            }
            let fingerprint = st(&identity["identity_fingerprint"]);
            for prior in rows(h,"SELECT booking_id FROM iumrah_identity_confirmations WHERE identity_fingerprint=?1 AND booking_id<>?2 AND status='confirmed'",&[s(fingerprint),s(id)]).await?{
                if row(b,BY_ID,&[s(st(&prior["booking_id"]))]).await?.is_some_and(|v|policy::paid_source(st(&v["status"]))){return error(409,"FRIENDS_NEW_CUSTOMER_ONLY")}
            }
            if row(h,"SELECT booking_id FROM iumrah_friends_redemptions WHERE identity_fingerprint=?1 AND booking_id<>?2 AND status<>'cancelled' LIMIT 1",&[s(fingerprint),s(id)]).await?.is_some(){return error(409,"FRIENDS_NEW_CUSTOMER_ONLY")}
            let Some(gift) = row(
                h,
                "SELECT referrer_pilgrim_id,status FROM iumrah_friends_gifts WHERE gift_token=?1",
                &[s(&code)],
            )
            .await?
            .filter(|v| v["status"] == "available") else {
                return error(409, "FRIENDS_GIFT_NOT_AVAILABLE");
            };
            if gift["referrer_pilgrim_id"].as_u64() == Some(pid) {
                return error(409, "FRIENDS_SELF_REFERRAL");
            }
            let rid = format!("redeem-{random}");
            let result = h
                .batch(vec![
                    h.prepare(GIFT_INSERT).bind(&[
                        s(&rid),
                        n(pid as f64),
                        s(id),
                        s(fingerprint),
                        s(now),
                        s(&code),
                        n(limit),
                    ])?,
                    h.prepare(GIFT_MARK)
                        .bind(&[s(&rid), s(id), s(now), s(&code)])?,
                ])
                .await?;
            if result
                .first()
                .map(|r| r.meta())
                .transpose()?
                .flatten()
                .and_then(|m| m.changes)
                != Some(1)
            {
                let after = summary(h, b, id, total, owner, now).await?;
                if after["appliedGifts"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|g| g["code"] == code))
                {
                    return snapshot(b, id, &booking, &after, now).await;
                }
                return error(409, "FRIENDS_GIFT_NOT_AVAILABLE");
            }
        } else {
            if allowance < requested || num(&before["availableCreditUsd"]) < requested {
                return error(409, "FRIENDS_CREDIT_UNAVAILABLE");
            }
            let result = h
                .prepare(CREDIT_SPEND)
                .bind(&[
                    s(&format!("credit-{random}")),
                    n(pid as f64),
                    n(-requested),
                    s(id),
                    s(now),
                    n(limit),
                ])?
                .run()
                .await?;
            if result.meta()?.and_then(|m| m.changes) != Some(1) {
                let after = summary(h, b, id, total, owner, now).await?;
                if num(&after["creditAppliedUsd"]) > 0. {
                    return snapshot(b, id, &booking, &after, now).await;
                }
                return error(409, "FRIENDS_CREDIT_UNAVAILABLE");
            }
        }
        let after = summary(h, b, id, total, owner, now).await?;
        return snapshot(b, id, &booking, &after, now).await;
    }
    let mut response = json!({"ok":true,"updatedAt":now});
    let mut hotel = None;
    match op {
        "contact" => policy::contact(&mut payload, &body),
        "customization" => {
            response["customization"] = policy::customization(&mut payload, &body);
        }
        "" => {
            let hotel_id = policy::clean(&body["hotelId"], 180);
            if hotel_id.is_empty() {
                return error(400, "INVALID_HOTEL");
            }
            // A quoted package must be re-quoted rather than silently changing its components.
            if !matches!(st(&booking["status"]), "NEW" | "AVAILABILITY_CHECK")
                || trip.as_ref().is_some_and(|t| {
                    t["status"] != "availability_check"
                        || !matches!(st(&t["pricing_snapshot_json"]), "" | "{}")
                })
                || row(h, crate::booking_identity::PENDING_PRICE, &[s(id)])
                    .await?
                    .is_some()
            {
                return error(409, "BOOKING_QUOTE_REFRESH_REQUIRED");
            }
            let Some(hotel_row) = row(
                h,
                "SELECT id,name,city FROM hotels WHERE id=?1 AND status='published' LIMIT 1",
                &[s(&hotel_id)],
            )
            .await?
            else {
                return error(404, "HOTEL_NOT_FOUND");
            };
            let role = policy::role(&body);
            if !policy::city_matches(role, st(&hotel_row["city"])) {
                return Ok(Response::from_json(&json!({"error":"HOTEL_CITY_MISMATCH","expectedCity":if role=="madinah"{"Madinah"}else{"Makkah"}}))?.with_status(409));
            }
            let category = if let Some(cat) = policy::category(&body) {
                let Some(v) = row(h, CATEGORY, &[s(&hotel_id), s(&cat)]).await? else {
                    return error(404, "ROOM_CATEGORY_NOT_FOUND");
                };
                Some(v)
            } else {
                None
            };
            let room_id = policy::clean(&body["roomId"], 180);
            if !room_id.is_empty()
                && row(
                    h,
                    crate::hotel_http::LEGACY_MATCH,
                    &[s(&room_id), s(&hotel_id)],
                )
                .await?
                .is_none()
            {
                return error(404, "ROOM_NOT_FOUND");
            }
            let selection =
                policy::hotel_update(&mut payload, &body, &hotel_row, category.as_ref());
            response["role"] = json!(role);
            response["hotelSelection"] = selection.clone();
            if role == "makkah" {
                hotel = Some(selection);
            }
        }
        _ => return error(404, "NOT_FOUND"),
    }
    let mut args = vec![
        s(&payload.to_string()),
        s(now),
        s(id),
        s(st(&booking["payload_json"])),
        s(st(&booking["access_token_hash"])),
        s(st(&booking["status"])),
    ];
    let sql = if let Some(hotel) = hotel {
        args.extend([
            opt(&hotel["hotelName"]),
            opt(&hotel["roomCategory"]),
            opt(&hotel["roomName"]),
            opt(&hotel["roomId"]),
        ]);
        HOTEL_CAS
    } else {
        CAS
    };
    if row(b, sql, &args).await?.is_none() {
        return error(409, "BOOKING_UPDATE_CONFLICT");
    }
    Response::from_json(&response)
}

// The existing deletion contract only erases never-paid, unconfirmed requests.
// A tombstone survives a partial cross-store cleanup and prevents resurrection.
pub const TOMBSTONE_INSERT:&str="INSERT OR IGNORE INTO booking_tombstones(booking_id,deleted_by) VALUES(?1,'unconfirmed-delete')";
pub const SOURCE_DELETE:&str="DELETE FROM bookings WHERE id=?1 AND access_token_hash=?2 AND status IN ('NEW','AVAILABILITY_CHECK')";
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .enumerate()
            .all(|(i, c)| c == b'_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit()))
}
async fn table(db: &D1Database, name: &str) -> Result<bool> {
    Ok(row(
        db,
        "SELECT name FROM sqlite_master WHERE type='table' AND name=?1",
        &[s(name)],
    )
    .await?
    .is_some())
}
async fn targets(db: &D1Database) -> Result<Vec<(String, String)>> {
    let mut result = Vec::new();
    for r in rows(
        db,
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
        &[],
    )
    .await?
    {
        let name = st(&r["name"]);
        if !identifier(name) || name == "bookings" || name.starts_with("_cf_") {
            continue;
        }
        let cols = rows(db, &format!("PRAGMA table_info(\"{name}\")"), &[]).await?;
        if cols.iter().any(|c| c["name"] == "booking_id") {
            result.push((name.into(), "booking_id".into()));
            continue;
        }
        for fk in rows(db, &format!("PRAGMA foreign_key_list(\"{name}\")"), &[]).await? {
            let column = st(&fk["from"]);
            if fk["table"] == "bookings" && fk["to"] == "id" && identifier(column) {
                result.push((name.into(), column.into()));
                break;
            }
        }
    }
    Ok(result)
}
async fn erase(
    env: &Env,
    h: &D1Database,
    b: &D1Database,
    id: &str,
    booking: &Value,
    trip: Option<&Value>,
    now: &str,
) -> Result<Response> {
    if !matches!(st(&booking["status"]), "NEW" | "AVAILABILITY_CHECK")
        || trip.is_some_and(|t| {
            t["status"] != "availability_check"
                || !t["payment_received_at"].is_null()
                || !st(&t["confirmation_number"]).is_empty()
                || !matches!(
                    st(&t["payment_status"]).to_lowercase().as_str(),
                    "" | "unpaid" | "pending" | "not_paid"
                )
        })
    {
        return error(409, "USE_CANCELLATION");
    }
    for t in [
        "booking_payment_receipts",
        "booking_payment_reconciliation_v3",
        "iumrah_friends_redemptions",
        "iumrah_friends_credit_ledger",
    ] {
        if table(h, t).await?
            && row(
                h,
                &format!("SELECT booking_id FROM {t} WHERE booking_id=?1 LIMIT 1"),
                &[s(id)],
            )
            .await?
            .is_some()
        {
            return error(409, "USE_CANCELLATION");
        }
    }
    // All media keys derive from owned D1 records, never the request body.
    let mut media = std::collections::BTreeSet::new();
    for (t, c) in [
        ("business_chat_attachments", "object_key"),
        ("booking_travelers", "passport_object_key"),
        ("booking_payment_instructions", "payme_qr_object_key"),
        ("booking_travel_documents", "object_key"),
        ("iumrah_security_submissions", "passport_object_key"),
    ] {
        if table(h, t).await? {
            for r in rows(
                h,
                &format!("SELECT {c} AS key FROM {t} WHERE booking_id=?1 AND {c} IS NOT NULL"),
                &[s(id)],
            )
            .await?
            {
                if let Some(k) = r["key"].as_str().filter(|k| !k.is_empty()) {
                    media.insert(k.to_owned());
                }
            }
        }
    }
    let src_media = if table(b, "booking_documents").await? {
        rows(b,"SELECT r2_key AS key FROM booking_documents WHERE booking_id=?1 AND r2_key IS NOT NULL",&[s(id)]).await?
    } else {
        vec![]
    };
    let media_bucket = if media.is_empty() {
        None
    } else {
        match env.bucket("HOTELS_MEDIA") {
            Ok(v) => Some(v),
            Err(_) => return error(503, "DOCUMENT_STORAGE_NOT_CONFIGURED"),
        }
    };
    let passports = if src_media.is_empty() {
        None
    } else {
        match env.bucket("PASSPORTS") {
            Ok(v) => Some(v),
            Err(_) => return error(503, "DOCUMENT_STORAGE_NOT_CONFIGURED"),
        }
    };
    // Discover all dependencies before writing a tombstone or deleting objects.
    let hotel_targets = targets(h).await?;
    let source_targets = targets(b).await?;
    h.prepare(TOMBSTONE_INSERT).bind(&[s(id)])?.run().await?;
    if let Some(bucket) = media_bucket {
        for key in media {
            bucket.delete(&key).await?;
        }
    }
    if let Some(bucket) = passports {
        for r in src_media {
            bucket.delete(st(&r["key"])).await?;
        }
    }
    let mut writes = Vec::new();
    for (t, c) in hotel_targets {
        if !matches!(
            t.as_str(),
            "booking_tombstones" | "booking_mutation_lock_v3" | "pilgrim_trips"
        ) {
            writes.push(
                h.prepare(format!("DELETE FROM \"{t}\" WHERE \"{c}\"=?1"))
                    .bind(&[s(id)])?,
            );
        }
    }
    if table(h, "client_system_notifications").await? {
        writes.push(
            h.prepare("DELETE FROM client_system_notifications WHERE destination_booking_id=?1")
                .bind(&[s(id)])?,
        );
    }
    writes.push(
        h.prepare("DELETE FROM pilgrim_trips WHERE booking_id=?1")
            .bind(&[s(id)])?,
    );
    if let Some(pid) = trip.and_then(|t| t["pilgrim_id"].as_u64()) {
        writes.push(
            h.prepare(crate::booking_identity::RECALC)
                .bind(&[n(pid as f64), s(now)])?,
        );
    }
    h.batch(writes).await?;
    let mut writes = Vec::new();
    for (t, c) in source_targets {
        writes.push(b.prepare(format!("DELETE FROM \"{t}\" WHERE \"{c}\"=?1 AND EXISTS(SELECT 1 FROM bookings WHERE id=?1 AND access_token_hash=?2 AND status IN ('NEW','AVAILABILITY_CHECK'))")).bind(&[s(id),s(st(&booking["access_token_hash"]))])?);
    }
    writes.push(
        b.prepare(SOURCE_DELETE)
            .bind(&[s(id), s(st(&booking["access_token_hash"]))])?,
    );
    b.batch(writes).await?;
    if row(b, BY_ID, &[s(id)]).await?.is_some() {
        return error(409, "BOOKING_UPDATE_CONFLICT");
    }
    Response::from_json(&json!({"ok":true,"deleted":true,"bookingID":id}))
}
