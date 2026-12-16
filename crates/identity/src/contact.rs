//! Account contact normalization and transactional email copy ported from client-account-security.ts.
use unicode_normalization::UnicodeNormalization;
use serde_json::{json, Value};

pub fn clean(value: &str, limit: usize) -> String {
    let mut count = 0;
    value.trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace()).chars().take_while(|c| { count += c.len_utf16(); count <= limit }).collect()
}
pub fn normalize_email(value: &str) -> Option<String> {
    let normalized: String = clean(value, 254).nfkc().collect::<String>().to_lowercase();
    let (local, domain) = normalized.split_once('@')?;
    let (host, suffix) = domain.rsplit_once('.')?;
    if !(5..=254).contains(&normalized.encode_utf16().count()) || local.is_empty() || host.is_empty() || suffix.encode_utf16().count() < 2 || domain.contains('@') || normalized.chars().any(|c| c.is_whitespace() || c == '\u{feff}') { return None; }
    Some(normalized)
}
pub fn normalize_phone(value: &str) -> String {
    let digits: String = clean(value, 40).chars().filter(char::is_ascii_digit).take(15).collect();
    if digits.is_empty() { String::new() } else { format!("+{digits}") }
}
pub fn valid_uzbek_phone(phone: &str) -> bool { phone.len() == 13 && phone.starts_with("+998") && phone[4..].bytes().all(|b| b.is_ascii_digit()) }
pub fn email_locale(locale: &str) -> &'static str {
    let locale = clean(locale, 24).to_lowercase().replace('_', "-");
    if locale.starts_with("uz-cyrl") { return "uz-cyrl"; }
    match locale.split('-').next().unwrap_or("") { "ru"=>"ru", "uz"=>"uz", "tr"=>"tr", "ar"=>"ar", "id"=>"id", _=>"en" }
}
pub fn email_copy(code: &str, reset_password: bool, locale: &str) -> Value {
    let lang = email_locale(locale);
    let (verify, reset, verify_lead, reset_lead, warning) = match lang {
        "ru" => ("Подтверждение почты iumrah", "Восстановление пароля iumrah", "Код подтверждения почты:", "Код для восстановления пароля:", "Код действует 10 минут. Никому его не сообщайте. Если Вы не запрашивали код, проигнорируйте письмо."),
        "uz" => ("iumrah elektron pochtasini tasdiqlash", "iumrah parolini tiklash", "Elektron pochtani tasdiqlash kodi:", "Parolni tiklash kodi:", "Kod 10 daqiqa amal qiladi. Uni hech kimga bermang. Agar kodni so‘ramagan bo‘lsangiz, xatni e’tiborsiz qoldiring."),
        "uz-cyrl" => ("iumrah электрон почтасини тасдиқлаш", "iumrah паролини тиклаш", "Электрон почтани тасдиқлаш коди:", "Паролни тиклаш коди:", "Код 10 дақиқа амал қилади. Уни ҳеч кимга берманг. Агар кодни сўрамаган бўлсангиз, хатни эътиборсиз қолдиринг."),
        "tr" => ("iumrah e-posta adresinizi doğrulayın", "iumrah şifrenizi sıfırlayın", "E-posta doğrulama kodunuz:", "Şifre sıfırlama kodunuz:", "Bu kod 10 dakika geçerlidir. Kodunuzu kimseyle paylaşmayın. Bu kodu siz istemediyseniz e-postayı dikkate almayın."),
        "ar" => ("تأكيد البريد الإلكتروني في iumrah", "إعادة تعيين كلمة مرور iumrah", "رمز تأكيد البريد الإلكتروني:", "رمز إعادة تعيين كلمة المرور:", "تنتهي صلاحية هذا الرمز بعد 10 دقائق. لا تشاركه مع أي شخص. إذا لم تطلب الرمز، فتجاهل هذه الرسالة."),
        "id" => ("Verifikasi email iumrah Anda", "Atur ulang kata sandi iumrah Anda", "Kode verifikasi email Anda:", "Kode pengaturan ulang kata sandi Anda:", "Kode ini berlaku selama 10 menit. Jangan bagikan kepada siapa pun. Jika Anda tidak meminta kode ini, abaikan email ini."),
        _ => ("Verify your iumrah email", "Reset your iumrah password", "Your email verification code:", "Your password reset code:", "This code expires in 10 minutes. Never share it. If you did not request it, ignore this email."),
    };
    let (title, lead) = if reset_password { (reset, reset_lead) } else { (verify, verify_lead) };
    let dir = if lang == "ar" { "rtl" } else { "ltr" };
    json!({"subject":title,"text":format!("{lead}\n\n{code}\n\n{warning}"),"html":format!(r#"<!doctype html><html lang="{lang}" dir="{dir}"><body style="margin:0;background:#f5f5f7;font-family:-apple-system,BlinkMacSystemFont,Segoe UI,sans-serif;color:#111"><div style="max-width:520px;margin:32px auto;background:#fff;border-radius:28px;padding:32px"><div style="font-size:18px;font-weight:700">iumrah</div><h1 style="font-size:26px;margin:28px 0 12px">{title}</h1><p style="color:#62676d;line-height:1.5">{lead}</p><div dir="ltr" style="font-size:36px;font-weight:750;letter-spacing:9px;padding:18px 0">{code}</div><p style="color:#62676d;line-height:1.5">{warning}</p></div></body></html>"#)})
}

/// Legacy challenge salts contain 18 random bytes, encoded as unpadded base64url.
pub fn challenge_salt() -> Option<String> {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD,Engine};
    let mut bytes=[0u8;18];getrandom::getrandom(&mut bytes).ok()?;Some(URL_SAFE_NO_PAD.encode(bytes))
}
/// Legacy challenge IDs use a random RFC 4122 version-4 UUID.
pub fn challenge_id(sms:bool)->Option<String>{
    let mut b=[0u8;16];getrandom::getrandom(&mut b).ok()?;b[6]=(b[6]&0x0f)|0x40;b[8]=(b[8]&0x3f)|0x80;
    let hex:String=b.iter().map(|v|format!("{v:02x}")).collect::<Vec<_>>().join("");
    Some(format!("{}-{}-{}-{}-{}-{}",if sms{"sms"}else{"challenge"},&hex[..8],&hex[8..12],&hex[12..16],&hex[16..20],&hex[20..]))
}
