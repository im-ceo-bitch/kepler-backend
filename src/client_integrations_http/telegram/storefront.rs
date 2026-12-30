//! Mini App commerce. Only computed room/flight facts enter a quote, never a client price.
use super::*;
use chrono::{Duration, NaiveDate};
use kepler_identity::client_care::valid_key;
use kepler_pricing::booking_quote::airport_day;

pub(super) const ORIGINS: [&str; 10] = [
    "TAS", "FEG", "NMA", "AZN", "SKD", "BHK", "KSQ", "TMJ", "UGC", "NCU",
];

pub(super) fn seal_draft_key(env: &Env) -> Result<[u8; 32]> {
    key(env).ok_or_else(|| worker::Error::RustError("mini credentials unavailable".to_owned()))
}
pub(super) async fn seal_draft(env: &Env, v: &Value) -> Result<Value> {
    let iv =
        random::<12>().ok_or_else(|| worker::Error::RustError("entropy unavailable".into()))?;
    let bytes = gcm(
        &seal_draft_key(env)?,
        "",
        &iv,
        v.to_string().as_bytes(),
        true,
    )
    .await
    .ok_or_else(|| worker::Error::RustError("draft encryption unavailable".into()))?;
    Ok(json!({"iv":encode_url(&iv),"ciphertext":encode_url(&bytes)}))
}
pub(super) async fn read_draft(env: &Env, d: &Value) -> Option<Value> {
    let raw = field(d, "ciphertext");
    if raw.is_empty()
        || raw.len() > 150000
        || !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    let iv = decode_url(field(d, "iv"))?;
    let bin = decode(
        &(raw.replace('-', "+").replace('_', "/") + &"=".repeat((4 - raw.len() % 4) % 4)),
        112500,
    )?;
    let bytes = gcm(&key(env)?, "", &iv, &bin, false).await?;
    serde_json::from_slice(&bytes).ok()
}

struct Session<'a> {
    env: &'a Env,
    user: &'a Value,
    origin: String,
    ip: String,
    local: bool,
}
impl Session<'_> {
    async fn call(&self, path: &str, data: Option<Value>, proof: &str) -> Result<Response> {
        let mut init = RequestInit::new();
        let headers = worker::Headers::new();
        if !self.ip.is_empty() {
            headers.set("cf-connecting-ip", &self.ip)?
        }
        if !proof.is_empty() {
            headers.set("x-booking-token", proof)?
        }
        if let Some(v) = data {
            headers.set("content-type", "application/json")?;
            init.with_body(Some(s(&v.to_string())))
                .with_method(Method::Post);
        }
        init.with_headers(headers)
            .with_redirect(RequestRedirect::Manual);
        let req = Request::new_with_init(&format!("{}{path}", self.origin), &init)?;
        let p = req.path();
        match p.as_str() {
            "/api/storefront/packages" => {
                crate::storefront_packages_http::dispatch(req, self.env).await
            }
            "/api/package/flights/recommendations" => {
                crate::flight_http::recommendations(&req, self.env).await
            }
            "/api/package/flights/recommendations/resolve" => {
                crate::flight_catalog_http::dispatch(req, self.env).await
            }
            "/api/package/smart/plan" => crate::package_http::dispatch(req, self.env).await,
            "/api/package/quote" => crate::quote_http::dispatch(req, self.env).await,
            "/api/bookings" => crate::client_booking_http::dispatch(req, self.env).await,
            "/api/package/booking-contact/recover" => {
                crate::booking_recovery_http::dispatch(req, self.env).await
            }
            _ if crate::quote_gateway_http::is_path(&p) => {
                crate::quote_gateway_http::dispatch(req, self.env).await
            }
            _ if crate::guest_contact_http::is_path(&p) => {
                crate::guest_contact_http::dispatch(req, self.env).await
            }
            _ if crate::hotel_http::is_path(&p) => crate::hotel_http::dispatch(req, self.env).await,
            _ => fail(404, "NOT_FOUND"),
        }
    }

    async fn hotel(
        &self,
        v: &Value,
        madinah: bool,
        guests: u64,
        count: u64,
    ) -> Result<Option<Value>> {
        let id = field(v, "hotelId");
        let rid = field(v, "roomId");
        if !valid_key(id) || rid.is_empty() || rid.len() > 220 {
            return Ok(None);
        }
        let detail = self
            .call(&format!("/api/catalog/hotels/{id}"), None, "")
            .await?
            .json::<Value>()
            .await?;
        let rooms = self
            .call(
                &format!("/api/package/hotel/{id}/room-categories"),
                None,
                "",
            )
            .await?
            .json::<Value>()
            .await?;
        let model = &detail["hotel"];
        let city = field(model, "city")
            .to_ascii_lowercase()
            .replace([' ', '-'], "");
        if !(if madinah {
            ["medina", "madinah", "madina", "medinah"]
                .iter()
                .any(|c| city.contains(c))
        } else {
            ["makkah", "mecca"].iter().any(|c| city.contains(c))
        }) {
            return Ok(None);
        }
        let Some(r) = rooms["categories"]
            .as_array()
            .and_then(|a| a.iter().find(|r| r["id"] == rid))
        else {
            return Ok(None);
        };
        if r["maxGuests"].as_f64().unwrap_or(0.) * (count as f64) < guests as f64 {
            return Ok(None);
        }
        let stars = model["stars"]
            .as_f64()
            .or_else(|| model["starRating"].as_f64())
            .unwrap_or(3.)
            .clamp(1., 5.) as u64;
        Ok(Some(
            json!({"hotelId":id,"roomId":rid,"name":model["name"],"stars":stars,"roomName":r["displayName"]}),
        ))
    }

    async fn quote(&self, b: &Value) -> Result<Response> {
        let tr = &b["travelers"];
        let Some([a, c, i, r]) = party(tr) else {
            return fail(400, "INVALID_TRAVELERS");
        };
        let count = a + c + i;
        let travelers = json!({"adults":a,"children":c,"infants":i,"rooms":r});
        let city = field(b, "origin");
        let both = b["both"] == true;
        let first = if both && b["firstCity"] == "MED" {
            "MED"
        } else {
            "JED"
        };
        let back = if both && first == "JED" { "MED" } else { "JED" };
        let sel = &b["selection"];
        let mut query = json!({"origin":city,"returnDestination":city,"outboundDestination":first,"returnOrigin":back,"travelerCount":count});
        let complete = field(sel, "completeID");
        let outbound = field(sel, "outboundID");
        let inbound = field(sel, "returnID");
        match (complete.is_empty(), outbound.is_empty(), inbound.is_empty()) {
            (false, true, true) => query["completeID"] = json!(complete),
            (true, false, false) => {
                query["outboundID"] = json!(outbound);
                query["returnID"] = json!(inbound)
            }
            _ => return fail(400, "INVALID_FLIGHT_SELECTION"),
        }
        let mut response = self
            .call(
                "/api/package/flights/recommendations/resolve",
                Some(query),
                "",
            )
            .await?;
        if response.status_code() != 200 {
            return Ok(response);
        }
        let route = response.json::<Value>().await?;
        let o = &route["outbound"];
        let j = &route["inbound"];
        if o["origin"] != city
            || o["destination"] != first
            || j["origin"] != back
            || j["destination"] != city
        {
            return fail(409, "INVALID_FLIGHT_ROUTE");
        }
        let departure = |v: &Value, k: &str, airport: &str| {
            airport_day(field(v, k), airport)?.parse::<NaiveDate>().ok()
        };
        let (Some(start), Some(arrival), Some(end)) = (
            departure(o, "departureAt", city),
            departure(o, "arrivalAt", first),
            departure(j, "departureAt", back),
        ) else {
            return fail(409, "INVALID_STAY");
        };
        let n = (end - arrival).num_days();
        let now = quote::clock()?.0;
        if n > 30 || n < if both { 2 } else { 1 } || start < (now + Duration::hours(5)).date_naive()
        {
            return fail(400, "INVALID_STAY");
        }
        let Some(m) = self.hotel(&b["makkah"], false, count, r).await? else {
            return fail(409, "INVALID_MAKKAH_ROOM");
        };
        let second = if both {
            let Some(h) = self.hotel(&b["madinah"], true, count, r).await? else {
                return fail(409, "INVALID_MADINAH_ROOM");
            };
            h
        } else {
            Value::Null
        };
        let meals = json!({"makkahLunch":b["meals"]["makkahLunch"]==true,"makkahDinner":b["meals"]["makkahDinner"]==true,"madinahDinner":both&&b["meals"]["madinahDinner"]==true});
        let vehicle = field(b, "transferVehicle");
        if !matches!(vehicle, "malibu" | "carnival" | "yukon") {
            return fail(400, "INVALID_TRANSFER_VEHICLE");
        }
        let nights = if both {
            (n - 1).min((3 * n + 4) / 5)
        } else {
            n
        };
        let mut hotels =
            json!({"makkah":{"hotelId":m["hotelId"],"roomId":m["roomId"],"nights":nights}});
        if both {
            hotels["madinah"] =
                json!({"hotelId":second["hotelId"],"roomId":second["roomId"],"nights":n-nights})
        }
        let tier = match m["stars"].as_u64().unwrap_or(3) {
            5 => "luxury",
            3 | 4 => "standard",
            _ => "economy",
        };
        let itinerary = &route["providerItineraryID"];
        let request = json!({"tier":tier,"tripType":"roundTrip","includeMadinah":both,"travelers":travelers,"meals":meals,"transferVehicle":vehicle,
        "haramain":{"enabled":false},"flight":{"providerItineraryId":itinerary,"cabinClass":"economy","infantsInSeat":i,"infantsOnLap":0,
        "legs":[{"origin":city,"destination":first,"departureDate":start.to_string()},{"origin":back,"destination":city,"departureDate":end.to_string()}]},"hotels":hotels});
        let mut response = self.call("/api/package/quote", Some(request), "").await?;
        if response.status_code() != 200 {
            return Ok(response);
        }
        let result = response.json::<Value>().await?;
        let q = &result["quote"];
        if q["bookingAllowed"] == false
            || q["currency"] != "USD"
            || field(q, "quoteProof").is_empty()
            || q["totalPackagePrice"].as_f64().unwrap_or(0.) <= 0.
            || q["pricePerPerson"].as_f64().unwrap_or(0.) <= 0.
            || !q["stayPlan"].is_object()
        {
            return fail(409, "QUOTE_NOT_BOOKABLE");
        }
        let tier = q["resolvedTier"].as_str().unwrap_or(tier);
        let hotel_trace = |v: &Value, city: &str| {
            let mut x = v.clone();
            x["hotelName"] = v["name"].clone();
            x["city"] = json!(city);
            x
        };
        let trace_leg = |v: &Value| {
            let mut x = v.clone();
            x["candidateId"] = itinerary.clone();
            x["flightNumbers"] = x["flightNumber"].clone();
            x["source"] = json!("iumrah Published");
            x["stops"] = json!(0);
            x["segments"] = json!([v]);
            x["connectionAirports"] = json!([]);
            x
        };
        let trace = json!({"quoteId":q["quoteId"],"providerItineraryId":itinerary,"outbound":trace_leg(o),"inbound":trace_leg(j),"makkahHotel":hotel_trace(&m,"Makkah"),
        "madinahHotel":if both{hotel_trace(&second,"Madinah")}else{Value::Null},"transferVehicle":vehicle,"meals":meals});
        let food = meals
            .as_object()
            .is_some_and(|v| v.values().any(|setting| setting == true));
        let mut services = vec![
            "flight",
            "makkahHotel",
            "visa",
            "transfer",
            "accompaniment",
            "ziyaratMakkah",
            "care",
        ];
        if both {
            services.extend(["madinahHotel", "ziyaratMadinah"])
        }
        if food {
            services.push("meals")
        }
        let booking = json!({"planId":tier,"totalUsd":q["totalPackagePrice"],"perPilgrimUsd":q["pricePerPerson"],
        "input":{"from":city,"originCode":city,"arrivalAirportCode":first,"startDate":start.to_string(),"endDate":end.to_string(),"travelers":travelers,
        "flexibleDays":0,"hotelPreference":m["stars"].to_string(),"includeMadinah":both,"cabinClass":"economy","preferredPlan":tier,"flightTripType":"roundTrip"},
        "route":{"originCode":city,"outboundDestination":first,"returnOrigin":back},"stay":q["stayPlan"],"stayPolicy":"balanced",
        "selection":{"flightId":itinerary,"makkahRoomId":m["roomId"],"madinahRoomId":second["roomId"],"makkahHotelId":m["hotelId"],"madinahHotelId":second["hotelId"]},
        "customization":{"accompaniment":true,"guideMeetingPoint":"airport","ziyaratMakkah":true,"ziyaratMadinah":both,"meals":food,"esim":false},
        "includedServices":services,"hotelNames":{"makkah":m["name"],"madinah":field(&second,"name")},
        "flight":format!("{} {} {} {}",field(o,"airline"),field(o,"flightNumber"),field(j,"airline"),field(j,"flightNumber")),"generatorTrace":trace});
        let Some(request) = crate::active_sale_crypto::uuid() else {
            return fail(503, "ENTROPY_UNAVAILABLE");
        };
        let draft=seal_draft(self.env,&json!({"type":"mini-quote-v1","owner":self.user["id"],"expires":now.timestamp_millis()+840000,
        "requestID":request,"booking":booking,"quoteProof":q["quoteProof"]})).await?;
        Response::from_json(
            &json!({"ok":true,"draft":draft,"quote":{"total":q["totalPackagePrice"],"perPerson":q["pricePerPerson"],"currency":"USD","estimated":q["isEstimated"],
        "stay":q["stayPlan"],"hotels":{"makkah":m,"madinah":second},"outbound":o,"inbound":j,"transferVehicle":vehicle,"meals":meals}}),
        )
    }

    async fn link(&self, id: &str, token: &str, lang: &str) -> Result<Option<String>> {
        if !quote::valid_booking_id(id) || !(24..=128).contains(&token.len()) {
            return Ok(None);
        }
        let stored = format!("b:{token}");
        let store = Storage::new(self.env);
        if !valid(&store, id, &stored).await? {
            return Ok(None);
        }
        let mut r = handle(self.env, &store, id, true, &stored, lang, self.local).await?;
        if r.status_code() != 200 {
            return Ok(None);
        }
        Ok(r.json::<Value>().await?["linkUrl"]
            .as_str()
            .map(str::to_owned))
    }

    async fn connect(&self, id: &str, token: &str, language: &str) -> Result<bool> {
        let db = self.env.d1("BOOKINGS_DB")?;
        let uid = self.user["id"].to_string();
        let name = field(self.user, "username")
            .chars()
            .take(64)
            .collect::<String>();
        let now = quote::clock()?.1;
        let Some(iv) = random::<12>() else {
            return Ok(false);
        };
        let Some(enc) = gcm(
            &seal_draft_key(self.env)?,
            "",
            &iv,
            format!("b:{token}").as_bytes(),
            true,
        )
        .await
        else {
            return Ok(false);
        };
        let r=db.batch(vec![
        db.prepare("INSERT OR IGNORE INTO booking_telegram_subscriptions(booking_id,telegram_id,telegram_name,connected_at)
            SELECT id,?2,?3,?4 FROM bookings WHERE id=?1 AND access_token_hash=?5").bind(&[s(id),s(&uid),s(&name),s(&now),s(&sha256_hex(token))])?,
        db.prepare("INSERT OR IGNORE INTO telegram_mini_credentials(booking_id,telegram_user_id,chat_id,booking_token_ciphertext,booking_token_iv,language,updated_at)
            SELECT ?1,?2,?2,?3,?4,?5,?6 WHERE EXISTS(SELECT 1 FROM booking_telegram_subscriptions WHERE booking_id=?1 AND telegram_id=?2 AND disabled_at IS NULL)")
            .bind(&[s(id),s(&uid),s(&encode_url(&enc)),s(&encode_url(&iv)),s(locale(language)),s(&now)])?,
        db.prepare("INSERT OR IGNORE INTO booking_telegram_outbox(booking_id,status,created_at)
            SELECT b.id,b.status,?3 FROM bookings b JOIN telegram_mini_active a ON a.booking_id=b.id WHERE b.id=?1 AND a.telegram_user_id=?2")
            .bind(&[s(id),s(&uid),s(&now)])?,
        db.prepare("SELECT booking_id FROM telegram_mini_active WHERE booking_id=? AND telegram_user_id=?").bind(&[s(id),s(&uid)])?
    ]).await?;
        Ok(!r[3].results::<Value>()?.is_empty())
    }

    async fn checkout(&self, b: &Value, lang: &str) -> Result<Response> {
        let Some(mut d) = read_draft(self.env, &b["draft"]).await else {
            return fail(400, "INVALID_DRAFT");
        };
        let now = quote::clock()?.0;
        if d["type"] != "mini-quote-v1"
            || d["owner"] != self.user["id"]
            || d["expires"].as_i64().unwrap_or(0) <= now.timestamp_millis()
        {
            return fail(409, "DRAFT_EXPIRED");
        }
        let first = field(b, "firstName").trim();
        let last = field(b, "lastName").trim();
        let phone = field(b, "phone").trim();
        let email = field(b, "email").trim().to_lowercase();
        let channel = field(b, "channel");
        let proof = field(b, "verificationToken");
        if first.is_empty()
            || last.is_empty()
            || first.chars().count() > 120
            || last.chars().count() > 120
            || !phone.strip_prefix('+').is_some_and(|v| {
                (7..=15).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_digit())
            })
            || !email
                .split_once('@')
                .is_some_and(|(a, b)| !a.is_empty() && b.contains('.') && !b.contains('@'))
            || email.len() > 180
            || email.contains(char::is_whitespace)
            || !matches!(channel, "email" | "sms")
            || !b["consent"].is_boolean()
            || !kepler_package::guest::proof(proof)
        {
            return fail(400, "INVALID_CONTACT");
        }
        let consent = b["consent"] == true;
        let request = field(&d, "requestID").to_owned();
        if !uuid(&request) {
            return fail(400, "INVALID_DRAFT");
        }
        let fingerprint = sha256_hex(
            &json!([first, last, phone, email, channel, proof, lang, consent]).to_string(),
        );
        let db = self.env.d1("BOOKINGS_DB")?;
        db.prepare("CREATE TABLE IF NOT EXISTS telegram_mini_checkout_attempts(request_id TEXT PRIMARY KEY,user_id INTEGER NOT NULL,fingerprint TEXT NOT NULL,expires_at TEXT NOT NULL,result_json TEXT)").run().await?;
        let uid = self.user["id"].to_string();
        let expiry = (now + Duration::days(1)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let a=db.batch(vec![
        db.prepare("DELETE FROM telegram_mini_checkout_attempts WHERE expires_at<?").bind(&[s(&quote::clock()?.1)])?,
        db.prepare("INSERT OR IGNORE INTO telegram_mini_checkout_attempts(request_id,user_id,fingerprint,expires_at) VALUES(?,?,?,?)")
            .bind(&[s(&request),s(&uid),s(&fingerprint),s(&expiry)])?,
        db.prepare("SELECT result_json FROM telegram_mini_checkout_attempts WHERE request_id=? AND user_id=? AND fingerprint=?").bind(&[s(&request),s(&uid),s(&fingerprint)])?
    ]).await?;
        let Some(row) = a[2].results::<Value>()?.into_iter().next() else {
            return fail(409, "CHECKOUT_ALREADY_STARTED");
        };
        if let Ok(v) = serde_json::from_str::<Value>(field(&row, "result_json")) {
            return Response::from_json(&v);
        }
        d["booking"]["pilgrimProfile"] = json!({"firstName":first,"lastName":last,"phone":phone,"email":email,"telegram":field(self.user,"username")});
        let mut r=self.call("/api/bookings",Some(json!({"booking":d["booking"],"quoteProof":d["quoteProof"],"lang":lang,
        "notificationIntent":{"event":"booking_created","requestID":request,"contactChannel":channel,
        "contact":if channel=="email"{&email}else{phone},"verificationToken":proof}})),"").await?;
        if !(200..300).contains(&r.status_code()) {
            return safe_error(&mut r).await;
        }
        let x = r.json::<Value>().await?;
        let id = field(&x["booking"], "id");
        let token = field(&x, "accessToken");
        if !quote::valid_booking_id(id) || !(24..=128).contains(&token.len()) {
            return fail(502, "BOOKING_RESPONSE_INVALID");
        }
        let linked = consent && self.connect(id, token, lang).await.unwrap_or(false);
        let report = self
            .call(
                &format!("/api/package/quote/commit/{id}"),
                Some(json!({"quoteProof":d["quoteProof"]})),
                token,
            )
            .await
            .is_ok_and(|r| r.status_code() == 200);
        let mut response = json!({"ok":true,"bookingId":id,"bookingNumber":x["trip"]["bookingDisplayNumber"],"identityReady":x["identityReady"]==true,"linked":linked,"linkUrl":null,"reportSaved":report});
        db.prepare("UPDATE telegram_mini_checkout_attempts SET result_json=? WHERE request_id=? AND user_id=? AND fingerprint=? AND result_json IS NULL")
      .bind(&[s(&response.to_string()),s(&request),s(&uid),s(&fingerprint)])?.run().await?;
        if consent && !linked {
            response["linkUrl"] = json!(self.link(id, token, lang).await.unwrap_or_default())
        }
        Response::from_json(&response)
    }
}

async fn safe_error(r: &mut Response) -> Result<Response> {
    let status = r.status_code();
    let err = r.json::<Value>().await.unwrap_or_default();
    let code = field(&err, "error");
    fail(
        if (400..600).contains(&status) {
            status
        } else {
            502
        },
        if !code.is_empty()
            && code.len() <= 90
            && code
                .bytes()
                .all(|v| v.is_ascii_uppercase() || v == b'_' || v.is_ascii_digit())
        {
            code
        } else {
            "SERVICE_UNAVAILABLE"
        },
    )
}

fn party(t: &Value) -> Option<[u64; 4]> {
    let a = t["adults"].as_u64()?;
    let c = t["children"].as_u64()?;
    let i = t["infants"].as_u64()?;
    let r = t["rooms"].as_u64()?;
    ((1..=9).contains(&a) && c <= 8 && i <= a && a + c + i <= 9 && (1..=9).contains(&r))
        .then_some([a, c, i, r])
}

pub(super) async fn dispatch(
    req: &Request,
    env: &Env,
    user: &Value,
    b: &Value,
    local: bool,
) -> Result<Response> {
    let session = Session {
        env,
        user,
        origin: req.url()?.origin().ascii_serialization(),
        ip: req.headers().get("cf-connecting-ip")?.unwrap_or_default(),
        local,
    };
    let action = field(b, "action");
    let origin = field(b, "origin");
    let lang = locale(field(b, "locale")).replace('_', "-");
    if matches!(action, "packages" | "flights" | "smart" | "quote") && !ORIGINS.contains(&origin) {
        return fail(400, "INVALID_ORIGIN");
    }
    match action {
        "packages" => {
            session
                .call(
                    &format!(
                        "/api/storefront/packages?mode=flight-first&limit=30&origins={origin}"
                    ),
                    None,
                    "",
                )
                .await
        }
        "flights" | "smart" => {
            let m = field(b, "month");
            let now = (quote::clock()?.0 + Duration::hours(5)).date_naive();
            let Ok(start) = format!("{m}-01").parse::<NaiveDate>() else {
                return fail(400, "INVALID_SMART_REQUEST");
            };
            let days = b["durationDays"].as_i64().unwrap_or(0);
            if m.len() != 7
                || m < &now.to_string()[..7]
                || start > now + Duration::days(365)
                || !matches!(days, 3 | 7 | 10 | 14 | 20 | 25)
                || !b["both"].is_boolean()
                || !matches!(field(b, "firstCity"), "JED" | "MED")
            {
                return fail(400, "INVALID_SMART_REQUEST");
            }
            if action == "smart" {
                return session.call("/api/package/smart/plan",Some(json!({"origin":origin,"month":m,"both":b["both"],"durationDays":days,"firstCity":b["firstCity"],"source":"published"})),"").await;
            }
            let end = start
                .checked_add_months(chrono::Months::new(1))
                .unwrap_or(start)
                + Duration::days(days + 4);
            session.call(&format!("/api/package/flights/recommendations?umrah_origin={origin}&from={start}&to={end}&limit=500"),None,"").await
        }
        "hotels" => {
            let city = field(b, "city");
            if !matches!(city, "Makkah" | "Madinah") {
                return fail(400, "INVALID_CITY");
            }
            session
                .call(&format!("/api/catalog/hotels?city={city}"), None, "")
                .await
        }
        "rooms" | "hotel" => {
            let id = field(b, "hotelId");
            if !valid_key(id) || matches!(id, "client" | "team") {
                return fail(400, "INVALID_HOTEL");
            }
            session
                .call(
                    &if action == "hotel" {
                        format!("/api/catalog/hotels/{id}")
                    } else {
                        format!("/api/package/hotel/{id}/room-categories")
                    },
                    None,
                    "",
                )
                .await
        }
        "quote" => session.quote(b).await,
        "checkout" => session.checkout(b, &lang).await,
        "otpStart" | "otpConfirm" | "recover" => {
            let channel = field(b, "channel");
            if !matches!(channel, "email" | "sms") {
                return fail(400, "INVALID_CHANNEL");
            }
            if action == "recover" {
                if b["consent"] != true {
                    return fail(400, "INVALID_CONTACT");
                }
                let mut r=session.call("/api/package/booking-contact/recover",Some(json!({"channel":channel,"bookingNumber":b["bookingNumber"],"verificationToken":b["verificationToken"]})),"").await?;
                if r.status_code() != 200 {
                    return safe_error(&mut r).await;
                }
                let v = r.json::<Value>().await?;
                let Some(url) = session
                    .link(field(&v["booking"], "id"), field(&v, "accessToken"), &lang)
                    .await?
                else {
                    return fail(502, "TELEGRAM_LINK_FAILED");
                };
                return Response::from_json(&json!({"ok":true,"linkUrl":url}));
            }
            let mut payload = json!({"locale":lang});
            let route = if action == "otpStart" {
                payload[if channel == "email" { "email" } else { "phone" }] = b["contact"].clone();
                "start"
            } else {
                payload = json!({"code":b["code"],"challengeID":b["challengeID"]});
                "confirm"
            };
            session
                .call(
                    &format!("/api/package/booking-contact/{channel}/{route}"),
                    Some(payload),
                    "",
                )
                .await
        }
        _ => fail(404, "NOT_FOUND"),
    }
}
