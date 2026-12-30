//! Stateless itinerary answers and encrypted, expiring trip-planning sessions.
use super::*;
use chrono::{Duration, NaiveDate, SecondsFormat};
use worker::D1Database;
const TABLE:&str="CREATE TABLE IF NOT EXISTS telegram_concierge_session(user_id INTEGER PRIMARY KEY, ciphertext TEXT NOT NULL, iv TEXT NOT NULL, expires_at TEXT NOT NULL)";
fn copy(lang: &str) -> [&'static str; 14] {
    match lang {
        "ru"=>["Подобрать умру","Когда вы хотите вылететь? Укажите дату в формате ГГГГ-ММ-ДД.","Сколько дней займёт поездка? От 2 до 60.","Введите через пробел число взрослых, детей, младенцев и номеров. Например, 2 0 0 1.","Выберите город вылета.","Введите имя и фамилию.","Напишите номер телефона с кодом страны, начиная с +.","Отправить заявку","Отменить","Заявка отправлена","Заявка отменена","Выберите поездку","Данные пока недоступны. Откройте поездку в iumrah или обратитесь в поддержку.","Оплачено"],
        "uz"=>["Umra tanlash","Qachon uchasiz? YYYY-MM-DD formatida yozing.","Necha kun? 2 dan 60 gacha.","Kattalar, bolalar, chaqaloqlar va xonalar sonini yozing. Masalan, 2 0 0 1.","Qaysi shahardan uchasiz?","Ism va familiyangizni yozing.","Telefon raqamingizni + bilan yozing.","Arizani yuborish","Bekor qilish","Ariza yuborildi","Ariza bekor qilindi","Safarni tanlang","Ma’lumot hozircha yo‘q. iumrah ilovasini oching yoki yordam xizmatiga murojaat qiling.","To‘landi"],
        "uz_cyrl"=>["Умра танлаш","Қачон учасиз? YYYY-MM-DD шаклида ёзинг.","Неча кун? 2 дан 60 гача.","Катталар, болалар, чақалоқлар ва хоналар сонини ёзинг. Масалан, 2 0 0 1.","Қайси шаҳардан учасиз?","Исм ва фамилиянгизни ёзинг.","Телефон рақамингизни + билан ёзинг.","Аризани юбориш","Бекор қилиш","Ариза юборилди","Ариза бекор қилинди","Сафарни танланг","Маълумот ҳозирча йўқ. iumrah иловасини очинг ёки ёрдам хизматига мурожаат қилинг.","Тўланди"],
        _=>["Plan Umrah","When do you want to leave? Enter YYYY-MM-DD.","How many days? Enter 2 to 60.","Enter adults, children, infants and rooms separated by spaces. Example 2 0 0 1.","Choose a departure airport.","Enter your full name.","Enter your phone number starting with +.","Submit request","Cancel","Request sent","Request cancelled","Choose a trip","Details unavailable. Please open your trip in iumrah or contact support.","Paid"]
    }
}
pub(super) fn plan_label(lang: &str) -> &'static str {
    copy(lang)[0]
}
fn advance(d: &mut Value, v: &str, today: NaiveDate) -> Option<()> {
    let next = match field(d, "step") {
        "date" => {
            let date = v.parse::<NaiveDate>().ok()?;
            if date.to_string() != v || date < today || date > today + Duration::days(730) {
                return None;
            }
            d["exactStartDate"] = json!(v);
            "duration"
        }
        "duration" => {
            let days = v.parse::<i64>().ok().filter(|d| (2..=60).contains(d))?;
            let end = field(d, "exactStartDate")
                .parse::<NaiveDate>()
                .ok()?
                .checked_add_signed(Duration::days(days))?;
            d["days"] = json!(days);
            d["exactEndDate"] = json!(end.to_string());
            "travelers"
        }
        "travelers" => {
            let n = v
                .split_whitespace()
                .map(|s| s.parse::<u64>())
                .collect::<std::result::Result<Vec<_>, _>>()
                .ok()?;
            if n.len() != 4
                || !(1..=20).contains(&n[0])
                || n[1] > 20
                || n[2] > n[0].min(10)
                || !(1..=10).contains(&n[3])
            {
                return None;
            }
            for (k, num) in ["adults", "children", "infants", "rooms"].iter().zip(n) {
                d[*k] = json!(num)
            }
            "city"
        }
        "city" => {
            let code = v.to_ascii_uppercase();
            if !storefront::ORIGINS.contains(&code.as_str()) {
                return None;
            }
            d["originCode"] = json!(code);
            "contactName"
        }
        "contactName" => {
            if !(2..=120).contains(&v.chars().count())
                || !v.chars().all(|c| c.is_alphabetic() || " .’'-".contains(c))
            {
                return None;
            }
            let mut words = v.split_whitespace();
            d["firstName"] = json!(words.next()?);
            d["lastName"] = json!(words.collect::<Vec<_>>().join(" "));
            "phone"
        }
        "phone" => {
            let p = v.replace([' ', '(', ')', '-'], "");
            let digits = p.strip_prefix('+')?;
            if !(8..=15).contains(&digits.len())
                || digits.starts_with('0')
                || !digits.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            d["phone"] = json!(p);
            "confirm"
        }
        _ => return None,
    };
    d["step"] = json!(next);
    Some(())
}
fn prompt(d: &Value, lang: &str, keyboard: &mut Value) -> String {
    let c = copy(lang);
    let mut buttons = vec![];
    let msg = match field(d, "step") {
        "duration" => c[2].into(),
        "travelers" => c[3].into(),
        "contactName" => c[5].into(),
        "phone" => c[6].into(),
        "city" => {
            for cities in storefront::ORIGINS.chunks(3) {
                buttons.push(Value::Array(cities.iter().map(|city|json!({"text":city,"callback_data":format!("concierge:airport:{city}")})).collect()))
            }
            c[4].into()
        }
        "confirm" => {
            let short = field(d, "id").get(..8).unwrap_or("");
            buttons
                .push(json!([{"text":c[7],"callback_data":format!("concierge:submit:{short}")}]));
            format!(
                "{} · {} — {}\n👤 {} · 🧒 {} · 👶 {} · 🛏 {}",
                field(d, "originCode"),
                field(d, "exactStartDate"),
                field(d, "exactEndDate"),
                d["adults"],
                d["children"],
                d["infants"],
                d["rooms"]
            )
        }
        _ => c[1].into(),
    };
    buttons.push(json!([{"text":c[8],"callback_data":"concierge:cancel"}]));
    *keyboard = json!({"inline_keyboard":buttons});
    msg
}
fn intent(v: &str) -> Option<&'static str> {
    for (kind, terms) in [
        (
            "payment",
            &[
                "оплат",
                "payment",
                "receipt",
                "to‘lov",
                "тўлов",
                "чек",
                "баланс",
            ][..],
        ),
        (
            "guide",
            &["гид", "guide", "gid", "трансфер", "transfer"][..],
        ),
        (
            "hotel",
            &["hotel", "отел", "гостиниц", "mehmonxona", "меҳмонхона"][..],
        ),
        (
            "schedule",
            &[
                "schedule",
                "программ",
                "расписан",
                "зиарат",
                "ziyarat",
                "itinerary",
                "jadval",
                "жадвал",
            ][..],
        ),
        ("visa", &["виза", "визу", "visa", "viza"][..]),
        (
            "insurance",
            &["страхов", "insurance", "sug‘urta", "суғурта"][..],
        ),
        (
            "ticket",
            &["ticket", "рейс", "билет", "chipta", "чипта", "flight"][..],
        ),
        (
            "documents",
            &["документ", "document", "hujjat", "ҳужжат", "voucher"][..],
        ),
        (
            "trip",
            &[
                "/trip",
                "моя поездка",
                "my trip",
                "мой статус",
                "safarim",
                "сафарим",
            ][..],
        ),
    ] {
        if terms.iter().any(|term| v.contains(term)) {
            return Some(kind);
        }
    }
    None
}
fn answer(kind: &str, b: &Value, lang: &str) -> String {
    let c = copy(lang);
    let mut lines = vec![];
    let trip = &b["trip"];
    let checkout = &b["checkout"];
    match kind {
        "payment" => {
            let p = &checkout["paymentReview"];
            if p["historicalConfirmed"] != true && p["reconciliationRequired"] != true {
                if let (Some(total), Some(paid)) = (p["dueCents"].as_i64(), p["paidCents"].as_i64())
                {
                    lines.push(format!(
                        "{} · USD {:.2} / {:.2}",
                        c[13],
                        paid as f64 / 100.,
                        total as f64 / 100.
                    ));
                }
            }
        }
        "guide" => {
            for k in ["displayName", "phoneSA", "phoneUZ"] {
                lines.push(field(&b["guide"], k).to_owned())
            }
        }
        "hotel" => {
            for k in ["makkah", "madinah"] {
                let name = field(&b["hotelDetails"][k]["hotel"], "name");
                lines.push(
                    if name.is_empty() {
                        field(&b["booking"]["hotelNames"], k)
                    } else {
                        name
                    }
                    .to_owned(),
                );
            }
        }
        "schedule" => {
            let today = (js_sys::Date::now() as i64 + 10800000) / 86400000;
            if let Some(events) = b["itinerary"].as_array() {
                for e in events
                    .iter()
                    .filter(|e| {
                        field(e, "dateLocal").parse::<NaiveDate>().is_ok_and(|d| {
                            d.signed_duration_since(NaiveDate::from_ymd_opt(1970, 1, 1).unwrap())
                                .num_days()
                                >= today
                        })
                    })
                    .take(5)
                {
                    lines.push(format!(
                        "{} {} · {} {}",
                        field(e, "dateLocal"),
                        field(e, "timeLocal"),
                        field(e, "title"),
                        field(e, "location")
                    ));
                }
            }
        }
        "visa" | "ticket" | "insurance" | "documents" => {
            if let Some(documents) = checkout["documents"].as_array() {
                for doc in documents
                    .iter()
                    .filter(|d| {
                        d["publicationStatus"] == "published"
                            && (kind == "documents" || d["kind"] == kind || d["type"] == kind)
                    })
                    .take(8)
                {
                    lines.push(format!("✓ {}", field(doc, "title")))
                }
            }
        }
        _ => {
            let state = field(trip, "status").to_ascii_uppercase();
            if let Some(msg) = notices::message(field(trip, "bookingID"), &state, lang) {
                lines.push(msg)
            }
            lines.push(format!(
                "{} — {}",
                field(trip, "startDate"),
                field(trip, "endDate")
            ));
        }
    }
    lines.retain(|x| !x.trim().is_empty());
    if lines.is_empty() {
        c[12].into()
    } else {
        lines.join("\n").chars().take(3000).collect()
    }
}

pub(super) async fn reply(
    env: &Env,
    db: &D1Database,
    user: &Value,
    lang: &str,
    text: &str,
    command: &str,
    cb: bool,
    origin: &str,
    keyboard: &mut Value,
) -> Result<Option<String>> {
    let uid = user["id"].to_string();
    let input = text.to_lowercase();
    let c = copy(lang);
    let (t, now) = quote::clock()?;
    let cancel = matches!(command, "/cancel" | "concierge:cancel" | "/stop");
    let plan = matches!(command, "/plan" | "concierge:plan")
        || matches!(
            input.as_str(),
            "подобрать умру" | "plan umrah" | "umra tanlash" | "умра танлаш" | "хочу на умру"
        );
    if !cancel
        && !plan
        && ((cb && !command.starts_with("concierge:"))
            || matches!(
                command,
                "/status" | "/booking" | "/manager" | "/start" | "/help" | "/care" | "/language"
            ))
    {
        return Ok(None);
    }
    db.prepare(TABLE).run().await?;
    if cancel {
        db.prepare("DELETE FROM telegram_concierge_session WHERE user_id=?")
            .bind(&[s(&uid)])?
            .run()
            .await?;
        return Ok((command != "/stop").then(|| c[10].to_owned()));
    }
    let prior = db
        .prepare(
            "SELECT ciphertext,iv FROM telegram_concierge_session WHERE user_id=? AND expires_at>?",
        )
        .bind(&[s(&uid), s(&now)])?
        .first::<Value>(None)
        .await?;
    let mut sess = match &prior {
        Some(r) => storefront::read_draft(env, r)
            .await
            .unwrap_or_else(|| json!({})),
        None => json!({}),
    };
    if plan {
        let Some(id) = crate::active_sale_crypto::uuid() else {
            return Ok(Some(c[12].to_owned()));
        };
        sess["draft"] = json!({"id":id,"step":"date"});
    } else if sess["draft"].is_object()
        && !command.starts_with('/')
        && (!cb
            || command.starts_with("concierge:airport:")
            || command.starts_with("concierge:submit:"))
    {
        let d = &mut sess["draft"];
        if cb
            && field(d, "step") == "confirm"
            && command
                .strip_prefix("concierge:submit:")
                .is_some_and(|v| v.len() == 8 && field(d, "id").starts_with(v))
        {
            let mut body = d.clone();
            for (k, v) in [
                ("source", "telegram"),
                ("locale", lang),
                ("timingMode", "exact_dates"),
                ("scope", "makkahAndMadinah"),
                ("guidePreference", "live"),
                ("notes", "Telegram Concierge"),
            ] {
                body[k] = json!(v)
            }
            body["clientRequestID"] = d["id"].clone();
            let username = field(user, "username");
            if !username.is_empty() {
                body["telegram"] = json!(format!("@{username}"))
            }
            let headers = worker::Headers::new();
            headers.set("content-type", "application/json")?;
            let mut init = RequestInit::new();
            init.with_method(Method::Post)
                .with_headers(headers)
                .with_body(Some(s(&body.to_string())));
            let request =
                Request::new_with_init(&format!("{origin}/api/package/care-requests"), &init)?;
            let mut r = crate::care_http::dispatch(request, env).await?;
            if !(200..300).contains(&r.status_code()) {
                return Ok(Some(prompt(d, lang, keyboard)));
            }
            let v = r.json::<Value>().await?;
            let rid = field(&v, "requestID");
            if rid.is_empty() {
                return Ok(Some(c[12].to_owned()));
            }
            if let Some(row) = prior {
                db.prepare(
                    "DELETE FROM telegram_concierge_session WHERE user_id=?1 AND ciphertext=?2",
                )
                .bind(&[s(&uid), s(field(&row, "ciphertext"))])?
                .run()
                .await?;
            }
            return Ok(Some(format!("{} · {rid}", c[9])));
        }
        let value = if cb {
            command.strip_prefix("concierge:airport:").unwrap_or("")
        } else {
            text
        };
        if advance(d, value, (t + Duration::hours(3)).date_naive()).is_none() {
            return Ok(Some(prompt(d, lang, keyboard)));
        }
    } else {
        let (kind, selected) = if cb {
            let Some((kind, id)) = command
                .strip_prefix("concierge:select:")
                .and_then(|v| v.split_once(':'))
            else {
                return Ok(None);
            };
            if !quote::valid_booking_id(id) {
                return Ok(Some(c[12].into()));
            }
            (kind, id)
        } else {
            let Some(k) = intent(&input) else {
                return Ok(None);
            };
            (k, "")
        };
        let rows=db.prepare("SELECT booking_id FROM telegram_mini_active WHERE telegram_user_id=? AND (?='' OR booking_id=?) ORDER BY updated_at DESC LIMIT 10")
            .bind(&[s(&uid),s(selected),s(selected)])?.all().await?.results::<Value>()?;
        if rows.len() > 1 {
            let options=rows.iter().filter_map(|r|{let id=field(r,"booking_id");quote::valid_booking_id(id).then(||json!([{"text":id,"callback_data":format!("concierge:select:{kind}:{id}")}]))}).collect::<Vec<_>>();
            *keyboard = json!({"inline_keyboard":options});
            return Ok(Some(c[11].to_string()));
        }
        let Some(row) = rows.first() else {
            return Ok(Some(c[12].to_string()));
        };
        let id = field(row, "booking_id");
        let Some(bundle) = mini::selected(env, &uid, id, origin).await? else {
            return Ok(Some(c[12].to_string()));
        };
        *keyboard = json!({"inline_keyboard":[[{"text":"iumrah","web_app":{"url":format!("{}?booking={id}", public_url(env, "/telegram/mini"))}}],[{"text":"iumrah Care","callback_data":"care:human"}]]});
        return Ok(Some(answer(kind, &bundle, lang)));
    }
    let enc = storefront::seal_draft(env, &sess).await?;
    let expires = (t + Duration::hours(2)).to_rfc3339_opts(SecondsFormat::Millis, true);
    db.batch(vec![
        db.prepare("DELETE FROM telegram_concierge_session WHERE expires_at<=?").bind(&[s(&now)])?,
        db.prepare("INSERT INTO telegram_concierge_session(user_id,ciphertext,iv,expires_at) VALUES(?1,?2,?3,?4)
        ON CONFLICT(user_id) DO UPDATE SET ciphertext=excluded.ciphertext,iv=excluded.iv,expires_at=excluded.expires_at WHERE telegram_concierge_session.ciphertext=?5")
            .bind(&[s(&uid),s(field(&enc,"ciphertext")),s(field(&enc,"iv")),s(&expires),s(prior.as_ref().map(|v|field(v,"ciphertext")).unwrap_or(""))])?
    ]).await?;
    Ok(Some(prompt(&sess["draft"], lang, keyboard)))
}
