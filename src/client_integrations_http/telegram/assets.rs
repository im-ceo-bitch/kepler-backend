//! Browser bundle from the deployed Mini App. The server only accepts known asset paths.
use super::*;
const HTML: &str = include_str!("mini.html");
const PAGE: &str = "/telegram/mini";
fn mime(path: &str) -> Option<&'static str> {
    match path {
        "/telegram/status-image/new.webp" => Some("image/webp"),
        "/telegram/status-image/checking.webp" => Some("image/webp"),
        "/telegram/status-image/payment_pending.webp" => Some("image/webp"),
        "/telegram/status-image/paid.webp" => Some("image/webp"),
        "/telegram/status-image/docs.webp" => Some("image/webp"),
        "/telegram/status-image/in_trip.webp" => Some("image/webp"),
        "/telegram/status-image/completed.webp" => Some("image/webp"),
        "/telegram/mini-asset/wordmark-light.png" => Some("image/png"),
        "/telegram/mini-asset/wordmark-dark.png" => Some("image/png"),
        "/telegram/mini-asset/care-mark.png" => Some("image/png"),
        "/telegram/mini-asset/esim-logo.png" => Some("image/png"),
        "/telegram/mini-asset/care-price-support.jpg" => Some("image/jpeg"),
        "/telegram/mini-asset/care-team-hero.jpg" => Some("image/jpeg"),
        "/telegram/mini-asset/care-chat-avatar.png" => Some("image/png"),
        "/telegram/mini-asset/care-showcase.jpg" => Some("image/jpeg"),
        "/telegram/mini-asset/cupertino-icons.ttf" => Some("font/ttf"),
        "/telegram/support-image/call.jpg" => Some("image/jpeg"),
        "/telegram/support-image/telegram.jpg" => Some("image/jpeg"),
        "/telegram/support-image/sync_error.png" => Some("image/png"),
        "/telegram/support-image/care.png" => Some("image/png"),
        "/telegram/support-image/booking_not_linked.png" => Some("image/png"),
        _ => None,
    }
}
pub(crate) fn is_path(path: &str) -> bool {
    path == PAGE || mime(path).is_some()
}
pub(crate) async fn serve(req: Request, env: &Env) -> Result<Response> {
    if req.method() != Method::Get {
        return fail(405, "METHOD_NOT_ALLOWED");
    }
    let path = req.path();
    if path == PAGE {
        let mut r = Response::from_html(HTML)?;
        let h = r.headers_mut();
        h.set("cache-control", "no-store")?;
        h.set("x-content-type-options", "nosniff")?;
        h.set("referrer-policy", "no-referrer")?;
        h.set("content-security-policy","default-src 'none'; script-src 'unsafe-inline' https://telegram.org; style-src 'unsafe-inline'; img-src https: data: blob:; font-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'")?;
        return Ok(r);
    }
    let Some(mime) = mime(&path) else {
        return fail(404, "NOT_FOUND");
    };
    let Ok(assets) = env.service("TELEGRAM_ASSETS") else {
        return fail(503, "ASSETS_UNAVAILABLE");
    };
    let mut init = RequestInit::new();
    init.with_method(Method::Get)
        .with_redirect(RequestRedirect::Manual);
    let q = Request::new_with_init(&format!("https://assets.local{path}"), &init)?;
    let r = assets.fetch_request(q).await?;
    if r.status_code() != 200 {
        return fail(404, "NOT_FOUND");
    }
    let mut out = Response::from_body(r.into_parts().1)?;
    out.headers_mut().set("content-type", mime)?;
    out.headers_mut().set("x-content-type-options", "nosniff")?;
    out.headers_mut()
        .set("cache-control", "public, max-age=86400")?;
    Ok(out)
}
