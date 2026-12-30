"""Temporary test identities for the local Worker fixture. No network or files."""
import json
import subprocess

# The repository's CI already runs Node 22. Use its WebCrypto interface so no
# local CA, private developer certificate or Python extension is required.
_SCRIPT = r"""
const { subtle } = require('node:crypto').webcrypto;
const input = JSON.parse(require('node:fs').readFileSync(0, 'utf8'));
const alg = { name: 'ECDSA', namedCurve: 'P-256' };
const es256 = { name: 'ECDSA', hash: 'SHA-256' };
const encode = bytes => Buffer.from(bytes).toString('base64url');
const decode = text => Buffer.from(text, 'base64url');
async function main() {
  if (input.op === 'create') {
    const pair = await subtle.generateKey(alg, true, ['sign', 'verify']);
    return [encode(await subtle.exportKey('raw', pair.publicKey)),
            encode(await subtle.exportKey('pkcs8', pair.privateKey))];
  }
  const body = Buffer.from(input.challenge, 'utf8');
  if (input.op === 'sign') {
    const privateKey = await subtle.importKey('pkcs8', decode(input.key), alg, false, ['sign']);
    return encode(await subtle.sign(es256, privateKey, body));
  }
  if (input.op === 'verify') {
    const key = await subtle.importKey('raw', decode(input.key), alg, false, ['verify']);
    return subtle.verify(es256, key, decode(input.signature), body);
  }
  throw new Error('Unknown test operation');
}
main().then(result=>process.stdout.write(JSON.stringify(result))).catch(()=>process.exit(1));
"""


def _invoke(op, **args):
    data = json.dumps(dict(op=op, **args)).encode()
    return json.loads(subprocess.check_output(["node", "-e", _SCRIPT], input=data, timeout=15))


class Key:
    def __init__(self):
        self.public, self.__secret = _invoke("create")

    def sign(self, challenge):
        return _invoke("sign", key=self.__secret, challenge=challenge)

    def verify(self, challenge, signature):
        return _invoke("verify", key=self.public, challenge=challenge, signature=signature)
