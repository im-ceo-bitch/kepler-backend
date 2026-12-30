//! Detached ES256 evidence for one immutable supplier contract revision.
//! The caller loads the challenge from immutable acceptance, authorizes each
//! actor, and looks up the key pin. No key from a signature request is trusted.

use js_sys::{Array, Function, Promise, Reflect, Uint8Array, JSON};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

const MAX_PAYLOAD: usize = 32 * 1024;

fn decode<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != (8 * N).div_ceil(6) {
        return None;
    }
    let raw = kepler_identity::business_file(text)?;
    if kepler_identity::encode_digest(&raw) != text {
        return None;
    }
    raw.try_into().ok()
}

fn prop(object: &JsValue, name: &str) -> Option<JsValue> {
    Reflect::get(object, &JsValue::from_str(name)).ok()
}

async fn invoke(object: &JsValue, method: &str, args: &[JsValue]) -> Option<JsValue> {
    let f = prop(object, method)?.dyn_into::<Function>().ok()?;
    let list = Array::new();
    for arg in args {
        list.push(arg);
    }
    let promise = f.apply(object, &list).ok()?.dyn_into::<Promise>().ok()?;
    JsFuture::from(promise).await.ok()
}

async fn import(pin: &str) -> Option<(JsValue, JsValue)> {
    // A single uncompressed X9.63 point. WebCrypto validates it on P-256.
    let point = decode::<65>(pin)?;
    if point[0] != 4 {
        return None;
    }
    let subtle = prop(&prop(&js_sys::global().into(), "crypto")?, "subtle")?;
    let alg = JSON::parse(r#"{"name":"ECDSA","namedCurve":"P-256"}"#).ok()?;
    let usages = Array::new();
    usages.push(&JsValue::from_str("verify"));
    let key = invoke(
        &subtle,
        "importKey",
        &[
            JsValue::from_str("raw"),
            Uint8Array::from(point.as_slice()).into(),
            alg,
            JsValue::FALSE,
            usages.into(),
        ],
    )
    .await?;
    Some((subtle, key))
}

pub(crate) async fn valid_key(key: &str) -> bool {
    import(key).await.is_some()
}

pub(crate) async fn verify(key: &str, challenge: &str, signature: &str) -> bool {
    if challenge.is_empty() || challenge.len() > MAX_PAYLOAD {
        return false;
    }
    // IEEE P1363, exactly two 32-byte fields. No ASN.1 or pre-hashed input.
    let Some(raw) = decode::<64>(signature) else {
        return false;
    };
    let Some((subtle, public)) = import(key).await else {
        return false;
    };
    let Ok(alg) = JSON::parse(r#"{"name":"ECDSA","hash":"SHA-256"}"#) else {
        return false;
    };
    invoke(
        &subtle,
        "verify",
        &[
            alg,
            public,
            Uint8Array::from(raw.as_slice()).into(),
            Uint8Array::from(challenge.as_bytes()).into(),
        ],
    )
    .await
    .and_then(|value| value.as_bool())
        == Some(true)
}
