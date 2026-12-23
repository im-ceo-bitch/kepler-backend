// Independent WebCrypto/Node oracle: the exact legacy password/OTP byte and
// base64url parameters used by native_business_release.rs. Not a Rust runtime test.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {webcrypto,pbkdf2Sync} from 'node:crypto';
import {readFileSync} from 'node:fs';
const v=JSON.parse(readFileSync(new URL('../tests/fixtures/identity-vectors.json',import.meta.url)));
async function derive(value,salt,iterations){
    const input=new TextEncoder().encode(value);
    const key=await webcrypto.subtle.importKey('raw',input,'PBKDF2',false,['deriveBits']);
    const bits=await webcrypto.subtle.deriveBits({name:'PBKDF2',hash:'SHA-256',salt:new TextEncoder().encode(salt),iterations},key,256);
    return Buffer.from(bits).toString('base64url');
}
test('existing Rust/legacy UTF-8 password vector matches WebCrypto',async()=>assert.equal(await derive(v.password,v.salt,v.iterations),v.passwordDigest));
test('OTP leading zero is retained, original digest format',async()=>assert.equal(await derive('012345','fixture-native-email-salt',100000),pbkdf2Sync('012345','fixture-native-email-salt',100000,32,'sha256').toString('base64url')));
