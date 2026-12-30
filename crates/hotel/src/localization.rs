//! Import-specific conversion of accepted supplier amounts and Uzbek text.
use serde_json::Value;
pub fn nightly(price: &Value, provider: &str) -> Option<f64> {
    let currency = price["currency"]
        .as_str()
        .or_else(|| price["currencyOriginal"].as_str())?
        .to_ascii_uppercase();
    if provider.to_ascii_lowercase().contains("booking") && currency != "USD" {
        return None;
    }
    let usd = match currency.as_str() {
        "USD" => 1.,
        "SAR" => 3.75,
        "AED" => 3.6725,
        _ => return None,
    };
    let nights = price["nights"].as_u64().unwrap_or(1).max(1);
    let basis = price["priceBasis"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let amount = if let Some(a) = price["amount"].as_f64() {
        a / usd
            / if matches!(basis.as_str(), "stay_total" | "totalstay" | "total_stay") {
                nights as f64
            } else {
                1.
            }
    } else {
        price["nightlyUSD"].as_f64()?
    };
    (15.0..=5000.0)
        .contains(&amount)
        .then(|| (amount * 100.).round() / 100.)
}
pub fn cyrillic(text: &str) -> String {
    let mut result = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if !c.is_ascii_alphabetic() {
            result.push(c);
            continue;
        }
        let key = c.to_ascii_lowercase();
        let next = chars
            .peek()
            .copied()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if key == 'y'
            && next == 'o'
            && matches!(
                chars.clone().nth(1),
                Some('‘' | '’' | 'ʻ' | 'ʼ' | '\'' | '`')
            )
        {
            result.push(if c.is_ascii_uppercase() { 'Й' } else { 'й' });
            continue;
        }
        let pair = match (key, next) {
            ('g', '‘' | '’' | 'ʻ' | 'ʼ' | '\'' | '`') => Some('ғ'),
            ('o', '‘' | '’' | 'ʻ' | 'ʼ' | '\'' | '`') => Some('ў'),
            ('s', 'h') => Some('ш'),
            ('c', 'h') => Some('ч'),
            ('y', 'o') => Some('ё'),
            ('y', 'u') => Some('ю'),
            ('y', 'a') => Some('я'),
            ('t', 's') => Some('ц'),
            _ => None,
        };
        let value = if let Some(letter) = pair {
            chars.next();
            letter
        } else {
            "абсдефгҳижклмнопқрстуввхйз"
                .chars()
                .nth(key as usize - 'a' as usize)
                .unwrap_or(c)
        };
        if c.is_ascii_uppercase() {
            result.extend(value.to_uppercase())
        } else {
            result.push(value)
        }
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn hotel_terms() {
        assert_eq!(
            cyrillic("O‘zbekcha, shahar, yo‘l, xonalar 12"),
            "Ўзбекча, шаҳар, йўл, хоналар 12"
        );
    }
    #[test]
    fn price() {
        let p = json!({"currency":"SAR","amount":750,"priceBasis":"stay_total","nights":2});
        assert_eq!(nightly(&p, "expedia"), Some(100.));
        assert_eq!(nightly(&p, "booking.com"), None);
        assert_eq!(
            nightly(&json!({"currency":"USD","amount":2}), "expedia"),
            None
        );
    }
}
