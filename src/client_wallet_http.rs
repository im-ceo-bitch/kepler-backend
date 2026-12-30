//! Account-only Wallet pass. In development, absent credentials or failed
//! WebCrypto operations are errors. Never emit a partially signed archive.
use crate::{business_http::fail, storage::Storage};
use js_sys::{Array, Function, Reflect, Uint8Array};
use kepler_identity::{bearer, public_identity_signature, sha256_hex, wallet};
use serde_json::{Map, Value};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use worker::{Env, Request, Response, Result};

pub fn is_path(path: &str) -> bool {
    path == "/api/package/client/account/wallet-pass"
}

fn setting(env: &Env, key: &str) -> Option<String> {
    env.var(key)
        .ok()
        .map(|v| v.to_string())
        .or_else(|| env.secret(key).ok().map(|v| v.to_string()))
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}
fn secret_der(env: &Env, key: &str, label: &str) -> Option<Vec<u8>> {
    wallet::pem(&env.secret(key).ok()?.to_string(), label)
}
fn s(v: &str) -> JsValue {
    JsValue::from_str(v)
}
fn property(value: &JsValue, key: &str) -> Option<JsValue> {
    Reflect::get(value, &s(key)).ok()
}
async fn call(obj: &JsValue, name: &str, params: &[JsValue]) -> Option<JsValue> {
    let method = property(obj, name)?.dyn_into::<Function>().ok()?;
    let args = Array::new();
    for value in params {
        args.push(value);
    }
    let promise = method
        .apply(obj, &args)
        .ok()?
        .dyn_into::<js_sys::Promise>()
        .ok()?;
    JsFuture::from(promise).await.ok()
}
async fn import(subtle: &JsValue, format: &str, der: &[u8], usage: &str) -> Option<JsValue> {
    let algorithm = js_sys::JSON::parse(r#"{"name":"RSASSA-PKCS1-v1_5","hash":"SHA-256"}"#).ok()?;
    let usages = Array::new();
    usages.push(&s(usage));
    call(
        subtle,
        "importKey",
        &[
            s(format),
            Uint8Array::from(der).into(),
            algorithm,
            JsValue::FALSE,
            usages.into(),
        ],
    )
    .await
}

async fn signed_archive(pass: &[u8], cert: &[u8], wwdr: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    let certificate = wallet::certificate(cert)?;
    if certificate.issuer != wallet::certificate(wwdr)?.subject {
        return None;
    }
    let subtle = property(&property(&js_sys::global().into(), "crypto")?, "subtle")?;
    let mut files = vec![("pass.json", pass)];
    files.extend(wallet::ASSETS);
    let mut entries = Map::new();
    for &(name, bytes) in &files {
        // SHA-1 is required only by the Wallet file inventory. CMS uses SHA-256.
        let digest = call(
            &subtle,
            "digest",
            &[s("SHA-1"), Uint8Array::from(bytes).into()],
        )
        .await?;
        let bytes = Uint8Array::new(&digest).to_vec();
        if bytes.len() != 20 {
            return None;
        }
        entries.insert(
            name.to_owned(),
            Value::String(bytes.iter().map(|b| format!("{b:02x}")).collect()),
        );
    }
    let manifest = Value::Object(entries).to_string().into_bytes();
    let now = chrono::DateTime::from_timestamp((js_sys::Date::now() / 1000.0) as i64, 0)?;
    let attributes = wallet::attributes(&manifest, &now.format("%y%m%d%H%M%SZ").to_string());
    let private = import(&subtle, "pkcs8", key, "sign").await?;
    let public = import(&subtle, "spki", certificate.public_key, "verify").await?;
    let data: JsValue = Uint8Array::from(attributes.as_slice()).into();
    let signature = call(
        &subtle,
        "sign",
        &[s("RSASSA-PKCS1-v1_5"), private, data.clone()],
    )
    .await?;
    // A mismatched private key and pass certificate must not reach the client.
    let verified = call(
        &subtle,
        "verify",
        &[s("RSASSA-PKCS1-v1_5"), public, signature.clone(), data],
    )
    .await?
    .as_bool()?;
    if !verified {
        return None;
    }
    let cms = wallet::detached(
        cert,
        wwdr,
        attributes,
        &Uint8Array::new(&signature).to_vec(),
    )?;
    files.push(("manifest.json", &manifest));
    files.push(("signature", &cms));
    wallet::archive(&files)
}

pub async fn dispatch(req: Request, env: &Env) -> Result<Response> {
    if !is_path(&req.path()) {
        return fail(404, "NOT_FOUND");
    }
    if req.method().to_string() != "GET" {
        let mut response = fail(405, "METHOD_NOT_ALLOWED")?;
        response.headers_mut().set("allow", "GET")?;
        return Ok(response);
    }
    if !crate::client_booking_http::enabled(&req, env)
        || !crate::client_runtime::identity(env)
    {
        return fail(503, "IDENTITY_PREVIEW_DISABLED");
    }
    let header = req.headers().get("authorization")?.unwrap_or_default();
    let Some(token) = bearer(&header) else {
        return fail(401, "ACCOUNT_SESSION_REQUIRED");
    };
    let now = js_sys::Date::new_0()
        .to_iso_string()
        .as_string()
        .ok_or_else(|| worker::Error::RustError("clock".into()))?;
    let Some(p) = Storage::new(env).account(&sha256_hex(token), &now).await? else {
        return fail(401, "ACCOUNT_SESSION_INVALID");
    };
    let (Some(pass_type), Some(team), Some(cert), Some(wwdr), Some(mut key)) = (
        setting(env, "WALLET_PASS_TYPE_ID"),
        setting(env, "WALLET_TEAM_ID"),
        secret_der(env, "WALLET_CERT_PEM", "CERTIFICATE"),
        secret_der(env, "WALLET_WWDR_CERT_PEM", "CERTIFICATE"),
        secret_der(env, "WALLET_KEY_PEM", "PRIVATE KEY"),
    ) else {
        return fail(503, "WALLET_PASS_NOT_CONFIGURED");
    };
    let org = setting(env, "WALLET_ORGANIZATION_NAME").unwrap_or_else(|| "iumrah".to_owned());
    let material = env
        .secret("PACKAGE_QUOTE_SEAL_KEY")
        .or_else(|_| env.secret("IGNAV_API_KEY"))
        .ok()
        .map(|v| v.to_string())
        .unwrap_or_default();
    let Some(signature) = public_identity_signature(&material, p.id) else {
        return fail(503, "PUBLIC_IDENTITY_NOT_CONFIGURED");
    };
    let id = format!("{:08}", p.id);
    let origin = setting(env, "IUMRAH_PUBLIC_ID_ORIGIN")
        .and_then(|v| url::Url::parse(&v).ok())
        .filter(|url| {
            url.scheme() == "https"
                && url.host_str().is_some()
                && url.path() == "/"
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
        })
        .map(|url| url.origin().ascii_serialization())
        .unwrap_or_else(|| "https://iumrah.app".to_owned());
    let verification = format!("{origin}/id/{id}?v={signature}");
    let display = p.display_name.as_deref().unwrap_or_default().trim();
    let names = [
        p.first_name.as_deref().unwrap_or_default().trim(),
        p.last_name.as_deref().unwrap_or_default().trim(),
    ]
    .join(" ");
    let display = if !display.is_empty() {
        display
    } else if !names.trim().is_empty() {
        names.trim()
    } else {
        "iumrah Pilgrim"
    };
    let pass = wallet::pass_json(&pass_type, &team, &org, &id, display, &verification);
    let result = signed_archive(&pass, &cert, &wwdr, &key).await;
    key.fill(0);
    let Some(bytes) = result else {
        return fail(503, "WALLET_PASS_SIGNING_FAILED");
    };
    let mut response = Response::from_bytes(bytes)?;
    let headers = response.headers_mut();
    headers.set("content-type", "application/vnd.apple.pkpass")?;
    headers.set(
        "content-disposition",
        &format!("attachment; filename=\"iumrah-id-{id}.pkpass\""),
    )?;
    headers.set("cache-control", "private, no-store, max-age=0")?;
    headers.set("x-content-type-options", "nosniff")?;
    Ok(response)
}
