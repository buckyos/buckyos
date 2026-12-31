// The AICC the SN assigns to a Zone (notepads/sn-aicc-provider-todo.md §5), on the ssotest VM group:
// alice uses AI through `sn-aicc-provider` without any AI configuration, bob and charlie are the two
// AICC servers of the SN. Prepare them first (src/dev_configs/readme.md, "AICC Servers of the SN":
// the fake vendor on the host and `sn_aicc_env.mjs prepare`).
//
//   node test/aicc_test/sn_aicc_provider_dv.mjs zero        a conversation without any AI configuration
//   node test/aicc_test/sn_aicc_provider_dv.mjs switch      the SN moves alice to the other server
//   node test/aicc_test/sn_aicc_provider_dv.mjs states      switching, pending, blocked; ready recovers by itself
//   node test/aicc_test/sn_aicc_provider_dv.mjs offline     run it while the SN is stopped, and once more
//                                                           after restarting alice's AICC
//   node test/aicc_test/sn_aicc_provider_dv.mjs exhausted   the balance runs out: one top-up notice
//   node test/aicc_test/sn_aicc_provider_dv.mjs direct      alice also adds her server as an ordinary AICC
//
// `offline` needs the other Zones in /etc/hosts of alice before the SN is stopped: the SN is also
// their DNS. Environment as in test/nfs_server_test/attachment_dv_common.mjs (BUCKYOS_TEST_DNS=<sn ip>;
// with the SN stopped also BUCKYOS_TEST_HOST_MAP=alice.web3.devtests.org=<an address that reaches
// alice>,sn.devtests.org=<sn ip>). The SN of ssotest is also the BNS resolver, and alice's server
// resolves her DID when her restarted AICC signs in again: for the run after the restart, do not stop
// the SN but refuse alice and this host on its port 443
// (iptables -I INPUT 1 -s <address> -p tcp --dport 443 -j REJECT --reject-with tcp-reset).
import { execFileSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { check, finish, log, login, rpc, rpcRaw, sleep, zones } from '../nfs_server_test/attachment_dv_common.mjs';

const USER = 'alice';
const PROVIDER = 'sn-aicc-provider';
const SN_HOST = 'sn.devtests.org';
const CURRENCY = `credit:${SN_HOST}`;
const SERVERS = { bob: `https://${zones.bob.host}/kapi/aicc`, charlie: `https://${zones.charlie.host}/kapi/aicc` };
const NOTICE = 'AI Token balance used up';

const tokens = {};
async function aiccRaw(zone, method, params) {
  tokens[zone] ??= await login(zone);
  return rpcRaw(zone, 'aicc', method, params, tokens[zone]);
}
async function aicc(zone, method, params) {
  const answer = await aiccRaw(zone, method, params);
  if (answer.error) throw new Error(`${zone} ${method}: ${JSON.stringify(answer.error)}`);
  return answer.result;
}
async function until(what, probe, seconds = 120) {
  for (let waited = 0; waited <= seconds; waited += 3) {
    const found = await probe();
    if (found) return found;
    await sleep(3000);
  }
  throw new Error(`timeout: ${what}`);
}
/** `sn_aicc_env.mjs`, which edits what the SN answers. */
function snEnv(...args) {
  const output = execFileSync('node', [fileURLToPath(new URL('./sn_aicc_env.mjs', import.meta.url)), ...args], { encoding: 'utf8' });
  log('sn_aicc_env', { args, output: output.trim().split('\n').at(-1) });
}

const provider = async () => (await aicc(USER, 'provider.list', { view: 'manage' })).providers.find(p => p.provider_instance_name === PROVIDER);
const serverOf = view => Object.keys(SERVERS).find(name => SERVERS[name] === view?.upstream?.base_url);
const models = async () => (await aicc(USER, 'models.list', { view: 'manage' })).models
  .filter(model => model.provider_instance_name === PROVIDER && model.api_types.includes('llm'));
const user = text => ({ role: 'user', content: [{ type: 'text', text }] });
const chat = request => aiccRaw(USER, 'chat.completions.create', { max_output_tokens: 64, ...request });
const failure = answer => answer.error?.data ?? answer.result?.error ?? answer.error;
const providerCode = answer => JSON.stringify(failure(answer) ?? '').match(/upstream_[a-z_]+/)?.[0];
const notices = async since => (await rpc(USER, 'msg-center', 'notify.list', {}, tokens[USER])).items
  .filter(item => item.created_at_ms >= since && JSON.stringify(item.prompt).includes(NOTICE));

async function served() {
  const view = await until(`${USER}: ${PROVIDER} is ready`, async () => {
    const found = await provider();
    return found?.upstream?.state === 'ready' && found;
  });
  const listed = await until(`${USER}: models of ${PROVIDER}`, async () => (await models()).length && models(), 300);
  return { view, model: listed[0].exact_model, listed };
}

// ── zero: nothing was configured ──

async function zero() {
  const { view, model, listed } = await served();
  log('provider', { profile: view.provider_profile_id, base_url: view.base_url, auth: view.auth, upstream: view.upstream, models: listed.length });
  check(view.provider_profile_id === 'zone-aicc' && view.base_url === `https://${SN_HOST}/kapi/aicc` && view.auth.mode === 'dynamic_login',
    `${USER} has ${PROVIDER}: a BuckyOS AICC whose address is the SN`, view);
  check(serverOf(view), 'the SN said which AICC serves her', view.upstream);
  const apps = await rpc(USER, 'control-panel', 'apps.list', {}, tokens[USER]);
  check(apps.is_zone_owner && apps.has_sn, 'My SN is available to the owner');
  const account = await rpc(USER, 'control-panel', 'sn.account.status', {}, tokens[USER]);
  check(account.account_name === USER && account.sn === SN_HOST, 'the owner sees her SN account');
  check(account.provider?.state === 'enabled' && Number.isInteger(account.provider.settings_revision), 'My SN shows the enabled instance and its settings revision');
  check(account.upstream?.state === 'ready' && account.upstream.base_url === view.upstream.base_url, 'My SN follows the local provider');
  if (!view.upstream.recharge_url && !view.upstream.manage_url) {
    check(account.balance_error === 'unsupported' && !account.can_manage && !account.can_recharge, 'the open source SN has no billing actions');
  }
  check(listed.every(entry => entry.exact_model.endsWith(`@${PROVIDER}`)), 'its models are named after the instance', listed.map(entry => entry.exact_model));

  // What an Agent sends: a usecase, not a model. Which usecases are covered depends on the models
  // the vendor behind the two servers has (the fake vendor has none of the tier `llm.chat` asks for).
  const covered = (await aicc(USER, 'routing.usecases', {})).rows
    .filter(row => row.api_type === 'llm' && row.coverage === 'covered' && row.model?.endsWith(`@${PROVIDER}`));
  log('usecases covered without configuration', covered.map(row => `${row.usecase} → ${row.model}`));
  const usecase = (covered.find(row => row.usecase === 'llm.chat') ?? covered[0])?.usecase;
  check(usecase, 'her usecases are served by the models of the SN without configuration', covered);
  let byUsecase = await aiccRaw(USER, 'helper.llm_chat', {
    logical_model: usecase, messages: [user('Reply with the single word: pong')], max_output_tokens: 64, idempotency_key: randomUUID(),
  });
  for (let waited = 0; byUsecase.result?.status === 'running' && waited < 60; waited += 2) {
    await sleep(2000);
    const task = await rpcRaw(USER, 'task-manager', 'get_task', { task_id: byUsecase.result.task_id }, tokens[USER]);
    const outcome = task.result?.task?.outcome ?? task.result?.outcome;
    if (outcome) byUsecase = { result: { ...byUsecase.result, status: outcome === 'success' ? 'succeeded' : outcome, task: task.result } };
  }
  log('chat by usecase', { usecase, status: byUsecase.result?.status, task_id: byUsecase.result?.task_id, error: failure(byUsecase) });
  check(byUsecase.result?.status === 'succeeded', `a conversation works without naming a model (${usecase})`, byUsecase.error ?? byUsecase.result);
  const exact = await chat({ exact_model: model, messages: [user('Reply with the single word: pong')] });
  log('chat', { model, status: exact.result?.status, cost: exact.result?.cost, usage: exact.result?.usage, error: failure(exact) });
  check(exact.result?.status === 'succeeded', `and with ${model}`, failure(exact));
  check(JSON.stringify(exact.result).toLowerCase().includes(CURRENCY), `the cost is in ${CURRENCY}, the SN's Credit`, exact.result?.cost);
  finish('SN AICC: zero configuration');
}

// ── switch ──

async function switchServer() {
  const started = Date.now();
  const before = await served();
  const from = serverOf(before.view);
  const to = Object.keys(SERVERS).find(name => name !== from);
  const prices = await aicc(USER, 'price.get', {});
  if (prices.credit_rates?.[CURRENCY.toUpperCase()] !== 2 && prices.credit_rates?.[CURRENCY] !== 2) {
    await aicc(USER, 'price.update', { expected_revision: prices.revision, credit_rates: { [CURRENCY]: 2 } });
  }
  const first = await chat({ exact_model: before.model, messages: [user('Remember the word: maple. Reply with: ok')] });
  check(first.result?.status === 'succeeded', `a conversation starts on ${from}`, failure(first));

  snEnv('switch', to);
  const refused = await chat({ exact_model: before.model, messages: [user('Reply with the single word: pong')] });
  log('first call after the switch', { status: refused.result?.status, error: failure(refused) });
  check(providerCode(refused) === 'upstream_moved', 'the next paid call fails and asks to retry', failure(refused));
  check(/"retr[iy]able":true/.test(JSON.stringify(failure(refused))), 'the failure is one to retry', failure(refused));

  const after = await provider();
  check(serverOf(after) === to, `${USER} is served by ${to} without restarting anything`, after.upstream);
  const moved = await models();
  check(moved.some(entry => entry.exact_model === before.model), 'her exact model names did not change', moved.map(entry => entry.exact_model));
  const retried = await chat({ exact_model: before.model, messages: [user('Reply with the single word: pong')] });
  log('retry', { status: retried.result?.status, cost: retried.result?.cost, error: failure(retried) });
  check(retried.result?.status === 'succeeded', 'the retry works', failure(retried));
  check(JSON.stringify(retried.result).toLowerCase().includes(CURRENCY), `the cost is still in ${CURRENCY}`, retried.result?.cost);

  const continued = await chat({
    exact_model: before.model,
    messages: [user('Remember the word: maple. Reply with: ok'), first.result.message, user('Reply with the single word: pong')],
  });
  check(continued.result?.status === 'succeeded', 'the conversation begun on the old server goes on', failure(continued));

  const rates = (await aicc(USER, 'price.get', {})).credit_rates ?? {};
  check(Object.entries(rates).some(([currency, rate]) => currency.toLowerCase() === CURRENCY && rate === 2), 'the rate she set for the currency still applies', rates);
  await sleep(15000);
  const told = await notices(started);
  check(told.length === 0, 'nobody was told to top up', told.map(item => item.prompt));
  finish(`SN AICC: ${from} → ${to}`);
}

// ── states ──

async function states() {
  const { model } = await served();
  for (const state of ['switching', 'pending', 'blocked']) {
    snEnv('state', state);
    const refreshed = await aiccRaw(USER, 'provider.refresh_models', { provider_instance_name: PROVIDER });
    const view = await until(`${USER} sees ${state}`, async () => {
      const found = await provider();
      return found?.upstream?.state === state && found;
    }, 60);
    log('state', { state, upstream: view.upstream, refresh: refreshed.error ?? refreshed.result, models: view.inventory.model_count });
    check(view.upstream.message && !view.upstream.base_url, `${state} is shown with the SN's words`, view.upstream);
    check(view.inventory.model_count > 0, 'the models she had stay listed', view.inventory);
    const kept = await chat({ exact_model: model, messages: [user('Reply with the single word: pong')] });
    check(kept.result?.status === 'succeeded', 'and the server she had keeps answering', failure(kept));
  }
  snEnv('state', 'ready');
  const since = Date.now();
  await until(`${USER} is ready again by itself`, async () => (await provider())?.upstream?.state === 'ready', 1200);
  log('ready again', { after_seconds: Math.round((Date.now() - since) / 1000) });
  check(true, 'ready comes back without anybody refreshing');
  finish('SN AICC: states');
}

// ── offline: the SN is stopped ──

async function offline() {
  const sn = await rpcRaw('sn', 'aicc', 'provider.profile', { did: zones[USER].did }).catch(error => ({ unreachable: String(error) }));
  check(sn.unreachable || /^HTTP 5/.test(String(sn.error)), 'the SN is not answering', sn);
  await until(`${USER}: AICC is ready`, async () => !(await aiccRaw(USER, 'provider.list', { view: 'manage' })).error);
  const listed = await until(`${USER}: models of ${PROVIDER}`, async () => (await models()).length && models(), 300);
  const answer = await chat({ exact_model: listed[0].exact_model, messages: [user('Reply with the single word: pong')] });
  log('chat with the SN stopped', { status: answer.result?.status, error: failure(answer), upstream: (await provider()).upstream });
  check(answer.result?.status === 'succeeded', `${USER} keeps using the server she was assigned`, failure(answer));
  finish('SN AICC: the SN is down');
}

// ── direct: an address that is an AICC, not an SN ──

async function direct() {
  const { view } = await served();
  const server = serverOf(view);
  const name = `zone-${server}`;
  const host = zones[server].host;
  const request = {
    provider_instance_name: name, provider_type: 'cloud_api', provider_profile_id: 'zone-aicc', base_url: SERVERS[server],
    credentials: { session: { runtime_ref: 'runtime://zone-aicc-login' } },
    auth: { mode: 'dynamic_login', login_profile: 'zone-aicc', login_endpoint: `https://${host}` },
  };
  await aiccRaw(USER, 'provider.delete', { provider_instance_name: name });
  try {
    const validated = await aiccRaw(USER, 'provider.validate', request);
    log('provider.validate', { error: validated.error, details: validated.result?.error_details, models: validated.result?.models_recognized?.length });
    check(!validated.error && validated.result.models_recognized?.length > 0, `${server}'s AICC validates as a Provider of its own`, validated.error ?? validated.result?.error_details);
    const added = await aiccRaw(USER, 'provider.add', request);
    check(!added.error, `${USER} adds it as ${name}`, added.error);
    const listed = await until(`${USER}: models of ${name}`, async () => {
      const found = (await aicc(USER, 'models.list', { view: 'manage' })).models
        .filter(model => model.provider_instance_name === name && model.api_types.includes('llm'));
      return found.length && found;
    });
    const instance = (await aicc(USER, 'provider.list', { view: 'manage' })).providers.find(p => p.provider_instance_name === name);
    check(instance.upstream === undefined, 'it has no SN answer: its address is the AICC', instance.upstream);
    const answer = await chat({ exact_model: listed[0].exact_model, messages: [user('Reply with the single word: pong')] });
    log('chat', { model: listed[0].exact_model, status: answer.result?.status, cost: answer.result?.cost, error: failure(answer) });
    check(answer.result?.status === 'succeeded', 'a chat through it works', failure(answer));
    check(String(answer.result?.cost?.currency).toLowerCase() === `credit:${host}`, `and costs credit:${host}, not ${CURRENCY}`, answer.result?.cost);
    check((await provider()).upstream?.state === 'ready', `${PROVIDER} is as it was`);
  } finally {
    await aiccRaw(USER, 'provider.delete', { provider_instance_name: name });
  }
  finish('SN AICC: an ordinary AICC');
}

// ── exhausted ──

async function exhausted() {
  const started = Date.now();
  const { view, model } = await served();
  const server = serverOf(view);
  const account = (await aicc(server, 'credit.export', { did: zones[USER].did, limit: 1 })).user_id;
  const { balance } = await aicc(server, 'credit.account.get', { user_id: account });
  const adjust = amount => aicc(server, 'credit.adjust', { user_id: account, adjust_id: `sn-aicc-dv-${randomUUID()}`, amount, note: 'sn_aicc_provider_dv' });
  if (Number(balance) > 0) await adjust(`-${balance}`);
  try {
    for (let i = 0; i < 3; i++) {
      const refused = await chat({ exact_model: model, messages: [user('Reply with the single word: pong')] });
      log('call without balance', { status: refused.result?.status, error: failure(refused) });
      check(refused.result?.status !== 'succeeded' && providerCode(refused) !== 'upstream_moved', 'a call fails for the balance, not for a move', failure(refused));
      await sleep(5000);
    }
    await sleep(20000);
    const told = await notices(started);
    log('notices', told.map(item => ({ prompt: item.prompt, source: item.source })));
    check(told.length === 1, 'the owner is told once', told.map(item => item.prompt));
    check(JSON.stringify(told[0].prompt).includes('BuckyOS SN'), 'the notice names the SN');
    check(told[0].source?.link === '/app/my-sn-account', 'the balance notice opens My SN');
  } finally {
    if (Number(balance) > 0) await adjust(String(balance));
  }
  finish('SN AICC: out of Credit');
}

zones.sn = { host: SN_HOST };
const phases = { zero, switch: switchServer, states, offline, exhausted, direct };
const phase = phases[process.argv[2]];
if (!phase) {
  console.error(`usage: sn_aicc_provider_dv.mjs ${Object.keys(phases).join(' | ')}`);
  process.exit(2);
}
await phase();
