//! Native personal-account organization protocol. Reuses kb_people, kb_org,
//! kb_invitation, kb_draft and kb_planning. Never consults staff cookies, legacy
//! step-up leases or the review badge. Every SQL mutation rechecks session/device.
use crate::{business_http::{fail,query},native_business_release as release,organization_http};
use kepler_identity::{contact::normalize_email,random_token,sha256_hex};
use serde_json::{json,Value};
use worker::{D1Database,Env,Error,Request,Response,Result};

#[path = "team_assignments.rs"]
mod team_assignments;
pub(crate) use team_assignments::expose_duties;
use team_assignments::{Assignment, duty_names};

pub const IDENTITY:&str="SELECT p.uid,a.until_s FROM kb_native_identity a LEFT JOIN kb_people p ON p.pid=a.pid WHERE a.hash=?1 AND a.device=?2";
pub const PERSON:&str="INSERT INTO kb_people(uid,pid) SELECT ?3,pid FROM kb_native_identity WHERE hash=?1 AND device=?2 ON CONFLICT(pid) DO NOTHING";
pub const ACTOR:&str="SELECT uid,until_s FROM kb_native_actor WHERE hash=?1 AND device=?2";
// Compatibility fixture for the pre-finance schema. Live reads use FAST_LIST.
#[cfg(test)]
pub const LIST:&str="SELECT o.id,o.name,o.slug,o.version,CASE WHEN EXISTS(SELECT 1 FROM kb_draft b WHERE b.org=o.id AND json_type(b.payload,'$.workspace')='object') THEN 1 ELSE 0 END AS workspaceReady,s.verification AS legal,a.role FROM kb_native_access a JOIN kb_org o ON o.id=a.org JOIN kb_native_org_status s ON s.id=o.id WHERE a.hash=?1 AND a.device=?2 ORDER BY o.id LIMIT 501";
pub const CREATE:&str="INSERT INTO kb_org(id,owner,request_key,initial_hash,name,slug) SELECT ?3,uid,?4,?5,?6,?7 FROM kb_native_actor a WHERE hash=?1 AND device=?2 AND ((NOT EXISTS(SELECT 1 FROM kb_org WHERE owner=a.uid) AND NOT EXISTS(SELECT 1 FROM kb_invitation WHERE member=a.uid AND revoked IS NULL)) OR EXISTS(SELECT 1 FROM kb_org WHERE owner=a.uid AND request_key=?4 AND initial_hash=?5)) ON CONFLICT(owner,request_key) DO UPDATE SET request_key=excluded.request_key WHERE initial_hash=excluded.initial_hash AND legal!='suspended' ON CONFLICT DO NOTHING RETURNING id,name,slug,version";
pub const ROLE:&str="SELECT role FROM kb_native_access WHERE hash=?1 AND device=?2 AND org=?3";
pub const EDIT:&str="UPDATE OR IGNORE kb_org SET name=?4,slug=?5,version=version+1,legal=CASE WHEN legal='verified' AND (name<>?4 OR slug<>?5) THEN 'unverified' ELSE legal END WHERE id=?3 AND version=?6 AND (slug=?5 OR NOT EXISTS(SELECT 1 FROM kb_draft WHERE org=?3 AND json_type(payload,'$.workspace')='object')) AND id IN (SELECT org FROM kb_native_access WHERE hash=?1 AND device=?2 AND role IN ('owner','admin')) RETURNING id,name,slug,version";
#[cfg(test)]
pub const TEAM:&str="SELECT id,recipient,role,member,expiry,version FROM kb_invitation WHERE org=?3 AND revoked IS NULL AND org IN(SELECT org FROM kb_native_access WHERE hash=?1 AND device=?2 AND role='owner') ORDER BY id LIMIT 501";
pub const DRAFT:&str="SELECT version,payload FROM kb_draft WHERE org=?3 AND org IN(SELECT org FROM kb_native_access WHERE hash=?1 AND device=?2 AND role='owner')";
pub const SAVE:&str="INSERT INTO kb_draft(org,payload,version) SELECT org,?4,1 FROM kb_native_access WHERE hash=?1 AND device=?2 AND org=?3 AND role='owner' AND (CAST(?5 AS INTEGER)=0 OR EXISTS(SELECT 1 FROM kb_draft WHERE org=?3 AND version=?5)) ON CONFLICT(org) DO UPDATE SET payload=CASE WHEN json_type(kb_draft.payload,'$.workspace')='object' THEN json_set(excluded.payload,'$.workspace',json_extract(kb_draft.payload,'$.workspace')) ELSE excluded.payload END,version=version+1 WHERE version=?5 RETURNING version";
pub const INVITE:&str="INSERT OR IGNORE INTO kb_invitation(id,org,recipient,digest,role,expiry) SELECT ?4,org,?5,?6,?7,unixepoch()+86400 FROM kb_native_access WHERE hash=?1 AND device=?2 AND org=?3 AND (role='owner' OR (role='admin' AND ?7<>'admin')) AND email<>?5 AND NOT EXISTS(SELECT 1 FROM kb_org o JOIN kb_people p ON p.uid=o.owner JOIN iumrah_client_account_emails m ON m.pilgrim_id=p.pid WHERE o.id=?3 AND m.email_normalized=?5) AND NOT EXISTS(SELECT 1 FROM kb_draft b WHERE b.org=?3 AND json_extract(b.payload,'$.ownerPending')=1) AND NOT EXISTS(SELECT 1 FROM kb_invitation i JOIN kb_people p ON p.uid=i.member JOIN iumrah_client_account_emails m ON p.pid=m.pilgrim_id WHERE i.org=?3 AND i.revoked IS NULL AND m.email_normalized=?5) AND (SELECT count(*) FROM kb_invitation WHERE org=?3 AND revoked IS NULL AND (expiry>unixepoch() OR member IS NOT NULL))<500 ON CONFLICT(org,recipient) WHERE member IS NULL AND revoked IS NULL DO UPDATE SET id=excluded.id,digest=excluded.digest,role=excluded.role,expiry=excluded.expiry,version=1 WHERE kb_invitation.expiry<=unixepoch() RETURNING id,role,expiry,version";
pub const ACCEPT:&str="UPDATE OR IGNORE kb_invitation SET member=a.uid,version=version+1 FROM kb_native_actor a WHERE a.hash=?1 AND a.device=?2 AND (recipient=a.email OR recipient='code:'||kb_invitation.id) AND digest=?3 AND member IS NULL AND revoked IS NULL AND expiry>unixepoch() AND NOT EXISTS(SELECT 1 FROM kb_org WHERE owner=a.uid) AND NOT EXISTS(SELECT 1 FROM kb_invitation j WHERE j.member=a.uid AND j.revoked IS NULL) AND org IN(SELECT id FROM kb_org WHERE legal!='suspended') RETURNING id,org,role,version";
#[cfg(test)]
pub const ACCEPTED:&str="SELECT i.id,i.org,i.role,i.version FROM kb_invitation i JOIN kb_native_actor a ON a.uid=i.member JOIN kb_org o ON o.id=i.org WHERE a.hash=?1 AND a.device=?2 AND (a.email=i.recipient OR i.recipient='code:'||i.id) AND i.digest=?3 AND i.revoked IS NULL AND o.legal!='suspended'";
#[cfg(test)]
pub const CHANGE:&str="UPDATE kb_invitation SET role=?6,version=version+1 WHERE org=?3 AND id=?4 AND version=?5 AND member IS NOT NULL AND revoked IS NULL AND org IN(SELECT org FROM kb_native_access WHERE hash=?1 AND device=?2 AND role='owner') RETURNING id,role,version";
pub const REVOKE:&str="UPDATE kb_invitation SET revoked=unixepoch(),version=version+1 WHERE org=?3 AND id=?4 AND version=?5 AND revoked IS NULL AND recipient<>'owner:'||org AND EXISTS(SELECT 1 FROM kb_native_access a WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.uid IS NOT kb_invitation.member AND (a.role='owner' OR (a.role='admin' AND kb_invitation.role<>'admin'))) AND NOT EXISTS(SELECT 1 FROM kb_draft b WHERE b.org=?3 AND json_extract(b.payload,'$.ownerPending')=1) RETURNING id,version";

// Workspace profile is additive JSON in the existing versioned draft. No DDL
// or change to the release migration allowlist is necessary.
pub const INIT_WORKSPACE:&str="INSERT INTO kb_draft(org,payload,version) SELECT o.id,?6,1 FROM kb_org o JOIN kb_native_actor a ON a.uid=o.owner WHERE a.hash=?1 AND a.device=?2 AND o.request_key=?3 AND o.initial_hash=?4 AND o.slug=?5 AND o.legal!='suspended' ON CONFLICT(org) DO NOTHING";
pub const WORKSPACE_RECEIPT:&str="SELECT o.id,o.name,o.slug,o.version FROM kb_org o JOIN kb_native_actor a ON a.uid=o.owner JOIN kb_draft b ON b.org=o.id WHERE a.hash=?1 AND a.device=?2 AND o.request_key=?3 AND o.initial_hash=?4 AND o.legal!='suspended' AND json_type(b.payload,'$.workspace')='object'";
pub const WORKSPACE:&str="SELECT coalesce(b.version,0) AS version,CASE WHEN json_type(b.payload,'$.workspace')='object' THEN json_object('accent',json_extract(b.payload,'$.workspace.accent'),'logo',json_extract(b.payload,'$.workspace.logo'),'city',json_extract(b.payload,'$.workspace.city'),'country',coalesce(json_extract(b.payload,'$.country'),''),'currency',coalesce(json_extract(b.payload,'$.currency'),''),'email',CASE WHEN a.role IN ('owner','admin') THEN coalesce(json_extract(b.payload,'$.email'),'') ELSE '' END,'phone',CASE WHEN a.role IN ('owner','admin') THEN coalesce(json_extract(b.payload,'$.phone'),'') ELSE '' END) ELSE NULL END AS payload FROM kb_native_access a LEFT JOIN kb_draft b ON b.org=a.org WHERE a.hash=?1 AND a.device=?2 AND a.org=?3";
pub const SAVE_WORKSPACE:&str="INSERT INTO kb_draft(org,payload,version) SELECT o.id,json_set(?4,'$.name',o.name,'$.slug',o.slug),1 FROM kb_native_access a JOIN kb_org o ON o.id=a.org WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.role IN ('owner','admin') AND o.slug=?6 AND (CAST(?5 AS INTEGER)=0 OR EXISTS(SELECT 1 FROM kb_draft WHERE org=?3 AND version=?5)) ON CONFLICT(org) DO UPDATE SET payload=json_set(kb_draft.payload,'$.workspace',json_extract(excluded.payload,'$.workspace'),'$.country',json_extract(excluded.payload,'$.country'),'$.currency',json_extract(excluded.payload,'$.currency'),'$.email',json_extract(excluded.payload,'$.email'),'$.phone',json_extract(excluded.payload,'$.phone')),version=kb_draft.version+1 WHERE kb_draft.version=?5 RETURNING version";
pub const INVITE_CODE:&str="INSERT INTO kb_invitation(id,org,recipient,digest,role,expiry) SELECT ?4,org,'code:'||?4,?5,?6,unixepoch()+86400 FROM kb_native_access WHERE hash=?1 AND device=?2 AND org=?3 AND (role='owner' OR (role='admin' AND ?6<>'admin')) AND NOT EXISTS(SELECT 1 FROM kb_draft b WHERE b.org=?3 AND json_extract(b.payload,'$.ownerPending')=1) AND (SELECT count(*) FROM kb_invitation WHERE org=?3 AND revoked IS NULL AND (expiry>unixepoch() OR member IS NOT NULL))<500 ON CONFLICT DO NOTHING RETURNING id,role,expiry,version";
pub const DOMAIN_AVAILABLE:&str="SELECT NOT EXISTS(SELECT 1 FROM kb_org WHERE slug=?1 COLLATE NOCASE) AS available";

// Manager-assisted setup uses an additive JSON marker in the existing draft.
// kb_org.owner is a technical bootstrap custodian until the nominated verified
// account claims the one-use owner code. Never expose this custodian as owner.
#[cfg(test)]
pub const FAST_LIST:&str="SELECT o.id,o.name,o.slug,o.version,CASE WHEN EXISTS(SELECT 1 FROM kb_draft b WHERE b.org=o.id AND json_type(b.payload,'$.workspace')='object') THEN 1 ELSE 0 END AS workspaceReady,s.verification AS legal,coalesce((SELECT f.cashier FROM kb_fin_member_access f WHERE f.org=a.org AND f.uid=a.uid),0) AS cashierAssigned,CASE WHEN a.role='owner' AND json_extract(b.payload,'$.ownerPending')=1 THEN 'admin' ELSE a.role END AS role,CASE WHEN a.role='owner' AND json_extract(b.payload,'$.ownerPending')=1 THEN 1 ELSE 0 END AS ownerPending FROM kb_native_access a JOIN kb_org o ON o.id=a.org JOIN kb_native_org_status s ON s.id=o.id LEFT JOIN kb_draft b ON b.org=o.id WHERE a.hash=?1 AND a.device=?2 ORDER BY o.id LIMIT 501";
pub const PENDING_MANAGER:&str="SELECT o.id FROM kb_org o JOIN kb_draft b ON b.org=o.id JOIN kb_native_actor a ON a.uid=o.owner WHERE a.hash=?1 AND a.device=?2 AND o.id=?3 AND o.legal!='suspended' AND json_extract(b.payload,'$.ownerPending')=1";
pub const OWNER_OFFER:&str="INSERT INTO kb_invitation(id,org,recipient,digest,role,expiry) SELECT ?4,o.id,'owner:'||o.id,?5,'operator',unixepoch()+86400 FROM kb_org o JOIN kb_draft b ON b.org=o.id JOIN kb_native_actor a ON a.uid=o.owner WHERE a.hash=?1 AND a.device=?2 AND o.id=?3 AND o.legal!='suspended' AND json_extract(b.payload,'$.ownerPending')=1 ON CONFLICT(org,recipient) WHERE member IS NULL AND revoked IS NULL DO UPDATE SET id=excluded.id,digest=excluded.digest,expiry=excluded.expiry,version=1 WHERE kb_invitation.expiry<=unixepoch() RETURNING id,'owner' AS role,expiry,version";
#[cfg(test)]
pub const OWNER_TEAM:&str="SELECT i.id,i.recipient,'owner' AS role,i.member,i.expiry,i.version FROM kb_invitation i JOIN kb_org o ON o.id=i.org JOIN kb_draft b ON b.org=o.id JOIN kb_native_actor a ON a.uid=o.owner WHERE a.hash=?1 AND a.device=?2 AND o.id=?3 AND i.recipient='owner:'||o.id AND i.revoked IS NULL AND json_extract(b.payload,'$.ownerPending')=1";
#[cfg(test)]
pub const INVITATION_PREVIEW:&str="SELECT o.id AS org,o.name,CASE WHEN i.recipient='owner:'||o.id THEN 'owner' ELSE i.role END AS role,i.expiry FROM kb_invitation i JOIN kb_org o ON o.id=i.org LEFT JOIN kb_draft b ON b.org=o.id JOIN kb_native_actor a ON a.hash=?1 AND a.device=?2 WHERE i.digest=?3 AND i.member IS NULL AND i.revoked IS NULL AND i.expiry>unixepoch() AND o.legal!='suspended' AND o.owner<>a.uid AND (i.recipient=a.email OR i.recipient='code:'||i.id OR (i.recipient='owner:'||o.id AND json_extract(b.payload,'$.ownerPending')=1)) AND NOT EXISTS(SELECT 1 FROM kb_org WHERE owner=a.uid) AND NOT EXISTS(SELECT 1 FROM kb_invitation j WHERE j.member=a.uid AND j.revoked IS NULL)";
#[cfg(test)]
pub const OWNER_KEEP_MANAGER:&str="INSERT INTO kb_invitation(id,org,recipient,digest,role,expiry,member) SELECT ?4,o.id,'manager:'||o.id,?5,'operator',unixepoch()+86400,o.owner FROM kb_invitation i JOIN kb_org o ON o.id=i.org JOIN kb_draft b ON b.org=o.id JOIN kb_native_actor a ON a.hash=?1 AND a.device=?2 WHERE i.digest=?3 AND i.recipient='owner:'||o.id AND i.member IS NULL AND i.revoked IS NULL AND i.expiry>unixepoch() AND o.legal!='suspended' AND o.owner<>a.uid AND json_extract(b.payload,'$.ownerPending')=1 AND NOT EXISTS(SELECT 1 FROM kb_org WHERE owner=a.uid) AND NOT EXISTS(SELECT 1 FROM kb_invitation j WHERE j.member=a.uid AND j.revoked IS NULL)";
pub const OWNER_TRANSFER:&str="UPDATE kb_org AS o SET owner=(SELECT a.uid FROM kb_native_actor a WHERE a.hash=?1 AND a.device=?2),version=version+1,legal='unverified' WHERE o.legal!='suspended' AND EXISTS(SELECT 1 FROM kb_draft b WHERE b.org=o.id AND json_extract(b.payload,'$.ownerPending')=1) AND EXISTS(SELECT 1 FROM kb_invitation i WHERE i.org=o.id AND i.digest=?3 AND i.recipient='owner:'||o.id AND i.member IS NULL AND i.revoked IS NULL) AND EXISTS(SELECT 1 FROM kb_invitation m WHERE m.id=?4 AND m.org=o.id AND m.member=o.owner AND m.role='operator' AND m.revoked IS NULL) AND EXISTS(SELECT 1 FROM kb_native_actor a WHERE a.hash=?1 AND a.device=?2 AND a.uid<>o.owner)";
pub const OWNER_MARK_INVITE:&str="UPDATE kb_invitation AS i SET member=(SELECT uid FROM kb_native_actor WHERE hash=?1 AND device=?2),revoked=unixepoch(),version=version+1 WHERE i.digest=?3 AND i.recipient='owner:'||i.org AND i.member IS NULL AND i.revoked IS NULL AND EXISTS(SELECT 1 FROM kb_org o JOIN kb_draft b ON b.org=o.id JOIN kb_native_actor a ON a.uid=o.owner WHERE o.id=i.org AND a.hash=?1 AND a.device=?2 AND json_extract(b.payload,'$.ownerPending')=1)";
pub const OWNER_CLOSE_SETUP:&str="UPDATE kb_draft AS b SET payload=json_remove(payload,'$.ownerPending'),version=version+1 WHERE json_extract(payload,'$.ownerPending')=1 AND EXISTS(SELECT 1 FROM kb_org o JOIN kb_invitation i ON i.org=o.id JOIN kb_native_actor a ON a.uid=o.owner WHERE o.id=b.org AND a.hash=?1 AND a.device=?2 AND i.digest=?3 AND i.recipient='owner:'||o.id AND i.member=a.uid AND i.revoked IS NOT NULL)";
pub const OWNER_ACCEPTED:&str="SELECT i.id,i.org,'owner' AS role,i.version FROM kb_invitation i JOIN kb_org o ON o.id=i.org JOIN kb_draft b ON b.org=o.id JOIN kb_native_actor a ON a.uid=o.owner WHERE a.hash=?1 AND a.device=?2 AND i.digest=?3 AND i.recipient='owner:'||o.id AND i.member=a.uid AND i.revoked IS NOT NULL AND coalesce(json_extract(b.payload,'$.ownerPending'),0)=0 AND o.legal!='suspended'";
// If any step failed, abort the whole D1 transaction rather than leave an
// extra provisional membership. owner is NOT NULL in the canonical schema.
pub const OWNER_CLEAR_REVIEW:&str="UPDATE kb_company_verification SET status='unverified',updated_at=unixepoch() WHERE org IN(SELECT i.org FROM kb_invitation i JOIN kb_org o ON o.id=i.org JOIN kb_native_actor a ON a.uid=o.owner WHERE a.hash=?1 AND a.device=?2 AND i.digest=?3 AND i.recipient='owner:'||o.id AND i.member=a.uid AND i.revoked IS NOT NULL)";
pub const OWNER_ASSERT:&str="INSERT INTO kb_org(id,owner,request_key,initial_hash,name,slug) SELECT 'invalid-owner-handoff',NULL,'invalid','invalid','invalid','invalid' WHERE NOT EXISTS(SELECT 1 FROM kb_invitation i JOIN kb_org o ON o.id=i.org JOIN kb_draft b ON b.org=o.id JOIN kb_native_actor a ON a.uid=o.owner WHERE a.hash=?1 AND a.device=?2 AND i.digest=?3 AND i.recipient='owner:'||o.id AND i.member=a.uid AND i.revoked IS NOT NULL AND coalesce(json_extract(b.payload,'$.ownerPending'),0)=0 AND o.legal!='suspended')";
pub const OWNER_REVOKE:&str="UPDATE kb_invitation SET revoked=unixepoch(),version=version+1 WHERE org=?3 AND id=?4 AND recipient='owner:'||org AND version=?5 AND member IS NULL AND revoked IS NULL AND EXISTS(SELECT 1 FROM kb_org o JOIN kb_draft b ON b.org=o.id JOIN kb_native_actor a ON a.uid=o.owner WHERE o.id=?3 AND o.legal!='suspended' AND a.hash=?1 AND a.device=?2 AND json_extract(b.payload,'$.ownerPending')=1) RETURNING id,version";

// New queries keep the legacy role field decodable by deployed clients.
// Assigned duties are additive. Only the current invitation revision is authoritative.
pub const TEAM_DIRECTORY:&str="SELECT o.id,o.name,o.slug,o.version,CASE WHEN EXISTS(SELECT 1 FROM kb_draft b WHERE b.org=o.id AND json_type(b.payload,'$.workspace')='object') THEN 1 ELSE 0 END AS workspaceReady,s.verification AS legal,t.cashier AS cashierAssigned,t.guide AS guideAssigned,t.witness AS membershipWitness,CASE WHEN t.explicit_duties=1 THEN t.admin+2*t.sales+4*t.booking+8*t.cashier+16*t.guide END AS dutyMask,CASE WHEN a.role='owner' AND json_extract(b.payload,'$.ownerPending')=1 THEN 'admin' ELSE a.role END AS role,CASE WHEN a.role='owner' AND json_extract(b.payload,'$.ownerPending')=1 THEN 1 ELSE 0 END AS ownerPending FROM kb_native_access a JOIN kb_team_permissions t ON t.uid=a.uid AND t.org=a.org JOIN kb_org o ON o.id=a.org JOIN kb_native_org_status s ON s.id=o.id LEFT JOIN kb_draft b ON b.org=o.id WHERE a.hash=?1 AND a.device=?2 ORDER BY o.id LIMIT 501";
pub const TEAM_MEMBERS:&str="SELECT id,recipient,role,member,expiry,version,CASE WHEN role='viewer' AND (dutyMask & 8)<>0 THEN 'cashier' ELSE assignedRole END AS assignedRole,cashierAssigned,memberEmail,dutyMask FROM kb_team_offers WHERE org=?3 AND (member IS NOT NULL OR expiry>unixepoch()) AND org IN(SELECT org FROM kb_native_access WHERE hash=?1 AND device=?2 AND role IN ('owner','admin')) AND NOT EXISTS(SELECT 1 FROM kb_draft b WHERE b.org=?3 AND json_extract(b.payload,'$.ownerPending')=1) ORDER BY member IS NULL DESC,expiry DESC,id LIMIT 501";
pub const TEAM_OWNER_INBOX:&str="SELECT i.id,i.recipient,t.email AS boundEmail,'owner' AS role,i.member,i.expiry,i.version FROM kb_invitation i LEFT JOIN kb_team_owner_binding t ON t.org=i.org AND t.invitation_id=i.id JOIN kb_org o ON o.id=i.org JOIN kb_draft b ON b.org=o.id JOIN kb_native_actor a ON a.uid=o.owner WHERE a.hash=?1 AND a.device=?2 AND o.id=?3 AND o.legal!='suspended' AND i.recipient='owner:'||o.id AND i.revoked IS NULL AND json_extract(b.payload,'$.ownerPending')=1";
pub const TEAM_INVITATION_PREVIEW:&str="SELECT o.id AS org,o.name,CASE WHEN i.recipient='owner:'||o.id THEN 'owner' ELSE i.role END AS role,i.expiry,CASE WHEN i.recipient='owner:'||o.id THEN 'owner' WHEN i.role='viewer' AND (i.dutyMask & 8)<>0 THEN 'cashier' ELSE i.assignedRole END AS assignedRole,i.dutyMask FROM kb_team_offers i JOIN kb_org o ON o.id=i.org LEFT JOIN kb_draft b ON b.org=o.id JOIN kb_native_actor a ON a.hash=?1 AND a.device=?2 WHERE i.digest=?3 AND i.member IS NULL AND i.revoked IS NULL AND i.expiry>unixepoch() AND o.legal!='suspended' AND o.owner<>a.uid AND (i.recipient=a.email OR i.recipient='code:'||i.id OR (i.recipient='owner:'||o.id AND json_extract(b.payload,'$.ownerPending')=1)) AND NOT EXISTS(SELECT 1 FROM kb_org WHERE owner=a.uid) AND NOT EXISTS(SELECT 1 FROM kb_invitation j WHERE j.member=a.uid AND j.revoked IS NULL) AND NOT EXISTS(SELECT 1 FROM kb_team_owner_binding t WHERE t.org=i.org AND t.invitation_id=i.id AND t.email<>a.email)";
pub const TEAM_OWNER_KEEP_MANAGER:&str="INSERT INTO kb_invitation(id,org,recipient,digest,role,expiry,member) SELECT ?4,o.id,'manager:'||o.id,?5,'operator',unixepoch()+86400,o.owner FROM kb_invitation i JOIN kb_org o ON o.id=i.org JOIN kb_draft b ON b.org=o.id JOIN kb_native_actor a ON a.hash=?1 AND a.device=?2 WHERE i.digest=?3 AND i.recipient='owner:'||o.id AND i.member IS NULL AND i.revoked IS NULL AND i.expiry>unixepoch() AND o.legal!='suspended' AND o.owner<>a.uid AND json_extract(b.payload,'$.ownerPending')=1 AND NOT EXISTS(SELECT 1 FROM kb_org WHERE owner=a.uid) AND NOT EXISTS(SELECT 1 FROM kb_invitation j WHERE j.member=a.uid AND j.revoked IS NULL) AND NOT EXISTS(SELECT 1 FROM kb_team_owner_binding t WHERE t.org=i.org AND t.invitation_id=i.id AND t.email<>a.email)";
pub const TEAM_BIND_OWNER:&str="INSERT INTO kb_team_owner_binding(org,invitation_id,email) SELECT org,id,?6 FROM kb_invitation WHERE org=?3 AND id=?4 AND digest=?5 AND recipient='owner:'||org AND member IS NULL AND revoked IS NULL AND EXISTS(SELECT 1 FROM kb_native_actor a JOIN kb_org o ON o.owner=a.uid WHERE a.hash=?1 AND a.device=?2 AND o.id=?3 AND o.legal!='suspended' AND a.email<>?6) RETURNING invitation_id";
#[cfg(test)]
pub const TEAM_NEW_DUTY:&str="INSERT INTO kb_team_duty(org,invitation_id,version,duty,issuer) SELECT i.org,i.id,i.version+1,?6,a.uid FROM kb_invitation i JOIN kb_native_access a ON a.org=i.org AND a.role='owner' WHERE a.hash=?1 AND a.device=?2 AND i.org=?3 AND i.id=?4 AND i.digest=?5 AND i.role='viewer' AND i.member IS NULL AND i.revoked IS NULL RETURNING invitation_id AS id,duty AS role,version-1 AS version";
#[cfg(test)]
pub const TEAM_CHANGE_DUTY:&str="INSERT INTO kb_team_duty(org,invitation_id,version,duty,issuer) SELECT i.org,i.id,i.version+1,?6,a.uid FROM kb_invitation i JOIN kb_native_access a ON a.org=i.org AND a.role='owner' WHERE a.hash=?1 AND a.device=?2 AND i.org=?3 AND i.id=?4 AND i.version=CAST(?5 AS INTEGER) AND i.member IS NOT NULL AND i.member<>a.uid AND i.revoked IS NULL AND NOT EXISTS(SELECT 1 FROM kb_draft b WHERE b.org=i.org AND json_extract(b.payload,'$.ownerPending')=1) RETURNING invitation_id AS id,duty AS role,version";
pub const TEAM_ASSERT:&str="INSERT INTO kb_org(id,owner,request_key,initial_hash,name,slug) SELECT 'invalid-duty',NULL,'invalid','invalid','invalid','invalid' WHERE NOT EXISTS(SELECT 1 FROM kb_invitation i JOIN kb_native_access a ON i.org=a.org AND a.role='owner' WHERE a.hash=?1 AND a.device=?2 AND i.org=?3 AND i.id=?4 AND i.digest=?5 AND i.member IS NULL AND i.revoked IS NULL AND CASE WHEN ?6='owner' THEN EXISTS(SELECT 1 FROM kb_team_owner_binding x WHERE x.org=i.org AND x.invitation_id=i.id) ELSE EXISTS(SELECT 1 FROM kb_team_duty t WHERE t.org=i.org AND t.invitation_id=i.id AND t.duty=?6 AND t.version=i.version+1) END)";

// Scalar issuer lookup is intentionally NOT NULL. A missing or mismatched
// newly inserted invitation aborts the entire D1 batch, including its token.
pub const TEAM_NEW_SET:&str="INSERT INTO kb_team_assignment(org,invitation_id,version,mask,explicit_duties,issuer) VALUES(?3,?4,2,CAST(?6 AS INTEGER),CAST(?7 AS INTEGER),(SELECT a.uid FROM kb_invitation i JOIN kb_native_access a ON a.org=i.org WHERE a.hash=?1 AND a.device=?2 AND i.org=?3 AND i.id=?4 AND i.digest=?5 AND i.member IS NULL AND i.revoked IS NULL AND i.version=1 AND (a.role='owner' OR (a.role='admin' AND i.role<>'admin'))))";
pub const TEAM_CHANGE_SET:&str="INSERT INTO kb_team_assignment(org,invitation_id,version,mask,explicit_duties,issuer) SELECT i.org,i.id,i.version+1,CAST(?6 AS INTEGER),CAST(?7 AS INTEGER),a.uid FROM kb_invitation i JOIN kb_native_access a ON a.org=i.org WHERE a.hash=?1 AND a.device=?2 AND i.org=?3 AND i.id=?4 AND i.version=CAST(?5 AS INTEGER) AND i.member IS NOT NULL AND i.member<>a.uid AND i.revoked IS NULL AND i.recipient<>'owner:'||i.org AND (a.role='owner' OR (a.role='admin' AND i.role<>'admin' AND (CAST(?6 AS INTEGER) & 1)=0)) AND NOT EXISTS(SELECT 1 FROM kb_draft b WHERE b.org=i.org AND json_extract(b.payload,'$.ownerPending')=1) RETURNING invitation_id AS id,CASE WHEN (mask & 1)<>0 THEN 'admin' WHEN (mask & 6)<>0 THEN 'operator' WHEN explicit_duties=0 AND mask=8 THEN 'cashier' WHEN explicit_duties=0 AND mask=16 THEN 'guide' ELSE 'viewer' END AS role,version,mask AS dutyMask";
pub const TEAM_ACCEPTED:&str="SELECT i.id,i.org,i.role,i.version,i.dutyMask FROM kb_team_offers i JOIN kb_native_actor a ON a.uid=i.member JOIN kb_org o ON o.id=i.org WHERE a.hash=?1 AND a.device=?2 AND (a.email=i.recipient OR i.recipient='code:'||i.id) AND i.digest=?3 AND i.revoked IS NULL AND o.legal!='suspended'";

fn domain_label(s:&str)->bool{
    organization_http::profile("domain",s) && !matches!(s,"id"|"root"|"cdn"|"assets"|"static"|"status"|"app"|"www2"|"login"|"payments"|"pay"|"dashboard"|"console"|"docs"|"account"|"accounts"|"help"|"internal"|"dev"|"test"|"staging"|"smtp"|"ftp"|"ns1"|"ns2")
}
fn short_text(v:&str,min:usize,max:usize)->bool{
    (min..=max).contains(&v.trim().chars().count()) && v.len()<=max*4 && !v.chars().any(char::is_control)
}
// Bounded standard base64 PNG generated by the native image encoder. Validate
// alphabet, padding, signature, IHDR and size without a new dependency.
fn valid_logo(s:&str)->bool{
    if s.len()<44 || s.len()>44000 || s.len()%4!=0{return false;}
    let b=s.as_bytes();let pad=b.iter().rev().take_while(|c|**c==b'=').count();
    if pad>2{return false;}
    let val=|c:u8|->Option<u8>{match c{b'A'..=b'Z'=>Some(c-b'A'),b'a'..=b'z'=>Some(c-b'a'+26),b'0'..=b'9'=>Some(c-b'0'+52),b'+'=>Some(62),b'/'=>Some(63),_=>None}};
    if b[..b.len()-pad].iter().any(|c|val(*c).is_none()){return false;}
    if pad==1 && val(b[b.len()-2]).unwrap_or(1)&3!=0{return false;}
    if pad==2 && val(b[b.len()-3]).unwrap_or(1)&15!=0{return false;}
    let mut png=Vec::with_capacity(b.len()/4*3);
    for a in b.chunks_exact(4){
        let (x,y,z,w)=(val(a[0]).unwrap_or(0),val(a[1]).unwrap_or(0),val(a[2]).unwrap_or(0),val(a[3]).unwrap_or(0));
        png.push((x<<2)|(y>>4));
        if a[2]!=b'='{png.push((y<<4)|(z>>2));}
        if a[3]!=b'='{png.push((z<<6)|w);}
    }
    if png.len()<45||png.len()>33000||png[..16]!=[137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82]{return false;}
    let be=|p:&[u8]|u32::from_be_bytes([p[0],p[1],p[2],p[3]]);
    if !(1..=256).contains(&be(&png[16..20]))||!(1..=256).contains(&be(&png[20..24])){return false;}
    // Bound all chunk reads and verify CRCs; do not decompress untrusted data.
    let mut offset=8usize;let mut image_data=false;
    while offset+12<=png.len(){
        let size=be(&png[offset..offset+4]) as usize;
        let Some(end)=offset.checked_add(12).and_then(|n|n.checked_add(size))else{return false;};
        if end>png.len(){return false;}
        let kind=&png[offset+4..offset+8];
        if !kind.iter().all(|c|c.is_ascii_alphabetic()){return false;}
        let mut crc=0xffffffffu32;
        for byte in &png[offset+4..end-4]{
            crc^=u32::from(*byte);
            for _ in 0..8{crc=(crc>>1)^(0xedb88320u32 & (0u32.wrapping_sub(crc&1)));}
        }
        if (!crc)!=be(&png[end-4..end]){return false;}
        if kind==b"IHDR"&&(offset!=8||size!=13){return false;}
        if kind==b"IDAT"&&size>0{image_data=true;}
        if kind==b"IEND"{return size==0&&image_data&&end==png.len();}
        offset=end;
    }
    false
}
fn workspace_payload(v:&Value,name:&str,slug:&str)->Option<Value>{
    if !exact(v,&["country","city","currency","email","phone","accent","logo"]){return None;}
    for k in ["country","city","currency","email","phone","accent","logo"]{if !v[k].is_string(){return None;}}
    let (country,city,currency,email,phone,accent,logo)=(field(v,"country"),field(v,"city"),field(v,"currency"),field(v,"email"),field(v,"phone"),field(v,"accent"),field(v,"logo"));
    if !short_text(country,1,80)||!short_text(city,1,80)||currency.len()!=3||!currency.bytes().all(|b|b.is_ascii_uppercase())||
        email.len()>254||(!email.is_empty()&&normalize_email(email).is_none())||(!phone.is_empty()&&!short_text(phone,5,40))||
        accent.len()!=7||!accent.starts_with('#')||!accent.as_bytes()[1..].iter().all(|b|b.is_ascii_hexdigit())||(!logo.is_empty()&&!valid_logo(logo)){return None;}
    Some(json!({"name":name,"slug":slug,"country":country.trim(),"currency":currency,"email":email,"phone":phone.trim(),"workspace":{"city":city.trim(),"accent":accent.to_ascii_uppercase(),"logo":logo}}))
}

fn random()->Result<String>{random_token().ok_or_else(||Error::RustError("entropy unavailable".into()))}
fn field<'a>(body:&'a Value,key:&str)->&'a str{body[key].as_str().unwrap_or("")}
fn exact(body:&Value,keys:&[&str])->bool {body.as_object().is_some_and(|v|v.keys().all(|k|keys.contains(&k.as_str())))}
fn identifier(v:&str)->bool{!v.is_empty()&&v.len()<=100&&v.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-'||c==b'_')}
fn secret(v:&str)->bool{(32..=180).contains(&v.len())&&v.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-'||c==b'_')}
fn version(body:&Value,min:u64)->Option<String>{body["version"].as_u64().filter(|v|(min..1_000_000_000).contains(v)).map(|v|v.to_string())}
async fn receipt(db:&D1Database,sql:&str,args:&[&str])->Result<Response>{
    let mut rows=query(db,sql,args)?.all().await?.results::<Value>()?;
    expose_duties(&mut rows);
    if rows.len()!=1{return fail(409,"CONFLICT_OR_DENIED");}
    Response::from_json(&json!({"ok":true,"items":rows}))
}
async fn invite_for_role(db:&D1Database,h:&str,d:&str,org:&str,member:&str,body:&Value)->Result<Response>{
    let r = field(body, "role");
    if !exact(body,&["email","role","duties"]){return fail(400,"INVALID_INVITATION");}
    let email=if body.get("email").is_some(){
        let raw = field(body, "email");
        // Reject oversize contact values before the shared account normalizer
        // can truncate them. A different address must never obtain access.
        if raw.len() > 254 || raw.chars().any(char::is_control) { return fail(400,"INVALID_EMAIL"); }
        let Some(value)=normalize_email(raw)else{return fail(400,"INVALID_EMAIL")};
        if value.len()>254 || value.contains([',','<','>',':']) {return fail(400,"INVALID_EMAIL");}
        Some(value)
    }else{None};
    let id=random()?;
    let token=random()?;
    let digest=sha256_hex(&token);
    let mut items;
    if member == "pending" {
        if r != "owner" || body.get("duties").is_some() { return fail(403,"OWNER_PENDING"); }
        // New ownership offers are always bound to the intended verified
        // account. Existing unbound legacy offers keep their original expiry.
        let Some(target) = email.as_deref() else { return fail(400,"INVALID_EMAIL"); };
        let result=db.batch(vec![
            query(db,OWNER_OFFER,&[h,d,org,&id,&digest])?,
            query(db,TEAM_BIND_OWNER,&[h,d,org,&id,&digest,target])?,
            query(db,TEAM_ASSERT,&[h,d,org,&id,&digest,r])?
        ]).await;
        let Ok(result)=result else{return fail(409,"CONFLICT_OR_DENIED");};
        items=result[0].results::<Value>()?;
    } else {
        let Some(set)=Assignment::parse(body) else { return fail(400,"INVALID_ROLE"); };
        if member=="admin" && set.base()=="admin" { return fail(403,"OWNER_REQUIRED"); }
        let create=if let Some(target)=&email {
            query(db,INVITE,&[h,d,org,&id,target,&digest,set.base()])?
        } else {
            query(db,INVITE_CODE,&[h,d,org,&id,&digest,set.base()])?
        };
        let result=db.batch(vec![
            create,
            query(db,TEAM_NEW_SET,&[h,d,org,&id,&digest,&set.mask.to_string(),set.explicit_flag()])?
        ]).await;
        let Ok(result)=result else{return fail(409,"CONFLICT_OR_DENIED");};
        items=result[0].results::<Value>()?;
        if let Some(item) = items.first_mut() {
            item["role"]=json!(r);
            item["duties"]=duty_names(set.mask);
        }
    }
    if items.len()!=1{return fail(409,"CONFLICT_OR_DENIED");}
    if let Some(target) = email { items[0]["email"]=json!(target); }
    Response::from_json(&json!({"ok":true,"items":items,"invitationToken":token}))
}
async fn rows(db:&D1Database,sql:&str,args:&[&str],draft:bool)->Result<Response>{
    let mut rows=query(db,sql,args)?.all().await?.results::<Value>()?;
    if rows.len()>500{return fail(409,"DIRECTORY_LIMIT");}
    expose_duties(&mut rows);
    if draft{
        for row in &mut rows{
            if row["payload"].is_null(){continue;}
            let Some(raw)=row["payload"].as_str()else{return fail(503,"DRAFT_UNAVAILABLE")};
            let Ok(payload)=serde_json::from_str::<Value>(raw)else{return fail(503,"DRAFT_UNAVAILABLE")};
            row["payload"]=payload;
        }
    }
    Response::from_json(&json!({"ok":true,"items":rows}))
}

pub async fn dispatch(mut req:Request,env:&Env)->Result<Response>{
    if !release::active(env){return fail(503,"BUSINESS_PREVIEW_DISABLED");}
    let path=req.path();
    if path=="/api/business/v1/pay" {
        return crate::collection::public(env,req).await;
    }
    if !release::origin_allowed(&req)?{return fail(403,"ORIGIN_NOT_ALLOWED");}
    let parts=path.trim_start_matches(organization_http::ROOT).split('/').collect::<Vec<_>>();
    if !parts.iter().all(|v|identifier(v)){return fail(404,"NOT_FOUND");}
    let method=req.method().to_string();
    let verb=method.as_str();
    let Some((hash,device))=release::credentials(&req)?else{return fail(401,"ACCOUNT_REQUIRED")};
    let (h,d)=(hash.as_str(),device.as_str());
    let db=env.d1("HOTELS_DB")?;
    // Keep the production realm check and the session lookup in one read.
    // Missing realm => service unavailable. Missing session => null deadline.
    // A valid account may still have a null uid before its first /access.
    let realm=if release::live(env){release::BUSINESS_REALM}else{"SELECT 'fixture' AS realm"};
    let lookup=format!("SELECT actor.uid,actor.until_s FROM ({realm}) r LEFT JOIN ({IDENTITY}) actor ON 1");
    let Some(identity)=query(&db,&lookup,&[h,d])?.first::<Value>(None).await?else{
        return fail(503,"BUSINESS_IDENTITY_UNAVAILABLE");
    };
    if identity["until_s"].is_null(){
        return release::identity_denied(&db,h,d,"ACCOUNT_SESSION_REQUIRED").await;
    }
    if let ["organizations",org,"departures",dep,"fulfillment"]=parts.as_slice(){
        return crate::fulfillment::dispatch(&db,env,[h,d,org,dep],req).await;
    }
    if let ["organizations",org,"payables"]=parts.as_slice(){
        return crate::payables::dispatch(&db,env,[h,d,org],req).await;
    }
    if let ["organizations",org,"collections",sale]=parts.as_slice(){
        return crate::collection::dispatch(&db,env,[h,d,org,sale],req).await;
    }
    if let ["organizations",org,"supply",rest @ ..]=parts.as_slice(){
        return crate::supply::dispatch(&db,h,d,org,rest,req).await;
    }
    if let ["organizations",org,"suppliers",rest @ ..]=parts.as_slice(){
        return crate::suppliers::dispatch(&db,env,h,d,org,rest,req).await;
    }
    if let ["organizations",org,"partners",rest @ ..]=parts.as_slice(){
        return crate::agency_partners::dispatch(&db,env,h,d,org,rest,req).await;
    }
    if let ["organizations",org,"departures",rest @ ..]=parts.as_slice(){
        return crate::departure_ops::dispatch(&db,h,d,org,rest,req).await;
    }
    if let ["organizations",org,"planning",rest @ ..]=parts.as_slice(){
        return crate::operator_planning_http::dispatch_native(&db,h,d,org,rest,req).await;
    }
    if let ["organizations",org,"finance",rest @ ..]=parts.as_slice(){
        return crate::finance_http::dispatch(&db,h,d,org,rest,req).await;
    }
    if let ["organizations",org,"departure-close",rest @ ..]=parts.as_slice(){
        return crate::departure_close::dispatch(&db,env,h,d,org,rest,req).await;
    }
    if let ["organizations",org,"journey",rest @ ..]=parts.as_slice(){
        return crate::journey_ops::dispatch(&db,env,h,d,org,rest,req).await;
    }
    if let ["organizations",org,"active-sales",rest @ ..]=parts.as_slice(){
        return crate::active_sale_http::dispatch(&db,env,h,d,org,rest,req).await;
    }
    // The old commercial/bridge APIs have not passed the production cutover.
    // Their fixture-only authorization is never reached from this scope.
    if let ["organizations",_,"ops",..]=parts.as_slice(){return fail(503,"COMMERCIAL_MODULE_UNAVAILABLE");}
    let limit=if (parts==["organizations"]&&verb=="POST") || (matches!(parts.as_slice(),["organizations",_,"branding"])&&verb=="PUT"){65536}else{8192};
    let body=if verb=="GET"{Value::Null}else{
        if req.headers().get("content-length")?.and_then(|v|v.parse::<usize>().ok()).is_some_and(|n|n>limit){return fail(413,"TOO_LARGE");}
        let input=req.bytes().await?;if input.len()>limit{return fail(413,"TOO_LARGE");}
        let Ok(value)=serde_json::from_slice::<Value>(&input)else{return fail(400,"INVALID_JSON")};
        if !value.is_object(){return fail(400,"INVALID_JSON");}
        value
    };
    if parts==["access"]&&verb=="POST"{
        if !exact(&body,&[]){return fail(400,"INVALID_ACCESS_REQUEST");}
        // Existing accounts need no write. Concurrent first calls converge
        // through the unique person mapping, then re-read the actual uid.
        if identity["uid"].is_string(){
            return Response::from_json(&json!({"ok":true,"account":identity}));
        }
        query(&db,PERSON,&[h,d,&random()?])?.run().await?;
        let Some(actor)=query(&db,ACTOR,&[h,d])?.first::<Value>(None).await?else{
            return release::identity_denied(&db,h,d,"ACCOUNT_SESSION_REQUIRED").await;
        };
        return Response::from_json(&json!({"ok":true,"account":actor}));
    }
    if !identity["uid"].is_string(){return fail(403,"PERSONAL_ACCOUNT_REQUIRED");}
    if let ["organizations","domain-availability",label]=parts.as_slice(){
        if verb!="GET"||!domain_label(label){return fail(400,"INVALID_DOMAIN");}
        let row=query(&db,DOMAIN_AVAILABLE,&[label])?.first::<Value>(None).await?;
        return Response::from_json(&json!({"ok":true,"available":row.as_ref().and_then(|r|r["available"].as_i64())==Some(1)}));
    }
    if parts==["organizations"]{
        if verb=="GET"{return rows(&db,TEAM_DIRECTORY,&[h,d],false).await;}
        if verb=="POST"{
            let name=field(&body,"name").trim();let slug=field(&body,"slug");let key=field(&body,"requestID");
            if !exact(&body,&["name","slug","requestID","workspace","domainRoot","creatorRole"])||!organization_http::profile(name,slug)||!identifier(key)||key.len()<16{return fail(400,"INVALID_ORGANIZATION");}
            let creator=match body.get("creatorRole"){None|Some(Value::Null)=>"owner",Some(Value::String(value))=>value.as_str(),_=>return fail(400,"INVALID_CREATOR_ROLE")};
            if !matches!(creator,"owner"|"manager") || (creator=="manager"&&body.get("workspace").is_none()){return fail(400,"INVALID_CREATOR_ROLE");}
            if let Some(value)=body.get("workspace"){
                if !domain_label(slug){return fail(400,"INVALID_DOMAIN");}
                let Some(mut payload)=workspace_payload(value,name,slug)else{return fail(400,"INVALID_WORKSPACE")};
                if creator=="manager"{payload["ownerPending"]=json!(true);}
                let encoded=payload.to_string();
                let digest=sha256_hex(&format!("{name}\n{slug}\n{encoded}"));
                let result=db.batch(vec![
                    query(&db,CREATE,&[h,d,&random()?,key,&digest,name,slug])?,
                    query(&db,INIT_WORKSPACE,&[h,d,key,&digest,slug,&encoded])?,
                    query(&db,WORKSPACE_RECEIPT,&[h,d,key,&digest])?
                ]).await?;
                let rows=result.last().ok_or_else(||Error::RustError("missing workspace receipt".into()))?.results::<Value>()?;
                if rows.len()!=1{return fail(409,"CONFLICT_OR_DENIED");}
                return Response::from_json(&json!({"ok":true,"items":rows}));
            }
            return receipt(&db,CREATE,&[h,d,&random()?,key,&sha256_hex(&format!("{name}\n{slug}")),name,slug]).await;
        }
    }
    if parts==["invitation","preview"]&&verb=="POST"{
        let token=field(&body,"token");
        if !exact(&body,&["token"])||!secret(token){return fail(400,"INVALID_INVITATION");}
        let digest=sha256_hex(token);
        return rows(&db,TEAM_INVITATION_PREVIEW,&[h,d,&digest],false).await;
    }
    if parts==["accept"]&&verb=="POST"{
        let token=field(&body,"token");
        if !exact(&body,&["token"])||!secret(token){return fail(400,"INVALID_INVITATION");}
        let digest=sha256_hex(token);
        let prior=query(&db,OWNER_ACCEPTED,&[h,d,&digest])?.all().await?.results::<Value>()?;
        if prior.len()==1{return Response::from_json(&json!({"ok":true,"items":prior}));}
        if query(&db,TEAM_INVITATION_PREVIEW,&[h,d,&digest])?.first::<Value>(None).await?.is_some_and(|r|r["role"]=="owner"){
            let manager_id=random()?;let manager_digest=sha256_hex(&random()?);
            let batch=db.batch(vec![
                query(&db,TEAM_OWNER_KEEP_MANAGER,&[h,d,&digest,&manager_id,&manager_digest])?,
                query(&db,OWNER_TRANSFER,&[h,d,&digest,&manager_id])?,
                query(&db,OWNER_MARK_INVITE,&[h,d,&digest])?,
                query(&db,OWNER_CLOSE_SETUP,&[h,d,&digest])?,
                query(&db,OWNER_CLEAR_REVIEW,&[h,d,&digest])?,
                query(&db,OWNER_ASSERT,&[h,d,&digest])?,
                query(&db,OWNER_ACCEPTED,&[h,d,&digest])?
            ]).await;
            let Ok(result)=batch else{return fail(409,"INVITATION_UNAVAILABLE");};
            let rows=result.last().ok_or_else(||Error::RustError("missing ownership receipt".into()))?.results::<Value>()?;
            if rows.len()!=1{return fail(409,"INVITATION_UNAVAILABLE");}
            return Response::from_json(&json!({"ok":true,"items":rows}));
        }
        // Read after triggers, in the same transaction. A lost response is
        // replayable only by the same verified member of this organization.
        let accepted=db.batch(vec![
            query(&db,ACCEPT,&[h,d,&digest])?,
            query(&db,TEAM_ACCEPTED,&[h,d,&digest])?
        ]).await?;
        let mut result=accepted.last().ok_or_else(||Error::RustError("missing team receipt".into()))?.results::<Value>()?;
        expose_duties(&mut result);
        if result.len()!=1{return fail(409,"INVITATION_UNAVAILABLE");}
        return Response::from_json(&json!({"ok":true,"items":result}));
    }
    let ["organizations",org,tail @ ..]=parts.as_slice()else{return fail(404,"NOT_FOUND")};
    let Some(access)=query(&db,ROLE,&[h,d,org])?.first::<Value>(None).await?else{return fail(403,"ACCESS_DENIED")};
    let member=field(&access,"role");
    if tail.is_empty()&&verb=="PATCH"{
        let name=field(&body,"name").trim();let slug=field(&body,"slug");
        if !matches!(member,"owner"|"admin"){return fail(403,"ACCESS_DENIED");}
        let Some(ver)=version(&body,1)else{return fail(400,"INVALID_VERSION")};
        if !exact(&body,&["name","slug","version"])||!organization_http::profile(name,slug){return fail(400,"INVALID_ORGANIZATION");}
        return receipt(&db,EDIT,&[h,d,org,name,slug,&ver]).await;
    }
    if tail==["branding"]&&verb=="GET"{return rows(&db,WORKSPACE,&[h,d,org],true).await;}
    let pending=query(&db,PENDING_MANAGER,&[h,d,org])?.first::<Value>(None).await?.is_some();
    if pending {
        match (verb,tail){
            ("GET",["team"])=>return rows(&db,TEAM_OWNER_INBOX,&[h,d,org],false).await,
            ("POST",["invites"])=>{
                if field(&body,"role")!="owner"{return fail(403,"OWNER_PENDING");}
                return invite_for_role(&db,h,d,org,"pending",&body).await;
            },
            ("POST",["team",id,"revoke"])=>{
                let Some(ver)=version(&body,1)else{return fail(400,"INVALID_VERSION")};
                if !exact(&body,&["version"]){return fail(400,"INVALID_VERSION");}
                return receipt(&db,OWNER_REVOKE,&[h,d,org,id,&ver]).await;
            },
            ("PUT",["branding"])=>{},
            _=>return fail(403,"OWNER_PENDING")
        }
    }
    if !matches!(member,"owner"|"admin") || (member=="admin" && tail==["draft"]){
        return fail(403,"OWNER_REQUIRED");
    }
    match (verb,tail){
        ("PUT",["branding"])=>{
            let Some(ver)=version(&body,0)else{return fail(400,"INVALID_VERSION")};
            if !exact(&body,&["workspace","version"]){return fail(400,"INVALID_WORKSPACE");}
            let Some(org_row)=query(&db,"SELECT slug FROM kb_org WHERE id=?1",&[org])?.first::<Value>(None).await?else{return fail(404,"NOT_FOUND")};
            if !domain_label(field(&org_row,"slug")){return fail(400,"INVALID_DOMAIN");}
            let Some(payload)=workspace_payload(&body["workspace"],"","")else{return fail(400,"INVALID_WORKSPACE")};
            receipt(&db,SAVE_WORKSPACE,&[h,d,org,&payload.to_string(),&ver,field(&org_row,"slug")]).await
        },
        ("GET",["team"])=>rows(&db,TEAM_MEMBERS,&[h,d,org],false).await,
        ("GET",["draft"])=>rows(&db,DRAFT,&[h,d,org],true).await,
        ("PUT",["draft"])=>{
            let Some(ver)=version(&body,0)else{return fail(400,"INVALID_VERSION")};
            if !exact(&body,&["draft","version"])||!organization_http::valid_draft(&body["draft"]){return fail(400,"INVALID_DRAFT");}
            receipt(&db,SAVE,&[h,d,org,&body["draft"].to_string(),&ver]).await
        },
        ("POST",["invites"])=>invite_for_role(&db,h,d,org,member,&body).await,
        ("PATCH",["team",id])=>{
            let Some(ver)=version(&body,1)else{return fail(400,"INVALID_VERSION")};
            if !exact(&body,&["role","version","duties"]){return fail(400,"INVALID_ROLE");}
            let Some(set)=Assignment::parse(&body)else{return fail(400,"INVALID_ROLE")};
            if member=="admin" && set.base()=="admin" {return fail(403,"OWNER_REQUIRED");}
            receipt(&db,TEAM_CHANGE_SET,&[h,d,org,id,&ver,&set.mask.to_string(),set.explicit_flag()]).await
        },
        ("POST",["team",id,"revoke"])=>{
            let Some(ver)=version(&body,1)else{return fail(400,"INVALID_VERSION")};
            if !exact(&body,&["version"]){return fail(400,"INVALID_VERSION");}
            receipt(&db,REVOKE,&[h,d,org,id,&ver]).await
        },
        _=>fail(404,"NOT_FOUND")
    }
}
