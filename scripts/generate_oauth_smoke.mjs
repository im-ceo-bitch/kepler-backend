// Ephemeral test key only. No key or token is committed to the repository.
import { generateKeyPairSync, sign, createHash, randomBytes } from 'node:crypto';
const { privateKey, publicKey } = generateKeyPairSync('rsa', { modulusLength: 2048 });
const jwk = { ...publicKey.export({ format: 'jwk' }), kid: 'fixture-only', alg: 'RS256', use: 'sig' };
const nonce = randomBytes(32).toString('hex');
const now = Math.floor(Date.now() / 1000);
const token = (provider, jti, extra = {}) => {
  const payload = { iss: provider === 'apple' ? 'https://appleid.apple.com' : 'https://accounts.google.com', aud: provider === 'apple' ? 'com.iumrah.app' : 'fixture-client.apps.googleusercontent.com', exp: now + 600, iat: now, sub: `fixture-${provider}-account`, nonce: provider === 'apple' ? createHash('sha256').update(nonce).digest('hex') : nonce, email: 'oauth-fixture@example.invalid', email_verified: true, jti, ...extra };
  const data = `${Buffer.from(JSON.stringify({alg:'RS256',kid:jwk.kid})).toString('base64url')}.${Buffer.from(JSON.stringify(payload)).toString('base64url')}`;
  return `${data}.${sign('RSA-SHA256',Buffer.from(data),privateKey).toString('base64url')}`;
};
const forged = token('apple','forged').split('.');
forged[2] = (forged[2][0] === 'A' ? 'B' : 'A') + forged[2].slice(1);
console.log(JSON.stringify({nonce,jwks:{apple:{keys:[jwk]},google:{keys:[jwk]}},tokens:{apple:token('apple','create'),appleNoEmail:token('apple','linked',{email:undefined,email_verified:false}),googleLink:token('google','link'),googleReauth:token('google','reauth'),googleSignIn:token('google','signin'),wrongAudience:token('google','aud',{aud:'other-client'}),wrongNonce:token('google','nonce',{nonce:'wrong-nonce'}),forged:forged.join('.')}}));
