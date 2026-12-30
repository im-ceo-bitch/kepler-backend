//! Whitelist fields returned by LiteAPI. Never forward payment or provider metadata.
use super::{hotel_id, text, Stay};
use serde_json::{json, Value};
type Outcome<T> = Result<T, &'static str>;
fn arr(x: &Value) -> &[Value] {
    x.as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn raw(x: &Value) -> String {
    if x.is_number() {
        x.to_string()
    } else {
        x.as_str().unwrap_or("").trim().to_string()
    }
}
fn first<'a>(x: &'a Value, keys: &[&str]) -> &'a Value {
    keys.iter()
        .find_map(|k| x.get(k).filter(|v| !v.is_null() && v.as_str() != Some("")))
        .unwrap_or(&Value::Null)
}
fn plain(x: &Value) -> String {
    let mut out = String::new();
    let mut hidden = false;
    for ch in raw(x).chars() {
        match ch {
            '<' => {
                hidden = true;
                out.push(' ')
            }
            '>' => hidden = false,
            _ if !hidden => out.push(ch),
            _ => (),
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
pub fn number(x: &Value) -> Option<f64> {
    x.as_f64()
        .or_else(|| x.as_str()?.trim().parse().ok())
        .filter(|v| v.is_finite() && *v >= 0.)
}
fn money(x: &Value) -> Option<f64> {
    let x = if x.is_array() { &x[0] } else { x };
    if x.is_object() {
        number(first(x, &["amount", "value", "total"]))
    } else {
        number(x)
    }
}
fn integer(x: &Value) -> Option<u64> {
    number(x)
        .filter(|v| v.fract() == 0. && *v < 1e10)
        .map(|v| v as u64)
}
fn photos(x: &Value, cover: &str) -> Vec<String> {
    let mut out = Vec::new();
    for u in std::iter::once(cover).chain(
        arr(x)
            .iter()
            .map(|v| v.as_str().unwrap_or_else(|| text(v, "url"))),
    ) {
        if u.starts_with("https://") && u.len() <= 4096 && !out.iter().any(|s| s == u) {
            out.push(u.to_string());
            if out.len() == 150 {
                break;
            }
        }
    }
    out
}
fn amenities(x: &Value) -> Vec<String> {
    arr(x)
        .iter()
        .map(|v| plain(v.get("name").unwrap_or(v)))
        .filter(|s| !s.is_empty())
        .collect()
}
pub fn item(h: &Value) -> Option<Value> {
    let id = text(h, "id");
    let name = text(h, "name").trim();
    if !hotel_id(id) || name.is_empty() || !h["deletedAt"].is_null() {
        return None;
    }
    let cover = raw(first(h, &["thumbnail", "main_photo"]));
    let mut images = photos(first(h, &["hotelImages", "images"]), &cover);
    images.truncate(3);
    Some(
        json!({"id":id,"name":name,"city":text(h,"city"),"address":text(h,"address"),"stars":number(first(h,&["stars","starRating"])),"previewImages":images,"rating":number(&h["rating"]),"reviewCount":integer(&h["reviewCount"]),"coverImageURL":cover.starts_with("https://").then_some(&cover),"latitude":number(&h["latitude"]).or_else(||number(&h["location"]["latitude"])),"longitude":number(&h["longitude"]).or_else(||number(&h["location"]["longitude"]))}),
    )
}
pub fn detail(h: &Value, id: &str) -> Option<Value> {
    let mut out = item(h)?;
    if out["id"] != id {
        return None;
    }
    out["images"] = json!(photos(&h["hotelImages"], text(h, "main_photo")));
    out["amenities"] = json!(amenities(&h["hotelFacilities"]));
    out["description"] = json!(plain(&h["hotelDescription"]));
    out["importantInformation"] = json!(plain(&h["hotelImportantInformation"]));
    for key in ["checkin", "checkout"] {
        out[key] = json!(plain(h["checkinCheckoutTimes"].get(key).unwrap_or(&h[key])))
    }
    out["rooms"]=Value::Array(arr(&h["rooms"]).iter().map(|r|json!({"id":raw(&r["id"]),"name":plain(first(r,&["roomName","name"])),"description":plain(&r["description"]),"maxOccupancy":integer(&r["maxOccupancy"]),"images":photos(&r["photos"],""),"amenities":amenities(&r["roomAmenities"])})).collect());
    out["policies"] = Value::Array(
        arr(&h["policies"])
            .iter()
            .map(|p| json!({"title":plain(&p["name"]),"description":plain(&p["description"])}))
            .collect(),
    );
    Some(out)
}
pub fn reviews(x: &Value, id: &str, offset: u32) -> Option<Value> {
    let rows = x["data"].as_array()?;
    let total = integer(&x["total"]);
    let next = offset + 10;
    let items:Vec<_>=rows.iter().take(10).enumerate().map(|(index,row)|{
 let mut v=json!({"id":if row["reviewId"].is_null(){format!("{id}:{}",offset as usize+index)}else{raw(&row["reviewId"])},"rating":number(&row["averageScore"]).filter(|s|*s<=10.)});
 for key in ["name","country","date","headline","pros","cons","source","language"]{v[key]=json!(plain(&row[key]))}
 v}).collect();
    Some(
        json!({"ok":true,"reviews":items,"stale":false,"total":total,"nextOffset":(rows.len()>=10&&next<=5000&&total.is_none_or(|n|n>next as u64)).then_some(next)}),
    )
}
pub fn request(stay: &Stay, ids: &[&str], rates: bool) -> Value {
    let children: Vec<_> = stay
        .ages
        .split(',')
        .filter_map(|s| s.parse::<u64>().ok())
        .collect();
    let mut room = json!({"adults":stay.adults});
    if rates || !children.is_empty() {
        room["children"] = json!(children)
    }
    let mut payload = json!({"hotelIds":ids,"checkin":stay.checkin,"checkout":stay.checkout,"occupancies":[room],"currency":"USD","guestNationality":"UZ","timeout":30});
    if rates {
        payload["roomMapping"] = json!(true);
        payload["maxRatesPerHotel"] = json!(50)
    }
    payload
}
pub fn minimum_key(stay: &Stay, city: &str, ids: &[&str]) -> String {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    format!(
        "minimum:v2:{city}:{}:{}:{}{}:UZ:USD:{}",
        stay.checkin,
        stay.checkout,
        stay.adults,
        if stay.ages.is_empty() {
            String::new()
        } else {
            format!(":children:{}", stay.ages)
        },
        ids.join(",")
    )
}
fn usd(x: &Value) -> bool {
    let c = text(x, "currency");
    c.is_empty() || c.eq_ignore_ascii_case("USD")
}
pub fn minimums(x: &Value, ids: &[&str]) -> Outcome<Value> {
    let rows = x["data"].as_array().ok_or("NUITEE_INVALID_MINIMUMS")?;
    Ok(Value::Array(rows.iter().filter_map(|r|{
 let price=money(&r["price"])?;let id=text(r,"hotelId");
 (price>0.&&ids.contains(&id)&&usd(r)&&usd(&r["price"])&&usd(&r["price"][0])).then(||json!({"price":price,"currency":"USD","hotelId":id,"offerId":text(r,"offerId")}))
 }).collect()))
}
fn meals(name: &str) -> Value {
    let b = name.trim().to_ascii_lowercase();
    let none = [
        "room only",
        "no meals",
        "without meals",
        "breakfast not included",
        "without breakfast",
        "no breakfast",
    ]
    .iter()
    .any(|s| b.contains(s));
    let full = matches!(b.as_str(), "fb" | "ai")
        || [
            "full board",
            "all inclusive",
            "all-inclusive",
            "allinclusive",
        ]
        .iter()
        .any(|s| b.contains(s));
    let half = b == "hb" || b.contains("half board");
    json!({"breakfast":!none&&(full||half||b=="bb"||b.contains("breakfast")),"lunch":!none&&full,"dinner":!none&&(full||half||b.contains("dinner"))})
}
pub fn offers(x: &Value, id: &str) -> Outcome<Value> {
    let rows = x["data"].as_array().ok_or("NUITEE_INVALID_RATES")?;
    let mut out = Vec::new();
    for room in rows
        .iter()
        .filter(|r| r["hotelId"] == id)
        .flat_map(|r| arr(&r["roomTypes"]))
    {
        let rates = arr(&room["rates"]);
        for r in rates {
            let retail = &r["retailRate"];
            let mut total = &retail["total"];
            if total.is_null() && rates.len() == 1 {
                total = &room["offerRetailRate"]
            }
            let Some(price) = money(total).filter(|v| *v > 0.) else {
                continue;
            };
            let offer = if text(room, "offerId").is_empty() {
                text(r, "offerId")
            } else {
                text(room, "offerId")
            };
            if offer.is_empty()
                || offer.len() > 20000
                || !usd(total)
                || !usd(&total[0])
                || !usd(r)
                || !usd(retail)
            {
                continue;
            }
            let c = r
                .get("cancellationPolicies")
                .filter(|p| p.is_object())
                .unwrap_or(&room["cancellationPolicies"]);
            let tag = text(c, "refundableTag");
            let deadlines:Vec<_>=arr(&c["cancelPolicyInfos"]).iter().map(|d|json!({"until":text(d,"cancelTime"),"amount":money(first(d,&["amount","fee","penaltyAmount"]))})).collect();
            let arrival:Vec<_>=arr(&retail["taxesAndFees"]).iter().filter(|f|f["included"]==false).map(|f|json!({"amount":money(first(f,&["amount","total"])),"currency":f["currency"].as_str().unwrap_or("USD")})).collect();
            let board = plain(first(r, &["boardName", "boardType"]));
            let name = if text(r, "name").is_empty() {
                plain(&room["name"])
            } else {
                plain(&r["name"])
            };
            out.push(json!({"offerId":offer,"roomId":raw(&r["mappedRoomId"]),"roomName":if name.is_empty(){"Room"}else{&name},"mealPlan":board,"includedMeals":meals(&board),"price":price,"currency":"USD","refundable":tag=="RFN","cancellationTag":tag,"cancellationDescription":plain(first(c,&["description","name"])),"cancellationDeadlines":deadlines,"chargeOnArrival":arrival}));
        }
    }
    out.sort_by(|a, b| {
        a["price"]
            .as_f64()
            .unwrap()
            .total_cmp(&b["price"].as_f64().unwrap())
    });
    Ok(Value::Array(out))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn family_key() {
        let stay = Stay {
            checkin: "2027-01-01".into(),
            checkout: "2027-01-03".into(),
            adults: 2,
            ages: "3,8".into(),
        };
        assert_eq!(
            minimum_key(&stay, "makkah", &["lpB", "lpA"]),
            "minimum:v2:makkah:2027-01-01:2027-01-03:2:children:3,8:UZ:USD:lpA,lpB"
        );
        assert_eq!(
            request(&stay, &["lpA"], true)["occupancies"][0]["children"],
            json!([3, 8])
        );
    }
    #[test]
    fn filter_rates() {
        let raw = json!({"data":[{"hotelId":"lp1","roomTypes":[{"offerId":"first","rates":[{"mappedRoomId":22,"boardType":"HB","retailRate":{"total":[{"amount":"120.1","currency":"USD"}],"taxesAndFees":[{"included":false,"amount":10}]},"cancellationPolicies":{"refundableTag":"RFN"}},{"retailRate":{"total":{"amount":1,"currency":"EUR"}}}]}]}]});
        let rates = offers(&raw, "lp1").unwrap();
        assert_eq!(rates.as_array().unwrap().len(), 1);
        assert_eq!(rates[0]["roomId"], "22");
        assert_eq!(rates[0]["price"], 120.1);
        assert_eq!(rates[0]["includedMeals"]["dinner"], true);
        assert_eq!(rates[0]["refundable"], true);
        assert_eq!(rates[0]["chargeOnArrival"][0]["amount"], 10.);
        assert_eq!(offers(&raw, "lpOther").unwrap(), json!([]));
        assert!(offers(&json!({}), "lp1").is_err())
    }
    #[test]
    fn filters() {
        let h = json!({"id":"lp1","name":"Hotel","hotelDescription":"<p>Hello &amp; Welcome</p>","accountToken":"private","hotelImages":["http://foo","https://a","https://a"]});
        let d = detail(&h, "lp1").unwrap();
        assert_eq!(d["description"], "Hello & Welcome");
        assert_eq!(d["images"], json!(["https://a"]));
        assert!(d.get("accountToken").is_none());
        assert!(detail(&h, "lp2").is_none())
    }
}
