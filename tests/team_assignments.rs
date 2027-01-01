#[path = "../src/team_assignments.rs"]
mod assignments;
use assignments::{duty_names, expose_duties, Assignment};
use serde_json::json;

#[test]
fn every_combination_round_trips_without_owner_or_global_privileges() {
    for mask in 1..32 {
        let duties = duty_names(mask);
        let base = if mask & 1 != 0 {
            "admin"
        } else if mask & 6 != 0 {
            "operator"
        } else {
            "viewer"
        };
        let parsed = Assignment::parse(&json!({"role": base, "duties": duties})).unwrap();
        assert_eq!(parsed.mask, mask);
        assert_eq!(parsed.explicit_flag(), "1");
        let mut rows = [json!({"role": base, "dutyMask": mask}), json!({"role": "owner"})];
        expose_duties(&mut rows);
        assert_eq!(rows[0], json!({"role": base, "duties": duties}));
        assert_eq!(rows[1], json!({"role": "owner"}));
    }
}

#[test]
fn legacy_roles_keep_their_effective_duties() {
    for (role, mask) in [("admin", 7), ("operator", 6), ("viewer", 0),
                          ("cashier", 8), ("guide", 16)] {
        let parsed = Assignment::parse(&json!({"role": role})).unwrap();
        assert_eq!(parsed.mask, mask);
        assert_eq!(parsed.explicit_flag(), "0");
    }
    assert_eq!(duty_names(7), json!(["admin","sales","booking"]));
    assert_eq!(duty_names(24), json!(["cashier","guide"]));
}

#[test]
fn invalid_or_conflicting_assignments_do_not_fall_back_to_legacy_permissions() {
    for body in [
        json!({"role":"owner"}),
        json!({"role":"superadmin"}),
        json!({"role":"owner","duties":["admin"]}),
        json!({"role":"viewer","duties":["admin"]}),
        json!({"role":"operator","duties":["cashier","guide"]}),
        json!({"role":"admin","duties":["booking"]}),
        json!({"role":"admin","duties":null}),
        json!({"role":"admin","duties":"admin"}),
        json!({"role":"admin","duties":["admin",true]}),
        json!({"role":"admin","duties":["admin","admin"]}),
        json!({"role":"admin","duties":["admin","owner"]}),
        json!({"role":"admin","duties":["admin","platform_admin"]}),
        json!({"role":"operator","duties":[]}),
        json!({"duties":["sales"]}),
    ] {
        assert!(Assignment::parse(&body).is_none(), "accepted {body}");
    }
}

#[test]
fn legacy_omission_is_not_an_explicit_revocation() {
    let mut rows = [json!({"dutyMask":null}), json!({"dutyMask":0}), json!({"dutyMask":2.0})];
    expose_duties(&mut rows);
    assert_eq!(rows[0], json!({}));
    assert_eq!(rows[1], json!({"duties":[]}));
    assert_eq!(rows[2], json!({"duties":["sales"]}));
}
