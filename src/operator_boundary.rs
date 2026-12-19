//! Server-side validation for staged Business hotel and departure requests.
//! Validation does not publish hotels, fetch remote URLs, or reserve inventory.
use serde_json::{json, Value};
use std::collections::BTreeSet;
use url::Url;
type Check<T> = Result<T, &'static str>;

fn text(v: &Value, max: usize) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty() && s.chars().count() <= max && !s.chars().any(|c| c.is_control() && !matches!(c, '\n'|'\r'|'\t')))
}
fn n(v: &Value, low: i64, high: i64) -> Check<i64> {
    v.as_i64().filter(|x| (low..=high).contains(x)).ok_or("INVALID_QUANTITY")
}
fn money(v: &Value) -> bool {
    let Some(s) = v.as_str() else { return false };
    let s = s.trim().replace(',', ".");
    let mut parts = s.split('.');
    let whole = parts.next().unwrap_or("");
    let fraction = parts.next();
    !whole.is_empty() && whole.len() <= 8 && whole.bytes().all(|c| c.is_ascii_digit()) &&
        fraction.is_none_or(|f| (1..=2).contains(&f.len()) && f.bytes().all(|c| c.is_ascii_digit())) &&
        parts.next().is_none() && s.parse::<f64>().is_ok_and(|v| v > 0.0)
}
fn room_seats(v: &Value) -> Check<i64> {
    ["single","twin","triple","quad"].iter().enumerate().try_fold(0, |sum,(i,key)|
        Ok(sum+n(&v[*key],0,1000)? * (i as i64+1)))
}
/// The product is an explicit plan, not actual provider availability.
pub fn product_issues(product:&Value)->Vec<String>{
    let mut issues=Vec::new();
    for field in ["name","origin","flightPlan","makkahHotelPlan","transportPlan","visaPlan","guidePlan","conditions"] {
        if text(&product[field],4096).is_none() { issues.push(format!("product.{field}")); }
    }
    let med=n(&product["madinahNights"],0,90);
    if n(&product["makkahNights"],1,90).is_err() || med.is_err(){issues.push("product.nights".into());}
    if med.unwrap_or(0)>0 && text(&product["madinahHotelPlan"],4096).is_none(){issues.push("product.madinahHotelPlan".into());}
    if !money(&product["targetPrice"]) {issues.push("product.targetPrice".into());}
    if product["currency"]!="USD"{issues.push("product.currency".into());}
    if product["archived"]!=false{issues.push("product.archived".into());}
    issues
}
/// Partial operator draft remains local. A real departure cannot be activated
/// until its explicit plan and all resource capacities have passed this check.
/// All dates are integer Riyadh calendar days; today is computed by the server.
pub fn departure(input: &Value, today: i64) -> Check<Value> {
    let product = &input["product"];
    let mak = n(&product["makkahNights"],1,90)?;
    let med = n(&product["madinahNights"],0,90)?;
    let min = n(&input["minimum"],1,1000)?;
    let max = n(&input["maximum"],1,1000)?;
    let start = n(&input["startDay"],0,100000)?;
    let end = n(&input["endDay"],0,100000)?;
    let deadline = n(&input["deadlineDay"],0,100000)?;
    let mut issues = product_issues(product);
    if !money(&input["targetPrice"]) { issues.push("targetPrice".into()); }
    for field in ["name","flightResource","hotelResource","transferResource","visaResource","guideResource","responsibleRole"] {
        if text(&input[field],4096).is_none() { issues.push(field.into()); }
    }
    if input["directSales"] != true { issues.push("directSales".into()); }
    if min > max { issues.push("capacity.range".into()); }
    if start <= today || end < start+mak+med { issues.push("dates".into()); }
    if deadline < today || deadline >= start { issues.push("salesDeadline".into()); }
    let c = &input["capacityPlan"];
    let venues = c["vehicles"].as_array().filter(|a| a.len() <= 1000).ok_or("INVALID_CAPACITY")?;
    let mut transport = 0;
    for v in venues {
        transport += n(&v["count"],0,1000)? * n(&v["seats"],1,1000)?;
    }
    let mut resources = vec![("flight",n(&c["flightSeats"],0,1000000)?),
        ("makkah",room_seats(&c["makkah"])?), ("transport",transport),
        ("return",n(&c["returnSeats"],0,1000000)?)];
    if med > 0 { resources.push(("madinah",room_seats(&c["madinah"])?)); }
    let gaps: Vec<_> = resources.iter().filter(|(_,seats)| *seats < max)
        .map(|(name,seats)| json!({"resource":name,"seats":seats,"missing":max-seats})).collect();
    let complete = issues.is_empty() && gaps.is_empty();
    Ok(json!({"readyForReview":complete,"issues":issues,"gaps":gaps,"capacity":max,
        "minimumResourceSeats":resources.iter().map(|(_,n)| n).min().unwrap_or(&0),
        "bookingAllowed":false,"kind":"planning_validation"}))
}

fn host_is(host: &str, base: &str) -> bool {
    host == base || host.strip_suffix(base).is_some_and(|p| p.ends_with('.'))
}
fn secure_url(v: &Value) -> Check<Url> {
    let raw = text(v,4096).ok_or("INVALID_URL")?;
    let url = Url::parse(raw).map_err(|_| "INVALID_URL")?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() || url.port_or_known_default() != Some(443) || url.host_str().is_none() || url.fragment().is_some() {
        return Err("INVALID_URL");
    }
    Ok(url)
}
/// Strict import publication gate; no remote retrieval. Raw user-assisted WebView
/// capture remains on the client. Do not trust flags that say a photo is verified.
pub fn hotel_import(draft: &Value) -> Check<Value> {
    let name = text(&draft["name"],256).ok_or("INVALID_HOTEL_NAME")?;
    let city = match draft["city"].as_str().map(str::to_lowercase).as_deref() {
        Some("makkah"|"mecca") => "Makkah",
        Some("madinah"|"medina") => "Madinah",
        _ => return Err("UNSUPPORTED_HOTEL_CITY")
    };
    if !draft["stars"].is_null() { n(&draft["stars"],1,5)?; }
    for (k,max) in [("latitude",90.0),("longitude",180.0)] {
        if !draft[k].is_null() && !draft[k].as_f64().is_some_and(|v| v.is_finite() && v.abs() <= max) {return Err("INVALID_COORDINATES");}
    }
    let sources=draft["sources"].as_array().filter(|v| !v.is_empty() && v.len()<=8).ok_or("MISSING_SOURCE")?;
    let mut source_info=Vec::new();
    for source in sources {
        let provider=text(&source["provider"],40).ok_or("INVALID_PROVIDER")?.to_lowercase();
        let page=secure_url(&source["sourceURL"])?;
        let host=page.host_str().ok_or("INVALID_URL")?;
        match provider.as_str() {
            "booking" if host_is(host,"booking.com")=>(),
            "expedia" if host_is(host,"expedia.com")=>(),
            _=>return Err("INVALID_PROVIDER_HOST")
        }
        let property=text(&source["providerHotelID"],128).unwrap_or("");
        if provider=="expedia" && (property.len()<4 || !property.bytes().all(|b| b.is_ascii_digit())) {return Err("MISSING_PROPERTY_ID");}
        source_info.push((provider,page,property.to_string()));
    }
    let images=draft["images"].as_array().filter(|v| v.len()<=500).ok_or("INVALID_IMAGES")?;
    let rooms=draft["rooms"].as_array().filter(|v| v.len()<=100).ok_or("INVALID_ROOMS")?;
    let mut normalized_rooms=Vec::new();
    let mut room_keys=BTreeSet::new();
    for room in rooms {
        let raw=text(&room["name"],256).ok_or("INVALID_ROOM_NAME")?;
        let name=raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let lower=name.to_lowercase();
        if lower.contains("__typename") || lower.contains("availability_group") || lower.contains("bed_type_group") ||
            lower.contains("shoppingproductcontent") || name.contains('{') || name.contains('}') {return Err("INVALID_ROOM_NAME");}
        let guests=if room["maxGuests"].is_null(){Value::Null}else{json!(n(&room["maxGuests"],1,100)?)};
        let key=(lower,guests.as_i64());
        if room_keys.insert(key){normalized_rooms.push(json!({"name":name,"maxGuests":guests}));}
    }
    let mut used=BTreeSet::new();
    let mut covers=0;
    for image in images.iter().filter(|v| v["selected"]==true) {
        let url=secure_url(&image["url"])?;
        let src=secure_url(&image["sourcePageURL"])?;
        let host=url.host_str().ok_or("INVALID_URL")?;
        let provider=text(&image["provider"],40).ok_or("INVALID_PROVIDER")?.to_lowercase();
        let trusted=source_info.iter().any(|(p,page,id)| {
            if p!=&provider || page!=&src {return false;}
            if p=="expedia" {host_is(host,"trvl-media.com") && url.path().split('/').any(|seg|seg==id.as_str())}
            else {host_is(host,"bstatic.com") || host_is(host,"booking.com")}
        });
        if !trusted {return Err("UNVERIFIED_IMAGE_SOURCE");}
        if !used.insert(url.as_str().to_owned()) {return Err("DUPLICATE_IMAGE");}
        if image["isCover"]==true {covers+=1;}
    }
    if used.is_empty() || covers!=1 {return Err("MISSING_IMAGE_COVER");}
    let normalized_name=name.split_whitespace().collect::<Vec<_>>().join(" ");
    let sources:Vec<_>=source_info.iter().map(|(p,u,id)|json!({"provider":p,"sourceURL":u.as_str(),"providerHotelID":if id.is_empty(){None}else{Some(id)}})).collect();
    Ok(json!({"name":normalized_name,"city":city,"selectedImages":used.len(),"roomCount":normalized_rooms.len(),
        "normalized":{"name":normalized_name,"city":city,"rooms":normalized_rooms,"sources":sources},
        "kind":"import_validation","readyForReview":true,"publishAllowed":false}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hotel()->Value {json!({"name":"Hotel","city":"Makkah","stars":4,
        "sources":[{"provider":"Expedia","sourceURL":"https://www.expedia.com/hotel","providerHotelID":"1234"}],
        "rooms":[{"name":"Twin","maxGuests":2}],"images":[{"selected":true,"isCover":true,"provider":"Expedia",
        "sourcePageURL":"https://www.expedia.com/hotel","url":"https://images.trvl-media.com/1234/room.jpg"}]})}
    #[test]fn blocks_cross_property_or_host_confusion(){
        let mut h=hotel();assert!(hotel_import(&h).is_ok());
        h["images"][0]["url"]=json!("https://images.trvl-media.com.evil.test/1234/room.jpg");assert!(hotel_import(&h).is_err());
        h["images"][0]["url"]=json!("https://images.trvl-media.com/5678/room.jpg");assert!(hotel_import(&h).is_err());
    }
    #[test]fn departure_requires_complete_plan_and_adequate_resources(){
        let room=json!({"single":0,"twin":25,"triple":0,"quad":0});
        let mut d=json!({"product":{"name":"Safa","origin":"Tashkent","flightPlan":"Flight","makkahHotelPlan":"Hotel",
            "madinahHotelPlan":"Hotel","transportPlan":"Bus","visaPlan":"Visa","guidePlan":"Guide","conditions":"Terms",
            "currency":"USD","targetPrice":"1500","archived":false,"makkahNights":7,"madinahNights":3},
            "name":"Trip","startDay":10030,"endDay":10040,"deadlineDay":10020,"minimum":10,"maximum":50,
            "targetPrice":"1500","flightResource":"Flight","hotelResource":"Hotel","transferResource":"Bus","visaResource":"Visa",
            "guideResource":"Guide","responsibleRole":"Operator","directSales":true,
            "capacityPlan":{"makkah":room,"madinah":room,"vehicles":[{"count":2,"seats":25}],"flightSeats":50,"returnSeats":50}});
        let result=departure(&d,10000).unwrap();
        assert_eq!(result["readyForReview"],true); assert_eq!(result["bookingAllowed"],false);
        d["capacityPlan"]["returnSeats"]=json!(49);
        let result=departure(&d,10000).unwrap();
        assert_eq!(result["readyForReview"],false); assert_eq!(result["gaps"][0]["missing"],1);
        d["deadlineDay"]=json!(10030);
        assert!(departure(&d,10000).unwrap()["issues"].as_array().unwrap().iter().any(|x|x=="salesDeadline"));
    }
    #[test]fn room_and_transport_capacity(){
        assert_eq!(room_seats(&json!({"single":1,"twin":2,"triple":3,"quad":4})).unwrap(),30);
        assert!(room_seats(&json!({"single":-1,"twin":2,"triple":3,"quad":4})).is_err());
        assert!(money(&json!("12,34"))); assert!(!money(&json!("1e3")));
    }
}
