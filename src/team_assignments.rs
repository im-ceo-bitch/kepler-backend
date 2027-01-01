use serde_json::{json, Value};

// Order matches business26_team_permissions.sql. Ownership is always a
// separate verified handoff, never a selectable duty or a client-side flag.
const DUTIES: [&str; 5] = ["admin", "sales", "booking", "cashier", "guide"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Assignment {
    pub(super) mask: u8,
    explicit: bool,
}

impl Assignment {
    pub(super) fn parse(body: &Value) -> Option<Self> {
        let role = body.get("role")?.as_str()?;
        let Some(raw) = body.get("duties") else {
            let mask = match role {
                "admin" => 7,
                "operator" => 6,
                "viewer" => 0,
                "cashier" => 8,
                "guide" => 16,
                _ => return None,
            };
            return Some(Self { mask, explicit: false });
        };
        let names = raw.as_array()?;
        if !(1..=DUTIES.len()).contains(&names.len()) {
            return None;
        }
        let mut mask = 0;
        for name in names {
            let name = name.as_str()?;
            let bit = 1 << DUTIES.iter().position(|key| *key == name)?;
            if mask & bit != 0 {
                return None;
            }
            mask |= bit;
        }
        let assignment = Self { mask, explicit: true };
        (role == assignment.base()).then_some(assignment)
    }

    pub(super) fn base(self) -> &'static str {
        if self.mask & 1 != 0 { "admin" }
        else if self.mask & 6 != 0 { "operator" }
        else { "viewer" }
    }

    pub(super) fn explicit_flag(self) -> &'static str {
        if self.explicit { "1" } else { "0" }
    }
}

pub(crate) fn duty_names(mask: u8) -> Value {
    Value::Array(DUTIES.iter().enumerate()
        .filter_map(|(i, name)| (mask & (1 << i) != 0).then(|| json!(name)))
        .collect())
}

pub(crate) fn expose_duties(items: &mut [Value]) {
    for item in items {
        if let Some(mask) = item.as_object_mut().and_then(|obj| obj.remove("dutyMask")) {
            // Omit duties only for legacy memberships. An explicit empty array
            // means the last cashier grant was withdrawn and must stay empty.
            if mask.is_null() {
                continue;
            }
            let mask = mask.as_f64()
                .filter(|n| (0.0..=31.0).contains(n) && n.fract() == 0.0)
                .unwrap_or(0.0) as u8;
            item["duties"] = duty_names(mask);
        }
    }
}
