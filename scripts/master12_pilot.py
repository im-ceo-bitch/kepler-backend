#!/usr/bin/env python3
"""Offline acceptance of a single iUmrah Business pilot. Never deploys or moves money."""
import argparse
import base64
from datetime import datetime, timedelta, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

DOMAIN = 'iumrah.business.pilot.v1'
SERVICES = ('flight', 'hotel', 'visa', 'transfer', 'guide', 'meal', 'ziyarat', 'other')
COMMON = (
    'agency_and_contract', 'supplier_confirmation', 'passport_access_and_erasure',
    'ios_business_and_client', 'team_training', 'support_and_monitoring',
    'load_and_isolation', 'backup_and_restore', 'rollback', 'cancel_and_resume',
    'cash_bank_and_reports', 'refunds_and_debt', 'unavailable_services', 'agency_pilot',
)
MODES = {
    'manual': ('external_purchase',),
    'hybrid': ('external_purchase', 'supplier_settlement', 'mixed_allocation'),
    'iumrah': ('supplier_settlement', 'limits_and_availability', 'group_fulfillment'),
}
# An operational review window, not a contract or a statutory retention period.
MAX_AGE = timedelta(days=30)
MAX_VALIDITY = timedelta(days=7)
ID = re.compile(r'[A-Za-z0-9_-]{1,128}')
# Only public verification material enters this process. Supply the public key
# independently of the reviewed package, as in the Master 06 edition verifier.
VERIFY = """
const crypto = require('node:crypto');
const data = JSON.parse(require('node:fs').readFileSync(0,'utf8'));
const key = crypto.createPublicKey(data.public);
if (key.asymmetricKeyType !== 'ed25519' ||
    !crypto.verify(null, Buffer.from(data.message, 'base64'), key, Buffer.from(data.sig,'base64'))) {
  process.exitCode = 1;
}
"""


def require(condition):
    if not condition:
        raise ValueError('invalid evidence')


def unique(pairs):
    data = dict(pairs)
    require(len(pairs) == len(data))
    return data


def read(path, limit):
    require(path.is_file() and not path.is_symlink())
    with path.open('rb') as stream:
        data = stream.read(limit + 1)
    require(0 < len(data) <= limit)
    return data


def digest(path):
    require(path.is_file() and not path.is_symlink() and path.stat().st_size > 0)
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def moment(value):
    require(type(value) is str and re.fullmatch(r'\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z', value))
    return datetime.fromisoformat(value)


def scope_for(args):
    require(re.fullmatch('[A-Z]{2}', args.country))
    require(ID.fullmatch(args.company) and ID.fullmatch(args.supplier))
    require(args.company != args.supplier)
    require(args.mode in MODES and args.service in SERVICES)
    backend, business = digest(args.backend), digest(args.business)
    require(backend != business)
    return dict(country=args.country, company=args.company, supplier=args.supplier,
                service=args.service, mode=args.mode, backendSHA256=backend, businessSHA256=business)


def checklist(scope):
    country = ('uz_portal_and_authority',) if scope['country'] == 'UZ' else ('local_requirements',)
    return COMMON + country + MODES[scope['mode']]


def draft(scope, folder=None):
    checks = {}
    if folder:
        require(folder.is_dir() and not folder.is_symlink())
    for name in checklist(scope):
        fingerprint = ''
        if folder and (folder / (name + '.txt')).exists():
            fingerprint = hashlib.sha256(read(folder / (name + '.txt'), 1024 * 1024)).hexdigest()
        checks[name] = dict(observedAt='', sha256=fingerprint)
    return dict(domain=DOMAIN, scope=scope, kepler='sandbox-v1', decision='pending',
                approvedAt='', validUntil='', checks=checks)


def verify_signature(raw, signature, public):
    if not public:
        return False
    try:
        require(not public.resolve().is_relative_to(signature.parent.resolve()))
        key = read(public, 512).decode('ascii')
        # Never accept a private key, certificate bundle or arbitrary Node key type.
        if not re.fullmatch(r'-----BEGIN PUBLIC KEY-----\s+[A-Za-z0-9+/=\s]+-----END PUBLIC KEY-----\s*', key):
            return False
        sig = read(signature, 64)
        require(len(sig) == 64)
        payload = dict(public=key, message=base64.b64encode(raw).decode(), sig=base64.b64encode(sig).decode())
        result = subprocess.run(['node', '-e', VERIFY], input=json.dumps(payload).encode(),
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=10)
        return result.returncode == 0
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError):
        return False


def write_grant(path, scope, approved, until, raw):
    """Export one time-limited statement. Only the reviewer executes it separately."""
    values = [scope[k] for k in ('country', 'company', 'supplier', 'service', 'mode')]
    require(all(ID.fullmatch(value) for value in values))
    columns = ', '.join("'" + value + "'" for value in values)
    start, end = int(approved.timestamp()), int(until.timestamp())
    evidence = hashlib.sha256(raw).hexdigest()
    sql = f"""INSERT INTO kb_pilot_scope(country,agency,supplier,component,mode,approved_at,enabled_until,evidence,revoked)
SELECT {columns}, {start}, {end}, '{evidence}', 0
WHERE unixepoch() >= {start} AND unixepoch() < {end}
ON CONFLICT(country,agency,supplier,component,mode) DO UPDATE SET
 approved_at=excluded.approved_at, enabled_until=excluded.enabled_until, evidence=excluded.evidence, revoked=0
WHERE excluded.approved_at > kb_pilot_scope.approved_at;
"""
    # O_EXCL prevents reuse of a prior approval path or redirection via a symlink.
    fd = os.open(path, os.O_CREAT | os.O_WRONLY | os.O_EXCL, 0o600)
    with os.fdopen(fd, 'wb') as stream:
        stream.write(sql.encode('ascii'))


def blockers(scope, folder, public, now, grant_sql=None):
    """Return only static issue codes. Never echo the contents or paths of evidence."""
    if not folder.is_dir() or folder.is_symlink():
        return ['review_missing']
    try:
        raw = read(folder / 'review.json', 65536)
        data = json.loads(raw.decode('utf-8'), object_pairs_hook=unique)
        require(isinstance(data, dict) and set(data) == set(draft(scope)) and data['domain'] == DOMAIN)
        require(isinstance(data['checks'], dict))
    except (OSError, ValueError, RecursionError):
        return ['review_invalid']
    issues = []
    if data['scope'] != scope:
        issues.append('wrong_scope_or_build')
    if data['kepler'] != 'sandbox-v1':
        issues.append('kepler_live_forbidden')
    if data['decision'] != 'pilot_accepted':
        issues.append('approval_missing')
    if not verify_signature(raw, folder / 'review.sig', public):
        issues.append('untrusted_review')
    try:
        approved, until = moment(data['approvedAt']), moment(data['validUntil'])
        require(approved <= now < until <= approved + MAX_VALIDITY)
    except ValueError:
        issues.append('review_inactive')
        approved = now
    expected = checklist(scope)
    if set(data['checks']) - set(expected):
        issues.append('unexpected_checks')
    for name in expected:
        try:
            record = data['checks'].get(name)
            require(isinstance(record, dict) and set(record) == {'observedAt', 'sha256'})
            require(now - MAX_AGE <= moment(record['observedAt']) <= approved)
            evidence = read(folder / (name + '.txt'), 1024 * 1024)
            require(evidence.decode('utf-8').strip())
            require(record['sha256'] == hashlib.sha256(evidence).hexdigest())
        except (OSError, ValueError):
            issues.append(name)
    if not issues and grant_sql is not None:
        try:
            write_grant(grant_sql, scope, approved, until, raw)
        except (OSError, ValueError):
            issues.append('grant_not_written')
    return issues


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=['draft', 'check'])
    parser.add_argument('--country', required=True)
    parser.add_argument('--company', required=True)
    parser.add_argument('--supplier', required=True)
    parser.add_argument('--service', required=True, choices=SERVICES)
    parser.add_argument('--mode', required=True, choices=MODES)
    parser.add_argument('--backend', required=True, type=Path)
    parser.add_argument('--business', required=True, type=Path)
    parser.add_argument('--review', type=Path)
    parser.add_argument('--public-key', type=Path)
    parser.add_argument('--grant-sql', type=Path, help='Write a new scoped SQL file only after GO. Never executed.')
    args = parser.parse_args(argv)
    if args.grant_sql and args.command != 'check':
        parser.error('--grant-sql requires check')
    try:
        scope = scope_for(args)
        if args.command == 'draft':
            print(json.dumps(draft(scope, args.review), indent=2))
            return 0
        issues = (blockers(scope, args.review, args.public_key, datetime.now(timezone.utc), args.grant_sql)
                  if args.review else ['review_missing'])
    except (OSError, ValueError):
        issues = ['invalid_scope_or_artifacts']
    # "GO" is limited to acceptance of the observed pilot. No result grants
    # release credentials, public availability, partner access or payment rights.
    print(json.dumps(dict(pilot='NO_GO' if issues else 'GO', blockers=issues,
                          productionAuthorized=False, livePayments=False)))
    return int(bool(issues))


if __name__ == '__main__':
    sys.exit(main())
