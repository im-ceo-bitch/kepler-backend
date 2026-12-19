//! Device-scoped APNs sound preference contract. Not an APNs transport.
//! Callers must authorize the device registration or checkout before writing.
pub const BUSINESS_TOPIC: &str = "com.iumrah.root";
pub const PILGRIM_TOPIC: &str = "com.iumrah.app";

#[cfg(test)]
#[test]
fn independent_topics() {
    assert_eq!(BUSINESS_TOPIC, "com.iumrah.root");
    assert_eq!(PILGRIM_TOPIC, "com.iumrah.app");
    assert_ne!(BUSINESS_TOPIC, PILGRIM_TOPIC);
}

pub const BRAND_NOTIFICATION_SOUND: &str = "iumrah-notification.wav";
pub fn valid_mode(mode: &str) -> bool { matches!(mode, "iumrah" | "system") }
pub fn valid_token(token: &str) -> bool { (32..=256).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_hexdigit()) }
pub fn environment(env: &str) -> &'static str { if env == "development" { "development" } else { "production" } }
pub fn apple_sound(mode: Option<&str>) -> &'static str { if mode == Some("iumrah") { BRAND_NOTIFICATION_SOUND } else { "default" } }
pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS notification_sound_preferences_v1 (device_token TEXT NOT NULL, app_bundle_id TEXT NOT NULL, environment TEXT NOT NULL, sound_mode TEXT NOT NULL CHECK(sound_mode IN ('iumrah','system')), updated_at TEXT NOT NULL, PRIMARY KEY(device_token,app_bundle_id,environment))";
pub const SAVE: &str = "INSERT INTO notification_sound_preferences_v1(device_token,app_bundle_id,environment,sound_mode,updated_at) VALUES(?,?,?,?,?) ON CONFLICT(device_token,app_bundle_id,environment) DO UPDATE SET sound_mode=excluded.sound_mode,updated_at=excluded.updated_at";
pub const SEED: &str = "INSERT INTO notification_sound_preferences_v1(device_token,app_bundle_id,environment,sound_mode,updated_at) VALUES(?,?,?,?,?) ON CONFLICT(device_token,app_bundle_id,environment) DO NOTHING";
pub const LOAD: &str = "SELECT sound_mode FROM notification_sound_preferences_v1 WHERE device_token=? AND app_bundle_id=? AND environment=?";

#[cfg(target_arch = "wasm32")]
pub mod d1 {
    use super::*;
    use serde_json::Value;
    use std::collections::{HashMap, HashSet};
    use wasm_bindgen::JsValue;
    use worker::{D1Database, Result};
    type SoundKey = (String, String, String);
    pub type Sounds = HashMap<SoundKey, String>;
    fn key(token: &str, topic: &str, env: &str) -> SoundKey { (token.into(), topic.into(), environment(env).into()) }
    async fn write(db: &D1Database, token: &str, topic: &str, env: &str, mode: &str, now: &str, overwrite: bool) -> Result<Option<String>> {
        if !valid_mode(mode) || !valid_token(token) { return Ok(None); }
        db.prepare(SCHEMA).run().await?;
        let values = [token,topic,environment(env),mode,now].map(JsValue::from_str);
        db.prepare(if overwrite { SAVE } else { SEED }).bind(&values)?.run().await?;
        if overwrite { return Ok(Some(mode.into())); }
        let row = db.prepare(LOAD).bind(&values[..3])?.first::<Value>(None).await?;
        Ok(row.and_then(|r| r["sound_mode"].as_str().map(str::to_owned)))
    }
    /// Optional customization must not break an otherwise valid registration.
    pub async fn save(db: &D1Database, token: &str, topic: &str, env: &str, mode: &str, now: &str) -> Option<String> {
        write(db,token,topic,env,mode,now,true).await.ok().flatten()
    }
    /// Checkout must not overwrite a preference already saved by the device.
    pub async fn seed(db: &D1Database, token: &str, topic: &str, env: &str, mode: &str, now: &str) -> Option<String> {
        write(db,token,topic,env,mode,now,false).await.ok().flatten()
    }
    /// Missing preference table or read error is non-fatal, just like the original.
    pub async fn load(db: &D1Database, devices: &[Value]) -> Sounds {
        let mut seen = HashSet::new();
        let tokens: Vec<_> = devices.iter().filter_map(|r| r["device_token"].as_str()).filter(|v| !v.is_empty() && seen.insert((*v).to_owned())).collect();
        let mut sounds = HashMap::new();
        for chunk in tokens.chunks(40) {
            let sql = format!("SELECT device_token,app_bundle_id,environment,sound_mode FROM notification_sound_preferences_v1 WHERE device_token IN ({})", vec!["?";chunk.len()].join(","));
            let args: Vec<_> = chunk.iter().map(|v| JsValue::from_str(v)).collect();
            let Ok(stmt) = db.prepare(&sql).bind(&args) else { continue; };
            let Ok(result) = stmt.all().await else { continue; };
            let Ok(rows) = result.results::<Value>() else { continue; };
            for row in rows {
                if let (Some(token),Some(topic),Some(env),Some(mode)) = (row["device_token"].as_str(),row["app_bundle_id"].as_str(),row["environment"].as_str(),row["sound_mode"].as_str()) {
                    sounds.insert(key(token,topic,env),mode.into());
                }
            }
        }
        sounds
    }
    pub fn sound_for(sounds: &Sounds, token: &str, topic: &str, env: &str) -> &'static str { apple_sound(sounds.get(&key(token,topic,env)).map(String::as_str)) }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_sound_modes() {
        assert!(valid_mode("iumrah")); assert!(valid_mode("system"));
        for mode in ["", "default", "../../file.wav", "IUMRAH"] { assert!(!valid_mode(mode)); }
        assert_eq!(apple_sound(Some("iumrah")), BRAND_NOTIFICATION_SOUND);
        assert_eq!(apple_sound(Some("system")), "default");
        assert_eq!(apple_sound(None), "default");
    }
    #[test]
    fn token_and_environment_contract() {
        assert!(valid_token(&"Ab".repeat(16))); assert!(valid_token(&"a".repeat(256)));
        assert!(!valid_token(&"a".repeat(31))); assert!(!valid_token(&"a".repeat(257)));
        assert!(!valid_token("android-fcm-token"));
        assert_eq!(environment("development"),"development");
        assert_eq!(environment(""),"production");
    }
}
