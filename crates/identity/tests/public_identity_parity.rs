use kepler_identity::{public_card,staff_recovery_digest,random_staff_hex};
use serde_json::Value;
#[test]
fn original_public_identity_route_oracle(){
    let cases:Vec<Value>=serde_json::from_str(include_str!("../../../tests/fixtures/public-identity-parity.json")).unwrap();
    for c in cases{assert_eq!(public_card::trip(&c["row"],&c["payload"]),c["expected"]["trips"][0]);assert_eq!(public_card::identity(&c["person"],123456),c["expected"]["identity"]);}
}
#[test]
fn legacy_staff_hmac(){
    assert_eq!(staff_recovery_digest("fixture-secret","owner@example.invalid",&"a".repeat(48),"012345").as_deref(),Some("51022534564620a89f1ec3dcb22f5387a8f59c1f7aec828f4df3a6e03f5a339e"));
    let a=random_staff_hex().unwrap();let b=random_staff_hex().unwrap();assert_eq!(a.len(),48);assert_ne!(a,b);assert!(a.bytes().all(|b|b.is_ascii_hexdigit()));
}
