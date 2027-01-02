//! No user-controlled provider URLs, redirects, or provider response bodies in logs.
use super::*;
use js_sys::{Array, Function, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use worker::{Fetch, Headers, Method, Request, RequestInit, RequestRedirect};

pub(super) struct Reply(pub u16, pub Value);
impl Reply {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.0)
    }
    pub fn retry(&self) -> bool {
        matches!(self.0, 0 | 401 | 403 | 408 | 409 | 429 | 500..=599)
    }
}
async fn request(url: &str, headers: &[(&str, &str)], body: &str) -> Option<Reply> {
    let h = Headers::new();
    h.set("content-type", "application/json").ok()?;
    for (name, value) in headers {
        h.set(name, value).ok()?
    }
    let mut init = RequestInit::new();
    init.with_method(Method::Post)
        .with_headers(h)
        .with_redirect(RequestRedirect::Manual)
        .with_body(Some(s(body)));
    let req = Request::new_with_init(url, &init).ok()?;
    let abort = worker::AbortController::default();
    let signal = abort.signal();
    let fetch = Fetch::Request(req);
    let work = Box::pin(async move {
        let mut response = fetch.send_with_signal(&signal).await.ok()?;
        let status = response.status_code();
        let doc = response.json::<Value>().await.unwrap_or(Value::Null);
        Some(Reply(status, doc))
    });
    let timer = Box::pin(worker::Delay::from(std::time::Duration::from_secs(8)));
    match futures_util::future::select(work, timer).await {
        futures_util::future::Either::Left((r, _)) => r,
        futures_util::future::Either::Right((_, pending)) => {
            abort.abort();
            drop(pending);
            None
        }
    }
}
pub(super) async fn send(url: &str, headers: &[(&str, &str)], payload: &Value) -> Reply {
    request(url, headers, &payload.to_string())
        .await
        .unwrap_or(Reply(0, Value::Null))
}
fn b64(data: &[u8]) -> String {
    crate::active_sale_pdf::encode(data)
        .trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_")
}
async fn operation(target: &JsValue, name: &str, args: &[JsValue]) -> Option<JsValue> {
    let method = Reflect::get(target, &s(name))
        .ok()?
        .dyn_into::<Function>()
        .ok()?;
    let values = Array::new();
    for v in args {
        values.push(v);
    }
    let task = method
        .apply(target, &values)
        .ok()?
        .dyn_into::<js_sys::Promise>()
        .ok()?;
    JsFuture::from(task).await.ok()
}
async fn jwt(key: &str, header: &Value, claims: &Value, apple: bool) -> Option<String> {
    let raw = kepler_identity::wallet::pem(key, "PRIVATE KEY")?;
    let crypto = Reflect::get(&js_sys::global(), &s("crypto")).ok()?;
    let subtle = Reflect::get(&crypto, &s("subtle")).ok()?;
    let usages = Array::new();
    usages.push(&s("sign"));
    let def = if apple {
        r#"{"name":"ECDSA","namedCurve":"P-256"}"#
    } else {
        r#"{"name":"RSASSA-PKCS1-v1_5","hash":"SHA-256"}"#
    };
    let alg = js_sys::JSON::parse(def).ok()?;
    let key = operation(
        &subtle,
        "importKey",
        &[
            s("pkcs8"),
            Uint8Array::from(raw.as_slice()).into(),
            alg,
            JsValue::FALSE,
            usages.into(),
        ],
    )
    .await?;
    let input = format!(
        "{}.{}",
        b64(header.to_string().as_bytes()),
        b64(claims.to_string().as_bytes())
    );
    let sign = if apple {
        js_sys::JSON::parse(r#"{"name":"ECDSA","hash":"SHA-256"}"#).ok()?
    } else {
        s("RSASSA-PKCS1-v1_5")
    };
    let signed = operation(
        &subtle,
        "sign",
        &[sign, key, Uint8Array::from(input.as_bytes()).into()],
    )
    .await?;
    let bytes = Uint8Array::new(&signed).to_vec();
    if apple && bytes.len() != 64 {
        return None;
    }
    Some(format!("{input}.{}", b64(&bytes)))
}

pub(super) fn apple(token: &str) -> bool {
    sound::valid_token(token)
}
pub(super) fn android(token: &str) -> bool {
    (32..=4096).contains(&token.len())
        && token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b':'))
        && !apple(token)
}
pub(super) fn configured(env: &Env, token: &str) -> bool {
    enabled(env)
        && if apple(token) {
            ["APPLE_TEAM_ID", "APNS_PRIVATE_KEY", "APNS_KEY_ID"]
                .iter()
                .all(|n| !setting(env, n).is_empty())
        } else {
            android(token) && !setting(env, "FCM_SERVICE_ACCOUNT_JSON").is_empty()
        }
}
const OAUTH: &str = "https://oauth2.googleapis.com/token";
async fn google(env: &Env) -> Option<(String, String)> {
    let c: Value = serde_json::from_str(&setting(env, "FCM_SERVICE_ACCOUNT_JSON")).ok()?;
    let project = f(&c, "project_id");
    let email = f(&c, "client_email");
    if c["type"] != "service_account"
        || !(5..=63).contains(&project.len())
        || !project
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        || !email.ends_with(".iam.gserviceaccount.com")
    {
        return None;
    }
    let mut header = json!({"alg":"RS256","typ":"JWT"});
    if c["private_key_id"].is_string() {
        header["kid"] = c["private_key_id"].clone()
    }
    let iat = now().ok()?.timestamp();
    let assertion=jwt(f(&c,"private_key"),&header,&json!({"iss":email,"aud":OAUTH,"scope":"https://www.googleapis.com/auth/firebase.messaging","iat":iat,"exp":iat+3600}),false).await?;
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer")
        .append_pair("assertion", &assertion)
        .finish();
    let reply = request(
        OAUTH,
        &[("content-type", "application/x-www-form-urlencoded")],
        &body,
    )
    .await?;
    let token = f(&reply.1, "access_token");
    if !reply.ok() || token.is_empty() || reply.1["expires_in"].as_u64()? == 0 {
        return None;
    }
    Some((project.into(), token.into()))
}

// Short-lived, isolate-local provider credentials. A burst of recipients
// shares one JWT, including concurrent signers. Never hold a borrow across
// await and never retain the private key, device token or event here.
struct AppleBearer {
    scope: String,
    issued: i64,
    value: String,
}
thread_local! {
    static APPLE_BEARER: std::cell::RefCell<Option<AppleBearer>> = const { std::cell::RefCell::new(None) };
}
async fn apple_bearer(env: &Env, iat: i64) -> Option<String> {
    let team = setting(env, "APPLE_TEAM_ID");
    let key_id = setting(env, "APNS_KEY_ID");
    let key = setting(env, "APNS_PRIVATE_KEY");
    let scope = format!("{team}:{key_id}:{}", sha256_hex(&key));
    let cached = || {
        APPLE_BEARER.with(|cell| {
            cell.borrow()
                .as_ref()
                .filter(|entry| entry.scope == scope && (0..2700).contains(&(iat - entry.issued)))
                .map(|entry| entry.value.clone())
        })
    };
    if let Some(value) = cached() {
        return Some(value);
    }
    let value = jwt(
        &key,
        &json!({"alg":"ES256","kid":key_id}),
        &json!({"iss":team,"iat":iat}),
        true,
    )
    .await?;
    if let Some(existing) = cached() {
        return Some(existing);
    }
    APPLE_BEARER.with(|cell| {
        *cell.borrow_mut() = Some(AppleBearer {
            scope,
            issued: iat,
            value: value.clone(),
        });
    });
    Some(value)
}

#[derive(Default)]
pub(super) struct PushSession {
    google: Option<(String, String)>,
}
pub(super) struct Delivery {
    pub state: &'static str,
    pub error: String,
    pub disable: bool,
}
impl Delivery {
    pub fn pending() -> Self {
        Self {
            state: "pending",
            error: "TRANSPORT_OR_CONFIGURATION".into(),
            disable: false,
        }
    }
    fn parse(r: Reply, apple: bool) -> Self {
        if r.ok() {
            return Self {
                state: "sent",
                error: String::new(),
                disable: false,
            };
        }
        let disable = if apple {
            r.0 == 410
                || matches!(
                    f(&r.1, "reason"),
                    "BadDeviceToken" | "Unregistered" | "DeviceTokenNotForTopic"
                )
        } else {
            r.1.pointer("/error/details")
                .and_then(Value::as_array)
                .is_some_and(|items| {
                    items.iter().any(|item| {
                        item["@type"] == "type.googleapis.com/google.firebase.fcm.v1.FcmError"
                            && item["errorCode"] == "UNREGISTERED"
                    })
                })
        };
        Self {
            state: if r.retry() && !disable {
                "pending"
            } else {
                "failed"
            },
            error: format!("{}_{}", if apple { "APNS" } else { "FCM" }, r.0),
            disable,
        }
    }
}
impl PushSession {
    pub async fn deliver(
        &mut self,
        out: &Outbox<'_>,
        device: &Value,
        event: &str,
        copy: Value,
        data: Value,
    ) -> Option<Delivery> {
        self.to_topic(out, device, event, copy, data, sound::PILGRIM_TOPIC)
            .await
    }
    pub async fn to_topic(
        &mut self,
        out: &Outbox<'_>,
        device: &Value,
        event: &str,
        copy: Value,
        mut data: Value,
        topic: &str,
    ) -> Option<Delivery> {
        let token = f(device, "device_token");
        if !configured(out.env, token) || f(device, "app_bundle_id") != topic {
            return None;
        }
        data["eventID"] = json!(event);
        if apple(token) {
            let thread = data["bookingID"].as_str().unwrap_or("iumrah");
            data["aps"] = json!({"alert":copy,"thread-id":thread});
            return self
                .send_apple(out.env, &out.hotels, device, event, data, topic, None)
                .await;
        }
        let payload = json!({"message":{"token":token,"notification":copy,"data":data,"android":{"priority":"HIGH","ttl":"3600s","notification":{"channel_id":"iumrah_trip_updates","icon":"ic_stat_iumrah_notification","sound":"default"}}}});
        for round in 0..2 {
            if self.google.is_none() {
                self.google = Some(google(out.env).await?)
            }
            let (project, oauth) = self.google.as_ref()?;
            let response = send(
                &format!("https://fcm.googleapis.com/v1/projects/{project}/messages:send"),
                &[("authorization", &format!("Bearer {oauth}"))],
                &payload,
            )
            .await;
            if response.0 == 401 && round == 0 {
                self.google = None;
                continue;
            }
            return Some(Delivery::parse(response, false));
        }
        None
    }

    pub(super) async fn send_apple(
        &mut self,
        worker: &Env,
        db: &Db,
        device: &Value,
        event: &str,
        mut data: Value,
        topic: &str,
        expires_ms: Option<i64>,
    ) -> Option<Delivery> {
        let token = f(device, "device_token");
        let env = f(device, "environment");
        let host = if env == "development" {
            "api.sandbox.push.apple.com"
        } else {
            "api.push.apple.com"
        };
        let sounds = sound::d1::load(db, std::slice::from_ref(device)).await;
        let sound = sound::d1::sound_for(&sounds, token, topic, env);
        let iat = now().ok()?.timestamp();
        let bearer = apple_bearer(worker, iat).await?;
        data["aps"]["sound"] = json!(sound);
        let auth = format!("bearer {bearer}");
        let expiration = match expires_ms {
            None => iat + 3600,
            Some(ms) => match family::deadline(now().ok()?.timestamp(), ms) {
                Some(value) => value,
                None => {
                    return Some(Delivery {
                        state: "failed",
                        error: "EXPIRED".into(),
                        disable: false,
                    })
                }
            },
        }
        .to_string();
        let headers = [
            ("authorization", auth.as_str()),
            ("apns-topic", topic),
            ("apns-priority", "10"),
            ("apns-push-type", "alert"),
            ("apns-collapse-id", event),
            ("apns-id", event),
            ("apns-expiration", expiration.as_str()),
        ];
        let response = send(&format!("https://{host}/3/device/{token}"), &headers, &data).await;
        if response.0 == 403 {
            APPLE_BEARER.with(|cell| {
                let mut cached = cell.borrow_mut();
                if cached.as_ref().is_some_and(|entry| entry.value == bearer) {
                    *cached = None;
                }
            });
        }
        Some(Delivery::parse(response, true))
    }
}
