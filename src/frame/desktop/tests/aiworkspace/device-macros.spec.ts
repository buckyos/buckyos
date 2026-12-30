import { createHash } from 'node:crypto'
import type { Page } from '@playwright/test'
import { CommandAgent } from './commandAgent'
import { core, expect, mainMenu, openCanvas, openWorkspacePage, test, type Api } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'

const text = (field_id: string, name: string) => ({ field_id, name, type: 'text' })
const body = (command: typeof system, args: object) => `
export default async function main(aiws) {
  aiws.declare({ inputs: { tasks: ['编号', '标题', '状态'] }, params, commands, confirm, exclusive })
  const response = await aiws.buckyos.command(${JSON.stringify(command.id)}, ${JSON.stringify({ resource: command.resource, ...args })})
  const version = response.version ?? response.sha ?? response.html_url ?? response.state
  aiws.result.rows('tasks', 'tasks', [{ 编号: aiws.request.params.todo, 状态: version ? '完成' : '失败' }], { key: ['编号'], fields: ['编号', '状态'], title: '任务' })
  aiws.result.text('report', version, { title: '报告' })
}
`
const system = { id: 'system.info', resource: 'zone', max_calls: 1, version: 1 }
const task = { id: 'task.get', resource: 'transcode', max_calls: 1, version: 1 }
function manifest(confirm: boolean) {
  const fields = [text('no', '编号'), text('title', '标题'), text('state', '状态')]
  return {
    inputs: { tasks: { entity_id: 'tasks', type_id: 'buckyos.table-source', fields } },
    results: { tasks: { type: 'table_rows', input: 'tasks', fields: [fields[0], fields[2]] }, report: { type: 'richtext' } },
    params: confirm ? { todo: { type: 'record', input: 'tasks', show: ['标题', '状态'], title: '任务' } } : { todo: { type: 'id', default: 't1' } },
    commands: [system],
    confirm, exclusive: confirm ? 'todo' : null,
  }
}

async function programFor(api: Api, workspace_id: string, confirm: boolean, commands = [system], args = {}) {
  const m = { ...manifest(confirm), commands }
  if (!confirm) delete (m as { exclusive?: unknown }).exclusive
  const source = `const params = ${JSON.stringify(m.params)}\nconst commands = ${JSON.stringify(m.commands)}\nconst confirm = ${confirm}\nconst exclusive = ${JSON.stringify(m.exclusive ?? null)}\n${body(commands[0], args)}`
  const uploaded = await api.uploadAsset(ALICE, workspace_id, new TextEncoder().encode(source))
  const sha = (value: string) => createHash('sha256').update(value).digest('hex')
  const digest = sha(core().canonical_json(JSON.stringify({ source: sha(source), manifest: m })))
  return { language: 'js', api_version: 4, source: uploaded.object_id, digest, manifest: m, produces: ['tasks', 'report'], size: Buffer.byteLength(source) }
}

async function workspace(api: Api, title: string, confirm = true, command = system, args = {}) {
  const ws = await api.rpc(ALICE, 'ws.create', { title }) as { workspace_id: string; epoch: string }
  const row = (id: string, name: string) => ({ record_id: id, values: { no: id, title: name, state: '待开发' } })
  const done = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'sf-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 's', payload: { kind: 'folder', system: 'surface_content', surface_id: 'sf', title: '看板' } },
    { op: 'entity.create', entity_id: 'sf', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 's', name: '看板', payload: { kind: 'surface', layout: { mode: 'free' }, title: '看板', content_folder_id: 'sf-content' } },
    { op: 'entity.create', entity_id: 'tasks', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'a', name: '任务', payload: { fields: [text('no', '编号'), text('title', '标题'), text('state', '状态')] } },
    { op: 'table.insert_records', source_id: 'tasks', records: [row('t1', '登录'), row('t2', '注销')] },
    { op: 'entity.create', entity_id: 'w', type_id: 'buckyos.wish', parent_id: 'sf-content', order_key: 'w', name: '查看状态', payload: {
      title: '查看状态', prompt: '读取系统版本', executor: 'xllm', output_mode: 'overwrite', output: { container_id: 'sf-content', surface_id: 'sf', name: '结果' },
      inputs: [{ name: 'tasks', entity_id: 'tasks', selector: { kind: 'entity' }, version: { mode: 'follow' } }],
      analysis: { schema_version: 'wish.analysis.v3', status: 'ready', prompt: '读取系统版本', context_prompt: '查看状态', output_contract: { results: [{ name: 'tasks', type: 'table_rows', target: 'tasks' }, { name: 'report', type: 'richtext', title: '报告' }] }, checks: [], blockers: [], warnings: [] },
      program: await programFor(api, ws.workspace_id, confirm, [command], args) } },
    { op: 'entity.create', entity_id: 'cell-w', type_id: 'buckyos.cell', parent_id: 'sf', order_key: 'd', placement: { x: 0, y: 0, w: 520, h: 420 }, payload: { view: { type: 'wish' }, source_ref: { entity_id: 'w' } } },
  ])
  expect(done.status, JSON.stringify(done)).toBe('accepted')
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: '/', allow: ['read'] }] })
  return ws
}

async function publish(api: Api, { workspace_id }: { workspace_id: string }, subjects = ['bob'], schedule = false) {
  const data = await api.rpc(ALICE, 'macro.commands', { workspace_id })
  expect(data.ok, JSON.stringify(data)).toBe(true)
  const agent = data.agents[0].agent_id
  const saved = await api.rpc(ALICE, 'macro.grant', { workspace_id, revision: data.revision, grants: [{ ...system, agent, binding: {}, schedule }] })
  expect(saved.ok, JSON.stringify(saved)).toBe(true)
  const result = await api.rpc(ALICE, 'macro.publish', { workspace_id, wish_id: 'w', agent, revision: saved.revision, open: true, subjects })
  expect(result.release?.state, JSON.stringify(result)).toBe('open')
}

const runs = async (api: Api, ws: { workspace_id: string }) => (await api.rpc(ALICE, 'proc.list', { workspace_id: ws.workspace_id, wish_id: 'w', limit: 50 })).runs.length as number
const stateOf = async (api: Api, ws: { workspace_id: string }, record: string) => (await api.cell(ALICE, ws.workspace_id, 'tasks', record, 'state')).value
const card = (page: Page) => page.getByTestId('aiws-wish-card-w')
const dialog = (page: Page) => page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-run"]')

async function shot(page: Page, name: string) {
  if (process.env.AIWS_SHOTS) await page.screenshot({ path: `${process.env.AIWS_SHOTS}/${name}.png` })
}

let agent: CommandAgent
test.beforeEach(async ({ api }) => { agent = await new CommandAgent(api).listen() })
test.afterEach(async () => { await agent.close() })

test('the owner approves a command, tries the draft without writing anything, then opens it to one member', async ({ page, api }) => {
  const ws = await workspace(api, `device publish ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await card(page).getByTestId('aiws-wish-tab-macro').click()
  const section = card(page).getByTestId('aiws-device-macro')
  await expect(section).toHaveAttribute('data-runner', 'owner')
  await expect(section).toHaveAttribute('data-version', '')
  await section.getByTestId('aiws-device-open-publish').click()
  const form = page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-publish"]')
  await expect(form.getByTestId('aiws-device-publish')).toBeDisabled()
  await form.getByTestId('aiws-open-grants').click()
  const grant = page.getByTestId('aiws-grant')
  await expect(grant).toContainText('system.info')
  await grant.getByRole('checkbox').check()
  await expect(grant.getByTestId('aiws-grant-calls')).toHaveValue('1')
  await expect(grant.getByTestId('aiws-grant-schedule')).not.toBeChecked()
  await page.getByTestId('aiws-grants-save').click()
  await expect(form.getByTestId('aiws-device-publish')).toBeEnabled()
  await shot(page, 'publish')
  await form.getByTestId('aiws-device-trial').click()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(dialog(page).getByTestId('aiws-device-run')).toHaveAttribute('data-state', 'succeeded', { timeout: 30_000 })
  await expect(dialog(page).getByTestId('aiws-device-trial-results')).toContainText('完成')
  expect(await stateOf(api, ws, 't1')).toBe('待开发')
  await dialog(page).getByTestId('aiws-device-run-done').click()

  await form.getByTestId('aiws-device-add-runner').selectOption('bob')
  await form.getByTestId('aiws-device-add-runner-ok').click()
  await expect(form.locator('[data-testid="aiws-device-runner"][data-subject="bob"]')).toBeVisible()
  await form.getByTestId('aiws-device-publish').click()
  await expect(form).toHaveCount(0)
  await card(page).getByTestId('aiws-wish-tab-macro').click()
  await expect(section).toHaveAttribute('data-version', /\d+/)
  await expect(section.getByTestId('aiws-device-runners')).toContainText('bob')
  const got = await api.rpc(ALICE, 'macro.get', { workspace_id: ws.workspace_id, wish_id: 'w' })
  expect(got.runners).toEqual(['bob'])
  expect(got.release.state).toBe('open')
})

test('workspace settings aggregate commands, preserve other grants and let only the owner change the scope', async ({ page, api }) => {
  const ws = await workspace(api, `command grants ${Date.now()}`)
  const { workspace_id } = ws
  await publish(api, ws)
  const { content } = await api.rpc(ALICE, 'doc.read', { workspace_id, entity_id: 'w' })
  const { title, prompt, executor, output_mode, output, inputs, analysis } = content.payload
  const program = await programFor(api, workspace_id, true, [system, task])
  const done = await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: 'w2', type_id: 'buckyos.wish', parent_id: 'sf-content', order_key: 'x', name: '转码进度', payload: { title, prompt, executor, output_mode, output, inputs, analysis, program } }])
  expect(done.status, JSON.stringify(done)).toBe('accepted')
  await openCanvas(page, ALICE, workspace_id)
  await mainMenu(page, 'aiws-menu-workspace', 'aiws-menu-commands')
  const shared = page.locator('[data-testid="aiws-grant"][data-command="system.info"]')
  await expect(shared.locator('[data-wish-id]')).toHaveCount(2)
  await expect(shared.locator('[data-execution="service"]')).toBeVisible()
  const media = page.locator('[data-testid="aiws-grant"][data-command="task.get"]')
  await media.getByRole('checkbox').check()
  await media.locator('[data-field="task_id"]').fill('transcode-1')
  await media.locator('[data-field="children"]').fill('part-1\npart-2')
  await page.getByTestId('aiws-grants-save').click()
  await expect(media).toHaveCount(0)
  const saved = await api.rpc(ALICE, 'macro.commands', { workspace_id })
  expect(saved.grants).toHaveLength(2)
  expect(saved.grants).toContainEqual(expect.objectContaining({ ...task, binding: { task_id: 'transcode-1', children: ['part-1', 'part-2'] } }))
  expect((await api.rpc(BOB, 'macro.grant', { workspace_id, revision: saved.revision, grants: [] })).error.sub_code).toBe('OWNER_ONLY')
  expect((await api.rpc(ALICE, 'macro.commands', { workspace_id })).revision).toBe(saved.revision)
  expect(agent.starts).toHaveLength(0)
})

test('a device grant requires valid structured arguments and a fresh account confirmation after edits', async ({ page, api }) => {
  const run = { id: 'external.run', version: 1, resource: 'dev', max_calls: 1 }
  const { workspace_id } = await workspace(api, `external grant ${Date.now()}`, false, run, { task: 'check' })
  await openCanvas(page, ALICE, workspace_id)
  await mainMenu(page, 'aiws-menu-workspace', 'aiws-menu-commands')
  const grant = page.locator('[data-testid="aiws-grant"][data-command="external.run"]')
  await expect(grant.locator('[data-execution="device"]')).toBeVisible()
  await grant.getByRole('checkbox').check()
  const field = (key: string) => grant.locator(`[data-field="${key}"]`)
  const argv = ['check', { param: 'task', type: 'id' }]
  const binding = {
    account: 'builder', uid: 1001, runtime_id: 'dev', profile_id: 'exec-dev', executor_id: 'dev-01',
    root: '/home/builder', cwd: 'work', program: '/opt/check', argv, env: { LANG: 'C' }, timeout_ms: 30000, max_output_bytes: 4096,
  }
  for (const [key, value] of Object.entries(binding)) {
    await field(key).fill(typeof value === 'string' ? value : JSON.stringify(value))
  }
  const confirm = grant.getByTestId('aiws-confirm-device')
  await confirm.check()
  await field('argv').fill('{')
  await expect(confirm).not.toBeChecked()
  expect(await field('argv').evaluate((e: HTMLTextAreaElement) => e.checkValidity())).toBe(false)
  await field('argv').fill(JSON.stringify(argv))
  await confirm.check()
  await page.getByTestId('aiws-grants-save').click()
  await expect(grant).toHaveCount(0)
  const saved = await api.rpc(ALICE, 'macro.commands', { workspace_id })
  expect(saved.grants).toEqual([expect.objectContaining({ ...run, binding })])
  expect(agent.starts).toHaveLength(0)
})

test('the owner sees both process streams and their own limits after a nonzero exit', async ({ page, api }) => {
  const run = { id: 'external.run', version: 1, resource: 'project', max_calls: 1 }
  const { workspace_id } = await workspace(api, `external process ${Date.now()}`, true, run)
  const settings = await api.rpc(ALICE, 'macro.commands', { workspace_id })
  const binding = {
    account: 'builder', uid: 1001, runtime_id: 'dev', profile_id: 'exec-dev', executor_id: 'dev-01',
    root: '/home/builder', cwd: 'work', program: '/opt/check', argv: [], env: {}, timeout_ms: 30000, max_output_bytes: 12,
  }
  const grants = [{ ...run, binding, agent: settings.agents[0].agent_id, schedule: false }]
  const saved = await api.rpc(ALICE, 'macro.grant', { workspace_id, grants, revision: settings.revision })
  expect(saved.ok, JSON.stringify(saved)).toBe(true)
  const published = await api.rpc(ALICE, 'macro.publish', { workspace_id, wish_id: 'w', open: true, subjects: ['bob'] })
  expect(published.release?.state, JSON.stringify(published)).toBe('open')
  agent.fixture = { id: run.id, args: {}, result: {
    state: 'exited', exit_code: 17, signal: null, stdout: 'ok', stderr: 'error detail',
    stdout_truncated: false, stderr_truncated: true, truncated: true, duration_ms: 424,
  } }
  await openCanvas(page, ALICE, workspace_id)
  await card(page).getByTestId('aiws-wish-run').click()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  await dialog(page).getByTestId('aiws-device-confirm').click()
  const progress = dialog(page).getByTestId('aiws-device-run')
  await expect(progress).toHaveAttribute('data-state', 'succeeded', { timeout: 30_000 })
  const step = progress.getByTestId('aiws-device-step')
  await expect(step).toHaveAttribute('data-state', 'done')
  await expect(step).toContainText('进程已退出')
  await expect(step).toContainText('退出码 17')
  await expect(step).toContainText('test-store')
  expect(agent.commands).toHaveLength(1)
  await expect(step).toContainText(agent.commands[0])
  await step.locator('summary').click()
  await expect(step.locator('[data-stream="stdout"]')).toHaveText('ok')
  await expect(step.locator('[data-stream="stderr"]')).toHaveText('error detail')
  await expect(step.locator('details .aiws-warning')).toHaveCount(1)
  await expect(step.locator('details div').filter({ hasText: 'stderr' })).toContainText('已截到上限')
  const member = await api.rpc(BOB, 'proc.get', { workspace_id, run_id: await progress.getAttribute('data-run-id') })
  expect(JSON.stringify(member)).not.toContain('error detail')
  expect(JSON.stringify(member)).not.toContain('test-store')
})

test('C04 one member may verify a shared project but only the delivery macro may write to it', async ({ api }) => {
  test.slow()
  const repo = 'acme/releases'
  const verify = { id: 'github.snapshot', version: 1, resource: 'project', max_calls: 1 }
  const deliver = { ...verify, id: 'github.issue' }
  const check = { repo, base: 'main' }
  const issue = { repo, title: 'Release', body: 'Verified', key: 'release-1', links: [] }
  const binding = { runtime_id: 'rt_test', profile_id: 'test', executor_id: 'executor-test', account: 'worker', isolated: false, repos: [repo] }
  const ws = await workspace(api, `permissions ${Date.now()}`, true, verify, check)
  const other = await workspace(api, `independent ${Date.now()}`, true, verify, check)
  const { workspace_id } = ws
  const { content } = await api.rpc(ALICE, 'doc.read', { workspace_id, entity_id: 'w' })
  const { prompt, executor, output_mode, output, inputs, analysis } = content.payload
  const program = await programFor(api, workspace_id, true, [deliver], issue)
  const created = await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: 'delivery', type_id: 'buckyos.wish', parent_id: 'sf-content', order_key: 'z', name: '交付', payload: { title: '交付', prompt, executor, output_mode, output, inputs, analysis, program } }])
  expect(created.status, JSON.stringify(created)).toBe('accepted')

  const approve = async (workspace_id: string, commands: typeof verify[]) => {
    const settings = await api.rpc(ALICE, 'macro.commands', { workspace_id })
    const grants = commands.map((need) => ({ ...need, binding, agent: settings.agents[0].agent_id, schedule: false }))
    const saved = await api.rpc(ALICE, 'macro.grant', { workspace_id, grants, revision: settings.revision })
    expect(saved.ok, JSON.stringify(saved)).toBe(true)
  }
  const open = async (workspace_id: string, wish_id: string, subjects: string[]) => {
    const saved = await api.rpc(ALICE, 'macro.publish', { workspace_id, wish_id, open: true, subjects })
    expect(saved.release?.state, JSON.stringify(saved)).toBe('open')
  }
  await approve(workspace_id, [verify, deliver])
  await approve(other.workspace_id, [verify])
  await open(workspace_id, 'w', ['bob'])
  await open(workspace_id, 'delivery', [])
  await open(other.workspace_id, 'w', ['bob'])
  const prepare = (token: string, workspace_id: string, wish_id: string) => api.rpc(token, 'macro.prepare', { workspace_id, wish_id, params: { todo: 't1' } })
  expect((await prepare(BOB, workspace_id, 'delivery')).error.sub_code).toBe('NOT_RUNNER')
  expect(agent.starts).toHaveLength(0)

  const run = async (token: string, workspace_id: string, wish_id: string) => {
    const preview = await prepare(token, workspace_id, wish_id)
    expect(preview.ready, JSON.stringify(preview)).toBe(true)
    const write = wish_id === 'delivery'
    agent.fixture = write
      ? { id: deliver.id, args: issue, result: { number: 1, html_url: 'https://github.com/acme/releases/issues/1' } }
      : { id: verify.id, args: check, result: { sha: 'a'.repeat(40), tree: [], readme: '' }, denied: { id: deliver.id, args: issue } }
    const started = await api.rpc(token, 'proc.start', { workspace_id, program: 'wish.xllm@1', params: { wish_id, stage: 'run', execution: { mode: 'delegated', confirm_token: preview.confirm_token } }, idempotency_key: 'c04-' + wish_id })
    expect(started.run_id, JSON.stringify(started)).toBeTruthy()
    const inspect = () => api.rpc(ALICE, 'proc.get', { workspace_id, run_id: started.run_id })
    await expect.poll(async () => (await inspect()).state, { timeout: 30_000 }).toMatch(/^(succeeded|failed|interrupted)$/)
    const finished = await inspect()
    expect(finished.state, JSON.stringify(finished.error)).toBe('succeeded')
    expect(finished.steps).toEqual([expect.objectContaining({ action: write ? deliver.id : verify.id, state: 'done', target: 'project' })])
  }
  await run(BOB, workspace_id, 'w')
  expect(agent.denials).toEqual(['COMMAND_DENIED'])
  expect(agent.commands).toHaveLength(1)
  await run(ALICE, workspace_id, 'delivery')
  expect(agent.commands).toHaveLength(2)
  await approve(workspace_id, [verify])
  expect((await prepare(ALICE, workspace_id, 'delivery')).error.sub_code).toBe('GRANT_REVOKED')
  expect((await prepare(BOB, workspace_id, 'w')).ready).toBe(true)
  await approve(workspace_id, [])
  expect((await prepare(BOB, workspace_id, 'w')).error.sub_code).toBe('GRANT_REVOKED')
  expect(agent.starts).toHaveLength(2)
  expect(agent.commands).toHaveLength(2)
  await run(BOB, other.workspace_id, 'w')
  expect(agent.starts).toHaveLength(3)
  expect(agent.commands).toHaveLength(3)
  expect(agent.denials).toEqual(['COMMAND_DENIED', 'COMMAND_DENIED'])
})

test('a clone and an imported template keep requests without grants or published releases', async ({ api }) => {
  test.slow()
  const ws = await workspace(api, `command copy ${Date.now()}`)
  await publish(api, ws)
  const copy = await api.rpc(ALICE, 'ws.clone', { workspace_id: ws.workspace_id })
  expect(copy.ok, JSON.stringify(copy)).toBe(true)
  const installed = await api.rpc(ALICE, 'ext.install', {
    from: { workspace_id: ws.workspace_id, templates: [{ surfaces: ['sf'], data: ['tasks'], template: { id: 'commands', title: 'Commands' } }] },
    package: { name: `commands-${Date.now()}`, version: '1.0.0' }, mode: 'dev',
  })
  expect(installed.ok, JSON.stringify(installed)).toBe(true)
  const imported = await api.rpc(ALICE, 'ext.create_from_template', { pkg_id: installed.pkg_id, template_id: 'commands', title: `copy ${Date.now()}` })
  expect(imported.ok, JSON.stringify(imported)).toBe(true)
  for (const { workspace_id } of [copy, imported]) {
    const settings = await api.rpc(ALICE, 'macro.commands', { workspace_id })
    expect(settings.ok, JSON.stringify(settings)).toBe(true)
    expect(settings.grants).toEqual([])
    expect(settings.macros).toHaveLength(1)
    const [macro] = settings.macros
    expect(macro.draft.missing).toEqual([system])
    expect(macro.release).toBeFalsy()
    const blocked = await api.rpc(ALICE, 'macro.publish', { workspace_id, wish_id: macro.wish_id, subjects: [], open: true })
    expect(blocked.error.sub_code).toBe('COMMAND_DENIED')
  }
  expect((await api.rpc(ALICE, 'macro.commands', { workspace_id: ws.workspace_id })).grants).toHaveLength(1)
  expect(agent.starts).toEqual([])
  expect(agent.commands).toEqual([])
})

test('a member who may only read and run sees only the granted operation, confirms, and gets the result back', async ({ page, api }) => {
  const ws = await workspace(api, `device run ${Date.now()}`)
  await publish(api, ws)
  await openCanvas(page, BOB, ws.workspace_id)
  await card(page).getByTestId('aiws-wish-run').click()
  await expect(dialog(page)).toBeVisible()
  await expect(dialog(page).getByTestId('aiws-device-release')).toContainText('1')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeDisabled()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  const commands = dialog(page).getByTestId('aiws-device-commands')
  await expect(commands).toContainText('system.info v1')
  await expect(commands).toContainText('zone')
  await expect(dialog(page)).not.toContainText('executor.exec')
  agent.hold = true
  await shot(page, 'confirm')
  await dialog(page).getByTestId('aiws-device-confirm').dblclick()
  const progress = dialog(page).getByTestId('aiws-device-run')
  await expect(progress.getByTestId('aiws-device-step')).toHaveAttribute('data-state', 'running')
  await shot(page, 'running')
  agent.release()
  await expect(progress).toHaveAttribute('data-state', 'succeeded', { timeout: 30_000 })
  await expect(progress.getByTestId('aiws-device-step')).toContainText('system.info')
  await dialog(page).getByTestId('aiws-device-run-done').click()
  expect(await stateOf(api, ws, 't1')).toBe('完成')
  expect(agent.commands).toHaveLength(1)
  expect(await runs(api, ws)).toBe(1)
  await expect(page.getByTestId('aiws-canvas-view')).toContainText('0.7.101')
  await shot(page, 'result')
})

test('a flow page button respects run permissions and waits for confirmation of a background macro', async ({ page, api }) => {
  const ws = await workspace(api, `button permissions ${Date.now()}`)
  const placed = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'flow-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 't', payload: { kind: 'folder', system: 'surface_content', surface_id: 'flow', title: '操作' } },
    { op: 'entity.create', entity_id: 'flow', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 't', name: '操作', payload: { kind: 'surface', layout: { mode: 'flow' }, title: '操作', content_folder_id: 'flow-content' } },
    { op: 'entity.create', entity_id: 'run-w', type_id: 'buckyos.cell', parent_id: 'flow', order_key: 'a', payload: { view: { type: 'button' }, on: { click: { kind: 'wish', wish_id: 'w' } } } },
  ])
  expect(placed.status, JSON.stringify(placed)).toBe('accepted')
  await openWorkspacePage(page, BOB, ws.workspace_id, 'flow')
  const runMode = page.getByTestId('aiws-run-toggle')
  await runMode.click()
  await expect(runMode).toHaveAttribute('data-interactive', 'true')
  const button = page.getByTestId('aiws-macro-button')
  await expect(button).toHaveText('查看状态')
  await expect(button).toHaveAttribute('title', /没有运行这个宏的权限/)
  await expect(button).toBeDisabled()
  await publish(api, ws)
  await page.reload()
  await runMode.click()
  await expect(button).toBeEnabled()
  await button.press('Enter')
  await expect(dialog(page)).toBeVisible()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  expect(await runs(api, ws)).toBe(0)
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(dialog(page).getByTestId('aiws-device-run')).toHaveAttribute('data-state', 'succeeded', { timeout: 30_000 })
  expect(await runs(api, ws)).toBe(1)
  expect(agent.commands).toHaveLength(1)
})

test('an older Agent rejecting macro.start shows one upgrade hint on the results card', async ({ page, api }) => {
  const ws = await workspace(api, `older agent ${Date.now()}`)
  await publish(api, ws)
  agent.startError = 'the AI Workspace service calls sync.run and sync.get of an Agent, not macro.start'
  await openCanvas(page, ALICE, ws.workspace_id)
  await card(page).getByTestId('aiws-wish-run').click()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  await dialog(page).getByTestId('aiws-device-confirm').click()
  const hint = '当前 Agent 版本不支持宏。请更新 Agent 运行环境后重试。'
  await expect(dialog(page).getByTestId('aiws-device-run-state')).toContainText(hint)
  await expect(dialog(page)).not.toContainText('macro.start')
  await dialog(page).getByTestId('aiws-device-run-done').click()
  await card(page).getByTestId('aiws-wish-tab-results').click()
  await expect(card(page).getByTestId('aiws-wish-record')).toContainText(hint)
  await expect(card(page).getByTestId('aiws-wish-status')).toHaveText('上次运行失败')
  await expect(card(page).getByText(hint, { exact: false })).toHaveCount(1)
  await expect(card(page)).not.toContainText('macro.start')
  await shot(page, 'older-agent')
  await card(page).getByTestId('aiws-wish-tab-macro').click()
  await expect(card(page).getByTestId('aiws-wish-status')).toContainText(hint)
  expect(agent.commands).toHaveLength(0)
})

test('unknown operations and stale grant edits never start the Agent', async ({ api }) => {
  const ws = await workspace(api, `denied grants ${Date.now()}`)
  const { workspace_id } = ws
  const data = await api.rpc(ALICE, 'macro.commands', { workspace_id })
  const agentId = data.agents[0].agent_id
  for (const id of ['executor.exec', 'obj.call', 'aiws.macro', 'agent.runtime', 'bucket.get']) {
    expect(data.catalog).not.toContainEqual(expect.objectContaining({ id }))
    const rejected = await api.rpc(ALICE, 'macro.grant', { workspace_id, revision: data.revision, grants: [{ ...system, id, binding: {}, agent: agentId, schedule: false }] })
    expect(rejected.ok, JSON.stringify(rejected)).toBe(false)
    expect(rejected.error.code).toBeTruthy()
  }
  await publish(api, ws)
  const stale = await api.rpc(ALICE, 'macro.grant', { workspace_id, revision: data.revision, grants: [] })
  expect(stale.error.sub_code).toBe('GRANTS_CHANGED')
  expect(await runs(api, ws)).toBe(0)
  expect(agent.starts).toEqual([])
  expect(agent.commands).toEqual([])
})

test('a run goes on without its window: it can be seen again and cancelled, and writes nothing then', async ({ page, api }) => {
  const ws = await workspace(api, `device cancel ${Date.now()}`)
  await publish(api, ws)
  agent.hold = true
  await openCanvas(page, BOB, ws.workspace_id)
  await card(page).getByTestId('aiws-wish-run').click()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t2')
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(dialog(page).getByTestId('aiws-device-step')).toHaveAttribute('data-state', 'running')
  await page.reload()
  await openCanvas(page, BOB, ws.workspace_id)
  await expect(card(page)).toHaveAttribute('data-running', 'run', { timeout: 30_000 })
  await card(page).getByTestId('aiws-wish-tab-results').click()
  const progress = card(page).getByTestId('aiws-device-run')
  await progress.getByTestId('aiws-device-run-cancel').click()
  agent.release()
  await expect(progress).toHaveAttribute('data-state', 'cancelled', { timeout: 30_000 })
  expect(await stateOf(api, ws, 't2')).toBe('待开发')
  expect(agent.commands).toHaveLength(1)
})

test('a window that loses its connection shows the result once it is back', async ({ page, api }) => {
  const ws = await workspace(api, `device network ${Date.now()}`)
  await publish(api, ws)
  agent.hold = true
  await openCanvas(page, BOB, ws.workspace_id)
  await card(page).getByTestId('aiws-wish-run').click()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(dialog(page).getByTestId('aiws-device-step')).toHaveAttribute('data-state', 'running')
  await page.context().setOffline(true)
  agent.release()
  await page.waitForTimeout(5000)
  await page.context().setOffline(false)
  await expect(dialog(page).getByTestId('aiws-device-run')).toHaveAttribute('data-state', 'succeeded', { timeout: 30_000 })
  expect(agent.commands).toHaveLength(1)
})

test('revocation invalidates a pending confirmation and no operation starts', async ({ page, api }) => {
  const ws = await workspace(api, `command revocation ${Date.now()}`)
  const { workspace_id } = ws
  await publish(api, ws)
  await openCanvas(page, BOB, workspace_id)
  await card(page).getByTestId('aiws-wish-run').click()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled()
  const { revision } = await api.rpc(ALICE, 'macro.commands', { workspace_id })
  expect((await api.rpc(ALICE, 'macro.grant', { workspace_id, revision, grants: [] })).ok).toBe(true)
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(dialog(page).getByTestId('aiws-device-error')).toBeVisible()
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeDisabled()
  expect(await runs(api, ws)).toBe(0)
  expect(agent.starts).toHaveLength(0)
  expect(agent.commands).toHaveLength(0)
})

test('what the owner did not open is refused with a reason a member understands', async ({ page, api }) => {
  const ws = await workspace(api, `device closed ${Date.now()}`)
  await publish(api, ws, [])
  await openCanvas(page, BOB, ws.workspace_id)
  await expect(card(page).getByTestId('aiws-wish-run')).toBeDisabled()
  await expect(card(page).getByTestId('aiws-device-macro')).toContainText('你没有运行这个宏的权限')
  await shot(page, 'refused')
  expect(await runs(api, ws)).toBe(0)
})

test('a macro without a confirmation runs at once and can be put on a schedule, which stops with the release', async ({ page, api }) => {
  const ws = await workspace(api, `device schedule ${Date.now()}`, false)
  await publish(api, ws, [], true)
  await openCanvas(page, ALICE, ws.workspace_id)
  await card(page).getByTestId('aiws-wish-tab-macro').click()
  await card(page).getByTestId('aiws-device-schedule-every').selectOption('900')
  await expect(card(page).getByTestId('aiws-device-schedule')).toHaveAttribute('data-state', 'on')
  await card(page).getByTestId('aiws-wish-run').click()
  await expect.poll(() => stateOf(api, ws, 't1'), { timeout: 30_000 }).toBe('完成')
  await expect(dialog(page)).toHaveCount(0)
  await card(page).getByTestId('aiws-wish-tab-macro').click()
  await shot(page, 'schedule')
  await card(page).getByTestId('aiws-device-stop-button').click()
  await page.getByTestId('aiws-device-stop-ok').click()
  await expect(card(page).getByTestId('aiws-device-macro')).toHaveAttribute('data-version', '')
  const got = await api.rpc(ALICE, 'macro.get', { workspace_id: ws.workspace_id, wish_id: 'w' })
  expect(got.schedule?.state ?? 'off').not.toBe('on')
})

test('on a phone the member chooses a record and confirms with a thumb', async ({ browser, api }) => {
  const ws = await workspace(api, `device phone ${Date.now()}`)
  await publish(api, ws)
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true, locale: 'zh-CN' })
  const page = await context.newPage()
  try {
    await openWorkspacePage(page, BOB, ws.workspace_id)
    await card(page).getByTestId('aiws-wish-run').tap()
    await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
    const confirm = dialog(page).getByTestId('aiws-device-confirm')
    await expect(confirm).toBeEnabled()
    const box = (await confirm.boundingBox())!
    expect(box.height).toBeGreaterThanOrEqual(40)
    expect(box.x + box.width).toBeLessThanOrEqual(390)
    await shot(page, 'phone')
    await confirm.tap()
    await expect(dialog(page).getByTestId('aiws-device-run')).toHaveAttribute('data-state', 'succeeded', { timeout: 30_000 })
  } finally { await context.close() }
})
