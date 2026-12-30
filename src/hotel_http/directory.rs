use super::{err, s};
use kepler_hotel::{city, directory, nuitee::text, valid_id};
use serde_json::{json, Value};
use worker::{D1Database, Env, Request, Response, Result};

const TEAM:&str="SELECT m.*, d.experience_years,d.languages_json,d.intro_video_url, EXISTS(SELECT 1 FROM trip_assignments a JOIN pilgrim_trips t ON t.booking_id=a.booking_id WHERE a.guide_team_member_id=m.id AND t.status NOT IN ('completed','cancelled') AND ?1<>'' AND (t.start_date IS NULL OR substr(t.start_date,1,10)<=?2) AND (t.end_date IS NULL OR substr(t.end_date,1,10)>=?1)) AS overlap FROM team_members m LEFT JOIN team_guide_details d ON d.member_id=m.id WHERE m.active=1 AND m.public_visible=1 ORDER BY m.sort_order,m.created_at,m.id LIMIT 500";
const ROUTE:&str="SELECT id,slug,city,country,title,subtitle,transport_mode,status FROM ziyarat_routes WHERE city=?1 COLLATE NOCASE AND status='published' ORDER BY updated_at DESC,id LIMIT 1";
const PLACES:&str="SELECT * FROM ziyarat_places WHERE route_id=?1 AND status='published' ORDER BY route_order,id LIMIT 120";
const TRANSLATIONS:&str="SELECT t.* FROM ziyarat_place_translations t JOIN ziyarat_places p ON p.id=t.place_id WHERE p.route_id=?1 AND p.status='published'";
const ZIYARAT_IMAGES:&str="SELECT i.id,i.position,i.width,i.height,i.byte_size,i.place_id FROM ziyarat_images i JOIN ziyarat_places p ON p.id=i.place_id WHERE p.route_id=?1 AND p.status='published' ORDER BY i.position,i.id";
const HOTEL_DETAIL:&str="SELECT h.id,h.name,h.city,h.country,h.property_type,h.stars,h.rating,h.rating_scale,h.review_count,h.status,h.updated_at,h.address,h.description,h.latitude,h.longitude,h.check_in,h.check_out,h.google_maps_url,hp.provider AS price_provider,hp.nightly_price_usd AS price_nightly_price_usd,hp.status AS price_status,hp.fetched_at AS price_fetched_at,hp.expires_at AS price_expires_at,hp.quote_check_in AS price_quote_check_in,hp.quote_check_out AS price_quote_check_out,hp.quote_nights AS price_quote_nights,hp.quote_adults AS price_quote_adults,hp.quote_rooms AS price_quote_rooms,hpo.nightly_price_usd AS price_manual_nightly_usd,hpo.updated_at AS price_manual_updated_at FROM hotels h LEFT JOIN hotel_price_cache hp ON hp.hotel_id=h.id LEFT JOIN hotel_price_overrides hpo ON hpo.hotel_id=h.id WHERE h.id=?1 AND h.status='published' LIMIT 1";
const AMENITIES: &str =
    "SELECT amenity FROM hotel_amenities WHERE hotel_id=?1 ORDER BY position,amenity";
const ROOMS:&str="SELECT id,name,max_guests,size_m2,beds,view,description,amenities_json FROM hotel_rooms WHERE hotel_id=?1 ORDER BY position,id";
const IMAGES:&str="SELECT id,source_provider,category,label,room_name,position,is_cover FROM hotel_images WHERE hotel_id=?1 ORDER BY is_cover DESC,position,created_at";
const IMAGE:&str="SELECT i.object_key,i.content_type FROM hotel_images i JOIN hotels h ON h.id=i.hotel_id WHERE h.id=?1 AND i.id=?2 AND h.status='published' LIMIT 1";
const PHOTO:&str="SELECT photo_object_key AS object_key,photo_content_type AS content_type FROM team_members WHERE id=?1 AND active=1 AND public_visible=1 LIMIT 1";
const ZIYARAT_IMAGE:&str="SELECT i.object_key,i.content_type FROM ziyarat_images i JOIN ziyarat_places p ON i.place_id=p.id JOIN ziyarat_routes r ON r.id=p.route_id WHERE i.id=?1 AND p.status='published' AND r.status='published' LIMIT 1";

pub fn is_path(path: &str) -> bool {
    match path.split('/').collect::<Vec<_>>().as_slice() {
        ["", "api", "catalog", "hotels", id] => !id.is_empty() && *id != "client",
        ["", "api", "catalog", "hotels", "team", _, "photo"]
        | ["", "api", "catalog", "hotels", _, "translations", _]
        | ["", "api", "catalog", "hotels", _, "images", _]
        | ["", "api", "catalog", "ziyarats"]
        | ["", "api", "catalog", "ziyarats", "images", _] => true,
        _ => false,
    }
}
async fn rows(db: &D1Database, sql: &str, id: &str) -> Result<Vec<Value>> {
    db.prepare(sql)
        .bind(&[s(id)])?
        .all()
        .await?
        .results::<Value>()
}
fn decode(id: &str) -> Option<String> {
    js_sys::decode_uri_component(id)
        .ok()?
        .as_string()
        .filter(|id| valid_id(id) && !id.contains('/'))
}
async fn media(
    env: &Env,
    db: &D1Database,
    sql: &str,
    args: &[&str],
    scope: &str,
) -> Result<Response> {
    let Some(args) = args
        .iter()
        .map(|id| decode(id).map(|v| s(&v)))
        .collect::<Option<Vec<_>>>()
    else {
        return err(400, "INVALID_ID");
    };
    let Some(row) = db.prepare(sql).bind(&args)?.first::<Value>(None).await? else {
        return err(404, "MEDIA_NOT_FOUND");
    };
    let key = text(&row, "object_key");
    let mime = text(&row, "content_type");
    if !key.starts_with(scope)
        || key.split('/').any(|p| p == ".." || p.is_empty())
        || !matches!(
            mime,
            "image/jpeg" | "image/png" | "image/webp" | "image/avif"
        )
    {
        return err(404, "MEDIA_NOT_FOUND");
    }
    let Some(obj) = env.bucket("HOTELS_MEDIA")?.get(key).execute().await? else {
        return err(404, "MEDIA_NOT_FOUND");
    };
    if obj.size() > 12_000_000 {
        return err(413, "MEDIA_TOO_LARGE");
    }
    let Some(body) = obj.body() else {
        return err(404, "MEDIA_NOT_FOUND");
    };
    let mut resp = Response::from_bytes(body.bytes().await?)?;
    resp.headers_mut().set("content-type", mime)?;
    Ok(resp)
}
pub async fn dispatch(req: Request, env: &Env, db: &D1Database) -> Result<Response> {
    let url = req.url()?;
    let origin = url.origin().ascii_serialization();
    let get = |name: &str| {
        url.query_pairs()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default()
    };
    let path = req.path();
    let pieces: Vec<_> = path.split('/').collect();
    match &pieces[3..] {
        ["hotels", "team"] => {
            let (start, end) = (get("guideStart"), get("guideEnd"));
            if !directory::valid_range(&start, &end) {
                return err(400, "INVALID_GUIDE_DATES");
            }
            let rows = db
                .prepare(TEAM)
                .bind(&[s(&start), s(&end)])?
                .all()
                .await?
                .results::<Value>()?;
            let members = rows
                .iter()
                .filter_map(|m| directory::member(m, &origin, !start.is_empty()))
                .collect::<Vec<_>>();
            Response::from_json(&json!({"ok":true,"members":members}))
        }
        ["hotels", id, "translations", locale] => {
            let Some(id) = decode(id) else {
                return err(400, "INVALID_HOTEL");
            };
            crate::hotel_report::translation::fetch(db, &id, locale).await
        }
        ["hotels", id] => {
            let Some(id) = decode(id) else {
                return err(400, "INVALID_HOTEL");
            };
            let Some(row) = db
                .prepare(HOTEL_DETAIL)
                .bind(&[s(&id)])?
                .first::<Value>(None)
                .await?
            else {
                return err(404, "HOTEL_NOT_FOUND");
            };
            let amenities = rows(db, AMENITIES, &id).await?;
            let rooms = rows(db, ROOMS, &id).await?;
            let images = rows(db, IMAGES, &id).await?;
            let hotel = directory::hotel(
                &row,
                &amenities,
                &rooms,
                &images,
                &origin,
                js_sys::Date::now() as i64,
            );
            Response::from_json(&json!({"ok":true,"hotel":hotel}))
        }
        ["ziyarats"] => {
            let raw = get("city");
            let Some(city) = city(if raw.is_empty() { "Madinah" } else { &raw }) else {
                return err(400, "INVALID_CITY");
            };
            let Some(route) = db
                .prepare(ROUTE)
                .bind(&[s(city)])?
                .first::<Value>(None)
                .await?
            else {
                return Response::from_json(&json!({"ok":true,"route":null}));
            };
            let id = text(&route, "id");
            let places = rows(db, PLACES, id).await?;
            let images = rows(db, ZIYARAT_IMAGES, id).await?;
            let translations = rows(db, TRANSLATIONS, id).await?;
            let route = directory::ziyarat(&route, &places, &images, &translations, &origin);
            Response::from_json(&json!({"ok":true,"route":route}))
        }
        ["hotels", "team", id, "photo"] => media(env, db, PHOTO, &[id], "team/").await,
        ["hotels", id, "images", image] => media(env, db, IMAGE, &[id, image], "hotels/").await,
        ["ziyarats", "images", id] => media(env, db, ZIYARAT_IMAGE, &[id], "ziyarats/").await,
        _ => err(404, "NOT_FOUND"),
    }
}
