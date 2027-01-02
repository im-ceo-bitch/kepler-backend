use super::policy::{Grant, CHANGED, INVALID};
use super::presentation::state;
use super::*;

pub(super) async fn sweep(db: &D1Database, now: i64) -> Result<()> {
    // These jobs only reclaim storage. Reads and conditional writes check their
    // own deadlines, including when clients arrive midway through a time bucket.
    db.batch(vec![
        stmt(db,"DELETE FROM family_rooms_v7 WHERE until_ms<=?1",&[n(now)])?,
        stmt(db,"DELETE FROM family_codes_v7 WHERE expires_ms<=?1",&[n(now-DAY)])?,
        stmt(db,"DELETE FROM family_peers_v7 WHERE expires_ms<=?1",&[n(now)])?,
        stmt(db,"DELETE FROM family_requests_v7 WHERE expires_ms<=?1",&[n(now)])?,
        stmt(db,"DELETE FROM family_streams_v7 WHERE until_ms<=?1",&[n(now)])?,
        stmt(db,"DELETE FROM family_stops_v7 WHERE expires_ms<=?1",&[n(now)])?,
        stmt(db,"DELETE FROM family_signals_v7 WHERE expires_ms<=?1",&[n(now)])?,
        stmt(db,"DELETE FROM family_limits_v2 WHERE until_ms<=?1",&[n(now)])?,
        stmt(db,"UPDATE family_invitations_v2 SET state='expired',verification=NULL,changed_ms=?1
            WHERE (state IN ('issued','pending') AND expires_ms<=?1) OR
              (state IN ('issued','pending','active') AND id IN (SELECT invitation_id FROM family_permissions_v3 WHERE deadline_ms<=?1))",&[n(now)])?,
        stmt(db,"DELETE FROM family_invitations_v2 WHERE state IN ('expired','declined','revoked')
            AND changed_ms<=?1 AND NOT EXISTS (
                SELECT 1 FROM family_recaps_v4 a WHERE a.invitation_id=family_invitations_v2.id)",&[n(now-7*DAY)])?,
        stmt(db,"DELETE FROM family_streams_v6 WHERE until_ms<=?1",&[n(now)])?,
        stmt(db,"DELETE FROM family_stops_v6 WHERE expires_ms<=?1",&[n(now)])?,
        stmt(db,"DELETE FROM family_requests_v6 WHERE expires_ms<=?1",&[n(now)])?,
        stmt(db,"DELETE FROM family_arrivals_v6 WHERE expires_ms<=?1",&[n(now)])?,
        stmt(db,"DELETE FROM family_signals_v4 WHERE expires_ms<=?1",&[n(now)])?,
        stmt(db,"DELETE FROM family_points_v3 WHERE expires_ms<=?1",&[n(now)])?,
        stmt(db,"DELETE FROM family_devices_v2 WHERE expires_ms<=?1",&[n(now)])?,
        db.prepare("DELETE FROM family_observers_v2 WHERE account_id IS NULL AND NOT EXISTS
           (SELECT 1 FROM family_devices_v2 WHERE observer_id=family_observers_v2.id)"),
    ]).await?;
    Ok(())
}

fn contact(raw: &str) -> Option<(String, String)> {
    if raw.len() > 254 || raw.chars().any(|ch| ch.is_control()) {
        return None;
    }
    if raw.contains('@') {
        let normalized = normalize_email(raw)?;
        let (local, domain) = normalized.split_once('@')?;
        let hint = format!("{}•••@{}", local.chars().next()?, domain);
        Some((normalized, hint))
    } else {
        let v = normalize_phone(raw);
        if v != raw || !(9..=16).contains(&v.len()) || v.starts_with("+0") {
            return None;
        }
        let hint = format!("••• {}", &v[v.len() - 4..]);
        Some((v, hint))
    }
}

pub(super) async fn issue(c: &Context, body: &Value) -> Result<Response> {
    if c.account == 0 {
        return fail(401, "ACCOUNT_REQUIRED");
    }
    let booking = field(body, "bookingID");
    let key = field(body, "requestKey");
    let old = field(body, "replacing");
    if !code(key) || booking.is_empty() || booking.len() > 160 || (!old.is_empty() && !code(old)) {
        return fail(400, BAD);
    }
    let Some(data) = trip(c, c.account, booking).await? else {
        return fail(403, "OWNER_REQUIRED");
    };
    let (Some(g), Some(label)) = (Grant::issue(body), policy::label(body)) else {
        return fail(400, INVALID);
    };
    let member = integer(&data, "member_ms");
    if !g.permits_scope(member) {
        return fail(403, "OWNER_REQUIRED");
    }
    let deadline = g.deadline(c.now, &data);
    let hash = digest("invite", key);
    let mut target = None;
    let mut mask = None;
    let mut pid = None;
    if !body["contact"].is_null() {
        let Some((value, hint)) = contact(field(body, "contact").trim()) else {
            return fail(400, "INVALID_CONTACT");
        };
        let sql = if value.starts_with('+') {
            "SELECT pilgrim_id FROM iumrah_client_account_phones WHERE phone_normalized=?1 AND verified_at<>''"
        } else {
            "SELECT pilgrim_id FROM iumrah_client_account_emails WHERE email_normalized=?1 AND verified_at<>''"
        };
        pid = one(&c.db, sql, &[s(&value)])
            .await?
            .map(|r| integer(&r, "pilgrim_id"));
        if pid == Some(c.account) {
            return fail(400, "INVALID_CONTACT");
        }
        // The invitation secret salts the recipient digest. No plaintext
        // address is stored and a preview cannot be used for account lookup.
        target = Some(digest(key, &value));
        mask = Some(hint);
    }
    if let Some(row) = lookup(c, true, &hash).await? {
        if integer(&row, "owner_id") != c.account
            || field(&row, "booking_id") != booking
            || row["contact_hash"].as_str() != target.as_deref()
            || Grant::read(&row).as_ref() != Some(&g)
            || row["label"].as_str() != label.as_deref()
        {
            return fail(409, "INVITE_USED");
        }
        if !matches!(state(c, &row), "issued" | "pending" | "active") {
            return fail(410, "INVITE_UNAVAILABLE");
        }
        return Response::from_json(
            &json!({"ok":true,"code":key,"item":item(c,&row,true,false,Some(&data))}),
        );
    }
    let new_id = id()?;
    let mut batch = vec![];
    let mut replacing_revision = 0;
    let mut replacing_state = String::new();
    if !old.is_empty() {
        let Some(r) = lookup(c, false, old).await? else {
            return fail(404, "INVITE_UNAVAILABLE");
        };
        if integer(&r, "owner_id") != c.account || field(&r, "booking_id") != booking {
            return fail(403, "OWNER_REQUIRED");
        }
        if field(&r, "state") == "active" {
            return fail(409, "INVITE_USED");
        }
        replacing_revision = integer(&r, "revision");
        replacing_state = text(&r, "state");
        if replacing_revision < 1 || !policy::revision_matches(&r, body, replacing_revision > 1) {
            return fail(409, CHANGED);
        }
        if r["contact_hash"].is_null() != target.is_none() {
            return fail(400, "INVALID_CONTACT");
        }
    }
    // A retry with the same requestKey never revokes a different invitation.
    batch.push(stmt(&c.db,"INSERT INTO family_invitations_v2
       (id,code_hash,owner_id,booking_id,contact_hash,masked_contact,target_id,state,created_ms,changed_ms,expires_ms)
       SELECT ?1,?2,?3,?4,?5,?6,?7,'issued',?8,?8,?9
       WHERE EXISTS(SELECT 1 FROM pilgrim_trips t WHERE t.booking_id=?4 AND
       ((?11=0 AND t.pilgrim_id=?3) OR (?11>0 AND EXISTS(SELECT 1 FROM family_participants_v3 m WHERE
          m.booking_id=t.booking_id AND m.booking_owner_id=t.pilgrim_id AND m.participant_id=?3 AND m.verified_ms=?11)))
          AND t.status IN ('booking_confirmed','ready_to_travel','in_trip') AND t.completed_at IS NULL
          AND NOT EXISTS(SELECT 1 FROM booking_tombstones d WHERE d.booking_id=t.booking_id))
       AND (SELECT count(*) FROM family_invitations_v2 WHERE owner_id=?3 AND state IN ('pending','issued','active'))<100
       AND (?10='' OR EXISTS (SELECT 1 FROM family_invitations_v2 old JOIN family_permissions_v3 g ON g.invitation_id=old.id
            WHERE old.id=?10 AND old.owner_id=?3 AND old.booking_id=?4 AND old.state<>'active'
            AND g.revision=?12 AND old.state=?13))
       ON CONFLICT(code_hash) DO NOTHING",
       &[s(&new_id),s(&hash),n(c.account),s(booking),nullable(target.as_deref()),nullable(mask.as_deref()),
         pid.map(n).unwrap_or(JsValue::NULL),n(c.now),n(c.now+DAY),s(old),n(member),n(replacing_revision),s(&replacing_state)])?);
    batch.push(stmt(&c.db,"INSERT INTO family_permissions_v3(invitation_id,policy_json,label,deadline_ms,edited_ms,member_ms)
        SELECT id,?2,?3,?4,?5,?6 FROM family_invitations_v2 WHERE id=?1",
        &[s(&new_id),s(&g.json().to_string()),nullable(label.as_deref()),if body.get("access").is_some(){n(deadline)}else{JsValue::NULL},n(c.now),n(member)])?);
    if !old.is_empty() {
        batch.push(stmt(
            &c.db,
            "UPDATE family_invitations_v2 SET state='revoked',verification=NULL,changed_ms=?1
            WHERE id=?2 AND owner_id=?3 AND booking_id=?4 AND state IN ('issued','pending')
            AND EXISTS(SELECT 1 FROM family_invitations_v2 WHERE id=?5)",
            &[n(c.now), s(old), n(c.account), s(booking), s(&new_id)],
        )?);
    }
    c.db.batch(batch).await?;
    let Some(row) = lookup(c, true, &hash).await? else {
        if !old.is_empty() {
            return fail(409, CHANGED);
        }
        return fail(429, "RATE_LIMITED");
    };
    if integer(&row, "owner_id") != c.account
        || field(&row, "booking_id") != booking
        || row["contact_hash"].as_str() != target.as_deref()
        || Grant::read(&row).as_ref() != Some(&g)
        || row["label"].as_str() != label.as_deref()
    {
        return fail(409, "INVITE_USED");
    }
    Response::from_json(&json!({"ok":true,"code":key,"item":item(c,&row,true,false,Some(&data))}))
}

async fn matches_contact(c: &Context, row: &Value, key: &str) -> Result<bool> {
    if c.account == 0 || (!row["target_id"].is_null() && integer(row, "target_id") != c.account) {
        return Ok(false);
    }
    let contacts=rows(&c.db,"SELECT email_normalized AS value FROM iumrah_client_account_emails WHERE pilgrim_id=?1 AND verified_at<>''
       UNION ALL SELECT phone_normalized FROM iumrah_client_account_phones WHERE pilgrim_id=?1 AND verified_at<>''",&[n(c.account)]).await?;
    Ok(contacts
        .iter()
        .any(|x| secret_eq(&digest(key, field(x, "value")), field(row, "contact_hash"))))
}

pub(super) async fn redeem(c: &Context, body: &Value) -> Result<Response> {
    let key = field(body, "code");
    let action = field(body, "action");
    if !code(key) {
        return fail(400, BAD);
    }
    let Some(row) = lookup(c, true, &digest("invite", key)).await? else {
        return fail(404, "INVITE_UNAVAILABLE");
    };
    let owner = integer(&row, "owner_id");
    if c.account == owner {
        return fail(403, "WRONG_RECIPIENT");
    }
    let ident = field(&row, "id");
    let current = state(c, &row);
    let claimed = !c.observer.is_empty() && field(&row, "observer_id") == c.observer;
    match current {
        "expired" => return fail(410, "INVITE_EXPIRED"),
        "active" | "pending" if !claimed => return fail(409, "INVITE_USED"),
        "issued" | "pending" | "active" => {}
        _ => return fail(410, "INVITE_UNAVAILABLE"),
    }
    let Some(data) = trip(c, owner, field(&row, "booking_id")).await? else {
        return fail(410, "TRIP_UNAVAILABLE");
    };
    if action == "accept" {
        let Some(g) = Grant::read(&row) else {
            return fail(410, "INVITE_UNAVAILABLE");
        };
        if !policy::revision_matches(&row, body, !g.standard() || integer(&row, "revision") != 1) {
            return fail(409, CHANGED);
        }
    }
    let addressed = !row["contact_hash"].is_null();
    let matched = addressed && (claimed || matches_contact(c, &row, key).await?);
    if action == "preview" {
        let mut out = item(c, &row, false, true, None);
        if addressed {
            out["match"] = json!(if matched {
                "verified"
            } else if c.account == 0 {
                "required"
            } else {
                "mismatch"
            })
        }
        return Response::from_json(&json!({"ok":true,"item":out}));
    }
    if addressed && !matched {
        return if c.account == 0 {
            fail(401, "VERIFIED_CONTACT_REQUIRED")
        } else {
            fail(403, "WRONG_RECIPIENT")
        };
    }
    if action == "decline" {
        // An unclaimed forwarding link cannot be invalidated by a bystander.
        // Only its verified addressee or current claimant may consume it.
        if addressed || claimed {
            stmt(
                &c.db,
                "UPDATE family_invitations_v2 SET state='declined',verification=NULL,changed_ms=?1
              WHERE id=?2 AND ((state='issued' AND contact_hash IS NOT NULL AND expires_ms>?1) OR
              (state IN ('pending','active') AND observer_id=?3))",
                &[n(c.now), s(ident), s(&c.observer)],
            )?
            .run()
            .await?;
        }
        return success();
    }
    if claimed {
        let Some(latest) = presentation::for_recipient(c, ident, &c.observer).await? else {
            return fail(403, "WRONG_RECIPIENT");
        };
        if integer(&latest, "revision") != integer(&row, "revision")
            || !matches!(state(c, &latest), "pending" | "active")
        {
            return fail(409, CHANGED);
        }
        return Response::from_json(
            &json!({"ok":true,"item":item(c,&latest,false,false,Some(&data))}),
        );
    }
    if integer(&row, "paused") != 0 {
        return fail(403, policy::DENIED);
    }
    if c.account == 0 && c.device.is_empty() {
        return fail(401, "SESSION_INVALID");
    }
    let challenge = if addressed {
        None
    } else {
        Some(random_otp().ok_or_else(error)?)
    };
    let mut writes = vec![];
    let oid = id()?;
    // Every new principal, the installation association and the conditional
    // claim commit in one D1 transaction. All contenders resolve the winning
    // observer from the unique account or device key, never a caller-supplied ID.
    if c.account > 0 {
        writes.push(stmt(&c.db,"INSERT INTO family_observers_v2(id,account_id,created_ms,activated_ms)
           SELECT ?1,?2,?3,?3 WHERE EXISTS(SELECT 1 FROM family_invitations_v2 WHERE id=?4 AND state='issued' AND expires_ms>?3)
           ON CONFLICT(account_id) DO NOTHING",&[s(&oid),n(c.account),n(c.now),s(ident)])?);
    } else {
        writes.push(stmt(&c.db,"INSERT INTO family_observers_v2(id,created_ms)
           SELECT ?1,?2 WHERE NOT EXISTS (SELECT 1 FROM family_devices_v2 WHERE token_hash=?3)
           AND EXISTS(SELECT 1 FROM family_invitations_v2 WHERE id=?4 AND state='issued' AND expires_ms>?2 AND contact_hash IS NULL)",
           &[s(&oid),n(c.now),s(&c.device),s(ident)])?);
        writes.push(stmt(
            &c.db,
            "INSERT INTO family_devices_v2(token_hash,observer_id,expires_ms)
           SELECT ?1,?2,?3 WHERE EXISTS(SELECT 1 FROM family_observers_v2 WHERE id=?2)",
            &[s(&c.device), s(&oid), n(c.now + 30 * DAY)],
        )?);
    }
    writes.push(stmt(&c.db,"UPDATE family_invitations_v2 SET state='expired',verification=NULL,changed_ms=?1
        WHERE booking_id=?2 AND ((state='pending' AND expires_ms<=?1) OR
        (state IN ('pending','active') AND id IN (SELECT invitation_id FROM family_permissions_v3 WHERE deadline_ms<=?1)))",&[n(c.now),s(field(&row,"booking_id"))])?);
    writes.push(stmt(&c.db,"UPDATE OR IGNORE family_invitations_v2 SET
        observer_id=(SELECT id FROM family_observers_v2 WHERE account_id=?1 OR (account_id IS NULL AND id=(
            SELECT observer_id FROM family_devices_v2 WHERE token_hash=?2 AND upgraded_ms IS NULL AND expires_ms>?3))),
        state=CASE WHEN contact_hash IS NULL THEN 'pending' ELSE 'active' END,
        verification=?4,changed_ms=?3
        WHERE id=?5 AND state='issued' AND expires_ms>?3 AND owner_id<>?1
        AND (contact_hash IS NULL OR ?1>0)
        AND EXISTS(SELECT 1 FROM pilgrim_trips t JOIN family_permissions_v3 g ON g.invitation_id=?5
          WHERE t.booking_id=family_invitations_v2.booking_id AND g.revision=?6 AND g.paused=0
          AND (g.deadline_ms IS NULL OR g.deadline_ms>?3)
          AND t.status IN ('booking_confirmed','ready_to_travel','in_trip') AND t.completed_at IS NULL
          AND NOT EXISTS(SELECT 1 FROM booking_tombstones d WHERE d.booking_id=t.booking_id)
          AND ((g.member_ms=0 AND t.pilgrim_id=family_invitations_v2.owner_id)
           OR EXISTS(SELECT 1 FROM family_participants_v3 m WHERE m.booking_id=t.booking_id AND m.booking_owner_id=t.pilgrim_id
             AND m.participant_id=family_invitations_v2.owner_id AND m.verified_ms=g.member_ms)))",
        &[n(c.account),s(if c.account==0 {&c.device} else {""}),n(c.now),nullable(challenge.as_deref()),s(ident),n(integer(&row,"revision"))])?);
    c.db.batch(writes).await?;
    let principal = if c.account != 0 {
        one(
            &c.db,
            "SELECT id FROM family_observers_v2 WHERE account_id=?1",
            &[n(c.account)],
        )
        .await?
    } else {
        one(&c.db,"SELECT observer_id AS id FROM family_devices_v2 WHERE token_hash=?1 AND upgraded_ms IS NULL AND expires_ms>?2",&[s(&c.device),n(c.now)]).await?
    };
    let Some(principal) = principal else {
        return fail(409, "INVITE_USED");
    };
    let Some(updated) = presentation::for_recipient(c, ident, field(&principal, "id")).await?
    else {
        return fail(409, "INVITE_USED");
    };
    if integer(&row, "revision") != integer(&updated, "revision") {
        return fail(409, CHANGED);
    }
    if !matches!(state(c, &updated), "active" | "pending") {
        return fail(409, "INVITE_USED");
    }
    Response::from_json(&json!({"ok":true,"item":item(c,&updated,false,false,Some(&data))}))
}

pub(super) async fn manage(c: &Context, body: &Value) -> Result<Response> {
    let ident = field(body, "id");
    if !code(ident) {
        return fail(400, BAD);
    }
    let Some(row) = lookup(c, false, ident).await? else {
        return fail(404, "INVITE_UNAVAILABLE");
    };
    let action = field(body, "action");
    if action == "leave" {
        if c.observer.is_empty() || field(&row, "observer_id") != c.observer {
            return fail(403, "WRONG_RECIPIENT");
        }
        stmt(&c.db,"UPDATE family_invitations_v2 SET state='declined', verification=NULL,changed_ms=?1
           WHERE id=?2 AND observer_id=?3 AND state IN ('active','pending','expired') AND EXISTS(
             SELECT 1 FROM family_observers_v2 o WHERE o.id=?3 AND (o.account_id=?4 OR (o.account_id IS NULL AND ?4=0)))",
           &[n(c.now),s(ident),s(&c.observer),n(c.account)])?.run().await?;
        return success();
    }
    if c.account == 0 || integer(&row, "owner_id") != c.account {
        return fail(403, "OWNER_REQUIRED");
    }
    if action == "revoke" {
        stmt(
            &c.db,
            "UPDATE family_invitations_v2 SET state='revoked',verification=NULL,changed_ms=?1
           WHERE id=?2 AND owner_id=?3 AND state IN ('active','pending','issued','expired')",
            &[n(c.now), s(ident), n(c.account)],
        )?
        .run()
        .await?;
        return success();
    }
    let Some(data) = trip(c, c.account, field(&row, "booking_id")).await? else {
        return fail(410, "TRIP_UNAVAILABLE");
    };
    if action == "update" {
        return policy::update(c, body, &row, &data).await;
    }
    if action == "signal" {
        return policy::signal(c, body, &row, &data).await;
    }
    if action == "position" {
        return policy::position(c, body, &row, &data).await;
    }
    if action != "confirm" {
        return fail(400, BAD);
    }
    if !policy::revision_matches(&row, body, integer(&row, "revision") > 1) {
        return fail(409, CHANGED);
    }
    if integer(&row, "paused") != 0 {
        return fail(403, policy::DENIED);
    }
    match state(c, &row) {
        "expired" => return fail(410, "INVITE_EXPIRED"),
        "active" => {
            return Response::from_json(
                &json!({"ok":true,"item":item(c,&row,true,false,Some(&data))}),
            )
        }
        "pending" => {}
        _ => return fail(409, "INVITE_UNAVAILABLE"),
    }
    let challenge = field(body, "code");
    if challenge.len() != 6 || !secret_eq(challenge, field(&row, "verification")) {
        return fail(409, "WRONG_CODE");
    }
    stmt(&c.db,"UPDATE family_invitations_v2 SET state='active',verification=NULL,changed_ms=?1
        WHERE id=?2 AND owner_id=?3 AND state='pending' AND verification=?4 AND expires_ms>?1 AND contact_hash IS NULL
        AND EXISTS (SELECT 1 FROM family_permissions_v3 WHERE invitation_id=?2 AND revision=?5 AND paused=0
           AND (deadline_ms IS NULL OR deadline_ms>?1))",
        &[n(c.now),s(ident),n(c.account),s(challenge),n(integer(&row,"revision"))])?.run().await?;
    let Some(updated) = lookup(c, false, ident).await? else {
        return fail(410, "INVITE_UNAVAILABLE");
    };
    if integer(&updated, "revision") != integer(&row, "revision") {
        return fail(409, CHANGED);
    }
    if state(c, &updated) != "active" {
        return fail(409, "INVITE_UNAVAILABLE");
    }
    Response::from_json(&json!({"ok":true,"item":item(c,&updated,true,false,Some(&data))}))
}

async fn installation(c: &Context) -> Result<Option<Value>> {
    one(
        &c.db,
        "SELECT o.id,o.account_id,d.upgraded_ms FROM family_devices_v2 d JOIN family_observers_v2 o
        ON o.id=d.observer_id WHERE d.token_hash=?1 AND d.expires_ms>?2",
        &[s(&c.device), n(c.now)],
    )
    .await
}
pub(super) async fn upgrade(c: &Context) -> Result<Response> {
    let Some(previous) = installation(c).await? else {
        return fail(401, "SESSION_INVALID");
    };
    if !previous["upgraded_ms"].is_null() {
        return if integer(&previous, "account_id") == c.account {
            success()
        } else {
            fail(409, "SESSION_CONFLICT")
        };
    }
    let source = field(&previous, "id");
    // Bind the original record in place for a new account. If the account
    // already observes trips, merge into its unique row. A racing second login
    // can neither change the first account nor move its grants.
    let guard =
        "EXISTS(SELECT 1 FROM family_devices_v2 d JOIN family_observers_v2 o ON o.id=d.observer_id
        WHERE d.token_hash=?1 AND d.observer_id=?2 AND d.upgraded_ms IS NULL AND d.expires_ms>?3
          AND (o.account_id IS NULL OR o.account_id=?4))";
    let args = [s(&c.device), s(source), n(c.now), n(c.account)];
    let destination = "(SELECT id FROM family_observers_v2 WHERE account_id=?4)";
    // When two records point to one trip keep the confirmed grant. A pending
    // invitation must never displace a confirmed one or promote itself.
    c.db.batch(vec![
        stmt(&c.db,&format!("UPDATE family_observers_v2 SET account_id=?4,activated_ms=?3
            WHERE id=?2 AND account_id IS NULL AND {guard} AND NOT EXISTS(SELECT 1 FROM family_observers_v2 WHERE account_id=?4)"),&args)?,
        stmt(&c.db,&format!("UPDATE family_invitations_v2 SET state='revoked',verification=NULL,changed_ms=?3
            WHERE observer_id=?2 AND owner_id=?4 AND state IN ('active','pending','expired') AND {guard}"),&args)?,
        stmt(&c.db,&format!("UPDATE family_invitations_v2 SET state='revoked',verification=NULL,changed_ms=?3
            WHERE {guard} AND ?2<>{destination} AND observer_id={destination} AND state='pending'
              AND (booking_id,owner_id) IN (SELECT booking_id,owner_id FROM family_invitations_v2 WHERE observer_id=?2 AND state='active')"),&args)?,
        stmt(&c.db,&format!("UPDATE family_invitations_v2 SET state='revoked',verification=NULL,changed_ms=?3
            WHERE {guard} AND ?2<>{destination} AND observer_id=?2 AND state IN ('active','pending')
              AND (booking_id,owner_id) IN (SELECT booking_id,owner_id FROM family_invitations_v2 WHERE observer_id={destination} AND state IN ('pending','active'))"),&args)?,
        stmt(&c.db,&format!("UPDATE family_invitations_v2 SET observer_id={destination}
            WHERE observer_id=?2 AND {guard}"),&args)?,
        stmt(&c.db,&format!("UPDATE family_devices_v2 SET observer_id={destination},upgraded_ms=?3
            WHERE token_hash=?1 AND {guard}"),&args)?,
        stmt(&c.db,"DELETE FROM family_observers_v2 WHERE id=?1 AND account_id IS NULL
            AND NOT EXISTS (SELECT 1 FROM family_devices_v2 WHERE observer_id=?1)",&[s(source)])?,
    ]).await?;
    let Some(row) = installation(c).await? else {
        return fail(401, "SESSION_INVALID");
    };
    if row["upgraded_ms"].is_null() || integer(&row, "account_id") != c.account {
        return fail(409, "SESSION_CONFLICT");
    }
    success()
}
