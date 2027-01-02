#!/bin/sh
# Pass the packaged Prebuilt directory. Optional argument 2 must not exist.
# Only standalone local workers and disposable databases; never publishes.
set -eu
if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
  echo "Usage: sh tests/rich-local.sh PATH_TO_PREBUILT [NEW_OUTPUT_DIRECTORY]" >&2
  exit 2
fi
artifacts=$(cd "$1" && pwd -P)
if [ "$#" -eq 2 ]; then
  mkdir -m 700 -- "$2"
  out=$(cd "$2" && pwd -P)
  export TRAVEL_CAPTURE="$out/ios-wire.ndjson"
  export TRAVEL_RECEIPT="$out/receipt.json"
else
  unset TRAVEL_CAPTURE TRAVEL_RECEIPT
fi
unset PILOT_TEST_EXPORT
cd "$(dirname "$0")/.."
export CLOUDFLARE_CF_FETCH_ENABLED=false WRANGLER_SEND_METRICS=false NODE_ENV=test
export PILOT_KEPLER_BUNDLE="$artifacts/KeplerBundle"
worker=${MINIFLARE_WORKERD_PATH:-$(node -p "require('workerd').default")}
export MINIFLARE_WORKERD_PATH="$worker"
"$worker" --version
node --version
for suite in travel-worker workerd approval-local; do
  node "tests/$suite.cjs" "$artifacts/Gateway" "$artifacts/Kepler"
done
