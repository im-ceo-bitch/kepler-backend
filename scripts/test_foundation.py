"""Regression tests for release preparation and isolation (no Cloudflare calls)."""
import json
import os
import socket
import subprocess
import sys
import tempfile
import threading
import unittest
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest.mock import patch

from local_runtime import expected_health, free_port, local_env, open_local, stop_group, local_worker
from release_foundation import (WASM_HEADER, bundle_inventory, check_workspace,
                                clean_build, prepare_bundle, release_record)


class FoundationTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        (self.root / 'src').mkdir()
        (self.root / 'src/lib.rs').write_text('pub const STAGE: u8 = 6;\npub const PRODUCTION_READY: bool = false;\n')
        (self.root / 'STAGE').write_text('06\n')
        (self.root / 'Cargo.toml').write_text('[workspace]\n')
        (self.root / 'Cargo.lock').write_text('# fixture lock\n')
        (self.root / 'wrangler.json').write_text('{"compatibility_date":"2026-07-08"}')
        self.build = self.root / 'build'
        self.build.mkdir()
        (self.build / 'index.js').write_text('export default {}')
        # A small valid WASM type section, not an executable server.
        (self.build / 'worker.wasm').write_bytes(WASM_HEADER + b'\x01\x01\x00')

    def test_preflight(self):
        check_workspace(self.root)

    def test_stale_runtime_date(self):
        (self.root / 'wrangler.json').write_text('{"compatibility_date":"2026-11-10"}')
        with self.assertRaisesRegex(ValueError, 'Runtime date'):
            check_workspace(self.root)

    def test_stage_mismatch(self):
        (self.root / 'STAGE').write_text('05\n')
        with self.assertRaisesRegex(ValueError, 'STAGE'):
            check_workspace(self.root)

    def test_production_blocked(self):
        p = self.root / 'src/lib.rs'
        p.write_text(p.read_text().replace('false', 'true'))
        with self.assertRaisesRegex(ValueError, 'Production'):
            check_workspace(self.root)

    def test_secret_file_blocked(self):
        for name in ('.env', '.dev.vars', '.dev.vars.preview'):
            p = self.root / name
            p.write_text('SYNTHETIC=1')
            with self.assertRaisesRegex(ValueError, 'secret file'):
                check_workspace(self.root)
            p.unlink()
        (self.root / '.env.example').write_text('SYNTHETIC=')
        check_workspace(self.root)

    def test_inventory_and_changes(self):
        before = release_record(self.root)
        self.assertEqual(set(before['files']), {'index.js', 'worker.wasm'})
        for p in (self.build / 'index.js', self.root / 'Cargo.lock', self.root / 'wrangler.json'):
            old = p.read_bytes()
            p.write_bytes(old + b' ')
            self.assertNotEqual(before, release_record(self.root))
            p.write_bytes(old)
        self.assertEqual(before, release_record(self.root))

    def test_missing_wasm(self):
        (self.build / 'worker.wasm').unlink()
        with self.assertRaises(ValueError):
            bundle_inventory(self.root)

    def test_invalid_wasm(self):
        (self.build / 'worker.wasm').write_bytes(b'not wasm')
        with self.assertRaisesRegex(ValueError, 'Invalid WASM'):
            bundle_inventory(self.root)

    def test_hidden_metadata_removed(self):
        (self.build / '.tmp').mkdir()
        (self.build / '.tmp/.gitignore').write_text('*')
        (self.build / '.gitignore').write_text('*')
        self.assertEqual(set(prepare_bundle(self.root)), {'index.js', 'worker.wasm'})
        self.assertFalse((self.build / '.tmp').exists())
        self.assertFalse((self.build / '.gitignore').exists())

    def test_symlink_rejected(self):
        (self.build / 'secret').symlink_to(self.root / 'Cargo.lock')
        with self.assertRaisesRegex(ValueError, 'Non-regular'):
            prepare_bundle(self.root)

    def test_clean_does_not_follow_symlink(self):
        clean_build(self.root)
        self.build.symlink_to(self.root / 'src', target_is_directory=True)
        with self.assertRaisesRegex(ValueError, 'Unsafe build'):
            clean_build(self.root)
        self.assertTrue((self.root / 'src/lib.rs').exists())

    def test_clean_build_preserves_lock(self):
        clean_build(self.root)
        self.assertFalse(self.build.exists())
        self.assertTrue((self.root / 'Cargo.lock').exists())

    def test_env_allowlist(self):
        with patch.dict(os.environ, {'CLOUDFLARE_API_TOKEN': 'fixture', 'GITHUB_TOKEN': 'fixture',
                                     'HTTPS_PROXY': 'fixture', 'NODE_OPTIONS': 'fixture',
                                     'IUMRAH_SESSION_SECRET': 'fixture'}):
            env = local_env(self.root)
        self.assertEqual(env['HOME'], str(self.root / 'home'))
        self.assertEqual(env['CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV'], 'false')
        for key in ('CLOUDFLARE_API_TOKEN', 'GITHUB_TOKEN', 'HTTPS_PROXY', 'NODE_OPTIONS', 'IUMRAH_SESSION_SECRET'):
            self.assertNotIn(key, env)

    def test_health_identity(self):
        good = dict(ok=True, language='rust', stage=6, productionReady=False,
                    kind='hotel-package-preview', revision='abc')
        self.assertTrue(expected_health(good, 6, 'abc'))
        for name, value in [('revision', 'old'), ('stage', 5), ('productionReady', True),
                            ('language', 'javascript'), ('ok', False), ('kind', 'other')]:
            self.assertFalse(expected_health({**good, name: value}, 6, 'abc'))
        self.assertFalse(expected_health([], 6, 'abc'))

    def test_local_only(self):
        for url in ('https://127.0.0.1/', 'http://example.invalid/', 'http://localhost/'):
            with self.assertRaisesRegex(ValueError, 'Only local'):
                open_local(urllib.request.Request(url), 1)

    def test_no_redirect_and_http_error(self):
        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass
            def do_GET(self):
                self.send_response(302 if self.path == '/redirect' else 503)
                if self.path == '/redirect':
                    self.send_header('Location', 'http://example.invalid/')
                self.end_headers()
        with ThreadingHTTPServer(('127.0.0.1', 0), Handler) as server:
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                for path, code in [('/redirect', 302), ('/error', 503)]:
                    with open_local(urllib.request.Request(f'http://127.0.0.1:{server.server_port}{path}'), 2) as r:
                        self.assertEqual(r.status, code)
            finally:
                server.shutdown()
                thread.join()

    def test_free_port(self):
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', free_port()))

    def test_stop_process_group(self):
        proc = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)'], start_new_session=True)
        try:
            stop_group(proc)
            self.assertIsNotNone(proc.poll())
        finally:
            if proc.poll() is None:
                stop_group(proc)

    def test_worker_reports_early_exit(self):
        bin_dir = self.root / 'bin'
        bin_dir.mkdir()
        executable = bin_dir / 'wrangler'
        executable.write_text('#!/bin/sh\necho synthetic-workerd-error\nexit 7\n')
        executable.chmod(0o755)
        env = local_env(self.root)
        env['PATH'] = str(bin_dir) + os.pathsep + env['PATH']
        with self.assertRaisesRegex(RuntimeError, r'local workerd exited \(7\)'):
            with local_worker(self.root, self.root / 'wrangler.json', self.root / 'state', env,
                              free_port(), self.root / 'worker.log', timeout=3):
                self.fail('must not reach HTTP tests')
        self.assertIn('synthetic-workerd-error', (self.root / 'worker.log').read_text())


if __name__ == '__main__':
    unittest.main()
