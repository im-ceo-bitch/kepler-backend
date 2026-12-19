//! Local, closed-by-default provider broker. No provider credential is sent to clients.
use crate::business_http::{fail, query};
use kepler_identity::{bridge_verified, random_token, sha256_hex};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use worker::{D1Database, D1PreparedStatement, Env, Error, Request, Response, Result};
pub const ROOT: &str = "/internal/kepler/v1/";
fn t<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn n(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(0)
}
fn safe(v: &str) -> bool {
    (1..=128).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}
fn err() -> Error {
    Error::RustError("gateway unavailable".into())
}
fn random() -> Result<String> {
    random_token().ok_or_else(err)
}
fn uuid() -> Result<String> {
    let mut h = kepler_identity::random_hex_32().ok_or_else(err)?;
    h.replace_range(12..13, "4");
    h.replace_range(16..17, "a");
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    ))
}
pub fn enabled(env: &Env) -> bool {
    crate::business_http::enabled(env)
        && env
            .var("KEPLER_GATEWAY")
            .is_ok_and(|v| v.to_string() == "sandbox-v1")
}
fn service(code: &str) -> Option<&'static str> {
    Some(match code {
        "flight_outbound" | "flight_roundtrip" => "flights",
        "makkah_hotel" | "madinah_hotel" => "hotels",
        "visa" => "visa",
        "transfers" => "transfer",
        "accompaniment" | "ziyarat_makkah" | "ziyarat_madinah" => "guide",
        "esim" => "esim",
        "train" => "train",
        "insurance" => "insurance",
        "meals" => "meals",
        "care" => "care",
        _ => return None,
    })
}
fn allowed(kind: &str, p: &str) -> bool {
    matches!(
        (kind, p),
        ("flights", "flight_fixture" | "flight_alt")
            | ("hotels", "nuitee_fixture")
            | ("visa", "visa_fixture")
            | ("transfer", "transfer_fixture")
            | ("guide", "guide_fixture")
            | ("esim", "esim_fixture")
            | ("train", "train_fixture")
            | ("insurance", "insurance_fixture")
            | ("meals", "meals_fixture")
            | ("care", "care_fixture")
            | ("payments", "payments_fixture")
    )
}
const PIN:&str="INSERT INTO kb_gateway SELECT ?1,?2,?3,?4,'sandbox',?5,?6,'USD',?7 FROM kb_ops WHERE org=?1 AND json_extract(data,'$.last')=?2";
const ENQUEUE:&str="INSERT INTO kb_job(id,org,booking,service,provider,command) SELECT ?1,?2,?3,?4,?5,?6 FROM kb_gateway WHERE org=?2 AND booking=?3 AND travel_id=?7";
pub fn jobs(
    env: &Env,
    db: &D1Database,
    org: &str,
    booking: &str,
    b: &Value,
    costs: &Value,
) -> Result<Vec<D1PreparedStatement>> {
    let cfg: Value =
        serde_json::from_str(&env.var("KEPLER_SANDBOX_ROUTES")?.to_string()).map_err(|_| err())?;
    let tenant = t(&cfg["tenants"], org);
    if !safe(tenant) {
        return Err(err());
    }
    let travel = uuid()?;
    let snap = &b["snapshot"];
    let price = &snap["price"];
    let mut kinds = BTreeSet::from(["payments"]);
    let lines = price["components"].as_array().ok_or_else(err)?;
    for l in lines {
        kinds.insert(service(t(l, "code")).ok_or_else(err)?);
    }
    let mut batch = vec![query(
        db,
        PIN,
        &[
            org,
            booking,
            tenant,
            &travel,
            t(snap, "terms"),
            &n(price, "total").to_string(),
            &n(b, "until").to_string(),
        ],
    )?];
    for k in kinds {
        let p = t(&cfg["providers"], k);
        if !allowed(k, p) {
            return Err(err());
        }
        let id = random()?;
        let mut command = json!({"environment":"sandbox","provider":p,"service":k,"job":id,"idempotency":id,"tenant":tenant,"booking_id":travel,"terms":snap["terms"],"travelers":price["travelers"],"until":b["until"]});
        if k == "payments" {
            command["operation"] = json!("travel_admission");
            command["minor"] = json!(n(price, "total").to_string());
            command["currency"] = json!("USD");
            command["priceReference"] = snap["offer"].clone();
            let mut budget = costs["components"]
                .as_array()
                .ok_or_else(err)?
                .iter()
                .map(|l| json!({"code":l["code"],"minor":n(l,"cost").to_string()}))
                .collect::<Vec<_>>();
            for code in ["support9", "payment2"] {
                let value = n(price, code)
                    + if code == "support9" {
                        n(price, "rounding")
                    } else {
                        0
                    };
                budget.push(json!({"code":code,"minor":value.to_string()}))
            }
            budget.push(json!({"code":"margin","minor":n(costs,"componentMargin").to_string()}));
            command["budget"] = json!(budget);
            command["contract"] = contract(b, &command, &cfg["accounts"][org])?;
            command["method"] = json!("POST");
            command["path"] = json!("/v1/travel/contracts");
        } else {
            command["operation"] = json!("check_inventory");
            command["start"] = snap["start"].clone();
            command["end"] = snap["end"].clone();
            command["rooms"] = price["rooms"].clone();
            command["items"] = json!(lines
                .iter()
                .filter(|l| service(t(l, "code")) == Some(k))
                .map(|l| t(l, "code"))
                .collect::<Vec<_>>());
        }
        batch.push(query(
            db,
            ENQUEUE,
            &[&id, org, booking, k, p, &command.to_string(), &travel],
        )?);
    }
    Ok(batch)
}
const CLAIM:&str="UPDATE kb_job SET state='leased',lease=?2,lease_until=unixepoch()+60,attempt=attempt+1 WHERE id=(
 SELECT id FROM kb_active_jobs j WHERE provider=?1 AND attempt<4 AND due<=unixepoch() AND (state='ready' OR (service!='payments' AND state='leased' AND lease_until<=unixepoch()))
 AND (service!='payments' OR EXISTS(SELECT 1 FROM kb_payable p WHERE p.org=j.org AND p.booking=j.booking))
 ORDER BY until_s,id LIMIT 1) RETURNING command,attempt,lease,lease_until";
const EVENT:&str="INSERT INTO kb_event(provider,id,job,digest,received) SELECT ?1,?2,id,?3,unixepoch() FROM kb_active_jobs WHERE provider=?1 AND id=?4 AND state='leased' AND lease=?5 AND lease_until>unixepoch() ON CONFLICT DO NOTHING";
const FINISH:&str="UPDATE kb_job SET state=CASE WHEN ?1='retry' THEN CASE WHEN attempt>=4 THEN 'failed' ELSE 'ready' END ELSE ?1 END,ref=NULLIF(?2,''),valid_until=?3,lease=NULL,due=unixepoch()+15*attempt WHERE id=?4 AND lease=?5 AND changes()=1 RETURNING state";
const PROOF:&str="INSERT INTO kb_evidence(org,booking,reference,terms,amount,currency,inventory_until,paid) SELECT j.org,j.booking,j.ref,j.terms,j.amount,j.currency,min(p.inventory_until,j.until_s),1 FROM kb_active_jobs j JOIN kb_payable p USING(org,booking) WHERE j.id=?1 AND j.service='payments' AND j.state='ok' AND changes()=1 ON CONFLICT(org,booking) DO NOTHING";
const LOOK: &str = "SELECT digest FROM kb_event WHERE provider=?1 AND id=?2";
async fn event(db: &D1Database, p: &str, v: &Value, raw: &str) -> Result<Response> {
    let (key, id, lease) = (t(v, "event"), t(v, "job"), t(v, "lease"));
    if !safe(key) || !safe(id) || !safe(lease) {
        return fail(400, "INVALID_EVENT");
    }
    let digest = sha256_hex(raw);
    let lookup = || query(db, LOOK, &[p, key]);
    if let Some(row) = lookup()?.first::<Value>(None).await? {
        return if row["digest"] == digest {
            Response::from_json(&json!({"ok":true,"replay":true}))
        } else {
            fail(409, "EVENT_CONFLICT")
        };
    }
    let Some(j) = query(
        db,
        "SELECT * FROM kb_active_jobs WHERE provider=?1 AND id=?2 AND lease=?3",
        &[p, id, lease],
    )?
    .first::<Value>(None)
    .await?
    else {
        return fail(409, "LEASE_INVALID");
    };
    if v["booking_id"] != j["travel_id"] || v["tenant"] != j["tenant"] || v["terms"] != j["terms"] {
        return fail(409, "CONTEXT_MISMATCH");
    }
    let payment = j["service"] == "payments";
    let state = match t(v, "outcome") {
        "available" if !payment && n(v, "until") > now() => "ok",
        "allocated"
            if payment
                && v["currency"] == "USD"
                && t(v, "minor") == n(&j, "amount").to_string()
                && v["due"] == "0"
                && v["credit_required"] == "0"
                && v["unallocated"] == "0"
                && settled(&j, v) =>
        {
            "ok"
        }
        "declined" => "failed",
        "uncertain" => "review",
        "retry" if !payment => "retry",
        _ => return fail(409, "UNVERIFIED_OUTCOME"),
    };
    let state = if payment
        && state == "ok"
        && query(
            db,
            "SELECT 1 AS active FROM kb_payable WHERE org=?1 AND booking=?2",
            &[t(&j, "org"), t(&j, "booking")],
        )?
        .first::<Value>(None)
        .await?
        .is_none()
    {
        "review"
    } else {
        state
    };
    let reference = if state == "ok" { t(v, "reference") } else { "" };
    if state == "ok" && !safe(reference) {
        return fail(400, "REFERENCE_REQUIRED");
    }
    let until = n(v, "until").min(n(&j, "until_s")).to_string();
    let results = db
        .batch(vec![
            query(db, EVENT, &[p, key, &digest, id, lease])?,
            query(db, FINISH, &[state, reference, &until, id, lease])?,
            query(db, PROOF, &[id])?,
        ])
        .await?;
    if results[1].results::<Value>()?.is_empty() {
        return fail(409, "STALE_DELIVERY");
    }
    Response::from_json(&json!({"ok":true,"replay":false}))
}
fn now() -> i64 {
    (js_sys::Date::now() / 1000.) as i64
}
pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    if !enabled(env) {
        return fail(503, "BRIDGE_DISABLED");
    }
    if req.method() != worker::Method::Post {
        return fail(405, "POST_REQUIRED");
    }
    let path = req.path();
    let route = path.strip_prefix(ROOT).ok_or_else(err)?;
    let p = req.headers().get("X-Provider")?.unwrap_or_default();
    let time = req.headers().get("X-Timestamp")?.unwrap_or_default();
    let signature = req.headers().get("X-Signature")?.unwrap_or_default();
    if !safe(&p)
        || !p.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        || time
            .parse::<i64>()
            .map_or(true, |s| s.abs_diff(now()) > 120)
    {
        return fail(401, "BRIDGE_AUTH");
    }
    let key = env
        .secret(&format!("KB_KEY_{}", p.to_ascii_uppercase()))
        .map(|v| v.to_string())
        .unwrap_or_default();
    if req
        .headers()
        .get("content-length")?
        .and_then(|s| s.parse::<u64>().ok())
        .is_some_and(|n| n > 16384)
    {
        return fail(413, "TOO_LARGE");
    }
    let bytes = req.bytes().await?;
    if bytes.len() > 16384 || !bridge_verified(&key, route, &p, &time, &bytes, &signature) {
        return fail(401, "BRIDGE_AUTH");
    }
    let Ok(raw) = std::str::from_utf8(&bytes) else {
        return fail(400, "INVALID_BODY");
    };
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return fail(400, "INVALID_BODY");
    };
    if v["environment"] != "sandbox" {
        return fail(403, "ENVIRONMENT_DENIED");
    }
    let db = env.d1("HOTELS_DB")?;
    match route {
        "claim" => {
            let Some(row) = query(&db, CLAIM, &[&p, &random()?])?
                .first::<Value>(None)
                .await?
            else {
                return Response::from_json(&json!({"ok":true,"job":null}));
            };
            let job: Value = serde_json::from_str(t(&row, "command")).map_err(|_| err())?;
            Response::from_json(
                &json!({"ok":true,"job":job,"lease":row["lease"],"expires":row["lease_until"],"attempt":row["attempt"]}),
            )
        }
        "event" => event(&db, &p, &v, raw).await,
        "archive" if p == "maintenance" => archive(env, &db, &v).await,
        "rates" if p == "catalog" => rates(&db, &v).await,
        "observe" => observe(env, &p, &v).await,
        "monitor" if p == "catalog" => {
            let flights = env.d1("FLIGHTS_DB")?;
            let rows=query(&flights,"SELECT source,flight,origin,destination,departure,amount,currency,observed,expires FROM kb_monitor WHERE origin=?1 AND destination=?2 AND departure=?3 AND expires>unixepoch() ORDER BY amount,source,flight LIMIT 100",&[t(&v,"origin"),t(&v,"destination"),t(&v,"date")])?.all().await?.results::<Value>()?;
            Response::from_json(&json!({"ok":true,"bookingAllowed":false,"observations":rows}))
        }
        "status" if p == "maintenance" => {
            let bookings = env.d1("BOOKINGS_DB")?;
            bookings
                .prepare("SELECT sid,expires FROM kb_live LIMIT 0")
                .all()
                .await?;
            let flights = env.d1("FLIGHTS_DB")?;
            let tick = flights
                .prepare("SELECT COALESCE(MAX(started),0) AS last FROM kb_tick")
                .first::<Value>(None)
                .await?
                .ok_or_else(err)?;
            flights
                .prepare("SELECT source,expires FROM kb_monitor LIMIT 0")
                .all()
                .await?;
            db.prepare("SELECT org,role FROM kb_access LIMIT 0")
                .all()
                .await?;
            db.prepare("SELECT org,revision FROM kb_rates LIMIT 0")
                .all()
                .await?;
            let counts=db.prepare("SELECT (SELECT count(*) FROM kb_job WHERE state='review') AS review,(SELECT count(*) FROM kb_job WHERE state='leased' AND lease_until<=unixepoch()) AS overdue,(SELECT count(*) FROM kb_chat_outbox WHERE state='held') AS held").first::<Value>(None).await?.ok_or_else(err)?;
            for name in ["HOTELS_MEDIA", "PASSPORTS"] {
                env.bucket(name)?.head("kepler/health/read-only").await?;
            }
            let age = now() - n(&tick, "last");
            let fresh = (0..=600).contains(&age);
            Response::from_json(
                &json!({"ok":true,"productionReady":crate::PRODUCTION_READY,"environment":"sandbox","tickFresh":fresh,"pending":counts,"requiresAttention":!fresh || ["review","overdue","held"].iter().any(|k|n(&counts,k)>0)}),
            )
        }
        "tick" if p == "maintenance" => {
            tick(env).await?;
            Response::from_json(&json!({"ok":true}))
        }
        _ => fail(404, "NO_ROUTE"),
    }
}
async fn observe(env: &Env, p: &str, v: &Value) -> Result<Response> {
    if !matches!(
        p,
        "ignav" | "aviasales" | "centrum" | "uzbekistan" | "flynas"
    ) {
        return fail(403, "SOURCE_DENIED");
    }
    let a = t(v, "origin");
    let b = t(v, "destination");
    let uz = |s: &str| {
        matches!(
            s,
            "TAS" | "FEG" | "NMA" | "AZN" | "SKD" | "BHK" | "KSQ" | "TMJ" | "UGC"
        )
    };
    let sa = |s: &str| matches!(s, "JED" | "MED");
    let today = now() / 86400;
    let date = t(v, "date");
    let day = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|d| d.and_utc().timestamp() / 86400)
        .unwrap_or(0);
    let observed = n(v, "observed");
    if !(uz(a) && sa(b) || sa(a) && uz(b))
        || !safe(t(v, "flight"))
        || !(today..=today + 60).contains(&day)
        || v["currency"] != "USD"
        || !(1..=25000000).contains(&n(v, "amount"))
        || !(now() - 1800..=now()).contains(&observed)
    {
        return fail(400, "INVALID_OBSERVATION");
    }
    let db = env.d1("FLIGHTS_DB")?;
    query(&db,"INSERT INTO kb_monitor VALUES(?1,?2,?3,?4,?5,?6,'USD',?7,?8) ON CONFLICT DO UPDATE SET observed=excluded.observed,amount=excluded.amount,expires=excluded.expires WHERE excluded.observed>kb_monitor.observed",&[p,t(v,"flight"),a,b,date,&n(v,"amount").to_string(),&observed.to_string(),&(observed+3600).to_string()])?.run().await?;
    Response::from_json(&json!({"ok":true,"bookingAllowed":false}))
}
pub async fn tick(env: &Env) -> Result<()> {
    if !enabled(env) {
        return Ok(());
    }
    let db = env.d1("HOTELS_DB")?;
    db.prepare("UPDATE kb_job SET state=CASE WHEN service='payments' AND state='leased' THEN 'review' WHEN attempt>=4 AND lease_until<=unixepoch() THEN 'failed' ELSE 'expired' END WHERE state IN ('ready','leased') AND (id NOT IN(SELECT id FROM kb_active_jobs) OR (lease_until<=unixepoch() AND (attempt>=4 OR service='payments')))").run().await?;
    let flights = env.d1("FLIGHTS_DB")?;
    flights
        .batch(vec![
            flights.prepare("INSERT OR IGNORE INTO kb_tick VALUES(unixepoch()/300,unixepoch())"),
            flights.prepare("DELETE FROM kb_monitor WHERE expires<=unixepoch()"),
            flights.prepare("DELETE FROM kb_tick WHERE started<unixepoch()-86400"),
        ])
        .await?;
    Ok(())
}
async fn archive(env: &Env, db: &D1Database, v: &Value) -> Result<Response> {
    let (org, id) = (t(v, "org"), t(v, "file"));
    if !safe(org) || !safe(id) {
        return fail(400, "INVALID_OBJECT");
    }
    let Some(row) = query(
        db,
        "SELECT content FROM kb_files WHERE org=?1 AND id=?2",
        &[org, id],
    )?
    .first::<Value>(None)
    .await?
    else {
        return fail(404, "FILE_NOT_FOUND");
    };
    let raw = t(&row, "content");
    let bytes = kepler_identity::business_file(raw).ok_or_else(err)?;
    let key = format!(
        "sandbox/{}/{}/{}",
        sha256_hex(org),
        sha256_hex(id),
        sha256_hex(raw)
    );
    let bucket = env.bucket("PASSPORTS")?;
    if bucket.head(&key).await?.is_none() {
        bucket.put(&key, bytes.clone()).execute().await?;
    }
    let object = bucket.get(&key).execute().await?.ok_or_else(err)?;
    if object.body().ok_or_else(err)?.bytes().await? != bytes {
        return fail(409, "ARCHIVE_MISMATCH");
    }
    Response::from_json(&json!({"ok":true,"verified":true,"bytes":bytes.len()}))
}
async fn rates(db: &D1Database, v: &Value) -> Result<Response> {
    let card = &v["card"];
    let rev = n(v, "revision");
    let exp = n(v, "expires");
    let tier = t(v, "tier");
    if !safe(t(v, "org"))
        || !safe(t(v, "terms"))
        || !(1..=9007199254740991).contains(&rev)
        || exp <= now()
        || exp > n(card, "start")
        || n(card, "start") >= n(card, "end")
        || t(card, "departure").is_empty()
        || kepler_pricing::business::quote(card, tier, [1, 0, 0], 1, n(card, "capacity")).is_err()
    {
        return fail(400, "INVALID_RATE");
    }
    let sql="INSERT INTO kb_rates SELECT id,?2,?3,?4,?5,?6 FROM kb_org WHERE id=?1 AND legal='verified' ON CONFLICT(org,terms,tier) DO UPDATE SET revision=excluded.revision,expires=excluded.expires,data=excluded.data WHERE kb_rates.revision<excluded.revision RETURNING revision";
    let result = query(
        db,
        sql,
        &[
            t(v, "org"),
            t(v, "terms"),
            tier,
            &rev.to_string(),
            &exp.to_string(),
            &card.to_string(),
        ],
    )?
    .first::<Value>(None)
    .await?;
    if result.is_none() {
        return fail(409, "STALE_OR_DENIED");
    }
    Response::from_json(&json!({"ok":true,"revision":rev}))
}

// Stage 10 full-installment request. Account IDs are provisioned by Payments,
// never synthesized from traveler or supplier data.
fn account(v: &Value) -> Result<&str> {
    let id = v.as_str().ok_or_else(err)?;
    if id.len() != 36
        || id == "00000000-0000-0000-0000-000000000000"
        || !id.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
    {
        return Err(err());
    }
    Ok(id)
}
fn contract(b: &Value, j: &Value, accounts: &Value) -> Result<Value> {
    let due = chrono::DateTime::from_timestamp(n(b, "until"), 0)
        .ok_or_else(err)?
        .to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
    let mut ids = BTreeSet::new();
    let collection = account(&accounts["collection"])?;
    ids.insert(collection);
    let mut components = vec![];
    let mut shares = vec![];
    let mut sum = 0i64;
    for line in j["budget"].as_array().ok_or_else(err)? {
        let code = t(line, "code");
        let amount = t(line, "minor").parse::<i64>().map_err(|_| err())?;
        if amount < 0 {
            return Err(err());
        }
        sum = sum.checked_add(amount).ok_or_else(err)?;
        let ledger = &accounts[code];
        let payable = account(&ledger["account"])?;
        if !ids.insert(payable) {
            return Err(err());
        }
        let (kind, service) = match code {
            "payment2" => ("processor_fee", "processor_fee"),
            "margin" => ("platform_margin", "platform_margin"),
            "support9" => ("operator_commission", "operator_commission"),
            c => (
                "supplier",
                match c {
                    "flight_roundtrip" | "flight_outbound" => "flight",
                    "makkah_hotel" | "madinah_hotel" => "hotel",
                    "visa" => "visa",
                    "transfers" => "transfer",
                    "insurance" => "insurance",
                    "esim" => "esim",
                    "accompaniment" => "guide",
                    _ => "other",
                },
            ),
        };
        let id = uuid()?;
        let mut def = json!({"id":id,"reference_id":uuid()?,"kind":kind,"payable_account_id":payable,"rule":{"kind":"fixed","amount_minor":line["minor"]}});
        if kind == "supplier" {
            def["partner_id"] = json!(account(&ledger["partner"])?);
            def["due_at"] = json!(due)
        }
        components.push(json!({"definition":def,"service_kind":service,"external_ref":code,"service_units":u8::from(kind=="supplier")}));
        shares.push(json!({"component_id":id,"amount_minor":line["minor"]}));
    }
    if sum.to_string() != t(j, "minor") || components.len() > 32 {
        return Err(err());
    }
    let kind = if n(j, "travelers") == 1 {
        "individual"
    } else if b["snapshot"]["mode"] == "group" {
        "group"
    } else {
        "family"
    };
    Ok(
        json!({"booking_id":j["booking_id"],"booking_ref":b["id"],"package_id":j["priceReference"],"price_ref":j["priceReference"],"group_id":b["group"],"kind":kind,"traveler_count":j["travelers"],"money":{"amount_minor":j["minor"],"currency":"USD"},"collection_account_id":collection,"components":components,"installments":[{"id":uuid()?,"kind":"full","due_at":due,"shares":shares}]}),
    )
}
fn settled(j: &Value, v: &Value) -> bool {
    let Ok(command) = serde_json::from_str::<Value>(t(j, "command")) else {
        return false;
    };
    let c = &command["contract"];
    let view = &v["travel"];
    if view["contract"]["request"] != *c || c.is_null() {
        return false;
    }
    let Some(inst) = view["installments"]
        .as_array()
        .filter(|a| a.len() == 1)
        .map(|a| &a[0])
    else {
        return false;
    };
    let plan = &c["installments"][0];
    if plan["id"] != inst["installment_id"]
        || inst["unallocated_minor"] != "0"
        || inst["confirmed_captured_minor"] != command["minor"]
        || !inst["active_intent_id"].is_null()
    {
        return false;
    }
    let Some(rows) = view["positions"].as_array() else {
        return false;
    };
    let Some(shares) = plan["shares"].as_array() else {
        return false;
    };
    rows.len() == shares.len()
        && shares.iter().all(|share| {
            rows.iter().any(|r| {
                r["component_id"] == share["component_id"]
                    && r["installment_id"] == plan["id"]
                    && r["original_minor"] == share["amount_minor"]
                    && r["captured_allocated_minor"] == share["amount_minor"]
                    && r["reduced_minor"] == "0"
                    && r["due_minor"] == "0"
                    && r["credit_required_minor"] == "0"
            })
        })
}
