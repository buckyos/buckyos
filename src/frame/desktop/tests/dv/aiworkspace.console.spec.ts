/* The preinstalled VibeCoding console on a deployed Zone, by its buttons: front-end macros in the page, node access, grants
 * and publication in the dialogs, then the background macros with the Zone's Agent, its GitHub sign-in and real devices.
 *
 *   AIWS_CONSOLE_DV=<config.json> BUCKYOS_TEST_ZONE_ADDRESS=<ip> BUCKYOS_UI_DV_BASE_URL=https://<zone> \
 *     pnpm exec playwright test --config=playwright.dv.config.ts tests/dv/aiworkspace.console.spec.ts
 *
 * The configuration is described in test/aiws_vibe_coding/README.md. Nobody installs the package: it is in the library
 * because the product brings it. The cases go on from each other: the workspace and what was made are kept in `state`, so
 * one can be run again by its code. */

import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { expect, test as base, type Page } from '@playwright/test'
import { workspaceAppId } from '@buckyos/desktop-shared/workspaceApps'
import { fitAll, openProperties, setCanvasMode } from '../aiworkspace/fixtures'
import { login, workspaceOrigin, type Actor } from './aiworkspace.fixtures'

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any
const file = process.env.AIWS_CONSOLE_DV
const config: Json = file ? JSON.parse(readFileSync(file, 'utf8')) : {}
const PACKAGE = 'vibe-coding.buckyos.bns.did'
const TEMPLATE = `aiws-template-lib-${PACKAGE}-vibe-coding`
/** The version this checkout preinstalls. */
const VERSION = (JSON.parse(readFileSync(new URL('../../../../tools/buckyos-agent/aiws-packages/vibe-coding/app.json', import.meta.url), 'utf8')) as Json).version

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
/** The questions of a button: choices by what they say, the rest as text. */
const answer = async (page: Page, values: Record<string, string>) => {
  await expect(form(page)).toBeVisible({ timeout: 30_000 })
  for (const [name, value] of Object.entries(values)) {
    const choice = field(page, name).getByRole('combobox')
    if (await choice.count()) await choice.selectOption({ label: value })
    else await field(page, name).getByRole('textbox').fill(value)
  }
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
  await setCanvasMode(page, 'view')
  // a free canvas opens on its top left; what is pressed below may be further down
  if (await page.getByTestId('aiws-zoom-menu').isVisible()) await fitAll(page)
}
const outline = async (owner: Actor): Promise<Json[]> => (await owner.client.ok<Json>('doc.outline', { workspace_id: state.workspace_id })).entities.filter((e: Json) => !e.deleted)
const inPage = async (owner: Actor, surface: string, title: string) => (await outline(owner)).find((e) => e.parent_id === surface && e.title === title)
const block = (page: Page, id: string) => page.locator(`[data-block-id="${id}"]`).first()
async function rows(owner: Actor, source_id: string): Promise<Json[]> {
  const { fields } = (await owner.client.ok<Json>('doc.read', { workspace_id: state.workspace_id, entity_id: source_id })).content
  const page = await owner.client.table(ws(), { source_id, limit: 200 })
  return page.rows.map((row: Json) => ({ _id: row.record_id, ...Object.fromEntries(fields.map((f: Json) => [f.name, f.options?.find((o: Json) => o.option_id === row.values[f.field_id])?.label ?? row.values[f.field_id]])) }))
}
const task = async (owner: Actor, name: string) => (await rows(owner, 'tasks')).find((t) => t.名称 === name && t.版本 === config.version)
const released = async (owner: Actor): Promise<Json> => Object.fromEntries((await owner.client.ok<Json>('macro.commands', { workspace_id: state.workspace_id })).macros.map((m: Json) => [m.wish_id, m.release?.state ?? null]))
const read = (owner: Actor, run_id: string) => owner.client.ok<Json>('proc.get', { workspace_id: state.workspace_id, run_id })

/** Confirm the open run dialog, wait for its end, and keep what ran: the run, its steps and how often each was sent. */
async function confirm(owner: Actor, what: string, wanted: RegExp = /^succeeded$/) {
  const dialog = owner.page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-run"]')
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
/** Press a button of the task page, answer its question, confirm the run and wait for it. */
async function go(owner: Actor, button: string, what: string, values: Record<string, string> = {}, wanted?: RegExp) {
  await titled(owner.page, button).click()
  await answer(owner.page, values)
  await submit(owner.page)
  return confirm(owner, what, wanted)
}
const device = async (owner: Actor, resource: string) => (await rows(owner, 'runtimes')).find((one) => one.资源别名 === resource)!.名称 as string
/** A task made with a button of the workbench; its page is in front afterwards. */
async function start(owner: Actor, press: () => Promise<void>, values: Record<string, string>): Promise<Json> {
  const { page } = owner
  await press()
  await answer(page, values)
  const name = await field(page, 'name').getByRole('textbox').inputValue()
  if (await task(owner, name)) {
    await page.keyboard.press('Escape')
    await open(owner, (await task(owner, name)).任务页.entity_id)
  } else {
    await submit(page)
    await expect.poll(async () => Boolean(await task(owner, name)), { timeout: 60_000 }).toBe(true)
  }
  await expect(titled(page, '准备开发环境')).toBeVisible({ timeout: 30_000 })
  return { ...await task(owner, name), name }
}
const opsOf = async (owner: Actor, name: string) => (await rows(owner, 'ops')).filter((o) => o.对象 === name && o.版本 === config.version)
const pick = async (page: Page, table: string, text: string | RegExp) => {
  await fitAll(page)
  const row = block(page, table).getByTestId('aiws-row').filter({ hasText: text }).first()
  await row.getByRole('gridcell').first().click()
  await expect(row).toHaveAttribute('data-picked', 'true')
}
/** The report of a run that only looks, with the commit it says it looked at. */
async function reported(owner: Actor, name: string, run_id: string, commit: string) {
  const line = (await opsOf(owner, name)).find((o) => o.运行 === run_id)
  log('report', [name, line.设备, line.结果, line.报告])
  expect(line.结果).toBe('已产出报告')
  expect(line.报告).toContain(commit)
  // the lines the device adds under the report, not the words of the Agent
  expect(line.报告).not.toMatch(/^- \S+\u3000[0-9a-f]{40}.*有未提交的改动/m)
  return line.报告 as string
}

test('C01 the product brought the template; buttons of the page make the version, the task and their pages', async ({ owner }) => {
  const { page, client } = owner
  const offered = (await client.ok<Json>('ext.list_library', {})).packages.filter((one: Json) => one.pkg_id === PACKAGE)
  log('library', offered.map((one: Json) => [one.version, one.origin, one.pikg_digest, one.app_doc_object_id]))
  expect(offered.map((one: Json) => [one.version, one.origin])).toEqual([[VERSION, 'system']])
  if (!state.workspace_id) {
    await page.goto('/app/aiworkspace')
    await page.getByTestId('aiws-new').click()
    await page.getByTestId('aiws-template-category-development').click()
    await expect(page.getByTestId(TEMPLATE)).toHaveText('VibeCoding 控制台')
    await page.getByTestId(TEMPLATE).click()
    await page.getByTestId('aiws-template-workspace-title').fill(config.title)
    await page.getByTestId('aiws-create-template').click()
    await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 60_000 })
    const made = (await client.list()).workspaces.find((one) => one.title === config.title) as Json
    const [{ version, origin, pikg_digest, app_doc_object_id }] = offered
    keep({ workspace_id: made.workspace_id, epoch: made.epoch, package: { version, origin, pikg_digest, app_doc_object_id } })
    // nothing is granted or published by making it
    const { grants, macros } = await client.ok<Json>('macro.commands', { workspace_id: made.workspace_id })
    expect([grants, macros.filter((one: Json) => one.release)]).toEqual([[], []])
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
  if (!(await rows(owner, 'versions')).some((v) => v.名称 === config.version)) {
    await titled(page, '新建版本').click()
    await fill(page, { name: config.version })
    await submit(page)
    await expect.poll(async () => (await rows(owner, 'versions')).find((v) => v.名称 === config.version)?.工作台?.entity_id, { timeout: 60_000 }).toBeTruthy()
  }
  keep({ bench: (await rows(owner, 'versions')).find((v) => v.名称 === config.version).工作台.entity_id })
  await open(owner, state.bench)
  const made = await start(owner, () => titled(page, '开始开发').click(), config.development)
  keep({ page: made.任务页.entity_id })
  log('made', { workspace: state.workspace_id, bench: state.bench, page: state.page })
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
  await setCanvasMode(page, 'edit')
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
  // what this Zone offers, against what the macros of the template ask for
  const { catalog, macros } = await owner.client.ok<Json>('macro.commands', { workspace_id: state.workspace_id })
  for (const id of ['external.run', 'github.issues', 'github.pulls', 'github.pull']) {
    const offered = catalog.find((one: Json) => one.id === id)
    const asked = macros.flatMap((one: Json) => one.draft?.commands ?? []).filter((one: Json) => one.id === id)
    log('command', [id, offered?.version, offered?.max_calls, asked.map((one: Json) => [one.resource, one.version, one.max_calls])])
    for (const one of asked) expect([offered.version, offered.max_calls >= one.max_calls]).toEqual([one.version, true])
  }
})

test('C03 the owner binds the program of each device and publishes what runs there', async ({ owner }) => {
  const { page } = owner
  await open(owner, 'config')
  await setCanvasMode(page, 'edit')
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
  const { name } = config.development
  const { resource } = config.devices[0]
  await go(owner, '准备开发环境', 'setup', { runtime: await device(owner, resource) })
  const environment = async () => { const { 目录, 分支, 仓库清单, 所在设备 } = await task(owner, name); return { 目录, 分支, 所在设备, 仓库清单: 仓库清单.map((repo: Json) => [repo.name, repo.branch, repo.head]) } }
  const made = await environment()
  log('task', made)
  expect(made).toMatchObject({ 所在设备: resource, 分支: `feature/${config.version}/${config.development.slug}` })
  await go(owner, '准备开发环境', 'setup-again')
  expect(await environment()).toEqual(made)
  expect((await task(owner, name)).环境).toBe('沿用原有目录')
  keep({ started: (await task(owner, name)).当前提交 })
  await shot(page, 'setup-done')
})

test('C05 a plan is made and one item of it is developed on the device', async ({ owner }) => {
  const { page } = owner
  await open(owner, state.page)
  const { name } = config.development
  const { 标识: key } = await task(owner, name)
  const planned = async () => (await rows(owner, 'todos')).filter((t) => t.任务 === key).sort((a, b) => (a.顺序 < b.顺序 ? -1 : 1))
  if (!(await planned()).length) await go(owner, '生成或调整计划', 'plan', { hint: '只列一项：把实现、检查和提交放在同一项里' })
  const todos = await planned()
  log('todos', todos.map((t) => [t.任务项, t.说明]))
  const row = page.locator(`[data-testid="aiws-row"][data-record-id="${todos[0]._id}"]`)
  await row.getByRole('gridcell').first().click()
  await expect(row).toHaveAttribute('data-picked', 'true')
  const { run_id } = await go(owner, 'DO IT!', 'change', { hint: '改完后运行 sh .aiws/verify.sh，通过后提交。' })
  const done = await task(owner, name)
  const line = (await rows(owner, 'ops')).find((o) => o.运行 === run_id)
  log('change', [done.当前提交, line.结果, line.报告])
  // a commit of its own, in the record of the run too
  expect(done.当前提交).not.toBe(state.started)
  expect(line.结果).toBe('有新改动，待确认')
  expect(line.报告).toContain(done.当前提交)
  keep({ commit: done.当前提交 })
})

test('C06 an integration test looks at what C05 made, by its commit, with the prompt as it was just changed', async ({ owner }) => {
  const { page, client } = owner
  // the next run takes the prompt as it is now
  const mark = `核对码 ${state.commit.slice(0, 6)}`
  const prompt = (await client.table(ws(), { source_id: 'prompts', limit: 50 })).rows.find((r: Json) => r.values.name === '测试' || Object.values(r.values).includes('测试')) as Json
  const text = Object.entries(prompt.values).find(([, value]) => String(value).includes('{{TODO}}')) as [string, string]
  if (!text[1].includes(mark)) {
    expect(await client.commit(ws(), [{ op: 'table.set_values', source_id: 'prompts', values: [{ record_id: prompt.record_id, field_id: text[0], value: `${text[1]}\n\n报告的最后一行照写：${mark}`, expect: { rev: prompt.revs[text[0]] ?? 0 } }] }] as Json)).toMatchObject({ status: 'accepted' })
  }
  await open(owner, state.bench)
  const { name } = await start(owner, async () => {
    await pick(page, (await inPage(owner, state.bench, '任务')).entity_id, config.development.name)
    await titled(page, '集成测试').click()
    await expect(field(page, 'commit').getByRole('textbox')).toHaveValue(state.commit)
  }, config.report)
  await go(owner, '准备开发环境', 'report-setup', { runtime: await device(owner, config.devices[0].resource) })
  const ready = await task(owner, name)
  expect([ready.当前提交, ready.分支 || null]).toEqual([state.commit, null])
  await titled(page, 'DO IT!').click()
  await expect(field(page, 'mode').getByRole('combobox')).toHaveValue('只产出报告')
  await page.keyboard.press('Escape')
  const { run_id } = await go(owner, 'DO IT!', 'report')
  expect(await reported(owner, name, run_id, state.commit)).toContain(mark)
  expect((await task(owner, name)).当前提交).toBe(state.commit)
  const all = await Promise.all(['tasks', 'todos', 'ops', 'files', 'repos'].map((source) => rows(owner, source)))
  expect(new Set(all[2].filter((o) => o.运行).map((o) => o.运行)).size).toBe(all[2].filter((o) => o.运行).length)
  expect(JSON.stringify(all)).not.toContain(config.private)
})

test('C07 Issues and PRs come in from GitHub, stay as they are the second time, and the PR chosen is reviewed', async ({ owner }) => {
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
  const pulls = await rows(owner, 'pulls')
  log('pulls', pulls.map((p) => [p.仓库, p.编号, p.标题, p.状态, p.版本, p.提交]))
  await shot(page, 'pulls')
  // an open pull request, chosen in the list: its head is what the review looks at
  const pull = pulls.find((p) => p.编号 === config.review.pull && p.仓库 === config.review.repo)
  expect(pull?.提交).toMatch(/^[0-9a-f]{40}$/)
  const { name } = await start(owner, async () => {
    await pick(page, (await inPage(owner, state.bench, 'PR')).entity_id, pull.标题)
    await titled(page, 'Review').click()
    await expect(field(page, 'commit').getByRole('textbox')).toHaveValue(pull.提交)
  }, { slug: config.review.slug })
  expect(await task(owner, name)).toMatchObject({ 类型: 'Review', 对象仓库: pull.仓库, PR: pull.编号, 提交: pull.提交 })
  await go(owner, '准备开发环境', 'review-setup', { runtime: await device(owner, config.devices[0].resource) })
  expect((await task(owner, name)).当前提交).toBe(pull.提交)
  const { run_id } = await go(owner, 'DO IT!', 'review')
  expect(await reported(owner, name, run_id, pull.提交)).toContain(`PR #${pull.编号}`)
  await shot(page, 'review-done')
})

test('C08 a copied button runs its tests on another system, and the original stays where it was', async ({ owner }) => {
  const { page, client } = owner
  test.skip(!config.elsewhere?.length, 'No other devices are configured')
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  const preset = async (cell: string) => (await client.ok<Json>('doc.read', { workspace_id: state.workspace_id, entity_id: cell })).content.payload.on.click.ui
  await open(owner, state.bench)
  const button = (await inPage(owner, state.bench, '集成测试')).entity_id
  const original = await preset(button)
  for (const { resource, name, slug, goal, agent, os } of config.elsewhere) {
    await open(owner, state.bench)
    const label = await device(owner, resource)
    if (!await inPage(owner, state.bench, name)) {
      const before = (await outline(owner)).map((e) => e.entity_id)
      await fitAll(page)
      await setCanvasMode(page, 'edit')
      const toggle = page.getByTestId('aiws-run-toggle')
      if (await toggle.getAttribute('data-interactive') === 'true') await toggle.click()
      await block(page, button).click()
      await page.keyboard.press('ControlOrMeta+c')
      await page.keyboard.press('ControlOrMeta+v')
      const made = async () => (await outline(owner)).find((e) => !before.includes(e.entity_id) && e.parent_id === state.bench && e.title === '集成测试')
      await expect.poll(async () => Boolean(await made()), { timeout: 30_000 }).toBe(true)
      const copy = (await made())!.entity_id
      await openProperties(page)
      for (const [id, value] of [['aiws-props-title', name], ['aiws-ui-preset-name', name], ['aiws-ui-preset-goal', goal], ['aiws-ui-preset-runtime', label]]) {
        await page.getByTestId(id).fill(value)
        await page.getByTestId(id).blur()
      }
      await page.getByTestId('aiws-ui-preset-os').selectOption(os)
      await expect.poll(async () => (await preset(copy)).config, { timeout: 30_000 }).toMatchObject({ name, goal, os, runtime: label })
      // off the original, where the paste put it, under the ones made before
      const box = (await block(page, copy).boundingBox())!
      await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
      await page.mouse.down()
      await page.mouse.move(box.x + box.width / 2, box.y + box.height * (1.6 + 1.2 * config.elsewhere.findIndex((one: Json) => one.resource === resource)), { steps: 12 })
      await page.mouse.up()
      await shot(page, `copied-${resource}`)
    }
    await open(owner, state.bench)
    await fitAll(page)
    const copy = (await inPage(owner, state.bench, name)).entity_id
    const made = await start(owner, () => block(page, copy).getByTestId('aiws-macro-button').click(), { slug, commit: '' })
    expect(made).toMatchObject({ 类型: '测试', 平台: os })
    for (const again of [false, true]) await go(owner, '准备开发环境', `setup-${resource}${again ? '-again' : ''}`)
    const { 所在设备, 目录, 当前提交, 环境, 仓库清单 } = await task(owner, name)
    log('elsewhere', { 所在设备, 目录, 当前提交, 环境, 仓库清单 })
    expect([所在设备, 环境]).toEqual([resource, '沿用原有目录'])
    const { run_id } = await go(owner, 'DO IT!', `report-${resource}`, { agent })
    await reported(owner, name, run_id, 当前提交)
    await shot(page, `report-${resource}`)
  }
  expect(await preset(button)).toEqual(original)
})

test('C09 a release test looks at the package it names, by its digest', async ({ owner }) => {
  const { page } = owner
  test.skip(!config.release, 'No candidate package is configured')
  const { resource, package: file, sha256, slug, goal } = config.release
  await open(owner, state.bench)
  const { name } = await start(owner, () => titled(page, '发布测试').click(), { slug, goal, package: file })
  await go(owner, '准备开发环境', 'release-setup', { runtime: await device(owner, resource) })
  expect((await task(owner, name)).包摘要).toBe(sha256)
  const { run_id } = await go(owner, 'DO IT!', 'release')
  expect(await reported(owner, name, run_id, (await task(owner, name)).当前提交)).toContain(`候选包：${file}\u3000sha256 ${sha256}`)
})

test('C10 a run stopped by hand says so, and leaves the directory as it was', async ({ owner }) => {
  const { page } = owner
  await open(owner, state.page)
  const { name } = config.development
  const before = await task(owner, name)
  await titled(page, 'DO IT!').click()
  await answer(page, { mode: '只产出报告', hint: '逐个文件说明这个仓库，写得尽量详细。' })
  await submit(page)
  const dialog = page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-run"]')
  await dialog.getByTestId('aiws-device-confirm').click({ timeout: 60_000 })
  const shown = dialog.getByTestId('aiws-device-run')
  await expect(shown).toHaveAttribute('data-state', 'running', { timeout: 120_000 })
  const run_id = (await shown.getAttribute('data-run-id'))!
  await expect.poll(async () => (await read(owner, run_id)).steps.length, { timeout: 300_000 }).toBeGreaterThan(0)
  await dialog.getByTestId('aiws-device-run-cancel').click()
  await expect(shown).toHaveAttribute('data-state', 'cancelled', { timeout: 120_000 })
  await dialog.getByTestId('aiws-device-run-done').click()
  await expect.poll(async () => (await rows(owner, 'ops')).find((o) => o.运行 === run_id)?.结果, { timeout: 60_000 }).toBe('已取消')
  const run = await read(owner, run_id)
  keep({ runs: [...(state.runs ?? []), { what: 'cancelled', run_id, state: run.state, steps: run.steps.map((s: Json) => [s.device, s.state, s.op_id]), at: new Date().toISOString() }] })
  log('cancelled', [run_id, run.state, run.steps.map((s: Json) => [s.device, s.state, s.op_id])])
  // the directory is free again and as it was
  await go(owner, '准备开发环境', 'setup-after-cancel')
  const after = await task(owner, name)
  expect([after.当前提交, after.目录]).toEqual([before.当前提交, before.目录])
})

test('C11 the Agent of the Zone makes topics of notes and Issues with a real model', async ({ owner }) => {
  const { page, client } = owner
  test.skip(!config.tidy, 'The Zone has no model to tidy with')
  const noted = '同事说导出的日志看不出是哪个版本的程序写的，排查时要来回问。另外想要一个只看最近几行的办法。'
  if (!(await outline(owner)).some((e) => e.entity_id === 'said')) {
    expect(await client.commit(ws(), [
      { op: 'entity.create', entity_id: 'said', type_id: 'buckyos.annotation', parent_id: 'backlog-content', order_key: 's', payload: { kind: 'note', body: noted, style: { look: 'sticky', color: '#fff0ac' } } },
      { op: 'entity.create', entity_id: 'said-cell', type_id: 'buckyos.cell', parent_id: 'backlog', order_key: 's', placement: { x: 940, y: 136, w: 220, h: 220 }, payload: { view: { type: 'note', version: 2 }, source_ref: { entity_id: 'said' } } },
    ] as Json)).toMatchObject({ status: 'accepted' })
  }
  const tidy = (await inPage(owner, state.bench, '整理 Topic')).source_id
  const topics = (await inPage(owner, state.bench, '主题')).source_id
  const carry = async () => {
    const before = (await client.ok<Json>('proc.list', { workspace_id: state.workspace_id, wish_id: tidy })).runs.map((one: Json) => one.run_id)
    await open(owner, state.bench)
    await fitAll(page)
    await block(page, (await inPage(owner, state.bench, '整理 Topic')).entity_id).getByTestId('aiws-wish-run').click()
    let run: Json
    await expect.poll(async () => {
      run = (await client.ok<Json>('proc.list', { workspace_id: state.workspace_id, wish_id: tidy })).runs.find((one: Json) => !before.includes(one.run_id))
      return run?.state
    }, { timeout: 1_800_000 }).toMatch(/^(succeeded|failed|interrupted)$/)
    keep({ runs: [...(state.runs ?? []), { what: 'tidy', run_id: run.run_id, state: run.state, error: run.error?.detail ?? null, at: new Date().toISOString() }] })
    log('tidy', [run.run_id, run.state, run.error?.detail ?? null, (await rows(owner, topics)).map((t) => [t.主题, t.说明, t.来源, t.状态, t.备注])])
    expect(run.state, JSON.stringify(run.error)).toBe('succeeded')
  }
  await carry()
  const made = await rows(owner, topics)
  expect(made.length).toBeGreaterThan(0)
  // where each came from: the address of the Issue, and the words of the note
  expect(JSON.stringify(made)).toMatch(/\/issues\/\d+/)
  expect(JSON.stringify(made)).toContain('看不出是哪个版本')
  // nothing of the page's own words was taken for an idea
  for (const one of made) expect(one.来源).toMatch(/\/issues\/\d+|看不出是哪个版本|只看最近几行/)
  await shot(page, 'topics')
  // a remark of the owner stays when it is asked again
  const row = (await client.table(ws(), { source_id: topics, limit: 50 })).rows[0] as Json
  expect(await client.commit(ws(), [{ op: 'table.set_values', source_id: topics, values: [{ record_id: row.record_id, field_id: 'note', value: '主人：下周做', expect: { rev: row.revs.note ?? 0 } }] }] as Json)).toMatchObject({ status: 'accepted' })
  await carry()
  const again = await rows(owner, topics)
  expect(again.find((t) => t._id === row.record_id)?.备注).toBe('主人：下周做')
  expect(new Set(again.map((t) => t.主题)).size).toBe(again.length)
})
