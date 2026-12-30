//! Legacy-compatible identity primitives. No user secrets in source or logs.
pub mod public_card;
pub mod guest;
pub mod client_care;
pub mod wallet;
pub mod oauth;
pub mod legacy_hotel;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;
pub const MAX_PASSWORD_ITERATIONS: u32 = 100_000;
pub const STAFF_COOKIE: &str = "iumrah_staff_session";
pub const ACCOUNT_COOKIE: &str = "iumrah_account_session";

/// Canonical base64url representation shared by native WebCrypto and Rust.
pub fn encode_digest(bytes: &[u8]) -> String { URL_SAFE_NO_PAD.encode(bytes) }
pub fn sha256_hex(value: &str) -> String {
    sha256_bytes_hex(value.as_bytes())
}
pub fn sha256_bytes_hex(value: &[u8]) -> String {
    format!("{:x}", Sha256::digest(value))
}
pub fn secret_eq(a: &str, b: &str) -> bool {
    !a.is_empty() && bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}
pub fn legacy_password_digest(password: &str, salt: &str, iterations: u32) -> Option<String> {
    if iterations == 0 || iterations > MAX_PASSWORD_ITERATIONS || salt.is_empty() || salt.len() > 256 || !(8..=128).contains(&password.encode_utf16().count()) {
        return None;
    }
    let mut out = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), salt.as_bytes(), iterations, &mut out);
    Some(URL_SAFE_NO_PAD.encode(out))
}
fn mac(secret: &str, message: &str) -> Option<HmacSha256> {
    if secret.is_empty() { return None; }
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).ok()?;
    mac.update(message.as_bytes());
    Some(mac)
}
/// Legacy staff recovery challenge and salt are 24 random bytes encoded as hex.
pub fn random_staff_hex() -> Option<String> {
    let mut bytes=[0u8;24]; getrandom::getrandom(&mut bytes).ok()?;
    Some(bytes.iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join(""))
}
pub fn staff_recovery_digest(secret:&str,address:&str,challenge:&str,code:&str)->Option<String>{
    let bytes=mac(secret,&format!("staff-recovery-v1:{address}:{challenge}:{code}"))?.finalize().into_bytes();
    Some(bytes.iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join(""))
}
pub fn recovered_staff_password_digest(password: &str, salt: &str, secret: &str) -> Option<String> {
    if salt.is_empty() || salt.len() > 256 || !(12..=128).contains(&password.encode_utf16().count()) { return None; }
    let peppered = mac(secret, &format!("staff-password-v1:{password}"))?.finalize().into_bytes();
    let mut out = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(&peppered, salt.as_bytes(), MAX_PASSWORD_ITERATIONS, &mut out);
    Some(out.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(""))
}
pub fn bearer(header: &str) -> Option<&str> {
    let prefix = header.get(..7)?;
    if !prefix.eq_ignore_ascii_case("bearer ") { return None; }
    let token = header.get(7..)?.trim();
    if token.is_empty() || token.len() > 256 || token.chars().any(char::is_whitespace) { return None; }
    Some(token)
}
pub fn cookie(header: &str, name: &str) -> Option<String> {
    if header.len() > 16_384 { return None; }
    let mut found = None;
    for pair in header.split(';') {
        if let Some((key, value)) = pair.trim().split_once('=') {
            if key == name {
                if found.is_some() { return None; }
                let decoded = percent_encoding::percent_decode_str(value).decode_utf8().ok()?;
                if decoded.is_empty() || decoded.len() > 4096 || decoded.chars().any(char::is_control) { return None; }
                found = Some(decoded.into_owned());
            }
        }
    }
    found
}
#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StaffClaims {
    pub v: u8,
    #[serde(default)]
    pub credential_version: u64,
    pub sub: String,
    pub role: String,
    pub display_name: String,
    pub authenticated_at: Option<u64>,
    pub exp: u64,
}
/// Verify signature before parsing or trusting claims. The database credential
/// version must be checked separately on every request, including version 0.
pub fn verify_staff_token(token: &str, secret: &str, now_seconds: u64) -> Option<StaffClaims> {
    if token.len() > 4096 { return None; }
    let (encoded, signature) = token.split_once('.')?;
    if signature.contains('.') || encoded.is_empty() { return None; }
    let signature = URL_SAFE_NO_PAD.decode(signature).ok()?;
    mac(secret, encoded)?.verify_slice(&signature).ok()?;
    let claims: StaffClaims = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(encoded).ok()?).ok()?;
    if claims.v != 1 || claims.role != "superadmin" || claims.sub.trim().is_empty() || claims.sub.len() > 1024 || claims.exp <= now_seconds { return None; }
    Some(claims)
}
/// Issue the exact legacy signed staff session format (no JWT algorithm negotiation).
pub fn create_staff_token(login: &str, credential_version: u64, secret: &str, now_ms: u64) -> Option<String> {
    if login.trim().is_empty() || login.len() > 1024 { return None; }
    let claims = StaffClaims { v: 1, credential_version, sub: login.to_owned(), role: "superadmin".into(), display_name: "Super Administrator".into(), authenticated_at: Some(now_ms), exp: (now_ms / 1000).checked_add(604800)? };
    let encoded = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).ok()?);
    let signature = URL_SAFE_NO_PAD.encode(mac(secret, &encoded)?.finalize().into_bytes());
    Some(format!("{encoded}.{signature}"))
}
/// Compare peppered login/password values rather than attacker-controlled raw secrets.
pub fn staff_equal(secret: &str, purpose: &str, supplied: &str, expected: &str) -> bool {
    let Some(actual) = mac(secret, &format!("{purpose}:{supplied}")) else { return false; };
    let Some(wanted) = mac(secret, &format!("{purpose}:{expected}")) else { return false; };
    let a = actual.finalize().into_bytes();
    let b = wanted.finalize().into_bytes();
    bool::from(a.as_slice().ct_eq(b.as_slice()))
}
pub fn staff_version_matches(claims: &StaffClaims, db_version: u64) -> bool {
    claims.credential_version == db_version
}
#[derive(Deserialize)]
pub struct Pilgrim {
    pub id: u64,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub display_name: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub telegram: Option<String>,
    pub whatsapp: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    #[serde(rename = "iumrahID")]
    pub iumrah_id: String,
    pub display_name: String,
    pub first_name: String,
    pub last_name: String,
    pub phone: String,
    pub email: String,
    pub telegram: String,
    pub whatsapp: String,
}
fn clean(v: Option<&str>, max: usize) -> String {
    // JS slices UTF-16; Rust never emits isolated surrogate code units.
    let mut n = 0;
    v.unwrap_or_default().trim().chars().take_while(|c| { n += c.len_utf16(); n <= max }).collect()
}
fn hotel_name(value: Option<&str>, limit: usize) -> String {
    let raw = value.unwrap_or_default().replace('\0', "");
    let text = clean(Some(&raw), limit);
    let lower = text.to_lowercase();
    let noise = ["\\\"", "__typename", "agencybusinessmodels", "availability_group", "bedroomfilter", "bed_type_group", "startdate", "trip-type", "shoppingproductcontent", "egdsplaintext", "free wififree cribs", "breakfast for a feerestaurant"];
    if noise.iter().any(|n| lower.contains(*n)) || (text.contains('{') && (text.contains('"') || text.contains(':'))) || (text.contains('[') && text.contains('"')) || (lower.contains("see all about this property") && lower.contains("explore the area")) { return String::new(); }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
impl Pilgrim {
    pub fn profile(&self, hotel_alias: bool) -> Profile {
        let first_name = clean(self.first_name.as_deref(), 120);
        let last_name = clean(self.last_name.as_deref(), 120);
        let display = clean(self.display_name.as_deref(), 240);
        let joined = [first_name.as_str(), last_name.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        let display_name = if hotel_alias {
            let names = [hotel_name(self.first_name.as_deref(),120),hotel_name(self.last_name.as_deref(),120)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
            let fallback = hotel_name(self.display_name.as_deref(),220);
            if !names.is_empty() {names} else if !fallback.is_empty() {fallback} else {"Паломник".into()}
        } else if !display.is_empty() { display } else { joined };
        fn field(value: Option<&str>, limit: usize, hotel_alias: bool) -> String {
            if hotel_alias { value.unwrap_or_default().to_owned() } else { clean(value,limit) }
        }
        Profile { iumrah_id: format!("{:08}", self.id), display_name,
            first_name: field(self.first_name.as_deref(),120,hotel_alias), last_name: field(self.last_name.as_deref(),120,hotel_alias),
            phone: field(self.phone.as_deref(),100,hotel_alias), email: field(self.email.as_deref(),254,hotel_alias),
            telegram: field(self.telegram.as_deref(),120,hotel_alias), whatsapp: field(self.whatsapp.as_deref(),120,hotel_alias) }
    }
}
/// Validate the legacy device credential shape before doing a database lookup.
pub fn device_credentials_valid(installation_id: &str, secret: &str) -> bool {
    (20..=80).contains(&installation_id.len()) && installation_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') &&
    (32..=180).contains(&secret.len()) && secret.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IdentityRoute { PackageSession, PackageLogout, HotelSession, HotelLogout, WebSession, WebLogout, StaffSession, StaffLogout }
impl IdentityRoute {
    pub fn resolve(path: &str) -> Option<Self> {
        Some(match path {
            "/api/package/client/account/session" => Self::PackageSession,
            "/api/package/client/account/logout" => Self::PackageLogout,
            "/api/catalog/hotels/client/account/session" => Self::HotelSession,
            "/api/catalog/hotels/client/account/logout" => Self::HotelLogout,
            "/api/account/session" => Self::WebSession,
            "/api/account/logout" => Self::WebLogout,
            "/api/auth/staff/session" => Self::StaffSession,
            "/api/auth/staff/logout" => Self::StaffLogout,
            _ => return None,
        })
    }
    pub fn is_logout(self) -> bool { matches!(self,Self::PackageLogout|Self::HotelLogout|Self::WebLogout|Self::StaffLogout) }
    pub fn is_web(self) -> bool { matches!(self,Self::WebSession|Self::WebLogout) }
    pub fn hotel_alias(self) -> bool { matches!(self,Self::HotelSession|Self::HotelLogout|Self::WebSession|Self::WebLogout) }
    pub fn method(self) -> &'static str { if self.is_logout() {"POST"} else {"GET"} }
    pub fn required_error(self) -> &'static str { if self.hotel_alias() {"ACCOUNT_AUTH_REQUIRED"} else {"ACCOUNT_SESSION_REQUIRED"} }
    pub fn invalid_error(self) -> &'static str { if self.hotel_alias() {"ACCOUNT_SESSION_EXPIRED"} else {"ACCOUNT_SESSION_INVALID"} }
}

/// Legacy login identifiers are six to eight digits or a verified email address.
#[derive(Debug, PartialEq, Eq)]
pub enum LoginIdentifier { Id(u64), Email(String) }
pub fn login_identifier(input:&str)->Option<LoginIdentifier>{
    let input=clean(Some(input),254);
    if (6..=8).contains(&input.len()) && input.bytes().all(|b|b.is_ascii_digit()) {return input.parse::<u64>().ok().filter(|n|*n>0).map(LoginIdentifier::Id);}
    let email=input.to_lowercase();
    let (local,domain)=email.split_once('@')?;
    let (prefix,suffix)=domain.rsplit_once('.')?;
    if local.is_empty()||prefix.is_empty()||suffix.chars().count()<2||domain.contains('@')||email.chars().any(char::is_whitespace)||email.len()>254{return None;}
    Some(LoginIdentifier::Email(email))
}
pub fn random_token()->Option<String>{
    let mut bytes=[0u8;32];getrandom::getrandom(&mut bytes).ok()?;Some(URL_SAFE_NO_PAD.encode(bytes))
}
#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
pub struct LoginDevice {
    #[serde(rename="installationID")]
    pub installation_id:String, pub secret:String,
    #[serde(default)] pub name:String, #[serde(default)] pub model:String, #[serde(default)] pub platform:String,
    #[serde(default)] pub os_version:String, #[serde(default)] pub app_version:String, #[serde(default)] pub locale:String,
}
impl LoginDevice {
    pub fn normalize(mut self)->Option<Self>{
        self.installation_id=clean(Some(&self.installation_id),80); self.secret=clean(Some(&self.secret),180);
        if !device_credentials_valid(&self.installation_id,&self.secret){return None;}
        self.name=clean(Some(&self.name),120);self.model=clean(Some(&self.model),100);self.platform=clean(Some(&self.platform),40);
        if self.name.is_empty(){self.name="iPhone".into();}if self.model.is_empty(){self.model="iPhone".into();}if self.platform.is_empty(){self.platform="iOS".into();}
        self.os_version=clean(Some(&self.os_version),80);self.app_version=clean(Some(&self.app_version),80);self.locale=clean(Some(&self.locale),24);Some(self)
    }
}

/// Legacy OTP uses the same PBKDF2 representation as passwords but a six-digit
/// input. Keep the separate validator so OTPs can never be accepted as passwords.
pub fn otp_digest(code:&str,salt:&str,iterations:u32)->Option<String>{
    if code.len()!=6||!code.bytes().all(|b|b.is_ascii_digit())||salt.is_empty()||salt.len()>256||iterations==0||iterations>MAX_PASSWORD_ITERATIONS{return None;}
    let mut out=[0u8;32];pbkdf2::pbkdf2_hmac::<Sha256>(code.as_bytes(),salt.as_bytes(),iterations,&mut out);Some(URL_SAFE_NO_PAD.encode(out))
}
pub fn random_otp()->Option<String>{
    // Rejection sampling avoids modulo bias over the six-digit range.
    let limit=u32::MAX-(u32::MAX%1_000_000);loop{let mut b=[0u8;4];getrandom::getrandom(&mut b).ok()?;let n=u32::from_le_bytes(b);if n<limit{return Some(format!("{:06}",n%1_000_000));}}
}

/// Legacy public identity capability signature. Raw secrets never enter URLs.
pub fn public_identity_signature(material: &str, pilgrim_id: u64) -> Option<String> {
    let material = material.trim();
    if material.is_empty() || pilgrim_id == 0 || pilgrim_id > 9_007_199_254_740_991 {
        return None;
    }
    let key = Sha256::digest(format!("iumrah:public-identity:v1:{material}").as_bytes());
    let mut signer = HmacSha256::new_from_slice(&key).ok()?;
    signer.update(format!("iumrah-id:v1:{pilgrim_id}").as_bytes());
    Some(URL_SAFE_NO_PAD.encode(signer.finalize().into_bytes()))
}

#[cfg(test)]
mod public_identity_tests {
    use super::*;
    #[test]
    fn legacy_public_identity_vector() {
        assert_eq!(public_identity_signature(" fixture-key ", 123456).as_deref(), Some("0K5niIGLiGdgnXdKljelDpnanMtqCjO3LB1o8SwVvmU"));
        assert!(public_identity_signature("", 123456).is_none());
        assert!(public_identity_signature("fixture-key", 0).is_none());
        assert_ne!(public_identity_signature("fixture-key", 123456), public_identity_signature("fixture-key", 654321));
    }
}

pub mod contact;
/// Original guest device grant: 32 random bytes, lowercase hex.
pub fn random_hex_32()->Option<String>{
    let mut bytes=[0u8;32];
    getrandom::getrandom(&mut bytes).ok()?;
    Some(bytes.iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join(""))
}

/// Stable retry for the same staff login and installation. Never persist the raw token.
pub fn business_token(key: &str, cookie_hash: &str, proof_hash: &str) -> Option<String> {
    let input = format!("kepler/business/device/v1:{cookie_hash}:{proof_hash}");
    Some(URL_SAFE_NO_PAD.encode(mac(key, &input)?.finalize().into_bytes()))
}

/// Decode unpadded base64url from the private Business file endpoint.
pub fn business_file(value: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(value).ok()
}

/// Verify an authenticated sandbox bridge envelope using a provider-specific key.
pub fn bridge_verified(key:&str,route:&str,provider:&str,time:&str,body:&[u8],signature:&str)->bool{
    if key.len()<32{return false}
    let Some(mut h)=mac(key,&format!("kepler-bridge-v1\nsandbox\n{route}\n{provider}\n{time}\n"))else{return false};
    h.update(body);
    URL_SAFE_NO_PAD.decode(signature).is_ok_and(|s|h.verify_slice(&s).is_ok())
}
