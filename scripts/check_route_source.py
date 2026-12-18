#!/usr/bin/env python3
"""Static cross-check of Rust route tables and regexes against Stage 01 fixtures.
Not a Rust execution test; cargo tests remain authoritative.
"""
import json
import re
from pathlib import Path
from urllib.parse import unquote_to_bytes

root = Path(__file__).resolve().parents[1]
source = (root / 'crates/routing/src/lib.rs').read_text()
fixtures = json.loads((root / 'contracts/router-fixtures.json').read_text())


def array(name):
    found = re.search(r'const ' + name + r':\s*&\[\s*&str\s*\]\s*=\s*&\[(.*?)\];', source, re.S)
    assert found, f"Missing route array {name}"
    return re.findall(r'"([^"]+)"', found.group(1))


def regex(name):
    found = re.search(r'static ' + name + r':\s*LazyLock<Regex>\s*=.*?Regex::new\(\s*r"([^"]+)"\s*,?\s*\)', source, re.S)
    assert found, f"Missing route regex {name}"
    return re.compile(found.group(1).replace(r'\u{2028}', r'\u2028').replace(r'\u{2029}', r'\u2029'))


core, hotels, pending = (array(n) for n in ('CORE', 'HOTELS', 'PENDING'))
package, telegram, share = (regex(n) for n in ('PACKAGE_LINK', 'TELEGRAM', 'SHARE'))


def match(path, prefix):
    return path == prefix or path.startswith(prefix + '/') or (prefix.startswith('/.well-known/') and path.startswith(prefix))


def any_prefix(path, prefixes):
    return any(match(path, p) for p in prefixes)


def classify(path):
    if match(path, '/api/internal/kelvin'): return 'kelvin'
    if path == '/__iumrah/health': return 'health'
    if path == '/__iumrah/cutover': return 'cutover'
    if path == '/': return 'root'
    if match(path, '/api/services'): return 'services'
    if any_prefix(path, ['/api/flight-hub', '/v1']) or path == '/health': return 'flights'
    if any_prefix(path, ['/api/package', '/api/admin/package']) or path == '/.well-known/apple-app-site-association' or package.fullmatch(path): return 'packages'
    if telegram.fullmatch(path) or any_prefix(path, core): return 'core'
    if any_prefix(path, hotels): return 'hotels'
    return 'missing'


def pending_hotel(path):
    for prefix in ('/api/catalog/hotels', '/api/admin/hotels'):
        if match(path, prefix):
            raw = path[len(prefix):].lstrip('/').split('/')[0]
            try:
                if re.search(r'%(?![0-9a-fA-F]{2})', raw): return True
                decoded = unquote_to_bytes(raw).decode('utf-8')
            except UnicodeDecodeError:
                return True
            return decoded == 'client' if prefix == '/api/catalog/hotels' else decoded in ('chats', 'push', 'security', 'operations', 'telegram-care')
    return False


assert len(fixtures) == 121
for f in fixtures:
    path = f['path']
    actual = (classify(path), any_prefix(path, pending), pending_hotel(path), bool(share.fullmatch(path)))
    expected = tuple(f[k] for k in ('route', 'pendingCorePackage', 'pendingHotelOperation', 'publicTripShare'))
    assert actual == expected, (path, actual, expected)
print('Static route source cross-check: 121 fixtures / 484 comparisons passed (not Rust execution)')
