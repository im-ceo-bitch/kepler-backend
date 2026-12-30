//! Public catalogue mappings for Swift. Build responses from a fixed set of
//! fields so new database columns cannot become public by default.
use crate::nuitee::text;
use chrono::NaiveDate;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde_json::{json, Value};

fn strings(v: &Value) -> Vec<String> {
    v.as_str()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default()
}
fn segment(s: &str) -> String {
    const SAFE: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_');
    utf8_percent_encode(s, SAFE).to_string()
}

pub fn valid_range(start: &str, end: &str) -> bool {
    let valid =
        |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok_and(|d| d.to_string() == s);
    (start.is_empty() && end.is_empty()) || (valid(start) && valid(end) && start <= end)
}
pub fn member(m: &Value, origin: &str, dated: bool) -> Option<Value> {
    if m["public_visible"] != 1 || m["active"] != 1 {
        return None;
    }
    let id = text(m, "id");
    let guide = m["role_kind"] == "guide" && m["is_owner"] != 1;
    let status = match text(m, "guide_availability") {
        "unavailable" => "unavailable",
        "busy" => "busy",
        _ if dated && m["overlap"] == 1 => "busy",
        _ => "available",
    };
    let name = format!("{} {}", text(m, "first_name"), text(m, "last_name"));
    let display = if name.trim().is_empty() {
        text(m, "role_title")
    } else {
        name.trim()
    };
    let photo = (!text(m, "photo_object_key").is_empty())
        .then(|| format!("{origin}/api/catalog/hotels/team/{}/photo", segment(id)));
    // Guide contacts belong exclusively to the authenticated paid trip.
    Some(json!({
        "id":id,"firstName":text(m,"first_name"),"lastName":text(m,"last_name"),"displayName":display,
        "roleKind":m["role_kind"],"roleTitle":text(m,"role_title"),
        "phoneUZ":"","phoneSA":"","telegram":"","whatsapp":"","instagram":"",
        "bio":text(m,"bio"),"bioRU":m["bio_ru"],"bioUZ":m["bio_uz"],"bioUZCyrl":m["bio_uz_cyrl"],
        "isHeadGuide":m["is_head_guide"]==1,"publicSlug":text(m,"public_slug"),"publicVisible":true,"active":true,
        "isOwner":m["is_owner"]==1,"photoURL":photo,"experienceYears":m["experience_years"],"languages":strings(&m["languages_json"]),
        "introVideoURL":m["intro_video_url"].as_str().filter(|s|s.starts_with("https://")),
        "availabilityStatus":guide.then_some(status),"guideAvailability":guide.then_some(status),"guideAvailable":(dated&&guide).then_some(status=="available")
    }))
}
pub fn hotel_summary(row: &Value, now: i64, origin: &str) -> Value {
    let mut summary = crate::catalog_summary(row, now, false);
    if let Some(path) = summary["coverImageURL"].as_str() {
        summary["coverImageURL"] = json!(format!("{origin}{path}"));
    }
    if let Some(p) = summary["price"].as_object_mut() {
        p.retain(|k, _| {
            matches!(
                k.as_str(),
                "provider"
                    | "nightlyUSD"
                    | "status"
                    | "fetchedAt"
                    | "expiresAt"
                    | "checkIn"
                    | "checkOut"
                    | "nights"
                    | "adults"
                    | "rooms"
            )
        });
        if !p.get("status").is_some_and(Value::is_string) {
            p.insert("status".into(), json!("unavailable"));
        }
    }
    summary
}

pub fn hotel(
    row: &Value,
    amenities: &[Value],
    rooms: &[Value],
    images: &[Value],
    origin: &str,
    now: i64,
) -> Option<Value> {
    if row["status"] != "published" {
        return None;
    }
    let mut out = hotel_summary(row, now, origin);
    for (dest, src) in [
        ("country", "country"),
        ("propertyType", "property_type"),
        ("ratingScale", "rating_scale"),
        ("address", "address"),
        ("description", "description"),
        ("latitude", "latitude"),
        ("longitude", "longitude"),
        ("checkIn", "check_in"),
        ("checkOut", "check_out"),
        ("googleMapsURL", "google_maps_url"),
    ] {
        out[dest] = row[src].clone()
    }
    out["amenities"] = json!(amenities
        .iter()
        .filter_map(|v| v["amenity"].as_str())
        .collect::<Vec<_>>());
    out["rooms"]=Value::Array(rooms.iter().map(|r|json!({
        "id":r["id"],"name":r["name"],"maxGuests":r["max_guests"],"sizeM2":r["size_m2"],"beds":r["beds"],"view":r["view"],
        "description":r["description"],"amenities":strings(&r["amenities_json"])
    })).collect());
    out["images"]=Value::Array(images.iter().map(|img|json!({
        "id":img["id"],"provider":img["source_provider"],"category":text(img,"category"),"label":img["label"],"roomName":img["room_name"],
        "position":img["position"],"isCover":img["is_cover"]==1,"url":format!("{origin}{}",crate::image_path(text(row,"id"),text(img,"id")))
    })).collect());
    Some(out)
}

fn content(place: &Value) -> Value {
    json!({
        "title":text(place,"title"),"shortDescription":text(place,"short_description"),"longDescription":text(place,"long_description"),
        "interestingFacts":strings(&place["interesting_facts_json"]),"visitNotes":text(place,"visit_notes")
    })
}
pub fn ziyarat(
    route: &Value,
    places: &[Value],
    images: &[Value],
    translations: &[Value],
    origin: &str,
) -> Option<Value> {
    if route["status"] != "published" {
        return None;
    }
    let mut minutes = 0;
    let mut stops = vec![];
    for place in places
        .iter()
        .filter(|p| p["route_id"] == route["id"] && p["status"] == "published")
        .take(120)
    {
        let id = text(place, "id");
        let duration = place["duration_minutes"].as_u64().unwrap_or(0).min(360);
        minutes += duration;
        let mut p = content(place);
        for (field, col) in [
            ("titleArabic", "title_ar"),
            ("address", "address"),
            ("mapLabel", "map_label"),
            ("category", "category"),
            ("visitType", "visit_type"),
        ] {
            p[field] = json!(text(place, col))
        }
        for k in ["slug", "id", "latitude", "longitude", "status"] {
            p[k] = place[k].clone()
        }
        p["routeID"] = route["id"].clone();
        p["routeOrder"] = place["route_order"].clone();
        p["durationMinutes"] = json!(duration);
        p["city"] = route["city"].clone();
        p["country"] = route["country"].clone();
        p["translations"] = translations
            .iter()
            .filter(|r| r["place_id"] == id)
            .map(|r| (text(r, "locale").to_owned(), content(r)))
            .collect();
        p["images"]=Value::Array(images.iter().filter(|img|img["place_id"]==id).take(8).map(|img|json!({
            "id":img["id"],"position":img["position"],"width":img["width"],"height":img["height"],"byteSize":img["byte_size"],
            "url":format!("{origin}/api/catalog/ziyarats/images/{}",segment(text(img,"id")))
        })).collect());
        stops.push(p);
    }
    Some(json!({
        "id":route["id"],"slug":route["slug"],"city":route["city"],"country":route["country"],"title":route["title"],
        "subtitle":text(route,"subtitle"),"transportMode":route["transport_mode"],"status":"published",
        "estimatedMinutes":minutes,"stopCount":stops.len(),"places":stops
    }))
}
