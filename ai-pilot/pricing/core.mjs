// The caller must resolve availability, date, currency and party scope against
// Kepler before supplying cost inputs. No device or model input belongs here.
import {estimate_json, breakdown_json} from './pkg/retail.js'
const failure = code => Object.assign(new Error(code), {code})

export function priceEstimate(input) {
  let payload
  try { payload = JSON.stringify(input) } catch { throw failure('INVALID_COMPONENTS') }
  if (!payload || payload.length > 16384) throw failure('INVALID_COMPONENTS')
  const estimate = JSON.parse(estimate_json(payload))
  if (typeof estimate?.error === 'string') throw failure(estimate.error)
  if (estimate?.bookingAllowed !== false || estimate.isEstimated !== true ||
      estimate.currency !== 'USD' || !Number.isFinite(estimate.totalPackagePrice) ||
      !Number.isFinite(estimate.pricePerPerson) ||
      estimate.totalPackagePrice <= 0 || estimate.pricePerPerson <= 0) {
    throw failure('INVALID_ESTIMATE')
  }
  return estimate
}

// Optional, public-only decoration. Missing or unreconciled amounts must
// never prevent a valid estimate from being displayed on its own.
export function priceBreakdown(input) {
  try {
    const payload = JSON.stringify(input)
    if (!payload || payload.length > 16384) return null
    const rows = JSON.parse(breakdown_json(payload))
    if (!Array.isArray(rows) || !rows.length || rows.length > 16) return null
    return rows.map(({kind, cents}) => ({kind, cents}))
  } catch {
    return null
  }
}
