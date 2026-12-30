//! Reuse the deployed outbox. A per-attempt lease in last_error prevents two
//! concurrent scheduler/claim workers from sending the same queued message.
use super::*;
use chrono::SecondsFormat;
use worker::D1Database;

const PICK:&str="
 SELECT o.booking_id,o.status,s.telegram_id,s.connected_at,o.created_at,b.lang,
        a.booking_token_ciphertext AS ciphertext, a.booking_token_iv AS iv
 FROM booking_telegram_outbox o JOIN bookings b ON b.id=o.booking_id AND b.status=o.status
 JOIN booking_telegram_subscriptions s ON s.booking_id=o.booking_id AND s.disabled_at IS NULL
 LEFT JOIN telegram_mini_active a ON a.booking_id=o.booking_id
 WHERE o.delivered_at IS NULL AND o.attempts<8 AND (o.last_error NOT LIKE 'lease:%' OR substr(o.last_error,7,24)<?1)
 AND COALESCE(a.notifications_enabled,1)=1 AND (?2='' OR o.booking_id=?2)
 ORDER BY o.created_at LIMIT 25";
const LOCK: &str = "
 UPDATE booking_telegram_outbox SET attempts=attempts+1,last_error=?1
 WHERE booking_id=?2 AND status=?3 AND created_at=?4 AND delivered_at IS NULL AND attempts<8
 AND (last_error NOT LIKE 'lease:%' OR substr(last_error,7,24)<?5)
 AND EXISTS (SELECT 1 FROM bookings b JOIN booking_telegram_subscriptions s ON s.booking_id=b.id
 WHERE b.id=?2 AND b.status=?3 AND s.telegram_id=?6 AND s.connected_at=?7 AND s.disabled_at IS NULL)
 RETURNING attempts";
const STATUS_SET:&str="
 INSERT OR IGNORE INTO booking_telegram_outbox(booking_id,status,created_at)
 SELECT b.id,b.status,?1 FROM booking_telegram_subscriptions s JOIN bookings b ON b.id=s.booking_id
 WHERE s.disabled_at IS NULL AND b.status IN ('AVAILABILITY_CHECK','PAYMENT_PENDING','BOOKING_CONFIRMED','READY_TO_TRAVEL','IN_TRIP','COMPLETED','CANCELLED')
 AND NOT EXISTS(SELECT 1 FROM booking_telegram_outbox o WHERE o.booking_id=b.id AND o.status=b.status)
 ORDER BY b.updated_at DESC LIMIT 100";

pub(crate) async fn tick(env: &Env) -> Result<()> {
    let Some(token) = bot_token(env, false) else {
        return Ok(());
    };
    let db = env.d1("BOOKINGS_DB")?;
    let now = quote::clock()?.1;
    db.prepare(STATUS_SET).bind(&[s(&now)])?.run().await?;
    drain(env, &db, &token, "").await
}

async fn close(db: &D1Database, id: &str, chat: &str, connected: &str, stamp: &str) -> Result<()> {
    db.prepare("UPDATE booking_telegram_subscriptions SET disabled_at=?1 WHERE booking_id=?2 AND telegram_id=?3 AND connected_at=?4 AND disabled_at IS NULL")
        .bind(&[s(stamp),s(id),s(chat),s(connected)])?.run().await?;
    Ok(())
}
pub(super) async fn drain(env: &Env, db: &D1Database, token: &str, filter: &str) -> Result<()> {
    let store = Storage::new(env);
    let rows = db
        .prepare(PICK)
        .bind(&[s(&quote::clock()?.1), s(filter)])?
        .all()
        .await?
        .results::<Value>()?;
    for r in rows {
        let id = field(&r, "booking_id");
        let status = field(&r, "status");
        let chat = field(&r, "telegram_id");
        let connected = field(&r, "connected_at");
        let Some(text) = message(id, status, field(&r, "lang")) else {
            continue;
        };
        if !chat.parse::<u64>().is_ok_and(|v| v > 0 && v < 1 << 53) {
            continue;
        }
        let (t, stamp) = quote::clock()?;
        if store
            .hotels()?
            .prepare(crate::booking_identity::TOMBSTONE)
            .bind(&[s(id)])?
            .first::<Value>(None)
            .await?
            .is_some()
        {
            close(db, id, chat, connected, &stamp).await?;
            continue;
        }
        if !r["ciphertext"].is_null() {
            let Some(k) = key(env) else { continue };
            let Some(c) = open(&k, &r).await else {
                continue;
            };
            if !valid(&store, id, &c).await? {
                close(db, id, chat, connected, &stamp).await?;
                continue;
            }
        }
        let Some(nonce) = kepler_identity::random_hex_32() else {
            continue;
        };
        let expires =
            (t + chrono::Duration::seconds(90)).to_rfc3339_opts(SecondsFormat::Millis, true);
        let lease = format!("lease:{expires}:{nonce}");
        if db
            .prepare(LOCK)
            .bind(&[
                s(&lease),
                s(id),
                s(status),
                s(field(&r, "created_at")),
                s(&stamp),
                s(chat),
                s(connected),
            ])?
            .first::<Value>(None)
            .await?
            .is_none()
        {
            continue;
        }
        let result = api(
            token,
            "sendMessage",
            json!({"chat_id":chat,"text":text,"disable_web_page_preview":true}),
        )
        .await;
        let (sent, error) = match result {
            Ok(_) => (s(&quote::clock()?.1), String::new()),
            Err(code) => {
                if matches!(code, 400 | 403) {
                    close(db, id, chat, connected, &stamp).await?
                }
                (
                    JsValue::NULL,
                    if code == 0 {
                        "NETWORK_ERROR".to_string()
                    } else {
                        format!("HTTP_{code}")
                    },
                )
            }
        };
        db.prepare("UPDATE booking_telegram_outbox SET delivered_at=?1,last_error=?2 WHERE booking_id=?3 AND status=?4 AND last_error=?5 AND delivered_at IS NULL")
            .bind(&[sent,s(&error),s(id),s(status),s(&lease)])?.run().await?;
        if result.err() == Some(429) {
            break;
        }
    }
    Ok(())
}

pub(super) fn message(id: &str, status: &str, lang: &str) -> Option<String> {
    if !quote::valid_booking_id(id) {
        return None;
    }
    let index = match status {
        "AVAILABILITY_CHECK" => 0,
        "PAYMENT_PENDING" => 1,
        "BOOKING_CONFIRMED" => 2,
        "READY_TO_TRAVEL" => 3,
        "COMPLETED" => 4,
        "IN_TRIP" => 5,
        "CANCELLED" => 6,
        _ => return None,
    };
    let labels = match lang {
        "ru" => [
            "Бронирование создано. Проверяем доступность.",
            "Проверка завершена. Ожидается оплата.",
            "Бронирование подтверждено.",
            "Поездка готова. Проверьте документы в iumrah.",
            "Поездка завершена. Спасибо, что выбрали iumrah.",
            "Вы в поездке.",
            "Бронирование отменено.",
            "Подробности",
        ],
        "uz" => [
            "Bron yaratildi. Mavjudlik tekshirilmoqda.",
            "Tekshiruv tugadi. To‘lov kutilmoqda.",
            "Broningiz tasdiqlandi.",
            "Safaringiz tayyor. Hujjatlarni iumrah’da tekshiring.",
            "Safar yakunlandi. iumrah’ni tanlaganingiz uchun rahmat.",
            "Safaringiz davom etmoqda.",
            "Bron bekor qilindi.",
            "Batafsil",
        ],
        "uz-cyrl" | "uz_cyrl" => [
            "Брон яратилди. Мавжудлик текширилмоқда.",
            "Текширув тугади. Тўлов кутилмоқда.",
            "Бронингиз тасдиқланди.",
            "Сафарингиз тайёр. Ҳужжатларни iumrah’да текширинг.",
            "Сафар якунланди. iumrah’ни танлаганингиз учун раҳмат.",
            "Сафарингиз давом этмоқда.",
            "Брон бекор қилинди.",
            "Батафсил",
        ],
        "tr" => [
            "Rezervasyon oluşturuldu. Müsaitlik kontrol ediliyor.",
            "Kontrol tamamlandı. Ödeme bekleniyor.",
            "Rezervasyonunuz onaylandı.",
            "Seyahatiniz hazır. Belgelerinizi iumrah üzerinden kontrol edin.",
            "Seyahat tamamlandı. iumrah’ı tercih ettiğiniz için teşekkürler.",
            "Seyahatiniz devam ediyor.",
            "Rezervasyonunuz iptal edildi.",
            "Ayrıntılar",
        ],
        "id" => [
            "Pemesanan dibuat. Ketersediaan sedang diperiksa.",
            "Pemeriksaan selesai. Menunggu pembayaran.",
            "Pemesanan Anda telah dikonfirmasi.",
            "Perjalanan Anda sudah siap. Periksa dokumen di iumrah.",
            "Perjalanan selesai. Terima kasih telah memilih iumrah.",
            "Perjalanan Anda sedang berlangsung.",
            "Pemesanan Anda dibatalkan.",
            "Rincian",
        ],
        "ms" => [
            "Tempahan dibuat. Ketersediaan sedang disemak.",
            "Semakan selesai. Menunggu pembayaran.",
            "Tempahan anda telah disahkan.",
            "Perjalanan anda sudah tersedia. Semak dokumen di iumrah.",
            "Perjalanan selesai. Terima kasih kerana memilih iumrah.",
            "Perjalanan anda sedang berlangsung.",
            "Tempahan anda dibatalkan.",
            "Butiran",
        ],
        _ => [
            "Booking created. Checking availability.",
            "Availability checked. Awaiting payment.",
            "Your booking is confirmed.",
            "Your trip is ready. Check your documents in iumrah.",
            "Trip completed. Thank you for choosing iumrah.",
            "Your trip is in progress.",
            "Your booking was cancelled.",
            "Details",
        ],
    };
    Some(format!(
        "✈️ IUMRAH · {id}\n\n{}\n\n{}: https://iumrah.app/booking/{id}",
        labels[index], labels[7]
    ))
}
