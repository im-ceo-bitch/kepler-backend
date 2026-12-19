//! Business USD v1. Only trusted rate records enter this calculator.
//! Round once per public pilgrim, as in BookingPricingEditorSheet.
use serde_json::{json, Value};
use std::collections::BTreeSet;
type Result<T> = std::result::Result<T, &'static str>;
fn integer(v: &Value, min: i64, max: i64) -> Result<i64> {
    v.as_i64()
        .filter(|x| (min..=max).contains(x))
        .ok_or("INVALID_RATE_OR_QUANTITY")
}
fn rounded(a: i64, b: i64) -> i64 {
    (a + b / 2) / b
}
pub fn quote(
    card: &Value,
    tier: &str,
    counts: [i64; 3],
    rooms: i64,
    capacity: i64,
) -> Result<Value> {
    let markup = match tier {
        "economy" | "standard" | "comfort" => 25,
        "luxury" => 35,
        _ => return Err("INVALID_TIER"),
    };
    let [adults, children, infants] = counts;
    if counts.iter().any(|n| !(0..=100).contains(n)) || !(1..=10000).contains(&capacity) {
        return Err("INVALID_PARTY");
    }
    let total = adults + children + infants;
    if adults < 1
        || total > 100
        || total > capacity
        || rooms < 1
        || rooms > adults
        || rooms * 5 < adults + children
    {
        return Err("INVALID_OCCUPANCY");
    }
    if card["currency"] != "USD" {
        return Err("UNSUPPORTED_CURRENCY");
    }
    let mn = integer(&card["makkahNights"], 1, 90)?;
    let dn = integer(&card["madinahNights"], 0, 90)?;
    let lines = card["lines"]
        .as_array()
        .filter(|v| v.len() <= 32)
        .ok_or("INVALID_RATES")?;
    let mut seen = BTreeSet::new();
    let mut costs = vec![];
    let mut supplier = 0;
    for line in lines {
        let code = line["code"].as_str().ok_or("INVALID_COMPONENT")?;
        if !matches!(
            code,
            "flight_roundtrip"
                | "flight_outbound"
                | "makkah_hotel"
                | "madinah_hotel"
                | "visa"
                | "transfers"
                | "accompaniment"
                | "meals"
                | "ziyarat_makkah"
                | "ziyarat_madinah"
                | "esim"
                | "train"
                | "insurance"
                | "care"
        ) || !seen.insert(code)
        {
            return Err("INVALID_COMPONENT");
        }
        let unit = integer(&line["cents"], 0, 25_000_000)?;
        let basis = line["basis"].as_str().ok_or("INVALID_BASIS")?;
        let (qty, divisor) = match basis {
            "person" => (total, 1),
            "seat" => (adults + children, 1),
            "party" => (1, 1),
            "departure" => (total, capacity),
            "roomNight" if code == "makkah_hotel" => (rooms * mn, 1),
            "roomNight" if code == "madinah_hotel" && dn > 0 => (rooms * dn, 1),
            "vehicle" => {
                let n = integer(&line["seats"], 1, 100)?;
                ((total + n - 1) / n, 1)
            }
            "mealDay" => ((adults + children) * (mn + dn + 1), 1),
            "age" => (adults, 1),
            _ => return Err("INVALID_BASIS"),
        };
        let mut cost = rounded(unit * qty, divisor);
        if basis == "age" {
            cost += children * integer(&line["childCents"], 0, 25_000_000)?
                + infants * integer(&line["infantCents"], 0, 25_000_000)?
        }
        if matches!(
            code,
            "flight_roundtrip" | "flight_outbound" | "makkah_hotel" | "madinah_hotel"
        ) && cost == 0
        {
            return Err("INCOMPLETE_RATE");
        }
        supplier += cost;
        if supplier > 25_000_000 {
            return Err("PRICE_LIMIT");
        }
        costs.push((code, cost));
    }
    if seen.contains("flight_roundtrip") == seen.contains("flight_outbound")
        || !seen.contains("makkah_hotel")
        || seen.contains("madinah_hotel") != (dn > 0)
    {
        return Err("INCOMPLETE_RATE");
    }
    // Exact ratio before rounding. Bounded inputs above keep all products in i64.
    let numerator = supplier * (100 + markup);
    let per = rounded(numerator, 98 * 500 * total).max(1) * 500;
    let price = per * total;
    if price > 25_000_000 {
        return Err("PRICE_LIMIT");
    }
    let payment = rounded(price * 2, 100);
    let services = rounded((price - payment) * 100, 109);
    let support = rounded(services * 9, 100);
    let rounding = price - payment - services - support;
    if services < supplier {
        return Err("NEGATIVE_COMPONENT_MARGIN");
    }
    let mut public = vec![];
    let mut internal = vec![];
    let (mut accumulated, mut assigned) = (0, 0);
    for (code, cost) in costs {
        accumulated += cost;
        let target = rounded(accumulated * services, supplier);
        let retail = target - assigned;
        assigned = target;
        public.push(json!({"code":code,"amount":retail,"policy":super::policy(code)}));
        internal.push(json!({"code":code,"cost":cost,"retail":retail,"margin":retail-cost}));
    }
    let calculated = rounded(numerator, 98);
    Ok(
        json!({"client":{"version":"business-usd-v1","tier":tier,"currency":"USD","travelers":total,"adults":adults,"children":children,"infants":infants,"rooms":rooms,"makkahNights":mn,"madinahNights":dn,"components":public,"services":services,"support9":support,"payment2":payment,"rounding":rounding,"total":price,"perPerson":per},
 "internal":{"supplier":supplier,"components":internal,"markupPercent":markup,"markup":rounded(supplier*markup,100),"calculated":calculated,"priceAdjustment":price-calculated,"componentMargin":services-supplier,"estimatedMargin":price-supplier-payment}}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    fn card() -> Value {
        json!({"currency":"USD","makkahNights":4,"madinahNights":0,"lines":[{"code":"flight_roundtrip","basis":"age","cents":50000,"childCents":30000,"infantCents":5000},{"code":"makkah_hotel","basis":"roomNight","cents":10000},{"code":"transfers","basis":"vehicle","seats":3,"cents":15000},{"code":"accompaniment","basis":"departure","cents":50000}]})
    }
    #[test]
    fn exact_tiers() {
        for tier in ["economy", "standard", "comfort", "luxury"] {
            for n in 1..=100 {
                let r = quote(&card(), tier, [n, 0, 0], (n + 4) / 5, 100).unwrap();
                let p = &r["client"];
                let x = |k: &str| p[k].as_i64().unwrap();
                assert_eq!(x("perPerson") % 500, 0);
                assert_eq!(x("total"), n * x("perPerson"));
                assert_eq!(
                    x("services") + x("support9") + x("payment2") + x("rounding"),
                    x("total")
                );
                assert_eq!(
                    p["components"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|c| c["amount"].as_i64().unwrap())
                        .sum::<i64>(),
                    x("services")
                );
                assert!(p.get("supplier").is_none());
            }
        }
    }
    #[test]
    fn ages() {
        let r = quote(&card(), "comfort", [2, 1, 1], 1, 50).unwrap();
        assert_eq!(r["internal"]["supplier"], 209000);
        assert_eq!(r["client"]["total"], 266000);
    }
    #[test]
    fn invalid() {
        let mut c = card();
        for v in [json!(-1), json!(0.1), json!(i64::MAX), Value::Null] {
            c["lines"][0]["cents"] = v;
            assert!(quote(&c, "standard", [1, 0, 0], 1, 2).is_err())
        }
        let mut c = card();
        c["lines"][1]["code"] = json!("flight_roundtrip");
        assert!(quote(&c, "standard", [1, 0, 0], 1, 2).is_err());
        assert!(quote(&card(), "standard", [6, 0, 0], 1, 10).is_err());
    }
}
