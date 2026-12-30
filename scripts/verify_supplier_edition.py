"""Verify a Business evidence export locally with Python and Node WebCrypto.

Requires two independently obtained public pins, expected agreement/version,
and the original bytes when a PDF was shared. No data leaves the machine.
"""
import argparse
import base64
import subprocess
import hashlib
import json
from pathlib import Path

# Only public-key verification is needed on the reviewing machine.
WEBCRYPTO = r"""
const subtle = require('node:crypto').webcrypto.subtle;
const { key, signature, data } = JSON.parse(require('node:fs').readFileSync(0, 'utf8'));
(async () => {
    const publicKey = await subtle.importKey('raw', Buffer.from(key, 'base64url'),
        {name:'ECDSA', namedCurve:'P-256'}, false, ['verify']);
    const ok = await subtle.verify({name:'ECDSA', hash:'SHA-256'}, publicKey,
        Buffer.from(signature,'base64url'), Buffer.from(data,'utf8'));
    if (!ok) process.exitCode = 1;
})().catch(() => { process.exitCode = 1; });
"""


def require(condition):
    if not condition:
        raise ValueError("Invalid evidence")


def unique(fields):
    result = dict(fields)
    require(len(result) == len(fields))
    return result


def read(data):
    return json.loads(data, object_pairs_hook=unique,
                      parse_float=lambda _: require(False), parse_constant=lambda _: require(False))


def verify(edition, agreement, version, agency_key, supplier_key, pdf=None):
    require(set(edition) <= {'version','proposer','terms','accepted','challenge','agencySignature',
                             'supplierSignature','pdfSHA256','importID','importRevision','agencySigner','supplierSigner'})
    raw = edition['challenge']
    require(isinstance(raw, str) and 0 < len(raw.encode()) <= 32768)
    message = read(raw)
    require(set(message) == {'domain','agreementID','version','component','title','agency','supplier',
                             'terms','proposer','importID','importRevision','pdfSHA256','acceptID'})
    require(message['domain'] == 'iumrah.business.supplier.v1' and message['agreementID'] == agreement)
    require(type(message['version']) is int and message['version'] == version and edition['accepted'] is True)
    require(agency_key != supplier_key and message['agency']['id'] != message['supplier']['id'])
    require(message['agency']['owner'] != message['supplier']['owner'])
    # Compare the typed convenience fields too (true must never equal 1).
    for key in ('version','proposer','terms','importID','importRevision','pdfSHA256'):
        require(json.dumps(edition.get(key), sort_keys=True) == json.dumps(message[key], sort_keys=True))
    for role, key in [('agency', agency_key), ('supplier', supplier_key)]:
        require(message[role] == edition[role + 'Signer'] and message[role]['key'] == key)
        sig = edition[role + 'Signature']
        require(isinstance(sig,str) and len(sig) == 86 and len(key) == 87)
        for encoded, size in [(sig,64), (key,65)]:
            binary = base64.urlsafe_b64decode(encoded + '==')
            require(len(binary) == size and base64.urlsafe_b64encode(binary).rstrip(b'=').decode() == encoded)
        payload = json.dumps(dict(key=key, signature=sig, data=raw)).encode()
        require(subprocess.run(['node', '-e', WEBCRYPTO], input=payload, timeout=15).returncode == 0)
    if message['importID'] is not None:
        require(message['importRevision'] is not None and pdf is not None)
        require(hashlib.sha256(pdf).hexdigest() == message['pdfSHA256'])
    else:
        require(pdf is None and message['pdfSHA256'] is None and message['importRevision'] is None)
    return hashlib.sha256(raw.encode()).hexdigest()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('file', type=Path)
    parser.add_argument('--agreement', required=True)
    parser.add_argument('--version', type=int, required=True)
    parser.add_argument('--agency-key', required=True)
    parser.add_argument('--supplier-key', required=True)
    parser.add_argument('--pdf', type=Path)
    args = parser.parse_args()
    try:
        require(args.file.stat().st_size <= 256 * 1024)
        require(not args.pdf or args.pdf.stat().st_size <= 2 * 1024 * 1024)
        digest = verify(read(args.file.read_bytes()), args.agreement, args.version, args.agency_key,
                        args.supplier_key, args.pdf.read_bytes() if args.pdf else None)
    except (ValueError, KeyError, OSError, TypeError, RecursionError, subprocess.TimeoutExpired):
        parser.exit(1, 'Evidence could not be verified. Check both public keys, edition and original.\n')
    print('Both signatures verified. SHA-256', digest)
