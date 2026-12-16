//! Canonical account trip listing and detail used by the Web Account Dashboard.
//! No legacy HTTP proxy: shared booking, account, payment and D1 engines are used.
use crate::{booking_identity as booking, storage::Storage};
use kepler_identity::{bearer,sha256_hex};
use serde_json::{json,Value};
use wasm_bindgen::JsValue;
use worker::{D1Database,Env,Request,Response,Result,Fetch,Headers,Method,RequestInit,RequestRedirect};

pub const ASSIGNMENT_HOTEL_SUMMARY: &str = "SELECT h.id, h.name, h.city, h.stars, h.rating, h.review_count, h.status, h.lifecycle_state, h.updated_at, hps.provider AS locked_source_provider, hps.source_url AS locked_source_url, hp.provider AS price_provider, hp.source_url AS price_source_url, hp.resolved_url AS price_resolved_url, hp.amount_original AS price_amount_original, hp.currency_original AS price_currency_original, hp.price_basis AS price_basis, hp.nightly_price_usd AS price_nightly_price_usd, hp.quote_total_usd AS price_quote_total_usd, hp.quote_check_in AS price_quote_check_in, hp.quote_check_out AS price_quote_check_out, hp.quote_nights AS price_quote_nights, hp.quote_adults AS price_quote_adults, hp.quote_rooms AS price_quote_rooms, hp.confidence AS price_confidence, hp.method AS price_method, hp.status AS price_status, hp.fetched_at AS price_fetched_at, hp.expires_at AS price_expires_at, hp.last_attempt_at AS price_last_attempt_at, hp.next_retry_at AS price_next_retry_at, hp.error AS price_error, hps.provider AS price_locked_provider, hps.source_url AS price_locked_source_url, hpo.nightly_price_usd AS price_manual_nightly_usd, hpo.updated_at AS price_manual_updated_at , (SELECT COUNT(*) FROM hotel_images hi WHERE hi.hotel_id = h.id) AS image_count, (SELECT COUNT(*) FROM hotel_rooms hr WHERE hr.hotel_id = h.id) AS room_count, ( SELECT hi.id FROM hotel_images hi WHERE hi.hotel_id = h.id ORDER BY hi.is_cover DESC, hi.position ASC, hi.created_at ASC LIMIT 1 ) AS cover_image_id FROM hotels h LEFT JOIN hotel_price_cache hp ON hp.hotel_id = h.id LEFT JOIN hotel_price_overrides hpo ON hpo.hotel_id = h.id LEFT JOIN hotel_price_sources hps ON hps.hotel_id = h.id WHERE h.id = ?1";

pub const LIST: &str = "SELECT * FROM pilgrim_trips WHERE pilgrim_id=?1 ORDER BY created_at DESC";
pub const OWN_TRIP: &str = "SELECT * FROM pilgrim_trips WHERE booking_id=?1 AND pilgrim_id=?2 LIMIT 1";
pub const PREFERRED_GUIDE: &str = "SELECT * FROM team_members WHERE id=?1 AND role_kind='guide' AND active=1 AND public_visible=1 LIMIT 1";
pub const ASSIGNMENT: &str = "SELECT * FROM trip_assignments WHERE booking_id=?1 LIMIT 1";
pub const PRIMARY_GUIDES: &str = "SELECT * FROM team_members WHERE role_kind='guide' AND active=1 ORDER BY sort_order ASC, created_at ASC";
pub const ASSIGNED_GUIDE: &str = "SELECT * FROM team_members WHERE id=?1 LIMIT 1";
pub const HISTORY: &str = "SELECT old_status,new_status,created_at FROM booking_status_history WHERE booking_id=?1 ORDER BY created_at ASC LIMIT 100";
pub const ESIMS: &str = "SELECT * FROM booking_esims WHERE booking_id=?1 ORDER BY COALESCE(traveler_position, 9999), created_at";
pub const READ_ESIM: &str = "SELECT * FROM booking_esims WHERE id=?1 AND booking_id=?2";
pub const SYNC_ESIM: &str = "UPDATE booking_esims SET provider_esim_id=COALESCE(?1,provider_esim_id),total_mb=?2,used_mb=?3,remaining_mb=?4,validity_days=?5,status=?6,provider_status=?7,provider_smdp_status=?8,smdp_address=CASE WHEN smdp_address='' THEN ?9 ELSE smdp_address END,activation_code=CASE WHEN activation_code='' THEN ?10 ELSE activation_code END,lpa_string=CASE WHEN lpa_string='' THEN ?11 ELSE lpa_string END,qr_code_url=COALESCE(?12,qr_code_url),expires_at=COALESCE(?13,expires_at),last_usage_sync_at=?14,usage_source='provider',updated_at=?14 WHERE id=?15 AND booking_id=?16";

fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn n(v:u64)->JsValue{JsValue::from_f64(v as f64)}
fn optional(v:Option<&str>)->JsValue{v.map(s).unwrap_or(JsValue::NULL)}
fn now()->Result<String>{js_sys::Date::new_0().to_iso_string().as_string().ok_or_else(||worker::Error::RustError("clock unavailable".into()))}
fn error(status:u16,code:&str)->Result<Response>{Ok(Response::from_json(&json!({"ok":false,"error":code}))?.with_status(status))}
fn failure(code:&str)->worker::Error{worker::Error::RustError(code.into())}
fn text(v:&Value)->&str{v.as_str().unwrap_or("")}
fn nonempty(v:&Value)->Option<&str>{v.as_str().filter(|x|!x.is_empty())}
fn nullable_text(v:&Value)->Value{nonempty(v).map_or(Value::Null,|x|json!(x))}
fn fallback<'a>(v:&'a Value,default:&'a str)->&'a str{nonempty(v).unwrap_or(default)}
fn number(v:&Value)->f64{match v{Value::Number(n)=>n.as_f64().unwrap_or(f64::NAN),Value::String(s) if s.trim().is_empty()=>0.0,Value::String(s)=>s.trim().parse().unwrap_or(f64::NAN),Value::Bool(b)=>if *b{1.0}else{0.0},Value::Null=>0.0,_=>f64::NAN}}
fn nonnegative(v:&Value)->f64{let x=number(v);if x.is_finite()&&x>=0.0{x}else{0.0}}
fn clean(v:&Value,max:usize)->Option<String>{if v.is_null(){return None;}let x=kepler_identity::contact::clean(&kepler_identity::legacy_hotel::js_string(v).replace('\0',""),max);(!x.is_empty()).then_some(x)}
fn object_json(v:&Value)->Value{v.as_str().and_then(|s|serde_json::from_str::<Value>(s).ok()).filter(Value::is_object).unwrap_or_else(||json!({}))}

/// The original tripMap, not the public-link projection (which intentionally
/// omits internal account fields).
pub fn trip_map(row:&Value)->Value{
    let booking_number=number(&row["booking_number"]);let has_number=booking_number.is_finite()&&booking_number!=0.0;
    let display=if booking_number.is_finite()&&booking_number>0.0{Some(format!("#{:0>4}",format!("{:.0}",booking_number.trunc())))}else{None};
    json!({"tripID":row["id"],"bookingID":row["booking_id"],"bookingNumber":if has_number{json!(booking_number as i64)}else{Value::Null},"bookingDisplayNumber":display,"pilgrimID":format!("{:08}",row["pilgrim_id"].as_u64().unwrap_or(0)),"status":booking::normalized_trip_status(text(&row["status"])),"paymentStatus":text(&row["payment_status"]),"confirmationNumber":text(&row["confirmation_number"]),"internalNotes":text(&row["internal_notes"]),"startDate":nullable_text(&row["start_date"]),"endDate":nullable_text(&row["end_date"]),"createdAt":row["created_at"],"updatedAt":row["updated_at"],"completedAt":nullable_text(&row["completed_at"]),"availabilityStartedAt":nullable_text(&row["availability_started_at"]),"availabilityDeadlineAt":nullable_text(&row["availability_deadline_at"]),"priceLockStartedAt":nullable_text(&row["price_lock_started_at"]),"priceLockExpiresAt":nullable_text(&row["price_lock_expires_at"]),"paymentReceivedAt":nullable_text(&row["payment_received_at"]),"paymentConfirmationDeadlineAt":nullable_text(&row["payment_confirmation_deadline_at"]),"documentsStartedAt":nullable_text(&row["documents_started_at"]),"documentsDeadlineAt":nullable_text(&row["documents_deadline_at"])})
}

async fn client_assignment(db:&D1Database,id:&str)->Result<Value>{
    let trip=booking::read_trip(db,id).await?.unwrap_or(Value::Null);
    let snapshot=object_json(&trip["booking_snapshot_json"]);
    let preferred=clean(&snapshot["customization"]["preferredGuideID"],180);
    if let Some(preferred)=preferred.as_deref(){let _=db.prepare(PREFERRED_GUIDE).bind(&[s(preferred)])?.first::<Value>(None).await?;}
    let assignment=db.prepare(ASSIGNMENT).bind(&[s(id)])?.first::<Value>(None).await?;
    let guides=db.prepare(PRIMARY_GUIDES).all().await?.results::<Value>()?;
    let eligible:Vec<&Value>=guides.iter().filter(|r|nonempty(&r["guide_availability"]).is_none_or(|v|v=="available")).collect();
    let primary=eligible.iter().copied().find(|v|number(&v["is_head_guide"])==1.0).or_else(||eligible.first().copied()).cloned();
    let assigned=assignment.as_ref().and_then(|r|nonempty(&r["guide_team_member_id"]));
    let guide_is_primary=assigned.is_none()&&primary.is_some();
    let guide=if let Some(id)=assigned{db.prepare(ASSIGNED_GUIDE).bind(&[s(id)])?.first::<Value>(None).await?}else{primary};
    // bookingAssignmentDetail also resolves assigned hotel summaries before
    // projecting just the guide. Preserve the corresponding storage reads.
    if let Some(row)=assignment.as_ref(){for key in ["makkah_hotel_id","madinah_hotel_id"]{if let Some(hotel_id)=nonempty(&row[key]){let _=db.prepare(ASSIGNMENT_HOTEL_SUMMARY).bind(&[s(hotel_id)])?.first::<Value>(None).await?;}}}
    if preferred.is_some()&&guide_is_primary{return Ok(json!({"guide":null}));}
    let trip=booking::read_trip(db,id).await?.unwrap_or(Value::Null);
    let contacts_allowed=!guide_is_primary&&text(&trip["payment_status"])=="paid"&&matches!(booking::normalized_trip_status(text(&trip["status"])),"booking_confirmed"|"ready_to_travel"|"in_trip"|"completed");
    let guide=guide.map(|g|{
        let name=format!("{} {}",text(&g["first_name"]),text(&g["last_name"])).trim().to_owned();
        let display=if name.is_empty(){fallback(&g["role_title"],"iumrah").to_owned()}else{name};
        json!({"id":text(&g["id"]),"displayName":display,"roleTitle":text(&g["role_title"]),"phoneUZ":if contacts_allowed{text(&g["phone_uz"])}else{""},"phoneSA":if contacts_allowed{text(&g["phone_sa"])}else{""},"telegram":if contacts_allowed{text(&g["telegram"])}else{""},"whatsapp":if contacts_allowed{text(&g["whatsapp"])}else{""},"bio":text(&g["bio"])})
    });
    Ok(json!({"guide":guide}))
}

fn map_esim(row:&Value)->Value{
    let total=nonnegative(&row["total_mb"]);let used=nonnegative(&row["used_mb"]);let remaining=if row["remaining_mb"].is_null(){(total-used).max(0.0)}else{nonnegative(&row["remaining_mb"])};
    json!({"id":row["id"],"bookingID":row["booking_id"],"travelerPosition":if row["traveler_position"].is_null(){Value::Null}else{json!(number(&row["traveler_position"]))},"label":fallback(&row["label"],"Saudi Arabia eSIM"),"provider":fallback(&row["provider"],"esim_access"),"providerEsimID":nullable_text(&row["provider_esim_id"]),"iccid":text(&row["iccid"]),"planName":text(&row["plan_name"]),"countryCode":fallback(&row["country_code"],"SA"),"totalMB":total,"usedMB":used,"remainingMB":remaining,"validityDays":if row["validity_days"].is_null(){Value::Null}else{json!(number(&row["validity_days"]))},"status":fallback(&row["status"],"ready"),"providerStatus":nullable_text(&row["provider_status"]),"providerSmdpStatus":nullable_text(&row["provider_smdp_status"]),"smdpAddress":text(&row["smdp_address"]),"activationCode":text(&row["activation_code"]),"lpaString":text(&row["lpa_string"]),"qrCodeURL":nullable_text(&row["qr_code_url"]),"activatedAt":nullable_text(&row["activated_at"]),"expiresAt":nullable_text(&row["expires_at"]),"lastUsageSyncAt":nullable_text(&row["last_usage_sync_at"]),"usageSource":fallback(&row["usage_source"],"pending"),"createdAt":text(&row["created_at"]),"updatedAt":text(&row["updated_at"])})
}
fn esim_profile<'a>(payload:&'a Value,iccid:&str)->Option<&'a Value>{
    let list=[&payload["obj"]["esimList"],&payload["esimList"],&payload["data"]["esimList"],&payload["obj"]["list"],&payload["data"]["list"]].into_iter().find_map(Value::as_array)?;
    // Never store another subscriber's installation credentials if a provider
    // unexpectedly returns a different ICCID. Original first-row fallback is
    // intentionally disallowed and documented for parity review.
    list.iter().find(|x|text(&x["iccid"])==iccid)
}
async fn sync_esim(db:&D1Database,row:&Value,access:&str)->Result<Value>{
    let iccid=text(&row["iccid"]).trim();if iccid.is_empty(){return Err(failure("ESIM_ICCID_REQUIRED"));}
    let headers=Headers::new();headers.set("content-type","application/json")?;headers.set("RT-AccessCode",access)?;
    let body=json!({"iccid":iccid,"pager":{"pageNum":1,"pageSize":20}}).to_string();
    let mut init=RequestInit::new();init.with_method(Method::Post).with_headers(headers).with_body(Some(s(&body))).with_redirect(RequestRedirect::Error);
    let mut response=Fetch::Request(Request::new_with_init("https://api.esimaccess.com/api/v1/open/esim/list",&init)?).send().await?;
    if !(200..300).contains(&response.status_code()){return Err(failure("ESIM_ACCESS_HTTP_ERROR"));}
    let payload:Value=response.json().await?;let profile=esim_profile(&payload,iccid).ok_or_else(||failure("ESIM_ACCESS_PROFILE_NOT_FOUND"))?;
    let total=nonnegative(&profile["totalVolume"])/(1024.0*1024.0);let used=nonnegative(&profile["orderUsage"])/(1024.0*1024.0);
    let lpa=fallback(&profile["ac"],text(&row["lpa_string"])).trim();let mut parts=lpa.split('$');let prefix=parts.next().unwrap_or("");let (smdp,activation)=if prefix.eq_ignore_ascii_case("LPA:1"){(parts.next().unwrap_or(""),parts.next().unwrap_or(""))}else{("","")};
    let stamp=now()?;let duration=if profile.get("totalDuration").is_some(){number(&profile["totalDuration"])}else{f64::NAN};
    let duration=if duration.is_finite(){JsValue::from_f64(duration.max(0.0).floor())}else if row["validity_days"].is_null(){JsValue::NULL}else{JsValue::from_f64(number(&row["validity_days"]))};
    let status=clean(&profile["esimStatus"],60);
    db.prepare(SYNC_ESIM).bind(&[optional(clean(&profile["esimTranNo"],120).as_deref()),JsValue::from_f64(total),JsValue::from_f64(used),JsValue::from_f64((total-used).max(0.0)),duration,s(status.as_deref().unwrap_or_else(||fallback(&row["status"],"ready"))),optional(status.as_deref()),optional(clean(&profile["smdpStatus"],60).as_deref()),s(smdp),s(activation),s(lpa),optional(clean(&profile["qrCodeUrl"],1500).as_deref()),optional(clean(&profile["expiredTime"],80).as_deref()),s(&stamp),s(text(&row["id"])),s(text(&row["booking_id"]))])?.run().await?;
    db.prepare(READ_ESIM).bind(&[s(text(&row["id"])),s(text(&row["booking_id"]))])?.first::<Value>(None).await?.ok_or_else(||failure("ESIM_NOT_FOUND"))
}
async fn client_esims(env:&Env,db:&D1Database,id:&str)->Result<Vec<Value>>{
    let rows=db.prepare(ESIMS).bind(&[s(id)])?.all().await?.results::<Value>()?;
    let access=crate::staff_login_http::setting(env,"ESIM_ACCESS_CODE");
    let mut result=Vec::with_capacity(rows.len());
    for row in rows{
        let provider:String=text(&row["provider"]).trim().to_lowercase().chars().filter(|c|c.is_ascii_lowercase()||c.is_ascii_digit()||matches!(*c,'_'|'-')).collect();
        let last=js_sys::Date::parse(text(&row["last_usage_sync_at"]));let stale=!last.is_finite()||js_sys::Date::now()-last>=60_000.0;
        // Real provider credentials must not be used by the isolated Stage 06
        // fixture runner. The complete transport is present for later cutover.
        let row=if crate::PRODUCTION_READY&&!access.is_empty()&&(provider.is_empty()||provider=="esim_access")&&nonempty(&row["iccid"]).is_some()&&stale{sync_esim(db,&row,&access).await.unwrap_or(row)}else{row};
        result.push(map_esim(&row));
    }
    Ok(result)
}

async fn client_detail(env:&Env,db:&D1Database,id:&str,trip:Value)->Result<Value>{
    let bookings=env.d1("BOOKINGS_DB")?;
    let trip=booking::refresh_trip_lifecycle(&bookings,db,id,&now()?).await?.unwrap_or(trip);
    let raw=object_json(&trip["booking_snapshot_json"]);
    let assignment=client_assignment(db,id).await?;
    let esims=client_esims(env,db,id).await?;
    let history=db.prepare(HISTORY).bind(&[s(id)])?.all().await?.results::<Value>()?.into_iter().map(|r|json!({"oldStatus":nullable_text(&r["old_status"]),"newStatus":booking::normalized_trip_status(text(&r["new_status"])),"createdAt":r["created_at"]})).collect::<Vec<_>>();
    Ok(json!({"ok":true,"trip":trip_map(&trip),"booking":raw,"assignment":assignment,"esims":esims,"statusHistory":history}))
}

pub fn is_path(path:&str)->bool{path=="/api/catalog/hotels/client/trips"||path.strip_prefix("/api/catalog/hotels/client/trips/").is_some_and(|p|!p.is_empty()&&!p.contains('/'))}
pub async fn dispatch(req:&Request,env:&Env)->Result<Response>{
    if req.method().to_string()!="GET"{let mut r=error(405,"METHOD_NOT_ALLOWED")?;r.headers_mut().set("allow","GET")?;return Ok(r);}
    if crate::PRODUCTION_READY||env.var("KEPLER_IDENTITY_FIXTURE_MODE").ok().map(|v|v.to_string()).as_deref()!=Some("local-fixtures-v1"){return error(503,"IDENTITY_PREVIEW_DISABLED");}
    let storage=Storage::new(env);let db=storage.hotels()?;let now=now()?;
    let auth=req.headers().get("authorization")?.unwrap_or_default();let account=if let Some(token)=bearer(&auth){storage.account(&sha256_hex(token),&now).await?}else{None};
    let path=req.path();
    if path=="/api/catalog/hotels/client/trips"{
        let Some(account)=account else{return error(401,if bearer(&auth).is_some(){"ACCOUNT_SESSION_EXPIRED"}else{"ACCOUNT_AUTH_REQUIRED"})};
        let rows=db.prepare(LIST).bind(&[n(account.id)])?.all().await?.results::<Value>()?;
        return Response::from_json(&json!({"ok":true,"trips":rows.iter().map(trip_map).collect::<Vec<_>>()}));
    }
    let raw=path.strip_prefix("/api/catalog/hotels/client/trips/").unwrap_or("");let decoded=js_sys::decode_uri_component(raw).ok().and_then(|v|v.as_string()).unwrap_or_default();
    let id=clean(&json!(decoded),180).unwrap_or_default();if id.is_empty(){return error(400,"INVALID_BOOKING_ID");}
    let owned=if let Some(account)=account{db.prepare(OWN_TRIP).bind(&[s(&id),n(account.id)])?.first::<Value>(None).await?}else{None};
    let trip=if let Some(trip)=owned{trip}else{
        let token=clean(&json!(req.headers().get("x-booking-token")?.unwrap_or_default()),1024).unwrap_or_default();if token.is_empty(){return error(401,"UNAUTHORIZED");}
        let bookings=match storage.bookings(){Ok(v)=>v,Err(_)=>return error(403,"BOOKING_ACCESS_DENIED")};
        let authorized=match booking::authorize_booking(&bookings,&id,&token).await{Ok(Some(v))=>v,Ok(None)=>return error(404,"BOOKING_NOT_FOUND"),Err(_)=>return error(403,"BOOKING_ACCESS_DENIED")};
        match booking::sync_booking_trip(&bookings,&db,&authorized).await{Ok(Some(v))=>v,Ok(None)=>return error(410,"BOOKING_DELETED"),Err(_)=>return error(503,"BOOKING_SYNC_FAILED")}
    };
    Response::from_json(&client_detail(env,&db,&id,trip).await?)
}
