use kepler_identity::contact::{email_copy,email_locale,normalize_email,normalize_phone,valid_uzbek_phone};

#[test]
fn legacy_email_nfkc_and_case(){
    assert_eq!(normalize_email("  ＴＥＳＴ＠ＥＸＡＭＰＬＥ．ＣＯＭ  ").as_deref(),Some("test@example.com"));
    for invalid in ["a@b.c","a @b.com","a@@b.com","@example.com","a@.com",""]{ assert!(normalize_email(invalid).is_none(),"{invalid}"); }
}
#[test]
fn legacy_uzbek_phone(){
    let phone=normalize_phone(" +998 (90) 123-45-67 ");
    assert_eq!(phone,"+998901234567");assert!(valid_uzbek_phone(&phone));
    assert!(!valid_uzbek_phone("+99890123456"));assert!(!valid_uzbek_phone("+12025550123"));
}
#[test]
fn legacy_email_locales_and_body(){
    for (locale,lang,verify,reset) in [
        ("ru-RU","ru","Подтверждение почты iumrah","Восстановление пароля iumrah"),
        ("en-US","en","Verify your iumrah email","Reset your iumrah password"),
        ("uz-UZ","uz","iumrah elektron pochtasini tasdiqlash","iumrah parolini tiklash"),
        ("uz_Cyrl_UZ","uz-cyrl","iumrah электрон почтасини тасдиқлаш","iumrah паролини тиклаш"),
        ("tr-TR","tr","iumrah e-posta adresinizi doğrulayın","iumrah şifrenizi sıfırlayın"),
        ("id-ID","id","Verifikasi email iumrah Anda","Atur ulang kata sandi iumrah Anda"),
        ("ar-SA","ar","تأكيد البريد الإلكتروني في iumrah","إعادة تعيين كلمة مرور iumrah"),
        ("fr-FR","en","Verify your iumrah email","Reset your iumrah password")]{
        assert_eq!(email_locale(locale),lang);
        for (is_reset,title) in [(false,verify),(true,reset)]{
            let v=email_copy("012345",is_reset,locale);assert_eq!(v["subject"].as_str(),Some(title));
            assert!(v["text"].as_str().unwrap().contains("\n\n012345\n\n"));
            let html=v["html"].as_str().unwrap();assert!(html.contains(&format!("lang=\"{lang}\" dir=\"{}\"",if lang=="ar"{"rtl"}else{"ltr"})));assert!(html.contains("012345"));
        }
    }
}
