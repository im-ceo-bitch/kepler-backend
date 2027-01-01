//! One revision covers event amounts, original denominations and reconciliation.
//! Projection checks precede the same guarded SQL write used by legacy clients.
//! Every change of custody increments kb_fin_clock in that transaction.
use super::*;
use std::collections::BTreeMap;

pub(super) const POCKETS: &str = include_str!("pockets.sql");
pub(super) const CHECKS: &str = include_str!("checks.sql");
const LIMIT: i64 = 9_007_199_254_740_991;
const FX: [&str; 3] = ["SAR", "UZS", "EUR"];

pub(super) fn journal(base: &str, order: &str) -> String {
    format!(
        "SELECT j.*,b.currency,b.native_minor nativeMinor,b.rate_micros rateMicros,
       iif(a.role='owner' OR j.actor=a.uid,b.bank_ref,NULL) bankReference,b.split_id splitID,r.differences discrepancies
       FROM ({base}) j JOIN kb_fin_permitted a ON a.org=?3 AND a.hash=?1 AND a.device=?2
       LEFT JOIN kb_cash_book b ON b.org=a.org AND b.id=iif(j.kind='accept',j.reference,j.id)
       LEFT JOIN kb_cash_audit r ON r.org=a.org AND r.id=j.id AND (r.actor=a.uid OR a.role='owner')
       ORDER BY {order}"
    )
}
pub(super) fn groups() -> String {
    format!(
        "SELECT g.*,EXISTS(SELECT 1 FROM kb_departure_ops p WHERE p.org=?3
       AND p.departure=g.id AND json_extract(p.payload,'$.mode')='manual') manual,
       EXISTS(SELECT 1 FROM kb_departure_ops p WHERE p.org=?3
       AND p.departure=g.id AND json_extract(p.payload,'$.mode')='hybrid') hybrid,
       EXISTS(SELECT 1 FROM kb_departure_ops p WHERE p.org=?3
       AND p.departure=g.id AND json_extract(p.payload,'$.mode')='iumrah') iumrah
       FROM ({GROUPS}) g ORDER BY g.startDay DESC,g.id"
    )
}
fn ratio(n: i64, m: i64, d: i64) -> Option<i64> {
    if d <= 0 || n <= 0 || m <= 0 {
        return None;
    }
    let x = (i128::from(n) * i128::from(m) + i128::from(d / 2)) / i128::from(d);
    i64::try_from(x).ok().filter(|v| *v > 0)
}

#[derive(Debug)]
struct Tender {
    currency: String,
    native: i64,
    rate: Option<i64>,
    bank: String,
    split: i64,
    counts: Option<BTreeMap<String, i64>>,
    bank_check: bool,
}
impl Tender {
    fn parse(mut v: Value) -> Option<(Command, Self)> {
        let map = v.as_object_mut()?;
        let bank_check = map.get("kind")? == "bankCheck";
        if bank_check {
            map.insert("kind".into(), json!("count"));
        }
        let code = map.remove("currency");
        let foreign = map.remove("nativeMinor");
        let price = map.remove("rateMicros");
        let bank = map.remove("bankReference");
        let part = map.remove("bankPartMinor");
        let count = map.remove("counts");
        let cmd = Command::parse(&v)?;
        let a = &cmd.args;
        let kind = a[2].as_str();
        let amount = a[3].parse::<i64>().ok()?;
        let split = match part {
            Some(n) if kind == "collect" && a[6].is_empty() && !a[9].is_empty() => n
                .as_i64()
                .filter(|n| (1..=500_000_000 - amount).contains(n))?,
            None => 0,
            _ => return None,
        };
        let bank = if split > 0 || matches!(kind, "bankReceipt" | "deposit") {
            let r = bank?.as_str()?.to_owned();
            if !(3..=80).contains(&r.len())
                || r.to_ascii_lowercase().starts_with("iu9.") || r.to_ascii_lowercase().starts_with("iu8.")
                || !r
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._/".contains(&b))
            {
                return None;
            }
            r
        } else if bank.is_some() {
            return None;
        } else {
            String::new()
        };
        let counts = match count {
            Some(value) if kind == "count" => {
                let c: BTreeMap<String, i64> = serde_json::from_value(value).ok()?;
                if !c.contains_key("USD")
                    || c.iter().any(|(k, n)| {
                        (k != "USD" && !FX.contains(&k.as_str())) || !(0..=LIMIT).contains(n)
                    })
                {
                    return None;
                }
                Some(c)
            }
            None if !bank_check => None,
            _ => return None,
        };
        if bank_check && a[9].is_empty() {
            return None;
        }
        let (currency, native, rate) = if let Some(code) = code {
            let name = code.as_str()?;
            if !FX.contains(&name) {
                return None;
            }
            let n = foreign?.as_i64().filter(|x| (1..=LIMIT).contains(x))?;
            let rate = match kind {
                "collect" | "bankReceipt" | "opening" => {
                    let r = price?
                        .as_i64()
                        .filter(|x| (1..=1_000_000_000_000).contains(x))?;
                    if ratio(n, 1_000_000, r)? != amount {
                        return None;
                    }
                    Some(r)
                }
                "expense" | "settle" | "handover" | "recoverCash" | "refund" | "deposit"
                    if price.is_none() =>
                {
                    None
                }
                _ => return None,
            };
            (name.to_owned(), n, rate)
        } else if foreign.is_some() || price.is_some() {
            return None;
        } else {
            ("USD".into(), amount, None)
        };
        Some((
            cmd,
            Self {
                currency,
                native,
                rate,
                bank,
                split,
                counts,
                bank_check,
            },
        ))
    }
    fn fingerprint(&self, c: &Command) -> String {
        let canonical = if self.currency == "USD" && self.bank.is_empty() && self.counts.is_none() {
            json!(c.args)
        } else {
            json!([
                c.args,
                self.currency,
                self.native,
                self.rate,
                self.bank,
                self.split,
                self.counts,
                self.bank_check
            ])
        };
        kepler_identity::sha256_hex(&canonical.to_string())
    }

    fn can_spend(&self, rows: &[Value], account: &str, amount: i64) -> Option<()> {
        let p = rows
            .iter()
            .find(|p| p["account"] == account && p["currency"] == self.currency)?;
        let units = p["amountMinor"]
            .as_i64()?
            .checked_sub(p["pendingMinor"].as_i64()?)?;
        let book = p["bookMinor"]
            .as_i64()?
            .checked_sub(p["pendingBookMinor"].as_i64()?)?;
        (self.native <= units
            && ratio(self.native, book, units)? == amount
            && (self.native == units) == (book == amount))
            .then_some(())
    }
    fn reconcile(
        &self,
        rows: &[Value],
        account: &str,
        amount: i64,
        note: &str,
    ) -> Option<[String; 3]> {
        let mut actual = self
            .counts
            .clone()
            .unwrap_or_else(|| BTreeMap::from([("USD".into(), amount)]));
        let counts = json!(actual).to_string();
        let mut differences = Vec::new();
        let (mut expected, mut book) = (0_i64, 0_i64);
        for p in rows.iter().filter(|p| p["account"] == account) {
            let code = p["currency"].as_str()?;
            let units = p["amountMinor"].as_i64()?;
            let n = if units == 0 {
                actual.remove(code).unwrap_or(0)
            } else {
                actual.remove(code)?
            };
            expected = expected.checked_add(p["bookMinor"].as_i64()?)?;
            book = book.checked_add(if code == "USD" {
                n
            } else {
                p["bookMinor"].as_i64()?
            })?;
            if n != units {
                differences.push(json!({"currency":code,"expectedMinor":units,"actualMinor":n}));
            }
        }
        if !actual.is_empty() || amount != book || (!differences.is_empty() && note.is_empty()) {
            return None;
        }
        Some([counts, json!(differences).to_string(), expected.to_string()])
    }
}

// The first event can only exist when the whole tender fits the open receivable.
// The second leg requires the first event and has the same immutable fingerprint.
// The FK between both book records also prevents a partial commit.
const SECOND: &str =
    "INSERT INTO kb_fin_event(org,id,actor,kind,amount,sale,group_id,target,note,fingerprint)
 SELECT org,?4,actor,'bankReceipt',CAST(?5 AS INTEGER),sale,group_id,'bank',note,fingerprint
 FROM kb_fin_event WHERE org=?1 AND id=?2 AND fingerprint=?3 AND kind='collect'
 AND NOT EXISTS(SELECT 1 FROM kb_fin_event WHERE org=?1 AND id=?4)";
const BOOK:&str="INSERT INTO kb_cash_book(org,id,currency,native_minor,rate_micros,bank_ref,split_id,peer)
 SELECT org,id,?4,CAST(?5 AS INTEGER),CAST(NULLIF(?6,'') AS INTEGER),NULLIF(?7,''),NULLIF(?8,''),NULLIF(?9,'')
 FROM kb_fin_event WHERE org=?1 AND id=?2 AND fingerprint=?3
 AND NOT EXISTS(SELECT 1 FROM kb_cash_book WHERE org=?1 AND id=?2)";
const COUNT:&str="INSERT INTO kb_cash_audit(org,id,actor,account,at_seq,expected,actual,note,fingerprint,counts,differences)
 SELECT org,id,actor,actor,seq,expected,amount,note,fingerprint,?4,?5
 FROM kb_fin_event WHERE org=?1 AND id=?2 AND fingerprint=?3 AND kind='count'
 AND NOT EXISTS(SELECT 1 FROM kb_cash_audit WHERE org=?1 AND id=?2)";
const BANK:&str="INSERT INTO kb_cash_audit(org,id,actor,account,at_seq,expected,actual,note,fingerprint,counts,differences)
 SELECT org,?5,uid,'bank',coalesce((SELECT max(seq) FROM kb_fin_event WHERE org=?3),0),
 CAST(?6 AS INTEGER),CAST(?7 AS INTEGER),?8,?9,?10,?11 FROM kb_fin_permitted
 WHERE hash=?1 AND device=?2 AND org=?3 AND role='owner' AND revision=CAST(?4 AS INTEGER)
 AND NOT EXISTS(SELECT 1 FROM kb_cash_audit WHERE org=?3 AND id=?5)
 AND NOT EXISTS(SELECT 1 FROM kb_fin_event WHERE org=?3 AND id=?5)";
const GUARD: &str = "SELECT
 EXISTS(SELECT 1 FROM kb_cash_book WHERE org=?3 AND bank_ref=?4) used,
 EXISTS(SELECT 1 FROM kb_collection_balance WHERE org=?3 AND id=?5 AND total-paid>=CAST(?6 AS INTEGER)) fits,
 EXISTS(SELECT 1 FROM kb_cash_audit WHERE org=?3 AND id IN (?7,?8)) auditID,
 EXISTS(SELECT 1 FROM kb_fin_event WHERE org=?3 AND id IN (?7,?8)) eventID,
 coalesce(b.currency,'USD') transferCurrency,coalesce(b.native_minor,p.amount,0) transferUnits
 FROM kb_fin_permitted a LEFT JOIN kb_fin_pending p ON p.org=a.org AND p.id=?9 AND p.target=a.uid AND p.kind='handover'
 LEFT JOIN kb_cash_book b ON b.org=p.org AND b.id=p.id
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3";

fn conflict() -> Result<Response> {
    fail(409, "FINANCE_CHANGED_OR_DENIED")
}
fn answer(receipt: &Value, fp: &str, org: &str, id: &str) -> Result<Response> {
    if receipt["fingerprint"] != fp {
        return fail(409, "FINANCE_ID_REUSED");
    }
    output(json!({"ok":true,"org":org,"id":id,"seq":receipt["seq"]}))
}
pub(super) async fn post(db: &D1Database, keys: &[&str; 3], v: Value) -> Result<Response> {
    let Some((cmd, x)) = Tender::parse(v) else {
        return fail(422, "INVALID_FINANCE_COMMAND");
    };
    let [h, d, org] = *keys;
    let a = &cmd.args;
    let (id, kind) = (a[1].as_str(), a[2].as_str());
    let fp = x.fingerprint(&cmd);
    let peer = if x.split > 0 {
        let b = kepler_identity::sha256_hex(&format!("cash-pair/{org}/{id}/{fp}"));
        format!(
            "{}-{}-4{}-8{}-{}",
            &b[..8],
            &b[8..12],
            &b[13..16],
            &b[17..20],
            &b[20..32]
        )
    } else {
        String::new()
    };
    let receipt = format!(
        "{RECEIPT} UNION ALL SELECT r.id,r.ordinal seq,r.fingerprint
     FROM kb_fin_permitted a JOIN kb_cash_audit r ON r.org=a.org AND r.actor=a.uid
     WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND r.id=?4 AND r.account='bank'"
    );
    let args = [h, d, org, id];
    let Ok(amount) = a[3].parse::<i64>() else {
        return fail(422, "INVALID_FINANCE_COMMAND");
    };
    let state = db
        .batch(vec![
            query(db, ACCESS, keys)?,
            query(db, &receipt, &args)?,
            query(db, POCKETS, keys)?,
            query(
                db,
                GUARD,
                &[
                    h,
                    d,
                    org,
                    &x.bank,
                    &a[4],
                    &(amount + x.split).to_string(),
                    id,
                    &peer,
                    &a[6],
                ],
            )?,
        ])
        .await?;
    let Some(actor) = state[0].results::<Value>()?.into_iter().next() else {
        return fail(403, "ACCESS_DENIED");
    };
    if let Some(hit) = state[1].results::<Value>()?.into_iter().next() {
        return answer(&hit, &fp, org, id);
    }
    let Some(g) = state[3].results::<Value>()?.into_iter().next() else {
        return conflict();
    };
    let owner = actor["role"] == "owner";
    if actor["revision"].to_string() != a[0]
        || g["used"] != 0
        || g["auditID"] != 0
        || g["eventID"] != 0
        || (x.split > 0 && (!owner || g["fits"] != 1))
        || (x.bank_check && !owner)
    {
        return conflict();
    }
    let Some(uid) = actor["uid"].as_str() else {
        return conflict();
    };
    let pockets = state[2].results::<Value>()?;
    let source = if a[8].is_empty() { uid } else { &a[8] };
    if matches!(
        kind,
        "expense" | "refund" | "settle" | "handover" | "deposit" | "recoverCash"
    ) && x.can_spend(&pockets, source, amount).is_none()
    {
        return conflict();
    }
    // A valid individual entry can still overflow the exact-integer range of
    // a D1/JS aggregate. Verify the receiving pocket at the same revision.
    let fits = |account: &str, code: &str, units: i64| {
        pockets
            .iter()
            .filter(|p| p["account"] == account && p["currency"] == code)
            .all(|p| {
                p["amountMinor"]
                    .as_i64()
                    .is_some_and(|n| n <= LIMIT - units)
            })
    };
    let valid = match kind {
        "collect" | "recoverCash" => {
            fits(uid, &x.currency, x.native) && fits("bank", "USD", x.split)
        }
        "opening" => fits(&a[7], &x.currency, x.native),
        "bankReceipt" | "deposit" => fits("bank", &x.currency, x.native),
        "accept" => g["transferCurrency"]
            .as_str()
            .zip(g["transferUnits"].as_i64())
            .is_some_and(|(code, n)| n > 0 && fits(uid, code, n)),
        _ => true,
    };
    if !valid {
        return conflict();
    }
    let mut writes = Vec::new();
    if !x.bank_check {
        let mut params = keys.to_vec();
        params.extend(a.iter().map(String::as_str));
        params.push(&fp);
        writes.push(query(db, POST, &params)?);
    }
    if kind == "count" {
        let account = if x.bank_check { "bank" } else { uid };
        let Some([counts, diffs, expected]) = x.reconcile(&pockets, account, amount, &a[9]) else {
            return conflict();
        };
        writes.push(if x.bank_check {
            query(
                db,
                BANK,
                &[
                    h, d, org, &a[0], id, &expected, &a[3], &a[9], &fp, &counts, &diffs,
                ],
            )?
        } else {
            query(db, COUNT, &[org, id, &fp, &counts, &diffs])?
        });
    }
    let split = x.split.to_string();
    if x.split > 0 {
        writes.push(query(db, SECOND, &[org, id, &fp, &peer, &split])?);
    }
    if x.currency != "USD" || !x.bank.is_empty() {
        let (bank, link) = if x.split > 0 {
            ("", id)
        } else {
            (x.bank.as_str(), "")
        };
        writes.push(query(
            db,
            BOOK,
            &[
                org,
                id,
                &fp,
                &x.currency,
                &x.native.to_string(),
                &x.rate.map(|n| n.to_string()).unwrap_or_default(),
                bank,
                link,
                &peer,
            ],
        )?);
        if x.split > 0 {
            writes.push(query(
                db,
                BOOK,
                &[org, &peer, &fp, "USD", &split, "", &x.bank, id, id],
            )?);
        }
    }
    writes.push(query(db, &receipt, &args)?);
    writes.push(query(db, ACCESS, keys)?);
    let results = db.batch(writes).await?;
    let n = results.len();
    if n < 3 {
        return fail(503, "FINANCE_UNAVAILABLE");
    }
    if results[n - 1].results::<Value>()?.is_empty() {
        return fail(403, "ACCESS_DENIED");
    }
    let Some(hit) = results[n - 2].results::<Value>()?.into_iter().next() else {
        return conflict();
    };
    answer(&hit, &fp, org, id)
}
