import { expect, test, type Page } from '@playwright/test'
import { readFileSync } from 'node:fs'
import { defaultRequest, fieldDefault, importRequest, PLAYGROUND_APIS, record, resourceUrl, taskResponse, validateRequest, type JsonObject, type PlaygroundField } from '../../src/app/ai-center/datamodel/playground'
import type { ApiType } from '../../src/app/ai-center/mock/types'
import { openFromAllApps } from './fixtures/desktop'

const apis = Object.keys(PLAYGROUND_APIS) as ApiType[]
const resource = { kind: 'url', url: 'https://example.com/input.png' }
function fillField(field: PlaygroundField): unknown {
  if (field.kind === 'resource') return resource
  if (field.kind === 'text') return 'sample'
  if (field.kind === 'object') return Object.fromEntries(field.fields!.filter((child) => child.required).map((child) => [child.key, fillField(child)]))
  if (field.kind === 'array') return [fillField(field.item!)]
  if (field.kind === 'union') {
    const variant = Object.keys(field.variants!)[0]
    return { type: variant, ...Object.fromEntries(field.variants![variant].filter((child) => child.required).map((child) => [child.key, fillField(child)])) }
  }
  if (field.kind === 'checks') return [field.options![0]]
  return fieldDefault(field)
}
function sample(api: ApiType): JsonObject {
  const params: JsonObject = { ...defaultRequest(api), exact_model: `${api}@test-provider`, ...Object.fromEntries(PLAYGROUND_APIS[api].fields.filter((field) => field.required).map((field) => [field.key, fillField(field)])) }
  if (api === 'embedding.multimodal') params.items = [{ id: 'item-1', text: 'hello' }]
  if (api === 'rerank') params.documents = [{ id: 'doc-1', text: 'hello' }]
  if (api === 'video.generate') params.prompt = 'sample'
  return params
}

async function serviceFixture(page: Page, mode = 'success') {
  await page.route('**/src/app/ai-center/api/resourceImport.ts*', route => route.fulfill({ contentType: 'application/javascript', body: `
    export async function importPlaygroundResource(file, signal, progress) {
      progress?.(50);
      if (globalThis.deferResourceImport) await new Promise((resolve, reject) => {
        globalThis.resumeFileRead = resolve;
        signal.addEventListener('abort', () => reject(new Error('Import cancelled')), { once: true });
      });
      return 'cyfile:' + 'a'.repeat(64);
    }
  ` }));
  await page.route('**/src/api/aicc_playground.ts*', (route) => route.fulfill({ contentType: 'application/javascript', body: `
    import { mockPlaygroundResponse } from '/src/app/ai-center/mock/playground.ts';
    let polls = 0;
    let listAttempts = 0;
    let cancelled = false;
    export async function listPlaygroundModels() {
      if (${JSON.stringify(mode)} === 'loadError' && listAttempts++ === 0) throw new Error('offline');
      if (${JSON.stringify(mode)} === 'empty') return [];
      return ${JSON.stringify(apis.map((api) => ({ exact_model: `${api}@test-provider`, provider: 'test-provider', api_types: [api] })))};
    }
    export async function invokePlayground(api, params) {
      globalThis.playgroundLastRequest = {api, params};
      if (${JSON.stringify(mode)} === 'rpcError') throw Object.assign(new Error('provider timeout'), {code: 'timeout'});
      if (${JSON.stringify(mode)} === 'invalid') return {status: 'running', detail: 'missing task_id'};
      if (['async', 'cancel', 'pollError', 'failed'].includes(${JSON.stringify(mode)})) return {status: 'running', task_id: 'task-42', provider_task_ref: 'provider-42'};
      return mockPlaygroundResponse(api, params);
    }
    export async function getPlaygroundTask(taskId) {
      if (${JSON.stringify(mode)} === 'pollError' && polls++ === 0) throw new Error('temporarily offline');
      if (${JSON.stringify(mode)} === 'cancel' && !cancelled || ${JSON.stringify(mode)} === 'async' && polls++ === 0) return {task_id: taskId, phase: 'Running', progress: {events: [{type: 'delta', text: 'partial output'}]}};
      if (cancelled) return {task_id: taskId, phase: 'Terminal', outcome: 'Canceled'};
      if (${JSON.stringify(mode)} === 'failed') return {task_id: taskId, phase: 'Terminal', outcome: 'Failed', error: {code: 'provider_error', message: 'Unsupported model', detail: {provider_code: '404'}}};
      return {task_id: taskId, phase: 'Terminal', outcome: 'Succeeded', result: {result: {output: {value: {message: {role: 'assistant', content: [{type: 'text', text: 'Async completed'}]}, finish_reason: 'stop'}, usage: {total_tokens: 42}, cost: {amount: 0.02, currency: 'USD'}, artifacts: []}}}};
    }
    export async function cancelPlaygroundTask(taskId) {cancelled = true; return {task_id: taskId, accepted: true};}
  ` }))
}
async function openPlayground(page: Page, chinese = false) {
  await page.addInitScript((locale) => localStorage.setItem('buckyos.prototype.locale.v1', locale), chinese ? 'zh-CN' : 'en')
  await page.goto('/?aiccScenario=populated')
  const phone = (page.viewportSize()?.width ?? 1280) < 768
  await openFromAllApps(page, 'ai-center')
  // A phone's pages are tabs in the title row's second row.
  await page.getByRole(phone ? 'tab' : 'button', { name: chinese ? '测试台' : 'Playground', exact: true }).click()
}
async function llmInput(page: Page) {
  await page.getByRole('combobox', { name: 'Exact model', exact: true }).selectOption('llm@test-provider')
  await page.getByRole('textbox', { name: 'messages[0].content[0].text', exact: true }).fill('Hello')
}

test('canonical API coverage, task request wrappers, identifier cleanup and resource validation', () => {
  const rust = readFileSync('../../kernel/buckyos-api/src/aicc_client.rs', 'utf8')
  const aiMethods = rust.slice(rust.indexOf('pub fn is_ai_method'), rust.indexOf('pub fn is_aicc_core_method'))
  const methods = [...rust.matchAll(/pub const (\w+): &str = "([^"]+)";/g)].filter((match) => new RegExp(`\\b${match[1]}\\b`).test(aiMethods)).map((match) => match[2])
  expect(Object.values(PLAYGROUND_APIS).map((api) => api.method).sort()).toEqual(methods.sort())
  for (const api of apis) {
    const params = sample(api)
    expect(validateRequest(api, params), api).toEqual([])
    const fullTask = { name: `AICC ${PLAYGROUND_APIS[api].method}`, input: { request: { version: 1, request: { ...params, idempotency_key: 'old', trace_id: 'old-trace', task_options: { parent_id: 'old-parent' }, session_id: 'keep-session', extra: { retained: true } } } } }
    const imported = importRequest(JSON.stringify(fullTask), 'llm')
    expect(imported.api).toBe(api)
    expect(imported.params).toEqual({ ...params, session_id: 'keep-session', extra: { retained: true } })
    expect(imported.removed).toEqual(['idempotency_key', 'trace_id', 'task_options'])
    expect(importRequest(JSON.stringify({ method: PLAYGROUND_APIS[api].method, params }), 'llm').params).toEqual(params)
    expect(importRequest(JSON.stringify(params), api).api).toBe(api)
  }
  expect(validateRequest('llm', { ...sample('llm'), messages: [{ role: 'user', content: [{ type: '__proto__' }] }] })).toContainEqual({ path: 'messages[0].content[0]', code: 'invalid' })
  expect(() => importRequest('{broken', 'llm')).toThrow()
  const protectedInput = { ...sample('llm'), task_options: { parent_id: 'previous', omit_input: true } }
  const imported = importRequest(JSON.stringify(protectedInput), 'llm')
  expect(imported.params.task_options).toEqual({ omit_input: true })
  expect(imported.removed).toEqual(['task_options.parent_id'])
  expect(() => importRequest(JSON.stringify({ ...protectedInput, task_options: { omit_input: 'true' } }), 'llm')).toThrow('invalidImport')
  expect(() => importRequest(JSON.stringify({ method: 'provider.delete', params: sample('llm') }), 'llm')).toThrow('unsupportedApi')
  expect(validateRequest('image.inpaint', { ...sample('image.inpaint'), mask: { kind: 'url', url: 'javascript:alert(1)' } })).toContainEqual({ path: 'mask', code: 'resource' })
  expect(validateRequest('audio.asr', { ...sample('audio.asr'), audio: { kind: 'base64', mime: 'audio/wav', data_base64: 'broken!' } })).toContainEqual({ path: 'audio', code: 'resource' })
  expect(validateRequest('llm', { ...sample('llm'), temperature: 3, max_output_tokens: -1 })).toHaveLength(2)
  expect(validateRequest('decision', { ...sample('decision'), execution_mode: 'stream' })).toContainEqual({ path: 'execution_mode', code: 'invalid' })
  const mixedDecision = { exact_model: 'decision@test-provider', state: { context: ['structured state'] }, questions: [
    { type: 'choice', id: 'choice-1', instructions: { rule: 'Choose' }, options: [{ id: 'yes', description: null }, { id: 'no', description: ['No'] }] },
    { type: 'score', id: 'score-1', instructions: 'Rate', levels: [{ description: 'Low' }, ['High']] },
    { type: 'boolean', id: 'bool-1', instructions: 'Check', criteria: { true: { condition: 'yes' }, false: ['no'] } },
  ] }
  expect(validateRequest('decision', mixedDecision)).toEqual([])
  expect(importRequest(JSON.stringify({ method: 'decision.evaluate', params: mixedDecision }), 'llm').params).toEqual(mixedDecision)
  expect(validateRequest('decision', { ...mixedDecision, questions: [mixedDecision.questions[0], mixedDecision.questions[0]] })).toContainEqual({ path: 'questions', code: 'invalid' })
  expect(resourceUrl({ kind: 'url', url: 'javascript:alert(1)' })).toBeUndefined()
  expect(resourceUrl({ kind: 'base64', mime: 'text/html', data_base64: 'PGgxPng8L2gxPg==' })).toBeUndefined()
  expect(resourceUrl({ kind: 'base64', mime: 'image/png', data_base64: 'aGk=' })).toBe('data:image/png;base64,aGk=')
  const result = taskResponse({ task_id: 'id', phase: 'Terminal', outcome: 'Succeeded', result: { result: { output: { value: { text: 'done' }, usage: { total_tokens: 8 }, cost: { amount: 0.1, currency: 'USD' } } } } }, { status: 'running', route_trace: { final_model: 'm@p' } })
  expect(result).toMatchObject({ status: 'succeeded', text: 'done', usage: { total_tokens: 8 }, cost: { amount: 0.1 }, route_trace: { final_model: 'm@p' } })
  expect(taskResponse({ phase: 'Terminal', outcome: 'Canceled' }, {}).status).toBe('cancelled')
})

test('video.generate conditions follow the server rules and results show each video with its metadata', async ({ page }) => {
  const keyframe = { type: 'keyframe', id: 'first', position: 'start', resource }
  const base = { ...sample('video.generate'), prompt: '@{first} comes alive', conditions: [keyframe] }
  expect(validateRequest('video.generate', base)).toEqual([])
  expect(validateRequest('video.generate', { ...base, prompt: '', conditions: [] })).toContainEqual({ path: 'prompt', code: 'required' })
  expect(validateRequest('video.generate', { ...base, prompt: '@{ghost} walks' })).toContainEqual({ path: 'prompt', code: 'invalid' })
  expect(validateRequest('video.generate', { ...base, prompt: 'mail a@@{b}' })).toEqual([])
  expect(validateRequest('video.generate', { ...base, conditions: [keyframe, { ...keyframe, id: 'FIRST', position: 'end' }] })).toContainEqual({ path: 'conditions[1].id', code: 'invalid' })
  expect(validateRequest('video.generate', { ...base, conditions: [keyframe, { ...keyframe, id: 'again' }] })).toContainEqual({ path: 'conditions[1].position', code: 'invalid' })
  expect(validateRequest('video.generate', { ...base, conditions: [{ type: 'reference_audio', id: 'voice', resource, time_range: { start_seconds: 3, end_seconds: 1 } }] })).toContainEqual({ path: 'conditions[0].time_range', code: 'range' })
  expect(validateRequest('video.generate', { ...base, output: { size: { short_edge: 720, width: 1280 } } })).toContainEqual({ path: 'output.size', code: 'invalid' })

  await serviceFixture(page)
  await openPlayground(page)
  await page.getByRole('checkbox', { name: 'Advanced mode / import request JSON' }).check()
  await page.getByRole('textbox', { name: 'Request JSON to import' }).fill(JSON.stringify({ method: 'video.generate', params: { ...base, output: { duration_seconds: 6, audio: 'none' } } }))
  await page.getByRole('button', { name: 'Extract parameters', exact: true }).click()
  await page.getByRole('button', { name: 'Run request', exact: true }).click()
  const result = page.getByRole('region', { name: 'Call result' })
  await expect(result).toContainText('Succeeded')
  await expect(result).toContainText('videos.0.resource')
  await expect(result.locator('details').filter({ hasText: 'Videos and their metadata' })).toContainText('"deviations"')
})

test('all API forms import and submit canonical parameters without losing extensions', async ({ page }) => {
  test.setTimeout(90000)
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await serviceFixture(page)
  await openPlayground(page)
  await page.getByRole('checkbox', { name: 'Advanced mode / import request JSON' }).check()
  for (const api of apis) {
    const params = { ...sample(api), session_id: 'session-keep', task_options: { omit_input: true } }
    const source = { ...params, task_options: { ...params.task_options, parent_id: 'old-parent' } }
    await page.getByRole('textbox', { name: 'Request JSON to import' }).fill(JSON.stringify({ method: PLAYGROUND_APIS[api].method, params: source }))
    await page.getByRole('button', { name: 'Extract parameters', exact: true }).click()
    await expect(page.getByRole('combobox', { name: 'API type', exact: true })).toHaveValue(api)
    await page.getByRole('button', { name: 'Run request', exact: true }).click()
    await expect(page.getByRole('region', { name: 'Call result' })).toContainText('Succeeded')
    const submitted = await page.evaluate(() => (globalThis as unknown as { playgroundLastRequest: unknown }).playgroundLastRequest)
    expect(submitted).toEqual({ api, params })
  }
  expect(errors).toEqual([])
})

test('default mock runtime uses connected provider inventory', async ({ page }) => {
  await openPlayground(page)
  const model = page.getByRole('combobox', { name: 'Exact model', exact: true })
  await expect(model.locator('option')).not.toHaveCount(1)
  await model.selectOption({ index: 1 })
  await page.getByRole('textbox', { name: 'messages[0].content[0].text', exact: true }).fill('Hello')
  await page.getByRole('button', { name: 'Run request', exact: true }).click()
  await expect(page.getByRole('region', { name: 'Call result' })).toContainText('Succeeded')
})

test('internet search checkbox submits explicit opt-in and round-trips imported requests', async ({ page }) => {
  await serviceFixture(page)
  await openPlayground(page)
  await llmInput(page)
  const search = page.getByRole('checkbox', { name: 'Enable internet search', exact: true })
  await expect(search).toBeVisible()
  await expect(search).not.toBeChecked()
  await search.check()
  await page.getByRole('button', { name: 'Run request', exact: true }).click()
  await expect(page.getByRole('region', { name: 'Call result' })).toContainText('Succeeded')
  const submitted = () => page.evaluate(() => (globalThis as unknown as { playgroundLastRequest: { params: JsonObject } }).playgroundLastRequest.params)
  expect(await submitted()).toMatchObject({ exact_model: 'llm@test-provider', web_search: true })
  await search.uncheck()
  await page.getByRole('button', { name: 'Run request', exact: true }).click()
  await expect.poll(submitted).toMatchObject({ web_search: false })
  await page.getByRole('checkbox', { name: 'Advanced mode / import request JSON' }).check()
  await page.getByRole('textbox', { name: 'Request JSON to import' }).fill(JSON.stringify({ method: 'chat.completions.create', params: { ...sample('llm'), web_search: true } }))
  await page.getByRole('button', { name: 'Extract parameters', exact: true }).click()
  await expect(search).toBeChecked()
  await page.getByRole('combobox', { name: 'API type', exact: true }).selectOption('decision')
  await expect(search).toHaveCount(0)
})

test('internet search checkbox is localized', async ({ page }) => {
  await serviceFixture(page)
  await openPlayground(page, true)
  await expect(page.getByRole('checkbox', { name: '启用联网搜索', exact: true })).toBeVisible()
})

test('guided chat, validation, navigation persistence and full result details', async ({ page }, testInfo) => {
  await serviceFixture(page)
  await openPlayground(page)
  await page.getByRole('combobox', { name: 'Exact model', exact: true }).selectOption('llm@test-provider')
  await page.getByRole('button', { name: 'Run request', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('messages[0].content[0].text')
  await llmInput(page)
  await page.getByRole('checkbox', { name: 'Enable temperature', exact: true }).check()
  await page.getByRole('spinbutton', { name: 'temperature', exact: true }).fill('0.5')
  await page.getByRole('button', { name: 'Run request', exact: true }).click()
  await expect(page.getByRole('region', { name: 'Call result' })).toContainText('Mock response')
  await expect(page.getByRole('region', { name: 'Call result' })).toContainText('total_tokens')
  await page.getByRole('button', { name: 'Models', exact: true }).click()
  await page.getByRole('button', { name: 'Playground', exact: true }).click()
  await expect(page.getByRole('textbox', { name: 'messages[0].content[0].text', exact: true })).toHaveValue('Hello')
  await page.getByText('Full response JSON', { exact: true }).click()
  await expect(page.locator('details').filter({ hasText: 'Full response JSON' })).toContainText('route_trace')
  await page.getByRole('heading', { name: 'Playground', exact: true }).scrollIntoViewIfNeeded()
  await page.screenshot({ path: testInfo.outputPath('playground-desktop.png') })
})

test('URL, data URL and file input, plus invalid import leaves the form intact', async ({ page }) => {
  await serviceFixture(page)
  await openPlayground(page)
  await page.getByRole('combobox', { name: 'API type', exact: true }).selectOption('image.inpaint')
  await page.getByRole('combobox', { name: 'Exact model', exact: true }).selectOption('image.inpaint@test-provider')
  await page.getByRole('textbox', { name: 'image URL', exact: true }).fill('https://example.com/photo.png')
  await page.getByRole('combobox', { name: 'mask Input mode', exact: true }).selectOption('base64')
  await page.getByRole('textbox', { name: 'mask Base64', exact: true }).fill('data:image/png;base64,aGk=')
  await page.getByRole('textbox', { name: 'prompt', exact: true }).fill('Change the background')
  await page.getByRole('button', { name: 'Run request', exact: true }).click()
  await expect(page.getByRole('region', { name: 'Call result' })).toContainText('Succeeded')
  await page.getByRole('combobox', { name: 'image Input mode', exact: true }).selectOption('file')
  await page.getByLabel('image Choose file', { exact: true }).setInputFiles({ name: 'image.png', mimeType: 'image/png', buffer: Buffer.from('image bytes') })
  await expect(page.getByText('Importing file…', { exact: false })).toBeHidden()
  await page.getByRole('button', { name: 'Run request', exact: true }).click()
  await expect(page.getByRole('region', { name: 'Call result' })).toContainText('Succeeded')
  const submitted = await page.evaluate(() => (globalThis as unknown as { playgroundLastRequest: { params: JsonObject } }).playgroundLastRequest.params)
  expect(submitted.image).toEqual({ kind: 'named_object', obj_id: 'cyfile:' + 'a'.repeat(64) })
  expect(submitted.mask).toEqual({ kind: 'base64', mime: 'image/png', data_base64: 'aGk=' })
  await page.getByRole('checkbox', { name: 'Advanced mode / import request JSON' }).check()
  await page.getByRole('textbox', { name: 'Request JSON to import' }).fill('{bad')
  await page.getByRole('button', { name: 'Extract parameters', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('Enter valid JSON')
  await expect(page.getByRole('textbox', { name: 'prompt', exact: true })).toHaveValue('Change the background')
})

for (const mode of ['async', 'pollError', 'cancel', 'failed', 'rpcError', 'invalid']) {
  test(`call lifecycle: ${mode}`, async ({ page }) => {
    await serviceFixture(page, mode)
    await openPlayground(page)
    await llmInput(page)
    await page.getByRole('button', { name: 'Run request', exact: true }).click()
    if (mode === 'pollError') {
      await expect(page.getByRole('alert')).toContainText('does not mean the Provider call failed')
      await page.getByRole('button', { name: 'Resume task monitoring', exact: true }).click()
    }
    if (mode === 'cancel') {
      await page.getByRole('button', { name: 'Cancel task', exact: true }).click()
      await expect(page.getByRole('region', { name: 'Call result' })).toContainText('Cancelled')
    } else if (mode === 'failed') {
      await expect(page.getByRole('region', { name: 'Call result' })).toContainText('Failed')
      await expect(page.getByRole('alert')).toContainText('provider_code')
    } else if (mode === 'rpcError') await expect(page.getByRole('alert')).toContainText('provider timeout')
    else if (mode === 'invalid') await expect(page.getByRole('alert')).toContainText('unexpected response')
    else {
      await expect(page.getByRole('region', { name: 'Call result' })).toContainText('Async completed')
      await expect(page.getByRole('region', { name: 'Call result' })).toContainText('42')
      await expect(page.getByRole('link', { name: 'Open in Task Center: task-42', exact: true })).toHaveAttribute('href', '/taskcenter?taskid=task-42')
    }
    await expect(page.getByRole('button', { name: 'Run request', exact: true })).toBeEnabled()
  })
}

test('empty models and model-load retry', async ({ page }) => {
  await serviceFixture(page, 'loadError')
  await openPlayground(page)
  await expect(page.getByRole('alert')).toContainText('Could not load models')
  await page.getByRole('button', { name: 'Retry', exact: true }).click()
  await expect(page.getByRole('combobox', { name: 'Exact model', exact: true }).locator('option')).toHaveCount(2)
  await page.unroute('**/src/api/aicc_playground.ts*')
  await serviceFixture(page, 'empty')
  await page.reload()
  await openFromAllApps(page, 'ai-center')
  await page.getByRole('button', { name: 'Playground', exact: true }).click()
  await expect(page.getByText('No connected model supports', { exact: false })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Run request', exact: true })).toBeDisabled()
})

test.describe('touch viewport', () => {
  test.use({ hasTouch: true })

test('mobile Chinese page fits the viewport', async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 375, height: 812 })
  await serviceFixture(page)
  await openPlayground(page, true)
  await page.getByRole('combobox', { name: '精确模型', exact: true }).selectOption('llm@test-provider')
  await page.getByRole('textbox', { name: 'messages[0].content[0].text', exact: true }).fill('你好')
  await page.getByRole('button', { name: '发起调用', exact: true }).click()
  await expect(page.getByRole('region', { name: '调用结果' })).toContainText('调用成功')
  const main = page.locator('main').filter({ has: page.getByRole('heading', { name: '测试台', exact: true }) }).last()
  expect(await main.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
  await page.screenshot({ path: testInfo.outputPath('playground-mobile.png') })
})

})

test('Task Center retains original AICC input alongside a terminal result', async ({ page }) => {
  await page.goto('/?aiccScenario=populated')
  const mapped = await page.evaluate(async () => {
    const path = '/src/api/task_mgr.ts'
    const { toTaskCenterTask } = await import(path)
    return toTaskCenterTask({ summary: { task_id: 'finished', root_id: 'finished', creator: {app_id: 'desktop', user_id: 'alice'}, schema_id: 'aicc.compute/v1', name: 'AICC chat.completions.create', phase: 'Terminal', outcome: 'Succeeded', created_at: 100, updated_at: 200 }, detail: { input: { request: { request: { exact_model: 'm@p', messages: [{ role: 'user', content: [{ type: 'text', text: 'Original input' }] }] } } }, result: { result: { output: { value: { text: 'Completed answer' } } } } } })
  })
  expect(mapped.aiccRequest.method).toBe('chat.completions.create')
  expect(mapped.aiccRequest.params.messages[0].content[0].text).toBe('Original input')
  expect(record(mapped.payload)).toHaveProperty('result')
})

test('Task Center distinguishes sensitive inputs from oversized requests and never offers to copy them', async ({ page }) => {
  await page.route(/\/src\/api\/task_mgr_mock\.ts(?!\?base)/, route => route.fulfill({ contentType: 'application/javascript', body: `
    export { TaskCenterMockStore } from '/src/api/task_mgr_mock.ts?base'
    export async function mockAiccTask(taskId) {
      const { toTaskCenterTask } = await import('/src/api/task_mgr.ts')
      const request = taskId === 'sensitive'
        ? { request_summary: { reason: 'sensitive', bytes: 90, fingerprint: 'safe-id', params: { prompt: 'hidden' } },
            trace_id: 'private-trace', request: { prompt: 'private-input' } }
        : { request_summary: { bytes: 300000, fingerprint: 'large-id' }, trace_id: 'large-trace' }
      return toTaskCenterTask({
        summary: { task_id: taskId, root_id: taskId, creator: { app_id: 'desktop', user_id: 'alice' },
          schema_id: 'aicc.compute/v1', name: 'AICC chat.completions.create', phase: 'Running', created_at: 100, updated_at: 200 },
        detail: { input: { request } },
      })
    }
  ` }))
  const detail = page.getByTestId('task-detail')
  await page.goto('/taskcenter?taskid=sensitive')
  await expect(detail).toContainText('For privacy')
  await expect(detail).toContainText('safe-id')
  await expect(detail).not.toContainText(/too large|private-input|private-trace|hidden/)
  await expect(detail.getByRole('button', { name: 'Copy request for Playground' })).toHaveCount(0)
  await page.goto('/taskcenter?taskid=large')
  await expect(detail).toContainText('too large')
  await expect(detail).toContainText('large-trace')
})

test('file completion preserves recent edits and cannot overwrite another API form', async ({ page }) => {
  await serviceFixture(page)
  await openPlayground(page)
  await page.evaluate(() => { (globalThis as unknown as { deferResourceImport: boolean }).deferResourceImport = true })
  await page.getByRole('combobox', { name: 'API type', exact: true }).selectOption('image.inpaint')
  await page.getByRole('combobox', { name: 'image Input mode', exact: true }).selectOption('file')
  const file = { name: 'image.png', mimeType: 'image/png', buffer: Buffer.from('image') }
  await page.getByLabel('image Choose file', { exact: true }).setInputFiles(file)
  await expect(page.getByText('Importing file…', { exact: false })).toBeVisible()
  await page.getByRole('textbox', { name: 'prompt', exact: true }).fill('Latest prompt')
  await page.evaluate(() => (globalThis as unknown as { resumeFileRead: () => void }).resumeFileRead())
  await expect(page.getByText('Importing file…', { exact: false })).toBeHidden()
  await expect(page.getByRole('textbox', { name: 'prompt', exact: true })).toHaveValue('Latest prompt')
  await page.getByLabel('image Choose file', { exact: true }).setInputFiles({ ...file, name: 'next.png' })
  await expect(page.getByText('Importing file…', { exact: false })).toBeVisible()
  await page.getByRole('combobox', { name: 'API type', exact: true }).selectOption('audio.tts')
  await page.getByRole('textbox', { name: 'text', exact: true }).fill('Keep this text')
  await page.evaluate(() => (globalThis as unknown as { resumeFileRead: () => void }).resumeFileRead())
  await page.getByText('Request preview', { exact: true }).click()
  await expect(page.getByRole('textbox', { name: 'text', exact: true })).toHaveValue('Keep this text')
  await expect(page.locator('details').filter({ hasText: 'Request preview' })).not.toContainText('data_base64')
})
