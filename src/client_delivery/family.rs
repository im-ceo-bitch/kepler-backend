//! Lock-screen copy is intentionally generic. No participant, room, booking,
//! location, user-supplied text or request kind crosses the provider boundary.
use serde_json::{json, Value};

pub(super) fn message(locale: &str, event: &str, kind: &str) -> Option<Value> {
    if !matches!(kind, "askSound" | "askNearby" | "meeting" | "help")
        || event.len() != 36
        || !event.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
    {
        return None;
    }
    let lang = locale.to_ascii_lowercase().replace('_', "-");
    let body = match lang.split('-').next()? {
        "ru" => "Откройте «Близкие», чтобы посмотреть обновление.",
        "ar" => "افتح قسم العائلة للاطّلاع على التحديث.",
        "uz" if lang.starts_with("uz-cyr") => "Янгиликни кўриш учун «Яқинлар»ни очинг.",
        "uz" => "Yangilikni ko‘rish uchun «Yaqinlar»ni oching.",
        "id" => "Buka Keluarga untuk melihat pembaruan.",
        "ms" => "Buka Keluarga untuk melihat kemas kini.",
        "tr" => "Güncellemeyi görmek için Yakınlar bölümünü açın.",
        _ => "Open Family to view the update.",
    };
    Some(json!({
        "type":"family_together", "eventID": event,
        "aps":{"alert":{"title":"iumrah","body":body},"thread-id":"iumrah.together"}
    }))
}

// APNs accepts whole UNIX seconds. Round down and never increase the
// remaining lifetime of a queued request on retry.
pub(super) fn deadline(now: i64, until_ms: i64) -> Option<i64> {
    let end = (until_ms / 1000).min(now.checked_add(600)?);
    (end > now).then_some(end)
}
