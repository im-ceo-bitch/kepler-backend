// Single-purpose beta entry. No route or datastore shared with public iumrah.
import gateway from './index.mjs'
import {pilotDatabase} from './isolated/store.mjs'
export {PilotStore} from './isolated/store.mjs'

function isolated(env) {
  if (!env.PILOT_STORE || env.AI_DB) throw Error('isolated binding required')
  return {...env,AI_DB:pilotDatabase(env.PILOT_STORE)}
}
export default {
  fetch(request,env,ctx) {
    // An accidental route cannot enable a phone. This entry is owner-only
    // unless an operator deliberately configures the separate device profile.
    const url=new URL(request.url)
    const pilot=isolated(env)
    if (env.PILOT_OWNER_ONLY!=='0') {
      pilot.PILOT_OWNER_ONLY='1'
      if (url.origin!==env.OWNER_ORIGIN || ['/owner/pair','/owner/unpair','/owner/receipt'].includes(url.pathname))
        return Response.json({error:'forbidden'},{status:403,headers:{'Cache-Control':'private, no-store'}})
    }
    return gateway.fetch(request,pilot,ctx)
  },
  async scheduled(event,env,ctx) {
    const pilot=isolated(env)
    await gateway.scheduled(event,pilot,ctx)
    await pilot.AI_DB.prepare('DELETE FROM owner_questions WHERE started<=unixepoch()-900').run()
    await pilot.AI_DB.prepare('UPDATE owner_session SET session_hash=NULL WHERE expires<=unixepoch() AND session_hash IS NOT NULL').run()
    await pilot.AI_DB.prepare('UPDATE owner_config SET enabled=0,verified=NULL,expires=NULL,sealed=NULL,binding=NULL,model=NULL,revision=revision+1 WHERE expires<=unixepoch() AND sealed IS NOT NULL').run()
  }
}
