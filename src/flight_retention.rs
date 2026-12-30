//! FlightHub daily retention, supplier sweep and periodic catalogue expiration.
#[cfg(target_arch = "wasm32")]
mod monitor;
#[cfg(target_arch = "wasm32")]
pub use monitor::live_tick;
const QUERIES: [&str; 4] = [
    "DELETE FROM unmatched_observations WHERE observed_at < datetime('now','-30 days')",
    "DELETE FROM monitor_runs WHERE checked_at < datetime('now','-90 days')",
    "DELETE FROM fare_review_queue WHERE observed_at < datetime('now','-60 days')",
    "DELETE FROM flight_discovery_cache WHERE expires_at < datetime('now','-7 days')",
];

fn due(cron: &str, ms: f64) -> bool {
    ms.is_finite()
        && ms >= 0.
        && matches!(cron, "*/5 * * * *" | "15 1 * * *")
        && (ms / 60_000.).floor() as u64 % 1440 == 75
}

#[cfg(target_arch = "wasm32")]
pub async fn run(event: &worker::ScheduledEvent, env: &worker::Env) -> worker::Result<()> {
    if !due(&event.cron(), event.schedule()) {
        return Ok(());
    }
    let db = env.d1("STAGING_FLIGHTS_DB")?;
    db.batch(QUERIES.iter().map(|q| db.prepare(*q)).collect())
        .await?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn daily_slot_uses_trigger_time_utc() {
        let mut hits = Vec::new();
        for minute in 0..1440 {
            if due("*/5 * * * *", (minute + 1440) as f64 * 60000.) {
                hits.push(minute)
            }
        }
        assert_eq!(hits, vec![75]);
        assert!(due("15 1 * * *", 4500000.));
        assert!(!due("0 3 * * *", 4500000.));
        assert!(!due("*/5 * * * *", f64::NAN));
        assert_eq!(QUERIES.len(), 4);
    }
}
