use kepler_identity::*;
use serde_json::{json, Value};

fn vectors() -> Value {
    serde_json::from_str(include_str!("../../../tests/fixtures/identity-vectors.json")).unwrap()
}
fn s<'a>(v: &'a Value, key: &str) -> &'a str {v[key].as_str().unwrap()}
#[test]
fn legacy_crypto_vectors() {
    let v=vectors();
    assert_eq!(sha256_hex(s(&v,"sessionToken")),s(&v,"sessionHash"));
    assert_eq!(legacy_password_digest(s(&v,"password"),s(&v,"salt"),100_000).as_deref(),Some(s(&v,"passwordDigest")));
    assert_eq!(recovered_staff_password_digest(s(&v,"staffPassword"),s(&v,"salt"),s(&v,"fixtureSecret")).as_deref(),Some(s(&v,"staffPasswordDigest")));
    for iterations in [0,100_001,u32::MAX] {assert!(legacy_password_digest(s(&v,"password"),s(&v,"salt"),iterations).is_none());}
    assert!(legacy_password_digest("short",s(&v,"salt"),100_000).is_none());
    assert!(secret_eq("same","same"));assert!(!secret_eq("same","diff"));assert!(!secret_eq("",""));
}
#[test]
fn staff_signature_and_revocation() {
    let v=vectors();let token=s(&v,"staffToken");let secret=s(&v,"fixtureSecret");
    let claims=verify_staff_token(token,secret,1760000000).unwrap();
    assert_eq!(serde_json::to_value(&claims).unwrap(),v["staffClaims"]);
    assert!(staff_version_matches(&claims,2));assert!(!staff_version_matches(&claims,1));
    assert!(verify_staff_token(token,secret,4102444800).is_none());
    assert!(verify_staff_token(token,"wrong",1760000000).is_none());
    assert!(verify_staff_token(&format!("{token}.bad"),secret,1760000000).is_none());
    assert!(verify_staff_token(&format!("A{token}"),secret,1760000000).is_none());
    assert!(verify_staff_token(token,"",1760000000).is_none());
}
#[test]
fn credentials_and_routes() {
    assert_eq!(bearer("bEaReR xyz"),Some("xyz"));
    for invalid in ["Basic abc","Bearer ","Bearer a b","éééééé"] {assert!(bearer(invalid).is_none());}
    assert!(bearer(&format!("Bearer {}","x".repeat(257))).is_none());
    assert_eq!(cookie("other=123; iumrah_account_session=a%2Eb",ACCOUNT_COOKIE).as_deref(),Some("a.b"));
    assert!(cookie("iumrah_account_session=a; iumrah_account_session=b",ACCOUNT_COOKIE).is_none());
    assert!(cookie("iumrah_account_session=%0A",ACCOUNT_COOKIE).is_none());
    assert!(device_credentials_valid("installation-fixture-123","abcdefghijklmnopqrstuvwxyz012345"));
    assert!(!device_credentials_valid("short","abcdefghijklmnopqrstuvwxyz012345"));
    assert!(!device_credentials_valid("installation-fixture-123","not a device secret"));
    assert_eq!(IdentityRoute::resolve("/api/account/session"),Some(IdentityRoute::WebSession));
    assert!(IdentityRoute::resolve("/api/account/session/extra").is_none());
    assert!(IdentityRoute::resolve("/api/package/client/account/apple/sign-in").is_none());
    assert_eq!(IdentityRoute::PackageLogout.method(),"POST");
    assert_eq!(IdentityRoute::HotelSession.invalid_error(),"ACCOUNT_SESSION_EXPIRED");
}
#[test]
fn profile_formats() {
    let p: Pilgrim=serde_json::from_value(json!({"id":123456,"first_name":"  Тест ","last_name":"Паломник","display_name":"Псевдоним","phone":null,"email":null,"telegram":null,"whatsapp":null})).unwrap();
    let package=serde_json::to_value(p.profile(false)).unwrap();
    assert_eq!(package["iumrahID"],"00123456");
    let hotel=serde_json::to_value(p.profile(true)).unwrap();
    assert_eq!(hotel["displayName"],"Тест Паломник");
    assert_eq!(package["displayName"],"Псевдоним");
}
#[test]
fn login_inputs(){assert_eq!(login_identifier("00123456"),Some(LoginIdentifier::Id(123456)));assert_eq!(login_identifier(" TEST@Example.invalid "),Some(LoginIdentifier::Email("test@example.invalid".into())));for v in ["00000000","123","a@@example.invalid","a b@example.invalid","x@example.c"]{assert!(login_identifier(v).is_none());}let a=random_token().unwrap();let b=random_token().unwrap();assert_eq!(a.len(),43);assert_ne!(a,b);}

#[test]
fn otp_compatibility(){assert_eq!(otp_digest("012345","fixture-salt",100000).as_deref(),Some("iSAHTgWCp9koj5eMpfEsfUgqJc4JD9pFfD2TJoCrOk0"));assert!(otp_digest("12345","fixture-salt",100000).is_none());assert!(legacy_password_digest("012345","fixture-salt",100000).is_none());assert!(otp_digest("012345","fixture-salt",100001).is_none());let otp=random_otp().unwrap();assert_eq!(otp.len(),6);assert!(otp.bytes().all(|b|b.is_ascii_digit()));}

#[test]
fn staff_token_signing_round_trip_and_credential_version() {
    let secret = "fixture-only-secret";
    let now = 1760000000000;
    let token = kepler_identity::create_staff_token("fixture-owner", 2, secret, now).unwrap();
    let claims = kepler_identity::verify_staff_token(&token, secret, now / 1000).unwrap();
    assert_eq!(claims.sub, "fixture-owner");
    assert_eq!(claims.credential_version, 2);
    assert_eq!(claims.exp, now / 1000 + 604800);
    assert!(kepler_identity::verify_staff_token(&token, "wrong", now / 1000).is_none());
    assert!(kepler_identity::verify_staff_token(&token, secret, claims.exp).is_none());
    assert!(kepler_identity::staff_equal(secret, "password", "fixture", "fixture"));
    assert!(!kepler_identity::staff_equal(secret, "password", "fixture", "other"));
}
