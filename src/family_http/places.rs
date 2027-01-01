//! Keep planned stops separate from observations of the sender's phone.
//! Coordinates are resolved server-side from the booked hotel and the same
//! published airport/city catalog as iOS. No free-text geocoding or guess.
use super::*;
use policy::Grant;
use std::collections::HashMap;

const CITIES: [(&str, f64, f64); 2] = [("makkah", 21.4225, 39.8262), ("madinah", 24.4672, 39.6111)];

pub(super) async fn attach_hotels(c: &Context, trips: &mut [Value]) -> Result<()> {
    let keys = ["makkah_catalog_id", "madinah_catalog_id"];
    let ids: Vec<_> = trips
        .iter()
        .flat_map(|trip| keys.map(|key| field(trip, key)))
        .filter(|id| !id.is_empty() && id.len() <= 160)
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let hotels = rows(
        &c.db,
        "SELECT id,name,city,latitude,longitude FROM hotels
        WHERE id IN (SELECT value FROM json_each(?1)) AND status='published'
          AND latitude BETWEEN 20 AND 26 AND longitude BETWEEN 38 AND 42",
        &[s(&json!(ids).to_string())],
    )
    .await?;
    let catalog: HashMap<_, _> = hotels.iter().map(|v| (field(v, "id"), v)).collect();
    for trip in trips {
        for (city, lat, lon) in CITIES {
            let id = field(trip, &format!("{city}_catalog_id"));
            let Some(hotel) = catalog.get(id) else {
                continue;
            };
            let Some((x, y)) = hotel["latitude"].as_f64().zip(hotel["longitude"].as_f64()) else {
                continue;
            };
            let expected_name = field(trip, &format!("{city}_hotel"));
            let catalog_city = field(hotel, "city").trim().to_ascii_lowercase();
            let matched = match city {
                "makkah" => matches!(
                    catalog_city.as_str(),
                    "makkah" | "mecca" | "makka" | "makkah al mukarramah"
                ),
                _ => matches!(
                    catalog_city.as_str(),
                    "madinah"
                        | "medina"
                        | "madina"
                        | "medinah"
                        | "al madinah"
                        | "al madinah al munawwarah"
                ),
            };
            if matched
                && !expected_name.is_empty()
                && field(hotel, "name")
                    .trim()
                    .eq_ignore_ascii_case(expected_name.trim())
                && distance(lat, lon, x, y) < 35_000.
            {
                trip[format!("{city}_coords")] = json!([x, y]);
            }
        }
    }
    Ok(())
}

fn distance(lat: f64, lon: f64, x: f64, y: f64) -> f64 {
    let a = ((x - lat).to_radians() * 0.5).sin().powi(2)
        + lat.to_radians().cos()
            * x.to_radians().cos()
            * ((y - lon).to_radians() * 0.5).sin().powi(2);
    12_742_000.0 * a.clamp(0., 1.).sqrt().asin()
}

fn plan(data: &Value, details: &Value, g: &Grant) -> Vec<Value> {
    let mut places = vec![];
    if g.has("route") && g.has("flights") {
        for code in details["route"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if places.iter().any(|v| field(v, "code") == code) {
                continue;
            }
            if let Some((x, y)) = airport(code) {
                places.push(json!({"kind":"airport","code":code,"latitude":x,"longitude":y}));
            }
        }
    }
    let payload: Value = data["snapshot_data"]
        .as_str()
        .or_else(|| data["nested_data"].as_str())
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or(Value::Null);
    for (city, x, y) in CITIES {
        let hotel = details["hotels"]
            .as_array()
            .and_then(|list| list.iter().find(|h| field(h, "city") == city));
        let stay = payload["stay"][format!("{city}Nights")].as_i64();
        if g.has("route") && (matches!(stay, Some(1..=120)) || hotel.is_some()) {
            places.push(json!({"kind":"city","code":city,"latitude":x,"longitude":y}));
        }
        if let Some(h) = hotel.filter(|_| g.has("hotels")) {
            let coords = &data[format!("{city}_coords")];
            if let Some((x, y)) = coords[0].as_f64().zip(coords[1].as_f64()) {
                places.push(
                    json!({"kind":"hotel","code":city,"name":h["name"],"latitude":x,"longitude":y}),
                );
            }
        }
    }
    places
}

fn fingerprint(place: &Value) -> String {
    digest("place", &place.to_string())
}
pub(super) fn add_details(
    details: &mut Value,
    data: &Value,
    row: &Value,
    g: &Grant,
    location: bool,
    now: i64,
) {
    if g.has("call") || g.has("message") {
        let phone = field(row, "verified_phone");
        if (9..=16).contains(&phone.len())
            && phone.starts_with('+')
            && !phone.starts_with("+0")
            && phone[1..].bytes().all(|b| b.is_ascii_digit())
            && phone == normalize_phone(phone)
        {
            details["phone"] = json!(phone);
        }
    }
    if !g.has("route") && !g.has("hotels") {
        return;
    }
    let places = plan(data, details, g);
    if places.is_empty() {
        return;
    }
    if location && g.has("arrivals") {
        let events: Vec<Value> = serde_json::from_str(field(row, "proximity")).unwrap_or_default();
        let mut allowed = Vec::new();
        for event in events {
            let at = integer(&event, "at");
            if integer(&event, "expires") <= now || at <= now - DAY || at > now + 10_000 {
                continue;
            }
            // A rebooked hotel invalidates the previous place even if the
            // revision did not change. Never expose the private lookup key.
            if places.iter().any(|p| {
                p["kind"] == event["kind"]
                    && p["code"] == event["code"]
                    && fingerprint(p) == field(&event, "fingerprint")
            }) {
                allowed.push(json!({"kind":event["kind"],"code":event["code"],"at":at}));
            }
        }
        if !allowed.is_empty() {
            allowed.sort_by_key(|v| std::cmp::Reverse(integer(v, "at")));
            details["arrivals"] = json!(allowed);
        }
    }
    details["places"] = json!(places);
}

pub(super) fn proximity(
    data: &Value,
    g: &Grant,
    now: i64,
    lat: f64,
    lon: f64,
    accuracy: f64,
) -> Vec<Value> {
    if !g.has("arrivals") || g.location_paused || accuracy > 100. {
        return vec![];
    }
    let details = projection::project(data, &g.rights, now, "item");
    plan(data, &details, g)
        .into_iter()
        .filter_map(|p| {
            let radius = match field(&p, "kind") {
                "hotel" => 200.,
                "airport" => 3_500.,
                "city" => 6_000.,
                _ => return None,
            };
            let center = distance(lat, lon, p["latitude"].as_f64()?, p["longitude"].as_f64()?);
            // Only report proximity when the entire accuracy circle fits. This
            // says nothing about crossing a door, boarding or the person’s safety.
            (center + accuracy <= radius)
                .then(|| json!({"kind":p["kind"],"code":p["code"],"hash":fingerprint(&p)}))
        })
        .collect()
}

// AirportMapBootstrapCatalog.swift. An unknown code is shown in the
// itinerary only; a city center is never substituted for an airport.
fn airport(code: &str) -> Option<(f64, f64)> {
    Some(match code {
        "TAS" => (41.2579, 69.2812),
        "SKD" => (39.7005, 66.9838),
        "BHK" => (39.7750, 64.4833),
        "UGC" => (41.5843, 60.6417),
        "NMA" => (40.9846, 71.5567),
        "FEG" => (40.3588, 71.7450),
        "AZN" => (40.7277, 72.2940),
        "KSQ" => (38.8336, 65.9215),
        "TMJ" => (37.2867, 67.3100),
        "NCU" => (42.4884, 59.6233),
        "NAV" => (40.1172, 65.1708),
        "JED" => (21.6796, 39.1565),
        "MED" => (24.5534, 39.7051),
        "RUH" => (24.9576, 46.6988),
        "DMM" => (26.4712, 49.7979),
        "TIF" => (21.4834, 40.5443),
        "AHB" => (18.2404, 42.6566),
        "GIZ" => (16.9011, 42.5858),
        "IST" => (41.2753, 28.7519),
        "SAW" => (40.8986, 29.3092),
        "ESB" => (40.1281, 32.9951),
        "DXB" => (25.2532, 55.3657),
        "DWC" => (24.8964, 55.1614),
        "SHJ" => (25.3286, 55.5172),
        "AUH" => (24.4330, 54.6511),
        "DOH" => (25.2731, 51.6081),
        "KWI" => (29.2266, 47.9689),
        "BAH" => (26.2708, 50.6336),
        "MCT" => (23.5933, 58.2844),
        "AMM" => (31.7226, 35.9932),
        "CAI" => (30.1219, 31.4056),
        "GYD" => (40.4675, 50.0467),
        "TBS" => (41.6692, 44.9547),
        "ALA" => (43.3521, 77.0405),
        "NQZ" => (51.0222, 71.4669),
        "FRU" => (43.0613, 74.4776),
        "OSS" => (40.6090, 72.7933),
        "DYU" => (38.5433, 68.8250),
        "IKA" => (35.4161, 51.1522),
        "ISB" => (33.5490, 72.8257),
        "KHI" => (24.9065, 67.1608),
        "DEL" => (28.5562, 77.1000),
        "BOM" => (19.0896, 72.8656),
        "DAC" => (23.8433, 90.3978),
        "KUL" => (2.7456, 101.7099),
        "CGK" => (-6.1256, 106.6559),
        "SIN" => (1.3644, 103.9915),
        "BKK" => (13.6900, 100.7501),
        "LHR" => (51.4700, -0.4543),
        "CDG" => (49.0097, 2.5479),
        "FRA" => (50.0379, 8.5622),
        "AMS" => (52.3105, 4.7683),
        "JFK" => (40.6413, -73.7781),
        "LAX" => (33.9416, -118.4085),
        _ => return None,
    })
}
