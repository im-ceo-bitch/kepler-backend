//! Lease an unassigned import only. Workflow-owned jobs must never be replayed.
use super::*;
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
const LEASE:&str="UPDATE hotel_import_jobs SET stage=?1,status='running',started_at=coalesce(started_at,?2),heartbeat_at=?2,updated_at=?2 WHERE id=(SELECT j.id FROM hotel_import_jobs j JOIN hotels h ON h.id=j.hotel_id WHERE h.status='draft' AND h.lifecycle_state='importing' AND j.workflow_instance_id IS NULL AND j.cancel_requested_at IS NULL AND ((j.stage='queued' AND j.status='queued' AND j.stored_images=0 AND j.failed_images=0) OR (j.status='running' AND j.stage LIKE 'rust:%' AND j.heartbeat_at<?3)) ORDER BY j.created_at,j.id LIMIT 1) RETURNING *";
const IMAGE:&str="INSERT INTO hotel_images(id,hotel_id,object_key,source_provider,source_url,content_type,byte_size,position,is_cover,category,label,room_name,content_hash,original_byte_size,transform_version) SELECT ?1,j.hotel_id,?2,?3,?4,?5,?6,?7,?8 AND NOT EXISTS(SELECT 1 FROM hotel_images WHERE hotel_id=j.hotel_id AND is_cover=1),?9,?10,?11,?12,?6,?15 FROM hotel_import_jobs j JOIN hotels h ON h.id=j.hotel_id WHERE j.id=?13 AND j.stage=?14 AND j.cancel_requested_at IS NULL AND h.lifecycle_state='importing' AND h.status='draft' AND j.workflow_instance_id IS NULL ON CONFLICT(id) DO NOTHING";
const PROGRESS:&str="UPDATE hotel_import_jobs SET current_image=?1,stored_images=?2,failed_images=?3,progress=94*?1/total_images,heartbeat_at=?4,updated_at=?4,compression_mode=CASE WHEN EXISTS(SELECT 1 FROM hotel_images i WHERE i.hotel_id=hotel_import_jobs.hotel_id AND transform_version='webp-v1') THEN 'webp-v1' ELSE 'original' END,last_error_code=?5 WHERE id=?6 AND stage=?7 AND cancel_requested_at IS NULL AND workflow_instance_id IS NULL RETURNING id";
const COVER:&str="UPDATE hotel_images SET is_cover=1 WHERE id=(SELECT i.id FROM hotel_images i JOIN hotel_import_jobs j ON j.hotel_id=i.hotel_id WHERE j.id=?1 AND j.stage=?2 AND j.cancel_requested_at IS NULL AND j.workflow_instance_id IS NULL AND i.category NOT IN ('room','bathroom','other') AND NOT EXISTS(SELECT 1 FROM hotel_images c WHERE c.hotel_id=i.hotel_id AND c.is_cover=1) ORDER BY i.position,i.id LIMIT 1)";
const STATE:&str="UPDATE hotels SET status=CASE WHEN ?1=0 AND ?2=1 AND EXISTS (SELECT 1 FROM hotel_images WHERE hotel_id=hotels.id AND is_cover=1 AND category NOT IN ('room','bathroom','other')) AND EXISTS(SELECT 1 FROM hotel_rooms WHERE hotel_id=hotels.id) THEN 'published' ELSE 'draft' END,lifecycle_state=CASE WHEN ?1=1 OR NOT EXISTS (SELECT 1 FROM hotel_images WHERE hotel_id=hotels.id AND is_cover=1 AND category NOT IN ('room','bathroom','other')) THEN 'failed' WHEN ?2=0 THEN 'ready' WHEN EXISTS(SELECT 1 FROM hotel_rooms WHERE hotel_id=hotels.id) THEN 'published' ELSE 'failed' END, updated_at=?3 WHERE id=(SELECT hotel_id FROM hotel_import_jobs WHERE id=?4 AND stage=?5 AND cancel_requested_at IS NULL AND workflow_instance_id IS NULL) AND status='draft' AND lifecycle_state='importing'";
const DONE:&str="UPDATE hotel_import_jobs SET status=CASE WHEN h.lifecycle_state IN ('ready','published') THEN 'completed' ELSE 'failed' END,stage=CASE WHEN h.lifecycle_state NOT IN ('ready','published') THEN 'integrity_failed' WHEN failed_images>0 THEN 'completed_with_warnings' ELSE 'completed' END,progress=100,completed_at=?1,heartbeat_at=?1,updated_at=?1,error=CASE WHEN h.lifecycle_state NOT IN ('ready','published') THEN ?2 END,warning=CASE WHEN failed_images>0 THEN 'IMAGE_FAILED' END FROM hotels h WHERE hotel_import_jobs.id=?3 AND hotel_import_jobs.stage=?4 AND hotel_import_jobs.hotel_id=h.id AND cancel_requested_at IS NULL AND workflow_instance_id IS NULL";

fn valid(job: &Value) -> Option<Vec<Value>> {
    let raw = job["hotel_snapshot_json"].as_str()?;
    if kepler_identity::sha256_hex(raw) != job["snapshot_hash"].as_str()? {
        return None;
    }
    let snap: Value = serde_json::from_str(raw).ok()?;
    let images: Vec<Value> = serde_json::from_str(job["images_json"].as_str()?).ok()?;
    if !(1..=48).contains(&images.len())
        || job["total_images"] != images.len()
        || snap["images"].as_array()?.len() != images.len()
    {
        return None;
    }
    for (index, item) in images.iter().enumerate() {
        let original = &snap["images"][index];
        if ["url", "category", "isCover", "roomName", "provider"]
            .iter()
            .any(|k| item[*k] != original[*k])
        {
            return None;
        }
    }
    let h = job["hotel_id"].as_str()?;
    if h.is_empty()
        || h.len() > 180
        || !h
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return None;
    }
    Some(images)
}
pub(super) fn allowed(raw: &str) -> bool {
    if raw.len() > 3000 {
        return false;
    }
    let Ok(url) = url::Url::parse(raw) else {
        return false;
    };
    let host = url.host_str().unwrap_or("");
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || ![
            "bstatic.com",
            "trvl-media.com",
            "expediagroup.com",
            "agoda.net",
            "agoda.com",
        ]
        .iter()
        .any(|d| host.ends_with(&format!(".{d}")))
    {
        return false;
    }
    true
}
async fn download(raw: &str, resize: Option<usize>) -> Result<(Vec<u8>, &'static str)> {
    if !allowed(raw) {
        return Err(internal());
    }
    let url = url::Url::parse(raw).map_err(|_| internal())?;
    let mut init = RequestInit::new();
    init.with_redirect(RequestRedirect::Error);
    if let Some(width) = resize {
        let mut props = worker::CfProperties::default();
        props.image = Some(worker::ResizeConfig {
            width: Some(width),
            height: Some(width),
            fit: Some(worker::ResizeFit::ScaleDown),
            anim: Some(false),
            format: Some(worker::ResizeFormat::Webp),
            metadata: Some(worker::ResizeMetadata::None),
            quality: Some(worker::ResizeQuality::Literal(
                worker::ResizeQualityLiteral::MediumHigh,
            )),
            ..Default::default()
        });
        init.with_cf_properties(props);
    }

    let req = Request::new_with_init(url.as_str(), &init)?;
    let abort = AbortController::default();
    let signal = abort.signal();
    let work = Box::pin(async {
        let mut res = Fetch::Request(req).send_with_signal(&signal).await?;
        if res.status_code() != 200 {
            return Err(internal());
        }
        let mut stream = res.stream()?;
        let mut buf = Vec::new();
        while let Some(chunk) = stream.next().await {
            let bytes = chunk?;
            if buf.len() + bytes.len() > 12 * 1024 * 1024 {
                return Err(internal());
            }
            buf.extend_from_slice(&bytes)
        }
        let mime = if buf.starts_with(b"\xff\xd8\xff") {
            "image/jpeg"
        } else if buf.starts_with(b"\x89PNG\r\n\x1a\n") {
            "image/png"
        } else if buf.starts_with(b"RIFF") && buf.get(8..12) == Some(b"WEBP") {
            "image/webp"
        } else {
            return Err(internal());
        };
        Ok((buf, mime))
    });
    let timer = Box::pin(Delay::from(std::time::Duration::from_secs(15)));
    let result = match select(work, timer).await {
        Either::Left((r, _)) => r,
        Either::Right((_, p)) => {
            abort.abort();
            drop(p);
            Err(internal())
        }
    };
    result
}
async fn save(env: &Env, db: &Db, job: &Value, item: &Value, index: u64) -> Result<()> {
    let hotel = field(job, "hotel_id");
    let id = kepler_identity::sha256_hex(&format!("{hotel}:{}:{index}", field(job, "id")));
    let key = format!("hotels/{hotel}/images/{id}");
    // After a worker restart, the previous attempt may have stored the image
    // immediately before the progress checkpoint.
    if db
        .prepare(
            "SELECT id FROM hotel_images WHERE id=?1 AND hotel_id=?2 AND object_key=?3 LIMIT 1",
        )
        .bind(&[s(&id), s(hotel), s(&key)])?
        .first::<Value>(None)
        .await?
        .is_some()
    {
        return Ok(());
    }
    let url = field(item, "url");
    let resize = env
        .var("KEPLER_HOTEL_RESIZE")
        .is_ok_and(|v| v.to_string() == "webp-v1");
    let target = if item["isCover"] == true { 1920 } else { 1280 };
    let ((buf, mime), version) = if resize {
        match download(url, Some(target)).await {
            Ok((bytes, "image/webp")) => ((bytes, "image/webp"), "webp-v1"),
            Ok(v) => (v, "original-v1"),
            Err(_) => (download(url, None).await?, "original-v1"),
        }
    } else {
        (download(url, None).await?, "original-v1")
    };

    let len = buf.len();
    let hash = format!("{:x}", Sha256::digest(&buf));
    env.bucket("HOTELS_MEDIA")?.put(&key, buf).execute().await?;
    let cover = item["isCover"] == true
        && !matches!(field(item, "category"), "room" | "bathroom" | "other");
    db.prepare(IMAGE)
        .bind(&[
            s(&id),
            s(&key),
            s(field(item, "provider")),
            s(url),
            s(mime),
            n(len as u64),
            n(index),
            n(cover as u64),
            s(field(item, "category")),
            s(field(item, "label")),
            s(field(item, "roomName")),
            s(&hash),
            s(field(job, "id")),
            s(field(job, "stage")),
            s(version),
        ])?
        .run()
        .await?;
    Ok(())
}
pub(super) async fn tick(env: &Env, db: &Db) -> Result<()> {
    if !env
        .var("KEPLER_HOTEL_IMPORT")
        .is_ok_and(|v| v.to_string() == "native-v1")
    {
        return Ok(());
    }
    let (at, stamp) = crate::quote_gateway_http::clock()?;
    let token = format!(
        "rust:{}",
        crate::active_sale_crypto::uuid().ok_or_else(internal)?
    );
    let Some(job) = db
        .prepare(LEASE)
        .bind(&[s(&token), s(&stamp), s(&iso(at - Duration::minutes(4)))])?
        .first::<Value>(None)
        .await?
    else {
        return Ok(());
    };
    let id = field(&job, "id");
    let mut stored = job["stored_images"].as_u64().unwrap_or_default();
    let mut failed = job["failed_images"].as_u64().unwrap_or_default();
    let images = valid(&job);
    let invalid = images.is_none();
    let list = images.unwrap_or_default();
    let resume = (stored + failed) as usize;
    for (index, item) in list.iter().enumerate().skip(resume).take(8) {
        let mut accepted = false;
        for _ in 0..3 {
            if save(env, db, &job, item, index as u64).await.is_ok() {
                accepted = true;
                break;
            }
        }
        if accepted {
            stored += 1
        } else {
            failed += 1
        }
        let stamp = crate::quote_gateway_http::clock()?.1;
        if db
            .prepare(PROGRESS)
            .bind(&[
                n(index as u64 + 1),
                n(stored),
                n(failed),
                s(&stamp),
                if accepted {
                    JsValue::NULL
                } else {
                    s("IMAGE_FAILED")
                },
                s(id),
                s(&token),
            ])?
            .first::<Value>(None)
            .await?
            .is_none()
        {
            return Ok(());
        }
    }
    if ((stored + failed) as usize) < list.len() {
        return Ok(());
    }
    let stamp = crate::quote_gateway_http::clock()?.1;
    let keys = [s(id), s(&token)];
    let code = if invalid {
        "IMPORT_SNAPSHOT_CORRUPTED"
    } else {
        "IMPORT_INTEGRITY_FAILED"
    };
    db.batch(vec![
        db.prepare(COVER).bind(&keys)?,
        db.prepare(STATE).bind(&[
            n((invalid || stored == 0) as u64),
            n((job["publish_when_complete"] == 1) as u64),
            s(&stamp),
            s(id),
            s(&token),
        ])?,
        db.prepare(DONE)
            .bind(&[s(&stamp), s(code), s(id), s(&token)])?,
    ])
    .await?;
    if !invalid && job["publish_when_complete"] == 1 && env.ai("AI").is_ok() {
        if translation::prefetch(env, db, field(&job, "hotel_id"))
            .await
            .is_err()
        {
            db.prepare("UPDATE hotel_import_jobs SET warning=coalesce(warning||',','')||'TRANSLATION_UNAVAILABLE' WHERE id=?1 AND status='completed' AND completed_at=?2").bind(&[s(id),s(&stamp)])?.run().await?;
        }
    }
    Ok(())
}
