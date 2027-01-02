//! Pure server-side projection of Kepler's existing estimate.
//! No quote proof, booking, supplier markups or mutable state.
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

fn estimate(raw: &str) -> Result<Value, &'static str> {
    if raw.len() > 16384 {
        return Err("INVALID_COMPONENTS");
    }
    let input = serde_json::from_str(raw).map_err(|_| "INVALID_COMPONENTS")?;
    let price = kepler_pricing::calculate(&input, true, "")?;
    if price["bookingAllowed"] != false
        || price["isEstimated"] != true
        || price["currency"] != "USD"
    {
        return Err("INVALID_ESTIMATE");
    }
    Ok(json!({
        "totalPackagePrice": price["totalPackagePrice"],
        "pricePerPerson": price["pricePerPerson"],
        "currency": price["currency"],
        "isEstimated": true,
        "bookingAllowed": false,
    }))
}

#[wasm_bindgen]
pub fn estimate_json(raw: &str) -> String {
    estimate(raw)
        .unwrap_or_else(|code| json!({"error": code}))
        .to_string()
}

// This module never exposes a snapshot. The sole source of rows is the
// customer-facing projection already produced by Kepler, including add-ons,
// fees and any signed rounding adjustment. Do not derive fees from rates.
fn cents(value: &Value) -> Option<i64> {
    let raw = value.as_f64()? * 100.0;
    let integer = raw.round();
    if !raw.is_finite() || (raw - integer).abs() > 0.000001 || integer.abs() > 25_000_000.0 {
        return None;
    }
    Some(integer as i64)
}

fn project(summary: &Value, estimate: &Value) -> Option<Vec<Value>> {
    if summary["version"] != "trip-summary-v2"
        || summary["currency"] != "USD"
        || cents(&summary["totalUsd"])? != cents(&estimate["totalPackagePrice"])?
        || cents(&summary["perPilgrimUsd"])? != cents(&estimate["pricePerPerson"])?
    {
        return None;
    }
    let components = summary["components"].as_array()?;
    if !(1..=13).contains(&components.len()) {
        return None;
    }
    let mut sum = 0;
    let mut rows = Vec::with_capacity(components.len() + 3);
    let mut seen = std::collections::BTreeSet::new();
    for c in components {
        let kind = c["code"].as_str()?;
        let value = cents(&c["amountUsd"])?;
        if value < 0
            || !seen.insert(kind)
            || !matches!(
                kind,
                "flight_roundtrip"
                    | "flight_outbound"
                    | "makkah_hotel"
                    | "madinah_hotel"
                    | "visa"
                    | "meals"
                    | "transfers"
                    | "vip_transfer_upgrade"
                    | "haramain_train_addon"
                    | "accompaniment"
                    | "ziyarat_makkah"
                    | "ziyarat_madinah"
            )
        {
            return None;
        }
        sum += value;
        rows.push(json!({"kind": kind, "cents": value}));
    }
    if sum != cents(&summary["servicesSubtotalUsd"])? {
        return None;
    }
    for (kind, key) in [
        ("support", "supportAmountUsd"),
        ("payment", "paymentAmountUsd"),
        ("rounding", "roundingUsd"),
    ] {
        let value = cents(&summary[key])?;
        if value < 0 && kind != "rounding" {
            return None;
        }
        sum += value;
        rows.push(json!({"kind": kind, "cents": value}));
    }
    (sum == cents(&summary["totalUsd"])?).then_some(rows)
}

fn breakdown(raw: &str) -> Option<Vec<Value>> {
    let retail = estimate(raw).ok()?;
    let input: Value = serde_json::from_str(raw).ok()?;
    // This pilot supports the standard meal line only. A custom supplier
    // vector can carry free-form labels or codes that must not reach the UI.
    if !input["hotelMealComponents"].is_null() {
        return None;
    }
    let details = kepler_pricing::calculate(&input, false, "").ok()?;
    if details["currency"] != retail["currency"]
        || details["totalPackagePrice"] != retail["totalPackagePrice"]
        || details["pricePerPerson"] != retail["pricePerPerson"]
    {
        return None;
    }
    project(&details["snapshot"]["tripSummary"], &retail)
}

#[wasm_bindgen]
pub fn breakdown_json(raw: &str) -> String {
    json!(breakdown(raw)).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_or_inconsistent_public_rows_are_not_repaired() {
        let estimate = json!({"totalPackagePrice":10.5, "pricePerPerson":5.25});
        let summary = json!({
            "version":"trip-summary-v2", "currency":"USD",
            "components":[{"code":"transfers", "amountUsd":9.5, "private":"ignored"}],
            "servicesSubtotalUsd":9.5, "paymentAmountUsd":0.21,
            "supportAmountUsd":0.86, "roundingUsd":-0.07, "totalUsd":10.5, "perPilgrimUsd":5.25
        });
        let expected = json!([
            {"kind":"transfers","cents":950},{"kind":"support","cents":86},
            {"kind":"payment","cents":21},{"kind":"rounding","cents":-7}
        ]);
        assert_eq!(json!(project(&summary, &estimate).unwrap()), expected);
        for (key, value) in [
            ("totalUsd", json!(10.51)),
            ("perPilgrimUsd", json!(5.24)),
            ("servicesSubtotalUsd", json!(9.49)),
            ("roundingUsd", json!(-0.06)),
            ("paymentAmountUsd", json!(0.209)),
            ("supportAmountUsd", Value::Null),
            ("currency", json!("EUR")),
            ("version", json!("trip-summary-v3")),
            ("components", json!([{"code":"untrusted","amountUsd":9.5}])),
            (
                "components",
                json!([{"code":"transfers","amountUsd":5.0},{"code":"transfers","amountUsd":4.5}]),
            ),
        ] {
            let mut changed = summary.clone();
            changed[key] = value;
            assert!(
                project(&changed, &estimate).is_none(),
                "unexpectedly accepted {key}"
            );
        }
    }
}
