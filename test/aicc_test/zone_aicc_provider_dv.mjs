// AICC as a Provider of another AICC (notepads/aicc-zone-aicc-provider-todo.md §8), on real Zones:
// alice is the upstream (a real Gemini key), bob adds alice without a key (cross-Zone login as the
// account `bobfed`, whose DID is bob's owner DID), charlie adds alice with a group API key, and the
// OpenAI-compatible protocol server is called with a sub-account key of alice.
//
// Run against the ssotest VM group (src/dev_configs/ssotest.json), the three OODs with the aicc,
// verify_hub, control_panel of this tree:
//   BUCKYOS_TEST_DNS=<sn ip> AICC_DV_GEMINI_KEY_FILE=<file with a Gemini API key> \
//     node test/aicc_test/zone_aicc_provider_dv.mjs
// Environment as in test/nfs_server_test/attachment_dv_common.mjs. Writes the keys it issues to
// $AICC_DV_OUT (default ./zone_aicc_dv.out.json) for the OpenAI SDK step (zone_aicc_openai_sdk_dv.py;
// the Desktop side is zone_aicc_provider_ui_dv.mjs). Leaves on alice: the
// group `peers`, its policies, the price entries and the tokens; `--cleanup` deletes the Gemini
// Provider of alice and the zone-aicc Providers of bob and charlie.
import { readFileSync, writeFileSync } from 'node:fs';
import { check, finish, log, login, rpc, rpcRaw, sleep, zones } from '../nfs_server_test/attachment_dv_common.mjs';

const UPSTREAM = 'alice';
const GEMINI = 'gemini-dv';
const PEER = 'zone-alice';
const MODE_L_ACCOUNT = 'bobfed';
const ALICE_HOST = zones.alice.host;
const cleanupOnly = process.argv.includes('--cleanup');
const out = process.env.AICC_DV_OUT?.trim() || './zone_aicc_dv.out.json';

const tokens = { alice: await login('alice'), bob: await login('bob'), charlie: await login('charlie') };
const aicc = (user, method, params) => rpc(user, 'aicc', method, params, tokens[user]);
const aiccRaw = (user, method, params) => rpcRaw(user, 'aicc', method, params, tokens[user]);
const cp = (user, method, params) => rpcRaw(user, 'control-panel', method, params, tokens[user]);
const code = result => result?.error?.data?.code ?? result?.error?.code ?? JSON.stringify(result?.error ?? null);

/** A just restarted AICC answers 503 until the gateway sees it ready. */
async function ready(user) {
  for (let i = 0; i < 40; i++) {
    const r = await aiccRaw(user, 'provider.list', { view: 'manage' });
    if (!r.error) return;
    await sleep(3000);
  }
  throw new Error(`${user}: AICC is not ready`);
}
for (const user of ['alice', 'bob', 'charlie']) await ready(user);

async function providers(user) {
  return (await aicc(user, 'provider.list', { view: 'manage' })).providers;
}
async function removeProvider(user, name) {
  if ((await providers(user)).some(p => p.provider_instance_name === name)) {
    const r = await aiccRaw(user, 'provider.delete', { provider_instance_name: name });
    log('provider.delete', { user, name, ok: !r.error, error: r.error ? code(r) : undefined });
  }
}
if (cleanupOnly) {
  await removeProvider('bob', PEER);
  await removeProvider('charlie', PEER);
  await removeProvider('alice', GEMINI);
  process.exit(0);
}

/** The models of a Provider instance once its inventory is loaded. */
async function inventory(user, provider, wanted = 1) {
  for (let i = 0; i < 40; i++) {
    const models = (await aicc(user, 'models.list', { view: 'manage' })).models
      .filter(model => model.provider_instance_name === provider);
    if (models.length >= wanted) return models;
    await sleep(3000);
  }
  return [];
}
async function upsertPolicy(user, subject, body) {
  const listed = (await aicc(user, 'policy.list', { scope: 'manage' })).policies;
  const existing = listed.find(view => view.policy.subject === subject && view.policy.source === 'admin');
  const merged = existing ? { ...existing.policy.body, ...body } : body;
  return aicc(user, 'policy.upsert', {
    draft: { source: 'admin', subject, body: merged },
    ...(existing ? { expected_version: existing.policy.version } : {}),
  });
}

// ── 1. alice: a real Provider, the group `peers`, its policy and prices, the keys ──
const key = readFileSync(process.env.AICC_DV_GEMINI_KEY_FILE, 'utf8').trim();
await removeProvider('alice', GEMINI);
const added = await aiccRaw('alice', 'provider.add', {
  provider_instance_name: GEMINI, provider_type: 'cloud_api', provider_profile_id: 'gemini',
  base_url: 'https://generativelanguage.googleapis.com/v1beta',
  credentials: { api_token: { inline_secret: key } },
});
check(!added.error, 'alice adds a real Gemini Provider', added.error);
const upstreamModels = await inventory('alice', GEMINI);
const pick = (apiType, prefer) => {
  const candidates = upstreamModels.filter(model => model.api_types.includes(apiType));
  return prefer.map(word => candidates.find(model => model.exact_model.includes(word))).find(Boolean) ?? candidates[0];
};
const llm = pick('llm', ['gemini-3.5-flash-lite', 'gemini-3.1-flash-lite', 'flash-lite']);
const embedding = pick('embedding.text', ['embedding']);
log('upstream models', { count: upstreamModels.length, llm: llm?.exact_model, embedding: embedding?.exact_model });
check(llm && embedding, 'the Gemini inventory has an LLM and a text embedding model');

const group = await cp('alice', 'user_group.create', { group_id: 'peers', name: 'Peers' });
check(!group.error || /exist|conflict/i.test(JSON.stringify(group.error)), 'alice has the user group peers', group.error);
const members = await cp('alice', 'user_group.set_members', { group_id: 'peers', add: [MODE_L_ACCOUNT] });
check(!members.error, `${MODE_L_ACCOUNT} is a member of peers`, members.error);
await upsertPolicy('alice', 'group:peers', {
  providers: { [GEMINI]: { visible: 'all_models' } }, price_coefficient: 1, provider_access: true,
  limits: [{ period: '24h', unit: 'credit', amount: '50' }],
});
await upsertPolicy('alice', 'user:alice', { provider_access: true });
const priceRevision = (await aicc('alice', 'price.get', {})).revision;
const priced = await aiccRaw('alice', 'price.update', {
  expected_revision: priceRevision,
  upserts: [llm, embedding].map(model => ({
    entry_key: `exact:${model.exact_model}`,
    pricing: { currency: 'CREDIT', input_token: 20, output_token: 80 },
  })),
});
check(!priced.error, 'alice prices the two models in Credit', priced.error);
const groupKey = await aicc('alice', 'api_token.create', { name: 'charlie (zone-aicc DV)', group_id: 'peers' });
check(groupKey.api_key.startsWith(`bkai_${groupKey.token.token_id}_`) && groupKey.token.kind === 'group', 'alice issues a group key for charlie');
const groupAccount = `token:${groupKey.token.token_id}`;
await aicc('alice', 'credit.recharge', { user_id: groupAccount, recharge_id: `dv-${groupKey.token.token_id}`, amount: '10' });
await aicc('alice', 'credit.recharge', { user_id: MODE_L_ACCOUNT, recharge_id: `dv-bobfed-${Date.now()}`, amount: '10' });
const subKey = await aicc('alice', 'api_token.create', { name: 'OpenAI SDK (zone-aicc DV)' });
check(subKey.token.kind === 'sub_account' && subKey.token.owner_user_id === 'alice', 'alice issues herself a sub-account key');
writeFileSync(out, JSON.stringify({ host: ALICE_HOST, model: llm.exact_model, embedding: embedding.exact_model, sub_key: subKey.api_key }, null, 2), { mode: 0o600 });
const balancesBefore = {
  group: (await aicc('alice', 'credit.account.get', { user_id: groupAccount })).balance,
  bobfed: (await aicc('alice', 'credit.account.get', { user_id: MODE_L_ACCOUNT })).balance,
};
log('balances before', balancesBefore);

// ── 2. bob adds alice without a key, charlie with the group key ──
const base_url = `https://${ALICE_HOST}/kapi/aicc`;
const modeL = {
  provider_instance_name: PEER, provider_type: 'cloud_api', provider_profile_id: 'zone-aicc', base_url,
  credentials: { session: { runtime_ref: 'runtime://zone-aicc-login' } },
  auth: { mode: 'dynamic_login', login_profile: 'zone-aicc', login_endpoint: `https://${ALICE_HOST}` },
};
const modeT = {
  provider_instance_name: PEER, provider_type: 'cloud_api', provider_profile_id: 'zone-aicc', base_url,
  credentials: { api_token: { inline_secret: groupKey.api_key } },
};
for (const [user, request] of [['bob', modeL], ['charlie', modeT]]) {
  await removeProvider(user, PEER);
  const validated = await aiccRaw(user, 'provider.validate', request);
  log('provider.validate', { user, error: validated.error ? code(validated) : undefined, details: validated.result?.error_details, models: validated.result?.models_recognized?.length });
  const r = await aiccRaw(user, 'provider.add', request);
  check(!r.error, `${user} adds alice's AICC (${user === 'bob' ? 'cross-Zone login' : 'group key'})`, r.error);
  await aicc(user, 'price.update', {
    expected_revision: (await aicc(user, 'price.get', {})).revision,
    credit_rates: { [`credit:${ALICE_HOST}`]: 1 },
  }).catch(error => log('credit rate not set', { user, error: String(error) }));
}

// ── 3. calls through the downstream AICCs ──
const downstream = {};
for (const user of ['bob', 'charlie']) {
  const models = await inventory(user, PEER, 2);
  const find = upstream => models.find(model => model.provider_model_id.replace(/:.*$/, '') === `${GEMINI}/${upstream.provider_model_id.replace(/:.*$/, '')}`);
  downstream[user] = { llm: find(llm), embedding: find(embedding), count: models.length };
  log('downstream models', { user, count: models.length, llm: downstream[user].llm?.exact_model, embedding: downstream[user].embedding?.exact_model });
  check(downstream[user].llm && downstream[user].embedding, `${user} lists alice's models by their upstream identity`);
  const chat = await aiccRaw(user, 'chat.completions.create', {
    exact_model: downstream[user].llm.exact_model,
    messages: [{ role: 'user', content: [{ type: 'text', text: 'Reply with the single word: pong' }] }],
    max_output_tokens: 64,
  });
  const text = chat.result?.message?.content?.map(block => block.text ?? '').join('');
  log('chat', { user, status: chat.result?.status, text, cost: chat.result?.cost, usage: chat.result?.usage, error: chat.error ? code(chat) : undefined });
  check(chat.result?.status === 'succeeded' && /pong/i.test(text ?? ''), `${user} chats with a model of alice through its own AICC`, chat.error);
  const emb = await aiccRaw(user, 'embedding.text', {
    exact_model: downstream[user].embedding.exact_model,
    items: [{ type: 'text', id: 'a', text: 'hello from another Zone' }],
  });
  const vector = emb.result?.data?.[0]?.embedding;
  log('embedding', { user, status: emb.result?.status, dimensions: vector?.length, data_resource: emb.result?.data_resource, cost: emb.result?.cost, error: emb.error ? code(emb) : undefined });
  check(emb.result?.status === 'succeeded' && (vector?.length > 0 || emb.result?.data_resource), `${user} gets an embedding from alice`, emb.error);
}

// ── 5. charges upstream, cost downstream ──
await sleep(3000);
const balancesAfter = {
  group: (await aicc('alice', 'credit.account.get', { user_id: groupAccount })).balance,
  bobfed: (await aicc('alice', 'credit.account.get', { user_id: MODE_L_ACCOUNT })).balance,
};
log('balances after', balancesAfter);
check(Number(balancesAfter.group) < Number(balancesBefore.group), "alice charged the group key's own Credit account");
check(Number(balancesAfter.bobfed) < Number(balancesBefore.bobfed), 'alice charged the account bound to bob');
const ledger = await aicc('alice', 'credit.ledger.list', { user_id: groupAccount, limit: 10 });
log('group key ledger', { items: ledger.items.map(item => ({ type: item.type, amount: item.amount, model: item.exact_model, status: item.status })) });
for (const user of ['bob', 'charlie']) {
  const usage = await aiccRaw(user, 'usage.query', {
    time_range: { kind: 'last1d' }, group_by: ['provider_instance_name'], output_mode: 'summary', zone_wide: true,
  });
  const rows = JSON.stringify(usage.result ?? usage.error);
  log('downstream usage', { user, usage: rows.slice(0, 1200) });
  check(rows.includes(PEER), `${user}'s usage records the calls on ${PEER}`, rows.slice(0, 300));
}
const tokenView = (await aicc('alice', 'api_token.list', { group_id: 'peers' })).tokens.find(token => token.token_id === groupKey.token.token_id);
log('group key after use', { state: tokenView?.state, last_used_at_ms: tokenView?.last_used_at_ms, balance: tokenView?.balance });
check(tokenView?.last_used_at_ms > 0, 'the group key records when it was last used');

// ── 6. the upstream's Provider stops: a real error, no switch ──
const settingsRevision = async user => (await aicc(user, 'provider.list', { view: 'manage' })).settings_revision;
const disabled = await aiccRaw('alice', 'provider.update', { provider_instance_name: GEMINI, settings_revision: await settingsRevision('alice'), enabled: false });
check(!disabled.error, 'alice disables her Gemini Provider', disabled.error);
const refused = await aiccRaw('charlie', 'chat.completions.create', {
  exact_model: downstream.charlie.llm.exact_model,
  messages: [{ role: 'user', content: [{ type: 'text', text: 'ping' }] }],
});
const answered = refused.result?.status === 'succeeded';
log('call while the upstream Provider is off', { status: refused.result?.status, error: refused.error ?? refused.result?.error, route: refused.result?.route_trace });
check(!answered && JSON.stringify(refused.error ?? refused.result?.error ?? '').length > 2, 'with the upstream Provider off, charlie gets a real error');
const enabled = await aiccRaw('alice', 'provider.update', { provider_instance_name: GEMINI, settings_revision: await settingsRevision('alice'), enabled: true });
log('alice enables Gemini again', { error: enabled.error ? code(enabled) : undefined });

// ── extra: provider_access off stops the cross-Zone login account; a revoked key stops charlie ──
await upsertPolicy('alice', 'group:peers', { provider_access: false });
const closed = await aiccRaw('bob', 'chat.completions.create', {
  exact_model: downstream.bob.llm.exact_model,
  messages: [{ role: 'user', content: [{ type: 'text', text: 'ping' }] }],
});
log('bob after provider_access off', { status: closed.result?.status, error: closed.error ?? closed.result?.error });
check(closed.result?.status !== 'succeeded', 'turning provider_access off stops the cross-Zone account at once');
await upsertPolicy('alice', 'group:peers', { provider_access: true });
finish('zone-aicc DV');
