//! The provider receives a list of static topic tags only. No free text, identity,
//! itinerary data, cookies or conversation history leave the Worker.
use super::*;
const URL: &str =
    "https://generativelanguage.googleapis.com/v1beta/models/gemini-3.8-flash:generateContent";
const LABELS: [&str; 10] = [
    "service", "price", "flights", "hotels", "transfer", "guide", "booking", "ritual", "contact",
    "unknown",
];
fn tags(input: &str) -> Option<Vec<&'static str>> {
    if input.chars().count() > 240 || input.chars().any(|c| c.is_numeric() || "@:/#".contains(c)) {
        return None;
    }
    let mut out = Vec::new();
    for (tag, forms) in [
        (
            "pilgrimage",
            &["умра", "умру", "умры", "umrah", "umra", "умрага"][..],
        ),
        (
            "package",
            &[
                "пакет",
                "пакеты",
                "тур",
                "программа",
                "пакета",
                "входит",
                "package",
                "packages",
                "included",
                "paket",
                "kiradi",
                "киради",
            ][..],
        ),
        (
            "cost",
            &[
                "стоимость",
                "цена",
                "сколько",
                "стоит",
                "цены",
                "cost",
                "price",
                "much",
                "narxi",
                "qancha",
                "нархи",
                "қанча",
            ][..],
        ),
        (
            "accommodation",
            &[
                "отель",
                "отели",
                "гостиница",
                "hotel",
                "hotels",
                "mehmonxona",
                "меҳмонхона",
            ][..],
        ),
        (
            "travel",
            &[
                "перелет",
                "перелёт",
                "авиа",
                "самолет",
                "рейсы",
                "flight",
                "flights",
                "parvoz",
                "парвоз",
            ][..],
        ),
        (
            "transport",
            &[
                "такси",
                "трансфер",
                "аэропорт",
                "airport",
                "transfer",
                "transport",
                "avtobus",
                "автобус",
            ][..],
        ),
        (
            "excursions",
            &[
                "гид",
                "гиды",
                "зиарат",
                "guide",
                "ziyarat",
                "ziyorat",
                "зиёрат",
            ][..],
        ),
        (
            "reservation",
            &[
                "привязать",
                "оформить",
                "забронировать",
                "бронирование",
                "book",
                "booking",
                "link",
                "bron",
                "брон",
            ][..],
        ),
        (
            "stages",
            &[
                "этапы",
                "обряды",
                "таваф",
                "stages",
                "ritual",
                "tawaf",
                "bosqichlari",
                "босқичлари",
            ][..],
        ),
        (
            "operator",
            &[
                "оператор",
                "позвонить",
                "менеджер",
                "human",
                "contact",
                "manager",
                "менежер",
                "xodim",
            ][..],
        ),
        (
            "personal",
            &[
                "мой",
                "моя",
                "мне",
                "мои",
                "my",
                "менинг",
                "mening",
                "сегодня",
                "today",
                "эртага",
                "bugun",
            ][..],
        ),
    ] {
        if input
            .split(|c: char| !c.is_alphabetic())
            .any(|w| forms.contains(&w))
        {
            out.push(tag)
        }
    }
    if out.is_empty() || out.contains(&"personal") || out.contains(&"operator") {
        None
    } else {
        Some(out)
    }
}
async fn label(env: &Env, input: &str) -> Option<String> {
    let tags = tags(input)?;
    let key = env.secret("GEMINI_API_KEY").ok()?.to_string();
    if key.trim().is_empty() {
        return None;
    }
    let body = json!({"systemInstruction":{"parts":[{"text":"Classify the Umrah inquiry from anonymous topic tags. Choose price for cost, service for general package, flights for air travel, guide for excursions, booking for reservation, ritual for basic stages. If unclear return unknown."}]},
 "contents":[{"role":"user","parts":[{"text":tags.join(", ")}]}],
 "generationConfig":{"temperature":0,"responseMimeType":"text/x.enum","responseSchema":{"type":"STRING","enum":LABELS}}});
    let headers = worker::Headers::new();
    headers.set("content-type", "application/json").ok()?;
    headers.set("x-goog-api-key", key.trim()).ok()?;
    let mut init = RequestInit::new();
    init.with_method(Method::Post)
        .with_headers(headers)
        .with_redirect(RequestRedirect::Error)
        .with_body(Some(s(&body.to_string())));
    let response = external_json(Request::new_with_init(URL, &init).ok()?, 5).await?;
    let topic = response["candidates"][0]["content"]["parts"][0]["text"]
        .as_str()?
        .trim();
    LABELS.contains(&topic).then(|| topic.to_owned())
}
pub(super) async fn answer(env: &Env, text: &str, lang: &str) -> Option<String> {
    let input = text.to_lowercase();
    let label = match input.trim_matches(|c: char| c.is_whitespace() || "!.?".contains(c)) {
        "привет"
        | "салам"
        | "здравствуйте"
        | "ассаламу алейкум"
        | "салом"
        | "salom"
        | "assalomu alaykum"
        | "hello"
        | "hi" => "greeting".to_owned(),
        "спасибо" | "thanks" | "thank you" | "rahmat" | "раҳмат" | "рахмат" => {
            "thanks".to_owned()
        }
        _ => label(env, &input).await?,
    };
    let messages=match label.as_str(){
 "greeting"=>["Чем помочь с умрой?","How can we help with your Umrah?","Umra bo‘yicha qanday yordam beramiz?","Умра бўйича қандай ёрдам берамиз?"],
 "thanks"=>["Рады помочь!","Happy to help!","Yordam berganimizdan xursandmiz!","Ёрдам берганимиздан хурсандмиз!"],
 "price"=>["Выберите даты, перелёт и отель в приложении. До бронирования вы увидите цену за человека и общую сумму.","Choose dates, flights and a hotel in the app to see per-person and total prices before booking.","Ilovada sana, reys va mehmonxonani tanlang. Bron qilishdan oldin jami va bir kishilik narxni ko‘rasiz.","Иловада сана, рейс ва меҳмонхонани танланг. Брон қилишдан олдин жами ва бир кишилик нархни кўрасиз."],
 "booking"=>["Для новой поездки нажмите «Подобрать умру». Уже есть бронь? Откройте её и выберите подключение Telegram.","Choose Plan Umrah to start. To link an existing booking, open it and choose Telegram.","Yangi safar uchun «Umra tanlash»ni bosing. Mavjud bronni ochib Telegramni ulang.","Янги сафар учун «Умра танлаш»ни босинг. Мавжуд бронни очиб Telegramни уланг."],
 "ritual"=>["Основные этапы умры — ихрам, таваф, са’й и укорачивание или сбривание волос. За личным советом обратитесь к гиду.","Umrah includes ihram, tawaf, sa’i and trimming or shaving the hair. Ask your guide about individual circumstances.","Umra bosqichlari — ehrom, tavof, sa’y va sochni qisqartirish yoki oldirish. Shaxsiy savollarni gidga bering.","Умра босқичлари — эҳром, тавоф, саъй ва сочни қисқартириш ёки олдириш. Шахсий саволларни гидга беринг."],
 "service"|"flights"|"hotels"|"transfer"|"guide"=>["В приложении выберите город вылета, даты и число участников. В карточке поездки можно проверить перелёт, отели, трансфер и включённые услуги.","Choose your departure city, dates and party size in the app. Review flights, hotels, transfer and included services in the trip details.","Ilovada shahar, sanalar va odamlar sonini tanlang. Safar tafsilotlarida reyslar, mehmonxonalar, transfer va xizmatlarni tekshiring.","Иловада шаҳар, саналар ва одамлар сонини танланг. Сафар тафсилотларида рейслар, меҳмонхоналар, трансфер ва хизматларни текширинг."],
 _=>return None
 };
    Some(
        messages[match lang {
            "ru" => 0,
            "uz" => 2,
            "uz_cyrl" => 3,
            _ => 1,
        }]
        .to_string(),
    )
}
