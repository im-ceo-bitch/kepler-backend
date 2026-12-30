//! Telegram Web App API for linked trips. Verify the signed initData before any
//! D1 reads, then dispatch narrowly scoped requests to the same Rust handlers
//! used by iOS. Credentials never travel to the Mini App or an external URL.
use super::*;
use kepler_identity::{client_care::valid_key, secret_eq};
use std::collections::BTreeMap;
const BASE: &str = "/telegram/mini/";
pub(crate) fn is_path(path: &str) -> bool {
    matches!(
        path.strip_prefix(BASE),
        Some(
            "storefront"
                | "bootstrap"
                | "snapshot"
                | "hotel"
                | "hotels"
                | "action"
                | "trip-action"
                | "document"
                | "care/bot"
                | "care/messages"
                | "care/call"
                | "care/send"
                | "care/attachment"
                | "care/photo"
        )
    )
}

fn verify(raw: &str, token: &str, now: i64) -> Option<(String, Value)> {
    if raw.is_empty() || raw.len() > 8192 {
        return None;
    }
    let mut p = BTreeMap::<String, String>::new();
    for (name, value) in url::form_urlencoded::parse(raw.as_bytes()) {
        if !valid_key(&name)
            || value.contains(['\n', '\r'])
            || p.insert(name.into_owned(), value.into_owned()).is_some()
        {
            return None;
        }
    }
    let sig = p.remove("hash")?;
    let body = p
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut seed = Hmac::<Sha256>::new_from_slice(b"WebAppData").ok()?;
    seed.update(token.as_bytes());
    let mut mac = Hmac::<Sha256>::new_from_slice(&seed.finalize().into_bytes()).ok()?;
    mac.update(body.as_bytes());
    if !secret_eq(&format!("{:x}", mac.finalize().into_bytes()), &sig) {
        return None;
    }
    let issued = p.get("auth_date")?.parse::<i64>().ok()?;
    if issued < now - 3600 || issued > now + 60 {
        return None;
    }
    let user: Value = serde_json::from_str(p.get("user")?).ok()?;
    let uid = user["id"].as_u64().filter(|v| *v > 0 && *v < (1 << 53))?;
    Some((uid.to_string(), user))
}

struct Linked<'a> {
    env: &'a Env,
    id: &'a str,
    credential: String,
    origin: &'a str,
}

async fn authorize(env: &Env, row: &Value) -> Result<Option<String>> {
    let id = field(row, "booking_id");
    if !quote::valid_booking_id(id) {
        return Ok(None);
    }
    let Some(k) = key(env) else { return Ok(None) };
    let Some(c) = open(&k, row).await else {
        return Ok(None);
    };
    let store = Storage::new(env);
    if !valid(&store, id, &c).await?
        || store
            .hotels()?
            .prepare(crate::booking_identity::TOMBSTONE)
            .bind(&[s(id)])?
            .first::<Value>(None)
            .await?
            .is_some()
    {
        return Ok(None);
    }
    Ok(Some(c))
}
fn lifecycle(t: &Value) -> Value {
    let (kind, title, deadline, base, seconds) =
        match field(t, "status").to_ascii_uppercase().as_str() {
            "NEW" | "AVAILABILITY_CHECK" => (
                "availability",
                "Проверка наличия",
                "availabilityDeadlineAt",
                "availabilityStartedAt",
                21600,
            ),
            "PAYMENT_PENDING"
                if matches!(
                    field(t, "paymentStatus").to_ascii_lowercase().as_str(),
                    "receipt_submitted" | "submitted" | "review" | "checking"
                ) && !t["paymentReceivedAt"].is_null() =>
            {
                (
                    "payment_confirmation",
                    "Проверка оплаты",
                    "paymentConfirmationDeadlineAt",
                    "paymentReceivedAt",
                    600,
                )
            }
            "PAYMENT_PENDING" => (
                "price_lock",
                "Цена зафиксирована",
                "priceLockExpiresAt",
                "priceLockStartedAt",
                1800,
            ),
            "PAID" | "BOOKING_CONFIRMED" => (
                "documents",
                "Подготовка документов",
                "documentsDeadlineAt",
                "documentsStartedAt",
                86400,
            ),
            _ => return json!({"kind":"none","deadlineAt":null,"title":""}),
        };
    let end = if t[deadline].is_string() {
        t[deadline].clone()
    } else {
        let start = field(t, base);
        let start = if start.is_empty() {
            field(
                t,
                if kind == "availability" {
                    "createdAt"
                } else {
                    "updatedAt"
                },
            )
        } else {
            start
        };
        json!(chrono::DateTime::parse_from_rfc3339(start)
            .ok()
            .and_then(|t| t.checked_add_signed(chrono::Duration::seconds(seconds)))
            .map(|v| v
                .to_utc()
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)))
    };
    json!({"kind":kind,"deadlineAt":end,"title":title})
}
impl Linked<'_> {
    fn trip(&self, suffix: &str) -> String {
        format!("/api/catalog/hotels/client/trips/{}{suffix}", self.id)
    }
    fn chat(&self, suffix: &str) -> String {
        let scope = if self.credential.starts_with("a:") {
            "account"
        } else {
            self.id
        };
        format!("/api/catalog/hotels/client/chats/{scope}/{suffix}")
    }
    // This URL is used for constructing a Request object only. No fetch or
    // arbitrary path dispatch is allowed.
    async fn send(
        &self,
        path: &str,
        method: Method,
        body: Option<JsValue>,
        mime: &str,
        payment: &str,
    ) -> Result<Response> {
        let headers = worker::Headers::new();
        if let Some(v) = self.credential.strip_prefix("a:") {
            headers.set("authorization", &format!("Bearer {v}"))?
        } else {
            headers.set(
                "x-booking-token",
                self.credential
                    .strip_prefix("b:")
                    .unwrap_or(&self.credential),
            )?
        }
        if !mime.is_empty() {
            headers.set("content-type", mime)?
        }
        if !payment.is_empty() {
            headers.set("x-payment-method", payment)?
        }
        let mut init = RequestInit::new();
        init.with_headers(headers)
            .with_redirect(RequestRedirect::Manual)
            .with_method(method)
            .with_body(body);
        let r = Request::new_with_init(&format!("{}{path}", self.origin), &init)?;
        if crate::booking_checkout_http::is_path(&r.path()) {
            return crate::booking_checkout_http::dispatch(r, self.env).await;
        }
        if crate::client_care_http::is_path(&r.path()) {
            return crate::client_care_http::dispatch(r, self.env).await;
        }
        if crate::hotel_trip_http::is_path(&r.path()) {
            return crate::hotel_trip_http::dispatch(&r, self.env).await;
        }
        if crate::trip_security_http::is_path(&r.path()) {
            return crate::trip_security_http::dispatch(r, self.env).await;
        }
        if crate::itinerary_http::is_path(&r.path()) {
            return crate::itinerary_http::dispatch(&r, self.env).await;
        }
        if crate::booking_control_http::is_path(&r.path(), &r.method().to_string()) {
            return crate::booking_control_http::dispatch(r, self.env).await;
        }
        if crate::hotel_http::is_path(&r.path()) {
            return crate::hotel_http::dispatch(r, self.env).await;
        }
        fail(404, "NOT_FOUND")
    }
    async fn get(&self, p: &str) -> Result<Response> {
        self.send(p, Method::Get, None, "", "").await
    }
    async fn optional(&self, p: &str) -> Value {
        match self.get(p).await {
            Ok(mut r) if r.status_code() == 200 => r.json().await.unwrap_or(Value::Null),
            _ => Value::Null,
        }
    }
    async fn care(&self) -> Value {
        let team = self.optional("/api/catalog/hotels/team").await;
        team["members"]
            .as_array()
            .and_then(|a| a.iter().find(|m| m["isOwner"] == true).or(a.first()))
            .cloned()
            .unwrap_or(Value::Null)
    }
    async fn bundle(&self) -> Option<Value> {
        let detail = self.optional(&self.trip("")).await;
        if detail["trip"]["bookingID"] != self.id || !detail["booking"].is_object() {
            return None;
        }
        let t = &detail["trip"];
        let reference = t["bookingDisplayNumber"]
            .as_str()
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .or_else(|| t["bookingNumber"].as_i64().map(|n| format!("#{n:04}")))
            .unwrap_or_else(|| self.id.to_owned());
        let mut booking = detail["booking"].clone();
        booking["id"] = json!(self.id);
        booking["bookingDisplayNumber"] = t["bookingDisplayNumber"].clone();
        let checkout = self.optional(&self.trip("/checkout")).await;
        let security = self.optional(&self.trip("/security")).await;
        let plan = self.optional(&self.trip("/itinerary")).await;
        let mut hotels = json!({"makkah":null,"madinah":null});
        for (city, k) in [
            ("makkah", "hotelSelection"),
            ("madinah", "madinahHotelSelection"),
        ] {
            let hid = field(&booking[k], "hotelId");
            if valid_key(hid) {
                hotels[city] = self.optional(&format!("/api/catalog/hotels/{hid}")).await
            }
        }
        Some(
            json!({"reference":reference,"booking":booking,"trip":t,"lifecycle":lifecycle(t),
            "guide":detail["assignment"]["guide"],"checkout":checkout,"itinerary":plan["items"].as_array().cloned().unwrap_or_default(),
            "security":security["confirmation"],"hotelDetails":hotels}),
        )
    }
    async fn perform(&self, op: &str, b: &Value, token: &str, uid: &str) -> Result<Response> {
        let action = field(b, "action");
        match op {
            "snapshot" => {
                let Some(bundle) = self.bundle().await else {
                    return fail(403, "BOOKING_ACCESS_UNAVAILABLE");
                };
                let label = notices::message(
                    self.id,
                    &field(&bundle["trip"], "status").to_ascii_uppercase(),
                    "ru",
                )
                .unwrap_or_default();
                Response::from_json(
                    &json!({"ok":true,"reference":bundle["reference"],"trip":bundle["trip"],"lifecycle":bundle["lifecycle"],"copy":{"body":label,"title":bundle["lifecycle"]["title"]}}),
                )
            }
            "care/messages" => {
                let r = self.get(&self.chat("messages")).await?;
                if r.status_code() == 200 {
                    let _ = self
                        .send(
                            &self.chat("read"),
                            Method::Post,
                            Some(s("{}")),
                            "application/json",
                            "",
                        )
                        .await;
                }
                Ok(r)
            }
            "care/send" => {
                let Some(mid) = crate::active_sale_crypto::uuid() else {
                    return fail(503, "ENTROPY_UNAVAILABLE");
                };
                let payload = json!({"body":field(b,"message").trim(),"clientMessageID":mid});
                self.send(
                    &self.chat("messages"),
                    Method::Post,
                    Some(s(&payload.to_string())),
                    "application/json",
                    "",
                )
                .await
            }
            "care/call" => {
                let profile = self.care().await;
                let phone = ["phoneUZ", "phone"]
                    .iter()
                    .map(|k| {
                        field(&profile, k)
                            .chars()
                            .filter(|c| c.is_ascii_digit() || *c == '+')
                            .collect::<String>()
                    })
                    .find(|s| (7..=18).contains(&s.len()))
                    .unwrap_or_else(|| "+998508898845".into());
                if api(
                    token,
                    "sendContact",
                    json!({"chat_id":uid,"phone_number":phone,"first_name":"iumrah Care"}),
                )
                .await
                .is_err()
                {
                    return fail(502, "CARE_CALL_CONTACT_FAILED");
                }
                Response::from_json(&json!({"ok":true,"phone":phone,"deliveredToTelegram":true}))
            }
            "care/attachment" => {
                let raw = field(b, "path");
                let Some(u) = url::Url::parse(self.origin)
                    .ok()
                    .and_then(|u| u.join(raw).ok())
                else {
                    return fail(400, "INVALID_ATTACHMENT");
                };
                if u.query().is_some()
                    || !u
                        .path()
                        .strip_prefix(&self.chat("media/"))
                        .is_some_and(valid_key)
                {
                    return fail(400, "INVALID_ATTACHMENT");
                }
                self.get(u.path()).await
            }
            "care/photo" | "trip-action" => {
                let pos = b["position"].as_u64().filter(|n| (1..=9).contains(n));
                if op != "care/photo" && action == "traveler" {
                    let Some(n) = pos else {
                        return fail(400, "INVALID_TRAVELER");
                    };
                    if !b["fields"].is_object() {
                        return fail(400, "INVALID_TRAVELER");
                    }
                    return self
                        .send(
                            &self.trip(&format!("/travelers/{n}")),
                            Method::Put,
                            Some(s(&b["fields"].to_string())),
                            "application/json",
                            "",
                        )
                        .await;
                }
                let (target, payment) = if op == "care/photo" {
                    (self.chat("attachments"), "")
                } else if action == "passport" {
                    let Some(n) = pos else {
                        return fail(400, "INVALID_TRAVELER");
                    };
                    (self.trip(&format!("/travelers/{n}/passport")), "")
                } else if action == "receipt"
                    && matches!(
                        field(b, "paymentMethod"),
                        "visa" | "humo" | "payme" | "other"
                    )
                {
                    (self.trip("/receipt"), field(b, "paymentMethod"))
                } else {
                    return fail(400, "INVALID_ACTION");
                };
                let source = field(b, "dataBase64").rsplit(',').next().unwrap_or("");
                let Some(bytes) = decode(source, 7_500_000)
                    .filter(|v| v.starts_with(&[255, 216, 255]) && v.ends_with(&[255, 217]))
                else {
                    return fail(415, "IMAGE_REQUIRED");
                };
                self.send(
                    &target,
                    Method::Post,
                    Some(js_sys::Uint8Array::from(bytes.as_slice()).into()),
                    "image/jpeg",
                    payment,
                )
                .await
            }
            "document" => {
                let id = field(b, "documentId");
                if !valid_key(id) {
                    return fail(400, "INVALID_DOCUMENT");
                }
                let path = match field(b, "mediaKind") {
                    "payment-qr" => self.trip("/payme-qr"),
                    "receipt" => self.trip(&format!("/receipts/{id}")),
                    _ => self.trip(&format!("/documents/{id}")),
                };
                let mut r = self.get(&path).await?;
                r.headers_mut().set("content-disposition", "attachment")?;
                r.headers_mut().set("x-content-type-options", "nosniff")?;
                Ok(r)
            }
            "hotels" => {
                let city = match field(b, "role") {
                    "makkah" => "Makkah",
                    "madinah" => "Madinah",
                    _ => return fail(400, "INVALID_HOTEL_ROLE"),
                };
                self.get(&format!("/api/catalog/hotels?city={city}")).await
            }
            "hotel" => {
                let id = field(b, "hotelId");
                if !valid_key(id) {
                    return fail(400, "INVALID_HOTEL");
                }
                let h = self.optional(&format!("/api/catalog/hotels/{id}")).await;
                if !h["hotel"].is_object() {
                    return fail(404, "HOTEL_NOT_FOUND");
                }
                let rooms = self
                    .optional(&format!("/api/package/hotel/{id}/room-categories"))
                    .await;
                Response::from_json(
                    &json!({"ok":true,"hotel":h["hotel"],"categories":rooms["categories"].as_array().cloned().unwrap_or_default()}),
                )
            }
            "action" => {
                let (method, path, data) = match action {
                    "delete" => (
                        Method::Delete,
                        format!("/api/catalog/hotels/client/bookings/{}", self.id),
                        None,
                    ),
                    "contacts" | "customization" | "hotel" => {
                        let suffix = match action {
                            "contacts" => "/contact",
                            "customization" => "/customization",
                            _ => "",
                        };
                        let mut data = json!({});
                        for k in match action {
                            "contacts" => &["telegram", "whatsapp"][..],
                            "customization" => &["ziyaratMakkah", "ziyaratMadinah", "esim"][..],
                            _ => &["role", "hotelId", "roomId", "categoryId"][..],
                        } {
                            if let Some(value) = b["payload"].get(k) {
                                data[k] = value.clone()
                            }
                        }
                        (
                            Method::Patch,
                            format!("/api/package/booking/{}{suffix}", self.id),
                            Some(s(&data.to_string())),
                        )
                    }
                    _ => return fail(400, "UNSUPPORTED_ACTION"),
                };
                let mut r = self
                    .send(&path, method, data, "application/json", "")
                    .await?;
                if !(200..300).contains(&r.status_code()) {
                    return Ok(r);
                }
                if action == "delete" {
                    self.env.d1("BOOKINGS_DB")?.prepare("DELETE FROM telegram_mini_credentials WHERE telegram_user_id=? AND booking_id=?").bind(&[s(uid),s(self.id)])?.run().await?;
                }
                Response::from_json(&json!({"ok":true,"result":r.json::<Value>().await?}))
            }
            _ => fail(404, "NOT_FOUND"),
        }
    }
}

pub(crate) async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    if req.method() != Method::Post {
        return fail(405, "METHOD_NOT_ALLOWED");
    }
    let path = req.path();
    let op = path.strip_prefix(BASE).unwrap_or("");
    let origin = req.url()?.origin().ascii_serialization();
    let local = matches!(
        req.url()?.host_str(),
        Some("localhost" | "127.0.0.1" | "[::1]")
    ) && env
        .var("KEPLER_IOS_FIXTURE_MODE")
        .is_ok_and(|v| v.to_string() == "local-fixtures-v1");
    let Some(token) = bot_token(env, local) else {
        return fail(503, "TELEGRAM_BOT_NOT_CONFIGURED");
    };
    let limit = if matches!(op, "trip-action" | "care/photo") {
        11_000_000
    } else if op == "storefront" {
        180000
    } else {
        65536
    };
    let b = match read_body(&mut req, limit).await? {
        Ok(v) => v,
        Err(r) => return Ok(r),
    };
    let Some((uid, user)) = verify(field(&b, "initData"), &token, quote::clock()?.0.timestamp())
    else {
        return fail(401, "TELEGRAM_AUTH_FAILED");
    };
    if op == "storefront" {
        return storefront::dispatch(&req, env, &user, &b, local).await;
    }
    if op == "care/bot" {
        let Some(name) = username(env, &token, local).await else {
            return fail(503, "BOT_UNAVAILABLE");
        };
        return Response::from_json(&json!({"url":format!("https://t.me/{name}")}));
    }
    let db = env.d1("BOOKINGS_DB")?;
    let id = field(&b, "bookingId");
    if op != "bootstrap" && !quote::valid_booking_id(id) {
        return fail(400, "INVALID_BOOKING");
    }
    let rows=db.prepare("SELECT booking_id,language,booking_token_ciphertext AS ciphertext,booking_token_iv AS iv FROM telegram_mini_active
        WHERE telegram_user_id=?1 AND (?2='' OR booking_id=?2) ORDER BY updated_at DESC LIMIT 10")
        .bind(&[s(&uid),s(if op=="bootstrap"{""}else{id})])?.all().await?.results::<Value>()?;
    let mut bundles = vec![];
    let mut care = Value::Null;
    for row in &rows {
        let Some(credential) = authorize(env, row).await? else {
            continue;
        };
        let linked = Linked {
            env,
            id: field(row, "booking_id"),
            credential,
            origin: &origin,
        };
        if op != "bootstrap" {
            return linked.perform(op, &b, &token, &uid).await;
        }
        if let Some(item) = linked.bundle().await {
            if bundles.is_empty() {
                care = linked.care().await
            }
            bundles.push(item)
        }
    }
    if op != "bootstrap" {
        return fail(404, "BOOKING_NOT_LINKED");
    }
    let pref = db
        .prepare("SELECT language FROM telegram_mini_preferences WHERE telegram_user_id=?")
        .bind(&[s(&uid)])?
        .first::<Value>(None)
        .await?;
    let lang = locale(
        pref.as_ref()
            .or_else(|| rows.first())
            .map(|v| field(v, "language"))
            .unwrap_or_else(|| field(&user, "language_code")),
    );
    let reason = if rows.is_empty() {
        Some("BOOKING_NOT_LINKED")
    } else if bundles.is_empty() {
        Some("BOOKING_REFRESH_FAILED")
    } else {
        None
    };
    Response::from_json(
        &json!({"ok":true,"locale":lang,"bookings":bundles,"careProfile":care,"emptyReason":reason}),
    )
}

/// Resolve a bot-selected trip through the same checks as a Mini App request.
pub(super) async fn selected(
    env: &Env,
    uid: &str,
    id: &str,
    origin: &str,
) -> Result<Option<Value>> {
    if !quote::valid_booking_id(id) {
        return Ok(None);
    }
    let row=env.d1("BOOKINGS_DB")?.prepare("SELECT booking_id,booking_token_ciphertext AS ciphertext,booking_token_iv AS iv FROM telegram_mini_active WHERE telegram_user_id=?1 AND booking_id=?2").bind(&[s(uid),s(id)])?.first::<Value>(None).await?;
    let Some(row) = row else { return Ok(None) };
    let Some(credential) = authorize(env, &row).await? else {
        return Ok(None);
    };
    Ok(Linked {
        env,
        id,
        credential,
        origin,
    }
    .bundle()
    .await)
}
