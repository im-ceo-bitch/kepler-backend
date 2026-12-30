//! Narrow public iOS projections. Never return raw D1 rows, internal account keys or R2 keys.
use serde_json::{json, Value};

pub const ROOT: &str = "/api/catalog/hotels/client/";

pub fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

pub fn valid_key(key: &str) -> bool {
    (1..=180).contains(&key.len())
        && key
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}

pub fn active(status: &str) -> bool {
    !matches!(
        status.trim().to_ascii_uppercase().as_str(),
        "" | "COMPLETED" | "CANCELLED" | "CANCELED" | "DELETED"
    )
}

/// The credential used to read the page must also work for each attachment.
/// A merged account timeline therefore uses /account/ even for old trip photos.
pub fn message(row: &Value, scope: &str) -> Value {
    let attachment = text(row, "attachment_id");
    let attachment = valid_key(attachment).then_some(attachment);
    json!({
        "id": row["id"], "bookingID": scope, "senderType": row["sender_type"],
        "senderName": row["sender_name"], "body": row["body"],
        "messageType": row["message_type"], "attachmentID": attachment,
        "attachmentURL": attachment.map(|id| format!("{ROOT}chats/{scope}/media/{id}")),
        "createdAt": row["created_at"], "readByStaff": row["read_by_staff"] == 1,
    })
}

pub fn notification(row: &Value) -> Value {
    // Swift requires these admin-only keys, but no recipient needs the sender login or aggregate counts.
    json!({
        "id":row["id"], "title":row["title"], "body":row["body"],
        "targetScope":row["target_scope"], "destination":row["destination"],
        "destinationBookingID":row["destination_booking_id"], "createdBy":"iumrah",
        "status":row["status"], "matchedDevices":0, "pushSentCount":0, "pushFailedCount":0,
        "createdAt":row["created_at"], "sentAt":row["sent_at"], "expiresAt":row["expires_at"],
        "isRead":row["is_read"]==1
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoped_photos_do_not_leak_storage_or_account_keys() {
        let row = json!({"booking_id":"care-pilgrim:44","attachment_id":"photo-1","read_by_staff":1,
            "id":"msg","object_key":"private/object","client_message_id":"local"});
        let msg = message(&row, "account");
        assert_eq!(
            msg["attachmentURL"],
            "/api/catalog/hotels/client/chats/account/media/photo-1"
        );
        assert_eq!(msg["bookingID"], "account");
        assert_eq!(msg["readByStaff"], true);
        assert!(!msg.to_string().contains("care-pilgrim"));
        assert!(msg.get("object_key").is_none() && msg.get("client_message_id").is_none());
        assert!(
            message(&json!({"attachment_id":"../photo"}), "account")["attachmentURL"].is_null()
        );
    }
    #[test]
    fn notification_types_match_client_without_admin_data() {
        let row =
            json!({"created_by":"staffID","push_sent_count":4,"is_read":1,"expires_at":"tomorrow"});
        let value = notification(&row);
        assert_eq!(value["isRead"], true);
        assert!(value["pushSentCount"].is_u64() && value["createdBy"].is_string());
        assert!(!value.to_string().contains("staffID"));
        assert_eq!(value["expiresAt"], "tomorrow");
    }
    #[test]
    fn active_matches_swift_care_policy() {
        for status in ["", "cancelled", " canceled ", "COMPLETED", "Deleted"] {
            assert!(!active(status));
        }
        for status in ["payment_pending", "availability_check", "IN_TRIP"] {
            assert!(active(status));
        }
        for key in ["", "care-pilgrim:1", "%2E", "..", "a/b"] {
            assert!(!valid_key(key));
        }
    }
}
