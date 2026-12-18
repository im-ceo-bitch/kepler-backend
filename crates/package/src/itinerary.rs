//! Canonical localized booking itinerary.
use super::*;
use chrono::{Duration, Timelike};
const COPY: &str = r#"{"ru":{"arrival":"Прилёт в Саудовскую Аравию","airportExit":"Паспортный контроль и багаж","transferHotel":"Трансфер в отель","checkIn":"Заселение в отель","rest":"Отдых после дороги","umrah":"Умра","umrahBody":"Ихрам · таваф · са’й","madinahZiyarat":"Зиярат в Медине","madinahBody":"Мечеть Пророка ﷺ и места зиярата","makkahZiyarat":"Зиярат в Мекке","makkahBody":"Исторические места Мекки","intercityMakkah":"Переезд в Мекку","intercityMadinah":"Переезд в Медину","checkout":"Выезд из отеля","airportTransfer":"Трансфер в аэропорт","flightHome":"Вылет домой","haramain":"Haramain · отель → вокзал → отель","road":"Междугородний трансфер","makkah":"Мекка","madinah":"Медина","jeddah":"Джидда"},"en":{"arrival":"Arrival in Saudi Arabia","airportExit":"Immigration and baggage","transferHotel":"Transfer to hotel","checkIn":"Hotel check-in","rest":"Rest after travel","umrah":"Umrah","umrahBody":"Ihram · tawaf · sa’i","madinahZiyarat":"Madinah ziyarat","madinahBody":"Prophet’s Mosque ﷺ and ziyarat sites","makkahZiyarat":"Makkah ziyarat","makkahBody":"Historic sites of Makkah","intercityMakkah":"Transfer to Makkah","intercityMadinah":"Transfer to Madinah","checkout":"Hotel check-out","airportTransfer":"Airport transfer","flightHome":"Flight home","haramain":"Haramain · hotel → station → hotel","road":"Intercity transfer","makkah":"Makkah","madinah":"Madinah","jeddah":"Jeddah"},"uz":{"arrival":"Saudiya Arabistoniga yetib kelish","airportExit":"Pasport nazorati va bagaj","transferHotel":"Mehmonxonaga transfer","checkIn":"Mehmonxonaga joylashish","rest":"Yo‘ldan keyin dam olish","umrah":"Umra","umrahBody":"Ihram · tavof · sa’y","madinahZiyarat":"Madina ziyorati","madinahBody":"Payg‘ambar masjidi ﷺ va ziyorat joylari","makkahZiyarat":"Makka ziyorati","makkahBody":"Makkadagi tarixiy joylar","intercityMakkah":"Makkaga yo‘l","intercityMadinah":"Madinaga yo‘l","checkout":"Mehmonxonadan chiqish","airportTransfer":"Aeroportga transfer","flightHome":"Uyga parvoz","haramain":"Haramain · mehmonxona → vokzal → mehmonxona","road":"Shaharlararo transfer","makkah":"Makka","madinah":"Madina","jeddah":"Jidda"},"tr":{"arrival":"Suudi Arabistan’a varış","airportExit":"Pasaport kontrolü ve bagaj teslimi","transferHotel":"Otele transfer","checkIn":"Otele giriş","rest":"Yolculuk sonrası dinlenme","umrah":"Umre","umrahBody":"İhram · tavaf · sa’y","madinahZiyarat":"Medine ziyaretleri","madinahBody":"Mescid-i Nebevî ﷺ ve ziyaret yerleri","makkahZiyarat":"Mekke ziyaretleri","makkahBody":"Mekke’nin tarihî yerleri","intercityMakkah":"Mekke’ye transfer","intercityMadinah":"Medine’ye transfer","checkout":"Otelden çıkış","airportTransfer":"Havalimanına transfer","flightHome":"Dönüş uçuşu","haramain":"Haremeyn · otel → istasyon → otel","road":"Şehirler arası transfer","makkah":"Mekke","madinah":"Medine","jeddah":"Cidde"},"ar":{"arrival":"الوصول إلى المملكة العربية السعودية","airportExit":"الجوازات واستلام الأمتعة","transferHotel":"الانتقال إلى الفندق","checkIn":"تسجيل الوصول إلى الفندق","rest":"الراحة بعد السفر","umrah":"العمرة","umrahBody":"الإحرام · الطواف · السعي","madinahZiyarat":"زيارة معالم المدينة المنورة","madinahBody":"المسجد النبوي ﷺ والمعالم التاريخية","makkahZiyarat":"زيارة معالم مكة المكرمة","makkahBody":"المعالم التاريخية في مكة المكرمة","intercityMakkah":"الانتقال إلى مكة المكرمة","intercityMadinah":"الانتقال إلى المدينة المنورة","checkout":"تسجيل المغادرة من الفندق","airportTransfer":"الانتقال إلى المطار","flightHome":"رحلة العودة","haramain":"قطار الحرمين · الفندق ← المحطة ← الفندق","road":"التنقل بين المدن","makkah":"مكة المكرمة","madinah":"المدينة المنورة","jeddah":"جدة"},"id":{"arrival":"Tiba di Arab Saudi","airportExit":"Pemeriksaan imigrasi dan pengambilan bagasi","transferHotel":"Transfer ke hotel","checkIn":"Check-in hotel","rest":"Istirahat setelah perjalanan","umrah":"Umrah","umrahBody":"Ihram · tawaf · sa’i","madinahZiyarat":"Ziarah di Madinah","madinahBody":"Masjid Nabawi ﷺ dan tempat ziarah","makkahZiyarat":"Ziarah di Makkah","makkahBody":"Tempat bersejarah di Makkah","intercityMakkah":"Perjalanan ke Makkah","intercityMadinah":"Perjalanan ke Madinah","checkout":"Check-out hotel","airportTransfer":"Transfer ke bandara","flightHome":"Penerbangan pulang","haramain":"Haramain · hotel → stasiun → hotel","road":"Transfer antarkota","makkah":"Makkah","madinah":"Madinah","jeddah":"Jeddah"},"uz-Cyrl":{"arrival":"Саудия Арабистонига етиб келиш","airportExit":"Паспорт назорати ва багаж","transferHotel":"Меҳмонхонага трансфер","checkIn":"Меҳмонхонага жойлашиш","rest":"Йўлдан кейин дам олиш","umrah":"Умра","umrahBody":"Иҳром · тавоф · саъй","madinahZiyarat":"Мадина зиёрати","madinahBody":"Пайғамбар масжиди ﷺ ва зиёрат жойлари","makkahZiyarat":"Макка зиёрати","makkahBody":"Маккадаги тарихий жойлар","intercityMakkah":"Маккага йўл","intercityMadinah":"Мадинага йўл","checkout":"Меҳмонхонадан чиқиш","airportTransfer":"Аэропортга трансфер","flightHome":"Уйга парвоз","haramain":"Haramain · меҳмонхона → вокзал → меҳмонхона","road":"Шаҳарлараро трансфер","makkah":"Макка","madinah":"Мадина","jeddah":"Жидда"}}"#;
type Time = DateTime<FixedOffset>;
fn at(day: NaiveDate, h: u32, m: u32) -> Time {
    day.and_hms_opt(h, m, 0)
        .unwrap()
        .and_local_timezone(FixedOffset::east_opt(10800).unwrap())
        .unwrap()
}
fn plus(t: Time, m: i64) -> Time {
    t + Duration::minutes(m)
}
fn minute(t: Time) -> u32 {
    let t = saudi(t);
    t.hour() * 60 + t.minute()
}
fn local(t: Time) -> NaiveDate {
    saudi(t).date_naive()
}
fn comfortable(t: Time) -> Time {
    let c = plus(t, 180);
    let d = local(c);
    match minute(c) {
        0..=419 => at(d, 9, 0),
        420..=1080 => c,
        1081..=1260 => at(d, 22, 0),
        _ => at(d.succ_opt().unwrap(), 9, 0),
    }
}
fn half(t: Time) -> Time {
    let p = saudi(t);
    let m = p.minute();
    if m == 0 {
        at(local(t), p.hour(), 0)
    } else if m <= 30 {
        at(local(t), p.hour(), 30)
    } else {
        let p = saudi(plus(t, (60 - m) as i64));
        at(p.date_naive(), p.hour(), 0)
    }
}
fn fit(t: Time, b: Option<Time>, rest: i64) -> Option<Time> {
    let earliest = half(plus(t, rest));
    let preferred = at(local(t).succ_opt()?, 9, 0).max(earliest);
    if b.is_none_or(|b| plus(preferred, 180) <= b) {
        Some(preferred)
    } else if b.is_some_and(|b| plus(earliest, 180) <= b) {
        Some(earliest)
    } else {
        None
    }
}
fn event(
    id: &str,
    suffix: &str,
    kind: &str,
    t: Time,
    end: Option<Time>,
    title: &str,
    subtitle: &str,
    icon: &str,
    location: &str,
) -> Value {
    json!({"id":format!("{id}-{suffix}"),"bookingID":id,"dateLocal":local(t).to_string(),"sortOrder":minute(t),"title":title,"subtitle":subtitle,"icon":icon,"location":location,"notes":"","createdAt":"","updatedAt":"","timeLocal":saudi(t).format("%H:%M").to_string(),"endTimeLocal":end.map(|e|saudi(e).format("%H:%M").to_string()),"kind":kind})
}
fn scalar(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        _ => v.to_string(),
    }
}
fn coalesce(a: &Value, b: &Value) -> String {
    scalar(if a.is_null() { b } else { a })
}
fn schedule(booking: &Value) -> Value {
    let tr = &booking["generatorTrace"];
    let o = &tr["outbound"];
    let i = &tr["inbound"];
    let r = &booking["route"];
    if instant(text(o, "departureAt")).is_none() || instant(text(o, "arrivalAt")).is_none() {
        return Value::Null;
    }
    let out = json!({"origin":coalesce(&o["origin"],&r["originCode"]),"destination":coalesce(&o["destination"],&r["outboundDestination"]),"departureAt":o["departureAt"],"arrivalAt":o["arrivalAt"]});
    let back = if instant(text(i, "departureAt")).is_some()
        && instant(text(i, "arrivalAt")).is_some()
    {
        json!({"origin":coalesce(&i["origin"],&r["returnOrigin"]),"destination":coalesce(&i["destination"],&r["originCode"]),"departureAt":i["departureAt"],"arrivalAt":i["arrivalAt"]})
    } else {
        Value::Null
    };
    json!({"outbound":out,"inbound":back})
}
fn nights(v: &Value, default: i64) -> i64 {
    v.as_i64()
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        .unwrap_or(default)
        .clamp(0, 90)
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}
pub fn build(
    id: &str,
    booking: &Value,
    lang: &str,
    today: NaiveDate,
) -> Result<Value, &'static str> {
    let lang = lang.trim().to_lowercase();
    let l = if lang.starts_with("uz-cyrl") || lang.starts_with("uz_cyrl") {
        "uz-Cyrl"
    } else {
        lang.split(['-', '_']).next().unwrap_or("ru")
    };
    let copies: Value = serde_json::from_str(COPY).map_err(|_| "ITINERARY_PLAN_FAILED")?;
    let cp = if copies[l].is_object() {
        &copies[l]
    } else {
        &copies["ru"]
    };
    let c = |k: &str| text(cp, k);
    let city = |k: &str| c(if k == "Makkah" { "makkah" } else { "madinah" });
    let hotel =
        |k: &str| scalar(&booking["hotelNames"][if k == "Makkah" { "makkah" } else { "madinah" }]);
    let s = schedule(booking);
    let m = nights(&booking["stay"]["makkahNights"], 1).max(1);
    let d = nights(&booking["stay"]["madinahNights"], 0);
    let both = if booking["input"]["includeMadinah"].is_null() {
        d > 0
    } else {
        truth(&booking["input"]["includeMadinah"])
    };
    let policy = if booking["stayPolicy"] == "hotelFirst" {
        "hotelFirst"
    } else {
        "balanced"
    };
    let plan = stay_plan(
        &json!({"includeMadinah":both,"requestedMakkahNights":m,"requestedMadinahNights":d,"stayPolicy":policy,"schedule":s}),
        today,
    )?;
    let mut items = Vec::new();
    let o = &s["outbound"];
    let i = &s["inbound"];
    let Some(arr) = instant(text(o, "arrivalAt")) else {
        return Ok(json!({"stayPlan":plan,"items":items}));
    };
    if i.is_null() && booking["input"]["flightTripType"] != "oneWay" {
        return Ok(json!({"stayPlan":plan,"items":items}));
    }
    let first = text(&plan, "firstCity");
    let last = text(&plan, "lastCity");
    let exit = plus(arr, 120);
    let arrive = plus(exit, transfer(text(o, "destination"), first));
    items.push(event(
        id,
        "arrival",
        "arrival",
        arr,
        None,
        c("arrival"),
        &format!("{} → {}", text(o, "origin"), text(o, "destination")),
        "airplane.arrival",
        city(first),
    ));
    items.push(event(
        id,
        "airport-exit",
        "airportExit",
        arr,
        Some(exit),
        c("airportExit"),
        "120 min",
        "suitcase.fill",
        city(first),
    ));
    items.push(event(
        id,
        "hotel-transfer",
        "hotelTransfer",
        exit,
        Some(arrive),
        c("transferHotel"),
        &hotel(first),
        "car.fill",
        city(first),
    ));
    let check = if (720..900).contains(&minute(arrive)) {
        at(local(arrive), 15, 0)
    } else {
        arrive
    };
    items.push(event(
        id,
        "first-checkin",
        "hotelCheckIn",
        check,
        None,
        c("checkIn"),
        &hotel(first),
        "building.2.fill",
        city(first),
    ));
    let mut mi = (first == "Makkah").then_some(check);
    let mut di = (first == "Madinah").then_some(check);
    let mut inter = None;
    if both && plan["madinahNights"].as_i64().unwrap_or(0) > 0 {
        if let Some(switch) = day(text(
            &plan,
            if first == "Madinah" {
                "madinahCheckOut"
            } else {
                "makkahCheckOut"
            },
        )) {
            let ch = at(switch, 11, 0);
            let start = at(switch, 11, 30);
            inter = Some(start);
            items.push(event(
                id,
                "first-checkout",
                "hotelCheckOut",
                ch,
                None,
                c("checkout"),
                &hotel(first),
                "door.left.hand.open",
                city(first),
            ));
            let train = booking["includedServices"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == "haramainTrain"));
            let end = plus(start, if train { 210 } else { 300 });
            let second = opposite(first);
            items.push(event(
                id,
                "intercity",
                "intercityTransfer",
                start,
                Some(end),
                c(if second == "Makkah" {
                    "intercityMakkah"
                } else {
                    "intercityMadinah"
                }),
                c(if train { "haramain" } else { "road" }),
                if train { "tram.fill" } else { "car.fill" },
                city(second),
            ));
            let check = if minute(end) < 900 {
                at(local(end), 15, 0)
            } else {
                end
            };
            items.push(event(
                id,
                "second-checkin",
                "hotelCheckIn",
                check,
                None,
                c("checkIn"),
                &hotel(second),
                "building.2.fill",
                city(second),
            ));
            if second == "Makkah" {
                mi = Some(check)
            } else {
                di = Some(check)
            }
        }
    }
    let dep = instant(text(i, "departureAt"));
    let final_start = dep.map(|t| plus(t, -(180 + transfer(text(i, "origin"), last))));
    if let Some(check) = mi {
        let start = comfortable(check);
        let end = plus(start, 210);
        items.push(event(
            id,
            "umrah",
            "umrah",
            start,
            Some(end),
            c("umrah"),
            c("umrahBody"),
            "moon.stars.fill",
            c("makkah"),
        ));
        if booking["customization"]["ziyaratMakkah"] != false {
            let bound = if first == "Makkah" {
                inter.or(final_start)
            } else {
                final_start
            };
            if let Some(start) = fit(end, bound, 480) {
                items.push(event(
                    id,
                    "makkah-ziyarat",
                    "makkahZiyarat",
                    start,
                    Some(plus(start, 180)),
                    c("makkahZiyarat"),
                    c("makkahBody"),
                    "building.columns.fill",
                    c("makkah"),
                ));
            }
        }
    }
    if let Some(check) = di {
        if booking["customization"]["ziyaratMadinah"] != false {
            let bound = if first == "Madinah" {
                inter.or(final_start)
            } else {
                final_start
            };
            if let Some(start) = fit(check, bound, 360) {
                items.push(event(
                    id,
                    "madinah-ziyarat",
                    "madinahZiyarat",
                    start,
                    Some(plus(start, 180)),
                    c("madinahZiyarat"),
                    c("madinahBody"),
                    "building.columns.fill",
                    c("madinah"),
                ));
            }
        }
    }
    if let (Some(dep), Some(start)) = (dep, final_start) {
        let checkout = plus(start, -30).min(at(local(start), 12, 0));
        let airport = if i["origin"] == "MED" {
            c("madinah")
        } else {
            c("jeddah")
        };
        items.push(event(
            id,
            "checkout",
            "hotelCheckOut",
            checkout,
            None,
            c("checkout"),
            &hotel(last),
            "door.left.hand.open",
            city(last),
        ));
        items.push(event(
            id,
            "airport-transfer",
            "airportTransfer",
            start,
            Some(plus(start, transfer(text(i, "origin"), last))),
            c("airportTransfer"),
            &format!("{} → {}", city(last), text(i, "origin")),
            "car.fill",
            airport,
        ));
        items.push(event(
            id,
            "flight-home",
            "flightHome",
            dep,
            None,
            c("flightHome"),
            &format!("{} → {}", text(i, "origin"), text(i, "destination")),
            "airplane.departure",
            airport,
        ));
    }
    items.sort_by(|a, b| {
        a["dateLocal"]
            .as_str()
            .cmp(&b["dateLocal"].as_str())
            .then_with(|| a["sortOrder"].as_u64().cmp(&b["sortOrder"].as_u64()))
    });
    Ok(json!({"stayPlan":plan,"items":items}))
}
