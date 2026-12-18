//! Public services contract from the canonical Business backend. No database or paid API.
use serde_json::{json, Map, Value};
use std::sync::LazyLock;
use url::Url;

pub const ORIGIN: &str = "https://coaqrsapnpyutsxflsru.supabase.co";
pub const MAX_AUDIO_BYTES: usize = 25 * 1024 * 1024;
static CATALOG: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("advisor_catalog.json")).expect("reviewed advisor catalog")
});
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind { Fx, Weather, Prayer, Audio }
impl Kind {
    pub fn ttl(self) -> u32 { match self { Self::Fx => 3600, Self::Weather => 900, Self::Prayer => 21600, Self::Audio => 86400 } }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdvisorKind { Translations, Audio }
impl AdvisorKind {
    pub fn field(self) -> &'static str { match self { Self::Translations => "translations", Self::Audio => "audio" } }
    pub fn tables(self) -> [&'static str; 2] { match self { Self::Translations => ["translations2", "translations"], Self::Audio => ["audio_urls", "audio"] } }
    pub fn select(self) -> &'static str { match self { Self::Translations => "key,value", Self::Audio => "key,url" } }
}
#[derive(Debug, PartialEq, Eq)]
pub enum Plan { Health, Fetch(Kind, String), Advisor(AdvisorKind, String), Audio(String, String) }
#[derive(Debug, PartialEq, Eq)]
pub struct ApiError(pub u16, pub &'static str);
fn error(status: u16, code: &'static str) -> ApiError { ApiError(status, code) }
fn language(s: &str) -> bool { s.len() == 2 && s.bytes().all(|b| b.is_ascii_lowercase()) }
pub fn live_language(s: &str) -> bool { matches!(s, "ar"|"bn"|"en"|"fr"|"id"|"kk"|"ms"|"ru"|"tr"|"uz") }
fn audio_key(s: &str) -> bool { !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') }
pub fn valid_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[2] != b'-' || b[5] != b'-' || b.iter().enumerate().any(|(i,c)| i != 2 && i != 5 && !c.is_ascii_digit()) { return false; }
    let d = s[..2].parse::<u32>().unwrap_or(0);
    let m = s[3..5].parse::<u32>().unwrap_or(0);
    let y = s[6..].parse::<u32>().unwrap_or(0);
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m { 1|3|5|7|8|10|12 => 31, 4|6|9|11 => 30, 2 if leap => 29, 2 => 28, _ => 0 };
    (2020..=2100).contains(&y) && d > 0 && d <= days
}
pub fn known_key(kind: AdvisorKind, key: &str) -> bool {
    CATALOG[kind.field()].as_object().is_some_and(|langs| langs.values().any(|entries| entries.as_object().is_some_and(|m| m.contains_key(key))))
}
pub fn plan(method: &str, url: &Url) -> Result<Plan, ApiError> {
    if method != "GET" { return Err(error(405,"METHOD_NOT_ALLOWED")); }
    let p = url.path();
    let param = |key: &str| url.query_pairs().find(|(k,_)| k == key).map(|(_,v)|v.into_owned()).unwrap_or_default();
    match p {
        "/api/services/health" => Ok(Plan::Health),
        "/api/services/fx" => Ok(Plan::Fetch(Kind::Fx,"https://cbu.uz/en/arkhiv-kursov-valyut/json/".into())),
        "/api/services/prayer"|"/api/services/weather" => {
            let (lat,lon) = match param("city").as_str() { "makkah" => ("21.4225","39.8262"), "madinah" => ("24.4672","39.6111"), _ => return Err(error(400,"INVALID_CITY")) };
            if p.ends_with("/weather") { return Ok(Plan::Fetch(Kind::Weather,format!("https://api.met.no/weatherapi/locationforecast/2.0/compact?lat={lat}&lon={lon}"))); }
            let date = param("date");
            if !valid_date(&date) { return Err(error(400,"INVALID_DATE")); }
            Ok(Plan::Fetch(Kind::Prayer,format!("https://api.aladhan.com/v1/timings/{date}?latitude={lat}&longitude={lon}&method=4&school=0")))
        }
        "/api/services/advisor/translations"|"/api/services/advisor/audio" => {
            let lang = param("lang");
            if !language(&lang) { return Err(error(400,"INVALID_LANGUAGE")); }
            let kind = if p.ends_with("/translations") { AdvisorKind::Translations } else { AdvisorKind::Audio };
            Ok(Plan::Advisor(kind,lang))
        }
        _ => {
            if let Some(rest) = p.strip_prefix("/api/services/advisor/audio/") {
                if let Some((lang,key)) = rest.split_once('/') {
                    if language(lang) && audio_key(key) && known_key(AdvisorKind::Audio,key) { return Ok(Plan::Audio(lang.into(),key.into())); }
                    if language(lang) && audio_key(key) { return Err(error(404,"AUDIO_NOT_FOUND")); }
                }
            }
            Err(error(404,"NOT_FOUND"))
        }
    }
}
pub fn health() -> Value { json!({"ok":true,"service":"iumrah-public-services","release":"v21-rc","advisorLanguages":CATALOG["translations"].as_object().map_or(0,Map::len),"audioLanguages":CATALOG["audio"].as_object().map_or(0,Map::len)}) }
pub fn valid_audio(value: &str) -> Option<String> {
    let u = Url::parse(value).ok()?;
    if u.origin().ascii_serialization() != ORIGIN || !u.username().is_empty() || u.password().is_some() || u.query().is_some() || u.fragment().is_some() || !u.path().starts_with("/storage/v1/object/public/") || !u.path().to_ascii_lowercase().ends_with(".mp3") { return None; }
    Some(u.to_string())
}
pub fn filtered_live(kind: AdvisorKind, rows: &Value) -> Map<String,Value> {
    let mut out = Map::new();
    if let Some(rows) = rows.as_array() {
        for row in rows {
            let Some(key) = row["key"].as_str().filter(|k|known_key(kind,k)) else { continue; };
            let value = match kind { AdvisorKind::Translations => row["value"].as_str().map(str::to_owned), AdvisorKind::Audio => row["url"].as_str().and_then(valid_audio) };
            if let Some(value) = value.filter(|v| !v.is_empty() && v.encode_utf16().count() <= 50_000) { out.insert(key.into(),Value::String(value)); }
        }
    }
    out
}
pub fn merged(kind: AdvisorKind, lang: &str, live: Map<String,Value>) -> Map<String,Value> {
    let mut out = CATALOG[kind.field()][lang].as_object().cloned().unwrap_or_default();
    out.extend(live);
    out
}
pub fn entries(kind: AdvisorKind, lang: &str, live: Map<String,Value>) -> Value {
    Value::Array(merged(kind,lang,live).into_iter().map(|(key,value)|match kind {
        AdvisorKind::Translations => json!({"key":key,"value":value}),
        AdvisorKind::Audio => json!({"key":key,"url":format!("/api/services/advisor/audio/{lang}/{key}")}),
    }).collect())
}
pub fn audio_source(lang: &str,key: &str,live: Map<String,Value>) -> Option<String> {
    merged(AdvisorKind::Audio,lang,live).get(key).and_then(Value::as_str).and_then(valid_audio)
}
pub fn valid_upstream(kind: Kind, data: &Value) -> bool {
    match kind {
        Kind::Prayer => data["code"].as_f64() == Some(200.0) && data["data"]["timings"]["Fajr"].is_string(),
        Kind::Weather => data["properties"]["timeseries"].as_array().is_some_and(|v|!v.is_empty()),
        Kind::Fx => data.as_array().is_some_and(|rows| rows.iter().any(|row| {
            let rate = match &row["Rate"] { Value::String(s) => s.clone(), Value::Number(n) => n.to_string(), _ => String::new() };
            row["Ccy"].as_str() == Some("USD") && rate.replace(' ', "").replacen(',',".",1).trim().parse::<f64>().is_ok_and(|n| n.is_finite() && n>0.0)
        })),
        Kind::Audio => false,
    }
}
pub fn audio_content_type(value: &str) -> Option<String> {
    let ct = value.split(';').next()?.to_ascii_lowercase();
    matches!(ct.as_str(),"audio/mpeg"|"audio/mp3"|"audio/mp4"|"audio/x-m4a"|"application/octet-stream").then_some(ct)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(path: &str) -> Result<Plan,ApiError> { plan("GET",&Url::parse(&format!("https://example.test{path}")).unwrap()) }
    #[test]
    fn route_and_calendar_contract() {
        assert!(valid_date("29-02-2024")); assert!(!valid_date("29-02-2100")); assert!(!valid_date("31-02-2026")); assert!(!valid_date("０1-01-2026"));
        assert_eq!(request("/api/services/weather?city=madinah"),Ok(Plan::Fetch(Kind::Weather,"https://api.met.no/weatherapi/locationforecast/2.0/compact?lat=24.4672&lon=39.6111".into())));
        assert_eq!(request("/api/services/weather?city=constructor"),Err(ApiError(400,"INVALID_CITY")));
        assert_eq!(request("/api/services/advisor/audio?lang=__proto__"),Err(ApiError(400,"INVALID_LANGUAGE")));
        assert_eq!(request("/api/services/advisor/audio/en/unknown"),Err(ApiError(404,"AUDIO_NOT_FOUND")));
        assert_eq!(plan("POST",&Url::parse("https://example.test/api/services/fx").unwrap()),Err(ApiError(405,"METHOD_NOT_ALLOWED")));
    }
    #[test]
    fn exact_catalog_and_safe_overrides() {
        for kind in [AdvisorKind::Translations,AdvisorKind::Audio] {
            for (lang,map) in CATALOG[kind.field()].as_object().unwrap() {
                let rows=entries(kind,lang,Map::new());
                assert_eq!(rows.as_array().unwrap().len(),map.as_object().unwrap().len());
                for row in rows.as_array().unwrap() {
                    let key=row["key"].as_str().unwrap();
                    match kind {
                        AdvisorKind::Translations => assert_eq!(row["value"],map[key]),
                        AdvisorKind::Audio => assert_eq!(audio_source(lang,key,Map::new()).as_deref(),map[key].as_str()),
                    }
                }
            }
        }
        let rows=json!([{"key":"tawaf_1","url":"https://evil.example/recording.mp3"}]);
        assert!(filtered_live(AdvisorKind::Audio,&rows).is_empty());
        assert!(audio_source("en","tawaf_1",Map::new()).is_some());
        assert_eq!(entries(AdvisorKind::Audio,"fr",Map::new()),json!([]));
        assert!(valid_audio(&format!("{ORIGIN}/storage/v1/object/public/a.mp3?token=x")).is_none());
    }
    #[test]
    fn provider_shape_checks() {
        assert!(valid_upstream(Kind::Prayer,&json!({"code":200,"data":{"timings":{"Fajr":"05:00"}}})));
        assert!(valid_upstream(Kind::Weather,&json!({"properties":{"timeseries":[{}]}})));
        assert!(valid_upstream(Kind::Fx,&json!([{"Ccy":"USD","Rate":"12 000,50"}])));
        assert!(!valid_upstream(Kind::Fx,&json!([{"Ccy":"USD","Rate":"-1"}])));
        assert_eq!(audio_content_type("audio/mpeg; charset=binary").as_deref(),Some("audio/mpeg"));
        assert!(audio_content_type("text/html").is_none());
    }
}

#[cfg(test)]
mod legacy_oracle {
    use super::*;
    #[test]
    fn original_request_vectors() {
        let cases: Value = serde_json::from_str(include_str!("../tests/fixtures/public-services-oracle.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let url = Url::parse(&format!("https://example.test{}",case["path"].as_str().unwrap())).unwrap();
            let method = case["method"].as_str().unwrap();
            let (status,error,upstream,count) = match plan(method,&url) {
                Err(ApiError(status,error)) => (status,Some(error),None,None),
                Ok(Plan::Health) => (200,None,None,None),
                Ok(Plan::Fetch(_,url)) => (502,Some("UPSTREAM_UNAVAILABLE"),Some(url),None),
                Ok(Plan::Advisor(kind,lang)) => (200,None,None,Some(entries(kind,&lang,Map::new()).as_array().unwrap().len() as u64)),
                Ok(Plan::Audio(lang,key)) => match audio_source(&lang,&key,Map::new()) {
                    Some(url) => (502,Some("UPSTREAM_UNAVAILABLE"),Some(url),None),
                    None => (404,Some("AUDIO_NOT_FOUND"),None,None),
                },
            };
            assert_eq!(json!([status,error,upstream,count]),json!([case["status"],case["error"],case["upstream"],case["bodyCount"]]),"{method} {url}");
        }
    }
}
