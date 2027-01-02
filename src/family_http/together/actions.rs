use super::*;

fn valid_peer(raw: &str) -> bool {
    (4..=12000).contains(&raw.len())
        && raw.len() % 4 == 0
        && raw
            .bytes()
            .all(|v| v.is_ascii_alphanumeric() || matches!(v, b'+' | b'/' | b'='))
}

fn peer_key(member: &str, target: &str, payload: &str) -> String {
    digest("together-peer", &format!("{member}:{target}:{payload}"))
}

pub(super) async fn withdraw(c: &Context, b: &Value, room: &str, op: &str) -> Result<Response> {
    let target = field(b, "target");
    match op {
        "leave" => {
            c.db.batch(vec![
                scoped(c,room,"DELETE FROM family_rooms_v7 WHERE id IN (SELECT room FROM actor WHERE owner_id=?1)",&[])?,
                scoped(c,room,"DELETE FROM family_members_v7 WHERE id IN (SELECT me FROM actor WHERE owner_id<>?1)",&[])?,
            ]).await?;
            return success();
        }
        "remove" => {
            if !code(target) {
                return fail(400, BAD);
            }
            if scoped(
                c,
                room,
                "DELETE FROM family_members_v7 WHERE id=?5 AND room_id=?4
              AND EXISTS(SELECT 1 FROM actor WHERE me<>?5 AND owner_id=?1) RETURNING id",
                &[s(target)],
            )?
            .first::<Value>(None)
            .await?
            .is_none()
            {
                return fail(403, DENIED);
            }
        }
        "stop" => {
            let key = field(b, "requestKey");
            if b.get("requestKey").is_some() && !code(key) {
                return fail(400, BAD);
            }
            if key.is_empty() {
                scoped(
                    c,
                    room,
                    "DELETE FROM family_streams_v7 WHERE member IN (SELECT me FROM actor)",
                    &[],
                )?
                .run()
                .await?;
            } else {
                let Some(me) = scoped(c, room, "SELECT me FROM actor", &[])?
                    .first::<Value>(None)
                    .await?
                else {
                    return fail(403, DENIED);
                };
                let hash = session_key(field(&me, "me"), key);
                // Stop-before-start is also terminal for this request key.
                c.db.batch(vec![
                    scoped(c,room,"INSERT OR IGNORE INTO family_stops_v7(key_hash,expires_ms) SELECT ?5,?3+86400000 FROM actor",&[s(&hash)])?,
                    scoped(c,room,"DELETE FROM family_streams_v7 WHERE key_hash=?5 AND member IN (SELECT me FROM actor)",&[s(&hash)])?,
                ]).await?;
            }
        }
        "endPeer" => {
            let peer = field(b, "peer");
            if !code(target) || !valid_peer(peer) {
                return fail(400, BAD);
            }
            let Some(row) = scoped(c, room, "SELECT me FROM actor", &[])?
                .first::<Value>(None)
                .await?
            else {
                return fail(403, DENIED);
            };
            let hash = peer_key(field(&row, "me"), target, peer);
            // Reject delayed heartbeats and invitations after a sheet closes.
            // A different discovery token for a new attempt is unaffected.
            c.db.batch(vec![
                scoped(c,room,"INSERT OR IGNORE INTO family_stops_v7(key_hash,expires_ms) SELECT ?5,?3+120000 FROM actor",&[s(&hash)])?,
                scoped(c,room,"UPDATE family_requests_v7 SET dismissed=1 WHERE kind='nearby' AND target=?5
                    AND sender IN (SELECT me FROM actor)
                    AND (peer_hash=?7 OR (peer_hash IS NULL AND EXISTS(SELECT 1 FROM family_peers_v7 p
                      WHERE p.sender=family_requests_v7.sender AND p.target=?5 AND p.payload=?6)))",&[s(target),s(peer),s(&hash)])?,
                scoped(c,room,"DELETE FROM family_peers_v7 WHERE sender IN (SELECT me FROM actor) AND target=?5 AND payload=?6",&[s(target),s(peer)])?,
            ]).await?;
            return success();
        }
        _ => return fail(400, BAD),
    }
    let Some(end) = verified(c, room).await?.remove(room) else {
        return fail(403, DENIED);
    };
    reply(c, room, end, json!({"ok":true})).await
}

fn session_key(member: &str, key: &str) -> String {
    digest("together-stream", &format!("{member}:{key}"))
}

fn point(b: &Value) -> Option<[JsValue; 2]> {
    let lat = b["latitude"].as_f64()?;
    let lon = b["longitude"].as_f64()?;
    if lat.abs() > 90. || lon.abs() > 180. {
        return None;
    }
    Some([JsValue::from_f64(lat), JsValue::from_f64(lon)])
}

pub(super) async fn run(
    c: &Context,
    b: &Value,
    room: &str,
    op: &str,
    end: i64,
) -> Result<Response> {
    let Some(who) = scoped(c, room, "SELECT me FROM actor", &[])?
        .first::<Value>(None)
        .await?
    else {
        return fail(403, DENIED);
    };
    let me = field(&who, "me");
    let target = field(b, "target");
    if b.get("target").is_some() && (!code(target) || target == me) {
        return fail(400, BAD);
    }
    match op {
        "start" => {
            let key = field(b, "requestKey");
            let deadline = integer(b, "until");
            let Some(targets) = b["targets"].as_array() else {
                return fail(400, BAD);
            };
            let unique = targets
                .iter()
                .filter_map(Value::as_str)
                .collect::<HashSet<_>>();
            if !code(key)
                || deadline <= c.now
                || deadline > c.now + DAY + 60_000
                || unique.len() != targets.len()
                || targets.is_empty()
                || targets.len() >= 24
                || unique.iter().any(|t| !code(t) || *t == me)
            {
                return fail(400, BAD);
            }
            let hash = session_key(me, key);
            let list = b["targets"].to_string();
            let until = deadline.min(end).min(c.now + DAY);
            c.db.batch(vec![
                scoped(c,room,"DELETE FROM family_streams_v7 WHERE member IN (SELECT me FROM actor) AND until_ms<=?3",&[])?,
                scoped(c,room,"INSERT OR IGNORE INTO family_streams_v7(member,key_hash,started_ms,until_ms)
                    SELECT me,?5,?3,min(until_ms,?6) FROM actor WHERE NOT EXISTS(SELECT 1 FROM family_stops_v7 WHERE key_hash=?5)
                      AND (SELECT count(*) FROM family_members_v7 WHERE room_id=?4 AND id IN (SELECT value FROM json_each(?7)))=json_array_length(?7)",
                      &[s(&hash),n(until),s(&list)])?,
                scoped(c,room,"INSERT OR IGNORE INTO family_audience_v7(member,target)
                    SELECT a.me,m.id FROM actor a JOIN family_streams_v7 x ON x.member=a.me
                      JOIN family_members_v7 m ON m.room_id=a.room AND m.id<>a.me
                    WHERE x.key_hash=?5 AND m.id IN (SELECT value FROM json_each(?6))
                      AND NOT EXISTS(SELECT 1 FROM family_audience_v7 aud WHERE aud.member=a.me)",&[s(&hash),s(&list)])?,
            ]).await?;
            if scoped(c,room,"SELECT x.member FROM family_streams_v7 x JOIN actor a ON a.me=x.member
                WHERE x.key_hash=?5 AND x.until_ms>?3
                  AND (SELECT count(*) FROM family_audience_v7 WHERE member=x.member)=json_array_length(?6)
                  AND NOT EXISTS(SELECT 1 FROM family_audience_v7 WHERE member=x.member AND target NOT IN (SELECT value FROM json_each(?6)))",
                &[s(&hash),s(&list)])?.first::<Value>(None).await?.is_none(){return fail(409,CHANGED)}
        }
        "position" => {
            let key = field(b, "requestKey");
            let Some([lat, lon]) = point(b) else {
                return fail(400, BAD);
            };
            let Some(accuracy) = b["accuracyMeters"].as_f64() else {
                return fail(400, BAD);
            };
            let measured = integer(b, "measuredAt");
            let battery = match b.get("batteryPercent") {
                None | Some(Value::Null) => JsValue::NULL,
                Some(v) => match v.as_i64() {
                    Some(k @ 0..=100) => n(k),
                    _ => return fail(400, BAD),
                },
            };
            if !code(key)
                || !(0.0..=100_000.).contains(&accuracy)
                || measured < c.now - 300_000
                || measured > c.now + 10_000
            {
                return fail(400, BAD);
            }
            let hash = session_key(me, key);
            if scoped(c,room,"INSERT INTO family_points_v7(member,latitude,longitude,accuracy_m,measured_ms,battery)
                SELECT a.me,?5,?6,?7,?8,?9 FROM actor a JOIN family_streams_v7 x ON x.member=a.me
                WHERE x.key_hash=?10 AND x.until_ms>?3 AND ?8>=x.started_ms AND ?8<x.until_ms
                ON CONFLICT(member) DO UPDATE SET latitude=excluded.latitude,longitude=excluded.longitude,
                    accuracy_m=excluded.accuracy_m,measured_ms=excluded.measured_ms,battery=excluded.battery
                WHERE excluded.measured_ms>family_points_v7.measured_ms RETURNING member",
                &[lat,lon,JsValue::from_f64(accuracy),n(measured),battery,s(&hash)])?.first::<Value>(None).await?.is_none(){return fail(409,CHANGED)}
        }
        "meeting" => {
            let Some([lat, lon]) = point(b) else {
                return fail(400, BAD);
            };
            let Some(Some(label)) = policy::label(b) else {
                return fail(400, BAD);
            };
            c.db.batch(vec![
                scoped(c,room,"INSERT INTO family_meetings_v7(room_id,author,latitude,longitude,label,at_ms)
                    SELECT room,me,?5,?6,?7,?3 FROM actor WHERE true
                    ON CONFLICT(room_id) DO UPDATE SET author=excluded.author,latitude=excluded.latitude,
                    longitude=excluded.longitude,label=excluded.label,at_ms=excluded.at_ms
                    WHERE excluded.at_ms>family_meetings_v7.at_ms
                      AND (excluded.author<>family_meetings_v7.author OR excluded.latitude<>family_meetings_v7.latitude
                        OR excluded.longitude<>family_meetings_v7.longitude OR excluded.label<>family_meetings_v7.label)",&[lat,lon,s(&label)])?,
                push::enqueue(c,room,op,"",end)?,
                scoped(c,room,"DELETE FROM family_signals_v7 WHERE kind IN ('arrived','going')
                   AND member IN (SELECT m.id FROM family_members_v7 m JOIN actor a ON a.room=m.room_id
                        JOIN family_meetings_v7 z ON z.room_id=a.room AND z.at_ms=?3 AND z.author=a.me)",&[])?,
            ]).await?;
        }
        "signal" => {
            let kind = field(b, "kind");
            if kind == "clear" {
                scoped(
                    c,
                    room,
                    "DELETE FROM family_signals_v7 WHERE member IN (SELECT me FROM actor)",
                    &[],
                )?
                .run()
                .await?;
                return reply(c, room, end, json!({"ok":true})).await;
            }
            if !matches!(kind, "help" | "ok" | "arrived" | "going") {
                return fail(400, BAD);
            }
            let mut commands=vec![scoped(
                c,
                room,
                "INSERT INTO family_signals_v7(member,kind,at_ms,expires_ms)
                SELECT me,?5,?3,min(until_ms,?3+3600000) FROM actor WHERE true
                ON CONFLICT(member) DO UPDATE SET kind=excluded.kind,at_ms=excluded.at_ms,
                expires_ms=excluded.expires_ms WHERE excluded.at_ms>=family_signals_v7.at_ms
                  AND (excluded.kind<>'help' OR family_signals_v7.kind<>'help' OR family_signals_v7.at_ms<=excluded.at_ms-20000)",
                &[s(kind)],
            )?];
            if kind == "help" {
                commands.push(push::enqueue(c, room, kind, "", end)?);
            }
            c.db.batch(commands).await?;
        }
        "sound" => {
            let Some(enabled) = b["enabled"].as_bool() else {
                return fail(400, BAD);
            };
            scoped(
                c,
                room,
                "UPDATE family_members_v7 SET sound=?5 WHERE id IN (SELECT me FROM actor)",
                &[n(i64::from(enabled))],
            )?
            .run()
            .await?;
        }
        "askSound" | "askNearby" => {
            if !code(target) {
                return fail(400, BAD);
            }
            let kind = if op == "askSound" { "sound" } else { "nearby" };
            let hash = match b.get("peer") {
                None => JsValue::NULL,
                Some(Value::String(raw)) if op == "askNearby" && valid_peer(raw) => {
                    s(&peer_key(me, target, raw))
                }
                _ => return fail(400, BAD),
            };
            let sent=c.db.batch(vec![scoped(c,room,"INSERT INTO family_requests_v7(sender,target,kind,at_ms,expires_ms,peer_hash)
                SELECT a.me,m.id,?6,?3,?3+120000,?7 FROM actor a JOIN family_members_v7 m ON m.room_id=a.room
                WHERE m.id=?5 AND m.id<>a.me AND (?6<>'sound' OR m.sound=1)
                  AND NOT EXISTS(SELECT 1 FROM family_stops_v7 WHERE key_hash=?7)
                ON CONFLICT(sender,target,kind) DO UPDATE SET at_ms=excluded.at_ms,
                expires_ms=excluded.expires_ms,dismissed=0,peer_hash=excluded.peer_hash
                  WHERE family_requests_v7.at_ms<=?3-20000 RETURNING sender",&[s(target),s(kind),hash])?,
                push::enqueue(c,room,op,target,end)?]).await?;
            if sent[0].results::<Value>()?.is_empty() {
                if scoped(
                    c,
                    room,
                    "SELECT sender FROM family_requests_v7 WHERE sender IN (SELECT me FROM actor)
                    AND target=?5 AND kind=?6 AND at_ms>?3-20000",
                    &[s(target), s(kind)],
                )?
                .first::<Value>(None)
                .await?
                .is_some()
                {
                    return fail(429, "RATE_LIMITED");
                }
                return fail(403, DENIED);
            }
        }
        "clearSound" | "clearNearby" => {
            let at = integer(b, "at");
            if !code(target) || at <= 0 {
                return fail(400, BAD);
            }
            let kind = if op == "clearSound" {
                "sound"
            } else {
                "nearby"
            };
            let accepted = scoped(
                c,
                room,
                "UPDATE family_requests_v7 SET dismissed=1 WHERE target IN (SELECT me FROM actor)
                AND sender=?5 AND kind=?6 AND at_ms=?7 AND dismissed=0 AND expires_ms>?3
                RETURNING sender",
                &[s(target), s(kind), n(at)],
            )?
            .first::<Value>(None)
            .await?;
            if op == "clearSound" && accepted.is_none() {
                return fail(409, CHANGED);
            }
        }
        "peer" => {
            let raw = field(b, "peer");
            if !code(target) || !valid_peer(raw) {
                return fail(400, BAD);
            }
            if scoped(c,room,"INSERT INTO family_peers_v7(sender,target,payload,expires_ms)
                SELECT a.me,m.id,?6,?3+18000 FROM actor a JOIN family_members_v7 m ON m.room_id=a.room
                WHERE m.id=?5 AND m.id<>a.me
                  AND NOT EXISTS(SELECT 1 FROM family_stops_v7 WHERE key_hash=?7)
                ON CONFLICT(sender) DO UPDATE SET target=excluded.target,payload=excluded.payload,
                expires_ms=excluded.expires_ms WHERE excluded.expires_ms>=family_peers_v7.expires_ms RETURNING sender",
                &[s(target),s(raw),s(&peer_key(me,target,raw))])?.first::<Value>(None).await?.is_none(){return fail(403,DENIED)}
            let query = "SELECT b.payload FROM actor a JOIN family_peers_v7 own ON own.sender=a.me
                  JOIN family_peers_v7 b ON b.target=a.me AND b.sender=own.target
                WHERE own.target=?5 AND own.payload=?6 AND b.expires_ms>?3 AND own.expires_ms>?3";
            let args = [s(target), s(raw)];
            if let Some(row) = scoped(c, room, query, &args)?.first::<Value>(None).await? {
                scoped(c,room,"UPDATE family_requests_v7 SET dismissed=1 WHERE kind='nearby' AND at_ms<=?3
                    AND ((sender IN (SELECT me FROM actor) AND target=?5 AND (peer_hash IS NULL OR peer_hash=?6))
                      OR (target IN (SELECT me FROM actor) AND sender=?5 AND (peer_hash IS NULL OR peer_hash=?7)))",
                    &[s(target),s(&peer_key(me,target,raw)),s(&peer_key(target,me,field(&row,"payload")))])?.run().await?;
                return Response::from_json(&json!({"ok":true,"peer":row["payload"]}));
            }
            return success();
        }
        _ => return fail(400, BAD),
    }
    reply(c, room, end, json!({"ok":true})).await
}
