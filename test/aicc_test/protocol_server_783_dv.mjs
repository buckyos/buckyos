// #783 DV, setup: real Providers on alice for the OpenAI media endpoints and the Anthropic
// endpoints of the AICC protocol server (src/frame/aicc/protocol_clients.md "协议服务端"), then a
// sub-account key of alice for the official SDKs (protocol_server_783_sdk_dv.py).
//
// Run against the ssotest VM group with this tree's aicc on alice:
//   BUCKYOS_TEST_DNS=<sn ip> AICC_DV_GEMINI_KEY_FILE=<file> AICC_DV_OPENAI_KEY_FILE=<file> \
//     AICC_DV_OPENAI_BASE_URL=<OpenAI-compatible base URL> AICC_DV_OUT=<out.json> \
//     node test/aicc_test/protocol_server_783_dv.mjs
// Gemini serves images, speech, transcription, video and the LLM; the OpenAI-compatible Provider
// serves `gpt-image-*`, the only models AICC knows for inpainting (`images/edits` with a mask).
// `--cleanup` deletes the two Providers (they carry real keys) and revokes the keys this script
// issued. The models are free for alice (her policy's price coefficient is 0): the DV is about the
// protocol, not Credit.
import { readFileSync, writeFileSync } from 'node:fs';
import { check, finish, log, login, rpc, rpcRaw, sleep, zones } from '../nfs_server_test/attachment_dv_common.mjs';

const GEMINI = 'gemini-dv';
const OPENAI = 'codex-dv';
const KEY_NAME = '#783 SDK DV';
const out = process.env.AICC_DV_OUT?.trim() || './protocol_server_783_dv.out.json';
const token = await login('alice');
const aicc = (method, params) => rpc('alice', 'aicc', method, params, token);
const aiccRaw = (method, params) => rpcRaw('alice', 'aicc', method, params, token);

for (let i = 0; ; i++) {
  if (!(await aiccRaw('provider.list', { view: 'manage' })).error) break;
  if (i > 40) throw new Error('AICC of alice is not ready');
  await sleep(3000);
}
const providers = async () => (await aicc('provider.list', { view: 'manage' })).providers;
async function removeProvider(name) {
  if ((await providers()).some(p => p.provider_instance_name === name)) {
    const r = await aiccRaw('provider.delete', { provider_instance_name: name });
    log('provider.delete', { name, ok: !r.error });
  }
}
async function revokeKeys() {
  for (const key of (await aicc('api_token.list', {})).tokens) {
    if (key.name === KEY_NAME && key.state === 'active') {
      await aicc('api_token.revoke', { token_id: key.token_id });
      log('api_token.revoke', { token_id: key.token_id });
    }
  }
}
if (process.argv.includes('--cleanup')) {
  await removeProvider(GEMINI);
  await removeProvider(OPENAI);
  await revokeKeys();
  process.exit(0);
}

const secret = name => readFileSync(process.env[name], 'utf8').trim();
await removeProvider(GEMINI);
await removeProvider(OPENAI);
await removeProvider('fal-dv');
const gemini = await aiccRaw('provider.add', {
  provider_instance_name: GEMINI, provider_type: 'cloud_api', provider_profile_id: 'gemini',
  base_url: 'https://generativelanguage.googleapis.com/v1beta',
  credentials: { api_token: { inline_secret: secret('AICC_DV_GEMINI_KEY_FILE') } },
});
check(!gemini.error, 'alice adds a real Gemini Provider', gemini.error);
const openai = await aiccRaw('provider.add', {
  provider_instance_name: OPENAI, provider_type: 'cloud_api', provider_profile_id: 'openai',
  base_url: process.env.AICC_DV_OPENAI_BASE_URL,
  credentials: { api_token: { inline_secret: secret('AICC_DV_OPENAI_KEY_FILE') } },
});
check(!openai.error, 'alice adds an OpenAI-compatible Provider', openai.error);

async function inventory(provider, wanted) {
  for (let i = 0; i < 40; i++) {
    const models = (await aicc('models.list', { view: 'manage' })).models
      .filter(model => model.provider_instance_name === provider);
    if (models.length >= wanted) return models;
    await sleep(3000);
  }
  return [];
}
const geminiModels = await inventory(GEMINI, 5);
const openaiModels = await inventory(OPENAI, 2);
const byType = {};
for (const model of [...geminiModels, ...openaiModels]) {
  for (const apiType of model.api_types) (byType[apiType] ??= []).push(model.exact_model);
}
log('models by API type', Object.fromEntries(Object.entries(byType).map(([k, v]) => [k, v.length > 12 ? [...v.slice(0, 12), `… ${v.length}`] : v])));
check(geminiModels.length > 0 && openaiModels.length > 0, 'both inventories are loaded', { gemini: geminiModels.length, openai: openaiModels.length });

const listed = (await aicc('policy.list', { scope: 'manage' })).policies;
const own = listed.find(view => view.policy.subject === 'user:alice' && view.policy.source === 'admin');
const policy = await aiccRaw('policy.upsert', {
  draft: { source: 'admin', subject: 'user:alice', body: { ...(own?.policy.body ?? {}), provider_access: true, price_coefficient: 0 } },
  ...(own ? { expected_version: own.policy.version } : {}),
});
check(!policy.error, 'alice may use her Providers from outside, free', policy.error);

await revokeKeys();
const key = await aicc('api_token.create', { name: KEY_NAME });
check(key.token.kind === 'sub_account', 'alice issues herself a sub-account key');
writeFileSync(out, JSON.stringify({ host: zones.alice.host, key: key.api_key, by_type: byType }, null, 2), { mode: 0o600 });
log('written', { out });
finish();
