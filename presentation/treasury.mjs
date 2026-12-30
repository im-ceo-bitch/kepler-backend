// Isolated Kepler Payments 21 context, obligations, reservations and statements.
// This transport never opens a network connection. The host is the protocol
// identifier validated by the Rust payables adapter. Nothing here is routable.
const id = () => crypto.randomUUID();
const response = (body, status = 200) =>
  Response.json(body, { status, headers: { "Cache-Control": "no-store" } });

export function partnerConfig(state) {
  const org = state.org?.split("/").at(-1);
  if (!org || !state.supplier || !state.tenant) throw new Error("MISSING_TREASURY_SCOPE");
  state.bank ??= {
    config: {
      mode: "sandbox-v1", org, tenant: state.tenant, account_id: id(),
      host: "payments-staging.iumrah.app", evidence_source: "presentation-v1",
      access_id: id(), access_secret: id(), settlement_token: id(), auditor_token: id(),
      suppliers: { [state.supplier]: {
        enabled: true, currency: "USD", supplier_ref: "hotel-09", fee_bps: 100, fix_minor: 0
      } }
    },
    actor: id(), revision: 0, records: [],
    counts: { obligate: 0, reserve: 0, debit: 0, invalid: 0 }
  };
  const c = state.bank.config;
  if (c.org !== org || c.tenant !== state.tenant || !Object.hasOwn(c.suppliers, state.supplier))
    throw new Error("TREASURY_SCOPE_CHANGED");
  return c;
}

function accept(bank, event) {
  bank.counts[event.command.kind]++;
  return response(event, 201);
}

function eventFor(bank, command) {
  return { id: id(), revision: ++bank.revision, command, audit: {
    actor_id: bank.actor, request_id: id(), correlation_id: id(), created_at: new Date().toISOString()
  } };
}

function post(bank, rule, key, cmd, reject) {
  const money = cmd?.money;
  if (money?.currency !== "USD" || typeof money.amount_minor !== "string"
      || !/^[1-9][0-9]{0,8}$/.test(money.amount_minor)
      || Number(money.amount_minor) > 500000000) return reject();
  const repeat = prior => JSON.stringify(prior.command) === JSON.stringify(cmd)
    ? response(prior) : reject();
  if (cmd.kind === "obligate") {
    const ref = cmd.departure_ref;
    if (typeof ref !== "string" || !/^[a-f0-9]{8}(-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(ref)
        || key !== "iu9.obligate." + ref || cmd.route !== "iumrah"
        || cmd.account_id !== bank.config.account_id || cmd.supplier_ref !== rule.supplier_ref
        || cmd.invoice_ref !== "iu9.pay." + ref || cmd.terms_ref !== "iu9.terms." + ref
        || !/^\d{4}-\d{2}-\d{2}$/.test(cmd.due_on)) return reject();
    const prior = bank.records.find(r => r.paymentID === ref);
    if (prior) return repeat(prior.obligation);
    const obligation = eventFor(bank, cmd);
    bank.records.push({ paymentID: ref, obligation });
    return accept(bank, obligation);
  }
  if (cmd.kind === "reserve") {
    const record = bank.records.find(r => r.obligation.id === cmd.obligation_id);
    if (!record || key !== "iu9.reserve." + record.paymentID
        || record.obligation.command.money.amount_minor !== money.amount_minor) return reject();
    if (record.reservation) return repeat(record.reservation);
    record.reservation = eventFor(bank, cmd);
    return accept(bank, record.reservation);
  }
  return reject();
}

// Separate presenter action after reservation. A retry keeps both the original
// posting and the first statement identifier, also after a cold restart.
export function debit(state, paymentID) {
  const c = partnerConfig(state);
  const record = state.bank.records.find(r => r.paymentID === paymentID);
  if (!record?.reservation) throw new Error("NO_RESERVED_PAYOUT");
  if (record.statement) return record.statement.id;
  const rule = c.suppliers[state.supplier];
  const amount = Number(record.obligation.command.money.amount_minor);
  const fee = Math.ceil(amount * rule.fee_bps / 10000) + rule.fix_minor;
  const now = Date.now();
  const occurred_at = new Date(now).toISOString();
  const line = (evidence_ref, n, target = null) => ({
    evidence_ref, direction: "debit", money: { currency: rule.currency, amount_minor: String(n) },
    occurred_at, target
  });
  const lines = [];
  if (fee) lines.push(line("iu9.fee." + paymentID, fee));
  lines.push(line("iu9.pay." + paymentID, amount, {
    kind: "reservation", reservation_id: record.reservation.id, supplier_ref: rule.supplier_ref
  }));
  const sid = id();
  record.statement = {
    id: sid, revision: ++state.bank.revision,
    input: {
      account_id: c.account_id, statement_ref: "statement-" + sid, evidence_source: c.evidence_source,
      from_at: new Date(now - 1000).toISOString(), until_at: occurred_at, lines
    }
  };
  state.bank.counts.debit++;
  return sid;
}

async function report(statement) {
  const { lines, ...header } = statement.input;
  const source = new TextEncoder().encode(JSON.stringify(statement.input));
  const hash = await crypto.subtle.digest("SHA-256", source);
  const source_sha256 = Array.from(new Uint8Array(hash), b => b.toString(16).padStart(2, "0")).join("");
  return response({
    statement: { ...statement, input: { ...statement.input, source_sha256 } },
    summary: { ...header, statement_id: statement.id, revision: statement.revision,
      matched: lines.length, blocking: 0, ready: 0, mismatch: 0,
      unrecorded: 0, missing_bank: 0, reviewed: 0 },
    rows: lines.map(bank => ({
      bank, internal: bank, evidence_ref: bank.evidence_ref, status: "matched", action: null
    }))
  });
}

export async function bankRequest(state, req) {
  const reject = () => {
    if (state?.bank) state.bank.counts.invalid++;
    return response({ error: "TREASURY_REQUEST_DENIED" }, 409);
  };
  if (!state?.bank) return reject();
  const c = partnerConfig(state);
  const url = new URL(req.url);
  if (url.origin !== "https://" + c.host || url.search || url.hash || req.redirect !== "manual"
      || req.headers.get("CF-Access-Client-Id") !== c.access_id
      || req.headers.get("CF-Access-Client-Secret") !== c.access_secret) return reject();
  const token = req.headers.get("Authorization");
  const role = token === "Bearer " + c.settlement_token ? "settlement_operator"
    : token === "Bearer " + c.auditor_token ? "financial_auditor" : null;
  if (!role) return reject();
  const path = url.pathname;
  if (req.method === "GET" && path === "/v1/context")
    return response({ tenant_id: c.tenant, role, api_version: "v1", money_movement_enabled: false });
  if (role === "settlement_operator" && req.method === "POST" && path === "/v1/treasury/events") {
    let command;
    try { command = await req.json(); } catch { return reject(); }
    return post(state.bank, c.suppliers[state.supplier], req.headers.get("Idempotency-Key"), command, reject);
  }
  if (role !== "financial_auditor" || req.method !== "GET") return reject();
  for (const { obligation, reservation, statement } of state.bank.records) {
    if (reservation && path === "/v1/treasury/reservations/" + reservation.id)
      return response({ reservation, status: statement ? "confirmed" : "reserved" });
    if (!statement) continue;
    if (path === "/v1/treasury/obligations/" + obligation.id)
      return response({ obligation, paid_minor: obligation.command.money.amount_minor,
        unknown_minor: "0", reserved_minor: "0", unreserved_minor: "0",
        outstanding_minor: "0", canceled_minor: "0" });
    if (path === "/v1/treasury/statements/" + statement.id) return report(statement);
  }
  return reject();
}
