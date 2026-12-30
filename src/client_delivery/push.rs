use super::*;
use provider::{Delivery, PushSession};

// Re-read device ownership just before sending, including for old queued jobs.
const TARGETS: &str = r#"SELECT d.device_token,d.environment,d.app_bundle_id,d.locale,d.installation_id,d.updated_at
 FROM client_notification_devices d JOIN iumrah_account_sessions s ON s.token_hash=d.account_session_hash AND s.pilgrim_id=d.pilgrim_id
 WHERE d.pilgrim_id=NULLIF(?1,'') AND d.is_authenticated=1 AND d.enabled=1 AND d.app_bundle_id=?2 AND d.device_token IS NOT NULL
 AND s.revoked_at IS NULL AND s.expires_at>?3 AND (?5='' OR d.device_token=?5)
 UNION ALL
 SELECT b.device_token,b.environment,b.app_bundle_id,b.locale,NULL AS installation_id,b.updated_at
 FROM client_push_subscriptions b WHERE ?1='' AND b.booking_id=?4 AND b.enabled=1 AND b.app_bundle_id=?2
 AND (?5='' OR b.device_token=?5)
 AND NOT EXISTS (SELECT 1 FROM client_notification_devices d WHERE d.device_token=b.device_token AND d.is_authenticated=1)
 ORDER BY updated_at DESC LIMIT 50"#;
const SUBSCRIBE_GUEST: &str = r#"INSERT INTO client_push_subscriptions
 (device_token,booking_id,environment,app_bundle_id,locale,enabled,created_at,updated_at)
 VALUES(?1,?2,?3,?4,?5,1,?6,?6) ON CONFLICT(device_token,booking_id) DO NOTHING"#;
const ENQUEUE: &str = r#"INSERT OR IGNORE INTO booking_push_delivery_v3
 (id,event_id,booking_id,event_type,expected_status,device_token,created_at,next_attempt_at,state,attempts)
 SELECT ?1,?2,?3,?4,NULLIF(?5,''),?6,?7,?7,'pending',0
 WHERE ?4<>'booking_created' OR NOT EXISTS(SELECT 1 FROM booking_initial_push_delivery
 WHERE booking_id=?3 AND device_token=?6 AND result IN ('accepted','sending'))"#;
const EXPIRE: &str = r#"UPDATE booking_push_delivery_v3 SET state='expired',lease_token=NULL,lease_until=NULL
 WHERE state='pending' AND (created_at<?1 OR attempts>=5) AND (lease_until IS NULL OR lease_until<?2)"#;
const DUE_PUSH: &str = r#"SELECT id FROM booking_push_delivery_v3 WHERE state='pending' AND next_attempt_at<=?1
 AND (lease_until IS NULL OR lease_until<?1) ORDER BY next_attempt_at,id LIMIT 20"#;
const CLAIM_PUSH: &str = r#"UPDATE booking_push_delivery_v3 SET lease_token=?1,lease_until=?2,attempts=attempts+1
 WHERE id=?3 AND state='pending' AND next_attempt_at<=?4 AND attempts<5
 AND (lease_until IS NULL OR lease_until<?4) RETURNING *"#;
const FINISH_PUSH: &str = r#"UPDATE booking_push_delivery_v3 SET state=?1,last_error=NULLIF(?2,''),next_attempt_at=?3,
 lease_token=NULL,lease_until=NULL WHERE id=?4 AND lease_token=?5"#;
const RESULT_INSTALLATION: &str = r#"UPDATE client_notification_devices SET last_success_at=CASE WHEN ?1='sent' THEN ?2 ELSE last_success_at END,
 last_error=NULLIF(?3,''), enabled=CASE WHEN ?4='1' THEN 0 ELSE enabled END WHERE installation_id=?5 AND device_token=?6 AND updated_at=?7"#;
const RESULT_TRIP: &str = r#"UPDATE client_push_subscriptions SET last_success_at=CASE WHEN ?1='sent' THEN ?2 ELSE last_success_at END,
 last_error=NULLIF(?3,''), enabled=CASE WHEN ?4='1' THEN 0 ELSE enabled END WHERE booking_id=?5 AND device_token=?6 AND updated_at=?7"#;
const TEST_TARGET: &str = r#"SELECT d.* FROM client_notification_devices d JOIN iumrah_account_sessions s
 ON s.token_hash=d.account_session_hash AND s.pilgrim_id=d.pilgrim_id
 WHERE d.installation_id=?1 AND d.pilgrim_id=?2 AND d.account_session_hash=?3 AND d.app_bundle_id=?4
 AND d.is_authenticated=1 AND d.enabled=1 AND d.device_token IS NOT NULL AND s.revoked_at IS NULL AND s.expires_at>?5"#;
const TEST_CLAIM: &str = r#"INSERT INTO ios_delivery_test_limits(installation_id,next_at) VALUES(?1,?2)
 ON CONFLICT(installation_id) DO UPDATE SET next_at=excluded.next_at WHERE ios_delivery_test_limits.next_at<=?3
 RETURNING installation_id"#;

fn owner(trip: &Value) -> String {
    trip["account_id"]
        .as_u64()
        .filter(|x| *x > 0)
        .map(|x| x.to_string())
        .unwrap_or_default()
}
fn alert(copy: &Value, lang: &str, kind: &str, trip: &Value) -> Option<Value> {
    let lang = locale(lang);
    let status = f(trip, "status");
    let title = f(&copy["titles"], lang);
    let body = f(&copy["labels"][lang], status);
    match kind {
        "booking_status" if !body.is_empty() => Some(json!({"title":title,"body":body})),
        "booking_created" if status == "availability_check" => {
            let (name, intro) = match lang {
                "en" => ("Booking created", "Checking availability."),
                "uz" => ("Bron yaratildi", "Mavjudlik tekshirilmoqda."),
                "uz-cyrl" => ("Брон яратилди", "Мавжудлик текширилмоқда."),
                _ => ("Бронирование создано", "Проверяем наличие."),
            };
            let title = trip["booking_number"]
                .as_u64()
                .map(|n| format!("{name} #{n:04}"))
                .unwrap_or_else(|| name.into());
            let body = match (f(trip, "start_date"), f(trip, "end_date")) {
                (" ", _) | ("", _) | (_, "") => intro.into(),
                (from, to) => format!("{intro} {from} — {to}"),
            };
            Some(json!({"title":title,"body":body}))
        }
        "availability_delay" | "itinerary_update" | "umrah_certificate" | "certificate_update"
        | "payment_review" | "travel_document" => Some(copy[kind][lang].clone()),
        _ => None,
    }
}
async fn persist(db: &Db, device: &Value, id: &str, r: &Delivery) -> Result<()> {
    let installation = f(device, "installation_id");
    let (sql, key) = if installation.is_empty() {
        (RESULT_TRIP, id)
    } else {
        (RESULT_INSTALLATION, installation)
    };
    run(
        db,
        sql,
        &[
            r.state,
            &iso(now()?),
            &r.error,
            if r.disable { "1" } else { "0" },
            key,
            f(device, "device_token"),
            f(device, "updated_at"),
        ],
    )
    .await
}
impl Outbox<'_> {
    async fn targets(&self, id: &str, trip: &Value, token: &str) -> Result<Vec<Value>> {
        rows(
            &self.hotels,
            TARGETS,
            &[&owner(trip), sound::PILGRIM_TOPIC, &iso(now()?), id, token],
        )
        .await
    }
    pub(super) async fn initial_push(&self, job: &Value, trip: &Value) -> Result<bool> {
        let id = f(job, "booking_id");
        let token = f(job, "device_token");
        if f(trip, "status") != "availability_check"
            || (!provider::apple(token) && !provider::android(token))
        {
            return Ok(true);
        }
        if owner(trip).is_empty() {
            run(
                &self.hotels,
                SUBSCRIBE_GUEST,
                &[
                    token,
                    id,
                    sound::environment(f(job, "environment")),
                    sound::PILGRIM_TOPIC,
                    f(job, "locale"),
                    &iso(now()?),
                ],
            )
            .await?;
        }
        self.enqueue_push(id, "booking_created", "availability_check", "", Some(token))
            .await
    }
    pub(super) async fn enqueue_push(
        &self,
        id: &str,
        kind: &str,
        status: &str,
        event: &str,
        target: Option<&str>,
    ) -> Result<bool> {
        let Some(trip) = self.trip(id).await? else {
            return Ok(false);
        };
        let now = iso(now()?);
        let mut batch = Vec::new();
        for device in self.targets(id, &trip, target.unwrap_or_default()).await? {
            let token = f(&device, "device_token");
            let initial = kind == "booking_created";
            let row = if initial {
                stable_id(&format!("booking-created:{id}:{token}"), true)
            } else {
                stable_id(&json!([kind, id, event, token]).to_string(), false)
            };
            if initial {
                batch.push(q(&self.hotels,"INSERT OR IGNORE INTO booking_initial_push_delivery(booking_id,device_token,created_at,result) VALUES(?,?,?,'queued')",&[id,token,&now])?);
            }
            batch.push(q(
                &self.hotels,
                ENQUEUE,
                &[
                    &row,
                    if initial { &row } else { event },
                    id,
                    kind,
                    status,
                    token,
                    &now,
                ],
            )?);
        }
        if batch.is_empty() {
            return Ok(false);
        }
        self.hotels.batch(batch).await?;
        Ok(true)
    }
    async fn attempt(&self, sess: &mut PushSession, job: &Value) -> Result<Delivery> {
        let id = f(job, "booking_id");
        let token = f(job, "device_token");
        let kind = f(job, "event_type");
        let status = f(job, "expected_status");
        let skip = Delivery {
            state: "skipped",
            error: String::new(),
            disable: false,
        };
        let Some(trip) = self.trip(id).await? else {
            return Ok(skip);
        };
        if token.is_empty() || (!status.is_empty() && f(&trip, "status") != status) {
            return Ok(skip);
        }
        let Some(device) = self.targets(id, &trip, token).await?.into_iter().next() else {
            return Ok(skip);
        };
        let Some(copy) = alert(&self.copy, f(&device, "locale"), kind, &trip) else {
            return Ok(skip);
        };
        let mut data = json!({"type":kind,"bookingID":id});
        if matches!(kind, "booking_status" | "booking_created") {
            data["status"] = trip["status"].clone();
            data["destination"] = json!("booking");
            data["destinationBookingID"] = json!(id);
        }
        if let Some(pid) = trip["account_id"].as_u64() {
            data["pilgrimID"] = json!(format!("{pid:08}"))
        }
        let result = sess
            .deliver(self, &device, f(job, "id"), copy, data)
            .await
            .unwrap_or_else(Delivery::pending);
        // A bookkeeping failure must not convert an accepted notification into a retry.
        let _ = persist(&self.hotels, &device, id, &result).await;
        if kind == "booking_created" && result.state == "sent" {
            let _=run(&self.hotels,"UPDATE booking_initial_push_delivery SET result='accepted' WHERE booking_id=? AND device_token=?",&[id,token]).await;
        }
        Ok(result)
    }
    pub(super) async fn push(&self) -> Result<()> {
        let mut session = PushSession::default();
        let t = now()?;
        let db = &self.hotels;
        run(db, EXPIRE, &[&after(t, -1440), &iso(t)]).await?;
        run(
            db,
            "DELETE FROM booking_push_delivery_v3 WHERE state<>'pending' AND created_at<?",
            &[&after(t, -7 * 1440)],
        )
        .await?;
        for row in rows(db, DUE_PUSH, &[&iso(t)]).await? {
            let id = f(&row, "id");
            let t = now()?;
            let lease = uuid()?;
            let Some(job) = one(db, CLAIM_PUSH, &[&lease, &after(t, 2), id, &iso(t)]).await? else {
                continue;
            };
            let r = self
                .attempt(&mut session, &job)
                .await
                .unwrap_or_else(|_| Delivery::pending());
            let retry_at = next(t, job["attempts"].as_u64().unwrap_or(1).saturating_sub(1));
            run(db, FINISH_PUSH, &[r.state, &r.error, &retry_at, id, &lease]).await?;
        }
        Ok(())
    }
}

pub async fn test(env: &Env, installation: &str, id: &str, session: &str) -> Result<Response> {
    if !enabled(env) {
        return fail(503, "APNS_DISABLED_IN_PREVIEW");
    }
    let out = Outbox::new(env)?;
    let t = now()?;
    let db = &out.hotels;
    let Some(device) = one(
        db,
        TEST_TARGET,
        &[installation, id, session, sound::PILGRIM_TOPIC, &iso(t)],
    )
    .await?
    else {
        return fail(403, "DEVICE_NOT_REGISTERED");
    };
    if !provider::configured(env, f(&device, "device_token")) {
        return fail(503, "PUSH_NOT_CONFIGURED");
    }
    if one(db, TEST_CLAIM, &[installation, &after(t, 1), &iso(t)])
        .await?
        .is_none()
    {
        return fail(429, "PUSH_RATE_LIMITED");
    }
    let text = match locale(f(&device, "locale")) {
        "en" => "Notifications are enabled.",
        "uz" => "Bildirishnomalar yoqilgan.",
        "uz-cyrl" => "Билдиришномалар ёқилган.",
        _ => "Уведомления включены.",
    };
    let result = PushSession::default()
        .deliver(
            &out,
            &device,
            &uuid()?,
            json!({"title":"iumrah","body":text}),
            json!({"type":"test"}),
        )
        .await
        .unwrap_or_else(Delivery::pending);
    let _ = persist(db, &device, "", &result).await;
    let sent = result.state == "sent";
    Response::from_json(
        &json!({"ok":sent,"sent":if sent{1}else{0},"errors":if sent {vec![]}else{vec![result.error]}}),
    )
}
