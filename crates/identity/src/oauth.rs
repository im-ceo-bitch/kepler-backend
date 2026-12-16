//! Identity token parsing and claim validation shared by Apple and Google.
//! The caller MUST verify the RS256 signature against the provider's trusted
//! JWKS before calling `validate`. Decoding a JWT never authenticates a user.
use crate::{contact::{clean, normalize_email}, sha256_hex, secret_eq};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde_json::Value;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider { Apple, Google }
impl Provider {
    pub fn prefix(self) -> &'static str { match self { Self::Apple => "APPLE", Self::Google => "GOOGLE" } }
    pub fn jwks_url(self) -> &'static str { match self { Self::Apple => "https://appleid.apple.com/auth/keys", Self::Google => "https://www.googleapis.com/oauth2/v3/certs" } }
}
pub struct Parsed { pub token: String, pub kid: String, pub signed: String, pub signature: Vec<u8>, claims: Value, nonce: String }
#[derive(Debug, PartialEq, Eq)]
pub struct Identity { pub subject: String, pub email: Option<String>, pub email_verified: bool }
pub fn parse(token: &str, nonce: &str) -> Option<Parsed> {
    let token = clean(token, 12000); let nonce = clean(nonce, 256);
    if nonce.encode_utf16().count() < 32 { return None; }
    let mut pieces = token.split('.');
    let h = pieces.next()?; let c = pieces.next()?; let sig = pieces.next()?;
    if pieces.next().is_some() || h.is_empty() || c.is_empty() || sig.is_empty() { return None; }
    let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(h).ok()?).ok()?;
    let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(c).ok()?).ok()?;
    let kid = header["kid"].as_str()?.to_owned();
    if header["alg"].as_str() != Some("RS256") || kid.is_empty() || kid.len() > 1024 { return None; }
    let signature = URL_SAFE_NO_PAD.decode(sig).ok()?;
    if signature.is_empty() || signature.len() > 1024 { return None; }
    let signed = format!("{h}.{c}");
    Some(Parsed { token, kid, signed, signature, claims, nonce })
}
pub fn validate(parsed: &Parsed, provider: Provider, audiences: &[String], now: f64, signature_verified: bool) -> Option<Identity> {
    if !signature_verified || !now.is_finite() { return None; }
    let c = &parsed.claims;
    let issuer = c["iss"].as_str()?;
    if match provider { Provider::Apple => issuer != "https://appleid.apple.com", Provider::Google => !matches!(issuer, "https://accounts.google.com" | "accounts.google.com") } { return None; }
    let match_audience = |candidate: &str| audiences.iter().any(|a| !a.is_empty() && a == candidate);
    let audience_ok = c["aud"].as_str().is_some_and(match_audience) || c["aud"].as_array().is_some_and(|items|items.iter().any(|a|a.as_str().is_some_and(match_audience)));
    if !audience_ok || c["exp"].as_f64()? <= now || c["iat"].as_f64()? > now + 120.0 { return None; }
    let subject = c["sub"].as_str()?;
    if subject.is_empty() || subject.encode_utf16().count() > 255 { return None; }
    let nonce = c["nonce"].as_str()?;
    let nonce_ok = secret_eq(nonce, &parsed.nonce) || (provider == Provider::Apple && secret_eq(nonce, &sha256_hex(&parsed.nonce)));
    if !nonce_ok { return None; }
    Some(Identity { subject: subject.to_owned(), email: normalize_email(c["email"].as_str().unwrap_or("")), email_verified: c["email_verified"].as_bool() == Some(true) || c["email_verified"].as_str() == Some("true") })
}
#[cfg(test)]
mod tests {
    use super::*; use serde_json::json;
    fn make(claims: &Value, alg: &str, nonce: &str) -> Option<Parsed> {
        let header = json!({"alg":alg,"kid":"fixture"});
        let token = format!("{}.{}.{}", URL_SAFE_NO_PAD.encode(header.to_string()), URL_SAFE_NO_PAD.encode(claims.to_string()), URL_SAFE_NO_PAD.encode([1u8;256]));
        parse(&token, nonce)
    }
    #[test] fn provider_claims_and_signature() {
        let nonce = "n".repeat(32); let audience = vec!["fixture-client".to_owned()];
        let mut c = json!({"iss":"https://appleid.apple.com","aud":["fixture-client"],"sub":"fixture","exp":2000,"iat":900,"nonce":sha256_hex(&nonce),"email":" TEST@example.invalid ","email_verified":"true"});
        let p=make(&c,"RS256",&nonce).unwrap();
        assert_eq!(validate(&p,Provider::Apple,&audience,1000.0,true).unwrap().email.as_deref(),Some("test@example.invalid"));
        assert!(validate(&p,Provider::Apple,&audience,1000.0,false).is_none());
        assert!(validate(&p,Provider::Apple,&audience,2000.0,true).is_none());
        assert!(validate(&p,Provider::Apple,&["other".into()],1000.0,true).is_none());
        assert!(make(&c,"none",&nonce).is_none());
        assert!(make(&c,"RS256","short").is_none());
        c["iss"]=json!("accounts.google.com");
        assert!(validate(&make(&c,"RS256",&nonce).unwrap(),Provider::Google,&audience,1000.0,true).is_none());
        c["nonce"]=json!(nonce); c["iat"]=json!(1121);
        assert!(validate(&make(&c,"RS256",&nonce).unwrap(),Provider::Google,&audience,1000.0,true).is_none());
        c["iat"]=json!(1120);
        assert!(validate(&make(&c,"RS256",&nonce).unwrap(),Provider::Google,&audience,1000.0,true).is_some());
    }
}
