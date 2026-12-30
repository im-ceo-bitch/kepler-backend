//! Native Telegram webhook. A grant may be claimed exactly once and only
//! after decrypting and checking the original booking or account credential.
use super::*;
use kepler_identity::secret_eq;
use worker::D1Database;

const PENDING: &str = "SELECT p.booking_id,p.ciphertext,p.iv FROM telegram_mini_pending p
 JOIN booking_telegram_links l ON p.token_hash=l.token_hash AND p.booking_id=l.booking_id
 WHERE p.token_hash=?1 AND p.expires_at>?2 AND l.expires_at>?2 AND l.used_at IS NULL";
const CLAIM:&str="UPDATE booking_telegram_links SET used_at=?1, claim_id=?2 WHERE token_hash=?3
 AND used_at IS NULL AND expires_at>?1 AND booking_id=?4
 AND EXISTS(SELECT 1 FROM telegram_mini_pending WHERE token_hash=?3 AND booking_id=?4 AND ciphertext=?5 AND iv=?6 AND expires_at>?1)";
const SUBSCRIBE:&str="INSERT INTO booking_telegram_subscriptions(booking_id,telegram_id,telegram_name,connected_at,disabled_at)
 SELECT booking_id,?1,?2,?3,NULL FROM booking_telegram_links WHERE token_hash=?4 AND claim_id=?5
 ON CONFLICT(booking_id) DO UPDATE SET telegram_id=excluded.telegram_id,telegram_name=excluded.telegram_name,
 connected_at=excluded.connected_at,disabled_at=NULL";
const GRANT:&str="INSERT OR REPLACE INTO telegram_mini_credentials(booking_id,telegram_user_id,chat_id,booking_token_ciphertext,booking_token_iv,language,updated_at)
 SELECT p.booking_id,?1,?1,p.ciphertext,p.iv,p.language,?2 FROM telegram_mini_pending p JOIN booking_telegram_links l
 ON l.token_hash=p.token_hash AND l.booking_id=p.booking_id WHERE p.token_hash=?3 AND l.claim_id=?4 AND p.expires_at>?2";
const CLEAR:&str="DELETE FROM telegram_mini_pending WHERE token_hash=?1 AND EXISTS(SELECT 1 FROM booking_telegram_links WHERE token_hash=?1 AND claim_id=?2)";
const RESET:&str="DELETE FROM booking_telegram_outbox WHERE booking_id IN(SELECT booking_id FROM booking_telegram_links WHERE token_hash=?1 AND claim_id=?2)";
const NOTIFY:&str="INSERT OR IGNORE INTO booking_telegram_outbox(booking_id,status,created_at)
 SELECT b.id,b.status,?1 FROM bookings b JOIN booking_telegram_links l ON l.booking_id=b.id
 WHERE l.token_hash=?2 AND l.claim_id=?3 AND b.status IN ('AVAILABILITY_CHECK','PAYMENT_PENDING','BOOKING_CONFIRMED','READY_TO_TRAVEL','IN_TRIP','COMPLETED','CANCELLED')";

fn ack() -> Result<Response> {
    Response::from_json(&json!({"ok":true}))
}
fn safe_id(v: &Value) -> Option<u64> {
    v.as_u64().filter(|id| *id > 0 && *id < (1 << 53))
}
fn menu(env: &Env) -> Value {
    json!({"type":"web_app","text":"iumrah","web_app":{"url":public_url(env, "/telegram/mini")}})
}

async fn claim(
    env: &Env,
    db: &D1Database,
    chat: &str,
    user: &Value,
    start: &str,
    bot: &str,
) -> Result<()> {
    if start.len() != 64
        || !start
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        return Ok(());
    }
    let hash = sha256_hex(start);
    let Some(row) = db
        .prepare(PENDING)
        .bind(&[s(&hash), s(&quote::clock()?.1)])?
        .first::<Value>(None)
        .await?
    else {
        return Ok(());
    };
    let id = field(&row, "booking_id");
    let Some(k) = key(env) else { return Ok(()) };
    let Some(credential) = open(&k, &row).await else {
        return Ok(());
    };
    let store = Storage::new(env);
    if !quote::valid_booking_id(id)
        || !valid(&store, id, &credential).await?
        || store
            .hotels()?
            .prepare(crate::booking_identity::TOMBSTONE)
            .bind(&[s(id)])?
            .first::<Value>(None)
            .await?
            .is_some()
    {
        return Ok(());
    }
    let name = field(user, "username")
        .chars()
        .filter(|v| v.is_ascii_alphanumeric() || *v == '_')
        .take(64)
        .collect::<String>();
    let nonce = kepler_identity::random_hex_32()
        .ok_or_else(|| worker::Error::RustError("entropy unavailable".into()))?;
    let now = quote::clock()?.1;
    // D1 executes this batch atomically. Every statement after the compare-and-set
    // uses its unique nonce, so a replay can never clear the winner's credentials.
    let r = db
        .batch(vec![
            db.prepare(CLAIM).bind(&[
                s(&now),
                s(&nonce),
                s(&hash),
                s(id),
                s(field(&row, "ciphertext")),
                s(field(&row, "iv")),
            ])?,
            db.prepare(SUBSCRIBE)
                .bind(&[s(chat), s(&name), s(&now), s(&hash), s(&nonce)])?,
            db.prepare(GRANT)
                .bind(&[s(chat), s(&now), s(&hash), s(&nonce)])?,
            db.prepare(CLEAR).bind(&[s(&hash), s(&nonce)])?,
            db.prepare(RESET).bind(&[s(&hash), s(&nonce)])?,
            db.prepare(NOTIFY).bind(&[s(&now), s(&hash), s(&nonce)])?,
        ])
        .await?;
    if r[0].meta()?.and_then(|m| m.changes) == Some(1) {
        // The outbox already owns the notice. An unavailable provider cannot undo the claim.
        if notices::drain(env, db, bot, id).await.is_err() {
            worker::console_error!("Telegram notice deferred")
        }
        let _ = api(
            bot,
            "setChatMenuButton",
            json!({"chat_id":chat,"menu_button":menu(env)}),
        )
        .await;
    }
    Ok(())
}

pub(crate) async fn webhook(mut req: Request, env: &Env) -> Result<Response> {
    if req.method() != Method::Post {
        return fail(405, "METHOD_NOT_ALLOWED");
    }
    let local = matches!(
        req.url()?.host_str(),
        Some("localhost" | "127.0.0.1" | "[::1]")
    ) && env
        .var("KEPLER_IOS_FIXTURE_MODE")
        .is_ok_and(|v| v.to_string() == "local-fixtures-v1");
    let Some(token) = bot_token(env, local) else {
        return fail(401, "UNAUTHORIZED");
    };
    let received = req
        .headers()
        .get("x-telegram-bot-api-secret-token")?
        .unwrap_or_default();
    if !purpose(env, "webhook").is_some_and(|v| secret_eq(&received, &v)) {
        return fail(401, "UNAUTHORIZED");
    }
    let update = match read_body(&mut req, 65536).await? {
        Ok(v) => v,
        Err(r) => return Ok(r),
    };
    let cb = update["callback_query"].is_object();
    let event = if cb {
        &update["callback_query"]
    } else {
        &update["message"]
    };
    let message = if cb { &event["message"] } else { event };
    let user = &event["from"];
    let chat = &message["chat"];
    let Some(uid) = safe_id(&user["id"]) else {
        return ack();
    };
    if chat["type"] != "private" || safe_id(&chat["id"]) != Some(uid) || user["is_bot"] != false {
        return ack();
    }
    let db = env.d1("BOOKINGS_DB")?;
    let id = uid.to_string();
    let text = field(event, if cb { "data" } else { "text" }).trim();
    if !cb {
        if let Some((command, arg)) = text.split_once(char::is_whitespace) {
            if command.split('@').next() == Some("/start") {
                claim(env, &db, &id, user, arg.trim(), &token).await?;
                return ack();
            }
        }
    }
    if cb {
        let _ = api(
            &token,
            "answerCallbackQuery",
            json!({"callback_query_id":field(event,"id")}),
        )
        .await;
    }
    let pref = db
        .prepare("SELECT language FROM telegram_mini_preferences WHERE telegram_user_id=?")
        .bind(&[s(&id)])?
        .first::<Value>(None)
        .await?;
    let mut lang = locale(
        pref.as_ref()
            .map(|p| field(p, "language"))
            .unwrap_or_else(|| field(user, "language_code")),
    );
    let mut command = if cb {
        text
    } else {
        text.split('@').next().unwrap_or(text)
    };
    if let Some(choice) = command.strip_prefix("lang:").filter(|_| cb) {
        lang = locale(choice);
        db.prepare("INSERT INTO telegram_mini_preferences(telegram_user_id,language,updated_at) VALUES(?1,?2,?3) ON CONFLICT(telegram_user_id) DO UPDATE SET language=excluded.language,updated_at=excluded.updated_at")
            .bind(&[s(&id),s(lang),s(&quote::clock()?.1)])?.run().await?;
        command = "/help";
    }
    let copy = labels(lang);
    let mut keyboard = json!({"inline_keyboard":[
      [{"text":"iumrah","web_app":{"url":public_url(env, "/telegram/mini")}}],
      [{"text":concierge::plan_label(lang),"callback_data":"concierge:plan"}],
      [{"text":copy[1],"callback_data":"home:status"},{"text":copy[2],"callback_data":"care:human"}]
    ]});
    let origin = req.url()?.origin().ascii_serialization();
    let assisted = concierge::reply(
        env,
        &db,
        user,
        lang,
        text,
        command,
        cb,
        &origin,
        &mut keyboard,
    )
    .await?;
    let body = if let Some(answer) = assisted {
        answer
    } else {
        match command {
            "/stop" => {
                let now = quote::clock()?.1;
                db.batch(vec![
                db.prepare("UPDATE booking_telegram_subscriptions SET disabled_at=?1 WHERE telegram_id=?2 AND disabled_at IS NULL").bind(&[s(&now),s(&id)])?,
                db.prepare("DELETE FROM telegram_mini_credentials WHERE telegram_user_id=?").bind(&[s(&id)])?
            ]).await?;
                copy[4].to_string()
            }
            "/language" | "/start" if command == "/language" || pref.is_none() => {
                keyboard = json!({"inline_keyboard":[
                    [{"text":"Русский","callback_data":"lang:ru"},{"text":"English","callback_data":"lang:en"}],
                    [{"text":"O‘zbekcha","callback_data":"lang:uz"},{"text":"Ўзбекча","callback_data":"lang:uz_cyrl"}]
                ]});
                "iumrah · Language".to_owned()
            }
            "/help" | "/start" | "/care" | "home:support" | "concierge:plan" => copy[0].to_string(),
            "/booking" | "/status" | "home:status" | "concierge:trip" => {
                status(env, &db, &id, lang, "", copy[3]).await?
            }
            c if c.starts_with("refresh:") && cb => {
                status(env, &db, &id, lang, &c[8..], copy[3]).await?
            }
            _ if text.is_empty() => return ack(),
            _ => {
                let external = if cb {
                    format!("cb:{}", field(event, "id"))
                } else if let Some(mid) = safe_id(&message["message_id"]) {
                    format!("tg:{mid}")
                } else {
                    return ack();
                };
                let human =
                    cb || matches!(command, "/manager" | "manager" | "менеджер" | "оператор");
                let request = if human { copy[2] } else { text };
                if request.contains("://")
                    || request.chars().filter(|c| c.is_ascii_digit()).count() >= 5
                    || request.contains('@')
                    || request.split_whitespace().any(|s| s.len() >= 48)
                {
                    copy[6].to_string()
                } else if let Some(answer) = if human || local || db.prepare("SELECT user_id FROM telegram_care_threads WHERE user_id=? AND mode='human'").bind(&[s(&id)])?.first::<Value>(None).await?.is_some() {None}else{care_classify::answer(env, request, lang).await} {
                    answer
                } else if queue_care(&db, &id, user, lang, request, &external).await? {
                    copy[5].to_string()
                } else {
                    return ack();
                }
            }
        }
    };
    if api(
        &token,
        "sendMessage",
        json!({"chat_id":id,"text":body,"reply_markup":keyboard,"disable_web_page_preview":true}),
    )
    .await
    .is_err()
    {
        return fail(502, "TELEGRAM_MESSAGE_FAILED");
    }
    ack()
}

async fn status(
    env: &Env,
    db: &D1Database,
    uid: &str,
    lang: &str,
    filter: &str,
    empty: &str,
) -> Result<String> {
    let rows=db.prepare("SELECT b.id,b.status,a.booking_token_ciphertext AS ciphertext,a.booking_token_iv AS iv FROM telegram_mini_active a JOIN bookings b ON b.id=a.booking_id WHERE a.telegram_user_id=?1 AND (?2='' OR b.id=?2) ORDER BY b.updated_at DESC LIMIT 8")
        .bind(&[s(uid),s(filter)])?.all().await?.results::<Value>()?;
    let store = Storage::new(env);
    let Some(k) = key(env) else {
        return Ok(empty.into());
    };
    let mut out = Vec::new();
    for row in rows {
        let id = field(&row, "id");
        let Some(c) = open(&k, &row).await else {
            continue;
        };
        if !valid(&store, id, &c).await?
            || store
                .hotels()?
                .prepare(crate::booking_identity::TOMBSTONE)
                .bind(&[s(id)])?
                .first::<Value>(None)
                .await?
                .is_some()
        {
            continue;
        }
        if let Some(msg) = notices::message(id, field(&row, "status"), lang) {
            out.push(msg)
        }
    }
    if out.is_empty() {
        Ok(empty.into())
    } else {
        Ok(out.join("\n\n"))
    }
}

async fn queue_care(
    db: &D1Database,
    id: &str,
    user: &Value,
    lang: &str,
    text: &str,
    external: &str,
) -> Result<bool> {
    let (t, stamp) = quote::clock()?;
    let from =
        (t - chrono::Duration::minutes(1)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let name = format!("{} {}", field(user, "first_name"), field(user, "last_name"))
        .trim()
        .chars()
        .filter(|v| !v.is_control())
        .take(120)
        .collect::<String>();
    let body = text.chars().take(2000).collect::<String>();
    let results=db.batch(vec![
        db.prepare("INSERT INTO telegram_care_threads(user_id,display_name,locale,mode,updated_at) VALUES(?1,?2,?3,'human',?4)
            ON CONFLICT(user_id) DO UPDATE SET display_name=excluded.display_name,locale=excluded.locale").bind(&[s(id),s(&name),s(lang),s(&stamp)])?,
        db.prepare("INSERT OR IGNORE INTO telegram_care_messages(user_id,role,body,external_id,created_at,delivery)
            SELECT ?1,'user',?2,?3,?4,'sent' WHERE (SELECT COUNT(*) FROM telegram_care_messages WHERE user_id=?1 AND role='user' AND created_at>=?5)<12")
            .bind(&[s(id),s(&body),s(external),s(&stamp),s(&from)])?,
        db.prepare("UPDATE telegram_care_threads SET mode='human',updated_at=?1 WHERE user_id=?2 AND EXISTS(SELECT 1 FROM telegram_care_messages WHERE user_id=?2 AND external_id=?3 AND created_at=?1)")
            .bind(&[s(&stamp),s(id),s(external)])?
    ]).await?;
    Ok(results[1].meta()?.and_then(|m| m.changes) == Some(1))
}
fn labels(lang: &str) -> [&'static str; 7] {
    match lang{
        "ru"=>["Откройте iumrah, чтобы посмотреть поездки. /language — сменить язык. /stop — отключить уведомления.","Мои поездки","Связаться с поддержкой","Нет связанных поездок. Подключите Telegram в приложении iumrah.","Уведомления отключены.","Ваше обращение передано в iumrah Care.","Для отправки документов и личных данных используйте приложение iumrah."],
        "uz"=>["Safarlaringiz uchun iumrah ilovasini oching. /language — tilni o‘zgartirish. /stop — xabarlarni o‘chirish.","Safarlarim","Yordam xizmati","Bog‘langan safar yo‘q. Telegramni iumrah ilovasida ulang.","Xabarlar o‘chirildi.","Murojaatingiz iumrah Care xizmatiga yuborildi.","Hujjatlar va shaxsiy ma’lumotlar uchun iumrah ilovasidan foydalaning."],
        "uz_cyrl"=>["Сафарларингиз учун iumrah иловасини очинг. /language — тилни ўзгартириш. /stop — хабарларни ўчириш.","Сафарларим","Ёрдам хизмати","Боғланган сафар йўқ. Telegram’ни iumrah иловасида уланг.","Хабарлар ўчирилди.","Мурожаатингиз iumrah Care хизматига юборилди.","Ҳужжатлар ва шахсий маълумотлар учун iumrah иловасидан фойдаланинг."],
        _=>["Open iumrah to see your trips. /language changes the language. /stop disables notifications.","My trips","Contact support","No linked trips. Connect Telegram in the iumrah app.","Notifications disabled.","Your message has been forwarded to iumrah Care.","Please use the iumrah app for personal information and documents."]
    }
}
