"""Offline pilot evidence checks. Synthetic receipts, no network or persisted private key."""
from contextlib import redirect_stdout
from datetime import datetime, timezone
import io
import hashlib
import sqlite3
import json
from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import master12_pilot as gate

NOW = datetime(2026, 12, 29, 12, tzinfo=timezone.utc)
# One disposable signing key per test. Only its public part leaves this process.
SIGN = """
const fs = require('node:fs');
const crypto = require('node:crypto');
const {privateKey, publicKey} = crypto.generateKeyPairSync('ed25519');
fs.writeFileSync(process.argv[1], publicKey.export({format:'pem',type:'spki'}));
fs.writeFileSync(process.argv[2], crypto.sign(null, fs.readFileSync(0), privateKey));
"""


class Pilot(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.proof = self.base / 'review'
        self.proof.mkdir()
        self.key = self.base / 'trusted.pem'
        self.backend = self.base / 'backend.zip'
        self.business = self.base / 'business.zip'
        self.backend.write_bytes(b'backend synthetic bytes')
        self.business.write_bytes(b'business synthetic bytes')
        self.args = ['--country', 'UZ', '--company', 'org-1', '--supplier', 'hotel-1',
                     '--service', 'hotel', '--mode', 'hybrid', '--backend', str(self.backend),
                     '--business', str(self.business)]
        self.scope = self.invoke('draft', 0)['scope']
        self.data = self.filled(self.scope)

    def filled(self, scope):
        for name in gate.checklist(scope):
            (self.proof / (name+'.txt')).write_bytes(('synthetic ' + name).encode())
        data = gate.draft(scope, self.proof)
        data.update(decision='pilot_accepted', approvedAt='2026-12-29T10:00:00Z', validUntil='2026-12-30T10:00:00Z')
        for row in data['checks'].values():
            row['observedAt'] = '2026-12-28T11:00:00Z'
        return data

    def invoke(self, action, status, *extra):
        buf = io.StringIO()
        with redirect_stdout(buf):
            self.assertEqual(status, gate.main([action, *self.args, *extra]))
        return json.loads(buf.getvalue())

    def sign(self, data):
        raw = json.dumps(data).encode()
        (self.proof / 'review.json').write_bytes(raw)
        run(['node', '-e', SIGN, self.key, self.proof / 'review.sig'], input=raw, check=True, timeout=8)

    def issues(self, **scope):
        return gate.blockers({**self.scope, **scope}, self.proof, self.key, NOW)

    def test_draft_never_passes_or_authorizes_money(self):
        self.assertEqual('NO_GO', self.invoke('check', 1)['pilot'])
        unsigned = gate.draft(self.scope, self.proof)
        (self.proof / 'review.json').write_text(json.dumps(unsigned))
        report = self.invoke('check', 1, '--review', str(self.proof))
        self.assertFalse(report['productionAuthorized'])
        self.assertFalse(report['livePayments'])
        self.assertIn('approval_missing', report['blockers'])
        self.assertIn('untrusted_review', report['blockers'])

    def test_cli_valid_bound_review_keeps_production_disabled(self):
        self.sign(self.data)
        args = ('--review', str(self.proof), '--public-key', str(self.key))
        with patch.object(gate, 'datetime', wraps=datetime) as clock:
            clock.now.return_value = NOW
            result = self.invoke('check', 0, *args)
            self.assertEqual(result, dict(pilot='GO', blockers=[], productionAuthorized=False, livePayments=False))
            self.business.write_bytes(b'other')
            self.assertIn('wrong_scope_or_build', self.invoke('check', 1, *args)['blockers'])

    def test_grant_not_created_after_failure_or_overwritten(self):
        out = self.base / 'grant.sql'
        args = ('--review', str(self.proof), '--public-key', str(self.key), '--grant-sql', str(out))
        self.invoke('check', 1, *args)
        self.assertFalse(out.exists())
        self.sign(self.data)
        with patch.object(gate, 'datetime', wraps=datetime) as clock:
            clock.now.return_value = NOW
            self.invoke('check', 0, *args)
            old = out.read_bytes()
            self.assertIn('grant_not_written', self.invoke('check', 1, *args)['blockers'])
            self.assertEqual(out.read_bytes(), old)
            clock.now.return_value = datetime(2026, 12, 31, 12, tzinfo=timezone.utc)
            out.unlink()
            self.invoke('check', 1, *args)
            self.assertFalse(out.exists())

    def test_grant_only_for_bound_scope_and_strictly_newer_review(self):
        out = self.base / 'grant.sql'
        self.sign(self.data)
        self.assertEqual([], gate.blockers(self.scope, self.proof, self.key, NOW, out))
        sql = out.read_text()
        db = sqlite3.connect(':memory:')
        self.addCleanup(db.close)
        migration = Path(__file__).resolve().parents[1] / 'migrations' / 'business24_pilot.sql'
        db.executescript(migration.read_text())
        clock = int(NOW.timestamp())
        db.create_function('unixepoch', 0, lambda: clock)
        self.assertEqual(1, db.execute(sql).rowcount)
        result = db.execute('SELECT * FROM kb_pilot_scope').fetchone()
        self.assertEqual(('UZ', 'org-1', 'hotel-1', 'hotel', 'hybrid'), result[:5])
        self.assertEqual(hashlib.sha256((self.proof / 'review.json').read_bytes()).hexdigest(), result[7])
        self.assertEqual(int(gate.moment(self.data['approvedAt']).timestamp()), result[5])
        self.assertEqual(int(gate.moment(self.data['validUntil']).timestamp()), result[6])
        db.execute('UPDATE kb_pilot_scope SET revoked=1')
        self.assertEqual(0, db.execute(sql).rowcount)
        self.assertEqual(1, db.execute('SELECT revoked FROM kb_pilot_scope').fetchone()[0])
        self.data['approvedAt'] = '2026-12-29T11:00:00Z'
        self.sign(self.data)
        second = self.base / 'new.sql'
        self.assertEqual([], gate.blockers(self.scope, self.proof, self.key, NOW, second))
        self.assertEqual(1, db.execute(second.read_text()).rowcount)
        self.assertEqual(0, db.execute('SELECT revoked FROM kb_pilot_scope').fetchone()[0])
        self.assertEqual(0, db.execute(sql).rowcount)
        db.execute('DELETE FROM kb_pilot_scope')
        clock = result[6]
        self.assertEqual(0, db.execute(sql).rowcount)
        clock = result[5] - 1
        self.assertEqual(0, db.execute(sql).rowcount)

    def test_no_delayed_replacement_with_a_symlink(self):
        self.sign(self.data)
        record = self.proof / 'cash_bank_and_reports.txt'
        moved = record.rename(self.base / 'other.txt')
        record.symlink_to(moved)
        self.assertEqual(self.issues(), ['cash_bank_and_reports'])

    def test_manual_hybrid_and_managed_have_separate_requirements(self):
        for mode in gate.MODES:
            data = self.filled(dict(self.scope, mode=mode))
            self.sign(data)
            self.assertEqual([], self.issues(mode=mode))
            self.assertIn('uz_portal_and_authority', data['checks'])
            self.assertEqual('external_purchase' in data['checks'], mode != 'iumrah')
            self.assertEqual('supplier_settlement' in data['checks'], mode != 'manual')

    def test_unsigned_or_mutated_review_and_untrusted_key(self):
        self.sign(self.data)
        self.assertIn('untrusted_review', gate.blockers(self.scope, self.proof, None, NOW))
        self.assertEqual([], self.issues())
        rogue = self.proof / 'key.pem'
        rogue.write_bytes(self.key.read_bytes())
        self.assertIn('untrusted_review', gate.blockers(self.scope, self.proof, rogue, NOW))
        with (self.proof / 'review.json').open('ab') as f:
            f.write(b' ')
        self.assertIn('untrusted_review', self.issues())

    def test_country_company_supplier_service_mode_and_build_bound(self):
        self.sign(self.data)
        for key, target in dict(country='SA', company='org-2', supplier='hotel-2', service='flight',
                                mode='manual', businessSHA256='0'*64, backendSHA256='0'*64).items():
            with self.subTest(key=key):
                self.assertIn('wrong_scope_or_build', self.issues(**{key:target}))

    def test_no_live_even_with_signed_decision(self):
        self.data['kepler'] = 'production'
        self.sign(self.data)
        self.assertIn('kepler_live_forbidden', self.issues())

    def test_missing_invalid_stale_and_future_checks(self):
        checks = self.data['checks']
        del checks['ios_business_and_client']
        checks['cash_bank_and_reports']['observedAt'] = '2026-10-10T12:00:00Z'
        checks['load_and_isolation']['observedAt'] = '2026-12-29T10:00:01Z'
        checks['team_training']['observedAt'] = None
        self.sign(self.data)
        (self.proof / 'backup_and_restore.txt').unlink()
        (self.proof / 'supplier_confirmation.txt').write_text('changed after signature')
        self.assertEqual(set(self.issues()), {'ios_business_and_client', 'cash_bank_and_reports',
                                             'load_and_isolation', 'team_training', 'backup_and_restore',
                                             'supplier_confirmation'})

    def test_expiry_boundary_and_unbounded_lifetime(self):
        for expiry in ['2026-12-29T12:00:00Z', '2027-02-15T12:00:00Z', 'not-a-date']:
            self.data['validUntil'] = expiry
            self.sign(self.data)
            self.assertIn('review_inactive', self.issues())

    def test_duplicate_keys_and_secret_free_failures(self):
        (self.proof/'review.json').write_text('{"ok":true,"ok":"private details"}')
        self.assertEqual(self.issues(), ['review_invalid'])
        self.backend.unlink()
        self.assertEqual(self.invoke('check', 1)['blockers'], ['invalid_scope_or_artifacts'])


if __name__ == '__main__':
    unittest.main()
