// Local testing only. Workers use index.mjs and never import node:fs.
import {readFileSync} from 'node:fs'
import {initSync} from './pkg/retail.js'
const module = new WebAssembly.Module(readFileSync(new URL('./pkg/retail_bg.wasm', import.meta.url)))
initSync({module})
export {priceEstimate, priceBreakdown} from './core.mjs'
