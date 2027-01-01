//! Customer-only Worker scope. Business, fixtures and cron ownership are disjoint.
use crate::client_booking_http::fail;
use worker::{Env, Request, Response, Result, ScheduledEvent};
pub(crate) const FIXTURES: &[&str] = &[
    "KEPLER_IDENTITY_FIXTURE_MODE",
    "KEPLER_OAUTH_FIXTURE_MODE",
    "KEPLER_OAUTH_FIXTURE_JWKS",
    "KEPLER_IOS_FIXTURE_MODE",
    "KEPLER_HOTEL_FIXTURE_MODE",
    "KEPLER_FLIGHT_FIXTURE_MODE",
    "KEPLER_CARE_FIXTURE_MODE",
    "KEPLER_BUSINESS_FIXTURE_MODE",
    "KEPLER_GATEWAY",
    "KEPLER_BUSINESS_ONBOARDING_FIXTURE_MODE",
    "KEPLER_NUITEE_QUOTE_FIXTURE",
    "KEPLER_IGNAV_FIXTURE_PAYLOAD",
    "KEPLER_AVIASALES_FIXTURE_PAYLOAD",
];
fn value(env: &Env, k: &str) -> String {
    env.var(k).map(|x| x.to_string()).unwrap_or_default()
}
pub fn configured(env: &Env) -> bool {
    env.var("KEPLER_CLIENT_MODE").is_ok()
}
pub fn live(env: &Env) -> bool {
    value(env, "KEPLER_CLIENT_MODE") == "rust-v1"
        && env.var("KEPLER_BUSINESS_IDENTITY_MODE").is_err()
        && !FIXTURES.iter().any(|k| env.var(k).is_ok())
}
pub fn identity(env: &Env) -> bool {
    live(env)
        || (!configured(env) && value(env, "KEPLER_IDENTITY_FIXTURE_MODE") == "local-fixtures-v1")
}
fn allowed(verb: &str, path: &str) -> bool {
    if path.starts_with("/api/admin/") || path.contains("//") || path.contains("..") {
        return false;
    }
    if crate::family_http::handles(path) {
        return if path == crate::family_http::API { verb == "POST" } else { verb == "GET" };
    }
    if crate::client_integrations_http::is_path(path)
        || crate::booking_checkout_http::is_path(path)
        || crate::client_care_http::is_path(path)
        || crate::public_identity_http::is_path(path)
        || crate::booking_share_http::is_path(path)
        || crate::storefront_assets::is_path(path)
        || crate::hotel_http::is_path(path)
        || crate::public_services_http::is_path(path)
    {
        return true;
    }
    if matches!(
        path,
        "/api/package/client/account/session" | "/api/package/client/account/logout" | "/health"
    ) {
        return true;
    }
    include_str!("../contracts/ios-client.tsv")
        .lines()
        .skip(1)
        .any(|line| {
            let mut columns = line.split('\t');
            if columns.next() != Some(verb) {
                return false;
            }
            let Some(pattern) = columns.next() else {
                return false;
            };
            if columns.nth(1) == Some("ios_off") {
                return false;
            }
            let mut input = path.split('/');
            pattern.split('/').all(|part| {
                input.next().is_some_and(|p| {
                    p == part || (!p.is_empty() && matches!(part, "{id}" | "{position}"))
                })
            }) && input.next().is_none()
        })
}
pub async fn guard(req: &Request, env: &Env) -> Result<Option<Response>> {
    let url = req.url()?;
    let host = url.host_str().unwrap_or_default();
    let local = matches!(host, "localhost" | "127.0.0.1" | "[::1]");
    if !local && FIXTURES.iter().any(|k| env.var(k).is_ok()) {
        return fail(503, "LOCAL_CONFIGURATION_ONLY").map(Some);
    }
    if !configured(env) {
        return Ok(None);
    }
    if !live(env) || host != value(env, "KEPLER_CLIENT_HOST") || (!local && url.scheme() != "https")
    {
        return fail(503, "CLIENT_CONFIGURATION_INVALID").map(Some);
    }
    if matches!(req.path().as_str(), "/__kepler/customer/health" | "/health") && req.method() == worker::Method::Get {
        let mut ok = true;
        for (binding, tables) in [
            (
                "HOTELS_DB",
                &[
                    "ios_booking_claims",
                    "ios_deleted_chat_objects",
                    "ios_delivery_events",
                    "ios_receipt_staff_delivery",
                    "ios_delivery_test_limits",
                    "kepler_client_chat_reads",
                    "pilgrims",
                    "pilgrim_trips",
                    "iumrah_account_sessions",
                ][..],
            ),
            (
                "BOOKINGS_DB",
                &[
                    "bookings",
                    "booking_events",
                    "booking_creation_delivery_v1",
                    "booking_telegram_links",
                    "telegram_mini_pending",
                ][..],
            ),
            ("FLIGHTS_DB", &["flights", "flight_discovery_cache"][..]),
        ] {
            let Ok(db) = env.d1(binding) else {
                ok = false;
                continue;
            };
            let sql = format!(
                "SELECT COUNT(*) AS n FROM sqlite_schema WHERE type='table' AND name IN ('{}')",
                tables.join("','")
            );
            if db
                .prepare(sql)
                .first::<serde_json::Value>(None)
                .await
                .ok()
                .flatten()
                .and_then(|v| v["n"].as_u64())
                != Some(tables.len() as u64)
            {
                ok = false
            }
        }
        let mut r =
            Response::from_json(&serde_json::json!({"ok":ok,"scope":"rust-client","schema":ok}))?
                .with_status(if ok { 200 } else { 503 });
        r.headers_mut().set("cache-control", "no-store")?;
        return Ok(Some(r));
    }
    let path = req.path();
    if !allowed(&req.method().to_string(), &path) {
        let methods: Vec<_> = ["GET", "POST", "PUT", "DELETE", "PATCH"]
            .into_iter()
            .filter(|m| allowed(m, &path))
            .collect();
        if !methods.is_empty() {
            let mut r = fail(405, "METHOD_NOT_ALLOWED")?;
            r.headers_mut().set("allow", &methods.join(", "))?;
            return Ok(Some(r));
        }
        return fail(404, "NOT_FOUND").map(Some);
    }
    if path.starts_with("/api/offers/saved/") && !crate::saved_offers_http::is_path(&path)
        || path.starts_with("/api/storefront/packages/")
            && !crate::storefront_packages_http::is_path(&path)
    {
        return fail(400, "INVALID_PACKAGE_ID").map(Some);
    }
    Ok(None)
}
pub async fn schedule(event: &ScheduledEvent, env: &Env) {
    if !live(env) || event.cron() != "*/5 * * * *" {
        return;
    }
    match value(env, "KEPLER_CLIENT_SCHEDULER").as_str() {
        // On the shared host the original cron owns the common queues. Poll
        // only the work produced exclusively by this client.
        "ios-only-v1" => {
            let (receipts, media, family) = futures_util::join!(
                crate::client_delivery::ios_receipts(env),
                crate::hotel_account_delete::drain(env),
                crate::family_http::expire(env)
            );
            if receipts.is_err() { worker::console_error!("iOS receipt delivery failed"); }
            if media.is_err() { worker::console_error!("iOS media cleanup failed"); }
            if family.is_err() { worker::console_error!("iOS family retention failed"); }
            return;
        }
        "rust-v1" => {}
        _ => return,
    }
    let (notices, telegram, flights, report, media, family) = futures_util::join!(
        crate::client_delivery::tick(env),
        crate::client_integrations_http::tick(env),
        crate::flight_retention::live_tick(event, env),
        crate::hotel_report::tick(event, env),
        crate::hotel_account_delete::drain(env),
        crate::family_http::expire(env)
    );
    for (name, result) in [
        ("delivery", notices),
        ("telegram", telegram),
        ("flight", flights),
        ("report", report),
        ("media", media),
        ("family", family),
    ] {
        if result.is_err() {
            worker::console_error!("customer scheduled job failed: {}", name);
        }
    }
}
