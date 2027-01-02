"""Stage the client Rust sources in a fresh directory. Never edit or deploy the original."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))
from smoke_client_runtime import EXTRA


def stage(dest):
    dest.mkdir()
    for name in ('src', 'crates', 'web', 'contracts', 'tests/fixtures'):
        shutil.copytree(ROOT / name, dest / name)
    for name in ('Cargo.toml', 'Cargo.lock', 'STAGE'):
        shutil.copyfile(ROOT / name, dest / name)

    lib = dest / 'src/lib.rs'
    text = lib.read_text()
    start = '#[cfg(target_arch = "wasm32")]\nmod edge {'
    end = '#[cfg(test)]\nmod tests {'
    if text.count(start) != 1 or text.count(end) != 1 or text.index(start) >= text.index(end):
        raise RuntimeError('Unexpected Kepler entrypoint')
    # The parent crate keeps hundreds of private production handlers which are
    # intentionally unreachable in this variant. Keep pilot diagnostics enabled.
    lib.write_text('#![allow(dead_code, unused_imports)]\n' + text[:text.index(start)] + '#[cfg(target_arch = "wasm32")]\nmod edge;\n#[cfg(target_arch = "wasm32")]\nmod pilot_checkout;\n\n'
                   + text[text.index(end):])
    # Reuse exactly the existing managed itinerary projection. The original GET
    # dispatcher can create a missing trip, so it is intentionally not exposed.
    checkout = dest / 'src/booking_checkout_http.rs'
    text = checkout.read_text()
    anchor = 'const ITINERARY: &str = r#"SELECT '
    if text.count(anchor) != 1:
        raise RuntimeError('Unexpected itinerary projection')
    checkout.write_text(text.replace(anchor, 'pub(crate) ' + anchor))
    # Same idempotent client guest checkout minus every external side effect.
    # Fail closed if upstream layout changes. No files in ROOT are modified.
    client = dest / 'src/client_booking_http.rs'
    text = client.read_text()
    for start, end, replacement in [
        ('    let device = field(intent, "pushDeviceToken")', '    let Some(auth) = booking_identity::authorize_booking',
         """    bookings.batch(vec![
        bookings.prepare(INSERT).bind(&args)?,
        bookings.prepare(INITIAL_EVENT).bind(&[s(id), s(&token_hash)])?,
    ]).await?;
"""),
        ('    if channel == Channel::Email {', '    if booking_identity::sync_booking_trip', ''),
    ]:
        if text.count(start) != 1 or text.count(end) != 1 or text.index(start) >= text.index(end):
            raise RuntimeError('Unexpected checkout implementation')
        text = text[:text.index(start)] + replacement + text[text.index(end):]
    client.write_text(text)
    for name in ('edge.rs', 'guest.sql', 'order-guest.sql', 'flight.sql', 'pilot_checkout.rs'):
        shutil.copyfile(HERE / name, dest / 'src' / name)


def schema(name):
    # Mirror scripts/bundle_customer.py, including client_staging_once exactly once.
    files = [ROOT / f'migrations/baseline/{name}_DB.sql']
    if name == 'HOTELS':
        files.append(ROOT / 'migrations/local/client_staging_once.sql')
    files.extend(ROOT / f'migrations/local/client_{t}.sql' for t in EXTRA[name])
    if name == 'HOTELS':
        files.append(HERE / 'pilot-checkout.sql')
    if name in ('BOOKINGS', 'FLIGHTS'):
        files.append(HERE / (name.lower() + '.sql'))
    sql = '\n'.join(path.read_text() for path in files)
    with sqlite3.connect(':memory:') as db:
        db.executescript(sql)
    return sql


def compile_wasm(source):
    """Portable fetch-only build with wasm-bindgen matching the Cargo.lock."""
    triple = 'wasm32-unknown-unknown'
    subprocess.run(['cargo', 'build', '--release', '--locked', '--target', triple], cwd=source, check=True)
    target = source / os.environ.get('CARGO_TARGET_DIR', 'target')
    bundle_wasm(source, target / triple / 'release' / 'kepler_backend.wasm')


def bundle_wasm(source, native):
    glue = source / 'bindings'
    out = source / 'build'
    glue.mkdir()
    out.mkdir()
    subprocess.run(['wasm-bindgen', '--target', 'web', '--no-typescript', '--out-name', 'index',
                    '--out-dir', glue, native], check=True)
    shutil.copyfile(HERE / 'client.mjs', glue / 'client.mjs')
    subprocess.run(['esbuild', glue / 'client.mjs', '--bundle', '--format=esm', '--platform=browser',
                    '--external:*.wasm', '--minify', '--outfile=' + str(out / 'index.js')], check=True)
    shutil.copyfile(glue / 'index_bg.wasm', out / 'index_bg.wasm')


def package(source, output):
    native = source / 'build'
    js = native / 'index.js'
    wasm = native / 'index_bg.wasm'
    if any(p.is_symlink() for p in (js, wasm)) or not wasm.read_bytes().startswith(b'\0asm'):
        raise RuntimeError('Missing native Wasm build')
    adapter = js.read_text()
    if 'index_bg.wasm' not in adapter or any(marker in adapter for marker in
                                            ('legacy.fetch', 'legacy.scheduled', 'entry.mjs', 'iumrah-uz-worker.js')):
        raise RuntimeError('Unexpected worker-build adapter')
    output.mkdir(parents=True, exist_ok=True)
    if any(output.iterdir()):
        raise RuntimeError('Use a new or empty pilot directory')
    target = output / 'kepler-client'
    target.mkdir()
    for item in (js, wasm):
        shutil.copyfile(item, target / item.name)
    for module in ('router.mjs', 'inventory.mjs'):
        shutil.copyfile(HERE / module, output / module)
    (output / 'main.mjs').write_text(
        "import Client from './kepler-client/index.js';\n"
        "import { makeRouter } from './router.mjs';\n"
        "export default makeRouter(Client);\n"
    )
    # This offline artifact has no public routes, storage identifiers or secrets.
    cfg = dict(name='kepler-ai-private', main='main.mjs', compatibility_date='2026-07-08',
               workers_dev=False, preview_urls=False, routes=[], triggers={'crons': []})
    (output / 'wrangler.json').write_text(json.dumps(cfg, indent=2) + '\n')
    for name in EXTRA:
        (output / f'empty-{name}.sql').write_text(schema(name))
    shutil.copyfile(HERE / 'catalog-demo.sql', output / 'catalog-demo.sql')
    (output / 'SHA256SUMS').write_text(''.join(
        f'{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.relative_to(output)}\n'
        for p in sorted(output.rglob('*')) if p.is_file()
    ))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('destination', type=Path)
    parser.add_argument('--bindgen', action='store_true', help='use wasm-bindgen and esbuild on PATH')
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        staged = Path(tmp) / 'client'
        stage(staged)
        subprocess.run(['cargo', 'check', '--locked', '--target', 'wasm32-unknown-unknown'], cwd=staged, check=True)
        if args.bindgen:
            compile_wasm(staged)
        else:
            subprocess.run(['worker-build', '--release', '--no-opt'], cwd=staged, check=True)
        package(staged, args.destination.resolve())
