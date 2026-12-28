// The owner-key password reset (notepads/forgot-password-owner-key-reset-todo.md §6) at the protocol
// level, on the ssotest VM group (src/dev_configs/ssotest.json):
// - alice runs verify_hub and control_panel of this tree: `sudo_by_jwt` with the owner key sets the
//   owner's password without the old one; the refusals; `login_by_jwt` refuses a sudo statement; an
//   other admin cannot change the owner's password but can reset a member's;
// - bob runs an older verify_hub: `sudo_by_jwt` is an unknown method there (the wallet says “upgrade”);
// - the SN runs cyfs-sn of ../cyfs-gateway: `auth.owner_login` with the owner key, once, sets the SN
//   password to the signed digest. The seed users keep their OwnerDocument in BNS as a JWT, which the
//   SN's BNS proxy does not read, so this part registers a new account `ownerdv<random>` as the App
//   does (JSON OwnerDocument, the first free activation code dev-code-1…16).
//   BUCKYOS_TEST_DNS=<sn ip> node test/owner_reset_dv/owner_reset_dv.mjs
// Zone owner keys from ~/buckycli/<name>.bns.did/user_private_key.pem. alice's password ends where it
// started (BUCKYOS_TEST_PASSWORD or bucky2025). Leaves on alice the admin `ownerdvadmin` and the user
// `ownerdvmember`, on the SN the new account.
import { request } from 'node:https';
import { readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { createHash, createPrivateKey, generateKeyPairSync, randomBytes, sign } from 'node:crypto';
import { lookup, rpcRaw, zones } from '../nfs_server_test/attachment_dv_common.mjs';

const ZONE_PASSWORD = process.env.BUCKYOS_TEST_PASSWORD?.trim() || 'bucky2025';
const SN_HOST = process.env.BUCKYOS_TEST_SN?.trim() || 'sn.devtests.org';
const ca = readFileSync(process.env.BUCKYOS_TEST_CA?.trim() || `${homedir()}/buckycli/ca/buckyos_test_ca_ca_cert.pem`);
const key = name => createPrivateKey(readFileSync(`${homedir()}/buckycli/${name}.bns.did/user_private_key.pem`));
const aliceKey = key('alice');
const bobKey = key('bob');

const b64url = data => Buffer.from(data).toString('base64url');
const jwt = (privateKey, claims) => {
  const head = b64url(JSON.stringify({ alg: 'EdDSA', typ: 'JWT' }));
  const body = b64url(JSON.stringify(claims));
  return `${head}.${body}.${b64url(sign(null, Buffer.from(`${head}.${body}`), privateKey))}`;
};
const sha = value => createHash('sha256').update(value).digest('base64');
const digest = (user, password) => sha(`${password}${user}.buckyos`);
const now = () => Math.floor(Date.now() / 1000);
const jti = () => randomBytes(16).toString('hex');
const claimsOf = token => JSON.parse(Buffer.from(token.split('.')[1], 'base64url'));
const why = answer => answer?.data?.detail ?? answer?.error ?? JSON.stringify(answer);

let passed = 0;
let failed = 0;
async function check(label, work) {
  try {
    const note = await work();
    passed++;
    console.log(`PASS ${label}${note ? ` — ${note}` : ''}`);
  } catch (error) {
    failed++;
    console.log(`FAIL ${label}: ${error.message}`);
  }
}
const expect = (condition, detail) => { if (!condition) throw new Error(typeof detail === 'string' ? detail : JSON.stringify(detail)); };

const target = { kind: 'system', service_id: 'control-panel' };
async function login(zone, username, password) {
  const nonce = Date.now();
  return rpcRaw(zone, 'control-panel', 'auth.login', {
    username, password: sha(digest(username, password) + nonce), login_nonce: nonce, target,
  });
}
async function sudoByPassword(zone, username, password) {
  const nonce = Date.now();
  return rpcRaw(zone, 'verify-hub', 'sudo_by_password', {
    username, password: sha(digest(username, password) + nonce), login_nonce: nonce, target,
  });
}
const presentation = await rpcRaw('alice', 'control-panel', 'zone.presentation.get', {});
const aliceZone = presentation.result?.zone_did ?? zones.alice.zoneDid;
function statement(overrides = {}, privateKey = aliceKey) {
  const iat = now();
  return jwt(privateKey, { iss: 'root', sub: 'alice', appid: 'control-panel', purpose: 'sudo', zone: aliceZone, iat, exp: iat + 300, jti: jti(), ...overrides });
}
const sudoByJwt = (zone, token) => rpcRaw(zone, 'verify-hub', 'sudo_by_jwt', { jwt: token, target });
const changePassword = (zone, token, params) => rpcRaw(zone, 'control-panel', 'user.change_password', params, token);

const NEW = `dv-${randomBytes(4).toString('hex')}`;
console.log(`alice Zone ${aliceZone}; the new password is ${NEW}`);

await check('alice signs in with the old password', async () => {
  const answer = await login('alice', 'alice', ZONE_PASSWORD);
  expect(answer.result?.session_token, answer);
});

let used;
await check('the owner key alone sets alice’s password', async () => {
  used = statement();
  const sudo = await sudoByJwt('alice', used);
  expect(sudo.result?.session_token, sudo);
  const claims = claimsOf(sudo.result.session_token);
  expect(claims.sudo === true && claims.sub === 'alice' && claims.appid === 'control-panel', claims);
  const changed = await changePassword('alice', sudo.result.session_token, { new_password_hash: digest('alice', NEW) });
  expect(!changed.error, changed);
  expect((await login('alice', 'alice', NEW)).result?.session_token, 'the new password does not sign in');
  const old = await login('alice', 'alice', ZONE_PASSWORD);
  expect(old.error, 'the old password still signs in');
  return `sudo token for ${claims.exp - Math.floor(Date.now() / 1000)}s, auth ${claims.auth_method ?? '-'}`;
});

const refusals = [
  ['a used statement', () => used, 'owner_sudo_used'],
  ['an expired statement', () => { const iat = now() - 900; return statement({ iat, exp: iat + 300 }); }, 'owner_sudo_expired'],
  ['a statement for another Zone', () => statement({ zone: 'did:web:elsewhere.example' }), 'owner_sudo_other_zone'],
  ['a statement for longer than five minutes', () => { const iat = now(); return statement({ iat, exp: iat + 900 }); }, 'owner_sudo_invalid'],
  ['a statement without purpose sudo', () => statement({ purpose: 'login' }), 'owner_sudo_invalid'],
  ['a statement for another app', () => statement({ appid: 'files' }), 'owner_sudo_invalid'],
  ['a statement without jti', () => statement({ jti: undefined }), 'owner_sudo_invalid'],
  ['a statement for an account that is not the owner', () => statement({ sub: 'bobfed' }), 'owner_sudo_not_owner'],
  ['a statement signed by another identity (bob)', () => statement({}, bobKey), 'owner_sudo_signature_invalid'],
];
for (const [label, make, detail] of refusals) {
  await check(`refused: ${label}`, async () => {
    const answer = await sudoByJwt('alice', make());
    expect(answer.error && !answer.result, answer);
    expect(why(answer) === detail, `expected ${detail}, got ${why(answer)}`);
    return detail;
  });
}
await check('login_by_jwt does not take a sudo statement', async () => {
  const answer = await rpcRaw('alice', 'verify-hub', 'login_by_jwt', { type: 'jwt', jwt: statement(), target });
  expect(answer.error && !answer.result, answer);
  expect(JSON.stringify(answer).includes('login_assertion_is_sudo_statement'), answer);
  return why(answer);
});
await check('user.list names the Zone owner', async () => {
  const token = (await login('alice', 'alice', NEW)).result.session_token;
  const list = await rpcRaw('alice', 'control-panel', 'user.list', {}, token);
  expect(list.result?.zone_owner === 'alice', list.result ? { zone_owner: list.result.zone_owner } : list);
});

// Another admin: not the owner's password (Q10), a member's yes (Q7).
await check('another admin cannot change the owner’s password, and resets a member’s', async () => {
  const ownerSudo = (await sudoByJwt('alice', statement())).result.session_token;
  for (const user_id of ['ownerdvadmin', 'ownerdvmember']) {
    const created = await rpcRaw('alice', 'control-panel', 'user.create', { user_id, user_type: 'user', groups: [], password_hash: digest(user_id, ZONE_PASSWORD) }, ownerSudo);
    expect(!created.error || /exist|conflict/i.test(JSON.stringify(created)), created);
  }
  const promoted = await rpcRaw('alice', 'control-panel', 'user.change_type', { user_id: 'ownerdvadmin', user_type: 'admin' }, ownerSudo);
  expect(!promoted.error, promoted);
  const adminSudo = await sudoByPassword('alice', 'ownerdvadmin', ZONE_PASSWORD);
  expect(adminSudo.result?.session_token, adminSudo);
  const owner = await changePassword('alice', adminSudo.result.session_token, { user_id: 'alice', new_password_hash: digest('alice', 'taken-over') });
  expect(owner.error && /only the Zone owner/.test(JSON.stringify(owner)), owner);
  expect((await login('alice', 'alice', NEW)).result?.session_token, 'the owner password changed');
  const memberPassword = `m-${randomBytes(3).toString('hex')}`;
  const member = await changePassword('alice', adminSudo.result.session_token, { user_id: 'ownerdvmember', new_password_hash: digest('ownerdvmember', memberPassword) });
  expect(!member.error, member);
  expect((await login('alice', 'ownerdvmember', memberPassword)).result?.session_token, 'the member’s new password does not sign in');
  const back = await changePassword('alice', adminSudo.result.session_token, { user_id: 'ownerdvmember', new_password_hash: digest('ownerdvmember', ZONE_PASSWORD) });
  expect(!back.error, back);
});
await check('a statement for the owner from bob’s Zone is refused at alice', async () => {
  const answer = await sudoByJwt('alice', statement({ zone: zones.bob.zoneDid }));
  expect(why(answer) === 'owner_sudo_other_zone', why(answer));
});
await check('bob (an older verify-hub) answers sudo_by_jwt as an unknown method', async () => {
  const answer = await sudoByJwt('bob', statement({ sub: 'bob', zone: zones.bob.zoneDid }, bobKey));
  expect(answer.error && /unknown ?method/i.test(JSON.stringify(answer.error)), answer);
  return JSON.stringify(answer.error).slice(0, 120);
});

// SN: auth.owner_login, on an account registered as the App registers one.
let snSeq = Date.now();
function sn(method, params) {
  snSeq = Math.max(Date.now(), snSeq + 1);
  const body = Buffer.from(JSON.stringify({ method, params, sys: [snSeq] }));
  return new Promise((resolve, reject) => {
    const req = request(`https://${SN_HOST}/kapi/sn/auth`, { method: 'POST', ca, lookup, timeout: 60000, headers: { 'Content-Type': 'application/json', 'Content-Length': body.length } }, res => {
      const chunks = [];
      res.on('data', chunk => chunks.push(chunk));
      res.on('end', () => {
        const text = Buffer.concat(chunks).toString('utf8');
        try { resolve(res.statusCode === 200 ? JSON.parse(text) : { error: `HTTP ${res.statusCode} ${text.slice(0, 200)}` }); } catch { resolve({ error: text.slice(0, 200) }); }
      });
    });
    req.on('timeout', () => req.destroy(new Error(`${method}: timeout`)));
    req.on('error', reject);
    req.end(body);
  });
}
const SN_NAME = `ownerdv${randomBytes(3).toString('hex')}`;
const SN_DID = `did:bns:${SN_NAME}`;
const { privateKey: snKey, publicKey: snPublic } = generateKeyPairSync('ed25519');
const SN_FIRST = digest(SN_NAME, `first-${randomBytes(3).toString('hex')}`);
const SN_SECOND = digest(SN_NAME, NEW);
function snStatement({ pwdHash, privateKey = snKey, ...overrides } = {}) {
  const iat = now();
  const claims = { sub: SN_DID, aud: 'sn', operation: 'auth.owner_login', name: SN_NAME, jti: jti(), iat, exp: iat + 300, ...overrides };
  if (pwdHash !== undefined) claims.pwd_hash_sha256 = createHash('sha256').update(pwdHash).digest('hex');
  return jwt(privateKey, claims);
}
const snLogin = pwdHash => sn('auth.login', { name: SN_NAME, pwd_hash: pwdHash });
const snToken = answer => answer.result?.access_token ?? answer.result?.session_token ?? answer.result?.token;
const ownerLogin = params => sn('auth.owner_login', { name: SN_NAME, ...params });

let registered = false;
await check(`SN: register ${SN_NAME} with a JSON OwnerDocument`, async () => {
  let code;
  for (let n = 1; n <= 16 && !code; n++) {
    const answer = await sn('auth.check_active_code', { active_code: `dev-code-${n}` });
    if (answer.result?.valid === true || answer.result === true) code = `dev-code-${n}`;
  }
  expect(code, 'no free activation code dev-code-1…16');
  const iat = now();
  const owner = {
    '@context': 'https://www.w3.org/ns/did/v1', id: SN_DID,
    verificationMethod: [{ type: 'Ed25519VerificationKey2020', id: '#main_key', controller: SN_DID, publicKeyJwk: snPublic.export({ format: 'jwk' }) }],
    authentication: ['#main_key'], assertion_method: ['#main_key'], exp: iat + 86400 * 3650, iat,
    name: SN_NAME, display_name: 'Owner DV', avatar: 'dicebear:ownerdv',
  };
  const assetOwner = `0x${randomBytes(20).toString('hex')}`;
  owner.wallets = { main: { type: 'eth', address: assetOwner } };
  const answer = await sn('auth.register', { name: SN_NAME, email: `${SN_NAME}@example.com`, pwd_hash: SN_FIRST, active_code: code, request_id: randomBytes(16).toString('hex'), asset_owner: assetOwner, owner_config: owner });
  expect(snToken(answer), answer);
  registered = true;
  return code;
});
if (registered) {
  await check('SN: the registered password signs in', async () => {
    expect(snToken(await snLogin(SN_FIRST)), 'auth.login with the registered password failed');
  });
  let snUsed;
  await check('SN: the owner key signs in and sets the signed password', async () => {
    snUsed = snStatement({ pwdHash: SN_SECOND });
    let answer;
    for (let attempt = 0; attempt < 10; attempt++) {
      answer = await ownerLogin({ owner_authorization: snUsed, pwd_hash: SN_SECOND });
      if (snToken(answer) || !/does not exist|not found/i.test(JSON.stringify(answer))) break;
      await new Promise(resolve => setTimeout(resolve, 3000));
      snUsed = snStatement({ pwdHash: SN_SECOND });
    }
    expect(snToken(answer), answer);
    expect(snToken(await snLogin(SN_SECOND)), 'the new SN password does not sign in');
    expect(!snToken(await snLogin(SN_FIRST)), 'the old SN password still signs in');
    return Object.keys(answer.result).join(',');
  });
  await check('SN: the owner key signs in without touching the password', async () => {
    const answer = await ownerLogin({ owner_authorization: snStatement() });
    expect(snToken(answer), answer);
    expect(snToken(await snLogin(SN_SECOND)), 'the SN password changed');
  });
  const otherKey = generateKeyPairSync('ed25519').privateKey;
  const snRefusals = [
    ['a used statement', () => ({ owner_authorization: snUsed, pwd_hash: SN_SECOND }), /1031|already been used/],
    ['another key', () => ({ owner_authorization: snStatement({ privateKey: otherKey }) }), /1031|owner_authorization/],
    ['alice’s key for this account', () => ({ owner_authorization: snStatement({ privateKey: aliceKey }) }), /1031|owner_authorization/],
    ['a pwd_hash that is not the signed one', () => ({ owner_authorization: snStatement({ pwdHash: digest(SN_NAME, 'x') }), pwd_hash: digest(SN_NAME, 'y') }), /1031|does not match/],
    ['a pwd_hash the statement does not cover', () => ({ owner_authorization: snStatement(), pwd_hash: SN_FIRST }), /not covered/],
    ['a signed pwd_hash without the pwd_hash', () => ({ owner_authorization: snStatement({ pwdHash: SN_FIRST }) }), /required/],
    ['an expired statement', () => { const iat = now() - 900; return { owner_authorization: snStatement({ iat, exp: iat + 300 }) }; }, /1031|expire|owner_authorization/],
    ['a statement for longer than five minutes', () => { const iat = now(); return { owner_authorization: snStatement({ iat, exp: iat + 900 }) }; }, /1031|owner_authorization/],
    ['a statement for another operation', () => ({ owner_authorization: snStatement({ operation: 'auth.login' }) }), /1031|owner_authorization/],
    ['a statement for another audience', () => ({ owner_authorization: snStatement({ aud: 'zone' }) }), /1031|owner_authorization/],
    ['a statement for another name', () => ({ owner_authorization: snStatement({ name: 'alice' }) }), /1031|owner_authorization/],
  ];
  for (const [label, make, pattern] of snRefusals) {
    await check(`SN refused: ${label}`, async () => {
      const answer = await ownerLogin(make());
      expect(!snToken(answer), answer);
      const text = JSON.stringify(answer.error ?? answer);
      expect(pattern.test(text) && !/bns_write_failed/.test(text), text);
      expect(snToken(await snLogin(SN_SECOND)), 'the SN password changed');
      return text.slice(0, 100);
    });
  }
}
await check('SN: alice (a seed user, OwnerDocument kept as a JWT) is not accepted', async () => {
  const iat = now();
  const answer = await sn('auth.owner_login', { name: 'alice', owner_authorization: jwt(aliceKey, { sub: 'did:bns:alice', aud: 'sn', operation: 'auth.owner_login', name: 'alice', jti: jti(), iat, exp: iat + 300 }) });
  expect(!snToken(answer), answer);
  return JSON.stringify(answer.error ?? answer).slice(0, 110);
});
await check('alice’s Zone password set back', async () => {
  const sudo = await sudoByJwt('alice', statement());
  expect(sudo.result?.session_token, sudo);
  const changed = await changePassword('alice', sudo.result.session_token, { new_password_hash: digest('alice', ZONE_PASSWORD) });
  expect(!changed.error, changed);
  expect((await login('alice', 'alice', ZONE_PASSWORD)).result?.session_token, 'the old password does not sign in');
});

console.log(`${passed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
