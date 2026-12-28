import { createHash } from 'node:crypto'
import type { Page } from '@playwright/test'
import { DeviceAgent, type Machine } from './deviceAgent'
import { core, expect, openCanvas, openWorkspacePage, test, type Api } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'

const text = (field_id: string, name: string) => ({ field_id, name, type: 'text' })
const BODY = `
export default async function main(aiws) {
  aiws.declare({ inputs: { tasks: ['编号', '标题', '状态'] }, params, targets, confirm, exclusive })
  const dev = aiws.runtime('dev')
  const git = await dev.exec('status')
  aiws.result.rows('tasks', 'tasks', [{ 编号: aiws.request.params.todo, 状态: git.exit_code === 0 ? '完成' : '失败' }], { key: ['编号'], fields: ['编号', '状态'], title: '任务' })
  aiws.result.text('report', dev.info.name, { title: '报告' })
}
`
const machines = (): Machine[] => [
  { runtime_id: 'rt_linux', name: '工作机', os: 'linux' },
  { runtime_id: 'rt_mac', name: 'Mac', os: 'macos', arch: 'arm64', missing: ['git'] },
  { runtime_id: 'rt_ood', name: 'OOD1', os: 'linux', hosts_buckyos: true },
  { runtime_id: 'rt_win', name: 'Windows 机', os: 'windows' },
]

function manifest(confirm: boolean) {
  const fields = [text('no', '编号'), text('title', '标题'), text('state', '状态')]
  return {
    inputs: { tasks: { entity_id: 'tasks', type_id: 'buckyos.table-source', fields } },
    results: { tasks: { type: 'table_rows', input: 'tasks', fields: [fields[0], fields[2]] }, report: { type: 'richtext' } },
    params: confirm ? { todo: { type: 'record', input: 'tasks', show: ['标题', '状态'], title: '任务' } } : { todo: { type: 'id', default: 't1' } },
    targets: { dev: { title: '开发机', os: ['linux', 'macos'], actions: { status: { argv: ['git', 'status', '--short', '--branch'], title: '查看分支' } } } },
    confirm, exclusive: confirm ? 'todo' : null,
  }
}

async function workspace(api: Api, title: string, confirm = true) {
  const ws = await api.rpc(ALICE, 'ws.create', { title }) as { workspace_id: string; epoch: string }
  const m = manifest(confirm)
  if (!confirm) delete (m as { exclusive?: unknown }).exclusive
  const source = `const params = ${JSON.stringify(m.params)}\nconst targets = ${JSON.stringify(m.targets)}\nconst confirm = ${confirm}\nconst exclusive = ${JSON.stringify(m.exclusive ?? null)}\n${BODY}`
  const uploaded = await api.uploadAsset(ALICE, ws.workspace_id, new TextEncoder().encode(source))
  const sha = (value: string) => createHash('sha256').update(value).digest('hex')
  const digest = sha(core().canonical_json(JSON.stringify({ source: sha(source), manifest: m })))
  const row = (id: string, name: string) => ({ record_id: id, values: { no: id, title: name, state: '待开发' } })
  const done = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'sf-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 's', payload: { kind: 'folder', system: 'surface_content', surface_id: 'sf', title: '看板' } },
    { op: 'entity.create', entity_id: 'sf', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 's', name: '看板', payload: { kind: 'surface', layout: { mode: 'free' }, title: '看板', content_folder_id: 'sf-content' } },
    { op: 'entity.create', entity_id: 'tasks', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'a', name: '任务', payload: { fields: [text('no', '编号'), text('title', '标题'), text('state', '状态')] } },
    { op: 'table.insert_records', source_id: 'tasks', records: [row('t1', '登录'), row('t2', '注销')] },
    { op: 'entity.create', entity_id: 'w', type_id: 'buckyos.wish', parent_id: 'sf-content', order_key: 'w', name: '查看状态', payload: {
      title: '查看状态', prompt: '在开发机上查看仓库状态', executor: 'xllm', output_mode: 'overwrite', output: { container_id: 'sf-content', surface_id: 'sf', name: '结果' },
      inputs: [{ name: 'tasks', entity_id: 'tasks', selector: { kind: 'entity' }, version: { mode: 'follow' } }],
      analysis: { schema_version: 'wish.analysis.v3', status: 'ready', prompt: '在开发机上查看仓库状态', context_prompt: '查看状态', output_contract: { results: [{ name: 'tasks', type: 'table_rows', target: 'tasks' }, { name: 'report', type: 'richtext', title: '报告' }] }, checks: [], blockers: [], warnings: [] },
      program: { language: 'js', api_version: 4, source: uploaded.object_id, digest, manifest: m, produces: ['tasks', 'report'], size: source.length } } },
    { op: 'entity.create', entity_id: 'cell-w', type_id: 'buckyos.cell', parent_id: 'sf', order_key: 'd', placement: { x: 0, y: 0, w: 520, h: 420 }, payload: { view: { type: 'wish' }, source_ref: { entity_id: 'w' } } },
  ])
  expect(done.status, JSON.stringify(done)).toBe('accepted')
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: '/', allow: ['read'] }] })
  return ws
}

const publish = (api: Api, ws: { workspace_id: string }, subjects = ['bob'], ids = ['rt_linux', 'rt_mac']) =>
  api.rpc(ALICE, 'macro.publish', { workspace_id: ws.workspace_id, wish_id: 'w', bindings: { dev: ids.map((runtime_id) => ({ runtime_id })) }, open: true, subjects })
const runs = async (api: Api, ws: { workspace_id: string }) => (await api.rpc(ALICE, 'proc.list', { workspace_id: ws.workspace_id, wish_id: 'w', limit: 50 })).runs.length as number
const stateOf = async (api: Api, ws: { workspace_id: string }, record: string) => (await api.cell(ALICE, ws.workspace_id, 'tasks', record, 'state')).value
const card = (page: Page) => page.getByTestId('aiws-wish-card-w')
const dialog = (page: Page) => page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-run"]')

async function shot(page: Page, name: string) {
  if (process.env.AIWS_SHOTS) await page.screenshot({ path: `${process.env.AIWS_SHOTS}/${name}.png` })
}

let agent: DeviceAgent
test.beforeEach(async ({ api }) => { agent = await new DeviceAgent(api, machines()).listen() })
test.afterEach(async () => { await agent.close() })

test('the owner binds devices, tries the draft without writing anything, then opens it to one member', async ({ page, api }) => {
  const ws = await workspace(api, `device publish ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await card(page).getByTestId('aiws-wish-tab-macro').click()
  const section = card(page).getByTestId('aiws-device-macro')
  await expect(section).toHaveAttribute('data-runner', 'owner')
  await expect(section).toHaveAttribute('data-version', '')
  await section.getByTestId('aiws-device-open-publish').click()
  const form = page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-publish"]')
  const bind = (id: string) => form.locator(`[data-testid="aiws-device-bind"][data-runtime-id="${id}"]`)
  await expect(bind('rt_linux')).toContainText('git 1.2.3')
  await expect(bind('rt_win').getByRole('checkbox')).toBeDisabled()
  await expect(form.getByTestId('aiws-device-publish')).toBeDisabled()
  await bind('rt_ood').getByRole('checkbox').check()
  await expect(form.getByTestId('aiws-device-publish')).toBeDisabled()
  await expect(bind('rt_ood').getByTestId('aiws-device-host-confirm')).toBeVisible()
  await shot(page, 'publish')
  await bind('rt_ood').getByRole('checkbox').first().uncheck()
  await bind('rt_linux').getByRole('checkbox').check()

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

test('the next macro of the workspace starts from the devices and people of the last one', async ({ page, api }) => {
  const ws = await workspace(api, `device again ${Date.now()}`)
  await publish(api, ws, ['bob'], ['rt_linux'])
  const { content } = await api.rpc(ALICE, 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'w' }) as { content: { payload: Record<string, unknown> } }
  const { title, prompt, executor, output_mode, output, inputs, analysis, program } = content.payload
  const done = await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: 'w2', type_id: 'buckyos.wish', parent_id: 'sf-content', order_key: 'x', name: '再看一次', payload: { title, prompt, executor, output_mode, output, inputs, analysis, program } }, { op: 'entity.create', entity_id: 'cell-w2', type_id: 'buckyos.cell', parent_id: 'sf', order_key: 'e', placement: { x: 560, y: 0, w: 520, h: 420 }, payload: { view: { type: 'wish' }, source_ref: { entity_id: 'w2' } } }])
  expect(done.status, JSON.stringify(done)).toBe('accepted')
  await openCanvas(page, ALICE, ws.workspace_id)
  const next = page.getByTestId('aiws-wish-card-w2')
  await next.getByTestId('aiws-wish-tab-macro').click()
  await next.getByTestId('aiws-device-open-publish').click()
  const form = page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-publish"]')
  await expect(form.locator('[data-testid="aiws-device-bind"][data-runtime-id="rt_linux"]')).toHaveAttribute('data-bound', 'true')
  await expect(form.locator('[data-testid="aiws-device-bind"][data-runtime-id="rt_mac"]')).toHaveAttribute('data-bound', 'false')
  await expect(form.locator('[data-testid="aiws-device-runner"][data-subject="bob"]')).toBeVisible()
  await form.getByTestId('aiws-device-publish').click()
  await expect(form).toHaveCount(0)
  expect((await api.rpc(ALICE, 'macro.get', { workspace_id: ws.workspace_id, wish_id: 'w2' })).release.state).toBe('open')
})

test('a member who may only read and run sees the devices, confirms, and gets the result back', async ({ page, api }) => {
  const ws = await workspace(api, `device run ${Date.now()}`)
  await publish(api, ws)
  await openCanvas(page, BOB, ws.workspace_id)
  await card(page).getByTestId('aiws-wish-run').click()
  await expect(dialog(page)).toBeVisible()
  await expect(dialog(page).getByTestId('aiws-device-release')).toContainText('1')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeDisabled()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  const target = dialog(page).getByTestId('aiws-device-target')
  await expect(target).toContainText('工作机')
  await expect(target).toContainText('Linux')
  await expect(target).toContainText('git 1.2.3')
  await expect(target).toContainText('git status --short --branch')
  await expect(dialog(page)).not.toContainText('/srv/work')
  agent.hold = true
  await shot(page, 'confirm')
  await dialog(page).getByTestId('aiws-device-confirm').dblclick()
  const progress = dialog(page).getByTestId('aiws-device-run')
  await expect(progress.getByTestId('aiws-device-step')).toHaveAttribute('data-state', 'running')
  await shot(page, 'running')
  agent.release()
  await expect(progress).toHaveAttribute('data-state', 'succeeded', { timeout: 30_000 })
  await expect(progress.getByTestId('aiws-device-step')).toContainText('0')
  await dialog(page).getByTestId('aiws-device-run-done').click()
  expect(await stateOf(api, ws, 't1')).toBe('完成')
  expect(agent.commands).toHaveLength(1)
  expect(await runs(api, ws)).toBe(1)
  await expect(page.getByTestId('aiws-canvas-view')).toContainText('## main...origin/main')
  await shot(page, 'result')
})

test('an offline device or a missing tool starts nothing, and the member may choose the other device', async ({ page, api }) => {
  const ws = await workspace(api, `device offline ${Date.now()}`)
  await publish(api, ws)
  agent.machine('rt_linux').online = false
  await openCanvas(page, BOB, ws.workspace_id)
  await card(page).getByTestId('aiws-wish-run').click()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  await expect(dialog(page).getByTestId('aiws-device-target')).toContainText('git')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeDisabled()
  await shot(page, 'offline')
  agent.machine('rt_mac').missing = []
  await dialog(page).getByTestId('aiws-device-refresh').click()
  await dialog(page).locator('[data-runtime-id="rt_mac"]').getByRole('radio').check()
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled()
  agent.machine('rt_linux').online = true
  await dialog(page).getByTestId('aiws-device-refresh').click()
  await expect(dialog(page).locator('[data-runtime-id="rt_linux"]')).toHaveAttribute('data-usable', 'true')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled()
  await page.route((url) => url.pathname.startsWith('/kapi/'), async (route) => {
    if (route.request().postData()?.includes('macro.prepare')) await new Promise((done) => setTimeout(done, 1500))
    await route.fallback()
  })
  for (const id of ['rt_linux', 'rt_mac']) {
    await dialog(page).locator(`[data-runtime-id="${id}"]`).getByRole('radio').check()
    await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeDisabled()
    await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled()
    await expect(dialog(page).locator('[data-chosen="true"]')).toHaveAttribute('data-runtime-id', id)
  }
  await dialog(page).getByTestId('aiws-device-cancel').click()
  await expect(dialog(page)).toHaveCount(0)
  expect(await runs(api, ws)).toBe(0)
  expect(agent.starts).toEqual([])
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

test('the device on show stays through a refresh, and a refused confirmation says why', async ({ page, api }) => {
  const ws = await workspace(api, `device keep ${Date.now()}`)
  await publish(api, ws)
  agent.machine('rt_mac').missing = []
  agent.machine('rt_linux').online = false
  await openCanvas(page, BOB, ws.workspace_id)
  await card(page).getByTestId('aiws-wish-run').click()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  const mac = dialog(page).locator('[data-runtime-id="rt_mac"]')
  await expect(mac).toHaveAttribute('data-chosen', 'true')
  agent.machine('rt_linux').online = true
  await dialog(page).getByTestId('aiws-device-refresh').click()
  await expect(dialog(page).locator('[data-runtime-id="rt_linux"]')).toHaveAttribute('data-usable', 'true')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled()
  await expect(mac).toHaveAttribute('data-chosen', 'true')
  await publish(api, ws, ['bob'], ['rt_mac', 'rt_linux'])
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(dialog(page).getByTestId('aiws-device-error')).toBeVisible()
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled()
  await expect(dialog(page).getByTestId('aiws-device-error')).toBeVisible()
  await expect(mac).toHaveAttribute('data-chosen', 'true')
  expect(await runs(api, ws)).toBe(0)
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
  await publish(api, ws, [])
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

test('on a phone the member chooses the record and the device and confirms with a thumb', async ({ browser, api }) => {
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
