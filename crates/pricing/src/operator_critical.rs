//! Server-side pricing policies for the existing Business manual editor.
//! Manual prices are operator-entered estimates, not availability or payment evidence.
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

type Check<T> = Result<T, &'static str>;
const MAX_LINE: f64 = 250_000.0;
fn amount(value: &Value, max: f64) -> Check<f64> {
    value.as_f64().filter(|n| n.is_finite() && *n >= 0.0 && *n <= max)
        .ok_or("INVALID_AMOUNT")
}
fn cents(n: f64) -> i64 { (n * 100.0).round() as i64 }
fn usd(n: i64) -> f64 { n as f64 / 100.0 }
fn count(v: &Value, low: i64, high: i64) -> Check<i64> {
    v.as_i64().filter(|n| (low..=high).contains(n)).ok_or("INVALID_TRAVELERS")
}

/// The original manual editor rounds each group cost before commission.
/// All inclusion flags and prices are explicit so omitted costs cannot become zero.
pub fn manual(input: &Value) -> Check<Value> { manual_with_flight(input,None) }
fn manual_with_flight(input:&Value,group_flight:Option<f64>)->Check<Value>{
    let travelers = count(&input["travelers"], 1, 6)?;
    let medina = input["includeMedina"].as_bool().ok_or("INVALID_SELECTION")?;
    let ziyarat = input["includeZiyarat"].as_bool().ok_or("INVALID_SELECTION")?;
    let cost = &input["cost"];
    let fields = ["flightPerTraveler", "makkah", "madinah", "transfer", "ziyarat", "visa", "guide", "other", "commission", "discount"];
    if cost.as_object().is_none_or(|v| v.len() != fields.len() || fields.iter().any(|k| !v.contains_key(*k))) {
        return Err("INVALID_COMPONENTS");
    }
    let per_traveler = amount(&cost["flightPerTraveler"], MAX_LINE)?;
    let flight = group_flight.unwrap_or(per_traveler * travelers as f64);
    let makkah = amount(&cost["makkah"], MAX_LINE)?;
    let madinah = amount(&cost["madinah"], MAX_LINE)?;
    let transfer = amount(&cost["transfer"], MAX_LINE)?;
    let visits = amount(&cost["ziyarat"], MAX_LINE)?;
    let visa = amount(&cost["visa"], MAX_LINE)?;
    let guide = amount(&cost["guide"], MAX_LINE)?;
    let other = amount(&cost["other"], MAX_LINE)?;
    let rate = amount(&cost["commission"], 100.0)?;
    let discount = cents(amount(&cost["discount"], MAX_LINE)?);
    if flight <= 0.0 || flight > MAX_LINE || makkah <= 0.0
        || (medina && madinah <= 0.0) || (!medina && madinah != 0.0)
        || (!ziyarat && visits != 0.0) {
        return Err("INVALID_COMPONENTS");
    }
    let lines = [flight, makkah, madinah, transfer, visits, visa, guide, other];
    let subtotal = lines.iter().map(|x| cents(*x)).sum::<i64>();
    let commission = (subtotal as f64 * rate / 100.0).round() as i64;
    let total = subtotal + commission - discount;
    if !(1..=25_000_000).contains(&total) { return Err("INVALID_TOTAL"); }
    let per = (total as f64 / travelers as f64).round() as i64;
    Ok(json!({
        "currency":"USD","pricingVersion":"manual-business-v1","kind":"operator_estimate",
        "travelers":travelers,"supplierCostUsd":usd(subtotal),"commissionUsd":usd(commission),
        "discountUsd":usd(discount),"totalUsd":usd(total),"perPilgrimUsd":usd(per),
        "components":{"flight":usd(cents(flight)), "makkah":usd(cents(makkah)),
            "madinah":usd(cents(madinah)), "transfer":usd(cents(transfer)),
            "ziyarat":usd(cents(visits)), "visa":usd(cents(visa)), "guide":usd(cents(guide)),
            "other":usd(cents(other)), "commission":rate, "discount":usd(discount)},
        "bookingAllowed":false
    }))
}

/// Compatibility guard for a future legacy staff booking/offer mutation handler.
/// The caller must authorize the write and execute this check inside that handler.
/// A successful result is a canonical *estimate*, never a payment/booking proof.
pub fn check_manual_mutation(payload:&Value)->Check<Value>{
    let booking=&payload["booking"];
    let input=&booking["input"];
    let tr=&input["travelers"];
    let party=count(&tr["adults"],1,6)?+count(&tr["children"],0,5)?+count(&tr["infants"],0,5)?;
    if party>6 {return Err("INVALID_TRAVELERS");}
    let medina=input["includeMadinah"].as_bool().ok_or("INVALID_SELECTION")?;
    let custom=&booking["customization"];
    let makkah_visits=custom["ziyaratMakkah"].as_bool().ok_or("INVALID_SELECTION")?;
    let madinah_visits=custom["ziyaratMadinah"].as_bool().ok_or("INVALID_SELECTION")?;
    let visits=makkah_visits||madinah_visits;
    if !medina && custom["ziyaratMadinah"]==true {return Err("INVALID_SELECTION");}
    let mut costs=payload["cost"].clone();
    let flight=amount(&costs["flight"],MAX_LINE)?;
    let map=costs.as_object_mut().ok_or("INVALID_COMPONENTS")?;
    map.remove("flight");map.insert("flightPerTraveler".into(),json!(flight/party as f64));
    let quote=manual_with_flight(&json!({"travelers":party,"includeMedina":medina,"includeZiyarat":visits,"cost":costs}),Some(flight))?;
    let provided_total=amount(&booking["totalUsd"],MAX_LINE)?;
    let provided_per=amount(&booking["perPilgrimUsd"],MAX_LINE)?;
    if cents(provided_total)!=cents(quote["totalUsd"].as_f64().ok_or("INVALID_TOTAL")?) ||
        cents(provided_per)!=cents(quote["perPilgrimUsd"].as_f64().ok_or("INVALID_TOTAL")?) {
        return Err("CLIENT_PRICE_MISMATCH");
    }
    let mut normalized=booking.clone();
    normalized["totalUsd"]=quote["totalUsd"].clone();
    normalized["perPilgrimUsd"]=quote["perPilgrimUsd"].clone();
    Ok(json!({"booking":normalized,"pricing":quote}))
}

/// Never trust the rate or party in the edit request. The snapshot passed by the
/// HTTP caller must be read from the active booking's server storage.
pub fn booking_edit(snapshot: &Value, request: &Value) -> Check<Value> {
    if snapshot["currency"] != "USD" { return Err("UNSUPPORTED_CURRENCY"); }
    let tr = &snapshot["context"]["travelers"];
    let people = count(&tr["adults"], 1, 1000)? + count(&tr["children"], 0, 1000)? + count(&tr["infants"], 0, 1000)?;
    if people > 1000 { return Err("INVALID_TRAVELERS"); }
    let markup = amount(&snapshot["totals"]["markupRate"], 1.0)?;
    let fee = amount(&snapshot["totals"]["paymentFeeRate"], 0.49)?;
    let original = snapshot["components"].as_array().filter(|v| !v.is_empty() && v.len() <= 128).ok_or("INVALID_SNAPSHOT")?;
    let updated = request["components"].as_array().filter(|v| v.len() == original.len()).ok_or("INVALID_COMPONENTS")?;
    let mut values = BTreeMap::new();
    for line in updated {
        let code = line["code"].as_str().filter(|s| !s.is_empty() && s.len() <= 128).ok_or("INVALID_COMPONENT")?;
        let price = amount(&line["supplierCostUsd"], 1_000_000.0)?;
        if values.insert(code, price).is_some() { return Err("DUPLICATE_COMPONENT"); }
    }
    let mut seen = BTreeSet::new();
    let mut components = Vec::new();
    let mut supplier = 0.0_f64;
    for line in original {
        let code = line["code"].as_str().ok_or("INVALID_SNAPSHOT")?;
        if !seen.insert(code) { return Err("INVALID_SNAPSHOT"); }
        let label = line["label"].as_str().ok_or("INVALID_SNAPSHOT")?;
        let value = *values.get(code).ok_or("INVALID_COMPONENT")?;
        supplier += value;
        components.push(json!({"code":code,"label":label,"supplierCostUsd":value}));
    }
    // Match BookingPricingEditorSheet's operation order; do not round the
    // markup or fee before the public $5-per-pilgrim rounding step.
    let margin = supplier * markup;
    let subtotal = supplier + margin;
    let selling = subtotal / (1.0 - fee);
    let payment_fee = selling-subtotal;
    let per = ((selling / people as f64 / 5.0).round() as i64 * 500).max(500);
    let total = per * people;
    let money = |n:f64|usd(cents(n));
    Ok(json!({"currency":"USD","components":components,"markupRate":markup,"paymentFeeRate":fee,
        "travelerCount":people,"totals":{"supplierCostUsd":money(supplier),"markupRate":markup,
        "markupAmountUsd":money(margin),"subtotalAfterMarkupUsd":money(subtotal),"paymentFeeRate":fee,
        "paymentFeeAmountUsd":money(payment_fee),"calculatedSellingPriceUsd":money(selling),
        "publicPricePerPilgrimUsd":usd(per),"publicTotalUsd":usd(total),
        "roundingDifferenceUsd":money(usd(total)-selling),"estimatedProfitUsd":money(usd(total)-supplier-payment_fee)},
        "kind":"preview","bookingAllowed":false}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Value {
        json!({"travelers":2,"includeMedina":true,"includeZiyarat":true,
          "cost":{"flightPerTraveler":750,"makkah":160,"madinah":100,"transfer":100,"ziyarat":30,
            "visa":250,"guide":150,"other":25,"commission":10,"discount":20}})
    }
    #[test] fn manual_parity() {
        let q = manual(&sample()).unwrap();
        assert_eq!(q["supplierCostUsd"], 2315.0);
        assert_eq!(q["commissionUsd"], 231.5);
        assert_eq!(q["totalUsd"], 2526.5);
        assert_eq!(q["perPilgrimUsd"], 1263.25);
        assert_eq!(q["bookingAllowed"], false);
    }
    #[test] fn rejects_invalid_manual() {
        for (field,val) in [("makkah",json!(0)),("transfer",json!(-1)),("commission",json!(101)),("discount",json!(250000)),("flightPerTraveler",json!(250000))] {
            let mut q = sample(); q["cost"][field]=val; assert!(manual(&q).is_err(), "{field}");
        }
        let mut q=sample(); q["includeMedina"]=json!(false); assert!(manual(&q).is_err());
        let mut q=sample(); q["travelers"]=json!(0); assert!(manual(&q).is_err());
    }
    #[test] fn legacy_mutation_rejects_client_totals() {
        let q=manual(&sample()).unwrap();
        let mut payload=json!({"booking":{"input":{"includeMadinah":true,"travelers":{"adults":2,"children":0,"infants":0}},
            "customization":{"ziyaratMakkah":true,"ziyaratMadinah":false},
            "totalUsd":q["totalUsd"],"perPilgrimUsd":q["perPilgrimUsd"]},"cost":q["components"]});
        assert!(check_manual_mutation(&payload).is_ok());
        payload["booking"]["totalUsd"]=json!(1);
        assert_eq!(check_manual_mutation(&payload),Err("CLIENT_PRICE_MISMATCH"));
    }
    #[test] fn rates_and_labels_are_server_owned() {
        let snapshot=json!({"currency":"USD","context":{"travelers":{"adults":2,"children":0,"infants":0}},
        "totals":{"markupRate":0.25,"paymentFeeRate":0.02},"components":[{"code":"flight","label":"Trusted","supplierCostUsd":100}]});
        let request=json!({"markupRate":0,"paymentFeeRate":0,"components":[{"code":"flight","label":"Client","supplierCostUsd":1000}]});
        let q=booking_edit(&snapshot,&request).unwrap();
        assert_eq!(q["markupRate"],0.25); assert_eq!(q["paymentFeeRate"],0.02);
        assert_eq!(q["components"][0]["label"],"Trusted");
        assert_eq!(q["totals"]["publicTotalUsd"],1280.0);
        assert_eq!(q["bookingAllowed"],false);
        assert!(booking_edit(&snapshot,&json!({"components":[{"code":"fake","supplierCostUsd":1}]})).is_err());
    }
}
