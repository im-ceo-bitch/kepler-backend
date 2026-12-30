//! Dedicated, default-deny service. No customer or Business session authorizes imports.
use super::*;
use kepler_identity::{bearer, secret_eq, sha256_hex};
use std::collections::BTreeSet;
use worker::Response;
const ROOT: &str = "/api/admin/hotels/import-jobs";
const ID:&str="SELECT id FROM hotel_import_jobs WHERE idempotency_key=?1 AND workflow_instance_id IS NULL LIMIT 1";
const DUP:&str="SELECT id FROM hotels WHERE id=?1 OR (lower(trim(name))=lower(?2) AND city=?3 COLLATE NOCASE) OR EXISTS (SELECT 1 FROM hotel_sources s JOIN json_each(?4) j ON s.source_url=j.value->>'$.sourceURL' WHERE s.hotel_id=hotels.id) LIMIT 1";
const HOTEL:&str="INSERT INTO hotels(id,slug,name,city,country,status,lifecycle_state,property_type,stars,rating,rating_scale,review_count,address,description,latitude,longitude,check_in,check_out,google_maps_url,brand,chain_name,postal_code,highlights_json,accessibility_json,nearby_json,food_json,parking_transport_json,source_room_count,canonical_key) VALUES(?1,?2,?3,?4,'Saudi Arabia','draft','importing',?5->>'$.propertyType',?5->>'$.stars',?5->>'$.rating',?5->>'$.ratingScale',?5->>'$.reviewCount',?5->>'$.address',?5->>'$.description',?5->>'$.latitude',?5->>'$.longitude',?5->>'$.checkIn',?5->>'$.checkOut',?5->>'$.googleMapsURL',?5->>'$.brand',?5->>'$.chain',?5->>'$.postalCode',?5->'$.highlights',?5->'$.accessibility',?5->'$.nearby',?5->'$.food',?5->'$.parkingTransport',json_array_length(?5,'$.rooms'),?2)";
const ROOMS:&str="INSERT INTO hotel_rooms(id,hotel_id,name,max_guests,size_m2,beds,view,description,amenities_json,smoking,accessibility_json,category,bathroom_json,position) SELECT value->>'$.id',?1,value->>'$.name',value->>'$.maxGuests',value->>'$.sizeM2',value->>'$.beds',value->>'$.view',value->>'$.description',value->'$.amenities',value->>'$.smoking',value->'$.accessibility',value->>'$.category',value->'$.bathroom',key FROM json_each(?2,'$.rooms')";
const AMENITIES:&str="INSERT OR IGNORE INTO hotel_amenities(hotel_id,amenity,position) SELECT ?1,value,key FROM json_each(?2,'$.amenities')";
const SOURCES:&str="INSERT INTO hotel_sources(id,hotel_id,provider,source_url,provider_hotel_id,canonical_url,source_name,city,country,latitude,longitude,address,stars,rating) SELECT value->>'$.id',?1,value->>'$.provider',value->>'$.sourceURL',value->>'$.providerHotelID',value->>'$.canonicalURL',?2->>'$.name',?2->>'$.city','Saudi Arabia',?2->>'$.latitude',?2->>'$.longitude',?2->>'$.address',?2->>'$.stars',?2->>'$.rating' FROM json_each(?2,'$.sources')";
const RATE:&str="INSERT INTO hotel_price_cache(hotel_id,source_id,provider,source_url,currency_original,price_basis,nightly_price_usd,confidence,method,status,fetched_at,expires_at) SELECT ?1,value->>'$.id',value->>'$.provider',value->>'$.sourceURL','USD','nightly',value->>'$.nightlyUSD',value->>'$.confidence','import','fresh',?3,?4 FROM json_each(?2,'$.sources') WHERE value->>'$.nightlyUSD'>0 ORDER BY value->>'$.confidence' DESC, value->>'$.nightlyUSD' LIMIT 1";
const JOB:&str="INSERT INTO hotel_import_jobs(id,hotel_id,hotel_name,source_provider,source_url,total_images,images_json,publish_when_complete,idempotency_key,hotel_snapshot_json,snapshot_hash,updated_at) VALUES(?1,?2,?3->>'$.name',?3->>'$.sources[0].provider',?3->>'$.sources[0].sourceURL',json_array_length(?3,'$.images'),?3->'$.images',?4,?5,?3,?6,?7)";
const CANCEL:&str="UPDATE hotel_import_jobs SET status='failed',stage='cancelled',cancel_requested_at=?2,completed_at=?2,updated_at=?2,heartbeat_at=?2,error='IMPORT_CANCELLED',last_error_code='IMPORT_CANCELLED' WHERE id=?1 AND workflow_instance_id IS NULL AND status IN ('queued','running') RETURNING id";
const CANCEL_HOTEL:&str="UPDATE hotels SET lifecycle_state='failed',updated_at=?2 WHERE status='draft' AND lifecycle_state='importing' AND id=(SELECT hotel_id FROM hotel_import_jobs WHERE id=?1 AND stage='cancelled' AND cancel_requested_at=?2 AND workflow_instance_id IS NULL)";
const RETRY:&str="UPDATE hotel_import_jobs SET status='queued',stage='queued',started_at=NULL,completed_at=NULL,cancel_requested_at=NULL,heartbeat_at=NULL,stored_images=0,failed_images=0,progress=0,current_image=0,current_image_label=NULL,error=NULL,last_error_code=NULL,warning=NULL,retry_count=retry_count+1,updated_at=?2 WHERE id=?1 AND workflow_instance_id IS NULL AND status='failed' AND EXISTS(SELECT 1 FROM hotels h WHERE h.id=hotel_import_jobs.hotel_id AND h.status='draft' AND h.lifecycle_state='failed') AND NOT EXISTS(SELECT 1 FROM hotel_import_jobs j WHERE j.hotel_id=hotel_import_jobs.hotel_id AND j.status IN ('running','queued')) RETURNING id";
const RETRY_HOTEL:&str="UPDATE hotels SET lifecycle_state='importing',updated_at=?2 WHERE status='draft' AND lifecycle_state='failed' AND id=(SELECT hotel_id FROM hotel_import_jobs WHERE id=?1 AND updated_at=?2 AND stage='queued' AND status='queued' AND workflow_instance_id IS NULL)";
const REMOVE:&str="DELETE FROM hotel_import_jobs WHERE id=?1 AND workflow_instance_id IS NULL AND status IN ('completed','failed','duplicate') RETURNING hotel_id";
const FIELDS:&str="id,hotel_id AS hotelID,hotel_name AS hotelName,source_provider AS sourceProvider,source_url AS sourceURL,status,CASE WHEN stage LIKE 'rust:%' THEN 'media_progress' ELSE stage END AS stage,progress,total_images AS totalImages,stored_images AS storedImages,failed_images AS failedImages,publish_when_complete AS publishWhenComplete,error,created_at AS createdAt,started_at AS startedAt,completed_at AS completedAt,updated_at AS updatedAt,retry_count AS retryCount,snapshot_hash AS snapshotHash,possible_duplicate_json AS possibleDuplicate,current_image AS currentImage,current_image_label AS currentImageLabel,warning,compression_mode AS compressionMode,coalesce(heartbeat_at,updated_at) AS heartbeatAt,last_error_code AS lastErrorCode,cancel_requested_at AS cancelRequestedAt";
pub fn configured(env: &Env) -> bool {
    env.var("KEPLER_HOTEL_IMPORT_ADMIN").is_ok()
}
fn enabled(env: &Env) -> bool {
    ["KEPLER_HOTEL_IMPORT_ADMIN", "KEPLER_HOTEL_IMPORT"]
        .iter()
        .all(|k| env.var(k).is_ok_and(|v| v.to_string() == "native-v1"))
        && env.var("KEPLER_CLIENT_MODE").is_err()
        && env.var("KEPLER_BUSINESS_IDENTITY_MODE").is_err()
}
fn reply(code: u16, body: Value) -> Result<Response> {
    let res = Response::from_json(&body)?.with_status(code);
    res.headers().set("Cache-Control", "private, no-store")?;
    Ok(res)
}
fn fail(code: u16, error: &str) -> Result<Response> {
    reply(code, json!({"ok":false,"error":error}))
}
fn safe_id(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 180
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}
fn clean(raw: &str, max: usize) -> String {
    raw.trim()
        .chars()
        .filter(|c| !c.is_control() && *c != '<' && *c != '>')
        .take(max)
        .collect()
}
fn txt(v: &Value, k: &str, len: usize) -> String {
    clean(field(v, k), len)
}
fn strings(row: &Value, key: &str, max: usize) -> Vec<String> {
    let mut seen = BTreeSet::new();
    array(row, key)
        .iter()
        .filter_map(Value::as_str)
        .map(|v| clean(v, 360))
        .filter(|s| !s.is_empty() && seen.insert(s.clone()))
        .take(max)
        .collect()
}
fn array<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v[k].as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn url(raw: &str) -> Option<String> {
    let u = url::Url::parse(raw).ok()?;
    (u.scheme() == "https"
        && u.username().is_empty()
        && u.password().is_none()
        && u.port().is_none()
        && u.host_str().is_some()
        && raw.len() <= 3000)
        .then(|| u.to_string())
}
fn number(v: &Value, k: &str, low: f64, high: f64) -> Option<f64> {
    v[k].as_f64().filter(|x| (*x >= low) && (*x <= high))
}
fn sanitize(body: &Value, hotel: &str, name: &str, city: &str) -> Value {
    let draft = body.get("hotel").unwrap_or(body);
    let mut snap = json!({"id":hotel,"name":name,"city":city,"stars":draft["stars"].as_u64().filter(|v|(1..=5).contains(v)),"reviewCount":draft["reviewCount"].as_u64().filter(|n|*n<=100_000_000),"rating":number(draft,"rating",0.,10.),"ratingScale":number(draft,"ratingScale",1.,10.),"latitude":number(draft,"latitude",-90.,90.),"longitude":number(draft,"longitude",-180.,180.),"googleMapsURL":url(field(draft,"googleMapsURL")),"amenities":strings(draft,"amenities",120),"highlights":strings(draft,"highlights",16),"accessibility":strings(draft,"accessibility",16)});
    for (key, max) in [
        ("propertyType", 120),
        ("address", 900),
        ("description", 3500),
        ("checkIn", 120),
        ("checkOut", 120),
        ("brand", 180),
        ("chain", 180),
        ("postalCode", 40),
    ] {
        snap[key] = json!(txt(draft, key, max))
    }
    for key in ["nearby", "food", "parkingTransport"] {
        let rows = array(draft, key)
            .iter()
            .take(24)
            .filter_map(|row| {
                let mut clean_row = serde_json::Map::new();
                for (k, v) in row.as_object()?.iter().take(12) {
                    if k.len() > 50 || !k.bytes().all(|x| x.is_ascii_alphabetic()) {
                        continue;
                    }
                    if let Some(val) = v.as_str() {
                        clean_row.insert(k.clone(), json!(clean(val, 300)));
                    } else if v.is_number() || v.is_boolean() {
                        clean_row.insert(k.clone(), v.clone());
                    }
                }
                Some(Value::Object(clean_row))
            })
            .collect::<Vec<_>>();
        snap[key] = json!(rows);
    }
    let mut rooms = vec![];
    for (index, r) in array(draft, "rooms").iter().take(200).enumerate() {
        let room = txt(r, "name", 240);
        if room.chars().count() < 2 || room.starts_with("http") {
            continue;
        }
        let id = field(r, "id");
        let id = if safe_id(id) {
            id.to_owned()
        } else {
            sha256_hex(&format!("{hotel}:room:{index}"))
        };
        rooms.push(json!({"id":id,"name":room,"maxGuests":r["maxGuests"].as_u64().filter(|n|(1..=30).contains(n)),"sizeM2":number(r,"sizeM2",1.,3000.),"description":txt(r,"description",1200),"beds":txt(r,"beds",300),"view":txt(r,"view",300),"smoking":txt(r,"smoking",160),"category":txt(r,"category",160),"amenities":strings(r,"amenities",60),"bathroom":strings(r,"bathroom",24),"accessibility":strings(r,"accessibility",24)}))
    }
    snap["rooms"] = json!(rooms);
    let mut sources = vec![];
    for (index, r) in array(draft, "sources").iter().take(10).enumerate() {
        let provider = txt(r, "provider", 80);
        let Some(link) = url(field(r, "sourceURL")) else {
            continue;
        };
        if provider.is_empty() {
            continue;
        }
        let price = &r["price"];
        let nightly = kepler_hotel::localization::nightly(price, &provider);
        let id = sha256_hex(&format!("{hotel}:src:{index}"));
        sources.push(json!({"id":id,"provider":provider,"sourceURL":link,"providerHotelID":txt(r,"providerHotelID",220),"canonicalURL":url(field(r,"canonicalURL")),"nightlyUSD":nightly,"confidence":number(price,"confidence",0.,1.).unwrap_or(0.9).max(0.5)}))
    }
    snap["sources"] = json!(sources);
    let mut seen = BTreeSet::new();
    let mut images = vec![];
    for v in array(
        if body["images"].is_array() {
            body
        } else {
            draft
        },
        "images",
    )
    .iter()
    .take(240)
    {
        if v["selected"] == false {
            continue;
        }
        let raw = field(v, "url");
        if !import::allowed(raw) || !seen.insert(raw) {
            continue;
        }
        let category = if !field(v, "kind").is_empty() {
            field(v, "kind")
        } else {
            field(v, "category")
        };
        let kind = match category {
            "other" => continue,
            "room" | "bathroom" | "exterior" | "interior" | "lobby" | "restaurant" | "pool"
            | "fitness" | "view" | "food" | "amenity" => category,
            _ => "gallery",
        };
        images.push(json!({"url":raw,"provider":txt(v,"provider",80),"category":kind,"label":txt(v,"label",600),"roomName":txt(v,"roomName",260),"isCover":v["isCover"]==true&&!matches!(kind,"room"|"bathroom")}));
    }
    images.sort_by_key(|v| {
        (
            v["isCover"] != true,
            matches!(field(v, "category"), "room" | "bathroom"),
        )
    });
    images.truncate(48);
    snap["images"] = json!(images);
    snap
}
fn view(mut v: Value) -> Value {
    v["publishWhenComplete"] = json!(v["publishWhenComplete"] == 1);
    v["possibleDuplicate"] =
        serde_json::from_str(field(&v, "possibleDuplicate")).unwrap_or(Value::Null);
    v
}
async fn detail(db: &Db, id: &str, status: u16) -> Result<Response> {
    let sql = format!(
        "SELECT {FIELDS} FROM hotel_import_jobs WHERE workflow_instance_id IS NULL AND id=?1"
    );
    let Some(job) = db.prepare(sql).bind(&[s(id)])?.first::<Value>(None).await? else {
        return fail(404, "IMPORT_JOB_NOT_FOUND");
    };
    reply(status, json!({"ok":true,"job":view(job)}))
}
async fn create(req: &mut Request, db: &Db) -> Result<Response> {
    let body = match crate::client_booking_http::read_body(req, 4_000_000).await? {
        Ok(v) => v,
        Err(r) => return Ok(r),
    };
    let key = if field(&body, "idempotencyKey").is_empty() {
        req.headers().get("idempotency-key")?.unwrap_or_default()
    } else {
        field(&body, "idempotencyKey").to_owned()
    };
    let key = key.trim();
    if key.len() > 180 {
        return fail(400, "INVALID_IDEMPOTENCY_KEY");
    }
    if !key.is_empty() {
        if let Some(existing) = db.prepare(ID).bind(&[s(key)])?.first::<Value>(None).await? {
            return detail(db, field(&existing, "id"), 200).await;
        }
    }
    let draft = body.get("hotel").unwrap_or(&body);
    let id = field(draft, "id");
    let name = txt(draft, "name", 180);
    if !safe_id(id) || name.is_empty() {
        return fail(400, "INVALID_HOTEL_PAYLOAD");
    }
    let Some(city) = kepler_hotel::city(field(draft, "city")) else {
        return fail(400, "INVALID_CITY");
    };
    let snap = sanitize(&body, id, &name, city);
    if array(&snap, "images").is_empty() {
        return fail(400, "NO_IMAGES_SELECTED");
    }
    let publish = body["publishWhenComplete"] == true;
    if publish && array(&snap, "rooms").is_empty() {
        return fail(400, "ROOM_TYPES_REQUIRED");
    }
    if publish
        && !array(&snap, "images")
            .iter()
            .any(|v| !matches!(field(v, "category"), "room" | "bathroom"))
    {
        return fail(400, "HOTEL_PHOTO_REQUIRED");
    }
    let payload = snap.to_string();
    if payload.len() > 1_500_000 {
        return fail(413, "IMPORT_SNAPSHOT_TOO_LARGE");
    }
    if let Some(row) = db
        .prepare(DUP)
        .bind(&[s(id), s(&name), s(city), s(&snap["sources"].to_string())])?
        .first::<Value>(None)
        .await?
    {
        return reply(
            409,
            json!({"ok":false,"error":"HOTEL_ALREADY_EXISTS","duplicate":{"id":row["id"]}}),
        );
    }
    let job = format!(
        "hotel-import-{}",
        crate::active_sale_crypto::uuid().ok_or_else(internal)?
    );
    let slug = sha256_hex(&format!("{city}:{}", name.to_lowercase()));
    let (now, at) = crate::quote_gateway_http::clock()?;
    let pair = [s(id), s(&payload)];
    let queries = vec![
        db.prepare(HOTEL)
            .bind(&[s(id), s(&slug), s(&name), s(city), s(&payload)])?,
        db.prepare(AMENITIES).bind(&pair)?,
        db.prepare(ROOMS).bind(&pair)?,
        db.prepare(SOURCES).bind(&pair)?,
        db.prepare(RATE).bind(&[
            s(id),
            s(&payload),
            s(&at),
            s(&iso(now + Duration::hours(48))),
        ])?,
        db.prepare(JOB).bind(&[
            s(&job),
            s(id),
            s(&payload),
            n(publish as u64),
            if key.is_empty() {
                JsValue::NULL
            } else {
                s(key)
            },
            s(&sha256_hex(&payload)),
            s(&at),
        ])?,
    ];
    if db.batch(queries).await.is_err() {
        if !key.is_empty() {
            if let Some(existing) = db.prepare(ID).bind(&[s(key)])?.first::<Value>(None).await? {
                return detail(db, field(&existing, "id"), 200).await;
            }
        }
        return fail(409, "IMPORT_NOT_CREATED");
    }
    detail(db, &job, 202).await
}
pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    let uri = req.url()?;
    if !enabled(env)
        || uri.scheme() != "https"
        || !env
            .var("KEPLER_HOTEL_ADMIN_HOST")
            .is_ok_and(|h| Some(h.to_string().as_str()) == uri.host_str())
        || req.headers().get("origin")?.is_some()
    {
        return fail(404, "NOT_FOUND");
    }
    let path = req.path();
    let Some(tail) = path.strip_prefix(ROOT) else {
        return fail(404, "NOT_FOUND");
    };
    if !tail.is_empty() && !tail.starts_with('/') {
        return fail(404, "NOT_FOUND");
    }
    let head = req.headers().get("authorization")?.unwrap_or_default();
    let token = bearer(&head).unwrap_or_default();
    if !env.secret("KEPLER_HOTEL_ADMIN_TOKEN").is_ok_and(|v| {
        let expected = v.to_string();
        expected.len() >= 32 && secret_eq(&expected, token)
    }) {
        return fail(401, "UNAUTHORIZED");
    }
    let db = env.d1("HOTELS_DB")?;
    let method = req.method().to_string();
    if tail.is_empty() || tail == "/" {
        if method == "POST" {
            return create(&mut req, &db).await;
        }
        if method != "GET" {
            return fail(405, "METHOD_NOT_ALLOWED");
        }
        let active = uri.query_pairs().any(|(k, v)| k == "active" && v == "1");
        let sql=format!("SELECT {FIELDS} FROM hotel_import_jobs WHERE workflow_instance_id IS NULL AND (?1=0 OR status IN ('queued','running')) ORDER BY created_at DESC LIMIT 80");
        let rows = db
            .prepare(sql)
            .bind(&[n(active as u64)])?
            .all()
            .await?
            .results::<Value>()?;
        return reply(
            200,
            json!({"ok":true,"jobs":rows.into_iter().map(view).collect::<Vec<_>>()}),
        );
    }
    let (id, op) = tail[1..].split_once('/').unwrap_or((&tail[1..], ""));
    if !safe_id(id) {
        return fail(400, "INVALID_JOB_ID");
    }
    match (op, method.as_str()) {
        ("", "GET") => detail(&db, id, 200).await,
        ("", "DELETE") => {
            let Some(row) = db
                .prepare(REMOVE)
                .bind(&[s(id)])?
                .first::<Value>(None)
                .await?
            else {
                return fail(409, "IMPORT_JOB_NOT_DELETABLE");
            };
            reply(
                200,
                json!({"ok":true,"deletedJobID":id,"hotelID":row["hotel_id"]}),
            )
        }
        ("retry" | "cancel", "POST") => {
            let (job, hotel) = if op == "retry" {
                (RETRY, RETRY_HOTEL)
            } else {
                (CANCEL, CANCEL_HOTEL)
            };
            let params = [s(id), s(&crate::quote_gateway_http::clock()?.1)];
            let result = db
                .batch(vec![
                    db.prepare(job).bind(&params)?,
                    db.prepare(hotel).bind(&params)?,
                ])
                .await?;
            if op == "retry" && result[0].results::<Value>()?.is_empty() {
                return fail(409, "IMPORT_JOB_NOT_RETRYABLE");
            }
            detail(&db, id, if op == "retry" { 202 } else { 200 }).await
        }
        _ => fail(405, "METHOD_NOT_ALLOWED"),
    }
}
pub async fn schedule(event: &ScheduledEvent, env: &Env) -> Result<()> {
    if enabled(env)
        && event.cron() == "*/5 * * * *"
        && env
            .secret("KEPLER_HOTEL_ADMIN_TOKEN")
            .is_ok_and(|v| v.to_string().len() >= 32)
    {
        import::tick(env, &env.d1("HOTELS_DB")?).await?;
    }
    Ok(())
}
