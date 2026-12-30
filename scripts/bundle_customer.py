"""Build an isolated deployment directory without credentials or server dependencies."""
from pathlib import Path
from hashlib import sha256
import sys, json, shutil, sqlite3
from smoke_client_runtime import EXTRA
root=Path(__file__).resolve().parents[1]
out=Path(sys.argv[1]).resolve()
out.mkdir(parents=True,exist_ok=True)
if any(out.iterdir()): raise SystemExit('Use an empty destination')
build=root/'build'
for name in ['index.js','index_bg.wasm']:
    p=build/name
    assert not p.is_symlink()
    if name.endswith('wasm'):
        assert p.read_bytes().startswith(b'\x00asm')
    else:
        code=p.read_text()
        assert 'index_bg.wasm' in code and not any(x in code for x in ('legacy.fetch','legacy.scheduled','entry.mjs','iumrah-uz-worker.js','/cleanup/'))
    shutil.copyfile(p,out/name)
cfg={"name":"iumrah-client-rust-stage","main":"index.js","compatibility_date":"2026-07-08",
     "workers_dev":False,"preview_urls":False,"routes":[],"triggers":{"crons":[]},
     "vars":{"KEPLER_CLIENT_MODE":"rust-v1","KEPLER_CLIENT_HOST":"iumrah-client-rust-stage.helloiumrah.workers.dev",
             "KEPLER_IDENTITY_PROVIDER_MODE":"live-v1"}}
(out/'wrangler.json').write_text(json.dumps(cfg,indent=2)+'\n')
for name,extra in EXTRA.items():
    sql=(root/f"migrations/baseline/{name}_DB.sql").read_text()
    if name=="HOTELS":
        sql+="\n"+(root/"migrations/local/client_staging_once.sql").read_text()
    sql+='\n'+'\n'.join((root/f"migrations/local/client_{t}.sql").read_text() for t in extra)
    with sqlite3.connect(':memory:') as db: db.executescript(sql)
    (out/f"empty-{name}.sql").write_text(sql)
shutil.copy(root/'docs/CLIENT_RELEASE_RU.md',out/'README.md')
(out/'SHA256SUMS').write_text(''.join(f"{sha256(p.read_bytes()).hexdigest()}  {p.name}\n" for p in sorted(out.iterdir())))
