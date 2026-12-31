/* The VibeCoding console (src/tools/buckyos-agent/aiws-packages/vibe-coding/console): a workspace of ordinary Blocks made
 * from the packed template. Its macros run as they are packed: the front-end ones in the page, the background ones with
 * the lab Agent, whose device commands start the console's own project tool on real Git repositories. */

import { execFileSync, spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { once } from 'node:events'
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import type { Page } from '@playwright/test'
import { Lab } from '../../../../../test/aiws_vibe_coding/rehearsal/lab.mjs'
import { asUser, expect, fitAll, openProperties, openWorkspacePage, setCanvasMode, test, wishRun, type Api } from './fixtures'

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any
const ALICE = 'tok-alice'
const TOOL = resolve('../../tools/buckyos-agent/aiws-packages/vibe-coding/console/device/workspace.py')
const packed = process.env.AIWS_E2E_PIKG?.includes('vibe-coding') && process.env.AIWS_E2E_PACKAGE_VERSION?.startsWith('0.2.')

test.skip(!packed, 'Set AIWS_E2E_PIKG and AIWS_E2E_PACKAGE_VERSION to the packed console (make.ts --console)')

const block = (page: Page, id: string) => page.getByTestId(`aiws-canvas-block-${id}`)
const titled = (page: Page, title: string) => page.getByTestId('aiws-macro-button').filter({ hasText: new RegExp(`^${title}$`) })
const form = (page: Page) => page.locator('[data-testid="aiws-wish-dialog"][data-kind="ui-form"]')
const field = (page: Page, name: string) => form(page).getByTestId(`aiws-ui-field-${name}`)
const note = (page: Page) => page.getByTestId('aiws-ui-note')
const run = (page: Page) => page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-run"], [data-testid="aiws-wish-dialog"]').first()
const pick = async (page: Page, text: string) => {
  const row = page.getByTestId('aiws-row').filter({ hasText: text }).first()
  await row.getByRole('gridcell').first().click()
  await expect(row).toHaveAttribute('data-picked', 'true')
}
const shot = async (page: Page, name: string) => { if (process.env.AIWS_SHOTS) await page.screenshot({ path: `${process.env.AIWS_SHOTS}/console-${name}.png` }) }

async function rows(api: Api, workspace_id: string, source_id: string): Promise<Json[]> {
  const { fields } = (await api.read(ALICE, workspace_id, source_id)).content
  const page = await api.table(ALICE, workspace_id, { source_id, limit: 500 })
  return page.rows.map((row: Json) => ({ _id: row.record_id, ...Object.fromEntries(fields.map((f: Json) => [f.name, f.options?.find((o: Json) => o.option_id === row.values[f.field_id])?.label ?? row.values[f.field_id]])) }))
}
const outline = async (api: Api, workspace_id: string): Promise<Json[]> => (await api.rpc(ALICE, 'doc.outline', { workspace_id })).entities.filter((e: Json) => !e.deleted)

async function create(page: Page, api: Api, title: string): Promise<{ workspace_id: string; epoch: string }> {
  page.setDefaultTimeout(30_000)
  await asUser(page, ALICE)
  // nobody installed it: it is in the library because the product brings it
  const offered = (await api.rpc(ALICE, 'ext.list_library', {})).packages.filter((one: Json) => one.pkg_id === 'vibe-coding.buckyos.bns.did')
  expect(offered.map((one: Json) => [one.version, one.origin])).toEqual([[process.env.AIWS_E2E_PACKAGE_VERSION, 'system']])
  await page.goto('/workspace')
  await page.getByTestId('aiws-new').click()
  await page.getByTestId('aiws-template-category-development').click()
  const template = page.getByTestId('aiws-template-lib-vibe-coding.buckyos.bns.did-vibe-coding')
  await expect(template).toHaveText('VibeCoding 控制台', { timeout: 90_000 })
  await template.click()
  await page.getByTestId('aiws-template-workspace-title').fill(title)
  await page.getByTestId('aiws-create-template').click()
  await expect(titled(page, '新建版本')).toBeVisible({ timeout: 60_000 })
  return (await api.rpc(ALICE, 'ws.list', {})).workspaces.find((one: Json) => one.title === title)
}
async function open(page: Page, ws: { workspace_id: string }, id: string) {
  await openWorkspacePage(page, ALICE, ws.workspace_id, id)
  await setCanvasMode(page, 'view')
}
async function newVersion(page: Page, api: Api, ws: { workspace_id: string }, name: string): Promise<string> {
  await titled(page, '新建版本').click()
  await field(page, 'name').getByRole('textbox').fill(name)
  await form(page).getByTestId('aiws-ui-submit').click()
  await expect.poll(async () => (await rows(api, ws.workspace_id, 'versions')).find((v) => v.名称 === name)?.工作台?.entity_id).toBeTruthy()
  return (await rows(api, ws.workspace_id, 'versions')).find((v) => v.名称 === name).工作台.entity_id
}
async function newTask(page: Page, api: Api, ws: { workspace_id: string }, button: string, values: Record<string, string>, version: string): Promise<Json> {
  await titled(page, button).click()
  return askTask(page, api, ws, values, version)
}
async function askTask(page: Page, api: Api, ws: { workspace_id: string }, values: Record<string, string>, version: string): Promise<Json> {
  for (const [name, value] of Object.entries(values)) {
    if (name === 'kind' || name === 'os') await field(page, name).getByRole('combobox').selectOption(value)
    else if (name === 'runtime') await field(page, name).getByRole('combobox').selectOption({ label: value })
    else await field(page, name).getByRole('textbox').fill(value)
  }
  const name = await field(page, 'name').getByRole('textbox').inputValue()
  await submit(page)
  const mine = async () => (await rows(api, ws.workspace_id, 'tasks')).find((t) => t.名称 === name && t.版本 === version)
  await expect.poll(mine).toBeTruthy()
  await expect(titled(page, 'DO IT!')).toBeVisible({ timeout: 20_000 })
  return mine()
}
const submit = (page: Page) => form(page).getByTestId('aiws-ui-submit').click()
const inPage = async (api: Api, ws: { workspace_id: string }, page: string, title: string) => (await outline(api, ws.workspace_id)).find((e) => e.parent_id === page && e.title === title)
/** A link in a text, as a reader follows it. */
const follow = (page: Page, text: string) => page.locator('.aiws-object-link').filter({ hasText: new RegExp(`^${text}$`) }).first().click()
const drag = async (page: Page, from: { x: number; y: number }, to: { x: number; y: number }) => {
  await page.mouse.move(from.x, from.y)
  await page.mouse.down()
  await page.mouse.move((from.x + to.x) / 2, (from.y + to.y) / 2, { steps: 6 })
  await page.mouse.move(to.x, to.y, { steps: 6 })
  await page.mouse.up()
}
const boxOf = async (page: Page, id: string) => (await block(page, id).boundingBox())!
/** Design mode of the page in front: buttons are Blocks to select, not to press. */
async function designing(page: Page) {
  await setCanvasMode(page, 'edit')
  const toggle = page.getByTestId('aiws-run-toggle')
  if (await toggle.count() && await toggle.getAttribute('data-interactive') === 'true') await toggle.click()
}
/** The links to task pages on a workbench, by the page they open. */
const entries = async (api: Api, ws: { workspace_id: string }, bench: string): Promise<Record<string, Json>> => {
  const all = await outline(api, ws.workspace_id)
  const found: Record<string, Json> = {}
  for (const cell of all.filter((e) => e.parent_id === bench && e.view_type === 'richtext')) {
    const target = /"entity_id":"([^"]+)"/.exec(JSON.stringify((await api.read(ALICE, ws.workspace_id, cell.source_id)).content.content))?.[1]
    if (target) found[target] = cell
  }
  return found
}

test('versions and tasks are pages of ordinary Blocks: no device, no Agent, nothing mixed between two versions', async ({ page, api }) => {
  test.setTimeout(420_000)
  const ws = await create(page, api, `console ${Date.now()}`)
  const id = ws.workspace_id
  await shot(page, 'config')
  await setCanvasMode(page, 'view')
  // a repository
  await titled(page, '添加仓库').click()
  await field(page, 'name').getByRole('textbox').fill('app')
  await field(page, 'url').getByRole('textbox').fill('https://token@github.com/acme/app')
  await field(page, 'main').getByRole('checkbox').check()
  await submit(page)
  await expect(page.getByTestId('aiws-ui-error')).toContainText('https://github.com/')
  await page.getByTestId('aiws-ui-back').click()
  await field(page, 'url').getByRole('textbox').fill('https://github.com/acme/app')
  await submit(page)
  await expect.poll(async () => await rows(api, id, 'repos')).toMatchObject([{ 名称: 'app', 主仓: true, '同步 Issue': true, 布局: '同级目录' }])

  // a version is a folder with its workbench and its record; the task pages come later
  const bench = await newVersion(page, api, ws, '0.8.0')
  await expect(titled(page, '开始开发')).toBeVisible({ timeout: 20_000 })
  await shot(page, 'bench')
  const all = await outline(api, id)
  const folder = all.find((e) => e.entity_id === bench).parent_id
  expect(all.find((e) => e.entity_id === folder)).toMatchObject({ kind: 'folder', title: '0.8.0' })
  expect(all.filter((e) => e.parent_id === folder).map((e) => e.title).sort()).toEqual(['工作台', '操作记录'])
  expect((await rows(api, id, 'versions'))[0]).toMatchObject({ 名称: '0.8.0', 默认: true, 状态: '进行中' })
  expect([await rows(api, id, 'tasks'), await rows(api, id, 'ops')]).toEqual([[], []])

  // from a topic of this version
  const topics = (await inPage(api, ws, bench, '主题')).source_id
  expect(topics).not.toBe('topics')
  const added = await api.commit(ALICE, ws, [{ op: 'table.insert_records', source_id: topics, records: [{ record_id: 'n1', values: { name: '登录重试', detail: '失败后自动再试一次', from: 'app #7 https://github.com/acme/app/issues/7' } }] }])
  expect(added.status, JSON.stringify(added)).toBe('accepted')
  await pick(page, '登录重试')
  await titled(page, '开始开发').click()
  await expect(field(page, 'name').getByRole('textbox')).toHaveValue('登录重试')
  await expect(field(page, 'from').getByRole('textbox')).toHaveValue(/app #7/)
  await shot(page, 'new-task')
  const task = await askTask(page, api, ws, { goal: '登录失败时自动重试', slug: 'login-retry' }, '0.8.0')
  await expect(page.getByText('登录失败时自动重试').first()).toBeVisible()
  await shot(page, 'task')
  expect(task).toMatchObject({ 名称: '登录重试', 类型: '开发', 状态: '未开始', 平台: '不限', 英文名: 'login-retry', 版本: '0.8.0' })
  expect((await outline(api, id)).find((e) => e.entity_id === task.任务页.entity_id)).toMatchObject({ parent_id: folder, title: '登录重试' })

  // the goal and the state are operations of their own, each leaves its line; no directory yet
  await titled(page, 'DO IT!').click()
  await expect(note(page)).toContainText('准备开发环境')
  await titled(page, '调整目标').click()
  const goal = '登录失败时自动重试一次\n网络错误和服务端 5xx 都算失败，密码错误不重试。两次之间等一秒，第二次还失败就把原来的错误告诉用户，不要改写成别的说法。\n验收：断网点一次登录，日志里正好有两次请求。'
  await field(page, 'goal').getByRole('textbox').fill(goal)
  await field(page, 'hint').getByRole('textbox').fill('只试一次')
  await submit(page)
  await expect(note(page)).toContainText('已保存')
  // the whole goal is on the page as it was written, no line cut off
  const told = page.locator('.aiws-card-summary')
  await expect(told).toHaveText(goal)
  await expect(page.locator('.aiws-card-tail')).toHaveText('未开始')
  expect(await told.evaluate((el) => {
    const cut = (one: Element): boolean => (getComputedStyle(one).overflow !== 'visible' && (one.scrollWidth > one.clientWidth + 1 || one.scrollHeight > one.clientHeight + 1)) || [...one.children].some(cut)
    return cut(el.closest('.aiws-table-card-item')!)
  })).toBe(false)
  await shot(page, 'task-goal')
  await titled(page, '设状态').click()
  await field(page, 'state').getByRole('combobox').selectOption('进行中')
  await submit(page)
  await expect(note(page)).toContainText('进行中')
  expect((await rows(api, id, 'ops')).map((o) => [o.操作, o.结果, o.附加意图 ?? '', o.任务, o.版本]).sort()).toEqual([
    ['创建任务', '已创建', '', task.标识, '0.8.0'], ['设状态', '未开始 → 进行中', '', task.标识, '0.8.0'], ['调整目标', '已改目标', '只试一次', task.标识, '0.8.0'],
  ].sort())

  // the page is on the workbench as a link: it can be moved, stays there when the next one comes, and can go without the task
  await open(page, ws, bench)
  const link = (await entries(api, ws, bench))[task.任务页.entity_id].entity_id
  const placed = async () => (await outline(api, id)).find((e) => e.entity_id === link)?.placement
  const was = await placed()
  await designing(page)
  const box = await boxOf(page, link)
  await drag(page, { x: box.x + box.width - 12, y: box.y + box.height / 2 }, { x: box.x + box.width - 12, y: box.y + box.height / 2 + 120 })
  await expect.poll(async () => (await placed()).y).toBeGreaterThan(was.y + 60)
  const moved = await placed()
  await open(page, ws, bench)
  await newTask(page, api, ws, '开始开发', { name: '另一件事', goal: '不动布局' }, '0.8.0')
  expect(await placed()).toEqual(moved)
  await open(page, ws, bench)
  await block(page, link).locator('.aiws-object-link').click()
  await expect(page.getByText('登录失败时自动重试一次').first()).toBeVisible({ timeout: 20_000 })
  // back from a task page to its workbench by the version it shows
  await page.getByTestId('aiws-row').filter({ hasText: '0.8.0' }).last().getByRole('button', { name: '进入画布' }).click({ force: true })
  await expect(titled(page, '发布测试')).toBeVisible({ timeout: 20_000 })
  await designing(page)
  const again = await boxOf(page, link)
  await page.mouse.click(again.x + again.width - 12, again.y + again.height / 2)
  await page.keyboard.press('Delete')
  await expect.poll(placed).toBeUndefined()
  expect((await rows(api, id, 'tasks')).map((t) => t.名称).sort()).toEqual(['另一件事', '登录重试'])
  expect((await outline(api, id)).some((e) => e.entity_id === task.任务页.entity_id)).toBe(true)

  // a second version; the same name there is another task, asked twice it is the same page
  await open(page, ws, 'config')
  const second = await newVersion(page, api, ws, '0.9.0')
  await expect(titled(page, '集成测试')).toBeVisible({ timeout: 20_000 })
  await expect(page.getByTestId('aiws-row').filter({ hasText: '登录重试' })).toHaveCount(0)
  const other = await newTask(page, api, ws, '开始开发', { name: '登录重试', goal: '换一种做法' }, '0.9.0')
  expect(other.任务页.entity_id).not.toBe(task.任务页.entity_id)
  await expect(page.getByText('只试一次')).toHaveCount(0)
  await open(page, ws, second)
  await newTask(page, api, ws, '开始开发', { name: '登录重试', goal: '第三种' }, '0.9.0')
  await expect(page.getByText('换一种做法').first()).toBeVisible({ timeout: 20_000 })
  expect(await rows(api, id, 'tasks')).toHaveLength(3)

  // workbench → record → workbench → configuration, clicked in both versions: each stays in its own
  for (const [start, lines, mine] of [[bench, 4, '另一件事'], [second, 1, '登录重试']] as const) {
    await open(page, ws, start)
    await follow(page, '操作记录')
    await expect(page.getByTestId('aiws-row').filter({ hasText: '创建任务' }).filter({ hasText: mine })).toBeVisible({ timeout: 20_000 })
    await expect(page.getByTestId('aiws-row')).toHaveCount(lines)
    await follow(page, '工作台')
    await expect(titled(page, '发布测试')).toBeVisible({ timeout: 20_000 })
    await expect(page.getByTestId('aiws-row').filter({ hasText: '另一件事' })).toHaveCount(start === bench ? 1 : 0)
    await follow(page, '工作区配置')
    await expect(titled(page, '新建版本')).toBeVisible({ timeout: 20_000 })
  }

  // put away the default version, make the other one the default, bring the first back: one default, nothing lost
  const versions = async () => Object.fromEntries((await rows(api, id, 'versions')).map((v) => [v.名称, [Boolean(v.默认), Boolean(v.隐藏)]]))
  const shownIn = async (name: string) => (await outline(api, id)).find((e) => e.kind === 'folder' && e.title === name)?.unlisted !== true
  await pick(page, '0.8.0')
  await titled(page, '收起选中的版本').click()
  await expect(note(page)).toContainText('已收起')
  await expect.poll(versions).toEqual({ '0.8.0': [true, true], '0.9.0': [false, false] })
  expect(await shownIn('0.8.0')).toBe(false)
  await expect(block(page, 'versions-view').getByTestId('aiws-row').filter({ hasText: '0.8.0' })).toHaveCount(0)
  await shot(page, 'config-hidden')
  await pick(page, '0.9.0')
  await titled(page, '设为默认版本').click()
  await expect.poll(versions).toEqual({ '0.8.0': [false, true], '0.9.0': [true, false] })
  // its pages still open by their address, with what is on them
  await open(page, ws, bench)
  await expect(page.getByTestId('aiws-row').filter({ hasText: '另一件事' })).toBeVisible()
  await open(page, ws, 'config')
  await pick(page, '0.8.0')
  await titled(page, '恢复选中的版本').click()
  await expect.poll(versions).toEqual({ '0.8.0': [false, false], '0.9.0': [true, false] })
  expect(await shownIn('0.8.0')).toBe(true)
  // a name changes, what belongs together stays
  const nine = (await rows(api, id, 'versions')).find((v) => v.名称 === '0.9.0')
  const row = (await api.table(ALICE, id, { source_id: 'versions' })).rows.find((r: Json) => r.record_id === nine._id) as Json
  expect((await api.commit(ALICE, ws, [{ op: 'table.set_values', source_id: 'versions', values: [{ record_id: nine._id, field_id: 'name', value: '秋季版', expect: { rev: row.revs.name ?? 0 } }] }])).status).toBe('accepted')
  await expect(page.getByTestId('aiws-row').filter({ hasText: '秋季版' })).toBeVisible()
  await open(page, ws, second)
  await expect(page.getByTestId('aiws-row').filter({ hasText: '登录重试' })).toBeVisible()
  // too small to be read as a link, it is still called what it leads to
  const far = block(page, (await entries(api, ws, second))[other.任务页.entity_id].entity_id)
  await fitAll(page)
  await expect(far).toHaveAttribute('data-lod', 'placeholder')
  await expect(far).toHaveText('登录重试')
})

test('the person goes on designing: a copied button with its own platform, a check list for the next tasks, own diagrams that stay', async ({ page, api, context }) => {
  test.setTimeout(420_000)
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  const ws = await create(page, api, `console design ${Date.now()}`)
  const id = ws.workspace_id
  await setCanvasMode(page, 'view')
  const bench = await newVersion(page, api, ws, '0.8.0')
  await expect(titled(page, '集成测试')).toBeVisible({ timeout: 20_000 })
  const before = await newTask(page, api, ws, '集成测试', { name: '早先的测试' }, '0.8.0')
  expect(before).toMatchObject({ 类型: '测试', 平台: '不限' })

  // the test button, copied; the copy gets a title, a name, a goal and a platform in the properties
  await openWorkspacePage(page, ALICE, id, bench)
  const button = (await inPage(api, ws, bench, '集成测试')).entity_id
  const preset = async (cell: string) => (await api.read(ALICE, id, cell)).content.payload.on.click.ui
  const original = await preset(button)
  await designing(page)
  await block(page, button).click()
  await page.keyboard.press('ControlOrMeta+c')
  await page.keyboard.press('ControlOrMeta+v')
  await expect.poll(async () => (await outline(api, id)).filter((e) => e.parent_id === bench && e.title === '集成测试')).toHaveLength(2)
  const copy = (await outline(api, id)).find((e) => e.parent_id === bench && e.title === '集成测试' && e.entity_id !== button).entity_id
  await openProperties(page)
  await page.getByTestId('aiws-props-title').fill('Windows 升级回归')
  await page.getByTestId('aiws-props-title').blur()
  await page.getByTestId('aiws-ui-preset-name').fill('Windows 升级回归')
  await page.getByTestId('aiws-ui-preset-goal').fill('从 0.7.1 升级到这个版本，在 Windows 上回归')
  await page.getByTestId('aiws-ui-preset-goal').blur()
  await page.getByTestId('aiws-ui-preset-os').selectOption('Windows')
  await page.getByTestId('aiws-ui-preset-runtime').fill('Windows 开发机')
  await page.getByTestId('aiws-ui-preset-runtime').blur()
  await expect.poll(async () => (await preset(copy)).config).toMatchObject({ kind: '测试', name: 'Windows 升级回归', os: 'Windows', runtime: 'Windows 开发机' })
  await shot(page, 'design-preset')
  // both are the same macro with the same sample, and no macro was made
  expect(await preset(button)).toEqual(original)
  expect((await preset(copy)).samples).toEqual(original.samples)
  expect((await api.read(ALICE, id, copy)).content.payload.on.click.wish_id).toBe((await api.read(ALICE, id, button)).content.payload.on.click.wish_id)
  await page.getByTestId('aiws-props-close').click()

  // moved, and joined to the button it was copied from
  await page.getByTestId('aiws-canvas').press('Escape')
  const start = await boxOf(page, copy)
  const target = { x: start.x + start.width / 2 + 40, y: start.y + start.height / 2 + 130 }
  const at = (await outline(api, id)).find((e) => e.entity_id === copy).placement
  await drag(page, { x: start.x + start.width / 2, y: start.y + start.height / 2 }, target)
  await expect.poll(async () => (await outline(api, id)).find((e) => e.entity_id === copy).placement.y).toBeGreaterThan(at.y + 60)
  await page.keyboard.press('Escape')
  await page.getByTestId('aiws-tool-insert-connector').click()
  const [a, b] = [await boxOf(page, button), await boxOf(page, copy)]
  await drag(page, { x: a.x + a.width / 2, y: a.y + a.height / 2 }, { x: b.x + b.width / 2, y: b.y + b.height / 2 })
  const lines = async () => (await outline(api, id)).filter((e) => e.parent_id === bench && e.connector)
  await expect.poll(async () => (await lines()).map((e) => [e.connector.start?.entity_id, e.connector.end?.entity_id])).toEqual([[button, copy]])
  await page.keyboard.press('Escape')

  // a risk table drawn on the workbench
  await page.getByTestId('aiws-tool-table').click()
  await page.getByTestId('aiws-tool-insert-table').click()
  const canvas = (await page.getByTestId('aiws-canvas').boundingBox())!
  const tables = async (parent: string) => (await outline(api, id)).filter((e) => e.parent_id === parent && e.view_type === 'table')
  const had = (await tables(bench)).map((e) => e.entity_id)
  await page.mouse.click(canvas.x + canvas.width - 260, canvas.y + canvas.height - 180)
  await expect.poll(async () => (await tables(bench)).length).toBe(had.length + 1)
  const risks = (await tables(bench)).find((e) => !had.includes(e.entity_id))
  const writeFirst = async (source: string, text: string) => {
    const { rows: [first] } = await api.table(ALICE, id, { source_id: source, limit: 1 })
    const [column] = (await api.read(ALICE, id, source)).content.fields
    const cell = page.getByTestId(`aiws-cell-${first.record_id}-${column.field_id}`)
    await cell.dblclick()
    await cell.getByRole('textbox').fill(text)
    await cell.getByRole('textbox').press('Enter')
    await expect.poll(async () => JSON.stringify((await api.table(ALICE, id, { source_id: source })).rows)).toContain(text)
  }
  await writeFirst(risks.source_id, '升级中断')
  await shot(page, 'design-bench')

  // a check list at the end of the sample, from the menu of the page
  await openWorkspacePage(page, ALICE, id, 's-task')
  await setCanvasMode(page, 'edit')
  await page.getByText('这里的内容每个任务各有一份').click()
  await page.keyboard.press('Control+End')
  await page.keyboard.press('Enter')
  const sample = (await tables('s-task')).map((e) => e.entity_id)
  await page.keyboard.type('/表格')
  await page.getByTestId('aiws-slash-block-table').click()
  await expect.poll(async () => (await tables('s-task')).length).toBe(sample.length + 1)
  const checks = (await tables('s-task')).find((e) => !sample.includes(e.entity_id))
  await page.getByTestId(`aiws-cell-title-${checks.entity_id}`).dblclick()
  await page.getByTestId(`aiws-cell-title-input-${checks.entity_id}`).fill('验收清单')
  await page.getByTestId(`aiws-cell-title-input-${checks.entity_id}`).press('Enter')
  await expect.poll(async () => (await outline(api, id)).find((e) => e.entity_id === checks.entity_id).title).toBe('验收清单')
  await writeFirst(checks.source_id, '能升级')
  await shot(page, 'design-sample')

  // the copy and the original each make a task with a check list of its own; the one made before stays as it was
  await open(page, ws, bench)
  await block(page, copy).getByTestId('aiws-macro-button').click()
  await expect(field(page, 'goal').getByRole('textbox')).toHaveValue(/0\.7\.1/)
  await expect(field(page, 'os').getByRole('combobox')).toHaveValue('Windows')
  await expect(field(page, 'runtime').getByRole('combobox').locator('option:checked')).toHaveText('Windows 开发机')
  await shot(page, 'new-windows-task')
  const windows = await askTask(page, api, ws, {}, '0.8.0')
  await open(page, ws, bench)
  await block(page, button).getByTestId('aiws-macro-button').click()
  await expect(field(page, 'os').getByRole('combobox')).toHaveValue('不限')
  // what is asked for and the device chosen do not agree: said, and corrected
  await field(page, 'os').getByRole('combobox').selectOption('Linux')
  await field(page, 'runtime').getByRole('combobox').selectOption({ label: 'Windows 开发机' })
  await submit(page)
  await expect(page.getByTestId('aiws-ui-error')).toContainText('和想用的平台 Linux 不符')
  await page.getByTestId('aiws-ui-back').click()
  const linux = await askTask(page, api, ws, { runtime: 'Linux 开发机' }, '0.8.0')
  expect([windows, linux].map((t) => [t.名称, t.类型, t.平台, t['首选 Runtime'].selector.record_id])).toEqual([['Windows 升级回归', '测试', 'Windows', 'windows'], ['集成测试', '测试', 'Linux', 'linux']])
  const lists = await Promise.all([windows, linux, before].map((t) => inPage(api, ws, t.任务页.entity_id, '验收清单')))
  expect(lists[2]).toBeUndefined()
  expect(new Set([checks.source_id, lists[0].source_id, lists[1].source_id]).size).toBe(3)
  for (const list of lists.slice(0, 2)) expect(JSON.stringify((await api.table(ALICE, id, { source_id: list.source_id })).rows)).toContain('能升级')

  // after a reload and another version, the workbench is as it was drawn, and the next version has the sample's own
  await open(page, ws, bench)
  await expect(block(page, risks.entity_id)).toContainText('升级中断')
  await expect(block(page, copy).getByTestId('aiws-macro-button')).toHaveText('Windows 升级回归')
  await shot(page, 'design-done')
  const kept = (await outline(api, id)).filter((e) => e.parent_id === bench).map((e) => [e.entity_id, e.placement])
  await open(page, ws, 'config')
  const next = await newVersion(page, api, ws, '0.9.0')
  await expect(titled(page, '集成测试')).toBeVisible({ timeout: 20_000 })
  expect((await outline(api, id)).filter((e) => e.parent_id === bench).map((e) => [e.entity_id, e.placement])).toEqual(kept)
  expect(await inPage(api, ws, next, 'Windows 升级回归')).toBeUndefined()
  // a preset that names no Runtime of the table: the task is made, and it is said
  const after = await newTask(page, api, ws, '集成测试', { name: '下个版本的测试' }, '0.9.0')
  expect(await inPage(api, ws, after.任务页.entity_id, '验收清单')).toBeTruthy()
  expect(new Set((await rows(api, id, 'tasks')).map((t) => t.任务页.entity_id)).size).toBe(4)
})

class Console extends Lab {
  /** Every request a device got, with the device it went to. */
  jobs: { resource: string; action: string; args: Json }[] = []
  /** The console's project tool, as an administrator installs it: the device runs the approved program and arguments. */
  async runJob(launch: Json, job: Json, artifacts: Json, store: string): Promise<Json> {
    if (job.id !== 'external.run') return super.runJob(launch, job, artifacts, store)
    const { binding, args } = job
    this.jobs.push({ resource: store.slice('lab-'.length), ...args.request })
    const argv = binding.argv.map((part: Json) => (typeof part === 'string' ? part : JSON.stringify(args[part.param])))
    const child = spawn(binding.program, argv, { cwd: join(binding.root, binding.cwd), detached: true, stdio: ['ignore', 'pipe', 'pipe'], env: { PATH: process.env.PATH, HOME: this.dir, ...binding.env } })
    launch.children.add(child)
    const said = ['', '']
    child.stdout.on('data', (chunk) => { said[0] += chunk })
    child.stderr.on('data', (chunk) => { said[1] += chunk })
    const [code, signal] = await once(child, 'close')
    launch.children.delete(child)
    if (signal) throw Error('device job stopped')
    return { ok: true, result: { state: 'exited', exit_code: code, signal: null, stdout: said[0], stderr: said[1], stdout_truncated: false, stderr_truncated: false, truncated: false, duration_ms: 1, store_id: store, op_id: job.operation_id } }
  }
}

test.describe('with devices', () => {
  let lab: Console
  let git: (cwd: string, ...args: string[]) => string
  const SECRET = 'TOKEN=never-in-the-workspace'
  const root = (device: string) => join(lab.dir, device)
  const origin = (name: string) => join(lab.dir, '.aiws-rehearsal/origin/acme', name + '.git')

  /** A device of its own: its checkouts, its directory for tasks, its private files and candidate packages. */
  const device = (name: string) => {
    const at = root(name)
    for (const dir of ['work', 'private', 'packages']) mkdirSync(join(at, dir), { recursive: true })
    writeFileSync(join(at, 'private', 'app.env'), SECRET)
    for (const repo of ['app', 'sdk']) git(at, 'clone', '--quiet', origin(repo), repo)
    // stands in for Codex: a plan as JSON, a change with a commit, a report that says what it looked at
    writeFileSync(join(at, 'agent.py'), `
import json, pathlib, subprocess, sys, time
mode, prompt = sys.argv[1], sys.stdin.read()
with open(${JSON.stringify(join(at, 'prompts.log'))}, 'a') as log: log.write(json.dumps(prompt) + '\\n')
if '慢慢来' in prompt: time.sleep(60)
if '会失败' in prompt: sys.exit('额度用完了')
if '"todos"' in prompt:
    old = [json.loads(line) for line in prompt.splitlines() if line.startswith('{"id"')]
    todos = [{'id': o['id'], 'title': o['title'] + '（已细化）', 'detail': o['detail']} for o in old if o['status'] != '已完成'] or [{'title': '补重试', 'detail': '改 app.txt'}, {'title': '写测试', 'detail': '跑一遍'}]
    print('计划如下\\n\`\`\`json\\n' + json.dumps({'summary': '两步完成', 'todos': todos, 'drop': []}, ensure_ascii=False) + '\\n\`\`\`')
elif mode == 'change':
    pathlib.Path('app.txt').write_text('retry\\n')
    subprocess.run(['git', '-c', 'user.name=t', '-c', 'user.email=t@example.test', 'commit', '-qam', 'retry'], check=True)
    print('已加上重试，测试通过。')
else:
    print('在 ${name} 上看到 app.txt 是 ' + pathlib.Path('app.txt').read_text().strip())
`)
    writeFileSync(join(at, 'config.json'), JSON.stringify({
      root: join(at, 'work'), private: { 'app.env': join(at, 'private', 'app.env') }, packages: join(at, 'packages'),
      repos: { app: { checkout: join(at, 'app'), base: 'main' }, sdk: { checkout: join(at, 'sdk'), base: 'main' } },
      agents: { codex: { change: ['python3', join(at, 'agent.py'), 'change'], report: ['python3', join(at, 'agent.py'), 'report'] } },
    }))
  }

  test.beforeEach(async ({ api }) => {
    lab = new Console()
    git = (cwd, ...args) => execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@example.test', ...args], { cwd, stdio: 'pipe', encoding: 'utf8' }).trim()
    lab.repo('acme/app', 'main', { 'app.txt': 'ok\n', 'AGENTS.md': '先跑测试再提交。\n' })
    lab.repo('acme/sdk', 'main', { 'sdk.txt': 'ok\n' })
    mkdirSync(root('linux'))
    mkdirSync(root('windows'))
    device('linux')
    device('windows')
    // the second device answers as the Windows one: the tool itself is as it is installed
    writeFileSync(join(root('windows'), 'as_windows.py'), `import platform, runpy, sys\nplatform.system, platform.release = lambda: 'Windows', lambda: '11'\nsys.argv = sys.argv[1:]\nrunpy.run_path(sys.argv[0], run_name='__main__')\n`)
    await lab.start({ port: process.env.AIWS_E2E_AGENT_PORT!, service: api.base, token: 'tok-coder', machines: [{ runtime_id: 'rt_ood', name: 'OOD1', os: 'linux' }] })
  })
  test.afterEach(() => lab.close())

  /** A workspace with two repositories and a private file; its owner approves the devices and GitHub, and publishes. */
  const prepared = async (page: Page, api: Api, name: string, resources = ['linux', 'windows']) => {
    const ws = await create(page, api, `${name} ${Date.now()}`)
    const seeded = await api.commit(ALICE, ws, [
      { op: 'table.insert_records', source_id: 'repos', records: [
        { record_id: 'r1', values: { name: 'app', url: 'https://github.com/acme/app', base: 'main', main: true, issues: true, pulls: true, place: 'sibling' } },
        { record_id: 'r2', values: { name: 'sdk', url: 'https://github.com/acme/sdk', base: 'main', issues: false, pulls: false, place: 'sibling' } },
      ] },
      { op: 'table.insert_records', source_id: 'files', records: [{ record_id: 'f1', values: { name: 'app.env', repo: 'app', path: 'config/.env', required: true } }] },
    ])
    expect(seeded.status, JSON.stringify(seeded)).toBe('accepted')
    await grant(api, ws, resources)
    await setCanvasMode(page, 'view')
    return ws
  }
  /** What the owner does in 「系统命令与资源」, and then in the card of each macro. */
  const grant = async (api: Api, ws: { workspace_id: string }, resources: string[], publish = true) => {
    const settings = await api.rpc(ALICE, 'macro.commands', { workspace_id: ws.workspace_id })
    const agent = settings.agents[0].agent_id
    const program = execFileSync('which', ['python3'], { encoding: 'utf8' }).trim()
    const saved = await api.rpc(ALICE, 'macro.grant', { workspace_id: ws.workspace_id, revision: settings.revision, grants: [
      ...[['github.issues', 60], ['github.pulls', 40], ['github.pull', 50]].map(([command, max_calls]) => ({ id: command, version: 1, resource: 'github', max_calls, agent, schedule: false, binding: lab.binding('rt_ood', ['acme/app', 'acme/sdk']) })),
      ...resources.map((resource) => ({ id: 'external.run', version: 1, resource, max_calls: 1, agent, schedule: false, binding: {
        runtime_id: `rt_${resource}`, executor_id: `exec-${resource}`, profile_id: 'dev', account: 'developer', os: resource, name: `${resource} 工作机`, root: '/', cwd: '.', program,
        argv: [...(resource === 'windows' ? [join(root('windows'), 'as_windows.py')] : []), TOOL, join(root(resource), 'config.json'), { param: 'request', type: 'json' }], env: {}, timeout_ms: 600000, max_output_bytes: 131072,
      } })),
    ] })
    expect(saved.ok, JSON.stringify(saved)).toBe(true)
    for (const key of publish ? ['issues', 'pulls', 'setup', 'plan', 'run'] : []) {
      const published = await api.rpc(ALICE, 'macro.publish', { workspace_id: ws.workspace_id, wish_id: `back-${key}`, open: true, subjects: [] })
      expect(published.release?.state, JSON.stringify(published)).toBe('open')
    }
  }

  const confirm = async (page: Page, state = 'succeeded') => {
    const dialog = run(page)
    await dialog.getByTestId('aiws-device-confirm').click()
    await expect(dialog.getByTestId('aiws-device-run')).toHaveAttribute('data-state', state, { timeout: 60_000 })
  }
  const done = async (page: Page) => { await run(page).getByTestId('aiws-device-run-done').click(); await expect(run(page)).toHaveCount(0) }
  /** Press a button of the task page, answer its question, look at the confirmation and start. */
  const go = async (page: Page, button: string, values: Record<string, string> = {}, state = 'succeeded') => {
    await titled(page, button).click()
    for (const [name, value] of Object.entries(values)) {
      if (name === 'runtime') await field(page, name).getByRole('combobox').selectOption({ label: value })
      else if (name === 'mode' || name === 'agent') await field(page, name).getByRole('combobox').selectOption(value)
      else await field(page, name).getByRole('textbox').fill(value)
    }
    await submit(page)
    await confirm(page, state)
    await done(page)
  }
  const taskNamed = async (api: Api, ws: { workspace_id: string }, name: string) => (await rows(api, ws.workspace_id, 'tasks')).find((t) => t.名称 === name)
  const opsOf = async (api: Api, ws: { workspace_id: string }, name: string) => (await rows(api, ws.workspace_id, 'ops')).filter((o) => o.对象 === name)

  test('from Issues to topics, a prepared directory, a plan, one change and one report on what was changed', async ({ page, api }) => {
    test.setTimeout(420_000)
    const ws = await prepared(page, api, 'console device')
    const id = ws.workspace_id

    // the page starts without an idea of its own: there is nothing yet in what 「整理 Topic」 reads
    expect((await outline(api, id)).filter((e) => e.parent_id === 'backlog-content')).toEqual([])

    // Issues come into the unplanned page; what a person wrote stays when they are read again
    const issue = { number: 7, state: 'open', updated: '2026-01-01T00:00:00Z', author: 'dev', title: '登录会失败', body: '希望再试一次' }
    lab.github((state: Json) => { state.repos['acme/app'].issues = [issue] })
    await open(page, ws, 'backlog')
    await titled(page, '同步 Issue').click()
    await expect.poll(async () => await rows(api, id, 'issues'), { timeout: 60_000 }).toMatchObject([{ 标题: '登录会失败', 仓库: 'app', 编号: 7, 处理: '待整理' }])
    const row = (await api.table(ALICE, id, { source_id: 'issues' })).rows[0] as Json
    expect((await api.commit(ALICE, ws, [{ op: 'table.set_values', source_id: 'issues', values: [{ record_id: row.record_id, field_id: 'note', value: '先看超时', expect: { rev: row.revs.note ?? 0 } }] }])).status).toBe('accepted')
    lab.github((state: Json) => { state.repos['acme/app'].issues = [{ ...issue, title: '登录有时会失败', updated: '2026-01-02T00:00:00Z' }] })
    await titled(page, '同步 Issue').click()
    await expect.poll(async () => await rows(api, id, 'issues'), { timeout: 60_000 }).toMatchObject([{ 标题: '登录有时会失败', 人工补充: '先看超时' }])
    await expect.poll(async () => (await rows(api, id, 'ops')).map((o) => [o.操作, o.结果])).toEqual([['同步 Issue', '1 条有变化'], ['同步 Issue', '1 条有变化']])
    await shot(page, 'backlog')

    // the request each version has: carried out by the Agent, no macro, into this version's own topics
    await open(page, ws, 'config')
    const bench = await newVersion(page, api, ws, '0.8.0')
    await expect(titled(page, '开始开发')).toBeVisible({ timeout: 20_000 })
    const tidy = (await inPage(api, ws, bench, '整理 Topic')).source_id
    expect(tidy).not.toBe('tidy')
    const topics = (await inPage(api, ws, bench, '主题')).source_id
    const say = async (text: string) => {
      const { payload, key_revs } = (await api.read(ALICE, id, tidy)).content
      expect(payload.program.language).toBe('agent')
      expect((await api.commit(ALICE, ws, [{ op: 'entity.set_keys', entity_id: tidy, keys: [{ key: 'prompt', value: `${payload.prompt.split(' #rows')[0]} #rows=${text}`, expect: { rev: key_revs.prompt } }] }])).status).toBe('accepted')
      expect(await wishRun(page, api, ALICE, id, tidy)).toMatchObject({ ok: true })
    }
    await say('[{"主题":"登录重试","说明":"失败后再试一次","来源":"app #7"}]')
    expect(await rows(api, id, topics)).toMatchObject([{ 主题: '登录重试', 来源: 'app #7' }])
    expect(await rows(api, id, 'topics')).toEqual([])
    // again: the same topic, and the remark somebody made beside it
    const topic = (await api.table(ALICE, id, { source_id: topics })).rows[0] as Json
    expect((await api.commit(ALICE, ws, [{ op: 'table.set_values', source_id: topics, values: [{ record_id: topic.record_id, field_id: 'note', value: '下周做', expect: { rev: topic.revs.note ?? 0 } }] }])).status).toBe('accepted')
    await say('[{"主题":"登录重试","说明":"失败后再试一次，只试一次","来源":"app #7\\\\n便签"}]')
    expect(await rows(api, id, topics)).toMatchObject([{ 主题: '登录重试', 说明: '失败后再试一次，只试一次', 备注: '下周做' }])

    // a development task: its directory on the device, with the private file, the Agent's notes, no secret in the workspace
    await newTask(page, api, ws, '开始开发', { name: '登录重试', goal: '登录失败时重试一次', slug: 'login-retry' }, '0.8.0')
    const task = async () => taskNamed(api, ws, '登录重试')
    await titled(page, '准备开发环境').click()
    await expect(field(page, 'runtime').getByRole('combobox').locator('option')).toHaveText([/未设置/, 'Linux 开发机', 'Mac 开发机', 'Windows 开发机'])
    // the table names a Mac that nobody approved
    await field(page, 'runtime').getByRole('combobox').selectOption({ label: 'Mac 开发机' })
    await submit(page)
    await expect(page.getByTestId('aiws-ui-error')).toContainText('所选设备没有获准执行这个宏')
    await page.getByTestId('aiws-ui-back').click()
    // stopped at the question and at the confirmation: nothing went to a device
    await field(page, 'runtime').getByRole('combobox').selectOption({ label: 'Linux 开发机' })
    await submit(page)
    await expect(run(page).getByTestId('aiws-device-command-template')).toContainText('workspace.py')
    await shot(page, 'setup')
    await run(page).getByTestId('aiws-device-cancel').click()
    await expect(run(page)).toHaveCount(0)
    expect([lab.jobs, await opsOf(api, ws, '登录重试')]).toEqual([[], [expect.objectContaining({ 操作: '创建任务' })]])
    await go(page, '准备开发环境')
    const home = join(root('linux'), 'work', '0.8.0', 'login-retry')
    expect(await task()).toMatchObject({ 所在设备: 'linux', 目录: home, 分支: 'feature/0.8.0/login-retry', 环境: '已准备', 当前提交: git(home + '/app', 'rev-parse', 'HEAD') })
    expect((await task())['Agent 说明']).toContain('先跑测试再提交')
    expect(readFileSync(join(home, 'app/config/.env'), 'utf8')).toBe(SECRET)
    expect(existsSync(join(home, 'sdk/sdk.txt'))).toBe(true)
    await go(page, '准备开发环境')
    await expect.poll(async () => (await task()).环境).toBe('沿用原有目录')

    // a plan, made again with one more wish: the same two lines, the finished one as it was
    await go(page, '生成或调整计划', { hint: '先补测试' })
    const finished = (await api.table(ALICE, id, { source_id: 'todos' })).rows.find((r: Json) => r.values.title === '写测试') as Json
    expect((await api.commit(ALICE, ws, [{ op: 'table.set_values', source_id: 'todos', values: [{ record_id: finished.record_id, field_id: 'status', value: 'done', expect: { rev: finished.revs.status ?? 0 } }] }])).status).toBe('accepted')
    await go(page, '生成或调整计划', { hint: '写细一点' })
    expect((await rows(api, id, 'todos')).map((t) => [t.任务项, t.状态]).sort()).toEqual([['写测试', '已完成'], ['补重试（已细化）', '待办']])

    // one line of it carried out
    await pick(page, '补重试')
    await titled(page, 'DO IT!').click()
    await expect(field(page, 'todo')).toContainText('补重试')
    await expect(field(page, 'detail')).toContainText('改 app.txt')
    await expect(field(page, 'runtime').getByRole('combobox').locator('option:checked')).toHaveText('Linux 开发机')
    // on another device there is no directory yet
    await field(page, 'runtime').getByRole('combobox').selectOption({ label: 'Windows 开发机' })
    await submit(page)
    await expect(page.getByTestId('aiws-ui-error')).toContainText('还没有准备')
    await page.getByTestId('aiws-ui-back').click()
    await field(page, 'runtime').getByRole('combobox').selectOption({ label: 'Linux 开发机' })
    await field(page, 'hint').getByRole('textbox').fill('只改 app')
    await shot(page, 'run-form')
    await submit(page)
    await expect(run(page).getByTestId('aiws-device-command-template')).toContainText('workspace.py')
    await shot(page, 'run-confirm')
    const before = lab.jobs.length
    await run(page).getByTestId('aiws-device-confirm').dblclick()
    await expect(run(page).getByTestId('aiws-device-run')).toHaveAttribute('data-state', 'succeeded', { timeout: 60_000 })
    await shot(page, 'run-done')
    await done(page)
    expect(lab.jobs.length).toBe(before + 1)
    expect(readFileSync(join(home, 'app/app.txt'), 'utf8')).toBe('retry\n')
    expect(readFileSync(join(root('linux'), 'app/app.txt'), 'utf8')).toBe('ok\n')
    expect((await rows(api, id, 'todos')).find((t) => t.任务项.startsWith('补重试'))).toMatchObject({ 状态: '进行中' })
    await expect.poll(async () => (await task()).状态).toBe('待确认')
    const made = git(home + '/app', 'rev-parse', 'HEAD')
    expect((await task()).当前提交).toBe(made)
    await shot(page, 'task-done')

    // a test of what this task made, chosen in the list: the commit, not the target branch
    await open(page, ws, bench)
    await fitAll(page)
    await block(page, (await inPage(api, ws, bench, '任务')).entity_id).getByTestId('aiws-row').filter({ hasText: '登录重试' }).getByRole('gridcell').first().click()
    await titled(page, '集成测试').click()
    await expect(field(page, 'commit').getByRole('textbox')).toHaveValue(made)
    await askTask(page, api, ws, { slug: 'regression' }, '0.8.0')
    await go(page, '准备开发环境')
    expect(await taskNamed(api, ws, '集成测试')).toMatchObject({ 所在设备: 'linux', 当前提交: made, 环境: '已准备' })
    expect((await taskNamed(api, ws, '集成测试')).分支 ?? '').toBe('')
    await titled(page, 'DO IT!').click()
    await expect(form(page)).toContainText('没有选中 TODO')
    await expect(field(page, 'mode').getByRole('combobox')).toHaveValue('只产出报告')
    await submit(page)
    await confirm(page)
    await done(page)
    const report = (await opsOf(api, ws, '集成测试')).find((o) => o.操作 === '执行（只产出报告）')
    expect(report.报告).toContain('app.txt 是 retry')
    expect(report.报告).toContain(`提交 ${made}`)

    // each start is one line, with its kind, its wish, its goal, the run and what came of it
    const ops = await rows(api, id, 'ops')
    expect(ops.filter((o) => o.对象).map((o) => [o.对象, o.操作, o.结果]).sort()).toEqual([
      ['登录重试', '创建任务', '已创建'], ['登录重试', '准备环境', '已准备'], ['登录重试', '准备环境', '沿用原有目录'],
      ['登录重试', '生成计划', '新增 0，调整 1'], ['登录重试', '生成计划', '新增 2，调整 0'],
      ['补重试（已细化）', '执行', '有新改动，待确认'],
      ['集成测试', '创建任务', '已创建'], ['集成测试', '准备环境', '已准备'], ['集成测试', '执行（只产出报告）', '已产出报告'],
    ].sort())
    const started = ops.filter((o) => o.运行)
    expect(new Set(started.map((o) => o.运行)).size).toBe(started.length)
    expect(lab.jobs).toHaveLength(started.filter((o) => !o.操作.startsWith('同步')).length)
    const change = ops.find((o) => o.操作 === '执行')
    expect(change).toMatchObject({ 附加意图: '只改 app', 目标: '登录失败时重试一次', 设备: 'Linux 开发机', 版本: '0.8.0' })
    expect(change.报告).toContain('新增 1 个提交')

    // the content of the private file and where the device keeps it are in no table and no prompt
    const everything = JSON.stringify(await Promise.all(['tasks', 'todos', 'ops', 'files', 'repos'].map((name) => rows(api, id, name))))
    expect(everything + readFileSync(join(root('linux'), 'prompts.log'), 'utf8')).not.toContain('never-in-the-workspace')
    expect(everything).not.toContain(join(root('linux'), 'private'))

    // the device is gone; the run is read again from its line in the record of the version
    lab.close()
    await page.reload()
    await open(page, ws, bench)
    await follow(page, '操作记录')
    await expect(titled(page, '查看运行')).toBeVisible({ timeout: 20_000 })
    await page.getByTestId('aiws-row').filter({ hasText: '创建任务' }).filter({ hasText: '登录重试' }).getByRole('gridcell').first().click()
    await titled(page, '查看运行').click()
    await expect(note(page)).toContainText('没有启动运行')
    await page.getByTestId('aiws-row').filter({ hasText: '有新改动，待确认' }).getByRole('gridcell').first().click()
    await titled(page, '查看运行').click()
    const past = page.locator('[data-testid="aiws-wish-dialog"][data-kind="ui-run"]')
    await expect(past.getByTestId('aiws-device-run')).toHaveAttribute('data-run-id', change.运行)
    await expect(past.getByTestId('aiws-device-run')).toHaveAttribute('data-state', 'succeeded')
    for (const given of ['只改 app', '登录重试', '补重试（已细化）']) await expect(past.getByTestId('aiws-ui-run-given')).toContainText(given)
    await past.locator('details summary').first().click()
    await expect(past.locator('[data-stream="stdout"]').first()).toContainText('已加上重试')
    await shot(page, 'history')
    await past.getByTestId('aiws-ui-run-close').click()
  })

  test('the copied button runs on Windows, the original where it was; the other device is never taken instead', async ({ page, api, context }) => {
    test.setTimeout(420_000)
    await context.grantPermissions(['clipboard-read', 'clipboard-write'])
    // Windows is not approved yet
    const ws = await prepared(page, api, 'console windows', ['linux'])
    const id = ws.workspace_id
    const bench = await newVersion(page, api, ws, '0.8.0')
    await expect(titled(page, '集成测试')).toBeVisible({ timeout: 20_000 })
    const button = (await inPage(api, ws, bench, '集成测试')).entity_id
    await designing(page)
    await block(page, button).click()
    await page.keyboard.press('ControlOrMeta+c')
    await page.keyboard.press('ControlOrMeta+v')
    await expect.poll(async () => (await outline(api, id)).filter((e) => e.parent_id === bench && e.title === '集成测试')).toHaveLength(2)
    const copy = (await outline(api, id)).find((e) => e.parent_id === bench && e.title === '集成测试' && e.entity_id !== button).entity_id
    await openProperties(page)
    for (const [testId, value] of [['aiws-props-title', 'Windows 升级回归'], ['aiws-ui-preset-name', 'Windows 升级回归'], ['aiws-ui-preset-goal', '从 0.7.1 升级，在 Windows 上回归']] as const) {
      await page.getByTestId(testId).fill(value)
      await page.getByTestId(testId).blur()
    }
    await page.getByTestId('aiws-ui-preset-os').selectOption('Windows')
    await expect.poll(async () => (await api.read(ALICE, id, copy)).content.payload.on.click.ui.config?.os).toBe('Windows')
    // off the original, where the paste put it
    const start = await boxOf(page, copy)
    await drag(page, { x: start.x + start.width / 2, y: start.y + start.height / 2 }, { x: start.x + start.width / 2, y: start.y + start.height / 2 + 110 })
    await expect.poll(async () => (await boxOf(page, copy)).y).toBeGreaterThan(start.y + 60)

    // the task is made all the same; what is missing is said when it is to run, and nothing goes to Linux
    await open(page, ws, bench)
    await block(page, copy).getByTestId('aiws-macro-button').click()
    const windows = await askTask(page, api, ws, { slug: 'windows' }, '0.8.0')
    await titled(page, 'DO IT!').click()
    await expect(note(page)).toContainText('请先点「准备开发环境」')
    await titled(page, '准备开发环境').click()
    await expect(field(page, 'os')).toContainText('Windows')
    await expect(field(page, 'runtime').getByRole('combobox').locator('option')).toHaveText([/未设置/, 'Windows 开发机'])
    await submit(page)
    await expect(page.getByTestId('aiws-ui-error')).toContainText('所选设备没有获准执行这个宏')
    await page.keyboard.press('Escape')
    expect(lab.jobs).toEqual([])

    // approved: the copy runs there, the original on Linux
    await grant(api, ws, ['linux', 'windows'])
    await page.reload()
    await open(page, ws, windows.任务页.entity_id)
    await go(page, '准备开发环境')
    await go(page, 'DO IT!')
    await shot(page, 'windows-task')
    await open(page, ws, bench)
    await block(page, button).getByTestId('aiws-macro-button').click()
    const linux = await askTask(page, api, ws, { os: 'Linux', slug: 'linux' }, '0.8.0')
    await go(page, '准备开发环境')
    await go(page, 'DO IT!')
    expect(linux.任务页.entity_id).not.toBe(windows.任务页.entity_id)
    expect(lab.jobs.map((job) => [job.resource, job.action])).toEqual([['windows', 'setup'], ['windows', 'run'], ['linux', 'setup'], ['linux', 'run']])
    for (const [name, resource, system] of [['Windows 升级回归', 'windows', 'Windows 11'], ['集成测试', 'linux', 'Linux ']]) {
      const task = await taskNamed(api, ws, name)
      expect(task).toMatchObject({ 所在设备: resource, 目录: join(root(resource), 'work', '0.8.0', resource) })
      const [ran] = (await opsOf(api, ws, name)).filter((o) => o.操作.startsWith('执行'))
      expect(ran.报告).toContain(`在 ${resource} 上看到`)
      expect(ran.报告).toContain(system)
      expect((await api.rpc(ALICE, 'proc.get', { workspace_id: id, run_id: ran.运行 })).state).toBe('succeeded')
    }

    // moved to another platform: the directory over there is not enough, it is prepared here first
    await titled(page, '调整目标').click()
    await field(page, 'os').getByRole('combobox').selectOption('Windows')
    await submit(page)
    await expect(note(page)).toContainText('已保存')
    await titled(page, 'DO IT!').click()
    await expect(note(page)).toContainText('任务想用 Windows')
    expect(lab.jobs).toHaveLength(4)
    await go(page, '准备开发环境')
    expect(await taskNamed(api, ws, '集成测试')).toMatchObject({ 所在设备: 'windows', 环境: '已准备' })

    // a table that says a device is something else than it is: refused there
    const runtime = (await api.table(ALICE, id, { source_id: 'runtimes' })).rows.find((r: Json) => r.record_id === 'linux') as Json
    expect((await api.commit(ALICE, ws, [{ op: 'table.set_values', source_id: 'runtimes', values: [{ record_id: 'linux', field_id: 'os', value: 'macos', expect: { rev: runtime.revs.os ?? 0 } }] }])).status).toBe('accepted')
    await open(page, ws, bench)
    await newTask(page, api, ws, '开始开发', { name: '写错的表', goal: '看看', os: 'macOS', slug: 'wrong' }, '0.8.0')
    await go(page, '准备开发环境', { runtime: 'Linux 开发机' }, 'failed')
    await expect.poll(async () => (await opsOf(api, ws, '写错的表')).find((o) => o.操作 === '准备环境')?.结果).toBe('失败')
    expect((await opsOf(api, ws, '写错的表')).find((o) => o.操作 === '准备环境').报告).toContain('这台设备的系统是 Linux')
  })

  test('a review looks at the pull request chosen, a release test at the package named, and what moved on is not taken', async ({ page, api }) => {
    test.setTimeout(420_000)
    const ws = await prepared(page, api, 'console review')
    const id = ws.workspace_id
    // two branches of the same name in two repositories; the pull requests are of both
    const work = join(lab.dir, 'someone')
    mkdirSync(work)
    const push = (repo: string, number: number, text: string) => {
      if (!existsSync(join(work, repo))) git(work, 'clone', '--quiet', origin(repo), repo)
      git(join(work, repo), 'checkout', '--quiet', '-B', 'retry')
      writeFileSync(join(work, repo, 'app.txt'), text + '\n')
      git(join(work, repo), 'add', '-A')
      git(join(work, repo), 'commit', '--quiet', '-m', text)
      git(join(work, repo), 'push', '--quiet', '--force', 'origin', `HEAD:refs/pull/${number}/head`)
      return git(join(work, repo), 'rev-parse', 'HEAD')
    }
    const heads = { app: push('app', 9, 'from the pull request'), sdk: push('sdk', 9, 'another repository') }
    const listed = (repo: string, sha: string) => lab.github((state: Json) => { state.repos[`acme/${repo}`].pulls = [{ number: 9, state: 'OPEN', title: `${repo} 的重试`, head: 'retry', base: 'main', sha, draft: false, author: 'dev', updated: '2026-01-02T00:00:00Z', body: '' }] })
    listed('app', heads.app)
    listed('sdk', heads.sdk)
    const repo = (await api.table(ALICE, id, { source_id: 'repos' })).rows.find((r: Json) => r.record_id === 'r2') as Json
    expect((await api.commit(ALICE, ws, [{ op: 'table.set_values', source_id: 'repos', values: [{ record_id: 'r2', field_id: 'pulls', value: true, expect: { rev: repo.revs.pulls ?? 0 } }] }])).status).toBe('accepted')

    const bench = await newVersion(page, api, ws, '0.8.0')
    await expect(titled(page, '同步 PR')).toBeVisible({ timeout: 20_000 })
    await fitAll(page)
    await titled(page, '同步 PR').click()
    await expect.poll(async () => (await rows(api, id, 'pulls')).map((p) => [p.仓库, p.编号, p.状态, p.版本, p.提交]).sort(), { timeout: 60_000 }).toEqual([['app', 9, '待 Review', '0.8.0', heads.app], ['sdk', 9, '待 Review', '0.8.0', heads.sdk]])
    await expect.poll(async () => (await rows(api, id, 'ops')).map((o) => [o.操作, o.结果, o.版本])).toEqual([['同步 PR', '2 条有变化', '0.8.0']])
    await pick(page, 'app 的重试')
    await titled(page, 'Review').click()
    await expect(field(page, 'commit').getByRole('textbox')).toHaveValue(heads.app)
    await expect(field(page, 'from').getByRole('textbox')).toHaveValue(/app #9/)
    await askTask(page, api, ws, { slug: 'review' }, '0.8.0')
    expect(await taskNamed(api, ws, 'app 的重试')).toMatchObject({ 类型: 'Review', 对象仓库: 'app', PR: 9, 提交: heads.app })
    await go(page, '准备开发环境')
    await go(page, 'DO IT!')
    const reviewed = async () => (await opsOf(api, ws, 'app 的重试')).filter((o) => o.操作.startsWith('执行') && o.结果 === '已产出报告')
    expect((await reviewed())[0].报告).toContain('app.txt 是 from the pull request')
    expect((await reviewed())[0].报告).toContain(`仓库 app 的 PR #9，提交 ${heads.app}`)
    expect(readFileSync(join(root('linux'), 'prompts.log'), 'utf8')).toContain(JSON.stringify(`审查对象：仓库 app 的 PR #9，提交 ${heads.app}`).slice(1, -1).replace(/[^ -~]/g, (c) => '\\u' + c.charCodeAt(0).toString(16).padStart(4, '0')))

    // new commits, known here after the next sync: the old directory is not reviewed as if it were them
    const next = push('app', 9, 'pushed later')
    listed('app', next)
    await open(page, ws, bench)
    await fitAll(page)
    await titled(page, '同步 PR').click()
    await expect.poll(async () => (await rows(api, id, 'pulls')).find((p) => p.仓库 === 'app').提交, { timeout: 60_000 }).toBe(next)
    await open(page, ws, (await taskNamed(api, ws, 'app 的重试')).任务页.entity_id)
    const sent = lab.jobs.length
    await go(page, 'DO IT!', {}, 'failed')
    expect(lab.jobs).toHaveLength(sent)
    await titled(page, '调整目标').click()
    await field(page, 'commit').getByRole('textbox').fill(next)
    await submit(page)
    await expect(note(page)).toContainText('再点一次「准备开发环境」')
    await titled(page, 'DO IT!').click()
    await expect(note(page)).toContainText('要重新准备')
    await go(page, '准备开发环境')
    expect((await taskNamed(api, ws, 'app 的重试')).环境).toBe('已换到新的提交')
    await go(page, 'DO IT!')
    expect((await reviewed()).map((o) => o.报告).join()).toContain('app.txt 是 pushed later')

    // a candidate package: named, found on the device, kept by its digest
    const file = join(root('linux'), 'packages', 'app-0.8.pkg')
    await open(page, ws, bench)
    await newTask(page, api, ws, '发布测试', { package: 'app-0.8.pkg', slug: 'release' }, '0.8.0')
    await go(page, '准备开发环境', {}, 'failed')
    await expect.poll(async () => (await opsOf(api, ws, '发布测试')).find((o) => o.操作 === '准备环境')?.报告).toContain('没有 app-0.8.pkg')
    writeFileSync(file, 'candidate one')
    await go(page, '准备开发环境')
    const digest = (await taskNamed(api, ws, '发布测试')).包摘要
    expect(digest).toBe(createHash('sha256').update('candidate one').digest('hex'))
    await go(page, 'DO IT!')
    expect((await opsOf(api, ws, '发布测试')).find((o) => o.结果 === '已产出报告').报告).toContain(`候选包：app-0.8.pkg\u3000sha256 ${digest}`)
    writeFileSync(file, 'candidate two')
    await go(page, 'DO IT!', {}, 'failed')
    await expect.poll(async () => (await opsOf(api, ws, '发布测试')).find((o) => o.结果 === '失败' && o.操作.startsWith('执行'))?.报告).toContain('不是同一个')
  })

  test('cancelled, failed, taken back: each says so in its line, and nothing goes out twice', async ({ page, api }) => {
    test.setTimeout(420_000)
    const ws = await prepared(page, api, 'console endings')
    const id = ws.workspace_id
    const bench = await newVersion(page, api, ws, '0.8.0')
    await expect(titled(page, '开始开发')).toBeVisible({ timeout: 20_000 })
    const task = await newTask(page, api, ws, '开始开发', { name: '重试', goal: '登录失败时重试', slug: 'retry' }, '0.8.0')
    await go(page, '准备开发环境')
    const line = async (hint: string) => (await rows(api, id, 'ops')).find((o) => o.附加意图 === hint)

    // stopped while it runs, with the window closed in between
    await titled(page, 'DO IT!').click()
    await expect(form(page)).toContainText('按整个目标执行？')
    await field(page, 'hint').getByRole('textbox').fill('慢慢来')
    await submit(page)
    await run(page).getByTestId('aiws-device-confirm').click()
    await expect(run(page).getByTestId('aiws-device-run')).toHaveAttribute('data-state', /running|queued|snapshotting/)
    await page.keyboard.press('Escape')
    await expect.poll(async () => (await line('慢慢来'))?.运行).toBeTruthy()
    expect((await line('慢慢来')).结果 ?? '').toBe('')
    // another tab of the same person, from the line
    await page.reload()
    await open(page, ws, task.任务页.entity_id)
    await page.getByTestId('aiws-row').filter({ hasText: '慢慢来' }).getByRole('gridcell').first().click()
    await titled(page, '查看运行').click()
    const past = page.locator('[data-testid="aiws-wish-dialog"][data-kind="ui-run"]')
    await past.getByTestId('aiws-device-run-cancel').click()
    await expect(past.getByTestId('aiws-device-run')).toHaveAttribute('data-state', 'cancelled', { timeout: 30_000 })
    await past.getByTestId('aiws-ui-run-close').click()
    await expect.poll(async () => (await line('慢慢来')).结果).toBe('已取消')
    expect(readFileSync(join(root('linux'), 'work/0.8.0/retry/app/app.txt'), 'utf8')).toBe('ok\n')

    // the Agent could not
    await go(page, 'DO IT!', { hint: '会失败' }, 'failed')
    await expect.poll(async () => (await line('会失败')).结果).toBe('失败')
    expect((await line('会失败')).报告).toContain('额度用完了')

    // the device is taken back between the question and the confirmation
    const sent = lab.jobs.length
    await titled(page, 'DO IT!').click()
    await field(page, 'hint').getByRole('textbox').fill('已撤销')
    await submit(page)
    await expect(run(page).getByTestId('aiws-device-confirm')).toBeVisible()
    await grant(api, ws, ['windows'], false)
    await run(page).getByTestId('aiws-device-confirm').click()
    await expect(run(page)).toContainText(/没有获准|撤销|重新/, { timeout: 20_000 })
    expect(lab.jobs).toHaveLength(sent)
    expect(await line('已撤销')).toBeUndefined()

    // a required private file is not there: named, and what needs it does not start
    await grant(api, ws, ['linux', 'windows'])
    await page.reload()
    rmSync(join(root('linux'), 'private', 'app.env'))
    await open(page, ws, bench)
    await newTask(page, api, ws, '开始开发', { name: '缺文件', goal: '看看', slug: 'missing' }, '0.8.0')
    await go(page, '准备开发环境')
    expect((await taskNamed(api, ws, '缺文件')).环境).toBe('缺少私有文件：app.env')
    const prepared_ = lab.jobs.length
    await titled(page, 'DO IT!').click()
    await expect(note(page)).toContainText('缺少私有文件：app.env')
    await titled(page, '生成或调整计划').click()
    await expect(note(page)).toContainText('缺少私有文件：app.env')
    expect(lab.jobs).toHaveLength(prepared_)
  })

  test('a prompt and the macro that prepares, rewritten in the workspace: the next run uses them, the macro once its owner publishes it', async ({ page, api }) => {
    test.setTimeout(420_000)
    const ws = await prepared(page, api, 'console rewritten', ['linux'])
    const id = ws.workspace_id
    await newVersion(page, api, ws, '0.8.0')
    await expect(titled(page, '开始开发')).toBeVisible({ timeout: 20_000 })
    const task = await newTask(page, api, ws, '开始开发', { name: '重试', goal: '登录失败时重试', slug: 'retry' }, '0.8.0')
    await go(page, '准备开发环境')
    const asked = () => (readFileSync(join(root('linux'), 'prompts.log'), 'utf8').trim().split('\n').map((one) => JSON.parse(one)) as string[]).at(-1)

    await open(page, ws, 'config')
    await setCanvasMode(page, 'edit')
    const cell = page.getByTestId(/^aiws-cell-run-/).filter({ hasText: '在当前任务目录里完成下面这一项' })
    await cell.dblclick()
    await page.keyboard.press('ControlOrMeta+a')
    await page.keyboard.insertText('只做「{{TODO}}」，提交说明用英文写。')
    await page.keyboard.press('ControlOrMeta+Enter')
    await expect.poll(async () => (await rows(api, id, 'prompts')).find((one) => one.操作 === '执行')?.提示词).toBe('只做「{{TODO}}」，提交说明用英文写。')

    // the macro that prepares, opened by its name on the same page: two more words in what it leaves in the task
    const made = page.locator('.aiws-object-link').filter({ hasText: /^准备开发环境$/ })
    await expect(made).toHaveCount(2)
    await made.last().click()
    await page.getByTestId('aiws-dm-macro-page-code').click()
    await page.getByTestId('aiws-wish-program-start-edit').click()
    if (await page.getByTestId('aiws-wish-invalidate-ok').count()) await page.getByTestId('aiws-wish-invalidate-ok').click()
    const editor = page.getByTestId('aiws-wish-program-edit')
    await editor.fill((await editor.inputValue()).replace("'沿用原有目录'", "'沿用原有目录（团队版）'"))
    await page.getByTestId('aiws-wish-program-save').click()
    await expect(editor).toHaveCount(0)
    await shot(page, 'rewritten')

    await open(page, ws, task.任务页.entity_id)
    await go(page, 'DO IT!')
    expect(asked()).toBe('只做「登录失败时重试」，提交说明用英文写。')
    // what the owner published goes on until the owner publishes the new text
    await go(page, '准备开发环境')
    expect((await taskNamed(api, ws, '重试')).环境).toBe('沿用原有目录')
    const published = await api.rpc(ALICE, 'macro.publish', { workspace_id: id, wish_id: 'back-setup', open: true, subjects: [] })
    expect(published.release?.state, JSON.stringify(published)).toBe('open')
    await go(page, '准备开发环境')
    expect((await taskNamed(api, ws, '重试')).环境).toBe('沿用原有目录（团队版）')
  })
})
