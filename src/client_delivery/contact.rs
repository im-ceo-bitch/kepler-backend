//! Confirmed contacts only. Recheck booking, recipient and trip immediately
//! before delivery. Reuse existing provider idempotency keys during cutover.
use super::*;
use provider::send;

const ENQUEUE_SMS: &str = r#"INSERT OR IGNORE INTO booking_sms_jobs_v2
 (booking_id,status,phone,message,request_id,created_at,next_attempt_at)
 SELECT ?1,?2,?3,?4,?5,?6,?6 WHERE NOT EXISTS(SELECT 1 FROM booking_sms_delivery
 WHERE booking_id=?1 AND status=?2 AND phone=?3 AND result IN ('accepted','unknown','sending'))"#;
const EXPIRE_SMS: &str = r#"UPDATE booking_sms_jobs_v2 SET state='expired',lease_token=NULL,lease_until=NULL WHERE state='pending'
 AND (created_at<?1 OR attempts>=8) AND (lease_until IS NULL OR lease_until<?2)"#;
const SMS_DUE: &str = r#"SELECT booking_id,status,phone FROM booking_sms_jobs_v2
 WHERE state='pending' AND next_attempt_at<=?1 AND (lease_until IS NULL OR lease_until<?1)
 ORDER BY next_attempt_at,booking_id LIMIT 10"#;
const SMS_CLAIM: &str = r#"UPDATE booking_sms_jobs_v2 SET lease_token=?4,lease_until=?5,attempts=attempts+1
 WHERE booking_id=?1 AND status=?2 AND phone=?3 AND state='pending' AND attempts<8 AND next_attempt_at<=?6
 AND (lease_until IS NULL OR lease_until<?6) RETURNING *"#;
const SMS_RECEIPT: &str = r#"INSERT INTO booking_sms_delivery(booking_id,status,phone,result,provider_id,updated_at)
 SELECT booking_id,status,phone,?5,?6,?7 FROM booking_sms_jobs_v2 WHERE booking_id=?1 AND status=?2 AND phone=?3
 AND lease_token=?4 AND ?5 IN ('accepted','rejected')
 ON CONFLICT(booking_id,status,phone) DO UPDATE SET result=excluded.result,provider_id=excluded.provider_id,updated_at=excluded.updated_at"#;
const SMS_FINISH: &str = r#"UPDATE booking_sms_jobs_v2 SET state=?5,provider_id=NULLIF(?6,''),last_error=NULLIF(?7,''),
 next_attempt_at=?8,lease_token=NULL,lease_until=NULL WHERE booking_id=?1 AND status=?2 AND phone=?3 AND lease_token=?4"#;
const EMAIL_DUE: &str = r#"SELECT s.booking_id,s.email,s.locale,t.status,t.booking_number
 FROM iumrah_booking_email_subscriptions s JOIN pilgrim_trips t ON t.booking_id=s.booking_id
 WHERE (s.lease_until IS NULL OR s.lease_until<?1) AND NOT EXISTS(SELECT 1 FROM booking_tombstones d WHERE d.booking_id=s.booking_id)
 AND COALESCE(s.last_sent_status,'')<>CASE lower(t.status)
 WHEN 'availability_check' THEN 'checking' WHEN 'payment_pending' THEN 'available'
 WHEN 'booking_confirmed' THEN 'paid' WHEN 'ready_to_travel' THEN 'ready'
 WHEN 'in_trip' THEN 'traveling' WHEN 'completed' THEN 'completed' WHEN 'cancelled' THEN 'cancelled' ELSE '' END
 ORDER BY COALESCE(s.lease_until,s.last_sent_at,s.verified_at),s.booking_id LIMIT 10"#;
const EMAIL_CLAIM: &str = r#"UPDATE iumrah_booking_email_subscriptions SET lease_token=?1,lease_until=?2
 WHERE booking_id=?3 AND email=?4 AND (lease_until IS NULL OR lease_until<?5)
 AND (last_sent_status IS NULL OR last_sent_status<>?6)
 AND EXISTS(SELECT 1 FROM pilgrim_trips WHERE booking_id=?3 AND status=?7)
 AND NOT EXISTS(SELECT 1 FROM booking_tombstones WHERE booking_id=?3) RETURNING booking_id"#;
const EMAIL_FINISH: &str = r#"UPDATE iumrah_booking_email_subscriptions
 SET last_sent_status=CASE WHEN ?3='' THEN ?4 ELSE last_sent_status END,
 last_sent_at=CASE WHEN ?3='' THEN ?5 ELSE last_sent_at END,
 last_error=NULLIF(?3,''), lease_until=NULLIF(?6,''), lease_token=NULL
 WHERE booking_id=?1 AND lease_token=?2 AND email=?7"#;

fn stage(status: &str) -> Option<&'static str> {
    Some(match status {
        "availability_check" => "checking",
        "payment_pending" => "available",
        "booking_confirmed" => "paid",
        "ready_to_travel" => "ready",
        "in_trip" => "traveling",
        "completed" => "completed",
        "cancelled" => "cancelled",
        _ => return None,
    })
}
fn url(id: &str) -> String {
    let encoded: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
    format!("https://iumrah.app/booking/{encoded}")
}
fn esc(x: &str) -> String {
    x.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn verified_phone(b: &Value) -> Option<&str> {
    let p = &b["payload"]["pilgrimProfile"];
    let phone = f(p, "phone");
    (!f(p, "phoneVerifiedAt").is_empty()
        && phone.len() == 13
        && phone.starts_with("+998")
        && phone[1..].bytes().all(|v| v.is_ascii_digit()))
    .then_some(phone)
}
fn stamp(value: &Value) -> String {
    match value {
        Value::String(s) => s.chars().take(100).collect(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}
fn fallback<'a>(a: &'a str, b: &'a str) -> &'a str {
    if a.trim().is_empty() {
        b
    } else {
        a
    }
}
fn usd(cents: i64) -> String {
    format!("USD {}.{:02}", cents / 100, cents % 100)
}

fn mail(copy: &Value, booking: &Value, sub: &Value, stage: &str) -> Value {
    let id = f(booking, "id");
    let lang = locale(f(sub, "locale"));
    let c = &copy["mail"][lang];
    let labels = &copy["details"][lang];
    let terminal = &copy["terminal"][lang];
    let (heading, body) = match stage {
        "checking" => (f(c, "head"), f(c, "intro")),
        "completed" | "cancelled" => (f(terminal, stage), f(terminal, &format!("{stage}Body"))),
        _ => (f(c, stage), f(c, &format!("{stage}Body"))),
    };
    let number = sub["booking_number"]
        .as_u64()
        .map(|n| format!("#{n:04}"))
        .unwrap_or_else(|| id.to_owned());
    let p = &booking["payload"];
    let data = if p["booking"].is_object() {
        &p["booking"]
    } else {
        p
    };
    let profile = if data["pilgrimProfile"].is_object() {
        &data["pilgrimProfile"]
    } else {
        &p["pilgrimProfile"]
    };
    let name = format!("{} {}", f(profile, "firstName"), f(profile, "lastName"));
    let plan = f(data, "planId");
    let plan = fallback(
        f(&copy["planNames"][&plan.to_ascii_lowercase()], lang),
        plan,
    );
    let mut lines = vec![heading.into(), body.into()];
    let mut cells = String::new();
    let mut add = |label: &str, value: &str| {
        if label.is_empty() || value.trim().is_empty() {
            return;
        }
        let safe: String = value
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(260)
            .collect();
        lines.push(format!("{label}  {safe}"));
        cells.push_str(&format!(r#"<tr><td style="color:#67676b;padding:9px 8px 9px 0">{}</td><td align="right" style="padding:9px 0;font-weight:600">{}</td></tr>"#,esc(label),esc(&safe)));
    };
    add(f(labels, "bookingStage"), &number);
    add(f(c, "guest"), name.trim());
    add(f(c, "package"), plan);
    add(
        f(labels, "dates"),
        &format!("{} → {}", f(booking, "start_date"), f(booking, "end_date")),
    );
    if let Some(n) = data["stay"]["totalNights"].as_u64() {
        add(
            f(labels, "duration"),
            &format!(
                "{} {}",
                n,
                f(labels, if n == 1 { "night" } else { "nights" })
            ),
        )
    }
    add(f(c, "people"), &stamp(&booking["traveler_count"]));
    let total = booking["total_cents"].as_i64().unwrap_or_default();
    if total > 0 {
        add(f(c, "total"), &usd(total));
        let count = booking["traveler_count"].as_i64().unwrap_or_default();
        if count > 0 {
            add(f(c, "per"), &usd(total / count))
        }
    }
    add(f(c, "hotelM"), f(booking, "makkah_hotel"));
    add(f(c, "hotelD"), f(booking, "madinah_hotel"));
    add(f(c, "flight"), f(booking, "flight_name"));
    let trace = &data["generatorTrace"];
    for direction in ["outbound", "inbound"] {
        let leg = &trace[direction];
        let parts = [
            "airline",
            "flightNumbers",
            "origin",
            "destination",
            "departureAt",
            "arrivalAt",
        ]
        .iter()
        .map(|key| f(leg, key))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
        add(f(labels, direction), &parts.join(" · "));
    }
    for (key, h) in [("makkahHotel", "hotelM"), ("madinahHotel", "hotelD")] {
        add(
            &format!("{} · {}", f(c, h), f(&copy["roomTitle"], lang)),
            f(&trace[key], "roomName"),
        );
    }
    if let Some(services) = data["includedServices"].as_array() {
        let included = services
            .iter()
            .filter_map(|v| v.as_str())
            .map(|k| f(&copy["serviceLabels"][k], lang))
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>();
        add(f(&copy["serviceTitle"], lang), &included.join(", "));
    }
    let notice = if stage == "checking" {
        format!(
            "{} {} {}",
            f(c, "noPay"),
            f(c, "nextBody"),
            f(labels, "initialPrice")
        )
    } else {
        String::new()
    };
    let link = url(id);
    let view = f(c, "view");
    lines.extend([
        notice.clone(),
        format!("{view}  {link}"),
        "support@iumrah.app".into(),
    ]);
    let html = format!(
        r#"<!doctype html><html lang="{lang}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"></head><body style="margin:0;background:#f3f3f6;font:15px -apple-system,Arial,sans-serif;color:#111"><div style="margin:24px auto;max-width:552px;background:white;padding:28px;border-radius:28px"><div style="font-size:24px;font-weight:800;letter-spacing:-1px">iumrah</div><h1 style="font-size:26px;line-height:1.15;letter-spacing:-.6px">{}</h1><p style="line-height:1.5">{}</p><table width="100%" role="presentation" cellspacing="0" style="font-size:14px;border-top:1px solid #ddd;border-bottom:1px solid #ddd">{cells}</table><p style="color:#555;line-height:1.5">{}</p><a style="display:block;text-align:center;color:#fff;background:#111;font-weight:600;border-radius:40px;padding:16px;text-decoration:none" href="{link}">{}</a><p style="text-align:center"><a style="color:#555" href="mailto:support@iumrah.app">support@iumrah.app</a></p></div></body></html>"#,
        esc(heading),
        esc(body),
        esc(&notice),
        esc(view)
    );
    json!({"subject":format!("iumrah · {heading} · {number}"),"html":html,"text":lines.join("\n\n")})
}

impl Outbox<'_> {
    pub(super) async fn enqueue_sms(&self, b: &Value, trip: &Value) -> Result<bool> {
        let Some(phone) = verified_phone(b) else {
            return Ok(true);
        };
        let Some(n) = trip["booking_number"].as_u64() else {
            return Ok(false);
        };
        let status = f(trip, "status");
        let id = f(b, "id");
        let mut text = f(&self.copy["sms"], status).to_owned();
        if text.is_empty() {
            return Ok(false);
        }
        if status == "availability_check" {
            let (intro, unit, label) = match locale(f(b, "lang")) {
                "uz-cyrl" => ("Брон яратилди. Мавжудлик текширилмоқда.", "тун", "Алоқа"),
                "uz" => ("Bron yaratildi. Mavjudlik tekshirilmoqda.", "tun", "Aloqa"),
                "en" => (
                    "Booking created. Checking availability.",
                    "nights",
                    "Support",
                ),
                _ => ("Бронирование создано. Проверяем наличие.", "ночей", "Связь"),
            };
            let nights = b["payload"]["stay"]["totalNights"]
                .as_u64()
                .filter(|x| *x > 0)
                .map(|x| format!(" {x} {unit}."))
                .unwrap_or_default();
            let support = setting(self.env, "BOOKING_SUPPORT_PHONE_UZ");
            text = format!(
                "{intro}{nights} {label}: {}.",
                fallback(&support, "+998508898845")
            );
        } else if locale(f(b, "lang")) != "ru" {
            text = f(&self.copy["labels"][locale(f(b, "lang"))], status).to_owned()
        }
        let message = format!("iumrah. №{n:04}. {text} {}", url(id));
        let key = stable_id(
            &json!(["iumrah-sms-v2", id, status, phone]).to_string(),
            false,
        );
        run(
            &self.hotels,
            ENQUEUE_SMS,
            &[id, status, phone, &message, &key, &iso(now()?)],
        )
        .await?;
        Ok(true)
    }
    pub(super) async fn sms(&self) -> Result<()> {
        let secret = setting(self.env, "DEVSMS_API_TOKEN");
        if secret.is_empty() {
            return Ok(());
        }
        let db = &self.hotels;
        let t = now()?;
        run(db, EXPIRE_SMS, &[&after(t, -7 * 1440), &iso(t)]).await?;
        for item in rows(db, SMS_DUE, &[&iso(t)]).await? {
            let t = now()?;
            let lease = uuid()?;
            let id = f(&item, "booking_id");
            let status = f(&item, "status");
            let phone = f(&item, "phone");
            let Some(job) = one(
                db,
                SMS_CLAIM,
                &[id, status, phone, &lease, &after(t, 2), &iso(t)],
            )
            .await?
            else {
                continue;
            };
            let mut result = "skipped";
            let mut error = String::new();
            let mut provider = String::new();
            if let (Some(b), Some(trip)) = (self.booking(id).await?, self.trip(id).await?) {
                if verified_phone(&b) == Some(phone) && f(&trip, "status") == status {
                    let reply = send(
                        "https://devsms.uz/api/v1/sms",
                        &[
                            ("authorization", &format!("Bearer {secret}")),
                            ("idempotency-key", f(&job, "request_id")),
                        ],
                        &json!({"phone":&phone[1..],"message":job["message"]}),
                    )
                    .await;
                    result = if reply.ok() && reply.1["success"] == true {
                        if reply.1["data"]["status"] == "failed" {
                            "rejected"
                        } else {
                            "accepted"
                        }
                    } else if reply.retry() || reply.ok() && reply.1.is_null() {
                        "pending"
                    } else {
                        "rejected"
                    };
                    provider = ["/data/id", "/data/sms_id", "/meta/sms_id"]
                        .iter()
                        .filter_map(|key| reply.1.pointer(key))
                        .map(stamp)
                        .find(|v| !v.is_empty())
                        .unwrap_or_default();
                    if result != "accepted" {
                        error = format!("DEVSMS_{}", reply.0)
                    }
                }
            }
            let retry_at = next(t, job["attempts"].as_u64().unwrap_or(1).saturating_sub(1));
            db.batch(vec![
                q(
                    db,
                    SMS_RECEIPT,
                    &[id, status, phone, &lease, result, &provider, &iso(t)],
                )?,
                q(
                    db,
                    SMS_FINISH,
                    &[
                        id, status, phone, &lease, result, &provider, &error, &retry_at,
                    ],
                )?,
            ])
            .await?;
        }
        Ok(())
    }
    pub(super) async fn email(&self) -> Result<()> {
        let secret = setting(self.env, "RESEND_API_KEY");
        if secret.is_empty() {
            return Ok(());
        }
        let db = &self.hotels;
        let from = setting(self.env, "ACCOUNT_EMAIL_FROM");
        let reply = setting(self.env, "ACCOUNT_EMAIL_REPLY_TO");
        for sub in rows(db, EMAIL_DUE, &[&iso(now()?)]).await? {
            let t = now()?;
            let id = f(&sub, "booking_id");
            let email = f(&sub, "email");
            let status = f(&sub, "status");
            let Some(stage) = stage(status) else { continue };
            let lease = uuid()?;
            if one(
                db,
                EMAIL_CLAIM,
                &[&lease, &after(t, 3), id, email, &iso(t), stage, status],
            )
            .await?
            .is_none()
            {
                continue;
            }
            let mut error = "RECIPIENT_UNVERIFIED".to_owned();
            let mut delay = 60;
            if let Some(booking) = self.booking(id).await? {
                let profile = &booking["payload"]["pilgrimProfile"];
                if !f(profile, "emailVerifiedAt").is_empty()
                    && email.eq_ignore_ascii_case(f(profile, "email"))
                    && email.is_ascii()
                    && !email
                        .bytes()
                        .any(|c| c.is_ascii_control() || c.is_ascii_whitespace())
                {
                    let mut message = mail(&self.copy, &booking, &sub, stage);
                    message["from"] = json!(format!(
                        "iumrah <{}>",
                        fallback(&from, "security@iumrah.app")
                    ));
                    message["reply_to"] = json!(fallback(&reply, "support@iumrah.app"));
                    message["to"] = json!([email]);
                    let key = format!("iumrah-{id}-{stage}-{email}")
                        .chars()
                        .take(255)
                        .collect::<String>();
                    let r = send(
                        "https://api.resend.com/emails",
                        &[
                            ("authorization", &format!("Bearer {secret}")),
                            ("idempotency-key", &key),
                        ],
                        &message,
                    )
                    .await;
                    if r.ok() {
                        error.clear()
                    } else {
                        error = format!("EMAIL_SEND_{}", r.0);
                        if r.retry() {
                            delay = 5
                        }
                    }
                }
            }
            let next = if error.is_empty() {
                String::new()
            } else {
                after(t, delay)
            };
            run(
                db,
                EMAIL_FINISH,
                &[id, &lease, &error, stage, &iso(t), &next, email],
            )
            .await?;
        }
        Ok(())
    }
}
