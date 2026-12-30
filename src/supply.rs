//! A quote is a snapshot, not a reservation. Availability is checked again in
//! the guarded INSERT, across every service day, even for a single-night stay.
use serde_json::{json, Value};

#[cfg(target_arch = "wasm32")]
mod http;
#[cfg(target_arch = "wasm32")]
pub(crate) use http::dispatch;
#[cfg(test)]
mod tests;

const DAY: i64 = 86400;
const MAX_MONEY: i64 = 9_000_000_000_000_000; // also exact on the JS/D1 boundary
type Check<T> = Result<T, &'static str>;
const INVALID: &str = "INVALID_SUPPLY_FIELDS";
const CONFLICT: &str = "SUPPLY_CHANGED";

fn n(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(-1)
}
fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn fields(v: &Value, keys: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|m| m.keys().all(|k| keys.contains(&k.as_str())))
}
fn uuid(id: &str) -> bool {
    id.len() == 36
        && id != "00000000-0000-0000-0000-000000000000"
        && id.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
fn identifier(id: &str) -> bool {
    uuid(id) && id == id.to_ascii_lowercase()
}
fn text(v: &str, limit: usize, multi: bool) -> bool {
    !v.is_empty()
        && v == v.trim()
        && v.chars().count() <= limit
        && !v.chars().any(|c| {
            (c.is_control() && !(multi && c == '\n'))
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
}
fn component(v: &str) -> bool {
    matches!(
        v,
        "hotel" | "flight" | "transfer" | "meal" | "guide" | "visa" | "ziyarat" | "other"
    )
}
fn unit(v: &str, kind: &str) -> bool {
    match kind {
        "hotel" => v == "room_night",
        "flight" => v == "person",
        _ => matches!(v, "room_night" | "person" | "group"),
    }
}
fn currency(v: &str) -> bool {
    matches!(v, "USD" | "EUR" | "SAR" | "UZS")
}
fn dates(v: &Value, span: i64) -> bool {
    let (a, b) = (n(v, "startDay"), n(v, "endDay"));
    (0..=47846).contains(&a) && (a..=47846.min(a + span)).contains(&b)
}
fn priced(v: &Value) -> bool {
    (0..=100000).contains(&n(v, "capacity")) && (1..=1_000_000_000).contains(&n(v, "tariffMinor"))
}
fn valid_stock(v: &Value) -> bool {
    let Some(exceptions) = v["exceptions"].as_array() else {
        return false;
    };
    if !v["contractIDs"].is_null() {
        let Some(ids) = v["contractIDs"].as_array() else {
            return false;
        };
        let mut seen = std::collections::BTreeSet::new();
        if ids.len() > 100
            || (ids.is_empty() && v["published"] != true)
            || !ids
                .iter()
                .all(|id| id.as_str().is_some_and(|s| identifier(s) && seen.insert(s)))
        {
            return false;
        }
    }
    let code = s(v, "code");
    let kind = s(v, "component");
    if !(fields(
        v,
        &[
            "id",
            "revision",
            "component",
            "code",
            "title",
            "unit",
            "currency",
            "capacity",
            "tariffMinor",
            "startDay",
            "endDay",
            "releaseDays",
            "paymentDays",
            "cancelDays",
            "depositBps",
            "holdMinutes",
            "published",
            "archived",
            "exceptions",
            "contractIDs",
        ],
    ) && identifier(s(v, "id"))
        && (0..1_000_000_000).contains(&n(v, "revision"))
        && component(kind)
        && (1..=48).contains(&code.len())
        && code.bytes().all(|b| {
            b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_')
        })
        && text(s(v, "title"), 120, false)
        && unit(s(v, "unit"), kind)
        && currency(s(v, "currency"))
        && dates(v, 730)
        && priced(v)
        && ["releaseDays", "paymentDays", "cancelDays"]
            .iter()
            .all(|k| (0..=3650).contains(&n(v, k)))
        && (0..=10000).contains(&n(v, "depositBps"))
        && (5..=1440).contains(&n(v, "holdMinutes"))
        && v["published"].is_boolean()
        && v["archived"].is_boolean()
        && exceptions.len() <= 32)
    {
        return false;
    }
    let mut ranges = Vec::new();
    for row in exceptions {
        let (start, end) = (n(row, "startDay"), n(row, "endDay"));
        if !fields(row, &["startDay", "endDay", "capacity", "tariffMinor"])
            || !priced(row)
            || !dates(row, 730)
            || start < n(v, "startDay")
            || end > n(v, "endDay")
            || ranges.iter().any(|&(a, b)| start <= b && end >= a)
        {
            return false;
        }
        ranges.push((start, end));
    }
    true
}
fn valid_spec(v: &Value) -> bool {
    let kind = s(v, "component");
    let has = |k: &str| !v[k].is_null();
    let pair =
        |id: &str, rev: &str| (!has(id) && !has(rev)) || (identifier(s(v, id)) && n(v, rev) > 0);
    let manual = [
        "manualName",
        "manualUnit",
        "manualCurrency",
        "manualTariffMinor",
    ];
    let clean = manual.iter().all(|key| !has(key));
    fields(
        v,
        &[
            "departure",
            "groupID",
            "component",
            "source",
            "startDay",
            "endDay",
            "quantity",
            "listingID",
            "listingRevision",
            "contractID",
            "contractRevision",
            "manualName",
            "manualUnit",
            "manualCurrency",
            "manualTariffMinor",
        ],
    ) && uuid(s(v, "departure"))
        && uuid(s(v, "groupID"))
        && component(kind)
        && dates(v, if kind == "flight" { 0 } else { 30 })
        && (1..=1000).contains(&n(v, "quantity"))
        && pair("listingID", "listingRevision")
        && pair("contractID", "contractRevision")
        && match s(v, "source") {
            "catalog" => clean && has("listingID") && !has("contractID"),
            "contract" => clean && has("contractID"),
            "manual" => {
                !has("listingID")
                    && !has("contractID")
                    && text(s(v, "manualName"), 120, false)
                    && unit(s(v, "manualUnit"), kind)
                    && currency(s(v, "manualCurrency"))
                    && (1..=1_000_000_000).contains(&n(v, "manualTariffMinor"))
            }
            _ => false,
        }
}
fn valid_command(c: &Value, create: bool) -> bool {
    let op = s(c, "action");
    let reference = c["reference"].is_null() || text(s(c, "reference"), 120, false);
    if !identifier(s(c, "id")) || !reference {
        return false;
    }
    if create {
        fields(c, &["id", "action", "spec", "token", "note", "reference"])
            && valid_spec(&c["spec"])
            && matches!(op, "hold" | "record" | "request")
            && (op == "record") == !c["reference"].is_null()
            && (c["note"].is_null() || text(s(c, "note"), 600, true))
            && s(c, "token").len() == 64
    } else {
        fields(c, &["id", "action", "revision", "reference", "tariffMinor"])
            && (1..=64).contains(&n(c, "revision"))
            && match op {
                "quote" => {
                    c["reference"].is_null() && (1..=1_000_000_000).contains(&n(c, "tariffMinor"))
                }
                "submit" => c["reference"].is_null() && c["tariffMinor"].is_null(),
                "cancel" => c["tariffMinor"].is_null(),
                "confirm" | "reject" | "approveCancel" | "refuseCancel" => {
                    !c["reference"].is_null() && c["tariffMinor"].is_null()
                }
                _ => false,
            }
    }
}
fn cutoff(start: i64, before: i64) -> i64 {
    (start + 1 - before) * DAY - 10800
}
fn rate_at(stock: &Value, day: i64) -> &Value {
    stock["exceptions"]
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .find(|x| (n(x, "startDay")..=n(x, "endDay")).contains(&day))
        })
        .unwrap_or(stock)
}
fn amount(value: i128) -> Check<i64> {
    if (0..=MAX_MONEY as i128).contains(&value) {
        Ok(value as i64)
    } else {
        Err("SUPPLY_AMOUNT_LIMIT")
    }
}

// Keep physical stock and bilateral quota separate. A public listing cannot
// borrow a contracted allotment and a negotiated supplement still needs rooms.
struct Pricing<'a> {
    stock: &'a Value,
    contract: &'a Value,
    usage: &'a [Value],
    now: i64,
}
impl Pricing<'_> {
    fn calculate(&self, spec: &Value, negotiated: Option<i64>) -> Check<Value> {
        let (stock, rate) = (self.stock, self.contract);
        let (start, end, qty) = (n(spec, "startDay"), n(spec, "endDay"), n(spec, "quantity"));
        let online = !spec["listingID"].is_null();
        let contracted = s(spec, "source") == "contract";
        let component = s(spec, "component");
        let agreement = |v: &Value| n(v, "startDay") <= start && n(v, "endDay") >= end;
        if !valid_spec(spec) {
            return Err(INVALID);
        }
        if self.now >= cutoff(start, 0) {
            return Err("SUPPLY_SERVICE_PASSED");
        }
        if online
            && (stock.is_null()
                || stock["id"] != spec["listingID"]
                || stock["revision"] != spec["listingRevision"]
                || stock["archived"] != false
                || (!contracted && stock["published"] != true)
                || stock["component"] != component
                || !agreement(stock))
        {
            return Err(CONFLICT);
        }
        if contracted
            && (rate.is_null()
                || rate["id"] != spec["contractID"]
                || rate["revision"] != spec["contractRevision"]
                || (rate["component"] != component && rate["component"] != "other")
                || !agreement(rate)
                || rate["supplierOrg"] != stock["supplier"]
                || stock["contractIDs"]
                    .as_array()
                    .is_some_and(|ids| !ids.contains(&rate["id"]))
                || (online
                    && (rate["unit"] != stock["unit"]
                        || rate["currency"] != stock["currency"]
                        || rate["component"] != stock["component"])))
        {
            return Err(CONFLICT);
        }
        let (title, unit, currency) = if online {
            (
                s(stock, "title"),
                s(stock, "unit"),
                if contracted {
                    s(rate, "currency")
                } else {
                    s(stock, "currency")
                },
            )
        } else if contracted {
            (s(rate, "number"), s(rate, "unit"), s(rate, "currency"))
        } else {
            (
                s(spec, "manualName"),
                s(spec, "manualUnit"),
                s(spec, "manualCurrency"),
            )
        };
        let extra = negotiated.is_some();
        let quota = contracted && s(rate, "kind") != "price" && !extra;
        let guaranteed = quota && rate["kind"] == "guarantee";
        let contract_days = if quota && !guaranteed {
            n(rate, "releaseDays")
        } else {
            0
        };
        let release = if extra {
            cutoff(start, 0)
        } else {
            cutoff(start, contract_days.max(n(stock, "releaseDays")))
        };
        let payment = cutoff(
            start,
            if contracted {
                n(rate, "paymentDays")
            } else {
                n(stock, "paymentDays").max(0)
            },
        );
        let cancel = cutoff(start, n(stock, "cancelDays").max(0));
        let mut days = Vec::new();
        let mut sum = 0i128;
        let mut short = false;
        for day in start..=end {
            let price = rate_at(stock, day);
            let used = self
                .usage
                .iter()
                .find(|u| u["day"] == day)
                .unwrap_or(&Value::Null);
            let capacity = if online {
                Some(n(price, "capacity"))
            } else {
                None
            };
            let mut available = capacity.map(|cap| (cap - n(used, "physical").max(0)).max(0));
            if quota {
                let left = (n(rate, "quota") - n(used, "allocated").max(0)).max(0);
                available = Some(available.map_or(left, |a| a.min(left)));
            }
            let capacity = if quota {
                Some(capacity.unwrap_or(i64::MAX).min(n(rate, "quota")))
            } else {
                capacity
            };
            let deficit = available.map_or(0, |a| (qty - a).max(0));
            short |= deficit > 0;
            let tariff = negotiated.unwrap_or_else(|| {
                if contracted {
                    n(rate, "tariffMinor")
                } else if online {
                    n(price, "tariffMinor")
                } else {
                    n(spec, "manualTariffMinor")
                }
            });
            if !(1..=1_000_000_000_000).contains(&tariff) {
                return Err(INVALID);
            }
            sum += tariff as i128;
            days.push(json!({"day":day,"tariffMinor":tariff,"capacity":capacity,"available":available,"deficit":deficit}));
        }
        let total = amount(sum * qty as i128)?;
        let deposit =
            amount((total as i128 * n(stock, "depositBps").max(0) as i128 + 9999) / 10000)?;
        let commitment = if guaranteed {
            amount(sum * n(rate, "quota") as i128)?
        } else {
            0
        };
        let ready = !short && self.now < release;
        Ok(
            json!({"title":title,"code":stock["code"],"unit":unit,"currency":currency,"days":days,
 "totalMinor":total,"depositMinor":deposit,"commitmentMinor":commitment,
 "releaseAt":release,"paymentAt":payment,"cancelAt":cancel,"holdMinutes":n(stock,"holdMinutes").max(0),
 "canHold":online && ready && (!contracted||quota||extra),"canRequest":online && !extra,
 "canRecord":!online && ready}),
        )
    }
}
fn event(c: &Value, org: &str, now: i64) -> Value {
    json!({"action":c["action"],"org":org,"created":now,"reference":c["reference"],"tariffMinor":c["tariffMinor"]})
}
fn expiry(quote: &Value, now: i64) -> i64 {
    (now + n(quote, "holdMinutes") * 60).min(n(quote, "releaseAt"))
}

fn start_order(
    c: &Value,
    actor: &Value,
    stock: &Value,
    rate: &Value,
    q: &Value,
    now: i64,
) -> Check<Value> {
    if q["token"] != c["token"] {
        return Err(CONFLICT);
    }
    let (state, expires) = match s(c, "action") {
        "hold" if q["canHold"] == true => ("held", Some(expiry(q, now))),
        "request" if q["canRequest"] == true => (
            "requested",
            Some((now + DAY).min(cutoff(n(&c["spec"], "startDay"), 0))),
        ),
        "record" if q["canRecord"] == true => ("recorded", None),
        _ => return Err("SUPPLY_NOT_AVAILABLE"),
    };
    let supplier = if !stock.is_null() {
        &stock["supplierName"]
    } else if !rate.is_null() {
        &rate["partnerName"]
    } else {
        &c["spec"]["manualName"]
    };
    let quota = matches!(s(rate, "kind"), "quota" | "guarantee");
    let root = if rate["importID"].is_null() {
        &rate["id"]
    } else {
        &rate["importID"]
    };
    Ok(
        json!({"id":c["id"],"revision":1,"agency":actor["org"],"agencyName":actor["name"],
 "supplier":stock["supplier"],"supplierName":supplier,"spec":c["spec"],"status":state,
 "created":now,"changed":now,"expires":expires,"reference":c["reference"],"note":c["note"],
 "quote":q,"quotaBound":quota,"rootContract":root,"negotiated":false,"events":[event(c,s(actor,"org"),now)]}),
    )
}
fn transition(
    order: &Value,
    c: &Value,
    org: &str,
    now: i64,
    offer: Option<(Value, Value)>,
) -> Check<Value> {
    let agency = order["agency"] == org;
    if (!agency && order["supplier"] != org)
        || order["revision"] != c["revision"]
        || order["expires"].as_i64().is_some_and(|e| e <= now)
    {
        return Err(CONFLICT);
    }
    let mut next = order.clone();
    let op = s(c, "action");
    let state = match (agency, s(order, "status"), op) {
        (true, "held" | "quoted", "submit") => "pending",
        (false, "pending", "confirm") => "confirmed",
        (false, "requested" | "pending", "reject") => "rejected",
        (false, "requested", "quote") => {
            let (spec, quote) = offer.ok_or(CONFLICT)?;
            if quote["canHold"] != true {
                return Err("SUPPLY_NOT_AVAILABLE");
            }
            next["expires"] = json!(expiry(&quote, now));
            next["spec"] = spec;
            next["quote"] = quote;
            next["negotiated"] = json!(true);
            next["quotaBound"] = json!(false);
            "quoted"
        }
        (true, "held" | "quoted" | "requested" | "pending", "cancel")
            if c["reference"].is_null() =>
        {
            "cancelled"
        }
        (true, "confirmed", "cancel")
            if c["reference"].is_null()
                && now < n(&order["quote"], "cancelAt")
                && n(order, "revision") < 30 =>
        {
            "cancelPending"
        }
        (true, "recorded", "cancel")
            if !c["reference"].is_null() && now < n(&order["quote"], "cancelAt") =>
        {
            "cancelled"
        }
        (false, "cancelPending", "approveCancel") => "cancelled",
        (false, "cancelPending", "refuseCancel") => "confirmed",
        _ => return Err(CONFLICT),
    };
    if !matches!(state, "pending" | "quoted") {
        next["expires"] = Value::Null;
    }
    if op == "confirm" {
        next["reference"] = c["reference"].clone();
    }
    next["status"] = json!(state);
    next["revision"] = json!(n(order, "revision") + 1);
    next["changed"] = json!(now);
    next["events"]
        .as_array_mut()
        .ok_or(CONFLICT)?
        .push(event(c, org, now));
    Ok(next)
}
