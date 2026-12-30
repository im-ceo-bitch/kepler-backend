use kepler_hotel::{directory, nuitee::*};
use serde_json::{json, Value};

const NOW: i64 = 1_767_225_600_000; // 2026-01-01T00:00:00Z

#[test]
fn exact_dates_and_children_are_part_of_the_rate_key() {
    let mut input =
        json!({"checkin":"2026-01-02","checkout":"2026-01-30","adults":2,"children":[0,8,17]});
    let stay = Stay::parse(&input, NOW, false).unwrap();
    assert_eq!(
        stay.rates_key("lp23"),
        "rates:v2:lp23:2026-01-02:2026-01-30:2:0,8,17:UZ:USD"
    );
    assert!(stay.minimum_key("makkah").is_none());
    let query =
        json!({"checkin":"2026-01-02","checkout":"2026-01-30","adults":"2","children":"0,8,17"});
    assert_eq!(
        Stay::parse(&query, NOW, true).unwrap().rates_key("lp23"),
        stay.rates_key("lp23")
    );
    assert_eq!(
        Stay::parse(&json!({}), NOW, true)
            .unwrap()
            .minimum_key("madinah")
            .unwrap(),
        "minimum:v2:madinah:2026-01-11:2026-01-12:2:UZ:USD"
    );
    for ages in [
        json!([-1]),
        json!([18]),
        json!([2.5]),
        json!(["1"]),
        json!([0, 0, 0, 0, 0, 0, 0, 0, 0]),
    ] {
        input["children"] = ages;
        assert_eq!(
            Stay::parse(&input, NOW, false).unwrap_err(),
            "INVALID_CHILD_AGES"
        );
    }
    assert!(stay_dates("2026-02-29", "2026-03-01", NOW).is_none());
    assert!(stay_dates("2026-01-01", "2026-01-30", NOW).is_none());
    assert!(stay_dates("2026-1-01", "2026-01-02", NOW).is_none());
}
#[test]
fn favorites_and_filters_precede_pagination_and_ids_are_not_interchangeable() {
    let rows = json!([
        {"id":"lp101","name":"Hotel","city":"Makkah","stars":4},
        {"id":"lp102","name":"Отель","address":"Площадь","stars":5,"minimumRate":{"price":1},"secret":"private"},
        {"id":"lp103","name":"Отель 2","stars":5},
        {"id":"lp104","name":"Отель 3","stars":5}
    ]);
    let mut q = json!({"stars":"5","query":"ОтеЛЬ","hotelIds":"lp102,lp104","pageSize":"1"});
    let mut first = Page::parse(&q, &rows).unwrap();
    assert_eq!(first.total, 2);
    assert_eq!(first.next, Some(1));
    assert_eq!(first.hotels[0]["id"], "lp102");
    assert!(first.hotels[0].get("secret").is_none());
    first.apply_prices(None, false, false);
    assert_eq!(first.hotels[0]["rateStatus"], "not_requested");
    assert!(first.hotels[0]["minimumRate"].is_null());
    first.apply_prices(
        Some(&json!([{"hotelId":"lp102","price":80,"currency":"USD","taxSecrets":"private"}])),
        true,
        true,
    );
    assert_eq!(first.hotels[0]["rateStatus"], "cached");
    assert!(first.hotels[0]["minimumRate"].get("taxSecrets").is_none());
    q["offset"] = json!("1");
    let mut last = Page::parse(&q, &rows).unwrap();
    assert_eq!(last.hotels[0]["id"], "lp104");
    assert_eq!(last.next, None);
    last.apply_prices(None, false, true);
    assert_eq!(last.hotels[0]["rateStatus"], "provider_error");
    q["hotelIds"] = json!("");
    assert_eq!(Page::parse(&q, &rows).unwrap().total, 0);
    assert!(!hotel_id("lp12:other"));
}
#[test]
fn translations_never_replace_identity_or_price() {
    let data = json!([{"offerId":"verified","roomId":"room","currency":"USD","price":99,"mealPlan":"BB","roomName":"Twin","cancellationDescription":"Terms","refundable":true,"supplierKey":"hidden"}]);
    let mut t = json!({"signature":"[[\"Twin\",\"BB\",\"Terms\"]]","text":[{"roomName":"Номер","offerId":"new","price":1}]});
    let r = rates(&data, Some(&t)).unwrap();
    assert_eq!(r[0]["roomName"], "Номер");
    assert_eq!(r[0]["offerId"], "verified");
    assert_eq!(r[0]["price"], 99);
    assert!(r[0].get("supplierKey").is_none());
    assert_eq!(r[0]["cancellationDeadlines"], json!([]));
    t["signature"] = json!("outdated");
    assert_eq!(rates(&data, Some(&t)).unwrap()[0]["roomName"], "Twin");
    assert!(rates(
        &json!([{"price":20,"currency":"EUR","roomId":"r","offerId":"o"}]),
        None
    )
    .is_none());
    assert_eq!(rates(&json!([]), None), Some(vec![]));
}
#[test]
fn only_requested_hotel_and_public_photos_are_projected() {
    let data = json!({"id":"lp01","name":"sample","images":["file:///tmp/private","https://example.org/test"],
        "rooms":[{"id":"1","name":"R","netCost":5}],"raw":"hidden"});
    let row = detail(&data, "lp01").unwrap();
    assert_eq!(row["images"].as_array().unwrap().len(), 1);
    assert_eq!(row["rooms"][0]["amenities"], json!([]));
    assert!(row.get("raw").is_none() && row["rooms"][0].get("netCost").is_none());
    assert!(detail(&data, "lp02").is_none());
    assert_eq!(language("UZ-Cyrl"), "uz-cyrl");
    assert_eq!(language("not-a-locale"), "en");
    let reviews = reviews(
        &json!({"reviews":[{"id":"r","name":"A","email":"private"}],"nextOffset":5100}),
        true,
    )
    .unwrap();
    assert_eq!(reviews["stale"], true);
    assert!(reviews["nextOffset"].is_null());
    assert!(reviews["reviews"][0].get("email").is_none());
}
#[test]
fn only_public_team_information_and_real_availability() {
    let mut m = json!({"id":"g","active":1,"public_visible":1,"role_kind":"guide","staff_login":"private","phone_uz":"private","overlap":1,"languages_json":"[\"ru\"]"});
    let res = directory::member(&m, "https://example.org", true).unwrap();
    assert_eq!(res["guideAvailable"], false);
    assert_eq!(res["availabilityStatus"], "busy");
    assert_eq!(res["languages"], json!(["ru"]));
    assert!(!res.to_string().contains("private"));
    assert!(directory::member(&m, "", false).unwrap()["guideAvailable"].is_null());
    m["active"] = json!(0);
    assert!(directory::member(&m, "", true).is_none());
    assert!(!directory::valid_range("2026-01-02", "2026-01-01"));
    assert!(directory::valid_range("2026-01-02", "2026-01-02"));
}
#[test]
fn only_published_route_places_and_their_translations() {
    let r = json!({"id":"r","city":"Madinah","status":"published"});
    let p = json!({"id":"p","route_id":"r","status":"published","duration_minutes":20});
    let other = json!({"id":"x","route_id":"r","status":"draft","duration_minutes":30});
    let photo = json!({"place_id":"p","id":"i","object_key":"private"});
    let t = json!({"place_id":"p","locale":"uz-cyrl","title":"Тарих"});
    let result =
        directory::ziyarat(&r, &[p, other], &[photo], &[t], "https://catalog.example").unwrap();
    assert_eq!(result["estimatedMinutes"], 20);
    assert_eq!(result["stopCount"], 1);
    assert_eq!(
        result["places"][0]["translations"]["uz-cyrl"]["title"],
        "Тарих"
    );
    assert_eq!(
        result["places"][0]["images"][0]["url"],
        "https://catalog.example/api/catalog/ziyarats/images/i"
    );
    assert!(!result.to_string().contains("private"));
    assert!(directory::hotel(&Value::Null, &[], &[], &[], "", NOW).is_none());
}
#[test]
fn swift_hotel_directory_omits_source_errors_and_private_price_metadata() {
    let r = json!({"id":"hotel","status":"published","price_status":"fresh","price_error":"private","price_source_url":"private","cover_image_id":"image","price_nightly_price_usd":120});
    let result = directory::hotel_summary(&r, NOW, "https://example.org");
    assert!(!result.to_string().contains("private"));
    assert_eq!(
        result["coverImageURL"],
        "https://example.org/api/catalog/hotels/hotel/images/image"
    );
    assert!(result["price"]["status"].is_string());
}

#[test]
fn unclassified_hotels_follow_swift_fallback_filters() {
    let hotels =
        json!([{"id":"lp1","city":"Makkah","name":"One"},{"id":"lp2","name":"Two","stars":4}]);
    let unknown = Page::parse(&json!({"stars":"5"}), &hotels).unwrap();
    assert_eq!(unknown.total, 1);
    assert_eq!(unknown.hotels[0]["id"], "lp1");
    assert_eq!(
        Page::parse(&json!({"query":"Makkah"}), &hotels)
            .unwrap()
            .total,
        0
    );
}
