// Workers supplies an already compiled module. No fetch or dynamic compilation.
import module from './pkg/retail_bg.wasm'
import {initSync} from './pkg/retail.js'
initSync({module})
export {priceEstimate, priceBreakdown} from './core.mjs'
