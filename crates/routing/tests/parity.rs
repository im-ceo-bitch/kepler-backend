use kepler_routing::{classify, pending_core_package, pending_hotel_operation, public_trip_share};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    path: String,
    route: String,
    pending_core_package: bool,
    pending_hotel_operation: bool,
    public_trip_share: bool,
}

#[test]
fn canonical_121_routes() {
    let fixtures: Vec<Fixture> = serde_json::from_str(include_str!(
        "../../../contracts/router-fixtures.json"
    ))
    .expect("valid immutable fixture");
    assert_eq!(fixtures.len(), 121);
    for f in fixtures {
        assert_eq!(classify(&f.path).as_str(), f.route, "{}", f.path);
        assert_eq!(pending_core_package(&f.path), f.pending_core_package, "{}", f.path);
        assert_eq!(pending_hotel_operation(&f.path), f.pending_hotel_operation, "{}", f.path);
        assert_eq!(public_trip_share(&f.path), f.public_trip_share, "{}", f.path);
    }
}

#[test]
fn rejects_boundary_confusion() {
    for p in ["/api/accounting", "/api/packageevil", "/v10", "/api/admin/hotels2"] {
        assert_eq!(classify(p).as_str(), "missing");
    }
    assert!(!public_trip_share("/api/package/booking/IUM-1234-ABC1234/share"));
    assert!(!public_trip_share("/api/package/shares/abc"));
}

#[test]
fn malformed_escape_is_pending_not_public() {
    for p in [
        "/api/catalog/hotels/%FF",
        "/api/admin/hotels/%2",
        "/api/admin/hotels/%GG",
        "/api/admin/hotels/%6fperations",
        "/api/catalog/hotels/%63lient",
    ] {
        assert!(pending_hotel_operation(p));
    }
    assert!(!pending_hotel_operation("/api/catalog/hotels/cli+ent"));
}
