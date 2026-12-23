//! Personal Business access on top of verified account sessions. Local D1 only.
use crate::{
    business_http::{enabled, fail, query},
    storage::Storage,
};
use kepler_identity::{
    bearer, contact::normalize_email, legacy_password_digest, random_token, secret_eq, sha256_hex,
};
use serde_json::{json, Value};
use worker::{D1Database, Env, Error, Request, Response, Result};
pub const ROOT: &str = "/api/business/v1/";
const RATE:&str="INSERT INTO kb_attempt VALUES(?1,unixepoch(),1) ON CONFLICT(hash) DO UPDATE SET hits=CASE WHEN window_s<=unixepoch()-900 THEN 1 ELSE hits+1 END,window_s=CASE WHEN window_s<=unixepoch()-900 THEN unixepoch() ELSE window_s END RETURNING hits";
const PERSON: &str = "INSERT INTO kb_people(uid,pid) VALUES(?1,?2) ON CONFLICT(pid) DO NOTHING";
const ELEVATE:&str="INSERT INTO kb_elevation(hash,uid,device,email,changed,until_s)
 SELECT ?1,p.uid,?2,m.email_normalized,a.password_updated_at,unixepoch()+900 FROM kb_people p JOIN iumrah_accounts a ON a.pilgrim_id=p.pid JOIN iumrah_client_account_emails m ON m.pilgrim_id=p.pid
 WHERE p.pid=?3 AND a.password_hash=?4 AND m.verified_at IS NOT NULL
 ON CONFLICT(hash) DO UPDATE SET device=excluded.device,email=excluded.email,changed=excluded.changed,until_s=excluded.until_s WHERE uid=excluded.uid";
const ACTOR: &str = "SELECT uid,until_s FROM kb_actor WHERE hash=?1 AND device=?2";
const LIST:&str="SELECT o.id,o.name,o.slug,o.version,o.legal,a.role FROM kb_org o JOIN kb_access a ON a.org=o.id WHERE a.hash=?1 ORDER BY o.id";
const CREATE:&str="INSERT INTO kb_org(id,owner,request_key,initial_hash,name,slug)
 SELECT ?2,uid,?3,?4,?5,?6 FROM kb_actor WHERE hash=?1
 ON CONFLICT(owner,request_key) DO UPDATE SET request_key=excluded.request_key WHERE initial_hash=excluded.initial_hash
 ON CONFLICT DO NOTHING RETURNING id,name,slug,version,legal";
const EDIT:&str="UPDATE OR IGNORE kb_org SET name=?3,slug=?4,version=version+1,legal=CASE WHEN legal='verified' THEN 'unverified' ELSE legal END WHERE id=?2 AND version=?5 AND id IN (SELECT org FROM kb_access WHERE hash=?1 AND role IN ('owner','admin')) RETURNING id,name,slug,version,legal";
const INVITE:&str="INSERT OR IGNORE INTO kb_invitation(id,org,recipient,digest,role,expiry)
 SELECT ?3,id,?4,?5,?6,unixepoch()+86400 FROM kb_org WHERE id=?2 AND owner IN(SELECT uid FROM kb_actor WHERE hash=?1 AND email<>?4)
 AND NOT EXISTS(SELECT 1 FROM kb_invitation i JOIN kb_people p ON p.uid=i.member JOIN iumrah_client_account_emails m ON p.pid=m.pilgrim_id WHERE i.org=?2 AND i.revoked IS NULL AND m.email_normalized=?4)
 ON CONFLICT(org,recipient) WHERE member IS NULL AND revoked IS NULL DO UPDATE SET id=excluded.id,digest=excluded.digest,role=excluded.role,expiry=excluded.expiry,version=1 WHERE kb_invitation.expiry<=unixepoch()
 RETURNING id,role,expiry,version";
const ACCEPT:&str="UPDATE OR IGNORE kb_invitation SET member=a.uid,version=version+1 FROM kb_actor a WHERE a.hash=?1 AND recipient=a.email AND digest=?2 AND member IS NULL AND revoked IS NULL AND expiry>unixepoch() AND org NOT IN (SELECT id FROM kb_org WHERE owner=a.uid) RETURNING id,org,role,version";
const TEAM:&str="SELECT id,recipient,role,member,expiry,version FROM kb_invitation WHERE org=?2 AND revoked IS NULL AND org IN(SELECT org FROM kb_access WHERE hash=?1 AND role='owner') ORDER BY id";
const CHANGE:&str="UPDATE kb_invitation SET role=?5,version=version+1 WHERE org=?2 AND id=?3 AND version=?4 AND member IS NOT NULL AND revoked IS NULL AND org IN(SELECT org FROM kb_access WHERE hash=?1 AND role='owner') RETURNING id,role,version";
const REVOKE:&str="UPDATE kb_invitation SET revoked=unixepoch(),version=version+1 WHERE org=?2 AND id=?3 AND version=?4 AND revoked IS NULL AND org IN(SELECT org FROM kb_access WHERE hash=?1 AND role='owner') RETURNING id,version";
const DRAFT:&str="SELECT version,payload FROM kb_draft WHERE org=?2 AND org IN(SELECT org FROM kb_access WHERE hash=?1 AND role='owner')";
const SAVE:&str="INSERT INTO kb_draft(org,payload,version) SELECT org,?3,1 FROM kb_access WHERE hash=?1 AND org=?2 AND role='owner' AND (CAST(?4 AS INTEGER)=0 OR EXISTS(SELECT 1 FROM kb_draft WHERE org=?2 AND version=?4)) ON CONFLICT(org) DO UPDATE SET payload=excluded.payload,version=version+1 WHERE version=?4 RETURNING version";
pub(crate) fn valid_draft(v: &Value) -> bool {
    let Some(obj) = v.as_object() else {
        return false;
    };
    for (k, val) in obj {
        let good = match k.as_str() {
            "country" | "name" | "legalName" | "phone" | "origins" | "currency" | "versionID" => {
                val.as_str()
                    .is_some_and(|s| s.len() <= 512 && !s.chars().any(char::is_control))
            }
            "family" | "separate" | "shared" | "telegram" | "whatsapp" => val.is_boolean(),
            "slug" => val
                .as_str()
                .is_some_and(|s| s.is_empty() || profile("draft", s)),
            "email" => val
                .as_str()
                .is_some_and(|s| s.is_empty() || (s.len() <= 254 && normalize_email(s).is_some())),
            "capacity" => val.as_str().is_some_and(|s| {
                s.is_empty()
                    || (s.bytes().all(|b| b.is_ascii_digit())
                        && s.parse::<u32>().is_ok_and(|n| n > 0))
            }),
            _ => false,
        };
        if !good {
            return false;
        }
    }
    !field(v, "country").trim().is_empty() && !field(v, "name").trim().is_empty()
}
fn field<'a>(body: &'a Value, k: &str) -> &'a str {
    body[k].as_str().unwrap_or("")
}
fn random() -> Result<String> {
    random_token().ok_or_else(|| Error::RustError("entropy unavailable".into()))
}
pub(crate) fn profile(name: &str, slug: &str) -> bool {
    !name.is_empty()
        && name.len() <= 180
        && !name.chars().any(char::is_control)
        && (1..=63).contains(&slug.len())
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && !matches!(
            slug,
            "www" | "admin" | "api" | "mail" | "auth" | "support" | "business"
        )
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
async fn step(
    db: &D1Database,
    h: &str,
    device: &str,
    pid: &str,
    password: &str,
) -> Result<Response> {
    let rate = query(db, RATE, &[pid])?.first::<Value>(None).await?;
    if rate.and_then(|r| r["hits"].as_i64()).unwrap_or(99) > 5 {
        return fail(429, "RATE_LIMITED");
    }
    let Some(c) = query(db, crate::login::CREDENTIAL, &[pid])?
        .first::<Value>(None)
        .await?
    else {
        return fail(403, "PERSONAL_ACCOUNT_REQUIRED");
    };
    let rounds = c["password_iterations"]
        .as_u64()
        .and_then(|n| n.try_into().ok())
        .unwrap_or(0);
    let Some(digest) = legacy_password_digest(password, field(&c, "password_salt"), rounds) else {
        return fail(403, "INVALID_PROOF");
    };
    if !secret_eq(&digest, field(&c, "password_hash")) {
        return fail(403, "INVALID_PROOF");
    }
    let mut batch = db
        .batch(vec![
            query(db, PERSON, &[&random()?, pid])?,
            query(db, ELEVATE, &[h, device, pid, &digest])?,
            query(db, ACTOR, &[h, device])?,
        ])
        .await?;
    let Some(row) = batch
        .pop()
        .ok_or_else(|| Error::RustError("missing access result".into()))?
        .results::<Value>()?
        .pop()
    else {
        return fail(403, "VERIFIED_ACCOUNT_REQUIRED");
    };
    Response::from_json(&json!({"ok":true,"account":row}))
}
pub async fn dispatch(mut req: Request, env: &Env) -> Result<Response> {
    if crate::native_business_release::active(env) {
        return crate::company_onboarding_http::dispatch(req,env).await;
    }
    if !enabled(env) {
        return fail(503, "BUSINESS_PREVIEW_DISABLED");
    }
    let path = req.path();
    let parts = path.trim_start_matches(ROOT).split('/').collect::<Vec<_>>();
    let method = req.method().to_string();
    let verb = method.as_str();
    let headers = req.headers();
    let auth = headers.get("authorization")?.unwrap_or_default();
    let Some(raw) = bearer(&auth) else {
        return fail(401, "ACCOUNT_REQUIRED");
    };
    let hash = sha256_hex(raw);
    let h = hash.as_str();
    let now = js_sys::Date::new_0()
        .to_iso_string()
        .as_string()
        .unwrap_or_default();
    let storage = Storage::new(env);
    let Some(p) = storage.account(h, &now).await? else {
        return fail(401, "ACCOUNT_REQUIRED");
    };
    let install = headers.get("x-iumrah-device-id")?.unwrap_or_default();
    let secret = headers.get("x-iumrah-device-secret")?.unwrap_or_default();
    let Some(dev) = storage
        .authenticate_device(h, p.id, &install, &secret, &now)
        .await?
    else {
        return fail(403, "DEVICE_REQUIRED");
    };
    if !dev.is_primary {
        return fail(403, "PRIMARY_REQUIRED");
    }
    let db = storage.hotels()?;
    if let ["organizations", org, "ops", rest @ ..] = parts.as_slice() {
        return crate::operations::dispatch(env, &db, h, &dev.device_id, org, rest, req).await;
    }
    if let ["organizations", org, "planning", rest @ ..] = parts.as_slice() {
        return crate::operator_planning_http::dispatch(&db,h,&dev.device_id,org,rest,req).await;
    }
    let body = if verb == "GET" {
        Value::Null
    } else {
        if headers
            .get("content-length")?
            .and_then(|s| s.parse::<usize>().ok())
            .is_some_and(|v| v > 8192)
        {
            return fail(413, "TOO_LARGE");
        }
        let bytes = req.bytes().await?;
        if bytes.len() > 8192 {
            return fail(413, "TOO_LARGE");
        }
        let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
            return fail(400, "INVALID_JSON");
        };
        v
    };
    if parts == ["access"] && verb == "POST" {
        return step(
            &db,
            h,
            &dev.device_id,
            &p.id.to_string(),
            field(&body, "password"),
        )
        .await;
    }
    if query(&db, ACTOR, &[h, &dev.device_id])?
        .first::<Value>(None)
        .await?
        .is_none()
    {
        return fail(403, "STEP_UP_REQUIRED");
    }
    let name = field(&body, "name").trim();
    let slug = field(&body, "slug").to_ascii_lowercase();
    let role = field(&body, "role");
    let valid_role = matches!(role, "viewer" | "operator" | "admin");
    let version = body["version"].as_u64().unwrap_or(0).to_string();
    let mut token = None;
    let stmt = match (verb, parts.as_slice()) {
        ("GET", ["organizations", org, "draft"]) => query(&db, DRAFT, &[h, org])?,
        ("PUT", ["organizations", org, "draft"]) => {
            if !valid_draft(&body["draft"]) || !body["version"].is_u64() {
                return fail(400, "INVALID_DRAFT");
            }
            query(&db, SAVE, &[h, org, &body["draft"].to_string(), &version])?
        }
        ("GET", ["organizations"]) => query(&db, LIST, &[h])?,
        ("POST", ["organizations"]) => {
            let k = field(&body, "requestID");
            if !(16..=100).contains(&k.len()) || !profile(name, &slug) {
                return fail(400, "INVALID_ORGANIZATION");
            }
            query(
                &db,
                CREATE,
                &[
                    h,
                    &random()?,
                    k,
                    &sha256_hex(&format!("{name}\n{slug}")),
                    name,
                    &slug,
                ],
            )?
        }
        ("PATCH", ["organizations", org]) if profile(name, &slug) => {
            query(&db, EDIT, &[h, org, name, &slug, &version])?
        }
        ("GET", ["organizations", org, "team"]) => {
            if query(
                &db,
                "SELECT 1 FROM kb_access WHERE hash=?1 AND org=?2 AND role='owner'",
                &[h, org],
            )?
            .first::<Value>(None)
            .await?
            .is_none()
            {
                return fail(403, "OWNER_REQUIRED");
            }
            query(&db, TEAM, &[h, org])?
        }
        ("POST", ["organizations", org, "invites"]) if valid_role => {
            let Some(email) = normalize_email(field(&body, "email")) else {
                return fail(400, "INVALID_EMAIL");
            };
            let t = random()?;
            let digest = sha256_hex(&t);
            token = Some(t);
            query(&db, INVITE, &[h, org, &random()?, &email, &digest, role])?
        }
        ("POST", ["accept"]) => query(&db, ACCEPT, &[h, &sha256_hex(field(&body, "token"))])?,
        ("PATCH", ["organizations", org, "team", id]) if valid_role => {
            query(&db, CHANGE, &[h, org, id, &version, role])?
        }
        ("POST", ["organizations", org, "team", id, "revoke"]) => {
            query(&db, REVOKE, &[h, org, id, &version])?
        }
        _ => return fail(400, "INVALID_OPERATION"),
    };
    let mut rows = stmt.all().await?.results::<Value>()?;
    for row in &mut rows {
        if let Some(raw) = row["payload"].as_str() {
            row["payload"] = serde_json::from_str(raw)
                .map_err(|_| Error::RustError("draft unavailable".into()))?;
        }
    }
    if verb != "GET" && rows.is_empty() {
        return fail(409, "CONFLICT_OR_DENIED");
    }
    let mut response = json!({"ok":true,"items":rows});
    if let Some(t) = token {
        response["invitationToken"] = json!(t)
    }
    Response::from_json(&response)
}
