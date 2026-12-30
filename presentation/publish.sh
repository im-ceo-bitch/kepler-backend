#!/bin/bash
# One explicit deployment for the demo only. No root Worker or D1 operations.
set -euo pipefail
umask 077
cd "$(dirname "$0")"
export WRANGLER_SEND_METRICS=false
export CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV=false
if [[ "$#" -gt 1 || ( "$#" -eq 1 && "$1" != "--check" ) ]]; then
  echo 'Usage: bash presentation/publish.sh [--check]' >&2
  exit 2
fi
python3 - <<'PY'
from pathlib import Path
import json,hashlib
config=json.loads(Path("wrangler.json").read_bytes())
if (config["name"]!="iumrah-business-sandbox" or config["main"]!="index.mjs" or
    config.get('routes') or config.get("d1_databases") or config.get("services") or config.get("build")):
    raise SystemExit("Expected the independent presentation configuration")
for f,expected in json.loads(Path("release.json").read_text()).items():
    if hashlib.sha256(Path(f).read_bytes()).hexdigest()!=expected:
        raise SystemExit("Presentation file changed: "+f)
print("PASS presentation release")
PY
if [[ "${1:-}" == "--check" ]]; then exit 0; fi
if ! command -v npx >/dev/null; then echo "Install Node.js with npx first." >&2; exit 1; fi
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
python3 - "$scratch/secret.json" <<'PY'
import json,os,secrets,sys,re
from pathlib import Path
value=os.environ.get("PRESENTATION_KEY","")
if not value:
    if os.environ.get("CI"): raise SystemExit("Set PRESENTATION_KEY in the isolated deployment environment")
    path=Path.home()/".config"/"iumrah"/"presentation-access.txt"
    if path.resolve().is_relative_to(Path.cwd().parent): raise SystemExit("Keep access code outside repo")
    if not path.exists():
        path.parent.mkdir(mode=0o700,parents=True,exist_ok=True)
        with path.open("x") as f:f.write(secrets.token_urlsafe(32)+"\n")
    value=path.read_text().strip()
    print("Код доступа для iPhone сохранён в",path)
if not re.fullmatch("[A-Za-z0-9_-]{32,128}",value):raise SystemExit("Invalid presentation key format")
Path(sys.argv[1]).write_text(json.dumps(dict(PRESENTATION_KEY=value)))
PY
unset PRESENTATION_KEY
npx --yes wrangler@4.107.0 deploy --config wrangler.json --secrets-file "$scratch/secret.json"
printf '%s\n' 'Адрес для текущей сборки iOS — https://iumrah-business-sandbox.helloiumrah.workers.dev'
