#!/bin/sh
# Disposable workerd instances and in-memory D1. No deployment, live credentials
# or remote origins. Argument 2 is an optional, new, private output directory.
set -eu
if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
  echo "Usage: sh tests/booking-local.sh PATH_TO_PREBUILT [NEW_OUTPUT_DIRECTORY]" >&2
  exit 2
fi
artifacts=$(cd "$1" && pwd -P)
unset BOOKING_CAPTURE PILOT_TEST_EXPORT
if [ "$#" -eq 2 ]; then
  mkdir -m 700 -- "$2"
  BOOKING_CAPTURE=$(cd "$2" && pwd -P)
  export BOOKING_CAPTURE
fi
cd "$(dirname "$0")/.."
export CLOUDFLARE_CF_FETCH_ENABLED=false WRANGLER_SEND_METRICS=false NODE_ENV=test
worker=${MINIFLARE_WORKERD_PATH:-$(node -p "require('workerd').default")}
export MINIFLARE_WORKERD_PATH="$worker"
"$worker" --version
node --version
unset PILOT_KEPLER_BUNDLE
node kepler/checkout-test.cjs "$artifacts/Kepler"
export PILOT_KEPLER_BUNDLE="$artifacts/KeplerBundle"
node tests/checkout-worker.cjs "$artifacts/Gateway" "$artifacts/Kepler"
node tests/approval-local.cjs "$artifacts/Gateway" "$artifacts/Kepler"
