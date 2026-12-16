#!/usr/bin/env python3
"""Protect current stage deployment scope. No account API calls or credentials."""
import json
from pathlib import Path

root = Path(__file__).resolve().parents[1]
expected = {
    'name': 'kepler-backend-preview', 'main': 'build/index.js',
    'compatibility_date': '2026-07-08', 'workers_dev': True,
    'preview_urls': False, 'routes': [], 'triggers': {'crons': []},
    'build': {'command': 'worker-build --release'},
}
if json.loads((root / 'wrangler.json').read_text()) != expected:
    raise SystemExit('Preview configuration changed: manual review required')
for suffix in ('*.js', '*.ts', '*.mjs', '*.cjs', '*.tsx', '*.jsx'):
    for directory in ('src', 'crates'):
        if any((root / directory).rglob(suffix)):
            raise SystemExit('Non-Rust server source rejected')
for path in ('wrangler.toml', 'wrangler.jsonc', '.wrangler/deploy/config.json', '.kepler-fixture.generated.json'):
    if (root / path).exists():
        raise SystemExit('Unexpected deployment configuration')
print('Preview-only config; no routes, cron, D1, R2 or production bindings')
