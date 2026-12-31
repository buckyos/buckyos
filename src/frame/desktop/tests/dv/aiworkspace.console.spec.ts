/* The VibeCoding console 0.2.0 on a deployed Zone, by its buttons: front-end macros in the page, node access, grants and
 * publication in the dialogs, then the background macros with the Zone's Agent, its GitHub sign-in and a real device.
 *
 *   AIWS_CONSOLE_DV=<config.json> BUCKYOS_TEST_ZONE_ADDRESS=<ip> BUCKYOS_UI_DV_BASE_URL=https://<zone> \
 *     pnpm exec playwright test --config=playwright.dv.config.ts tests/dv/aiworkspace.console.spec.ts
 *
 * The configuration is described in test/aiws_vibe_coding/README.md. The library must hold the console package. The cases
 * go on from each other: the workspace and what was made are kept in `state`, so one can be run again by its code. */

import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { expect, test as base, type Page } from '@playwright/test'
import { workspaceAppId } from '@buckyos/desktop-shared/workspaceApps'
import { login, workspaceOrigin, type Actor } from './aiworkspace.fixtures'

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any
const file = process.env.AIWS_CONSOLE_DV
const config: Json = file ? JSON.parse(readFileSync(file, 'utf8')) : {}
const TEMPLATE = 'aiws-template-lib-vibe-coding.buckyos.bns.did-vibe-coding'

let state: Json = {}
const keep = (patch: Json) => writeFileSync(config.state, JSON.stringify(state = { ...state, ...patch }, null, 2))
const log = (what: string, value: Json = '') => console.log(`${new Date().toISOString()} ${what} ${typeof value === 'string' ? value : JSON.stringify(value)}`)
const ws = () => ({ workspace_id: state.workspace_id as string, epoch: state.epoch as string })

const test = base.extend<{ owner: Actor }>({
  owner: async ({ browser, baseURL }, use, info) => {
    const context = await browser.newContext({ baseURL, ignoreHTTPSErrors: true, viewport: { width: 1600, height: 1000 } })
    context.setDefaultTimeout(30_000)
    const page = await context.newPage()
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    const actor = await login(page, config.user, readFileSync(config.password_file, 'utf8').trimEnd())
    await use(actor)
    await info.attach('page', { body: await page.screenshot(), contentType: 'image/png' })
    expect(errors).toEqual([])
    await context.close()
  },
})

test.skip(!file, 'Set AIWS_CONSOLE_DV to the configuration of the real Zone and its device')
test.beforeAll(() => { state = existsSync(config.state) ? JSON.parse(readFileSync(config.state, 'utf8')) : {} })
test.beforeEach(() => { test.setTimeout(5_400_000) })

const titled = (page: Page, title: string) => page.getByTestId('aiws-macro-button').filter({ hasText: new RegExp(`^${title}$`) })
const form = (page: Page) => page.locator('[data-testid="aiws-wish-dialog"][data-kind="ui-form"]')
const field = (page: Page, name: string) => form(page).getByTestId(`aiws-ui-field-${name}`)
const fill = async (page: Page, values: Record<string, string>) => {
  for (const [name, value] of Object.entries(values)) await field(page, name).getByRole('textbox').fill(value)
}
const submit = async (page: Page) => {
  await form(page).getByTestId('aiws-ui-submit').click()
  await expect(form(page)).toHaveCount(0, { timeout: 60_000 })
}
const shot = async (page: Page, name: string) => { if (process.env.AIWS_SHOTS) await page.screenshot({ path: `${process.env.AIWS_SHOTS}/console-${name}.png` }) }

async function open(owner: Actor, surface: string) {
  const { page } = owner
  const address = `${workspaceOrigin(owner, ws())}/w/s?id=${encodeURIComponent(surface)}`
  await expect(async () => {
    await page.goto(address)
    await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 20_000 })
  }).toPass({ timeout: 90_000 })
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', state.workspace_id)
}
async function rows(owner: Actor, source_id: string): Promise<Json[]> {
  const { fields } = (await owner.client.ok<Json>('doc.read', { workspace_id: state.workspace_id, entity_id: source_id })).content
  const page = await owner.client.table(ws(), { source_id, limit: 200 })
  return page.rows.map((row: Json) => ({ _id: row.record_id, ...Object.fromEntries(fields.map((f: Json) => [f.name, f.options?.find((o: Json) => o.option_id === row.values[f.field_id])?.label ?? row.values[f.field_id]])) }))
}
const task = async (owner: Actor, name: string) => (await rows(owner, 'tasks')).find((t) => t.名称 === name && t.版本 === config.version)
const released = async (owner: Actor): Promise<Json> => Object.fromEntries((await owner.client.ok<Json>('macro.commands', { workspace_id: state.workspace_id })).macros.map((m: Json) => [m.wish_id, m.release?.state ?? null]))
const read = (owner: Actor, run_id: string) => owner.client.ok<Json>('proc.get', { workspace_id: state.workspace_id, run_id })

/** Confirm the open run dialog, wait for its end, and keep what ran: the run, its steps and how often each was sent. */
async function confirm(owner: Actor, what: string, runtime?: string, wanted: RegExp = /^succeeded$/) {
  const dialog = owner.page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-run"]')
  if (runtime) await dialog.locator('[data-testid="aiws-device-param"][data-param="runtime"]').getByRole('combobox').selectOption({ value: runtime })
  await dialog.getByTestId('aiws-device-confirm').click({ timeout: 60_000 })
  const shown = dialog.getByTestId('aiws-device-run')
  await expect(shown).toHaveAttribute('data-state', /^(succeeded|failed|cancelled|interrupted)$/, { timeout: 3_600_000 })
  const run_id = (await shown.getAttribute('data-run-id'))!
  const run = await read(owner, run_id)
  const steps = run.steps.map((s: Json) => ({ action: s.action, device: s.device, state: s.state, op_id: s.op_id, exit_code: s.exit_code, ms: s.duration_ms }))
  const done = { what, run_id, state: run.state, attempt: run.execution?.attempt, error: run.error?.detail ?? null, steps, at: new Date().toISOString() }
  keep({ runs: [...(state.runs ?? []), done] })
  log('run', done)
  await shot(owner.page, what)
  expect(run.state, JSON.stringify(run.error)).toMatch(wanted)
  await dialog.getByTestId('aiws-device-run-done').click()
  await expect(dialog).toHaveCount(0)
  return run
}

test('C01 buttons of the page make the version, the task and their pages', async ({ owner }) => {
  const { page, client } = owner
  if (!state.workspace_id) {
    await page.goto('/app/aiworkspace')
    await page.getByTestId('aiws-new').click()
    await page.getByTestId('aiws-template-category-development').click()
    await page.getByTestId(TEMPLATE).click()
    await page.getByTestId('aiws-template-workspace-title').fill(config.title)
    await page.getByTestId('aiws-create-template').click()
    await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 60_000 })
    const made = (await client.list()).workspaces.find((one) => one.title === config.title) as Json
    keep({ workspace_id: made.workspace_id, epoch: made.epoch })
  }
  await open(owner, 'config')
  for (const repo of config.repos) {
    if ((await rows(owner, 'repos')).some((r) => r.名称 === repo.name)) continue
    await titled(page, '添加仓库').click()
    await fill(page, { name: repo.name, url: repo.url, base: repo.base })
    for (const name of ['main', 'issues', 'pulls']) await field(page, name).getByRole('checkbox').setChecked(Boolean(repo[name]))
    await submit(page)
    await expect.poll(async () => (await rows(owner, 'repos')).some((r) => r.名称 === repo.name)).toBe(true)
  }
  if (!(await rows(owner, 'files')).length) {
    const { name, repo, path } = config.file
    expect(await client.commit(ws(), [{ op: 'table.insert_records', source_id: 'files', records: [{ record_id: 'f1', values: { name, repo, path, required: true } }] }] as Json)).toMatchObject({ status: 'accepted' })
  }
  await titled(page, '新建版本').click()
  await fill(page, { name: config.version })
  await submit(page)
  await expect(titled(page, '启动开发')).toBeVisible({ timeout: 30_000 })
  await titled(page, '启动开发').click()
  await fill(page, config.development)
  await submit(page)
  await expect(titled(page, '准备开发环境')).toBeVisible({ timeout: 30_000 })
  const made = await task(owner, config.development.name)
  keep({ bench: (await rows(owner, 'versions')).find((v) => v.名称 === config.version).工作台.entity_id, page: made.任务页.entity_id })
  log('made', { workspace: state.workspace_id, bench: state.bench, page: state.page, dir: made.目录, branch: made.分支 })
  await shot(page, 'task')
})

test('C02 the owner opens the node for GitHub on the desktop of the Zone, and publishes its macros', async ({ owner }) => {
  const { page } = owner
  // node access is granted on the Zone's own desktop
  await page.goto('/?open-app=' + workspaceAppId(state.workspace_id))
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 60_000 })
  // the window shows the page the owner was on last
  await page.getByTestId('aiws-surface-switch').click()
  await page.getByTestId('aiws-surface-item-config').getByRole('menuitem').click()
  const card = page.getByTestId(/^aiws-wish-card-/).filter({ hasText: '同步 Issue' }).first()
  await card.getByTestId('aiws-wish-next').click()
  const setup = page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-setup"]')
  await setup.locator('[data-group="read"]').check()
  const next = setup.getByTestId('aiws-setup-next')
  await next.click()
  const device = setup.locator('[data-resource="github"] [data-field="device"]')
  await expect(device.locator(`option[value^="id:${config.node}"]`)).toHaveCount(1, { timeout: 30_000 })
  await device.selectOption(await device.locator(`option[value^="id:${config.node}"]`).getAttribute('value'))
  const listed = config.repos.map((repo: Json) => new URL(repo.url).pathname.slice(1)).join('\n')
  await setup.locator('[data-resource="github"]').getByRole('textbox').first().fill(listed)
  await shot(page, 'node-access')
  if (await next.isDisabled()) await setup.getByTestId('aiws-node-access').locator('button.is-primary').click()
  await expect(next).toBeEnabled({ timeout: 60_000 })
  await next.click()
  await shot(page, 'review')
  await next.click()
  await expect(setup).toHaveCount(0, { timeout: 60_000 })
  expect(await released(owner)).toMatchObject({ 'back-issues': 'open', 'back-pulls': 'open' })
})

test('C03 the owner binds the program of each device and publishes what runs there', async ({ owner }) => {
  const { page } = owner
  await open(owner, 'config')
  const card = (title: string) => page.getByTestId(/^aiws-wish-card-/).filter({ hasText: title }).first()
  const publish = page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-publish"]')
  const offer = async (title: string) => {
    await card(title).getByTestId('aiws-wish-tab-macro').click()
    await card(title).getByTestId('aiws-device-open-publish').click()
  }
  await offer('准备开发环境')
  await publish.getByTestId('aiws-open-grants').click()
  const wizard = page.getByTestId('aiws-setup-advanced')
  const grants = page.locator('[data-testid="aiws-wish-dialog"][data-kind="command-grants"]')
  await expect(wizard.or(grants).first()).toBeVisible()
  if (await wizard.count()) await wizard.click()
  for (const { resource, binding } of config.devices) {
    const grant = grants.locator(`[data-command="external.run"][data-resource="${resource}"]`)
    await grant.getByRole('checkbox').first().check()
    await grant.getByTestId('aiws-device-agent').selectOption(config.agent)
    for (const [name, value] of Object.entries(binding as Record<string, Json>)) {
      const input = grant.locator(`[data-field="${name}"]`)
      if (name === 'os') await input.selectOption(value)
      else await input.fill(typeof value === 'object' ? JSON.stringify(value) : String(value))
    }
    if (await grant.getByTestId('aiws-confirm-device').count()) await grant.getByTestId('aiws-confirm-device').check()
  }
  await shot(page, 'grant')
  await grants.getByTestId('aiws-grants-save').click()
  await expect(grants).toHaveCount(0, { timeout: 60_000 })
  if (await publish.count()) await publish.getByRole('button', { name: /^(取消|Cancel)$/ }).click()
  for (const title of ['准备开发环境', '生成或调整计划', '执行任务']) {
    await offer(title)
    await publish.getByTestId('aiws-device-publish').click()
    await expect(publish).toHaveCount(0, { timeout: 60_000 })
  }
  expect(await released(owner)).toMatchObject({ 'back-setup': 'open', 'back-plan': 'open', 'back-run': 'open' })
})

test('C04 the environment is made on the device, and made again without a change', async ({ owner }) => {
  const { page } = owner
  await open(owner, state.page)
  await titled(page, '准备开发环境').click()
  await confirm(owner, 'setup', (await task(owner, config.development.name)).Runtime ? undefined : config.devices[0].resource)
  const environment = async () => { const { 目录, 分支, 仓库清单 } = await task(owner, config.development.name); return { 目录, 分支, 仓库清单: 仓库清单.map((repo: Json) => [repo.name, repo.branch, repo.head]) } }
  const made = await environment()
  log('task', made)
  await titled(page, '准备开发环境').click()
  await confirm(owner, 'setup-again')
  expect(await environment()).toEqual(made)
  expect((await task(owner, config.development.name)).环境).toBe('沿用原有目录')
})

test('C05 a plan is made and one item of it is developed on the device', async ({ owner }) => {
  const { page } = owner
  await open(owner, state.page)
  const { 标识: key } = (await task(owner, config.development.name))!
  const planned = async () => (await rows(owner, 'todos')).filter((t) => t.任务 === key).sort((a, b) => (a.顺序 < b.顺序 ? -1 : 1))
  if (!(await planned()).length) {
    await titled(page, '生成或调整计划').click()
    await fill(page, { hint: '最多两项' })
    await submit(page)
    await confirm(owner, 'plan')
  }
  const todos = await planned()
  log('todos', todos.map((t) => [t.任务项, t.说明]))
  const row = page.locator(`[data-testid="aiws-row"][data-record-id="${todos[0]._id}"]`)
  await row.getByRole('gridcell').first().click()
  await expect(row).toHaveAttribute('data-picked', 'true')
  await titled(page, '执行 TODO').click()
  await submit(page)
  await confirm(owner, 'change')
  log('report', (await rows(owner, 'ops')).filter((o) => o.操作 === '执行').map((o) => [o.运行, o.结果, o.报告]))
})

test('C06 an integration test leaves only a report', async ({ owner }) => {
  const { page } = owner
  await open(owner, state.bench)
  await titled(page, '集成测试').click()
  await fill(page, config.report)
  const name = await field(page, 'name').getByRole('textbox').inputValue()
  await submit(page)
  await expect(titled(page, '准备开发环境')).toBeVisible({ timeout: 30_000 })
  await titled(page, '准备开发环境').click()
  await confirm(owner, 'report-setup', (await task(owner, name)).Runtime ? undefined : config.devices[0].resource)
  await titled(page, '执行 TODO').click()
  await expect(field(page, 'mode').getByRole('combobox')).toHaveValue('只产出报告')
  await submit(page)
  await confirm(owner, 'report')
  const ops = await rows(owner, 'ops')
  const report = ops.find((o) => o.操作 === '执行（只产出报告）')
  log('report', { task: name, page: (await task(owner, name)).任务页, text: report.报告 })
  expect(new Set(ops.map((o) => o.运行)).size).toBe(ops.length)
  const all = await Promise.all(['tasks', 'todos', 'ops', 'files', 'repos'].map((source) => rows(owner, source)))
  expect(JSON.stringify(all)).not.toContain(config.private)
})

test('C07 Issues and PRs come in from GitHub and stay as they are the second time', async ({ owner }) => {
  const { page } = owner
  await open(owner, 'backlog')
  const settled = async (wish: string, before: Json[]) => {
    let run: Json
    await expect.poll(async () => {
      const { runs } = await owner.client.ok<Json>('proc.list', { workspace_id: state.workspace_id, wish_id: wish })
      run = runs.find((one: Json) => !before.some((old) => old.run_id === one.run_id))
      return run?.state
    }, { timeout: 600_000 }).toMatch(/^(succeeded|failed|interrupted)$/)
    keep({ runs: [...(state.runs ?? []), { what: wish, run_id: run.run_id, state: run.state, error: run.error?.detail ?? null, at: new Date().toISOString() }] })
    log('run', [wish, run.run_id, run.state, run.error?.detail ?? null])
    expect(run.state, JSON.stringify(run.error)).toBe('succeeded')
  }
  const listed = async (wish_id: string) => (await owner.client.ok<Json>('proc.list', { workspace_id: state.workspace_id, wish_id })).runs
  const sync = async (title: string, wish: string) => { const before = await listed(wish); await titled(page, title).click(); await settled(wish, before) }
  await sync('同步 Issue', 'back-issues')
  const issues = await rows(owner, 'issues')
  log('issues', issues.map((i) => [i.编号, i.标题, i.状态]))
  expect(issues.length).toBeGreaterThan(0)
  await shot(page, 'issues')
  await sync('同步 Issue', 'back-issues')
  expect((await rows(owner, 'issues')).map((i) => [i._id, i.标题])).toEqual(issues.map((i) => [i._id, i.标题]))
  await open(owner, state.bench)
  await sync('同步 PR', 'back-pulls')
  log('repos', (await rows(owner, 'repos')).map((r) => [r.名称, r.同步结果]))
  log('pulls', (await rows(owner, 'pulls')).map((p) => [p.编号, p.标题, p.状态, p.版本]))
  await shot(page, 'pulls')
})

test('C08 the environment of a task is made on each of the other systems', async ({ owner }) => {
  const { page } = owner
  test.skip(!config.elsewhere?.length, 'No other devices are configured')
  for (const { resource, name, slug, goal, agent } of config.elsewhere) {
    if (!await task(owner, name)) {
      await open(owner, state.bench)
      await titled(page, '启动开发').click()
      await fill(page, { name, slug, goal })
      await submit(page)
      await expect(titled(page, '准备开发环境')).toBeVisible({ timeout: 30_000 })
    }
    await open(owner, (await task(owner, name)).任务页.entity_id)
    for (const again of [false, true]) {
      await titled(page, '准备开发环境').click()
      await confirm(owner, `setup-${resource}${again ? '-again' : ''}`, (await task(owner, name)).Runtime ? undefined : resource)
    }
    const { Runtime, 目录, 分支, 环境, 仓库清单 } = await task(owner, name)
    log('elsewhere', { Runtime, 目录, 分支, 环境, 仓库清单 })
    expect(Runtime).toBe(resource)
    expect(环境).toBe('沿用原有目录')
    if (!agent) continue
    await titled(page, '执行 TODO').click()
    await field(page, 'mode').getByRole('combobox').selectOption({ label: '只产出报告' })
    await field(page, 'agent').getByRole('combobox').selectOption({ label: agent })
    await submit(page)
    const { run_id } = await confirm(owner, `report-${resource}`)
    log('report', [agent, (await rows(owner, 'ops')).find((o) => o.运行 === run_id)?.报告])
  }
})
