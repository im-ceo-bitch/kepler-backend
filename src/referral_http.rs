//! Friends dashboard and referral accrual using the existing ledger.
//! The source booking and Hotels mirror must agree before earning a reward.
use kepler_identity::{bearer, random_token, sha256_hex};
use kepler_package::booking_control as policy;
use serde_json::{json, Value};
use wasm_bindgen::JsValue;
use worker::{D1Database, Env, Request, Response, Result};
const ORIGIN: &str = "https://iumrah-backend.helloiumrah.workers.dev";
pub const REFERRALS:&str="SELECT r.*,p.first_name,p.last_name,p.display_name FROM iumrah_referrals r JOIN pilgrims p ON p.id=r.invitee_id WHERE r.referrer_id=?1 ORDER BY r.created_at DESC";
pub const TRIPS:&str="SELECT booking_id,status,payment_status,created_at FROM pilgrim_trips WHERE pilgrim_id=?1 ORDER BY created_at ASC,booking_id ASC";
pub const REFERRAL_EARN:&str="INSERT OR IGNORE INTO iumrah_friends_credit_ledger(id,pilgrim_id,amount_usd,source_type,source_id,booking_id,created_at) SELECT ?1,r.referrer_id,r.reward_usd,'referral_paid',CAST(r.invitee_id AS TEXT),?3,?4 FROM iumrah_referrals r JOIN pilgrim_trips t ON t.pilgrim_id=r.invitee_id WHERE r.referrer_id=?2 AND r.invitee_id=?5 AND t.booking_id=?3 AND t.status IN ('booking_confirmed','ready_to_travel','in_trip','completed') AND lower(trim(t.payment_status)) NOT IN ('refunded','refund','chargeback','cancelled','canceled','unpaid','failed') AND EXISTS(SELECT 1 FROM booking_payment_receipts WHERE booking_id=?3 AND review_status='approved' AND COALESCE(reviewed_at,created_at)>=r.created_at) AND NOT EXISTS(SELECT 1 FROM iumrah_friends_redemptions WHERE redeemer_pilgrim_id=?5 AND status<>'cancelled') AND NOT EXISTS(SELECT 1 FROM booking_tombstones WHERE booking_id=?3)";
pub const REFERRAL_REVERSE:&str="INSERT OR IGNORE INTO iumrah_friends_credit_ledger(id,pilgrim_id,amount_usd,source_type,source_id,booking_id,created_at) SELECT ?1,pilgrim_id,-abs(amount_usd),'referral_reversal',source_id,booking_id,?2 FROM iumrah_friends_credit_ledger WHERE source_type='referral_paid' AND source_id=?3 AND pilgrim_id=?4";
pub const GIFT_EARN:&str="INSERT OR IGNORE INTO iumrah_friends_credit_ledger(id,pilgrim_id,amount_usd,source_type,source_id,booking_id,created_at) SELECT ?1,r.referrer_pilgrim_id,r.reward_usd,'friend_paid',r.id,r.booking_id,?2 FROM iumrah_friends_redemptions r JOIN pilgrim_trips t ON t.booking_id=r.booking_id WHERE r.id=?3 AND r.referrer_pilgrim_id=?4 AND r.reward_status='pending' AND t.status IN ('booking_confirmed','ready_to_travel','in_trip','completed') AND lower(trim(t.payment_status)) NOT IN ('refunded','refund','chargeback','cancelled','canceled','unpaid','failed') AND EXISTS(SELECT 1 FROM booking_payment_receipts WHERE booking_id=r.booking_id AND review_status='approved') AND NOT EXISTS(SELECT 1 FROM booking_tombstones WHERE booking_id=r.booking_id)";
pub const GIFT_EARN_MARK:&str="UPDATE iumrah_friends_redemptions SET status='earned',reward_status='earned',settled_at=?1 WHERE id=?2 AND reward_status='pending' AND EXISTS(SELECT 1 FROM iumrah_friends_credit_ledger WHERE source_type='friend_paid' AND source_id=?2)";
pub const GIFT_REVERSE:&str="INSERT OR IGNORE INTO iumrah_friends_credit_ledger(id,pilgrim_id,amount_usd,source_type,source_id,booking_id,created_at) SELECT ?1,pilgrim_id,-abs(amount_usd),'friend_cancelled_reversal',source_id,booking_id,?2 FROM iumrah_friends_credit_ledger WHERE source_type='friend_paid' AND source_id=?3 AND pilgrim_id=?4";
pub const GIFT_CANCEL:&str="UPDATE iumrah_friends_redemptions SET status='cancelled',reward_status='cancelled',settled_at=?1 WHERE id=?2 AND referrer_pilgrim_id=?3 AND reward_status IN ('pending','earned')";
pub const CREDIT_RETURN: &str = "INSERT OR IGNORE INTO iumrah_friends_credit_ledger(id,pilgrim_id,amount_usd,source_type,source_id,booking_id,created_at) SELECT 'refund-'||l.id,l.pilgrim_id,-l.amount_usd,'friends_credit_return',l.id,l.booking_id,?2 FROM iumrah_friends_credit_ledger l JOIN pilgrim_trips t ON t.booking_id=l.booking_id WHERE l.booking_id=?1 AND l.source_type='friends_credit_spend' AND l.amount_usd<0 AND t.status='cancelled' AND NOT EXISTS(SELECT 1 FROM booking_payment_receipts WHERE booking_id=?1 AND review_status IN ('submitted','approved')) AND NOT EXISTS(SELECT 1 FROM booking_status_history WHERE booking_id=?1 AND lower(new_status) IN ('paid','booking_confirmed','documents_ready','ready_to_travel','in_trip','completed'))";
pub const CODE_CREATE: &str =
    "INSERT OR IGNORE INTO iumrah_referral_codes(pilgrim_id,code,created_at) VALUES(?1,?2,?3)";
pub const GIFT_CREATE:&str="INSERT OR IGNORE INTO iumrah_friends_gifts(id,gift_token,referrer_pilgrim_id,position,status,created_at) VALUES(?1,?2,?3,?4,'available',?5)";
fn s(v: &str) -> JsValue {
    JsValue::from_str(v)
}
fn n(v: u64) -> JsValue {
    JsValue::from_f64(v as f64)
}
fn st(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn amount(v: &Value) -> f64 {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|v| v.parse().ok()))
        .filter(|v| v.is_finite())
        .unwrap_or(0.)
}
fn random() -> Result<String> {
    random_token().ok_or_else(|| worker::Error::RustError("entropy unavailable".into()))
}
fn err(status: u16, code: &str) -> Result<Response> {
    Ok(Response::from_json(&json!({"ok":false,"error":code}))?.with_status(status))
}
async fn row(db: &D1Database, sql: &str, args: &[JsValue]) -> Result<Option<Value>> {
    db.prepare(sql).bind(args)?.first::<Value>(None).await
}
async fn rows(db: &D1Database, sql: &str, args: &[JsValue]) -> Result<Vec<Value>> {
    db.prepare(sql).bind(args)?.all().await?.results::<Value>()
}
async fn source(db: &D1Database, id: &str) -> Result<Option<Value>> {
    row(db, "SELECT status FROM bookings WHERE id=?1", &[s(id)]).await
}
async fn receipt(db: &D1Database, id: &str) -> Result<Option<Value>> {
    row(db,"SELECT reviewed_at,created_at FROM booking_payment_receipts WHERE booking_id=?1 AND review_status='approved' ORDER BY COALESCE(reviewed_at,created_at) ASC LIMIT 1",&[s(id)]).await
}
fn cancelled(source: Option<&Value>, trip: Option<&Value>) -> bool {
    source.is_none_or(|v| st(&v["status"]).eq_ignore_ascii_case("CANCELLED"))
        || trip.is_none_or(|v| {
            st(&v["status"]).eq_ignore_ascii_case("cancelled")
                || policy::refunded(st(&v["payment_status"]))
        })
}
async fn settle_gifts(h: &D1Database, b: &D1Database, owner: u64, now: &str) -> Result<()> {
    for g in rows(h,"SELECT id,booking_id,reward_status FROM iumrah_friends_redemptions WHERE referrer_pilgrim_id=?1 AND reward_status IN ('pending','earned') ORDER BY created_at,id",&[n(owner)]).await?{
        let id=st(&g["id"]); let bid=st(&g["booking_id"]);
        let src=source(b,bid).await?;
        let trip=row(h,"SELECT status,payment_status FROM pilgrim_trips WHERE booking_id=?1",&[s(bid)]).await?;
        if cancelled(src.as_ref(),trip.as_ref()){
            h.batch(vec![h.prepare(GIFT_REVERSE).bind(&[s(&random()?),s(now),s(id),n(owner)])?,h.prepare(GIFT_CANCEL).bind(&[s(now),s(id),n(owner)])?]).await?;
            // Existing UNIQUE(gift_id) prevents safe reuse while retaining the old
            // financial record. Do not advertise a cancelled code as available
            // until the dedicated schema migration can preserve its history.
            continue;
        }
        if g["reward_status"]=="pending"&&policy::is_paid(st(&src.as_ref().unwrap()["status"]),st(&trip.as_ref().unwrap()["status"]),st(&trip.as_ref().unwrap()["payment_status"]))&&receipt(h,bid).await?.is_some(){
            h.batch(vec![h.prepare(GIFT_EARN).bind(&[s(&random()?),s(now),s(id),n(owner)])?,h.prepare(GIFT_EARN_MARK).bind(&[s(now),s(id)])?]).await?;
        }
    }
    Ok(())
}
pub async fn reconcile(
    h: &D1Database,
    b: &D1Database,
    owner: u64,
    now: &str,
) -> Result<Vec<Value>> {
    // Reconcile unused spending on explicitly cancelled and never-paid trips.
    for t in rows(h,"SELECT DISTINCT l.booking_id FROM iumrah_friends_credit_ledger l JOIN pilgrim_trips t ON t.booking_id=l.booking_id WHERE l.pilgrim_id=?1 AND l.source_type='friends_credit_spend' AND t.status='cancelled'",&[n(owner)]).await? {
        let bid=st(&t["booking_id"]);
        if source(b,bid).await?.is_some_and(|v|st(&v["status"]).eq_ignore_ascii_case("CANCELLED")){
            h.prepare(CREDIT_RETURN).bind(&[s(bid),s(now)])?.run().await?;
        }
    }
    settle_gifts(h, b, owner, now).await?;
    let mut out = Vec::new();
    for r in rows(h, REFERRALS, &[n(owner)]).await? {
        let invitee = r["invitee_id"]
            .as_u64()
            .ok_or_else(|| worker::Error::RustError("INVALID_REFERRAL".into()))?;
        let key = invitee.to_string();
        let earned=row(h,"SELECT booking_id FROM iumrah_friends_credit_ledger WHERE source_type='referral_paid' AND source_id=?1",&[s(&key)]).await?;
        let trips = rows(h, TRIPS, &[n(invitee)]).await?;
        let mut status = "registered";
        if let Some(earned) = earned {
            let bid = st(&earned["booking_id"]);
            let trip = trips.iter().find(|t| t["booking_id"] == bid);
            let src = source(b, bid).await?;
            if cancelled(src.as_ref(), trip) {
                h.prepare(REFERRAL_REVERSE)
                    .bind(&[s(&random()?), s(now), s(&key), n(owner)])?
                    .run()
                    .await?;
            }
            status=if row(h,"SELECT id FROM iumrah_friends_credit_ledger WHERE source_type='referral_reversal' AND source_id=?1",&[s(&key)]).await?.is_some(){"cancelled"}else{"earned"};
        } else {
            let mut earlier_paid = false;
            let mut any_cancelled = false;
            let mut candidate = false;
            let mut paid_candidate = None;
            for t in &trips {
                let bid = st(&t["booking_id"]);
                let src = source(b, bid).await?;
                if cancelled(src.as_ref(), Some(t)) {
                    any_cancelled = true;
                    continue;
                }
                let src = src.unwrap();
                let approved = receipt(h, bid).await?;
                let qualifies = policy::is_paid(
                    st(&src["status"]),
                    st(&t["status"]),
                    st(&t["payment_status"]),
                );
                if qualifies {
                    if let Some(a) = approved.as_ref() {
                        let at = a["reviewed_at"]
                            .as_str()
                            .unwrap_or_else(|| st(&a["created_at"]));
                        if at < st(&r["created_at"]) {
                            earlier_paid = true;
                            continue;
                        }
                        if paid_candidate.is_none() {
                            paid_candidate = Some(bid)
                        }
                    } else if st(&t["created_at"]) < st(&r["created_at"]) {
                        earlier_paid = true;
                        continue;
                    }
                }
                candidate = true;
            }
            if earlier_paid {
                status = "ineligible"
            } else if let Some(bid) = paid_candidate {
                h.prepare(REFERRAL_EARN)
                    .bind(&[s(&random()?), n(owner), s(bid), s(now), n(invitee)])?
                    .run()
                    .await?;
                status=if row(h,"SELECT booking_id FROM iumrah_friends_credit_ledger WHERE source_type='referral_paid' AND source_id=?1",&[s(&key)]).await?.is_some(){"earned"}else{"ineligible"};
            } else if candidate {
                status = "pending"
            } else if any_cancelled {
                status = "cancelled"
            }
        }
        let name = [st(&r["first_name"]), st(&r["last_name"])]
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        out.push(json!({"id":format!("{invitee:08}"),"name":if name.is_empty(){st(&r["display_name"]).to_owned()}else{name},"status":status,"rewardUsd":r["reward_usd"],"registeredAt":r["created_at"]}));
    }
    Ok(out)
}
fn gift_code() -> Result<String> {
    // Hash the random token to hex; each byte maps
    // uniformly to the original 32-character alphabet.
    let raw = sha256_hex(&random()?);
    let alphabet = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut code = String::from("IUMG-");
    for i in 0..9 {
        let v = raw
            .get(i * 2..i * 2 + 2)
            .and_then(|x| u8::from_str_radix(x, 16).ok())
            .ok_or_else(|| worker::Error::RustError("entropy unavailable".into()))?;
        code.push(alphabet[v as usize % alphabet.len()] as char);
    }
    Ok(code)
}
async fn ensure_gifts(h: &D1Database, pid: u64, now: &str) -> Result<()> {
    for pos in 1..=3 {
        for _ in 0..5 {
            if row(
                h,
                "SELECT id FROM iumrah_friends_gifts WHERE referrer_pilgrim_id=?1 AND position=?2",
                &[n(pid), n(pos)],
            )
            .await?
            .is_some()
            {
                break;
            }
            h.prepare(GIFT_CREATE)
                .bind(&[
                    s(&format!("gift-{}", random()?)),
                    s(&gift_code()?),
                    n(pid),
                    n(pos),
                    s(now),
                ])?
                .run()
                .await?;
        }
        if row(
            h,
            "SELECT id FROM iumrah_friends_gifts WHERE referrer_pilgrim_id=?1 AND position=?2",
            &[n(pid), n(pos)],
        )
        .await?
        .is_none()
        {
            return Err(worker::Error::RustError("GIFT_CREATE_FAILED".into()));
        }
    }
    Ok(())
}
pub fn is_path(path: &str) -> bool {
    path == "/api/package/client/account/friends"
        || path
            .strip_prefix("/ref/")
            .is_some_and(|p| !p.is_empty() && !p.contains('/'))
}
fn landing(code: &str) -> Result<Response> {
    let code = code.trim().to_ascii_uppercase();
    let bytes = code.as_bytes();
    if bytes.len() != 29
        || !bytes.starts_with(b"IUMR-")
        || !bytes[5..]
            .iter()
            .all(|c| c.is_ascii_digit() || matches!(c, b'A'..=b'F'))
    {
        return Ok(Response::from_html("Invalid invitation")?.with_status(404));
    }
    let mut r = Response::from_html(format!(
        r#"<!doctype html><html lang="ru"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>iumrah Friends</title><style>body{{font:17px system-ui;margin:40px auto;padding:24px;max-width:440px;color:#111}}a{{display:block;background:#111;color:white;padding:16px;border-radius:16px;text-decoration:none;text-align:center;margin:16px 0}}code{{font-size:16px;overflow-wrap:anywhere}}small{{color:#666}}</style><h1>iumrah Friends</h1><p>Вас пригласили в iumrah. Откройте приложение, чтобы зарегистрироваться по приглашению.</p><p>Ваш код: <code>{code}</code></p><a href="iumrahapp://referral/{code}">Открыть iumrah</a><a href="https://apps.apple.com/app/id6759577859">Загрузить приложение</a><small>После установки откройте эту ссылку повторно или введите код при регистрации.</small></html>"#
    ))?;
    r.headers_mut().set(
        "content-security-policy",
        "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'",
    )?;
    r.headers_mut().set("referrer-policy", "no-referrer")?;
    r.headers_mut().set("x-content-type-options", "nosniff")?;
    r.headers_mut().set("cache-control", "no-store")?;
    r.headers_mut().set("x-robots-tag", "noindex, nofollow")?;
    Ok(r)
}
pub async fn dispatch(req: &Request, env: &Env) -> Result<Response> {
    if req.method().to_string() != "GET" {
        let mut r = err(405, "METHOD_NOT_ALLOWED")?;
        r.headers_mut().set("allow", "GET")?;
        return Ok(r);
    }
    if !crate::booking_recovery_http::fixture(env) {
        return err(503, "IDENTITY_PREVIEW_DISABLED");
    }
    let path = req.path();
    if let Some(code) = path.strip_prefix("/ref/") {
        return landing(code);
    }
    let storage = crate::storage::Storage::new(env);
    let h = storage.hotels()?;
    let b = storage.bookings()?;
    let auth = req.headers().get("authorization")?.unwrap_or_default();
    let Some(token) = bearer(&auth) else {
        return err(401, "ACCOUNT_SESSION_REQUIRED");
    };
    let hash = sha256_hex(token);
    let now = js_sys::Date::new_0()
        .to_iso_string()
        .as_string()
        .ok_or_else(|| worker::Error::RustError("clock unavailable".into()))?;
    let Some(p) = storage.account(&hash, &now).await? else {
        return err(401, "ACCOUNT_SESSION_INVALID");
    };
    let install = req.headers().get("x-iumrah-device-id")?.unwrap_or_default();
    let secret = req
        .headers()
        .get("x-iumrah-device-secret")?
        .unwrap_or_default();
    if install.is_empty() || secret.is_empty() {
        return err(428, "DEVICE_REGISTRATION_REQUIRED");
    }
    let Some(proof) = storage
        .authenticate_device(&hash, p.id, &install, &secret, &now)
        .await?
    else {
        return err(403, "DEVICE_AUTHENTICATION_FAILED");
    };
    ensure_gifts(&h, p.id, &now).await?;
    let generated = sha256_hex(&random()?);
    let code = format!(
        "IUMR-{}",
        generated
            .get(..24)
            .ok_or_else(|| worker::Error::RustError("entropy unavailable".into()))?
            .to_ascii_uppercase()
    );
    h.prepare(CODE_CREATE)
        .bind(&[n(p.id), s(&code), s(&now)])?
        .run()
        .await?;
    let Some(code) = row(
        &h,
        "SELECT code FROM iumrah_referral_codes WHERE pilgrim_id=?1",
        &[n(p.id)],
    )
    .await?
    else {
        return err(503, "REFERRAL_CODE_UNAVAILABLE");
    };
    let code = st(&code["code"]);
    let referrals = reconcile(&h, &b, p.id, &now).await?;
    let transactions=rows(&h,"SELECT id,amount_usd,source_type,created_at FROM iumrah_friends_credit_ledger WHERE pilgrim_id=?1 ORDER BY created_at DESC,id DESC LIMIT 100",&[n(p.id)]).await?;
    let balance = row(&h, crate::booking_control_http::BALANCE, &[n(p.id)])
        .await?
        .map_or(0., |v| amount(&v["n"]))
        .max(0.);
    let mut completed = 0;
    for t in rows(
        &h,
        "SELECT booking_id FROM pilgrim_trips WHERE pilgrim_id=?1 AND status='completed'",
        &[n(p.id)],
    )
    .await?
    {
        if source(&b, st(&t["booking_id"]))
            .await?
            .is_some_and(|s| s["status"] == "COMPLETED")
        {
            completed += 1
        }
    }
    let paid = referrals.iter().filter(|r| r["status"] == "earned").count();
    let tier = if completed >= 3 || paid >= 7 {
        "elite"
    } else if completed >= 1 || paid >= 3 {
        "plus"
    } else {
        "member"
    };
    let gifts=rows(&h,"SELECT g.*,r.reward_status,r.reward_usd,r.discount_usd FROM iumrah_friends_gifts g LEFT JOIN iumrah_friends_redemptions r ON r.gift_id=g.id WHERE g.referrer_pilgrim_id=?1 ORDER BY g.position",&[n(p.id)]).await?;
    let reward = |status: &str| {
        gifts
            .iter()
            .filter(|g| g["reward_status"] == status)
            .map(|g| amount(&g["reward_usd"]))
            .sum::<f64>()
            + referrals
                .iter()
                .filter(|r| r["status"] == status)
                .map(|r| amount(&r["rewardUsd"]))
                .sum::<f64>()
    };
    let checked = js_sys::Date::new_0()
        .to_iso_string()
        .as_string()
        .ok_or_else(|| worker::Error::RustError("clock unavailable".into()))?;
    if !storage
        .authenticate_device(&hash, p.id, &install, &secret, &checked)
        .await?
        .is_some_and(|v| v.session_id == proof.session_id && v.device_id == proof.device_id)
    {
        return err(403, "DEVICE_AUTHENTICATION_FAILED");
    }
    Response::from_json(
        &json!({"ok":true,"availableCreditUsd":balance,"pendingRewardsUsd":reward("pending"),"earnedRewardsUsd":reward("earned"),"invitation":{"code":code,"url":format!("{ORIGIN}/ref/{code}")},"referrals":referrals,"completedTrips":completed,"paidReferrals":paid,"tier":tier,"transactions":transactions.iter().map(|t|json!({"id":t["id"],"amountUsd":t["amount_usd"],"type":t["source_type"],"createdAt":t["created_at"]})).collect::<Vec<_>>(),"gifts":gifts.iter().map(|g|json!({"id":g["id"],"code":g["gift_token"],"position":g["position"],"status":g["status"],"redeemedBookingID":g["redeemed_booking_id"],"rewardStatus":g["reward_status"],"rewardUsd":g["reward_usd"].as_f64().unwrap_or(100.),"discountUsd":g["discount_usd"].as_f64().unwrap_or(100.),"createdAt":g["created_at"],"redeemedAt":g["redeemed_at"]})).collect::<Vec<_>>()}),
    )
}
