import {priceEstimate,priceBreakdown} from './pricing/index.mjs'
import {initSync, validate_turn, Events} from './gateway/pkg/kepler_ai_gateway.js'
import module from './gateway/pkg/kepler_ai_gateway_bg.wasm'
import * as owner from './owner/index.mjs'
import {searchHotels} from './hotels.mjs'
import {makeService} from './service.mjs'

initSync({module})
const service = makeService({owner, validate:validate_turn, Events, searchHotels, priceEstimate, priceBreakdown, inference:fetch})
export default {
  fetch:service,
  async scheduled(_event,env) {
    await env.AI_DB.prepare('DELETE FROM ai_devices WHERE expires <= unixepoch()').run()
    await env.AI_DB.prepare('DELETE FROM owner_flow WHERE expires <= unixepoch()').run()
  }
}
