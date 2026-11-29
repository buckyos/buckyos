import {
  applyModelRuleEdits, bindingChoice, bindingChoices, bindingLabel, createCustomRulesDraft, defaultRuleBinding, disabledRuleModels, setRuleModelEnabled, modelRuleDraft, paginateRuleModels,
  parseProviderRulesFile, providerProtocolClients, providerRulesFile, previewRules, ruleClients, ruleObject, rulesJson, toProviderRuleOptions, ruleModelDefinition, replaceScopedRequestRules, validateRuleEditor,
} from '../../src/api/custom_provider_rules.ts'

function assert(value: unknown, message: string): asserts value {
  if (!value) throw new Error(message)
}

Deno.test('model edits round-trip all categories and preserve unrelated rules', () => {
  const base = createCustomRulesDraft({ instance_rules: { policy_region: 'unknown' } })
  const resolved = { local: { rule: { request_rules: [{ remove: ['/temperature'] }] } } }
  const changed = applyModelRuleEdits(base, { local: {
    alias: 'openai/gpt-6-astra', routes: 'llm.chat, llm.reason, llm.chat',
    operations: '{"llm":"chat.completions"}', variants: '[]',
  } }, resolved)
  const parsed = parseProviderRulesFile(rulesJson(providerRulesFile(changed)), base)
  const row = modelRuleDraft(parsed, 'local')
  assert(row.alias === 'openai/gpt-6-astra', 'alias must survive')
  assert(row.routes === 'llm.chat, llm.reason', 'tasks must be explicit and deduplicated')
  assert(row.variants === '[]', 'empty variants must override inherited variants')
  assert(row.pricing === 'null', 'rules carry no price')
  assert(!('model_pricing' in ruleObject(parsed.instance_rules.catalog)), 'a saved catalog never carries model_pricing')
  const exact = (ruleObject(parsed.instance_rules.catalog).models as Record<string, unknown>[])[0]
  assert(JSON.stringify(exact.request_rules) === '[{"remove":["/temperature"]}]', 'editing operations must preserve request rules')
  assert(parsed.instance_rules.policy_region === 'unknown', 'unrelated instance rules must remain')
  assert(JSON.stringify(ruleObject(base.instance_rules.catalog).models) === '[]', 'original document must remain unchanged')
})

Deno.test('deleting aliases removes inherited mappings from the instance catalog', () => {
  const file = createCustomRulesDraft({ provider_rules_id: 'selected-preset', rules_catalog: {
    ...ruleObject(createCustomRulesDraft({}).instance_rules.catalog),
    model_driver_overrides: { local: 'openai/gpt-6-astra' },
  } })
  const changed = applyModelRuleEdits(file, { local: { alias: '' } }, {})
  assert(modelRuleDraft(changed, 'local').alias === '', 'deleted aliases must not reappear')
})

Deno.test('import rejects secrets, malformed versions and invalid task lists', () => {
  const cases = [
    (file: Record<string, unknown>) => { file.api_key = 'secret' },
    (file: Record<string, unknown>) => { file.format = 'buckyos.aicc.custom-provider-rules' },
    (file: Record<string, unknown>) => { file.schema_version = 99 },
    // Catalogs no longer carry `revision_seq`; AICC refuses unknown fields.
    (file: Record<string, unknown>) => { file.revision_seq = 1 },
    (file: Record<string, unknown>) => { file.credentials = {} },
    (file: Record<string, unknown>) => { file.server_default_routes = { local: ['image.txt2img'] } },
    (file: Record<string, unknown>) => { file.models = {} },
  ]
  for (const change of cases) {
    const file = providerRulesFile(createCustomRulesDraft({}))
    change(file)
    let rejected = false
    try { parseProviderRulesFile(rulesJson(file)) } catch { rejected = true }
    assert(rejected, 'invalid imports must be rejected before mutation')
  }
})

Deno.test('pagination orders enabled models first, searches case-insensitively and clamps pages', () => {
  const result = paginateRuleModels(['z-model', 'A-model', 'b-model', 'A-model'], ['A-model'], 'MODEL', 0, 2)
  assert(JSON.stringify(result.models) === '["b-model","z-model"]', 'enabled models must come first')
  assert(result.total === 3 && result.pages === 2, 'duplicate IDs must not become duplicate rows')
  assert(paginateRuleModels(['x'], [], 'missing', 10, 20).page === 0, 'empty searches must clamp the page')
})

Deno.test('pagination scales without per-model RPC calls', () => {
  for (const size of [1, 10, 1000, 10000]) {
    const ids = Array.from({ length: size }, (_, i) => `model-${String(i).padStart(5, '0')}`)
    const start = performance.now()
    const result = paginateRuleModels(ids, ids.slice(0, 3), '', 69, 20)
    assert(result.models.length <= 20 && result.total === size, 'only one page is rendered')
    console.log(`${size} models: ${(performance.now() - start).toFixed(2)} ms; no RPC calls`)
  }
})

Deno.test('a saved instance catalog takes precedence over an unavailable runtime preset', () => {
  const saved = ruleObject(createCustomRulesDraft({}).instance_rules.catalog)
  saved.model_variants = { local: [] }
  const file = createCustomRulesDraft({
    instance_rules: { catalog: saved },
    rules_catalog: { ...saved, model_variants: {} },
  })
  assert(modelRuleDraft(file, 'local').variants === '[]', 'disabled or unloaded instances must retain their saved rules')
})


Deno.test('enabling a model overrides inherited exclusions without discarding its protocol rules', () => {
  const file = createCustomRulesDraft({})
  const resolved = { local: { rule: { exclude: true, operations: { llm: 'responses.create' } } } }
  assert(disabledRuleModels(file, resolved).includes('local'), 'inherited exclusions must be shown')
  const enabled = setRuleModelEnabled(file, 'local', true, resolved)
  assert(!disabledRuleModels(enabled, resolved).includes('local'), 'explicit enable must override inherited exclusions')
  assert(modelRuleDraft(enabled, 'local').operations.includes('responses.create'), 'protocol mappings must survive enabling')
  const disabled = setRuleModelEnabled(enabled, 'local', false, resolved)
  assert(disabledRuleModels(disabled, resolved).includes('local'), 'explicit disable must survive')
})

Deno.test('custom rules are populated from the instance inventory without unbound preset prices', () => {
  const builtin = ruleObject(createCustomRulesDraft({}).instance_rules.catalog)
  builtin.models = [{ id: 'unrelated-gemini', operations: { llm: 'interactions.create' } }]
  const actual = {
    'gemini-4-argon': {
      operations: { llm: 'interactions.background' },
      variants: [{ model_driver: 'gemini', variant: 'reasoning-low', match: '*', provider_options: { generation_config: { thinking_level: 'low' } } }],
      pricing: null,
    },
    'priced-by-instance': {
      operations: { llm: 'interactions.create' },
      variants: [],
      pricing: { currency: 'USD', input_token: 0.0000003 },
    },
  }
  const file = createCustomRulesDraft({ rules_catalog: builtin, resolved_model_rules: actual })
  const row = modelRuleDraft(file, 'gemini-4-argon', actual['gemini-4-argon'])
  assert(row.operations === '{}', 'adapter defaults must not become explicit operation mappings')
  assert(row.pricing === 'null', 'missing instance prices must remain empty')
  assert(JSON.parse(modelRuleDraft(file, 'priced-by-instance', actual['priced-by-instance']).pricing).input_token === 0.0000003, 'the instance discovery price must remain visible')
  const models = ruleObject(file.instance_rules.catalog).models as Record<string, unknown>[]
  assert(models.length === 0, 'unbound built-in models and automatic mappings must not enter the configuration')
  const saved = parseProviderRulesFile(rulesJson(providerRulesFile(applyModelRuleEdits(file, {}, actual))), file)
  assert(modelRuleDraft(saved, 'gemini-4-argon').pricing === 'null', 'a no-op save must not add built-in prices')
})

Deno.test('an explicitly selected preset remains an instance rule source', () => {
  const preset = ruleObject(createCustomRulesDraft({}).instance_rules.catalog)
  preset.models = [{ id: 'configured-model', operations: { llm: 'responses.create' } }]
  const file = createCustomRulesDraft({ provider_rules_id: 'chosen-provider', rules_catalog: preset })
  assert(modelRuleDraft(file, 'configured-model').operations === '{\n  "llm": "responses.create"\n}', 'explicitly bound rules must remain editable')
})

Deno.test('imported rules with static prices are rejected like the AICC schema rejects them', () => {
  const catalog = ruleObject(createCustomRulesDraft({}).instance_rules.catalog)
  catalog.model_pricing = [{ id: 'm', pricing: { currency: 'USD', input_token: 0.000001 } }]
  let failed = false
  try { parseProviderRulesFile(rulesJson(catalog)) } catch { failed = true }
  assert(failed, 'model_pricing is not a Provider rules field')
})

function editorOptions() {
  return toProviderRuleOptions({
    revision: 1, vendors: [{ id: 'gemini', revision: 1, specs: [], models: [{
      id: 'local-model', providers: [], metadata: {
        api_types: ['llm', 'image.txt2img'],
        llm: { spec: 'gemini', effort: 'native', default_effort: 'native', supported_efforts: ['native', 'low', 'high'], stability: 'stable' },
      },
    }] }],
  }, [
    { path: 'llm', kind: 'task', api_type: 'llm' },
    { path: 'llm.chat', kind: 'task', api_type: 'llm' },
    { path: 'llm.spec', kind: 'spec', api_type: 'llm' },
    { path: 'llm.family', kind: 'family', api_type: 'llm' },
    { path: 'image.generate', kind: 'task', api_type: 'image.txt2img' },
  ], [{
    protocol_adapter_id: 'gemini-interactions',
    default_operations: { llm: 'interactions.background' },
    operations: [{ operation_id: 'interactions.create', api_types: ['llm'] }, { operation_id: 'interactions.background', api_types: ['llm'] }],
  }])
}

Deno.test('structured editor choices use model metadata, finite LLM tasks and adapter bindings', () => {
  const options = editorOptions()
  assert(JSON.stringify(options.tasks) === '["llm.chat"]', 'only LLM tasks are valid choices')
  assert(options.models[0].efforts.join(',') === 'native,low,high', 'efforts must come from model metadata')
  assert(options.adapters[0].defaults.llm === 'interactions.background', 'adapter defaults must come from the server')
  const file = createCustomRulesDraft({})
  const row = modelRuleDraft(file, 'endpoint')
  row.alias = 'gemini/local-model'
  assert(ruleModelDefinition('endpoint', row, {}, options)?.apiTypes.includes('llm'), 'the selected built-in model must drive API choices')
  const edits = { endpoint: { alias: row.alias, routes: 'llm.chat', operations: '{}', variants: '[]' } }
  const saved = applyModelRuleEdits(file, edits, {})
  validateRuleEditor(saved, edits, {}, options, ['gemini-interactions'])
  assert(modelRuleDraft(saved, 'endpoint').operations === '{}', 'using a default must not create an operation override')
  for (const invalid of [
    { ...edits.endpoint, routes: 'llm.spec' },
    { ...edits.endpoint, operations: '{"llm":"images.generate"}' },
    { ...edits.endpoint, variants: '[{"model_driver":"gemini","variant":"reasoning-max","match":"*","provider_options":{}}]' },
  ]) {
    let rejected = false
    try { const data = { endpoint: invalid }; validateRuleEditor(applyModelRuleEdits(file, data, {}), data, {}, options, ['gemini-interactions']) } catch { rejected = true }
    assert(rejected, 'unsupported tasks, operations and efforts must be rejected')
  }
})

Deno.test('per-API request rule editing preserves global rules and other API scopes', () => {
  const source = rulesJson([
    { remove: ['/temperature'] },
    { when: { api_type: ['llm', 'image.txt2img'], operation: 'interactions.create' }, set: { shared: true } },
    { when: { api_type: 'audio.tts' }, defaults: { voice: 'a' } },
  ])
  const updated = JSON.parse(replaceScopedRequestRules(source, 'llm', [{ set: { stream: true } }]))
  assert(updated[0].remove[0] === '/temperature', 'global rules must remain')
  assert(updated[1].when.api_type.join(',') === 'image.txt2img', 'other scopes of a shared rule must remain')
  assert(updated[2].when.api_type === 'audio.tts', 'unrelated API rules must remain')
  assert(updated[3].when.api_type[0] === 'llm' && updated[3].set.stream, 'updated rules must be scoped to the selected API')
})

Deno.test('effort configuration distinguishes an explicit empty object from an unsupported effort', () => {
  const options = editorOptions()
  const file = createCustomRulesDraft({})
  const edits = { endpoint: {
    alias: 'gemini/local-model',
    variants: '[{"model_driver":"gemini","variant":"reasoning-low","match":{"provider_model_id":"endpoint"},"provider_options":{}}]',
    effort_options: { low: '{}' },
    scoped_request_rules: { llm: '[{"remove":["/temperature"]}]' },
  } }
  const changed = applyModelRuleEdits(file, edits, {})
  validateRuleEditor(changed, edits, {}, options, ['gemini-interactions'])
  const variants = JSON.parse(modelRuleDraft(changed, 'endpoint').variants)
  assert(variants.length === 1 && Object.keys(variants[0].provider_options).length === 0, 'an explicit empty provider_options mapping must remain enabled')
  const disabled = applyModelRuleEdits(changed, { endpoint: { variants: '[]', effort_options: { low: '{' } } }, {})
  assert(modelRuleDraft(disabled, 'endpoint').variants === '[]', 'disabled effort drafts must not be saved or cause JSON errors')
})

Deno.test('provider JSON export uses the existing catalog schema and round-trips exclusions and tasks', () => {
  const base = createCustomRulesDraft({ provider_rules_id: 'chosen', instance_rules: { policy_region: 'unknown', exclude_models: ['hidden'] } })
  const edited = applyModelRuleEdits(base, { local: { alias: 'claude/claude-opus-5-5', routes: 'llm.chat' } }, {})
  const file = providerRulesFile(edited)
  assert(file.format === 'buckyos.aicc.provider-rules-catalog', 'must use the .provider.json format')
  assert(!('instance_rules' in file) && !('provider_rules_id' in file) && !('policy_region' in file), 'instance settings must stay outside the file')
  assert(ruleObject(file.server_default_routes).local instanceof Array, 'tasks must be part of the provider catalog')
  const imported = parseProviderRulesFile(rulesJson(file), base)
  assert(imported.instance_rules.policy_region === 'unknown' && imported.provider_rules_id === 'chosen', 'import must retain instance settings')
  assert(disabledRuleModels(imported, {}).includes('hidden'), 'excluded models must survive as model rules')
  assert(modelRuleDraft(imported, 'local').routes === 'llm.chat', 'task lists must survive')
  assert(JSON.stringify(providerRulesFile(imported)) === JSON.stringify(file), 'export/import must preserve the catalog')
  const fromCatalog = createCustomRulesDraft({ instance_rules: { catalog: file, server_default_routes: {} } })
  assert(modelRuleDraft(fromCatalog, 'local').routes === 'llm.chat', 'catalog tasks must populate the editor without an instance override')
  const cleared = applyModelRuleEdits(fromCatalog, { local: { routes: '' } }, {})
  assert(!('local' in ruleObject(providerRulesFile(cleared).server_default_routes)), 'clearing a task list must remove catalog mappings')
})

Deno.test('existing builtin provider JSON files can be imported without an envelope', async () => {
  const directory = new URL('../../../aicc/driver_metadata/providers/', import.meta.url)
  let count = 0
  for await (const entry of Deno.readDir(directory)) {
    if (!entry.name.endsWith('.provider.json')) continue
    const source = await Deno.readTextFile(new URL(entry.name, directory))
    const draft = parseProviderRulesFile(source)
    const original = JSON.parse(source)
    const roundTrip = providerRulesFile(draft)
    assert(roundTrip.provider_profile_id === original.provider_profile_id, entry.name)
    for (const [key, value] of Object.entries(original)) {
      assert(JSON.stringify(roundTrip[key]) === JSON.stringify(value), `${entry.name}: ${key} changed its value or structure`)
    }
    assert(!('server_default_routes' in roundTrip) || 'server_default_routes' in original, 'absent task settings must not add a new field')
    assert(JSON.stringify(providerRulesFile(draft).variants ?? []) === JSON.stringify(original.variants ?? []), `${entry.name}: variants must be preserved without renaming`)
    assert(!('model_variants' in providerRulesFile(draft)), 'provider files must use variants only')
    count++
  }
  assert(count > 0, 'must verify real provider files')
})

Deno.test('per-model effort edits export standard variants without changing other model scopes', () => {
  const base = createCustomRulesDraft({})
  const catalog = ruleObject(base.instance_rules.catalog)
  catalog.variants = [
    { model_driver: 'openai', variant: 'reasoning-low', match: { origin_model_id: ['gpt-6-sol', 'gpt-6-luna'], variant: 'reasoning-low' }, provider_options: { reasoning: { effort: 'low' } } },
    { model_driver: 'openai', variant: 'reasoning-high', match: { provider_model_id: ['first', 'second'], variant: 'reasoning-high' }, provider_options: { reasoning: { effort: 'high' } } },
  ]
  const changed = applyModelRuleEdits(base, { first: { variants: '[{"model_driver":"openai","variant":"reasoning-low","match":{"provider_model_id":"first"},"provider_options":{}}]' } }, {})
  const file = providerRulesFile(changed)
  assert(!('model_variants' in file), 'export must not contain the invented field')
  const variants = file.variants as Record<string, unknown>[]
  assert(JSON.stringify(ruleObject(variants[0].match).provider_model_id) === '{"not":["first"]}', 'shared rules must exclude only the edited endpoint')
  assert(JSON.stringify(ruleObject(variants[1].match).provider_model_id) === '["second"]', 'other endpoint bindings must remain')
  assert(ruleObject(variants[2].match).provider_model_id === 'first', 'edited effort must be scoped by the existing match syntax')
  const imported = parseProviderRulesFile(rulesJson(file))
  assert(JSON.parse(modelRuleDraft(imported, 'first').variants).length === 1, 'standard variants must round-trip')
  const disabled = providerRulesFile(applyModelRuleEdits(imported, { first: { variants: '[]' } }, {}))
  assert((disabled.variants as Record<string, unknown>[]).length === 2, 'removing an effort must not leave a matching duplicate')
  const invalid = { ...file, model_variants: {} }
  let rejected = false
  try { parseProviderRulesFile(rulesJson(invalid)) } catch { rejected = true }
  assert(rejected, 'the file importer must reject the nonstandard field')
})

function clientOptions() {
  return toProviderRuleOptions({
    revision: 1, vendors: [{ id: 'openai', revision: 1, specs: [], models: [{
      id: 'gpt-image', providers: [], metadata: { api_types: ['llm', 'image.txt2img'] },
    }] }],
  }, [], [
    { protocol_adapter_id: 'openai-responses', default_operations: { llm: 'responses.create' },
      operations: [{ operation_id: 'responses.create', api_types: ['llm'] }] },
    { protocol_adapter_id: 'openai-images', default_operations: { 'image.txt2img': 'images.generate' },
      operations: [{ operation_id: 'images.generate', api_types: ['image.txt2img'] }] },
  ])
}

Deno.test('qualified bindings and the rule-level client round-trip through the rules file', () => {
  const options = clientOptions()
  const clients = ['openai-responses', 'openai-images']
  const file = createCustomRulesDraft({})
  const edits = { local: { alias: 'openai/gpt-image', protocol_adapter_id: 'openai-images', operations: '{"llm":"openai-responses/responses.create","image.txt2img":"images.generate"}' } }
  const changed = applyModelRuleEdits(file, edits, {})
  validateRuleEditor(changed, edits, {}, options, clients)
  const exported = providerRulesFile(changed)
  assert(exported.schema_revision === 2, 'naming a client requires schema revision 2')
  const rule = (exported.models as Record<string, unknown>[]).find((item) => item.id === 'local')!
  assert(rule.protocol_adapter_id === 'openai-images', 'the rule-level client must be written')
  assert(ruleObject(rule.operations).llm === 'openai-responses/responses.create', 'qualified bindings must be written unchanged')
  const imported = parseProviderRulesFile(rulesJson(exported), file)
  const row = modelRuleDraft(imported, 'local')
  assert(row.protocol_adapter_id === 'openai-images' && row.operations.includes('openai-responses/responses.create'), 'the client and bindings must survive import')
  const cleared = providerRulesFile(applyModelRuleEdits(imported, { local: { protocol_adapter_id: '' } }, {}))
  const kept = (cleared.models as Record<string, unknown>[]).find((item) => item.id === 'local')!
  assert(!('protocol_adapter_id' in kept) && ruleObject(kept.operations).llm === 'openai-responses/responses.create', 'clearing the client must keep the other fields')
  assert(providerRulesFile(createCustomRulesDraft({})).schema_revision === 1, 'files that name no client keep their revision')
  for (const invalid of [
    { ...edits.local, protocol_adapter_id: 'claude-messages' },
    { ...edits.local, operations: '{"image.txt2img":"openai-responses/images.generate"}' },
    { ...edits.local, protocol_adapter_id: '', operations: '{"image.txt2img":"images.generate"}' },
  ]) {
    let rejected = false
    try { const data = { local: invalid }; validateRuleEditor(applyModelRuleEdits(file, data, {}), data, {}, options, clients) } catch { rejected = true }
    assert(rejected, 'clients outside the instance and operations of the wrong client must be rejected')
  }
})

Deno.test('bindings display as client and operation and choices span the client set', () => {
  assert(bindingLabel('openai-images/images.generate') === 'openai-images · images.generate', 'qualified bindings show the client')
  assert(bindingLabel('responses.create') === 'responses.create', 'bare bindings have no client part')
  const clients = ruleClients(clientOptions(), ['openai-responses', 'openai-images', 'missing'], 'openai-responses')
  assert(clients.map((client) => client.id).join() === 'openai-responses,openai-images', 'unknown clients are skipped')
  assert(JSON.stringify(bindingChoices(clients, 'openai-responses', 'image.txt2img')) === '["openai-images/images.generate"]', 'other clients are qualified')
  assert(bindingChoice('openai-responses/responses.create', 'openai-responses') === 'responses.create', 'the primary client is bare')
  const row = modelRuleDraft(createCustomRulesDraft({}), 'local')
  assert(defaultRuleBinding(row, {}, clients, 'openai-responses', 'image.txt2img') === 'openai-images/images.generate', 'defaults come from the client set')
  const resolved = { operations: { 'image.txt2img': 'openai-images/images.generate', llm: 'openai-responses/responses.create' } }
  assert(defaultRuleBinding(row, resolved, clients, 'openai-responses', 'llm') === 'openai-responses/responses.create', 'the server binding is the default')
})

Deno.test('provider client sets follow the catalog for Known Providers and the family for custom ones', () => {
  const catalog = {
    providers: [{ provider_profile_id: 'glm', protocol_adapter_id: 'legacy-openai-chat-completions', extra_protocol_adapters: ['openai-embeddings', 'glm-video'] }],
    protocol_families: [
      { protocol_family_id: 'openai', protocol_adapter_id: 'openai-responses', display_name: 'OpenAI Responses' },
      { protocol_family_id: 'openai', protocol_adapter_id: 'openai-images', display_name: 'OpenAI Images' },
      { protocol_family_id: 'openai', protocol_adapter_id: 'openai-chat-completions', display_name: 'OpenAI Chat Completions' },
      { protocol_family_id: 'claude', protocol_adapter_id: 'claude-messages', display_name: 'Claude' },
    ],
  } as unknown as Parameters<typeof providerProtocolClients>[1]
  assert(providerProtocolClients({ provider_profile_id: 'glm', protocol_adapter_id: 'legacy-openai-chat-completions' }, catalog).join() === 'legacy-openai-chat-completions,openai-embeddings,glm-video', 'Known Providers list their declared clients in order')
  assert(providerProtocolClients({ provider_profile_id: 'custom', protocol_adapter_id: 'openai-responses' }, catalog).join() === 'openai-responses,openai-chat-completions,openai-images', 'custom instances add the selectable clients of their family')
  assert(providerProtocolClients({ provider_profile_id: 'custom', protocol_adapter_id: 'claude-messages' }, null).join() === 'claude-messages', 'without a catalog only the default client is known')
})
