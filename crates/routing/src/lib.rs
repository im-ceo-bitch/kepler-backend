//! Pure Rust parity port of the canonical Business router. Classification only:
//! matching a namespace does not authorize or implement its HTTP operations.
use regex::Regex;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Root,
    Health,
    Cutover,
    Kelvin,
    Services,
    Flights,
    Packages,
    Core,
    Hotels,
    Missing,
}

impl Route {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Root => "root",
            Self::Health => "health",
            Self::Cutover => "cutover",
            Self::Kelvin => "kelvin",
            Self::Services => "services",
            Self::Flights => "flights",
            Self::Packages => "packages",
            Self::Core => "core",
            Self::Hotels => "hotels",
            Self::Missing => "missing",
        }
    }
}

const CORE: &[&str] = &[
    "/offer",
    "/api/offers",
    "/api/admin/offers",
    "/api/account",
    "/api/bookings",
    "/api/admin/bookings",
    "/api/admin/chats",
    "/api/auth/staff",
    "/api/chat",
    "/api/telegram",
    "/api/internal/telegram",
    "/api/storefront",
    "/api/airports",
    "/api/flights/data",
    "/api/generate",
    "/api/reprice",
    "/api/seo",
];
const HOTELS: &[&str] = &[
    "/api/admin/hotels",
    "/api/catalog/hotels",
    "/api/admin/ziyarats",
    "/api/catalog/ziyarats",
    "/flights-feed",
    "/.well-known/oauth-protected-resource",
    "/.well-known/oauth-authorization-server",
];
const PENDING: &[&str] = &[
    "/api/package/client/account",
    "/api/package/public/id",
    "/api/package/booking",
    "/api/package/booking-contact",
    "/api/package/quote",
    "/api/package/storefront/quote",
    "/api/package/smart/plan",
    "/api/package/care-requests",
    "/api/admin/package/booking",
    "/api/admin/package/care-requests",
];

fn matches(path: &str, prefix: &str) -> bool {
    path.strip_prefix(prefix).is_some_and(|rest| {
        rest.is_empty() || rest.starts_with('/') || prefix.starts_with("/.well-known/")
    })
}

fn any(path: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| matches(path, prefix))
}

static PACKAGE_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/(?:hotel|h|ref|booking)/[^/]+$").expect("static regex"));
static TELEGRAM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^/telegram/(?:mini(?:/[^\r\n\u{2028}\u{2029}]*)?|mini-asset/[^/]+|status-image/[^/]+|support-image/[^/]+)$")
        .expect("static regex")
});
static SHARE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^/api/package/(?:shares/[A-Za-z0-9_-]{43}|booking/IUM-[0-9]{4}-[A-Z2-9]{7}/share)$")
        .expect("static regex")
});

pub fn classify(path: &str) -> Route {
    if matches(path, "/api/internal/kelvin") {
        Route::Kelvin
    } else if path == "/__iumrah/health" {
        Route::Health
    } else if path == "/__iumrah/cutover" {
        Route::Cutover
    } else if path == "/" {
        Route::Root
    } else if matches(path, "/api/services") {
        Route::Services
    } else if any(path, &["/api/flight-hub", "/v1"]) || path == "/health" {
        Route::Flights
    } else if any(path, &["/api/package", "/api/admin/package"])
        || path == "/.well-known/apple-app-site-association"
        || PACKAGE_LINK.is_match(path)
    {
        Route::Packages
    } else if TELEGRAM.is_match(path) || any(path, CORE) {
        Route::Core
    } else if any(path, HOTELS) {
        Route::Hotels
    } else {
        Route::Missing
    }
}

pub fn pending_core_package(path: &str) -> bool {
    any(path, PENDING)
}

pub fn public_trip_share(path: &str) -> bool {
    SHARE.is_match(path)
}

// Match decodeURIComponent: invalid escapes or invalid UTF-8 fail closed;
// '+' is not a space in URL path segments.
fn decode_segment(raw: &str) -> Option<String> {
    let input = raw.as_bytes();
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'%' {
            let hi = char::from(*input.get(i + 1)?).to_digit(16)?;
            let lo = char::from(*input.get(i + 2)?).to_digit(16)?;
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(input[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub fn pending_hotel_operation(path: &str) -> bool {
    for prefix in ["/api/catalog/hotels", "/api/admin/hotels"] {
        if matches(path, prefix) {
            let raw = path[prefix.len()..]
                .trim_start_matches('/')
                .split('/')
                .next()
                .unwrap_or_default();
            let Some(segment) = decode_segment(raw) else {
                return true;
            };
            return if prefix == "/api/catalog/hotels" {
                segment == "client"
            } else {
                matches!(
                    segment.as_str(),
                    "chats" | "push" | "security" | "operations" | "telegram-care"
                )
            };
        }
    }
    false
}
