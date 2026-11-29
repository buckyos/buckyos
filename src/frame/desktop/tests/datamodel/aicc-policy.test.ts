/** AI Center user policy and AI Credit helpers (src/app/ai-center/datamodel/policy.ts) and the mock policy world
 * the e2e tests run against (src/app/ai-center/mock/policy.ts).
 *   deno test --no-check -A --config tests/datamodel/messagehub.deno.json tests/datamodel/aicc-policy.test.ts */
import {
  addCredit,
  creditMicro,
  eligibleForAssignment,
  formatCredit,
  formatCreditMicro,
  formatTokens,
  limitsValid,
  modelLimitStatus,
  normalizeBody,
  parseLimitAmount,
  parsePositiveCredit,
  parseSignedCredit,
  parseSubject,
  policyRefusalOf,
  isUnpricedRefusal,
  priceForm,
  priceSummary,
  pricingOfForm,
  restrictBody,
  sameBody,
  sortSubjects,
  startsCharging,
  type EffectiveLimit,
} from '../../src/app/ai-center/datamodel/policy.ts'
import { MockPolicyWorld, type MockAccount, type MockInventoryModel } from '../../src/app/ai-center/mock/policy.ts'

function assert(condition: unknown, message: string): asserts condition {
  if (!condition) throw new Error(message)
}

Deno.test('Credit amounts are exact decimals with six places, shown with two', () => {
  assert(creditMicro('12.5') === 12_500_000n && creditMicro('-2.5') === -2_500_000n && creditMicro('.5') === 500_000n, 'parse like the service')
  for (const bad of ['', '-', '1.', '1.0000001', '1e3', '1,5', 'abc']) assert(creditMicro(bad) === null, `rejects ${JSON.stringify(bad)}`)
  assert(formatCreditMicro(12_500_000n) === '12.5' && formatCreditMicro(-1n) === '-0.000001' && formatCreditMicro(0n) === '0', 'wire form')
  assert(addCredit('0.1', '0.2') === '0.3' && addCredit('3.25', '-5.75') === '-2.5', 'exact sums (no float drift)')
  assert(formatCredit('12.5') === '12.50' && formatCredit('-2.5') === '-2.50', 'two decimals, negative kept')
  assert(formatCredit('0.004') === '< 0.01' && formatCredit('-0.004') === '> -0.01' && formatCredit('0') === '0.00', 'tiny amounts never read 0.00')
  assert(parsePositiveCredit('1,000.5') === '1000.5' && parsePositiveCredit('0') === null && parsePositiveCredit('-1') === null, 'a recharge is positive')
  assert(parseSignedCredit('-2.5') === '-2.5' && parseSignedCredit('0') === null, 'an adjustment is signed and not zero')
  assert(formatTokens(172_000) === '172K' && formatTokens(1_500_000) === '1.5M', 'token abbreviations')
})

Deno.test('limits: amounts in their unit, one per window and unit', () => {
  assert(parseLimitAmount('credit', '10.5') === '10.5' && parseLimitAmount('credit', '0') === '0', 'Credit decimals; 0 forbids use')
  assert(parseLimitAmount('token', '200K') === '200000' && parseLimitAmount('token', '1.5') === '2', 'tokens are whole numbers, K/M accepted')
  assert(parseLimitAmount('credit', '-1') === null && parseLimitAmount('token', 'x') === null, 'invalid amounts')
  assert(limitsValid([{ period: '5h', unit: 'credit', amount: '10' }, { period: '5h', unit: 'token', amount: '100' }, { period: '7d', unit: 'credit', amount: '50' }]), 'distinct window and unit')
  assert(!limitsValid([{ period: '24h', unit: 'credit', amount: '1' }, { period: '24h', unit: 'credit', amount: '2' }]), 'duplicate window and unit')
  assert(!limitsValid([{ period: '24h', unit: 'credit', amount: '1.0000001' }]), 'more than six decimals')
})

Deno.test('subjects parse and sort user side layers before App side ones', () => {
  assert(parseSubject('user_app:bob/writer')?.appId === 'writer' && parseSubject('user_app:bob/writer')?.userId === 'bob', 'user + App')
  for (const bad of ['type:root', 'group:', 'user:a/b', 'user_app:bob', 'team:x']) assert(parseSubject(bad) === null, `rejects ${bad}`)
  assert(sortSubjects(['app:x', 'user:bob', 'group:b', 'type:limited', 'user_app:bob/x', 'group:a', 'type:admin', 'type:user']).join() ===
    'type:admin,type:user,type:limited,group:a,group:b,user:bob,app:x,user_app:bob/x', 'types, groups, users, Apps, users’ Apps')
})

Deno.test('policy bodies: no-opinion entries drop out, App side drafts lose what they may not say', () => {
  const body = { all_providers: false, providers: { a: {}, b: { visible: 'hidden' as const, limits: [] } }, models: { 'm@a': { limits: [] } }, limits: [] }
  assert(JSON.stringify(normalizeBody(body)) === '{"providers":{"b":{"visible":"hidden"}}}', 'empty entries, false and empty lists are no opinion')
  assert(sameBody({ providers: { x: { price_coefficient: 0 } } }, { providers: { x: { price_coefficient: 0, limits: [] } }, models: {} }), 'same meaning compares equal')
  const own = restrictBody({ all_providers: true, price_coefficient: 1, providers: { p: { visible: 'all_models', price_coefficient: 2 }, q: { visible: 'selected_models' } }, models: { 'm@q': { visible: true }, 'n@p': { visible: true } } }, 'own_app')
  assert(JSON.stringify(own) === '{"providers":{"q":{"visible":"selected_models"}},"models":{"m@q":{"visible":true}}}', 'only narrowing visibility and limits remain')
})

Deno.test('a free layer or Provider that becomes charged is detected (unpriced models stop working)', () => {
  assert(startsCharging({ all_providers: true, price_coefficient: 0 }, { all_providers: true, price_coefficient: 1 }), 'layer default 0 → 1')
  assert(startsCharging({ providers: { local: { price_coefficient: 0 } } }, { providers: { local: { price_coefficient: 0.5 } } }), 'Provider 0 → 0.5')
  assert(!startsCharging({ price_coefficient: 1 }, { price_coefficient: 2 }), 'already charging')
  assert(!startsCharging(undefined, { price_coefficient: 1 }), 'a new policy has nothing to compare with')
})

Deno.test('prices: simple forms round-trip, anything richer is edited as JSON', () => {
  const tokens = priceForm({ currency: 'CREDIT', input_token: 10, output_token: 40, rules: [] })
  assert(tokens?.mode === 'tokens' && tokens.input === '10' && tokens.output === '40', 'token rates per million')
  assert(JSON.stringify(pricingOfForm({ mode: 'tokens', input: '1.5', output: '', cacheInput: '' })) === '{"currency":"CREDIT","input_token":1.5}', 'empty rates are left out')
  assert(pricingOfForm({ mode: 'tokens', input: '', output: '', cacheInput: '' }) === null && pricingOfForm({ mode: 'tokens', input: 'x', output: '1', cacheInput: '' }) === null, 'needs a valid rate')
  assert(JSON.stringify(pricingOfForm({ mode: 'unit', unit: 'image', amount: '0.5' })) === '{"currency":"CREDIT","unit":"image","amount":0.5}', 'per unit')
  assert(priceForm({ currency: 'CREDIT', tiers: { steps: [] } }) === null && priceForm({ currency: 'CREDIT', unit: 'image', amount: 1, addons: [{ unit: 'second', amount: 1 }] }) === null, 'tiers and add-ons are JSON')
  const summary = priceSummary({ state: 'priced', source: 'model', pricing: { currency: 'CREDIT', input_token: 10, output_token: 40 }, provider_coefficient: 1.5, model_coefficient: 0.5 })
  assert(summary.input === 7.5 && summary.output === 30, 'coefficients multiply the listed price')
})

Deno.test('limit marks and refusals come from structured fields, never text', () => {
  const limit = (resource: EffectiveLimit['resource'], status: EffectiveLimit['status']): EffectiveLimit => ({
    policy_id: 'p', source: 'admin', subject: 'user:bob', counter: { type: 'user', user_id: 'bob' }, resource, period: '24h', unit: 'credit', amount: '10', used: '9', status,
  })
  const limits = [limit({ type: 'provider', provider_instance_name: 'openai' }, 'near_limit'), limit({ type: 'model', exact_model: 'c@anthropic' }, 'exhausted'), limit({ type: 'all' }, 'normal')]
  assert(modelLimitStatus(limits, 'gpt@openai') === 'near_limit' && modelLimitStatus(limits, 'c@anthropic') === 'exhausted' && modelLimitStatus(limits, 'q@local') === undefined, 'worst covering limit')
  assert(policyRefusalOf({ code: 'credit_insufficient', data: { details: { balance: '-2.5', provider_instance_name: 'p', exact_model: 'm@p' } } })?.code === 'credit_insufficient', 'thrown kRPC error')
  assert(isUnpricedRefusal(policyRefusalOf({ code: 'resource_not_permitted', details: { reason: 'unpriced' } })), 'unpriced is a reason of resource_not_permitted')
  assert(policyRefusalOf({ message: 'credit_insufficient' }) === undefined && policyRefusalOf({ code: 'quota_budget_exceeded' }) === undefined, 'text and removed codes are not refusals')
})

function world(viewer: MockAccount) {
  const inventory: MockInventoryModel[] = [
    { exact_model: 'gpt@openai', provider_instance_name: 'openai', provider_model_id: 'gpt', model_driver_id: 'openai', origin_model_id: 'gpt', token_metered: true },
    { exact_model: 'gpt@router', provider_instance_name: 'router', provider_model_id: 'gpt', model_driver_id: 'openai', origin_model_id: 'gpt', token_metered: true },
    { exact_model: 'mini@openai', provider_instance_name: 'openai', provider_model_id: 'mini', model_driver_id: 'openai', origin_model_id: 'mini', token_metered: true },
    { exact_model: 'raw@router', provider_instance_name: 'router', provider_model_id: 'raw', model_driver_id: '', origin_model_id: '', token_metered: true, provider_cost_currency: 'USD' },
  ]
  const accounts: MockAccount[] = [
    { user_id: 'alice', user_type: 'admin', groups: [] },
    { user_id: 'bob', user_type: 'user', groups: ['students'] },
    { user_id: 'carol', user_type: 'user', groups: ['students', 'staff'] },
  ]
  let current = viewer
  const mock = new MockPolicyWorld(() => inventory, () => current, () => accounts, () => ['students', 'staff'], () => ['aiworkspace', 'writer'])
  return { mock, as: (user: MockAccount) => { current = user } }
}

Deno.test('mock world: layers override, groups favour the user, App side only narrows', () => {
  const alice: MockAccount = { user_id: 'alice', user_type: 'admin', groups: [] }
  const { mock } = world(alice)
  mock.listPolicies('manage')
  const view = (subject: string) => mock.listPolicies('manage').find((item) => item.policy.subject === subject && item.policy.source === 'admin')
  mock.upsertPolicy({ source: 'admin', subject: 'type:user', body: { all_providers: true, price_coefficient: 1 } }, view('type:user')?.policy.version)
  mock.upsertPolicy({ source: 'admin', subject: 'group:students', body: { providers: { router: { visible: 'hidden', price_coefficient: 0.8 } } } })
  mock.upsertPolicy({ source: 'admin', subject: 'group:staff', body: { providers: { router: { visible: 'all_models', price_coefficient: 1.2 } } } })
  const bobView = mock.effective({ user_id: 'bob' })
  assert(!bobView.models.some((model) => model.provider_instance_name === 'router'), 'a group hides a Provider the user type opens (C02)')
  assert(bobView.models.find((model) => model.exact_model === 'gpt@openai')?.visible_from.join() === 'type:user', 'visibility source')
  const carolView = mock.effective({ user_id: 'carol' })
  const routed = carolView.models.find((model) => model.exact_model === 'gpt@router')
  assert(routed && routed.price.provider_coefficient === 0.8, 'among groups the visible one wins and the smaller coefficient (C03)')
  mock.upsertPolicy({ source: 'admin', subject: 'app:writer', body: { providers: { openai: { visible: 'hidden' } } } })
  const through = mock.effective({ user_id: 'carol', app_id: 'writer' })
  assert(!through.models.some((model) => model.provider_instance_name === 'openai') && through.models.some((model) => model.provider_instance_name === 'router'), 'an App policy narrows calls through it (C05)')
  assert(mock.effective({ user_id: 'carol' }).models.some((model) => model.provider_instance_name === 'openai'), 'direct calls are not narrowed')
})

Deno.test('mock world: prices by identity, exact exceptions, unpriced models and explicit free', () => {
  const alice: MockAccount = { user_id: 'alice', user_type: 'admin', groups: [] }
  const { mock } = world(alice)
  const prices = mock.getPrices()
  mock.updatePrices({ expected_revision: prices.revision, upserts: [{ entry_key: 'model:openai:gpt', pricing: { input_token: 10, output_token: 40 } }] })
  mock.upsertPolicy({ source: 'admin', subject: 'type:admin', body: { all_providers: true, price_coefficient: 0 } })
  mock.upsertPolicy({ source: 'admin', subject: 'type:user', body: { all_providers: true, price_coefficient: 1, providers: { router: { price_coefficient: 0 } } } })
  const bob = mock.effective({ user_id: 'bob' })
  const state = (exact: string) => bob.models.find((model) => model.exact_model === exact)?.price.state
  assert(state('gpt@openai') === 'priced' && state('mini@openai') === 'unpriced', 'the identity price covers its exact models; others are unpriced (C11, C25)')
  assert(state('gpt@router') === 'free' && state('raw@router') === 'free', 'a Provider coefficient 0 is free')
  assert(bob.unpriced_models?.join() === 'mini@openai', 'unpriced visible models are listed')
  assert(mock.effective({}).models.every((model) => model.price.state === 'free'), 'the administrator policy sets a free coefficient')
  const conflict = (() => { try { mock.updatePrices({ expected_revision: prices.revision, deletes: ['model:openai:gpt'] }); return false } catch (error) { return (error as { code?: string }).code === 'settings_revision_conflict' } })()
  assert(conflict, 'a stale revision is refused')
  const draft = mock.effective({ user_id: 'bob', draft: { source: 'admin', subject: 'type:user', body: { all_providers: true, price_coefficient: 1 } } })
  assert(draft.removed?.includes('gpt@router') === false && draft.unpriced_models?.includes('raw@router') === true, 'a draft shows what becomes unpriced')
})

Deno.test('mock world: recharges are idempotent and balances may go negative', () => {
  const alice: MockAccount = { user_id: 'alice', user_type: 'admin', groups: [] }
  const { mock, as } = world(alice)
  const first = mock.recharge({ user_id: 'carol', recharge_id: 'rc-1', amount: '10' })
  const again = mock.recharge({ user_id: 'carol', recharge_id: 'rc-1', amount: '10' })
  assert(!first.replayed && again.replayed && again.account.balance === '10', 'the same id credits once (C17)')
  const conflict = (() => { try { mock.recharge({ user_id: 'carol', recharge_id: 'rc-1', amount: '11' }); return false } catch (error) { return (error as { code?: string }).code === 'idempotency_conflict' } })()
  assert(conflict, 'the same id with other parameters is refused')
  assert(mock.adjust({ user_id: 'carol', adjust_id: 'adj-1', amount: '-12.5', note: 'refund' }).account.balance === '-2.5', 'an adjustment may go below zero')
  assert(mock.ledger({ user_id: 'carol' }).items[0].type === 'entry', 'the ledger lists entries, newest first')
  as({ user_id: 'bob', user_type: 'user', groups: ['students'] })
  const denied = (() => { try { mock.recharge({ user_id: 'bob', recharge_id: 'rc-2', amount: '5' }); return false } catch (error) { return (error as { code?: string }).code === 'policy_denied' } })()
  assert(denied, 'a user cannot recharge (C18)')
  const own = (() => { try { mock.upsertPolicy({ subject: 'user_app:bob/writer', body: { price_coefficient: 0 } }); return false } catch { return true } })()
  assert(own, 'a user’s own App policy carries no coefficient (C06)')
  assert(mock.upsertPolicy({ subject: 'user_app:bob/writer', body: { limits: [{ period: '5h', unit: 'credit', amount: '10' }] } }).policy.source === 'user', 'a user limits their own App')
})

function refused(call: () => unknown, code?: string): boolean {
  try { call(); return false } catch (error) { return !code || (error as { code?: string }).code === code }
}

Deno.test('a reusable definition changes every assignment and detaching affects only that entity', () => {
  const { mock } = world({ user_id: 'alice', user_type: 'admin', groups: [] })
  const daily = (amount: string) => ({ all_providers: true, limits: [{ period: '24h' as const, unit: 'credit' as const, amount }] })
  const basic = mock.upsertDefinition({ name: 'Basic', enabled: true, body: daily('25') })
  const plus = mock.upsertDefinition({ name: 'Plus', enabled: true, body: daily('100') })
  assert(mock.listCatalog('manage').assignments.length === 0 && mock.effective({ user_id: 'bob' }).models.length === 0, 'definitions alone do not grant quota')
  const first = mock.upsertAssignment('user:bob', basic.policy_id)
  mock.upsertAssignment('user:carol', basic.policy_id)
  assert(refused(() => mock.upsertAssignment('user:bob', plus.policy_id), 'settings_revision_conflict'), 'creating over an existing assignment fails')
  assert(refused(() => mock.deleteDefinition(basic.policy_id, basic.version)), 'a referenced definition cannot be removed')
  const edited = mock.upsertDefinition({ policy_id: basic.policy_id, name: 'Basic', enabled: true, body: daily('40') }, basic.version)
  assert(mock.effective({ user_id: 'bob' }).limits[0].amount === '40' && mock.effective({ user_id: 'carol' }).limits[0].amount === '40', 'definition edits apply to both entities')
  assert(refused(() => mock.upsertAssignment('user:bob', plus.policy_id, first.version), 'settings_revision_conflict'), 'stale assignment edit fails')
  const assignments = mock.listCatalog('manage').assignments
  const bob = mock.upsertAssignment('user:bob', plus.policy_id, assignments.find((row) => row.subject === 'user:bob')!.version)
  mock.deleteAssignment('user:carol', 'admin', assignments.find((row) => row.subject === 'user:carol')!.version)
  assert(mock.effective({ user_id: 'carol' }).limits.length === 0 && mock.effective({ user_id: 'bob' }).limits[0].amount === '100', 'removing an assignment restores an empty effective quota')
  mock.deleteDefinition(edited.policy_id, edited.version)
  assert(mock.listCatalog('manage').assignments[0].policy_id === bob.policy_id, 'an unreferenced definition can be removed')
})

Deno.test('token issuance uses the selected definition and publishes a revocable reference', () => {
  const { mock, as } = world({ user_id: 'alice', user_type: 'admin', groups: [] })
  const base = mock.upsertDefinition({ name: 'External', enabled: true, body: { all_providers: true, provider_access: true } })
  const limited = mock.upsertDefinition({ name: 'One call', enabled: true, body: { limits: [{ period: '5h', unit: 'token', amount: '1' }] } })
  const disabled = mock.upsertDefinition({ name: 'Disabled', enabled: false, body: {} })
  assert(!eligibleForAssignment(disabled, 'token:new', 'admin', 'group') && eligibleForAssignment(disabled, 'user:bob', 'admin'), 'disabled definitions are valid for a future assignment but cannot issue a token')
  assert(refused(() => mock.tokenCreate({ name: 'Invalid', kind: 'group', policy_id: base.policy_id })), 'provider_access cannot be written on a token')
  assert(refused(() => mock.tokenCreate({ name: 'Invalid', kind: 'group', policy_id: disabled.policy_id })) && mock.tokenList({}).length === 0, 'failed issuance leaves no token')
  const independent = mock.tokenCreate({ name: 'External tool', kind: 'group', policy_id: limited.policy_id })
  const subject = `token:${independent.token.token_id}`
  assert(independent.token.policy_id === limited.policy_id && !independent.token.group_id && independent.token.state === 'active', 'an independent token has a direct policy reference')
  const row = mock.listCatalog('manage').assignments.find((ref) => ref.subject === subject)!
  assert(row.policy_id === limited.policy_id, 'policy catalog includes token reference')
  const replacement = mock.upsertDefinition({ name: 'Two calls', enabled: true, body: {} })
  const rebound = mock.upsertAssignment(subject, replacement.policy_id, row.version)
  assert(mock.tokenList({})[0].policy_id === replacement.policy_id, 'token view follows reassignment')
  mock.deleteAssignment(subject, rebound.source, rebound.version)
  assert(mock.tokenList({})[0].state === 'suspended', 'a policy-based token requires an active assignment')
  mock.upsertAssignment(subject, replacement.policy_id)
  assert(mock.tokenList({})[0].state === 'active', 'applying an enabled policy restores access')
  mock.tokenRevoke(independent.token.token_id)
  assert(!mock.listCatalog('manage').assignments.length, 'revocation releases the reference')
  mock.deleteDefinition(replacement.policy_id, replacement.version)
  mock.upsertAssignment('user:bob', base.policy_id)
  as({ user_id: 'bob', user_type: 'user', groups: ['students'] })
  const personal = mock.tokenCreate({ name: 'My script', kind: 'sub_account', policy_id: limited.policy_id })
  assert(personal.token.policy_id === limited.policy_id && personal.token.owner_user_id === 'bob', 'user-selected policy narrows the sub-account')
  assert(!eligibleForAssignment(base, 'token:new', 'user', 'sub_account') && refused(() => mock.tokenCreate({ name: 'Invalid', kind: 'sub_account', policy_id: base.policy_id })), 'ordinary users cannot apply a widening definition')
  as({ user_id: 'carol', user_type: 'user', groups: ['students', 'staff'] })
  assert(!mock.listCatalog('mine').assignments.some((ref) => ref.subject === `token:${personal.token.token_id}`), 'a token reference is only visible to the owner or administrator')
})

Deno.test('subject-based Provider wizard edits detach one entity from a shared policy', () => {
  const { mock } = world({ user_id: 'alice', user_type: 'admin', groups: [] })
  const legacy = mock.upsertPolicy({ subject: 'user:bob', body: { all_providers: true } })
  const original = mock.listCatalog('manage').definitions[0]
  mock.upsertAssignment('user:carol', original.policy_id)
  mock.upsertPolicy({ subject: 'user:bob', body: {} }, legacy.policy.version)
  const catalog = mock.listCatalog('manage')
  assert(catalog.definitions.length === 2 && catalog.assignments.length === 2, 'old subject updates create an independent definition')
  assert(catalog.assignments.find((row) => row.subject === 'user:carol')?.policy_id === original.policy_id, 'the other entity keeps its definition')
  assert(mock.effective({ user_id: 'carol' }).models.length > 0 && mock.effective({ user_id: 'bob' }).models.length === 0, 'visibility changes for only the edited entity')
})

Deno.test('editing a redacted personal definition preserves its hidden rules', () => {
  const alice: MockAccount = { user_id: 'alice', user_type: 'admin', groups: [] }
  const bob: MockAccount = { user_id: 'bob', user_type: 'user', groups: ['students'] }
  const { mock, as } = world(alice)
  const base = mock.upsertDefinition({ name: 'Model access', enabled: true, body: { all_providers: true } })
  const access = mock.upsertAssignment('user:bob', base.policy_id)
  as(bob)
  const own = mock.upsertDefinition({ name: 'My app', enabled: true, body: { providers: { router: { visible: 'hidden' } } } })
  mock.upsertAssignment('user_app:bob/writer', own.policy_id)
  as(alice)
  mock.deleteAssignment('user:bob', 'admin', access.version)
  as(bob)
  const redacted = mock.listCatalog('mine').definitions.find((definition) => definition.policy_id === own.policy_id)!
  assert(!redacted.body.providers?.router && !eligibleForAssignment(redacted, 'user_app:bob/writer', 'user'), 'hidden resource names are redacted and the definition cannot be newly applied')
  const saved = mock.upsertDefinition({ ...redacted, name: 'Renamed' }, redacted.version)
  assert(!saved.body.providers?.router, 'a rename does not disclose hidden resources')
  as(alice)
  assert(mock.listCatalog('manage').definitions.find((definition) => definition.policy_id === own.policy_id)?.body.providers?.router.visible === 'hidden', 'the hidden rule survives a round trip')
})

Deno.test('editing a personal assignment after promotion leaves the administrator binding intact', () => {
  const admin: MockAccount = { user_id: 'alice', user_type: 'admin', groups: [] }
  const { mock, as } = world(admin)
  const subject = 'user_app:alice/writer'
  const shared = mock.upsertDefinition({ name: 'Admin', enabled: true, body: {} })
  const personalLimit = mock.upsertDefinition({ name: 'Limit', enabled: true, body: { limits: [{ period: '5h', unit: 'token', amount: '5' }] } })
  mock.upsertAssignment(subject, shared.policy_id)
  as({ ...admin, user_type: 'user' })
  const own = mock.upsertAssignment(subject, shared.policy_id)
  as(admin)
  mock.upsertAssignment(subject, personalLimit.policy_id, own.version, own.source)
  const rows = mock.listCatalog('manage').assignments
  assert(rows.find((row) => row.source === 'admin')?.policy_id === shared.policy_id && rows.find((row) => row.source === 'user')?.policy_id === personalLimit.policy_id, 'the explicit source selects the original binding')
})
