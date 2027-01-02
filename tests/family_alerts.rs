#[path = "../src/client_delivery/family.rs"]
mod alerts;

const KEY: &str = "11111111-2222-4333-8444-555555555555";

#[test]
fn provider_only_gets_an_opaque_tap_link() {
    for language in ["en", "ru", "ar", "ms", "tr", "uz", "uz-Cyrl", "id"] {
        let reference = alerts::message(language, KEY, "meeting").unwrap();
        assert_eq!(reference.as_object().unwrap().len(), 3);
        assert_eq!(reference["type"], "family_together");
        assert_eq!(reference["eventID"], KEY);
        assert_eq!(reference["aps"].as_object().unwrap().len(), 2);
        for action in ["askNearby", "askSound", "help"] {
            assert_eq!(alerts::message(language, KEY, action).unwrap(), reference);
        }
    }
    assert!(alerts::message("ru", "custom-url", "help").is_none());
    assert!(alerts::message("ru", KEY, "position").is_none());
    assert_ne!(
        alerts::message("ru", KEY, "help"),
        alerts::message("en", KEY, "help")
    );
}

#[test]
fn deadline_expires_and_never_slides() {
    assert_eq!(alerts::deadline(100, 100_999), None);
    assert_eq!(alerts::deadline(100, 220_155), Some(220));
    assert_eq!(alerts::deadline(217, 220_155), Some(220));
    assert_eq!(alerts::deadline(220, 220_155), None);
    assert_eq!(alerts::deadline(100, i64::MAX), Some(700));
}
