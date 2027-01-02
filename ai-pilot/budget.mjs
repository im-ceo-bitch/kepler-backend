// A fixed upper bound covers all pilot devices, verification probes and tool
// follow-ups. Count reservations, not provider bills. Never retry or refund an
// ambiguous upstream result, and never key the allowance to a removable session.
function ceiling(env) {
  const value=env.PILOT_DAILY_MODEL_CALLS
  if (value===undefined) return 160
  if (typeof value!=='string'||!/^(0|[1-9][0-9]{0,2})$/.test(value)||Number(value)>160)
    throw Error('pilot daily allowance')
  return Number(value)
}

export async function generationUsage(env) {
  try {
    const limit=ceiling(env)
    const row=await env.AI_DB.prepare(`SELECT unixepoch()/86400 AS today,unixepoch() AS observed,
      u.day_utc,u.used,u.blocked_until FROM (SELECT 1 AS id) s
      LEFT JOIN ai_generation_budget u ON u.id=s.id`).first()
    if (!row || row.day_utc>row.today) return null
    return {limit,used:row.day_utc===row.today?row.used:0,
      resetAt:(row.today+1)*86400,retryAt:row.blocked_until>row.observed?row.blocked_until:null}
  } catch {
    // The owner must still be able to pause and disconnect during migration.
    return null
  }
}

export async function reserveGeneration(env) {
  const limit=ceiling(env)
  if (limit===0) return false
  // One statement, on the primary. Two devices racing for the last slot cannot
  // both receive it. A clock rollback or a 429 cooldown never creates new slots.
  const row=await env.AI_DB.prepare(`INSERT INTO ai_generation_budget(id,day_utc,used,blocked_until)
    VALUES(1,unixepoch()/86400,1,0)
    ON CONFLICT(id) DO UPDATE SET day_utc=excluded.day_utc,
      used=CASE WHEN day_utc=excluded.day_utc THEN used+1 ELSE 1 END
    WHERE blocked_until<=unixepoch()
      AND (day_utc<excluded.day_utc OR (day_utc=excluded.day_utc AND used<?))
    RETURNING used`).bind(limit).first()
  return !!row
}

export async function coolDown(env,retryAfter) {
  // Always pause on 429, even if the server omitted Retry-After. This is a
  // minimum delay only. No background task is scheduled to spend a call.
  const delay=/^\d{1,9}$/.test(retryAfter||'')?Number(retryAfter):
    Math.ceil((Date.parse(retryAfter)-Date.now())/1000)
  const seconds=Math.min(86400,Math.max(30,Number.isFinite(delay)?delay:60))
  await env.AI_DB.prepare(`UPDATE ai_generation_budget
    SET blocked_until=max(blocked_until,unixepoch()+?) WHERE id=1`).bind(seconds).run()
}
