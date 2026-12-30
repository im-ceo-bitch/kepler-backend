//! Read-only projections of the mobile Nuitee cache. Calendar-day validation
//! and occupancy keys are shared by list, detail and quote lookups.
pub mod liteapi;
use chrono::{DateTime, Duration, NaiveDate};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub fn text<'a>(row: &'a Value, field: &str) -> &'a str {
    row[field].as_str().unwrap_or("")
}
fn copy_fields(row: &Value, keys: &[&str]) -> Value {
    keys.iter()
        .filter_map(|&key| row.get(key).map(|val| (key.to_owned(), val.clone())))
        .collect()
}
fn strings(array: &Value, images: bool) -> Value {
    Value::Array(
        array
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| !images || s.starts_with("https://"))
            .map(Value::from)
            .collect(),
    )
}
pub fn hotel_id(id: &str) -> bool {
    id.strip_prefix("lp").is_some_and(|tail| {
        (1..=50).contains(&tail.len()) && tail.bytes().all(|c| c.is_ascii_alphanumeric())
    })
}
pub fn language(value: &str) -> String {
    let lang = value.to_ascii_lowercase();
    match lang.as_str() {
        "ru" | "uz" | "uz-cyrl" | "ar" | "tr" | "id" | "ms" => lang,
        _ => "en".into(),
    }
}
pub fn stay_dates(checkin: &str, checkout: &str, now: i64) -> Option<u32> {
    let parse = |s: &str| {
        NaiveDate::parse_from_str(s, "%Y-%m-%d")
            .ok()
            .filter(|d| d.to_string() == s)
    };
    let start = parse(checkin)?;
    let nights = (parse(checkout)? - start).num_days();
    let delta = start.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis() - now;
    ((1..=28).contains(&nights) && (-86_400_000..730 * 86_400_000).contains(&delta))
        .then_some(nights as u32)
}
#[derive(Debug)]
pub struct Stay {
    pub checkin: String,
    pub checkout: String,
    pub adults: u64,
    pub ages: String,
}
impl Stay {
    pub fn parse(input: &Value, now: i64, listing: bool) -> Result<Self, &'static str> {
        let today = DateTime::from_timestamp_millis(now)
            .ok_or("INVALID_DATES")?
            .date_naive();
        let date = |field: &str, delta: i64| {
            if listing && input.get(field).is_none() {
                (today + Duration::days(delta)).to_string()
            } else {
                text(input, field).to_owned()
            }
        };
        let checkin = date("checkin", 10);
        let checkout = date("checkout", 11);
        stay_dates(&checkin, &checkout, now).ok_or("INVALID_DATES")?;
        let adults = if listing {
            input
                .get("adults")
                .map_or(Some(2), |v| v.as_str()?.parse().ok())
        } else {
            input["adults"].as_u64()
        }
        .filter(|adults| (1..=8).contains(adults))
        .ok_or("INVALID_OCCUPANCY")?;
        let ages: Vec<u64> = match &input["children"] {
            Value::Null => vec![],
            Value::String(s) if listing && s.is_empty() => vec![],
            Value::String(s) if listing => s
                .split(',')
                .map(|v| v.parse().map_err(|_| "INVALID_CHILD_AGES"))
                .collect::<Result<_, _>>()?,
            Value::Array(a) if !listing => a
                .iter()
                .map(|v| v.as_u64().ok_or("INVALID_CHILD_AGES"))
                .collect::<Result<_, _>>()?,
            _ => return Err("INVALID_CHILD_AGES"),
        };
        if ages.len() > 8 || ages.iter().any(|&a| a > 17) {
            return Err("INVALID_CHILD_AGES");
        }
        Ok(Self {
            checkin,
            checkout,
            adults,
            ages: ages
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(","),
        })
    }
    pub fn rates_key(&self, id: &str) -> String {
        format!(
            "rates:v2:{id}:{}:{}:{}:{}:UZ:USD",
            self.checkin, self.checkout, self.adults, self.ages
        )
    }
    pub fn minimum_key(&self, city: &str) -> Option<String> {
        // Legacy min-rates contain no child ages. Family searches must never use this key.
        self.ages.is_empty().then(|| {
            format!(
                "minimum:v2:{city}:{}:{}:{}:UZ:USD",
                self.checkin, self.checkout, self.adults
            )
        })
    }
}

fn summary(h: &Value) -> Option<Value> {
    if !hotel_id(text(h, "id")) || text(h, "name").trim().is_empty() {
        return None;
    }
    let mut out = copy_fields(
        h,
        &[
            "id",
            "name",
            "address",
            "stars",
            "rating",
            "reviewCount",
            "latitude",
            "longitude",
        ],
    );
    out["city"] = json!(text(h, "city"));
    out["previewImages"] = strings(&h["previewImages"], true);
    out["coverImageURL"] = json!(h["coverImageURL"]
        .as_str()
        .filter(|v| v.starts_with("https://")));
    Some(out)
}

pub fn detail(h: &Value, id: &str) -> Option<Value> {
    if h["id"] != id {
        return None;
    }
    let mut out = summary(h)?;
    for field in ["description", "importantInformation", "checkin", "checkout"] {
        out[field] = json!(text(h, field))
    }
    out["images"] = strings(&h["images"], true);
    out["amenities"] = strings(&h["amenities"], false);
    out["rooms"]=Value::Array(h["rooms"].as_array().into_iter().flatten().map(|r|json!({
        "id":text(r,"id"),"name":text(r,"name"),"description":text(r,"description"),"maxOccupancy":r["maxOccupancy"].as_u64(),
        "images":strings(&r["images"],true),"amenities":strings(&r["amenities"],false)
    })).collect());
    out["policies"] = Value::Array(
        h["policies"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| {
                json!({
                    "title":text(p,"title"),"description":text(p,"description")
                })
            })
            .collect(),
    );
    Some(out)
}

pub fn reviews(data: &Value, stale: bool) -> Option<Value> {
    let rows: Vec<_> = data["reviews"]
        .as_array()?
        .iter()
        .take(10)
        .map(|r| {
            let mut out = copy_fields(
                r,
                &[
                    "rating",
                    "isTranslated",
                    "translationUnavailable",
                    "originalHeadline",
                    "originalPros",
                    "originalCons",
                ],
            );
            for field in [
                "id", "name", "country", "date", "headline", "pros", "cons", "source", "language",
            ] {
                out[field] = json!(text(r, field))
            }
            out
        })
        .collect();
    Some(
        json!({"ok":true,"stale":stale,"total":data["total"].as_u64(),"nextOffset":data["nextOffset"].as_u64().filter(|&v|v<=5000),"reviews":rows}),
    )
}

fn valid_price(row: &Value) -> bool {
    row["currency"] == "USD"
        && row["price"]
            .as_f64()
            .is_some_and(|p| p.is_finite() && p > 0.)
}

pub fn rates(data: &Value, translation: Option<&Value>) -> Option<Vec<Value>> {
    let rows = data.as_array()?;
    // Translations bind only to the source texts, and can never replace price,
    // room identity, cancellation dates, or offer identity.
    let translated = translation.and_then(|t| {
        let sig = rows
            .iter()
            .map(|r| json!([r["roomName"], r["mealPlan"], r["cancellationDescription"]]))
            .collect::<Vec<_>>();
        (t["signature"] == serde_json::to_string(&sig).ok()?)
            .then(|| t["text"].as_array())
            .flatten()
    });
    let mut result = vec![];
    for (idx, row) in rows.iter().enumerate() {
        if !valid_price(row) || text(row, "offerId").trim().is_empty() || !row["roomId"].is_string()
        {
            continue;
        }
        let mut out = copy_fields(row, &["offerId", "roomId", "price", "currency"]);
        for field in ["roomName", "mealPlan", "cancellationDescription"] {
            let val = translated
                .and_then(|t| t.get(idx))
                .map(|r| text(r, field))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| text(row, field));
            out[field] = json!(val);
        }
        out["cancellationTag"] = json!(text(row, "cancellationTag"));
        out["refundable"] = json!(row["refundable"] == true);
        out["cancellationDeadlines"] = Value::Array(
            row["cancellationDeadlines"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|d| json!({"until":text(d,"until"),"amount":d["amount"].as_f64()}))
                .collect(),
        );
        out["chargeOnArrival"] = Value::Array(
            row["chargeOnArrival"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|d| json!({"currency":text(d,"currency"),"amount":d["amount"].as_f64()}))
                .collect(),
        );
        if row["includedMeals"].is_object() {
            out["includedMeals"] =
                copy_fields(&row["includedMeals"], &["breakfast", "lunch", "dinner"])
        }
        result.push(out);
    }
    if !rows.is_empty() && result.is_empty() {
        return None;
    }
    result.sort_by(|a, b| {
        a["price"]
            .as_f64()
            .unwrap()
            .total_cmp(&b["price"].as_f64().unwrap())
    });
    Some(result)
}

#[derive(Debug)]
pub struct Page {
    pub hotels: Vec<Value>,
    pub total: usize,
    pub next: Option<usize>,
}
impl Page {
    pub fn parse(input: &Value, catalog: &Value) -> Result<Self, &'static str> {
        let rows = catalog.as_array().ok_or("NUITEE_CACHE_UNAVAILABLE")?;
        let int = |key: &str, d: usize| {
            input
                .get(key)
                .map_or(Some(d), |v| v.as_str()?.parse::<usize>().ok())
        };
        let stars = int("stars", 0).filter(|&s| s <= 5).ok_or("INVALID_STARS")?;
        let offset = int("offset", 0).ok_or("INVALID_OFFSET")?;
        let size = if input.get("pageSize").is_none() {
            rows.len()
        } else {
            int("pageSize", 0)
                .filter(|s| (1..=500).contains(s))
                .ok_or("INVALID_PAGE_SIZE")?
        };
        let ids = input["hotelIds"]
            .as_str()
            .map(|v| v.split(',').map(str::trim).collect::<BTreeSet<_>>());
        let query = text(input, "query").trim().to_lowercase();
        let mut hotels = Vec::new();
        let mut total = 0;
        for h in rows {
            if ids.as_ref().is_some_and(|ids| !ids.contains(text(h, "id"))) {
                continue;
            }
            // Swift includes properties whose category has not been confirmed.
            if stars > 0
                && h["stars"]
                    .as_f64()
                    .filter(|v| (0.0..=5.0).contains(v))
                    .is_some_and(|v| v.round() > 0.0 && v.round() != stars as f64)
            {
                continue;
            }
            if !query.is_empty()
                && !["name", "address"]
                    .iter()
                    .any(|k| text(h, k).to_lowercase().contains(&query))
            {
                continue;
            }
            if !hotel_id(text(h, "id")) || text(h, "name").trim().is_empty() {
                continue;
            }
            if total >= offset && hotels.len() < size {
                if let Some(row) = summary(h) {
                    hotels.push(row)
                }
            }
            total += 1;
        }
        let next = offset.saturating_add(hotels.len());
        Ok(Self {
            hotels,
            total,
            next: (next < total).then_some(next),
        })
    }
    pub fn apply_prices(&mut self, prices: Option<&Value>, stale: bool, requested: bool) {
        let mut by_id = BTreeMap::new();
        for v in prices
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|v| valid_price(v))
        {
            by_id.entry(text(v, "hotelId")).or_insert(v);
        }
        for h in &mut self.hotels {
            let price = by_id.get(text(h, "id"));
            let status = if !requested {
                "not_requested"
            } else if prices.is_none() {
                "provider_error"
            } else if price.is_none() {
                "not_returned"
            } else if stale {
                "cached"
            } else {
                "available"
            };
            h["rateStatus"] = json!(status);
            h["minimumRate"] = price.filter(|_| requested).map_or(Value::Null, |r| {
                copy_fields(
                    r,
                    &[
                        "hotelId", "price", "currency", "offerId", "roomId", "roomName",
                    ],
                )
            });
        }
    }
}
