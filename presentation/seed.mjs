// Only used by the isolated presentation worker. Each trip has its own SQLite
// storage, random private sessions and an independent opening balance.
import { schema } from "./schema.mjs";

const token = () => btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(32))))
  .replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");

async function digest(secret) {
  const bytes = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(secret));
  return Array.from(new Uint8Array(bytes), b => b.toString(16).padStart(2, "0")).join("");
}

async function identity() {
  const actor = { token: token(), install: crypto.randomUUID(), secret: token() };
  const [session, device] = await Promise.all([digest(actor.token), digest(actor.secret)]);
  return { actor, session, device, org: token(), uid: token() };
}

function install(sql, identity, kind, pid, created, expires) {
  const { actor, uid, session, device, org } = identity;
  const agency = kind === "owner";
  const slug = agency ? "safa-umrah" : "hijaz-services";
  const name = agency ? "Safa Umrah" : "Hijaz Services";
  const email = kind + "@example.invalid";
  const deviceID = crypto.randomUUID();
  sql.exec("INSERT INTO pilgrims(id,first_name,last_name) VALUES(?,?,?)",
    pid, agency ? "Саид" : "Амир", agency ? "Каримов" : "Хасан");
  // No sign-in forms, no reusable passwords. The two server-side sessions are
  // bound to distinct installations and cannot be used in any other database.
  sql.exec(`INSERT INTO iumrah_accounts
    (pilgrim_id,password_salt,password_hash,activated_at,password_updated_at)
    VALUES(?,?,?,?,?)`, pid, token(), token(), created, created);
  sql.exec(`INSERT INTO iumrah_client_account_emails
    (pilgrim_id,email_normalized,email_display,verified_at,updated_at) VALUES(?,?,?,?,?)`,
    pid, email, email, created, created);
  sql.exec(`INSERT INTO iumrah_account_sessions
    (token_hash,pilgrim_id,created_at,expires_at,last_used_at) VALUES(?,?,?,?,?)`,
    session, pid, created, expires, created);
  sql.exec(`INSERT INTO iumrah_client_devices
    (id,pilgrim_id,installation_id,secret_hash,created_at,first_seen_at,last_seen_at,is_primary)
    VALUES(?,?,?,?,?,?,?,1)`, deviceID, pid, actor.install, device, created, created, created);
  sql.exec(`INSERT INTO iumrah_client_session_bindings
    (session_id,token_hash,pilgrim_id,device_id,created_at,last_seen_at)
    VALUES(?,?,?,?,?,?)`, crypto.randomUUID(), session, pid, deviceID, created, created);
  sql.exec("INSERT INTO kb_people(uid,pid) VALUES(?,?)", uid, pid);
  sql.exec(`INSERT INTO kb_org(id,owner,request_key,initial_hash,name,slug)
    VALUES(?,?,?,lower(hex(randomblob(32))),?,?)`, org, uid, token(), name, slug);
  const payload = {
    name, slug, country: "UZ", city: "Tashkent", currency: "USD",
    workspace: { email, accent: "#176B52", phone: "", logo: "" }
  };
  sql.exec("INSERT INTO kb_draft(org,payload,version) VALUES(?,?,1)", org, JSON.stringify(payload));
  sql.exec("INSERT INTO kb_company_verification(org,status) VALUES(?,'verified')", org);
}

export async function bootstrap(ctx) {
  const { state, sql } = ctx;
  if (state.actors || state.org || state.supplier) throw new Error("ALREADY_PROVISIONED");
  const [owner, supplier] = await Promise.all([identity(), identity()]);
  const now = Date.now();
  const created = new Date(now).toISOString();
  const expires = new Date(now + 7 * 86400_000).toISOString();
  for (const ddl of schema) sql.exec(ddl);
  install(sql, owner, "owner", 100001, created, expires);
  install(sql, supplier, "supplier", 100002, created, expires);
  state.actors = { owner: owner.actor, supplier: supplier.actor };
  state.org = "/api/business/v1/organizations/" + owner.org;
  state.supplier = supplier.org;
  state.tenant ??= crypto.randomUUID();
  sql.exec(`INSERT INTO kb_pilot_scope
    (country,agency,supplier,component,mode,approved_at,enabled_until,evidence)
    SELECT 'UZ',?, ?, c.value, m.value, unixepoch(), unixepoch()+604800,lower(hex(randomblob(32)))
      FROM json_each('["hotel","flight","visa","transfer","guide","meal","ziyarat"]') c
      CROSS JOIN json_each('["manual","hybrid","iumrah"]') m`, owner.org, supplier.org);
  sql.exec("INSERT INTO kb_payout_sandbox(org,tenant,enabled) VALUES(?,?,1)", owner.org, state.tenant);

  // Master 05 checks the owner, revision, unique receipt and actual account.
  // Opening a bank position does not count as a client's incoming payment.
  const finance = state.org + "/finance";
  const { revision } = await ctx.call("GET", finance + "/revision");
  await ctx.call("POST", finance + "/entries", {
    id: crypto.randomUUID(), revision, target: "bank", kind: "opening",
    amountMinor: 200000, note: "Начальный остаток на тестовом счёте"
  });
}
