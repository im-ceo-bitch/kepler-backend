//! The public turn contract and event state machine. No network or identity data in Wasm.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Message {
    role: String,
    text: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Turn {
    v: u8,
    run_id: String,
    locale: String,
    mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    city: Option<String>,
    #[serde(default)]
    messages: Vec<Message>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    travel: Option<Travel>,
}

// The opt-in request extension never contains a price, an authorization
// token or a booking identifier. Context is parsed again at the domain boundary.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Travel {
    v: u8,
    #[serde(
        default,
        deserialize_with = "read_renderer",
        skip_serializing_if = "Option::is_none"
    )]
    render: Option<u8>,
    #[serde(
        default,
        deserialize_with = "read_renderer",
        skip_serializing_if = "Option::is_none"
    )]
    controls: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    context: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    query: Option<TripQuery>,
}

// Absence means a v1 text/offer client. Explicit null, strings and floats
// must not silently change the negotiated representation.
fn read_renderer<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u8>, D::Error> {
    u8::deserialize(d).map(Some)
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TripQuery {
    origin: String,
    start: String,
    end: String,
    adults: u8,
    children: u8,
    infants: u8,
    rooms: u8,
    route: String,
    direct: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    medina_nights: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    budget_usd: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    train: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    budget_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    min_stars: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hotel_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    amenity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_walk_meters: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    needs_accessible_room: Option<bool>,
}

fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            14 => b == b'4',
            19 => matches!(b, b'8' | b'9' | b'a' | b'b'),
            _ => b.is_ascii_hexdigit() && !b.is_ascii_uppercase(),
        })
}

fn normalize(raw: &str) -> Option<String> {
    if raw.len() > 32768 {
        return None;
    }
    let mut t: Turn = serde_json::from_str(raw).ok()?;
    if t.v != 1
        || !uuid(&t.run_id)
        || !matches!(
            t.locale.as_str(),
            "ru" | "en" | "uz" | "uz-cyrl" | "ar" | "tr" | "id" | "ms"
        )
    {
        return None;
    }
    if let Some(extra) = &t.travel {
        if t.mode != "chat"
            || extra.v != 1
            || extra.render.is_some_and(|v| v != 1)
            || extra
                .controls
                .is_some_and(|v| v != 1 || extra.render != Some(1))
            || extra
                .context
                .as_ref()
                .is_some_and(|s| s.len() > 2048 || s.is_empty())
        {
            return None;
        }
        if let Some(q) = &extra.query {
            if q.origin.len() != 3
                || q.start.len() != 10
                || q.end.len() != 10
                || !matches!(q.route.as_str(), "makkah" | "makkahFirst" | "madinahFirst")
                || !(1..=9).contains(&q.adults)
                || !(1..=q.adults).contains(&q.rooms)
                || q.infants > q.adults
                || u16::from(q.adults) + u16::from(q.children) + u16::from(q.infants) > 9
                || q.budget_usd.is_some_and(|n| !(1..=1000000).contains(&n))
            {
                return None;
            }
        }
    }
    match t.mode.as_str() {
        "hotels"
            if t.messages.is_empty() && matches!(t.city.as_deref(), Some("Makkah" | "Madinah")) =>
        {
            ()
        }
        "chat"
            if t.city.is_none()
                && (1..=9).contains(&t.messages.len())
                && t.messages.len() % 2 == 1 =>
        {
            for (i, m) in t.messages.iter_mut().enumerate() {
                let role = if i % 2 == 0 { "user" } else { "assistant" };
                if m.role != role
                    || m.text.trim().is_empty()
                    || m.text.len() > 6000
                    || m.text
                        .chars()
                        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                {
                    return None;
                }
                m.text = m.text.trim().into();
            }
        }
        _ => return None,
    }
    serde_json::to_string(&t).ok()
}

// An empty result always fails closed at the JS transport boundary.
#[wasm_bindgen]
pub fn validate_turn(raw: &str) -> String {
    normalize(raw).unwrap_or_default()
}

// The only permitted model suggestion is a local presentation affordance.
// No destination, credentials, object IDs or mutation can be supplied.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionFrame {
    #[serde(rename = "type")]
    event: String,
    action: Action,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Action {
    v: u8,
    kind: String,
}

fn valid_action(raw: &str) -> bool {
    serde_json::from_str::<ActionFrame>(raw).is_ok_and(|frame| {
        frame.event == "action"
            && frame.action.v == 1
            && matches!(
                frame.action.kind.as_str(),
                "review" | "edit" | "trips" | "care"
            )
    })
}

#[wasm_bindgen]
pub struct Events {
    run: String,
    seq: u32,
    phase: u8,
    has_content: bool,
    controls: bool,
    total: usize,
}

#[wasm_bindgen]
impl Events {
    #[wasm_bindgen(constructor)]
    pub fn new(run: String) -> Events {
        Events {
            run,
            seq: 0,
            phase: 0,
            has_content: false,
            controls: false,
            total: 0,
        }
    }
    /// Called by the trusted router after negotiation, never by model output.
    pub fn enable_controls(&mut self) {
        if self.phase == 0 {
            self.controls = true;
        }
    }

    pub fn push(&mut self, raw: &str) -> String {
        if !uuid(&self.run) || self.phase == 3 || raw.len() > 48000 {
            return String::new();
        }
        let Ok(mut e) = serde_json::from_str::<Value>(raw) else {
            return String::new();
        };
        let Some(kind) = e["type"].as_str() else {
            return String::new();
        };
        let keys = e.as_object().map_or(0, |o| o.len());
        match kind {
            "start" if self.phase == 0 && keys == 1 => self.phase = 1,
            "search" if self.phase == 1 && keys == 1 && !self.has_content => self.phase = 2,
            "hotels"
                if self.phase == 2
                    && keys == 2
                    && e["hotels"].as_array().is_some_and(|a| a.len() <= 3) =>
            {
                self.has_content = true;
                self.phase = 1;
            }
            "action" if self.controls && self.phase == 2 && self.seq == 2 && valid_action(raw) => {
                self.phase = 5;
            }
            "delta" if self.phase == 5 && keys == 2 => {
                // A suggestion needs exactly one bounded, server-localized explanation.
                let Some(text) = e["text"].as_str() else {
                    return String::new();
                };
                if text.trim().is_empty() || text.len() > 1024 || text.chars().any(char::is_control)
                {
                    return String::new();
                }
                self.total = text.len();
                self.has_content = true;
                self.phase = 6;
            }
            "travel" if self.phase == 2 && keys == 2 => {
                let t = &e["travel"];
                if t["v"] != 1
                    || !t["revision"].as_u64().is_some_and(|n| n > 0)
                    || !t["observedAt"].is_u64()
                    || !t["context"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty() && s.len() <= 2048)
                    || !matches!(t["source"].as_str(), Some("pilot" | "kepler"))
                {
                    return String::new();
                }
                let Some(items) = t["offers"].as_array() else {
                    return String::new();
                };
                match t["status"].as_str() {
                    Some("ready" | "overBudget")
                        if (1..=3).contains(&items.len()) && t["expiresAt"].is_u64() =>
                    {
                        ()
                    }
                    Some("clarify" | "partial" | "empty" | "unavailable" | "stale")
                        if items.is_empty() =>
                    {
                        ()
                    }
                    _ => return String::new(),
                }
                self.phase = 4; // only explanation text may follow. A bare draft is incomplete.
            }
            "delta" if (self.phase == 1 || self.phase == 4) && keys == 2 && self.seq < 4096 => {
                let Some(s) = e["text"].as_str() else {
                    return String::new();
                };
                if s.is_empty() || self.total + s.len() > 64000 {
                    return String::new();
                }
                if self.phase == 4 && !s.trim().is_empty() {
                    self.phase = 1;
                }
                self.total += s.len();
                self.has_content |= !s.trim().is_empty();
            }
            "error" if self.phase > 0 && keys == 2 && e["code"].is_string() => self.phase = 3,
            "done" if matches!(self.phase, 1 | 6) && self.has_content && keys == 1 => {
                self.phase = 3
            }
            _ => return String::new(),
        }
        self.seq += 1;
        e["v"] = json!(1);
        e["runId"] = json!(self.run);
        e["seq"] = json!(self.seq);
        e.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "109ad21a-8d07-4333-b15a-8a773dffe701";
    #[test]
    fn renderer_is_opt_in_and_versioned() {
        let mut t = json!({"v":1,"runId":ID,"locale":"ru","mode":"chat","messages":[{"role":"user","text":"Trip"}],"travel":{"v":1}});
        let result = |t: &Value| serde_json::from_str::<Value>(&validate_turn(&t.to_string())).ok();
        assert_eq!(result(&t).as_ref(), Some(&t));
        t["travel"]["render"] = json!(1);
        assert_eq!(result(&t).as_ref(), Some(&t));
        for bad in [
            json!(0),
            json!(2),
            json!(-1),
            json!(1.0),
            json!(true),
            json!("1"),
            json!(null),
        ] {
            t["travel"]["render"] = bad;
            assert!(result(&t).is_none());
        }
        t["travel"] = json!({"v":1,"render":1,"rich":{"v":1}});
        assert!(result(&t).is_none());
    }
    #[test]
    fn server_projection_passes_only_in_ordered_frames() {
        let mut events = Events::new(ID.into());
        let event = json!({"type":"travel","travel":{"v":1,"source":"pilot","status":"ready","observedAt":1,"revision":1,"offers":[{"id":ID}],"expiresAt":60,"context":"{}","rich":{"v":1,"id":ID}}});
        assert!(!events.push(r#"{"type":"start"}"#).is_empty());
        assert!(!events.push(r#"{"type":"search"}"#).is_empty());
        let frame: Value = serde_json::from_str(&events.push(&event.to_string())).unwrap();
        assert_eq!(frame["travel"], event["travel"]);
        assert_eq!(frame["seq"], 3);
        assert!(events.push(r#"{"type":"done"}"#).is_empty());
    }
    #[test]
    fn schema_and_role_isolation() {
        let mut t = json!({"v":1,"runId":ID,"mode":"chat","locale":"ru","messages":[{"role":"user","text":"  Мекка  "}]});
        assert!(validate_turn(&t.to_string()).contains("\"Мекка\""));
        t["messages"][0]["role"] = json!("system");
        assert!(validate_turn(&t.to_string()).is_empty());
        t["messages"][0]["role"] = json!("user");
        t["bookingId"] = json!("other");
        assert!(validate_turn(&t.to_string()).is_empty());
        let mut h = json!({"v":1,"runId":ID,"mode":"hotels","locale":"en","city":"Makkah"});
        assert!(!validate_turn(&h.to_string()).is_empty());
        h["city"] = json!("https://example.com");
        assert!(validate_turn(&h.to_string()).is_empty());
    }
    #[test]
    fn ordering_and_single_terminal() {
        let mut s = Events::new(ID.to_string());
        for (kind, ok) in [
            ("done", false),
            ("start", true),
            ("start", false),
            ("search", true),
            ("done", false),
        ] {
            assert_eq!(!s.push(&json!({"type":kind}).to_string()).is_empty(), ok);
        }
        assert!(!s.push(r#"{"type":"hotels","hotels":[]}"#).is_empty());
        assert!(!s.push(r#"{"type":"done"}"#).is_empty());
        assert!(s.push(r#"{"type":"error","code":"late"}"#).is_empty());
        assert_eq!(s.seq, 4);
    }
}

#[cfg(test)]
mod travel_tests {
    use super::*;
    const ID: &str = "109ad21a-8d07-4333-b15a-8a773dffe701";
    #[test]
    fn draft_cannot_set_totals_or_cross_modes() {
        let mut t = json!({"v":1,"runId":ID,"locale":"ru","mode":"chat","messages":[{"role":"user","text":"Trip"}],"travel":{"v":1,"query":{"adults":2,"children":0,"infants":0,"rooms":1,"route":"makkah","origin":"TAS","start":"2028-02-01","end":"2028-02-09","direct":true}}});
        assert!(!validate_turn(&t.to_string()).is_empty());
        t["travel"]["query"]["totalCents"] = json!(5);
        assert!(validate_turn(&t.to_string()).is_empty());
        t["travel"] = json!({"v":1,"context":"x".repeat(2049)});
        assert!(validate_turn(&t.to_string()).is_empty());
        t["travel"] = json!({"v":1});
        t["mode"] = json!("hotels");
        t["city"] = json!("Makkah");
        t["messages"] = json!([]);
        assert!(validate_turn(&t.to_string()).is_empty());
    }
    #[test]
    fn draft_needs_search_and_text() {
        let mut e = Events::new(ID.into());
        let travel=json!({"type":"travel","travel":{"v":1,"source":"pilot","status":"clarify","observedAt":1,"revision":1,"offers":[],"context":"{}"}}).to_string();
        assert!(!e.push(r#"{"type":"start"}"#).is_empty());
        assert!(e.push(&travel).is_empty());
        assert!(!e.push(r#"{"type":"search"}"#).is_empty());
        assert!(!e.push(&travel).is_empty());
        assert!(e.push(r#"{"type":"done"}"#).is_empty());
        assert!(e.push(&travel).is_empty());
        assert!(!e.push(r#"{"type":"delta","text":"Where?"}"#).is_empty());
        assert!(!e.push(r#"{"type":"done"}"#).is_empty());
    }
}

#[cfg(test)]
mod action_tests {
    use super::*;
    const ID: &str = "109ad21a-8d07-4333-b15a-8a773dffe701";
    const START: &str = r#"{"type":"start"}"#;
    const SEARCH: &str = r#"{"type":"search"}"#;
    const CARE: &str = r#"{"type":"action","action":{"v":1,"kind":"care"}}"#;
    const TEXT: &str = r#"{"type":"delta","text":"Review the draft."}"#;
    const DONE: &str = r#"{"type":"done"}"#;

    #[test]
    fn strict_control_negotiation() {
        let mut t = json!({"v":1,"runId":ID,"locale":"ru","mode":"chat","messages":[{"role":"user","text":"Trip"}],"travel":{"v":1,"render":1,"controls":1}});
        let validate =
            |x: &Value| serde_json::from_str::<Value>(&validate_turn(&x.to_string())).ok();
        assert_eq!(validate(&t).as_ref(), Some(&t));
        for bad in [
            json!(0),
            json!(2),
            json!(-1),
            json!(1.0),
            json!(true),
            json!("1"),
            json!(null),
            json!({"kind":"care"}),
        ] {
            t["travel"]["controls"] = bad;
            assert!(validate(&t).is_none());
        }
        t["travel"] = json!({"v":1,"controls":1});
        assert!(validate(&t).is_none());
        t["travel"] = json!({"v":1,"controls":1,"render":1,"kind":"care"});
        assert!(validate(&t).is_none());
        t["travel"] = json!({"v":1,"render":1});
        t["action"] = json!({"kind":"review"});
        assert!(validate(&t).is_none());
    }

    #[test]
    fn old_clients_and_late_opt_in_never_get_actions() {
        let mut e = Events::new(ID.into());
        assert!(!e.push(START).is_empty());
        e.enable_controls();
        assert!(!e.push(SEARCH).is_empty());
        assert!(e.push(CARE).is_empty());
        assert!(e.push(DONE).is_empty());
        assert!(!e.push(r#"{"type":"error","code":"incomplete"}"#).is_empty());
        assert!(e.push(CARE).is_empty());
    }

    #[test]
    fn action_allowlist_is_closed_and_ordered() {
        for kind in ["review", "edit", "trips", "care"] {
            let mut e = Events::new(ID.into());
            e.enable_controls();
            assert!(!e.push(START).is_empty());
            assert!(e.push(CARE).is_empty());
            assert!(!e.push(SEARCH).is_empty());
            for raw in [
                r#"{"type":"action","action":{"v":2,"kind":"care"}}"#,
                r#"{"type":"action","action":{"v":1,"kind":"commit"}}"#,
                r#"{"type":"action","action":{"v":1,"kind":"care","href":"https://example.invalid/"}}"#,
                r#"{"type":"action","action":{"v":1,"kind":"cancel","kind":"care"}}"#,
                r#"{"type":"action","action":{"v":1,"kind":"trips"},"bookingID":"foreign"}"#,
            ] {
                assert!(e.push(raw).is_empty());
            }
            let frame = json!({"type":"action","action":{"v":1,"kind":kind}});
            let wire: Value = serde_json::from_str(&e.push(&frame.to_string())).unwrap();
            assert_eq!(wire["seq"], 3);
            assert_eq!(wire["action"], frame["action"]);
            assert!(e.push(CARE).is_empty());
            assert!(e.push(DONE).is_empty());
            assert!(e.push(r#"{"type":"delta","text":"  "}"#).is_empty());
            assert!(!e.push(TEXT).is_empty());
            assert!(e.push(TEXT).is_empty());
            assert!(!e.push(DONE).is_empty());
            assert!(e.push(DONE).is_empty());
            assert_eq!(e.seq, 5);
        }
    }
}
