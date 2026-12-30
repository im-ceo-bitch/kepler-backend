//! A receipt and its review status already commit together in HOTELS_DB.
//! Poll this durable source instead of issuing a second write after upload.
use super::*;

const RECEIPT_DUE: &str = r#"SELECT r.id AS receipt_id,r.booking_id,d.device_token,d.environment,
 COALESCE(NULLIF(d.app_bundle_id,''),?1) AS app_bundle_id,d.updated_at
 FROM booking_payment_receipts r JOIN pilgrim_trips t ON t.booking_id=r.booking_id
 JOIN business_push_devices d ON d.enabled=1 AND d.created_at<=r.created_at
 LEFT JOIN ios_receipt_staff_delivery j ON j.receipt_id=r.id AND j.device_token=d.device_token
 WHERE r.review_status='submitted' AND t.status='payment_pending'
 AND r.object_key GLOB 'private/receipts/*/ios-*'
 AND r.created_at>=?2 AND r.created_at>=(SELECT handled_at FROM ios_delivery_events WHERE event_id='_started')
 AND NOT EXISTS(SELECT 1 FROM booking_tombstones b WHERE b.booking_id=r.booking_id)
 AND d.platform='ios' AND COALESCE(NULLIF(d.app_bundle_id,''),?1)=?1
 AND length(d.device_token) BETWEEN 32 AND 256 AND d.device_token NOT GLOB '*[^a-fA-F0-9]*'
 AND (j.receipt_id IS NULL OR (j.state='pending' AND j.attempts<8 AND j.due_at<=?3))
 ORDER BY r.created_at,r.id,d.device_token LIMIT 10"#;
const RECEIPT_CLAIM: &str = r#"INSERT INTO ios_receipt_staff_delivery
 (receipt_id,device_token,attempts,due_at,lease_token,updated_at)
 SELECT r.id,d.device_token,1,?3,?4,?5 FROM booking_payment_receipts r
 JOIN business_push_devices d ON d.device_token=?2 AND d.enabled=1 AND d.updated_at=?6
 JOIN pilgrim_trips t ON t.booking_id=r.booking_id AND t.status='payment_pending'
 WHERE r.id=?1 AND r.booking_id=?8 AND r.review_status='submitted'
 AND d.platform='ios' AND COALESCE(NULLIF(d.app_bundle_id,''),?7)=?7
 AND NOT EXISTS(SELECT 1 FROM booking_tombstones b WHERE b.booking_id=r.booking_id)
 ON CONFLICT(receipt_id,device_token) DO UPDATE SET attempts=attempts+1,
 due_at=excluded.due_at,lease_token=excluded.lease_token,updated_at=excluded.updated_at
 WHERE state='pending' AND attempts<8 AND due_at<=?5 RETURNING attempts"#;
const RECEIPT_RESULT: &str = r#"UPDATE ios_receipt_staff_delivery SET
 state=CASE WHEN attempts>=8 AND ?4='pending' THEN 'failed' ELSE ?4 END,
 lease_token=NULL,last_error=NULLIF(?5,''),updated_at=?6,due_at=?7
 WHERE receipt_id=?1 AND device_token=?2 AND lease_token=?3"#;

impl Outbox<'_> {
    pub(super) async fn receipts(&self) -> Result<()> {
        let t = now()?;
        let topic = sound::BUSINESS_TOPIC;
        let db = &self.hotels;
        let mut sess = provider::PushSession::default();
        // Prune after the 24-hour notification window has passed.
        run(
            db,
            "DELETE FROM ios_receipt_staff_delivery WHERE updated_at<?",
            &[&after(t, -7 * 1440)],
        )
        .await?;
        for device in rows(db, RECEIPT_DUE, &[topic, &after(t, -1440), &iso(t)]).await? {
            let token = f(&device, "device_token");
            if !provider::apple(token) {
                continue;
            }
            let booking = f(&device, "booking_id");
            let receipt = f(&device, "receipt_id");
            let stamp = f(&device, "updated_at");
            let lease = uuid()?;
            let started = now()?;
            let Some(job) = one(
                db,
                RECEIPT_CLAIM,
                &[
                    receipt,
                    token,
                    &after(started, 2),
                    &lease,
                    &iso(started),
                    stamp,
                    topic,
                    booking,
                ],
            )
            .await?
            else {
                continue;
            };
            let event = stable_id(&format!("payment_receipt:{receipt}:{token}"), false);
            let outcome = sess
                .to_topic(
                    self,
                    &device,
                    &event,
                    json!({"title":"Новый чек оплаты","body":format!("Бронь {booking}")}),
                    json!({"type":"payment_receipt","bookingID":booking}),
                    topic,
                )
                .await
                .unwrap_or_else(provider::Delivery::pending);
            let ended = now()?;
            let attempts = job["attempts"].as_u64().unwrap_or(1);
            run(
                db,
                RECEIPT_RESULT,
                &[
                    receipt,
                    token,
                    &lease,
                    outcome.state,
                    &outcome.error,
                    &iso(ended),
                    &next(ended, attempts.saturating_sub(1)),
                ],
            )
            .await?;
            let _ = run(
                db,
                STAFF_RESULT,
                &[
                    outcome.state,
                    &iso(ended),
                    &outcome.error,
                    if outcome.disable { "1" } else { "0" },
                    token,
                    stamp,
                ],
            )
            .await;
        }
        Ok(())
    }
}
