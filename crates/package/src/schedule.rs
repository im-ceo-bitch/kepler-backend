//! UTC-based selection only. The live scheduler is not enabled before all jobs exist.
pub const CRON: &str = "*/5 * * * *";
pub fn jobs(hour: u32, minute: u32) -> Vec<&'static str> {
    if hour >= 24 || minute >= 60 || minute % 5 != 0 {
        return vec![];
    }
    let mut result = vec!["flushBookingEmails"];
    if minute == 25 {
        result.push("refreshHotelCatalog")
    }
    if hour == 3 && minute == 0 {
        result.push("refreshHotelPrices")
    }
    if hour == 0 && minute == 20 {
        result.push("cleanupFlightCache")
    }
    result
}
