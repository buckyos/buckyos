// The two AICC servers of the open-source SN in the ssotest VM group: bob and charlie serve alice,
// and the SN says which one she uses (`provider.profile` of https://sn.devtests.org/kapi/aicc,
// assigned in /opt/web3-gateway/sn_aicc.json). See src/dev_configs/readme.md, "AICC servers of the SN".
//
//   node test/aicc_test/sn_aicc_env.mjs prepare              accounts, policies, balances and a model
//                                                            Provider on bob and charlie
//   node test/aicc_test/sn_aicc_env.mjs switch charlie       move alice's balance there, then reassign her
//   node test/aicc_test/sn_aicc_env.mjs state switching      any state of provider.profile; `ready` undoes it
//   node test/aicc_test/sn_aicc_env.mjs verify               the SN's answers to real device tokens
//
// Environment as in test/nfs_server_test/attachment_dv_common.mjs (BUCKYOS_TEST_DNS=<sn ip>; `verify`
// also needs BUCKYOS_TEST_DEVICE_DIR with alice and bob), and:
//   SN_AICC_VENDOR_URL       prepare: the vendor's base URL as the two OODs reach it, for example
//                            http://<host ip>:18080/v1 of the fake vendor
//   SN_AICC_VENDOR_PROFILE   prepare: its Provider profile, default `openai`
//   SN_AICC_VENDOR_KEY_FILE  prepare: a file with a real API key; not needed for the fake vendor
//   SN_AICC_GROUP            the buckyos-devtest group, default `ssotest`
import { execFileSync } from 'node:child_process';
import { generateKeyPairSync, randomUUID, sign } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { check, device, finish, log, login, rpc, rpcRaw, sleep, zones } from '../nfs_server_test/attachment_dv_common.mjs';

const SERVERS = ['bob', 'charlie'];
const USER = 'alice';
const DID = zones[USER].did;
// The same name on both servers: it is part of the exact model names alice sees.
const PROVIDER = 'sn-models';
const BALANCE = '100';
const PROFILE_STATES = ['ready', 'pending', 'switching', 'blocked', 'ineligible'];
zones.sn = { host: 'sn.devtests.org' };

const tokens = {};
async function aiccRaw(server, method, params) {
  tokens[server] ??= await login(server);
  return rpcRaw(server, 'aicc', method, params, tokens[server]);
}
async function aicc(server, method, params) {
  const answer = await aiccRaw(server, method, params);
  if (answer.error) throw new Error(`${server} ${method}: ${JSON.stringify(answer.error)}`);
  return answer.result;
}
async function until(what, probe) {
  for (let i = 0; i < 40; i++) {
    const found = await probe();
    if (found) return found;
    await sleep(3000);
  }
  throw new Error(`timeout: ${what}`);
}

// ── the assignment file on the SN ──

/** Applies `patch` to alice's entry (null removes a field) and returns the file; the SN is not restarted. */
function assignment(patch = {}) {
  const script = `
import json, os
path = '/opt/web3-gateway/sn_aicc.json'
config = json.load(open(path))
patch = json.loads(${JSON.stringify(JSON.stringify(patch))})
if patch:
    entry = config.setdefault('users', {}).setdefault('${USER}', {})
    entry.update(patch)
    config['users']['${USER}'] = {key: value for key, value in entry.items() if value is not None}
    with open(path + '.tmp', 'w') as file:
        json.dump(config, file, indent=2)
    owner = os.stat(path)
    os.chown(path + '.tmp', owner.st_uid, owner.st_gid)
    os.replace(path + '.tmp', path)
print('SN_AICC=' + json.dumps(config))
`;
  const command = `echo ${Buffer.from(script).toString('base64')} | base64 -d | sudo python3 -`;
  const output = execFileSync('uv', ['run', 'buckyos-devtest', process.env.SN_AICC_GROUP?.trim() || 'ssotest', 'run', 'sn', command], {
    cwd: fileURLToPath(new URL('../../src', import.meta.url)), encoding: 'utf8',
  });
  const line = output.match(/SN_AICC=(\{.*\})/);
  if (!line) throw new Error(`cannot edit sn_aicc.json on the SN:\n${output}`);
  return JSON.parse(line[1]);
}
const assignedServer = config => config.users?.[USER]?.server ?? config.default;

// ── prepare ──

async function prepare(server, vendor) {
  await until(`${server}: AICC is ready`, async () => !(await aiccRaw(server, 'provider.list', { view: 'manage' })).error);

  // alice's Owner DID signs in from her own Zone, so the account has no password.
  const known = () => aiccRaw(server, 'credit.export', { did: DID, limit: 1 });
  if ((await known()).error) {
    await rpc(server, 'control-panel', 'user.create', { user_id: USER, user_type: 'user', groups: [], bound_did: DID }, tokens[server]);
  }
  const account = (await until(`${server}: AICC knows ${DID}`, async () => (await known()).result)).user_id;

  if ((await aicc(server, 'provider.list', { view: 'manage' })).providers.some(p => p.provider_instance_name === PROVIDER)) {
    await aicc(server, 'provider.delete', { provider_instance_name: PROVIDER });
  }
  await aicc(server, 'provider.add', {
    provider_instance_name: PROVIDER, provider_type: 'cloud_api', provider_profile_id: vendor.profile,
    base_url: vendor.url, credentials: { api_token: { inline_secret: vendor.key } },
  });
  const models = await until(`${server}: models of ${PROVIDER}`, async () => {
    const found = (await aicc(server, 'models.list', { view: 'manage' })).models.filter(model =>
      model.provider_instance_name === PROVIDER && model.api_types.some(type => type === 'llm' || type.startsWith('embedding.')));
    return found.length && found;
  });

  // A model without a price is not usable by anybody.
  await aicc(server, 'price.update', {
    expected_revision: (await aicc(server, 'price.get', {})).revision,
    upserts: models.map(model => ({
      entry_key: `exact:${model.exact_model}`,
      pricing: { currency: 'CREDIT', input_token: 20, output_token: 80 },
    })),
  });

  const subject = `user:${account}`;
  const policy = (await aicc(server, 'policy.list', { scope: 'manage' })).policies
    .find(view => view.policy.subject === subject && view.policy.source === 'admin')?.policy;
  await aicc(server, 'policy.upsert', {
    draft: {
      source: 'admin', subject,
      body: { ...policy?.body, providers: { [PROVIDER]: { visible: 'all_models' } }, price_coefficient: 1, provider_access: true },
    },
    ...(policy ? { expected_version: policy.version } : {}),
  });

  let { balance } = await aicc(server, 'credit.account.get', { user_id: account });
  if (Number(balance) <= 0) {
    balance = (await aicc(server, 'credit.recharge', { user_id: account, recharge_id: `sn-aicc-env-${randomUUID()}`, amount: BALANCE })).account.balance;
  }
  log('prepared', { server, account, provider: PROVIDER, models: models.length, balance });
}

// ── switch: what the SN does when a user changes servers (design/aicc/aicc_user_policy.md §5.1) ──

async function switchTo(target) {
  const source = assignedServer(assignment());
  if (source === target) return log('already assigned', { user: USER, server: target });
  const transfer_id = `sn-aicc-switch-${randomUUID()}`;
  let cursor, imported, transfer;
  do {
    const page = await aicc(source, 'credit.export', { did: DID, transfer_id, ...(cursor ? { cursor } : {}) });
    imported = await aicc(target, 'credit.import', page);
    transfer = page.transfer;
    cursor = page.next_cursor;
  } while (cursor);
  assignment({ server: target, state: null });
  log('switched', { user: USER, from: source, to: target, moved: transfer?.amount ?? '0', balance: imported.account.balance });
}

// ── verify ──

const encode = value => Buffer.from(JSON.stringify(value)).toString('base64url');
/** What generate_sn_device_token (cyfs-gateway-api) signs for node_daemon. */
function deviceToken({ did, key }) {
  const head = encode({ alg: 'EdDSA' });
  const body = encode({
    aud: 'sn-device', iss: did, sub: `did:dev:${key.export({ format: 'jwk' }).x}`, exp: Math.floor(Date.now() / 1000) + 600,
  });
  return `${head}.${body}.${sign(null, Buffer.from(`${head}.${body}`), key).toString('base64url')}`;
}
async function verify() {
  const [alice, bob] = [USER, 'bob'].map(user => device(user) ?? (() => { throw new Error(`BUCKYOS_TEST_DEVICE_DIR has no ${user}`); })());
  const profile = (did, token) => rpcRaw('sn', 'aicc', 'provider.profile', { did }, token);
  const refused = answer => answer.error && !answer.result;

  const config = assignment({ state: null });
  const ready = await profile(DID, deviceToken(alice));
  check(ready.result?.state === 'ready' && ready.result.base_url === config.servers[assignedServer(config)],
    `the SN sends ${USER} to ${assignedServer(config)}`, ready);
  const own = await profile(zones.bob.did, deviceToken(bob));
  check(own.result?.state === 'ineligible' && !own.result.base_url, 'an AICC server is not assigned to itself', own);

  for (const [label, answer] of [
    [`bob's device asking about ${USER}`, await profile(DID, deviceToken(bob))],
    ['a query without a token', await profile(DID)],
    ["alice's device name with another key", await profile(DID, deviceToken({ did: alice.did, key: generateKeyPairSync('ed25519').privateKey }))],
  ]) {
    log('refused', { label, error: answer.error });
    check(refused(answer), `${label} is refused`, answer);
  }
  const other = await rpcRaw('sn', 'aicc', 'models.list', {}, deviceToken(alice));
  check(/unknown method/i.test(JSON.stringify(other.error ?? '')), 'other AICC methods are unknown to the SN', other);

  assignment({ state: 'switching' });
  const switching = await profile(DID, deviceToken(alice));
  check(switching.result?.state === 'switching' && switching.result.message && !switching.result.base_url,
    'an edited state shows at the next query, with a message and no address', switching);
  assignment({ state: null });
  const back = await profile(DID, deviceToken(alice));
  check(back.result?.base_url === ready.result.base_url, 'and so does undoing it', back);
  finish('SN provider.profile');
}

const [command, argument] = process.argv.slice(2);
if (command === 'prepare') {
  const keyFile = process.env.SN_AICC_VENDOR_KEY_FILE?.trim();
  const vendor = {
    url: process.env.SN_AICC_VENDOR_URL?.trim(),
    profile: process.env.SN_AICC_VENDOR_PROFILE?.trim() || 'openai',
    key: keyFile ? readFileSync(keyFile, 'utf8').trim() : 'fake-vendor-key',
  };
  if (!vendor.url) throw new Error('SN_AICC_VENDOR_URL is required');
  for (const server of SERVERS) await prepare(server, vendor);
} else if (command === 'switch' && SERVERS.includes(argument)) {
  await switchTo(argument);
} else if (command === 'state' && PROFILE_STATES.includes(argument)) {
  const config = assignment({ state: argument === 'ready' ? null : argument });
  log('state', { user: USER, server: assignedServer(config), state: argument });
} else if (command === 'verify') {
  await verify();
} else {
  console.error(`usage: sn_aicc_env.mjs prepare | switch <${SERVERS.join('|')}> | state <${PROFILE_STATES.join('|')}> | verify`);
  process.exit(2);
}
