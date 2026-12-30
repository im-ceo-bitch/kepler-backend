use super::*;
use futures_util::{
    future::{select, Either},
    StreamExt,
};
use std::time::Duration;
use worker::{
    AbortController, Delay, Env, Fetch, Headers, Method, Request, RequestInit, RequestRedirect,
};

fn credential(role: &str) -> Check<&'static str> {
    match role {
        "travel_operator" => Ok("travel_token"),
        "collection_recorder" => Ok("collection_token"),
        "checkout_operator" => Ok("checkout_token"),
        "settlement_operator" => Ok("settlement_token"),
        "payment_operator" => Ok("payment_token"),
        "refund_reader" => Ok("refund_token"),
        // financial_auditor also has treasury statement read permission in Payments 21.
        "financial_auditor" => Ok("auditor_token"),
        _ => Err(CONFIG),
    }
}

pub(crate) fn config(env: &Env, row: &Value) -> Check<Value> {
    let raw = env
        .secret("KEPLER_BUSINESS_PAY_CONFIG")
        .map_err(|_| CONFIG)?
        .to_string();
    let all: Value = serde_json::from_str(&raw).map_err(|_| CONFIG)?;
    let org = t(row, "org");
    let c = if all.get("organizations").is_some() {
        &all["organizations"][org]
    } else {
        &all
    };
    checked_config(c, row)?;
    let mut keys = BTreeSet::new();
    for k in [
        "access_id",
        "access_secret",
        "travel_token",
        "checkout_token",
        "settlement_token",
        "payment_token",
        "refund_token",
        "collection_token",
        "auditor_token",
    ] {
        let secret = t(c, k);
        if !(1..=512).contains(&secret.len())
            || !secret.bytes().all(|b| (33..=126).contains(&b))
            || !keys.insert(secret)
        {
            return Err(CONFIG);
        }
    }
    Ok(c.clone())
}

// The only hosts allowed are explicitly configured staging origins. Never
// forward a redirect, relay an upstream body, or log request credentials.
pub(crate) async fn call(
    c: &Value,
    role: &str,
    path: &str,
    body: Option<&Value>,
    key: Option<&str>,
) -> Check<Value> {
    if !path.starts_with("/v1/")
        || path.contains("..")
        || !path.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b'/' | b'-' | b'_' | b'?' | b'=' | b'&' | b'.' | b':')
        })
        || key.is_some() != body.is_some()
    {
        return Err(BAD);
    }
    let h = Headers::new();
    for (k, v) in [
        ("accept", "application/json"),
        ("cache-control", "no-store"),
        ("CF-Access-Client-Id", t(c, "access_id")),
        ("CF-Access-Client-Secret", t(c, "access_secret")),
    ] {
        h.set(k, v).map_err(|_| CONFIG)?;
    }
    h.set(
        "Authorization",
        &format!("Bearer {}", t(c, credential(role)?)),
    )
    .map_err(|_| CONFIG)?;
    let mut init = RequestInit::new();
    init.with_method(if body.is_some() {
        Method::Post
    } else {
        Method::Get
    })
    .with_redirect(RequestRedirect::Manual);
    if let Some(payload) = body {
        let k = key.filter(|x| opaque(x)).ok_or(BAD)?;
        h.set("content-type", "application/json")
            .map_err(|_| CONFIG)?;
        h.set("Idempotency-Key", k).map_err(|_| CONFIG)?;
        init.with_body(Some(wasm_bindgen::JsValue::from_str(&payload.to_string())));
    }
    init.with_headers(h);
    let req = Request::new_with_init(&format!("https://{}{path}", t(c, "host")), &init)
        .map_err(|_| CONFIG)?;
    let ctrl = AbortController::default();
    let signal = ctrl.signal();
    let work = Box::pin(async {
        let mut response = Fetch::Request(req)
            .send_with_signal(&signal)
            .await
            .map_err(|_| UNKNOWN)?;
        match response.status_code() {
            200 => {}
            201 | 202 if body.is_some() => {}
            409 => return Err(STATE),
            _ => return Err(UNKNOWN),
        }
        let ct = response
            .headers()
            .get("content-type")
            .map_err(|_| UNKNOWN)?
            .ok_or(UNKNOWN)?;
        ensure(
            ct.split(';')
                .next()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json")),
        )?;
        let mut stream = Box::pin(response.stream().map_err(|_| UNKNOWN)?);
        let mut bytes = Vec::new();
        while let Some(chunk) = stream.next().await {
            let b = chunk.map_err(|_| UNKNOWN)?;
            if b.len() > 262144usize.saturating_sub(bytes.len()) {
                return Err(UNKNOWN);
            }
            bytes.extend_from_slice(&b);
        }
        serde_json::from_slice::<Value>(&bytes).map_err(|_| UNKNOWN)
    });
    let result = match select(work, Box::pin(Delay::from(Duration::from_secs(5)))).await {
        Either::Left((r, _)) => r,
        Either::Right((_, pending)) => {
            ctrl.abort();
            drop(pending);
            Err(UNKNOWN)
        }
    };
    result
}

pub(crate) async fn context(c: &Value, role: &str) -> Check<()> {
    let v = call(c, role, "/v1/context", None, None).await?;
    if v["tenant_id"] != c["tenant"]
        || v["role"] != role
        || v["api_version"] != "v1"
        || v["money_movement_enabled"] != false
    {
        return Err("PAYMENT_CONTEXT_UNAVAILABLE");
    }
    Ok(())
}
