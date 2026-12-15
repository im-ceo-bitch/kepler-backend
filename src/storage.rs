//! Typed access to existing resource names. No resource provisioning or migration.
use serde::Deserialize;
use wasm_bindgen::JsValue;
use worker::{Bucket, D1Database, Env, Result};
use kepler_identity::{Pilgrim,device_credentials_valid,secret_eq,sha256_hex};

pub const TOUCH_SESSION: &str = "UPDATE iumrah_account_sessions SET last_used_at=?1 WHERE token_hash=?2 AND revoked_at IS NULL AND expires_at>?1 AND EXISTS (SELECT 1 FROM pilgrims WHERE id=iumrah_account_sessions.pilgrim_id) RETURNING pilgrim_id";
pub const REVOKE_SESSION: &str = "UPDATE iumrah_account_sessions SET revoked_at=?1 WHERE token_hash=?2 AND revoked_at IS NULL AND expires_at>?1 AND EXISTS (SELECT 1 FROM pilgrims WHERE id=iumrah_account_sessions.pilgrim_id) RETURNING pilgrim_id";
pub const PROFILE: &str = "SELECT p.id,p.first_name,p.last_name,p.display_name,p.phone,p.email,p.telegram,p.whatsapp FROM pilgrims p JOIN iumrah_account_sessions s ON p.id=s.pilgrim_id WHERE s.token_hash=?1 AND s.revoked_at IS NULL AND s.expires_at>?2 LIMIT 1";
pub const DEVICE_PROOF: &str = "SELECT b.session_id,d.id AS device_id,d.secret_hash,d.is_primary FROM iumrah_client_session_bindings b JOIN iumrah_client_devices d ON d.id=b.device_id AND d.pilgrim_id=b.pilgrim_id JOIN iumrah_account_sessions s ON s.token_hash=b.token_hash AND s.pilgrim_id=b.pilgrim_id WHERE b.token_hash=?1 AND b.pilgrim_id=?2 AND d.installation_id=?3 AND d.revoked_at IS NULL AND s.revoked_at IS NULL AND s.expires_at>?4 LIMIT 1";
pub const STAFF_VERSION: &str = "SELECT credential_version FROM staff_recovery_state WHERE id=1";
#[derive(Deserialize)]
struct SessionOwner { pilgrim_id: u64 }
#[derive(Deserialize)]
struct StaffVersion { credential_version: u64 }

#[derive(Deserialize)]
struct DeviceRow {session_id: String, device_id: String, secret_hash: String, is_primary: u8}
/// Internal authorization result, not a public response or a new session.
pub struct DevicePrincipal {pub session_id: String, pub device_id: String, pub is_primary: bool}

pub struct Storage<'a> { env: &'a Env }
impl<'a> Storage<'a> {
    pub fn new(env: &'a Env) -> Self { Self {env} }
    pub fn hotels(&self) -> Result<D1Database> { self.env.d1("HOTELS_DB") }
    pub fn bookings(&self) -> Result<D1Database> { self.env.d1("BOOKINGS_DB") }
    pub fn flights(&self) -> Result<D1Database> { self.env.d1("FLIGHTS_DB") }
    // Binding access only. Object routes are deliberately not exposed until
    // ownership, document ACL and content validation are migrated in Stage 07.
    pub fn hotel_media(&self) -> Result<Bucket> { self.env.bucket("HOTELS_MEDIA") }
    pub fn passports(&self) -> Result<Bucket> { self.env.bucket("PASSPORTS") }
    pub async fn account(&self, hash: &str, now: &str) -> Result<Option<Pilgrim>> {
        let db = self.hotels()?;
        let touched = db.prepare(TOUCH_SESSION).bind(&[JsValue::from_str(now),JsValue::from_str(hash)])?.first::<SessionOwner>(None).await?;
        if let Some(owner) = touched {
            let profile = db.prepare(PROFILE).bind(&[JsValue::from_str(hash),JsValue::from_str(now)])?.first::<Pilgrim>(None).await?;
            Ok(profile.filter(|p| p.id == owner.pilgrim_id))
        } else { Ok(None) }
    }
    pub async fn logout(&self, hash: &str, now: &str) -> Result<bool> {
        let owner = self.hotels()?.prepare(REVOKE_SESSION).bind(&[JsValue::from_str(now),JsValue::from_str(hash)])?.first::<SessionOwner>(None).await?;
        Ok(owner.is_some_and(|p| p.pilgrim_id > 0))
    }
    pub async fn authenticate_device(&self, token_hash: &str, pilgrim_id: u64, installation_id: &str, secret: &str, now: &str) -> Result<Option<DevicePrincipal>> {
        if !device_credentials_valid(installation_id, secret) || pilgrim_id == 0 || pilgrim_id > 9_007_199_254_740_991 { return Ok(None); }
        let row = self.hotels()?.prepare(DEVICE_PROOF).bind(&[JsValue::from_str(token_hash),JsValue::from_f64(pilgrim_id as f64),JsValue::from_str(installation_id),JsValue::from_str(now)])?.first::<DeviceRow>(None).await?;
        Ok(row.filter(|r|secret_eq(&r.secret_hash,&sha256_hex(secret))).map(|r|DevicePrincipal {session_id:r.session_id,device_id:r.device_id,is_primary:r.is_primary==1}))
    }
    pub async fn staff_version(&self) -> Result<u64> {
        let state = self.bookings()?.prepare(STAFF_VERSION).first::<StaffVersion>(None).await?;
        Ok(state.map_or(0, |r|r.credential_version))
    }
}
