#!/usr/bin/env python3
"""Stage 02 release invariants, used by CI before and after real WASM smoke tests."""
import argparse
import hashlib
import json
import os
import re
import shutil
import stat
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WASM_HEADER = b'\x00asm\x01\x00\x00\x00'


def sha_file(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def check_workspace(root):
    # Wrangler can load these automatically even in local mode. No real secrets
    # belong in a quality-gate checkout. Example templates are allowed.
    for pattern in ('.env*', '.dev.vars*'):
        for path in root.glob(pattern):
            if path.name.endswith(('.example', '.template', '.sample')) and path.is_file() and not path.is_symlink():
                continue
            raise ValueError(f'Local secret file not allowed in CI: {path.name}')
    stage = (root / 'STAGE').read_text().strip()
    source = (root / 'src/lib.rs').read_text()
    match = re.search(r'pub\s+const\s+STAGE\s*:\s*u8\s*=\s*(\d+)\s*;', source)
    if not re.fullmatch(r'0[1-9]|1[0-2]', stage) or not match or int(stage) != int(match[1]):
        raise ValueError('STAGE and Rust health contract differ')
    if not re.search(r'pub\s+const\s+PRODUCTION_READY\s*:\s*bool\s*=\s*false\s*;', source):
        raise ValueError('Production remains disabled during reconstruction')
    config = json.loads((root / 'wrangler.json').read_text())
    if config.get('compatibility_date') != '2026-07-08':
        raise ValueError('Runtime date must match pinned Wrangler 4.107.0 / workerd (Build Fix 07)')
    if not (root / 'Cargo.toml').is_file():
        raise ValueError('Cargo workspace missing')


def clean_build(root):
    build = root / 'build'
    if build.is_symlink() or (build.exists() and not build.is_dir()):
        raise ValueError('Unsafe build directory')
    if build.exists():
        shutil.rmtree(build)


def prepare_bundle(root):
    # actions/upload-artifact@v4 omits hidden files. Remove generated hidden
    # wasm-pack metadata from the tested payload so both smoke suites exercise
    # exactly the file set available to the deploy job. Never follow symlinks.
    build = root / 'build'
    if build.is_symlink() or not build.is_dir():
        raise ValueError('Missing or unsafe build directory')
    hidden = []
    for current, dirs, names in os.walk(build, followlinks=False):
        for name in dirs + names:
            path = Path(current) / name
            mode = path.lstat().st_mode
            if stat.S_ISLNK(mode) or not (stat.S_ISDIR(mode) or stat.S_ISREG(mode)):
                raise ValueError(f'Non-regular bundle member: {path.relative_to(build)}')
            if name.startswith('.'):
                hidden.append(path)
    for path in sorted(hidden, key=lambda item: len(item.parts), reverse=True):
        if path.is_dir():
            shutil.rmtree(path)
        else:
            path.unlink()
    return bundle_inventory(root)


def bundle_inventory(root):
    build = root / 'build'
    if build.is_symlink() or not build.is_dir():
        raise ValueError('Missing or unsafe build directory')
    files = {}
    wasm_count = 0
    for current, dirs, names in os.walk(build, followlinks=False):
        for name in dirs + names:
            path = Path(current) / name
            mode = path.lstat().st_mode
            if stat.S_ISLNK(mode) or not (stat.S_ISDIR(mode) or stat.S_ISREG(mode)):
                raise ValueError(f'Non-regular bundle member: {path.relative_to(build)}')
            if not stat.S_ISREG(mode):
                continue
            rel = path.relative_to(build).as_posix()
            if any(part.startswith('.') for part in Path(rel).parts):
                raise ValueError(f'Hidden artifact would be omitted by upload: {rel}')
            size = path.stat().st_size
            if path.suffix == '.wasm':
                with path.open('rb') as stream:
                    if size <= len(WASM_HEADER) or stream.read(len(WASM_HEADER)) != WASM_HEADER:
                        raise ValueError(f'Invalid WASM module header or empty module: {rel}')
                wasm_count += 1
            files[rel] = {'sha256': sha_file(path), 'bytes': size}
    if not files.get('index.js', {}).get('bytes') or not wasm_count:
        raise ValueError('Expected nonempty build/index.js and WASM module(s)')
    return dict(sorted(files.items()))


def release_record(root):
    lock = root / 'Cargo.lock'
    if lock.is_symlink() or not lock.is_file() or not lock.stat().st_size:
        raise ValueError('Missing dependency lock')
    return {
        'stage': (root / 'STAGE').read_text().strip(),
        'revision': os.environ.get('GITHUB_SHA', 'local'),
        'lock_sha256': sha_file(lock),
        'config_sha256': sha_file(root / 'wrangler.json'),
        'files': bundle_inventory(root),
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('action', choices=('preflight', 'clean', 'record', 'verify'))
    parser.add_argument('--record', type=Path, default=ROOT / '.wrangler/kepler-release.json')
    args = parser.parse_args()
    if args.action == 'preflight':
        check_workspace(ROOT)
    elif args.action == 'clean':
        clean_build(ROOT)
    elif args.action == 'record':
        prepare_bundle(ROOT)
        record = release_record(ROOT)
        args.record.parent.mkdir(parents=True, exist_ok=True)
        args.record.write_text(json.dumps(record, indent=2, sort_keys=True) + '\n')
        print(f"Release inventory recorded: {len(record['files'])} files")
    else:
        expected = json.loads(args.record.read_text())
        if expected != release_record(ROOT):
            raise ValueError('Tested release bundle, config or dependency lock changed')
        print('Release inventory unchanged after HTTP gates')


if __name__ == '__main__':
    main()
