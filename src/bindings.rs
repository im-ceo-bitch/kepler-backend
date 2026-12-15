//! Canonical binding names only. Stage 02 deliberately binds no real resources.
//! Stage 03 candidate adds typed adapters in storage.rs; hosted preview remains unbound.
pub const D1_BINDINGS: [(&str, &str); 3] = [
    ("HOTELS_DB", "iumrah-hotels"),
    ("BOOKINGS_DB", "iumrah-core"),
    ("FLIGHTS_DB", "iumrah-flights"),
];
pub const OPTIONAL_R2_BINDINGS: [&str; 2] = ["HOTELS_MEDIA", "PASSPORTS"];
pub const PLATFORM_BINDINGS: [&str; 5] = [
    "AI",
    "BROWSER",
    "IMAGES",
    "HOTEL_IMPORT_WORKFLOW",
    "TELEGRAM_ASSETS",
];

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn binding_names_match_canonical_contract() {
        let contract: Value = serde_json::from_str(include_str!(
            "../contracts/production-binding-contract.json"
        ))
        .expect("valid canonical binding contract");
        let bindings = &contract["bindings"];
        let d1 = bindings["D1"].as_object().expect("D1 map");
        assert_eq!(d1.len(), D1_BINDINGS.len());
        for (name, database) in D1_BINDINGS {
            assert_eq!(d1[name].as_str(), Some(database));
        }
        for (field, names) in [
            ("R2_optional", OPTIONAL_R2_BINDINGS.as_slice()),
            ("platform", PLATFORM_BINDINGS.as_slice()),
        ] {
            let values = bindings[field].as_array().expect("binding array");
            assert_eq!(values.len(), names.len());
            for (value, name) in values.iter().zip(names) {
                assert_eq!(value.as_str(), Some(*name));
            }
        }
    }
}
