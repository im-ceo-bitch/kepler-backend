#!/usr/bin/env python3
"""Trusted CI tool, not server code. Validate entire delta before touching files."""
import argparse
import hashlib
import json
import re
import stat
import zipfile
from pathlib import Path

MAX_FILES = 1000
MAX_BYTES = 32 * 1024 * 1024
MAX_FILE = 8 * 1024 * 1024
MANIFEST = 'update-manifest.json'


def digest(data):
    return hashlib.sha256(data).hexdigest()


def permitted(name):
    if not re.fullmatch(r'[A-Za-z0-9_.\-/]+', name):
        return False
    parts = name.split('/')
    if any(not p or p.startswith('.') for p in parts):
        return False
    if name in ('Cargo.toml', 'Cargo.lock', 'README.md'):
        return True
    if parts[0] in ('src', 'crates', 'tests'):
        return name.endswith('.rs') or parts[-1] == 'Cargo.toml'
    if parts[0] in ('contracts', 'docs'):
        return name.endswith(('.json', '.md'))
    if parts[0] == 'migrations':
        return name.endswith('.sql')
    return False


def safe_target(root, name):
    target = root / name
    for p in (target, *target.parents):
        if p == root:
            break
        if p.is_symlink():
            raise ValueError('symlink destination')
        if p != target and p.exists() and not p.is_dir():
            raise ValueError('parent is not directory')
    if target.exists() and not target.is_file():
        raise ValueError('destination is not regular file')
    return target


def validate(root, archive):
    if archive.stat().st_size > MAX_BYTES:
        raise ValueError('archive too large')
    stage = (root / 'STAGE').read_text().strip()
    with zipfile.ZipFile(archive) as z:
        infos = z.infolist()
        if not infos or len(infos) > MAX_FILES + 1:
            raise ValueError('invalid member count')
        seen = set()
        data = {}
        total = 0
        for entry in infos:
            name = entry.filename
            mode = entry.external_attr >> 16
            if entry.is_dir() or stat.S_IFMT(mode) not in (0, stat.S_IFREG):
                raise ValueError('only regular files allowed')
            if name.casefold() in seen or entry.flag_bits & 1:
                raise ValueError('duplicate or encrypted entry')
            seen.add(name.casefold())
            if name != MANIFEST and not permitted(name):
                raise ValueError(f'protected or invalid path: {name}')
            total += entry.file_size
            if entry.file_size > MAX_FILE or total > MAX_BYTES:
                raise ValueError('uncompressed size limit')
            data[name] = z.read(entry)
        raw = data.pop(MANIFEST, None)
        if raw is None:
            raise ValueError('missing manifest')
        m = json.loads(raw)
        if set(m) != {'schema', 'base_stage', 'target_stage', 'files'} or m['schema'] != 1:
            raise ValueError('manifest schema')
        if m['base_stage'] != stage or not re.fullmatch(r'[0-9]{2}', stage):
            raise ValueError('wrong base stage')
        target = m['target_stage']
        if not isinstance(target, str) or not re.fullmatch(r'[0-9]{2}', target) or not int(stage) <= int(target) <= min(12, int(stage)+1):
            raise ValueError('wrong target stage')
        if not isinstance(m['files'], dict) or not data or set(m['files']) != set(data):
            raise ValueError('manifest membership mismatch')
        # Reject file/directory collisions within payload before writing.
        lower_names = set(n.casefold() for n in data)
        for name, payload in data.items():
            if any('/'.join(name.split('/')[:i]).casefold() in lower_names for i in range(1, len(name.split('/')))):
                raise ValueError('conflicting file paths')
            dest = safe_target(root, name)
            record = m['files'][name]
            if not isinstance(record, dict) or set(record) != {'before', 'after'} or record['after'] != digest(payload):
                raise ValueError('payload hash mismatch')
            before = digest(dest.read_bytes()) if dest.exists() else None
            if record['before'] != before:
                raise ValueError('base file hash mismatch')
        return target, data


def apply(root, archive):
    stage, data = validate(root, archive)
    # Run in a disposable clean checkout; Git commit is the publication boundary.
    for name, payload in data.items():
        dest = safe_target(root, name)
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(payload)
    (root / 'STAGE').write_text(stage + '\n')
    archive.unlink()
    print(f'Validated and applied {len(data)} files; stage {stage}')


if __name__ == '__main__':
    p = argparse.ArgumentParser()
    p.add_argument('--root', type=Path, default=Path('.'))
    args = p.parse_args()
    root = args.root.resolve()
    archives = sorted(root.glob('kepler-backend-update-*.zip'))
    if len(archives) != 1:
        p.error('exactly one kepler-backend-update-*.zip required')
    apply(root, archives[0])
