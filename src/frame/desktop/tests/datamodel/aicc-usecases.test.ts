import { FALLBACK_LLM, LLM_USECASES, USECASES, modelChoices, modelFits, modelServesUsecase, needsAttention, summarizeCoverage, targetOfView, toUsecaseRequirement, usecaseHealth, usecaseImpact, type UsecaseRow } from '../../src/app/ai-center/datamodel/usecases.ts'
import type { ModelMetadata } from '../../src/app/ai-center/mock/types.ts'
import { MockDataStore } from '../../src/app/ai-center/mock/store.ts'
import { MockUsecaseWorld } from '../../src/app/ai-center/mock/usecases.ts'

function assert(condition: unknown, message: string): asserts condition {
  if (!condition) throw new Error(message)
}

Deno.test('only the assigned user inherits a group, with personal choices and Zone locks preserved', () => {
  const world = new MockUsecaseWorld(true)
  const snapshot = new MockDataStore('populated').getSnapshot()
  const admin = { user_id: 'alice', admin: true }
  const bob = { user_id: 'bob', admin: false }
  const carol = { user_id: 'carol', admin: false }
  const model = { value: 'gpt-5.1-mini@openai-main' }
  const group = world.createGroup(snapshot, admin, { name: 'Lightweight', usecases: { 'llm.chat': { model }, 'llm.plan': { model } } })
  world.setBinding(admin, { user_id: bob.user_id, group_id: group.group_id })

  const table = world.table(snapshot, bob, {})
  assert(table.rows.find((row) => row.usecase === 'llm.chat')?.model === model.value, 'the recipient uses the assigned model')
  assert(table.rows.find((row) => row.usecase === 'llm.plan')?.model_source === 'zone', 'the Zone lock still wins')
  const other = world.table(snapshot, carol, {})
  assert(other.rows.find((row) => row.usecase === 'llm.chat')?.model_source === 'default', 'other users keep their default')
  world.set(snapshot, bob, { target: 'user', usecase: 'llm.chat', model: 'gpt-5.1@openai-main', revision: table.revision })
  const app = world.table(snapshot, bob, { view: 'app:studio' })
  assert(app.rows.find((row) => row.usecase === 'llm.chat')?.model_source === 'user', 'personal choices override the assigned group in an unbound App')
})

Deno.test('the Zone default sets a usecase\'s scheduler profile; only the default route follows it, strict local also drops a cloud choice', () => {
  const world = new MockUsecaseWorld(true)
  const snapshot = new MockDataStore('populated').getSnapshot()
  const admin = { user_id: 'alice', admin: true }
  const bob = { user_id: 'bob', admin: false }
  const find = (view: string, usecase: string, viewer = admin) => world.table(snapshot, viewer, { view }).rows.find((entry) => entry.usecase === usecase)!
  const revision = () => world.table(snapshot, admin, { view: 'zone' }).revision

  const chat = find('zone', 'llm.chat')
  assert(chat.profile === 'balanced' && chat.profile_source === 'default' && !chat.profile_locked, 'the logical tree\'s profile')
  assert(find('zone', 'llm.plan').profile === 'quality_first' && find('zone', 'audio.tts').profile === 'latency_first', 'profiles of the default tree')
  assert(chat.model !== 'qwen2.5-coder-32b@local', 'balanced does not prefer the local model')

  world.set(snapshot, admin, { target: 'zone', usecase: 'llm.chat', profile: { value: 'local_first' }, revision: revision() })
  const local = find('self', 'llm.chat', bob)
  assert(local.profile === 'local_first' && local.profile_source === 'zone' && !local.profile_locked, 'every view shows the Zone profile')
  assert(local.model === 'qwen2.5-coder-32b@local' && local.model_source === 'default', 'local first prefers the local model on the default route')
  world.set(snapshot, bob, { target: 'user', usecase: 'llm.chat', model: 'gpt-5.1@openai-main', revision: 0 })
  assert(find('self', 'llm.chat', bob).model === 'gpt-5.1@openai-main', 'local first leaves a chosen model alone')

  world.set(snapshot, admin, { target: 'zone', usecase: 'llm.chat', profile: { value: 'strict_local', locked: true }, revision: revision() })
  const strict = find('self', 'llm.chat', bob)
  assert(strict.profile === 'strict_local' && strict.profile_locked === true, 'the lock is reported')
  assert(strict.model === 'qwen2.5-coder-32b@local' && strict.model_source === 'default', 'strict local drops the chosen cloud model')
  assert(strict.layers?.find((layer) => layer.layer === 'user')?.model_state === 'unsuitable', 'and marks it skipped')
  assert(find('self', 'embedding.multimodal', bob).profile === 'latency_first', 'other usecases keep theirs')

  const refused = (request: Parameters<MockUsecaseWorld['set']>[2], viewer = admin) => {
    try {
      world.set(snapshot, viewer, request)
    } catch (error) {
      return (error as Error).message
    }
    return ''
  }
  assert(refused({ target: 'user', usecase: 'llm.chat', profile: 'balanced', revision: 1 }, bob).includes('only the zone target'), 'not in a user layer')
  const group = world.createGroup(snapshot, admin, { name: 'Light' })
  assert(refused({ target: `group:${group.group_id}`, usecase: 'llm.chat', clear: ['profile'], revision: group.version }).includes('only the zone target'), 'not in a group')
  assert(refused({ target: 'zone', usecase: 'llm.chat', profile: 'balanced', revision: revision() }, bob).includes('administrator'), 'only an administrator')

  world.set(snapshot, admin, { target: 'zone', usecase: 'llm.chat', clear: ['profile'], revision: revision() })
  const cleared = find('zone', 'llm.chat')
  assert(cleared.profile === 'balanced' && cleared.profile_source === 'default' && !cleared.profile_locked, 'clearing restores the built-in profile')
})

function row(usecase: string, model: string | undefined, coverage: UsecaseRow['coverage'], extra: Partial<UsecaseRow> = {}): UsecaseRow {
  return { usecase, api_type: 'llm', model, on_unavailable: 'none', on_unavailable_source: 'default', profile: 'balanced', profile_source: 'default', coverage, ...extra }
}

function model(exact: string, driver: string, apiTypes: string[], capabilities: Partial<ModelMetadata['capabilities']> = {}): ModelMetadata {
  return {
    provider_model_id: exact.split('@')[0],
    exact_model: exact,
    model_driver: driver,
    api_types: apiTypes as ModelMetadata['api_types'],
    logical_mounts: [],
    capabilities: { streaming: true, tool_call: false, json_schema: false, web_search: false, vision: false, ...capabilities },
    attributes: { local: false, privacy: 'public_cloud', latency_class: 'normal', cost_class: 'medium' },
    pricing: {},
    health: { status: 'available', quota_state: 'normal' },
  }
}

Deno.test('coverage splits newly covered, changed, still uncovered essential and other usecases', () => {
  const summary = summarizeCoverage([
    { usecase: 'llm.chat', before_coverage: 'uncovered', after: 'a@x', after_coverage: 'covered', essential: true },
    { usecase: 'llm.plan', before: 'a@x', before_coverage: 'covered', after: 'b@y', after_coverage: 'covered', essential: true },
    { usecase: 'llm.code', before: 'a@x', before_coverage: 'covered', after: 'a@x', after_coverage: 'covered', essential: true },
    { usecase: 'llm.vision', before: 'f@x', before_coverage: 'fallback_llm', after: 'f@x', after_coverage: 'fallback_llm', essential: true },
    { usecase: 'llm.swift', before: 'f@x', before_coverage: 'fallback_llm', after: 'c@y', after_coverage: 'covered', essential: true },
    { usecase: 'video.generate', before_coverage: 'uncovered', after_coverage: 'uncovered', essential: true },
    { usecase: 'image.inpaint', before_coverage: 'uncovered', after_coverage: 'uncovered' },
    { usecase: 'rerank', before_coverage: 'uncovered', after: 'r@x', after_coverage: 'covered' },
  ])
  assert(summary.newlyCovered.map((change) => change.usecase).join() === 'llm.chat,llm.swift,rerank', 'fallback-served usecases that get a model are newly covered')
  assert(summary.changed.map((change) => change.usecase).join() === 'llm.plan', 'only a different covered model is a change')
  assert(summary.stillUncovered.map((change) => change.usecase).join() === 'llm.vision,video.generate', 'fallback LLM is not coverage; only essential usecases are warned about')
  assert(summary.optionalUncovered.map((change) => change.usecase).join() === 'image.inpaint', 'an optional usecase without a model is listed apart')
  assert(summary.unchanged === 1, 'unchanged counted')
})

Deno.test('impact lists usecases whose model or coverage changes without a Provider', () => {
  const impact = usecaseImpact(
    [row('llm.chat', 'a@x', 'covered'), row('llm.code', 'b@y', 'covered'), row('video.generate', 'v@x', 'covered'), row('llm.fallback', 'f@x', 'covered')],
    [row('llm.chat', 'c@z', 'covered'), row('llm.code', 'b@y', 'covered'), row('video.generate', undefined, 'uncovered', { essential: true }), row('llm.fallback', undefined, 'uncovered')],
  )
  assert(impact.length === 2, 'unchanged rows and the fallback LLM are left out')
  assert(impact[0].usecase === 'llm.chat' && impact[0].after === 'c@z' && !impact[0].essential, 'who takes over')
  assert(impact[1].usecase === 'video.generate' && impact[1].coverage === 'uncovered' && impact[1].essential === true, 'an essential usecase becomes uncovered')
})

Deno.test('model choices fit the API type and requirements, sorted by driver', () => {
  const models = [
    model('gpt@openai', 'openai', ['llm'], { tool_call: true, max_context_tokens: 200000 }),
    model('mini@openai', 'openai', ['llm'], { max_context_tokens: 8000 }),
    model('sonnet@claude', 'claude', ['llm'], { tool_call: true, max_context_tokens: 200000 }),
    model('embed@openai', 'openai', ['embedding.text']),
  ]
  assert(!modelFits(models[1], 'llm', { tool_call: true }), 'missing tool calls')
  assert(!modelFits(models[0], 'llm', { min_context_tokens: 300000 }), 'context too short')
  const choices = modelChoices(models, 'llm', { tool_call: true })
  assert(choices.map((choice) => choice.driver).join() === 'claude,openai', 'drivers sorted')
  assert(choices[1].variants[0].model.exact_model === 'gpt@openai', 'only fitting models')
})

Deno.test('the usecases one model can serve: its API type and the usecase\'s requirements; the fallback LLM has none', () => {
  const models = [model('coder@local', 'qwen', ['llm'], { tool_call: true, max_context_tokens: 128000 }), model('embed@local', 'qwen', ['embedding.text'])]
  const requirements = { 'llm.vision': { min_context_tokens: 300000 }, 'llm.fallback': { tool_call: true, min_context_tokens: 300000 } }
  const serves = (usecase: string, api_type: string, exact = 'coder@local') => modelServesUsecase(models, exact, { usecase, api_type }, requirements)
  assert(serves('llm.chat', 'llm'), 'an LLM usecase')
  assert(!serves('llm.vision', 'llm'), 'context too short')
  assert(!serves('embedding.text', 'embedding.text'), 'another API type')
  assert(serves('llm.fallback', 'llm'), 'the fallback LLM ignores requirements, as the picker does')
  assert(!serves('llm.chat', 'llm', 'gone@local'), 'a model AI Center does not list')
})

Deno.test('composing is offered the models the service allows for it, whatever the channel calls them', () => {
  const schema = { json_schema: true, max_context_tokens: 1000000 }
  const named = (exact: string, driver: string, origin?: string) => ({ ...model(exact, driver, ['llm'], schema), provider_actual_model_id: origin })
  const models = [
    named('deploy-7:reasoning-high@a', 'openai', 'gpt-6.3-astra'),
    named('deploy-7:reasoning-medium@a', 'openai', 'gpt-6.3-astra'),
    named('gpt-6.3-astra@old', 'openai', 'gpt-6-astra'),
    named('astra-healthcare@b', 'openai', 'gpt-6.3-astra-healthcare'),
    named('gpt-6.3-astra@custom', 'custom', 'gpt-6.3-astra'),
    named('opus@claude', 'claude', 'claude-opus-5-5'),
  ]
  const requirement = toUsecaseRequirement({ json_schema: true }, [{ model_driver_id: 'openai', origin_model_id: 'gpt-6.3-astra' }])
  const choices = modelChoices(models, 'llm', requirement)
  assert(choices.length === 1 && choices[0].name === 'deploy-7' && choices[0].variants.length === 2, 'only the standard Astra, at every level')
  assert(modelChoices(models, 'llm', toUsecaseRequirement({ json_schema: true })).length === 5, 'a usecase without a list takes any capable model')
  assert((USECASES as readonly string[]).includes('llm.compose') && !LLM_USECASES.includes('llm.compose'), 'the fallback LLM does not compose')

  const world = new MockUsecaseWorld(true)
  const snapshot = new MockDataStore('populated').getSnapshot()
  const admin = { user_id: 'alice', admin: true }
  const zone = () => world.table(snapshot, admin, { view: 'zone' })
  world.set(snapshot, admin, { target: 'zone', usecase: FALLBACK_LLM, enabled: true, revision: zone().revision })
  const compose = zone().rows.find((entry) => entry.usecase === 'llm.compose')!
  assert(compose.coverage === 'uncovered' && !compose.essential && !needsAttention(compose), 'uncovered with the fallback LLM on, and no alarm')
  let refused = ''
  try {
    world.set(snapshot, admin, { target: 'zone', usecase: 'llm.compose', model: 'gpt-5.1@openai-main', revision: zone().revision })
  } catch (error) {
    refused = (error as Error).message
  }
  assert(refused.includes('llm.compose'), 'another model cannot be set')
})

Deno.test('views write their own layer; attention covers essential rows without their own model and skipped layers', () => {
  assert(targetOfView('self') === 'user' && targetOfView('zone') === 'zone' && targetOfView('group:g1') === 'group:g1', 'targets')
  assert(targetOfView('app:aiworkspace') === null, 'an App view is read-only')
  assert(needsAttention(row('llm.vision', 'f@x', 'fallback_llm', { essential: true })), 'an essential usecase served by the fallback LLM')
  assert(needsAttention(row('video.generate', undefined, 'uncovered', { essential: true })), 'an essential usecase without a model')
  assert(!needsAttention(row('video.edit', undefined, 'uncovered')), 'an optional usecase may stay without a model')
  assert(needsAttention(row('video.edit', 'v@x', 'covered', { layers: [{ layer: 'user', model: 'gone@x', model_state: 'missing' }] })), 'a skipped layer model, essential or not')
  assert(needsAttention(row('llm.chat', 'a@x', 'covered', { essential: true, layers: [{ layer: 'user', model: 'gone@x', model_state: 'missing' }] })), 'a skipped layer model')
  assert(needsAttention(row('llm.old', undefined, 'uncovered', { removed: true, coverage_reason: 'usecase_removed' })), 'a removed usecase whose settings can be cleared')
  assert(!needsAttention(row('llm.chat', 'a@x', 'covered', { essential: true })), 'covered')
  assert(!needsAttention(row('llm.fallback', undefined, 'uncovered')), 'the fallback LLM row itself')
})

Deno.test('the home page warns only while an essential usecase has no model', () => {
  const optional = [row('llm.chat', 'a@x', 'covered', { essential: true }), row('image.inpaint', undefined, 'uncovered'), row('rerank', undefined, 'uncovered')]
  const calm = usecaseHealth([...optional, row('llm.fallback', undefined, 'uncovered'), row('llm.old', undefined, 'uncovered', { removed: true })])
  assert(calm.alarm === 'none' && calm.essentialUncovered === 0, 'optional usecases without a model raise no alarm')
  assert(calm.optionalUncovered === 2, 'they are still counted; removed rows and the fallback LLM are not')

  const fallback = usecaseHealth([...optional, row('llm.vision', 'f@x', 'fallback_llm', { essential: true })])
  assert(fallback.alarm === 'warning' && fallback.essentialUncovered === 1 && fallback.servedByFallback === 1, 'the fallback LLM serves the essential usecase')

  const missing = usecaseHealth([...optional, row('llm.vision', 'f@x', 'fallback_llm', { essential: true }), row('video.generate', undefined, 'uncovered', { essential: true })])
  assert(missing.alarm === 'error' && missing.essentialUncovered === 2 && missing.optionalUncovered === 2, 'an essential usecase without any model')
})

Deno.test('the mock table follows the default tree: its usecases in order, 19 of them essential', () => {
  const world = new MockUsecaseWorld(true)
  const snapshot = new MockDataStore('populated').getSnapshot()
  const table = world.table(snapshot, { user_id: 'alice', admin: true }, {})
  assert(table.rows.map((entry) => entry.usecase).join() === [...USECASES, 'llm.fallback'].join(), 'the usecases of the tree, then the fallback LLM')
  const essential = table.rows.filter((entry) => entry.essential).map((entry) => entry.usecase)
  assert(essential.length === 19, `19 essential usecases, got ${essential.length}`)
  for (const usecase of ['llm.write', 'llm.find', 'llm.research', 'llm.explore', 'llm.media', 'image.img2img', 'video.generate']) {
    assert(essential.includes(usecase), `${usecase} is essential`)
  }
  for (const usecase of ['decision', 'image.inpaint', 'audio.caption', 'audio.music', 'image.upscale', 'video.edit', 'llm.fallback']) {
    assert(!essential.includes(usecase), `${usecase} is not essential`)
  }
  const health = usecaseHealth(table.rows)
  assert(health.alarm === 'error' && health.essentialUncovered === 7 && health.optionalUncovered === 16, JSON.stringify(health))

  const coverage = world.coverage(snapshot, snapshot)
  assert(coverage.find((change) => change.usecase === 'video.generate')?.essential === true, 'the coverage preview marks essential usecases')
  assert(coverage.find((change) => change.usecase === 'video.edit')?.essential === undefined, 'and leaves the others unmarked')
})


Deno.test('only available reasoning SKUs for the same model, driver and provider share a model choice', () => {
  const inventory = [
    'gpt:reasoning-high@main', 'gpt:reasoning-none@main', 'gpt@main', 'gpt:reasoning-high@main',
    'gpt:reasoning-low@relay', 'gpt:fast@main', 'gpt:reasoning-custom@main',
    'gpt-high@main', 'org/gpt:reasoning-thinking@third',
  ].map((exact) => model(exact, 'openai', ['llm'], { tool_call: true }))
  inventory.push(model('gpt:reasoning-medium@main', 'openai', ['llm'], { tool_call: false }))
  inventory.push(model('gpt:reasoning-max@main', 'custom', ['llm'], { tool_call: true }))
  const choices = modelChoices(inventory, 'llm', { tool_call: true })
  const choice = (name: string, provider: string, driver = 'openai') =>
    choices.find((entry) => entry.name === name && entry.provider === provider && entry.driver === driver)
  assert(choice('gpt', 'main')?.variants.map((item) => item.level).join() === 'native,none,high', 'distinct native/off, sorted, deduplicated, filtered')
  assert(choice('gpt', 'relay')?.variants[0].model.exact_model === 'gpt:reasoning-low@relay', 'no fabricated native or cross-provider level')
  assert(choice('gpt', 'main', 'custom')?.variants.length === 1, 'drivers stay distinct')
  assert(choice('gpt:fast', 'main') && choice('gpt:reasoning-custom', 'main') && choice('gpt-high', 'main'), 'other SKUs and literal suffixes retain their identity')
  assert(choice('org/gpt', 'third')?.variants[0].level === 'thinking', 'qualified name with a toggle level')
})
