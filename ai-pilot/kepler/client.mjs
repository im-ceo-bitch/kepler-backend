// Equivalent to the worker-build fetch adapter for the private pilot.
// No Durable Objects, scheduled entry point, outbound fallback or public env.
import module from './index_bg.wasm'
import {initSync, fetch as rustFetch} from './index.js'
initSync({module})
export default class Client {
  constructor(ctx, env) { this.env = env; this.ctx = ctx }
  fetch(req) { return rustFetch(req, this.env, this.ctx) }
}
