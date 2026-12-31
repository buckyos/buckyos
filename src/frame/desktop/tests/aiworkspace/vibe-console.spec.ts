/* The VibeCoding console (src/tools/buckyos-agent/aiws-packages/vibe-coding/console): a workspace of ordinary Blocks made
 * from the packed template. Its macros run as they are packed: the front-end ones in the page, the background ones with
 * the lab Agent, whose device commands start the console's own project tool on real Git repositories. */

import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import type { Page } from '@playwright/test'
import { Lab } from '../../../../../test/aiws_vibe_coding/rehearsal/lab.mjs'
import { asUser, expect, openProperties, openWorkspacePage, setCanvasMode, test, wishRun, type Api } from './fixtures'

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
  await field(page, 'goal').getByRole('textbox').fill('登录失败时自动重试一次')
  await field(page, 'hint').getByRole('textbox').fill('只试一次')
  await submit(page)
  await expect(note(page)).toContainText('已保存')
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
  await page.reload()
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
  prompts: string[] = []
  /** The console's project tool, as an administrator installs it: the device runs the approved program and arguments. */
  async runJob(launch: Json, job: Json, artifacts: Json, store: string): Promise<Json> {
    if (job.id !== 'external.run') return super.runJob(launch, job, artifacts, store)
    const { binding, args } = job
    const argv = binding.argv.map((part: Json) => (typeof part === 'string' ? part : JSON.stringify(args[part.param])))
    try {
      const stdout = execFileSync(binding.program, argv, { cwd: join(binding.root, binding.cwd), encoding: 'utf8', stdio: 'pipe', env: { PATH: process.env.PATH, HOME: this.dir, ...binding.env } })
      return { ok: true, result: receipt(job, store, 0, stdout, '') }
    } catch (error) {
      const failed = error as { status: number; stdout: string; stderr: string }
      return { ok: true, result: receipt(job, store, failed.status, failed.stdout, failed.stderr) }
    }
  }
}
const receipt = (job: Json, store_id: string, exit_code: number, stdout: string, stderr: string) => ({ state: 'exited', exit_code, signal: null, stdout, stderr, stdout_truncated: false, stderr_truncated: false, truncated: false, duration_ms: 1, store_id, op_id: job.operation_id })

test.describe('with a device', () => {
  let lab: Console
  let root: string
  const SECRET = 'TOKEN=never-in-the-workspace'

  test.beforeEach(async ({ api }) => {
    lab = new Console()
    lab.repo('acme/app', 'main', { 'app.txt': 'ok\n', 'AGENTS.md': '先跑测试再提交。\n' })
    lab.repo('acme/sdk', 'main', { 'sdk.txt': 'ok\n' })
    root = join(lab.dir, 'device')
    const git = (cwd: string, ...args: string[]) => execFileSync('git', args, { cwd, stdio: 'pipe' })
    mkdirSync(join(root, 'work'), { recursive: true })
    mkdirSync(join(root, 'private'))
    writeFileSync(join(root, 'private', 'app.env'), SECRET)
    for (const name of ['app', 'sdk']) git(root, 'clone', '--quiet', join(lab.dir, '.aiws-rehearsal/origin/acme', name + '.git'), name)
    // stands in for Codex: a plan as JSON, a change with a commit, a report that leaves the code alone
    writeFileSync(join(root, 'agent.py'), `
import json, pathlib, subprocess, sys
mode, prompt = sys.argv[1], sys.stdin.read()
with open(${JSON.stringify(join(root, 'prompts.log'))}, 'a') as log: log.write(json.dumps(prompt) + '\\n')
if '"todos"' in prompt:
    old = [json.loads(line) for line in prompt.splitlines() if line.startswith('{"id"')]
    todos = [{'id': o['id'], 'title': o['title'] + '（已细化）', 'detail': o['detail']} for o in old] or [{'title': '补重试', 'detail': '改 app.txt'}, {'title': '写测试', 'detail': '跑一遍'}]
    print('计划如下\\n\`\`\`json\\n' + json.dumps({'summary': '两步完成', 'todos': todos, 'drop': []}, ensure_ascii=False) + '\\n\`\`\`')
elif mode == 'change':
    pathlib.Path('app.txt').write_text('retry\\n')
    subprocess.run(['git', '-c', 'user.name=t', '-c', 'user.email=t@example.test', 'commit', '-qam', 'retry'], check=True)
    print('已加上重试，测试通过。')
else:
    print('回归通过，没有修改代码。')
`)
    writeFileSync(join(root, 'config.json'), JSON.stringify({
      root: join(root, 'work'), private: { 'app.env': join(root, 'private', 'app.env') },
      repos: { app: { checkout: join(root, 'app'), base: 'main' }, sdk: { checkout: join(root, 'sdk'), base: 'main' } },
      agents: { codex: { change: ['python3', join(root, 'agent.py'), 'change'], report: ['python3', join(root, 'agent.py'), 'report'] } },
    }))
    await lab.start({ port: process.env.AIWS_E2E_AGENT_PORT!, service: api.base, token: 'tok-coder', machines: [{ runtime_id: 'rt_ood', name: 'OOD1', os: 'linux' }] })
  })
  test.afterEach(() => lab.close())

  const confirm = async (page: Page, state = 'succeeded') => {
    const dialog = run(page)
    await dialog.getByTestId('aiws-device-confirm').click()
    await expect(dialog.getByTestId('aiws-device-run')).toHaveAttribute('data-state', state, { timeout: 60_000 })
  }
  const done = async (page: Page) => { await run(page).getByTestId('aiws-device-run-done').click(); await expect(run(page)).toHaveCount(0) }

  test('from Issues to topics, a prepared directory, a plan, one change and one report', async ({ page, api }) => {
    test.setTimeout(420_000)
    const ws = await create(page, api, `console device ${Date.now()}`)
    const id = ws.workspace_id
    const seeded = await api.commit(ALICE, ws, [
      { op: 'table.insert_records', source_id: 'repos', records: [
        { record_id: 'r1', values: { name: 'app', url: 'https://github.com/acme/app', base: 'main', main: true, issues: true, pulls: true, place: 'sibling' } },
        { record_id: 'r2', values: { name: 'sdk', url: 'https://github.com/acme/sdk', base: 'main', issues: false, pulls: false, place: 'sibling' } },
      ] },
      { op: 'table.insert_records', source_id: 'files', records: [{ record_id: 'f1', values: { name: 'app.env', repo: 'app', path: 'config/.env', required: true } }] },
    ])
    expect(seeded.status, JSON.stringify(seeded)).toBe('accepted')

    // the owner approves one Linux device and the read-only GitHub commands, then publishes the macros
    const settings = await api.rpc(ALICE, 'macro.commands', { workspace_id: id })
    const agent = settings.agents[0].agent_id
    const github = lab.binding('rt_ood', ['acme/app', 'acme/sdk'])
    const saved = await api.rpc(ALICE, 'macro.grant', { workspace_id: id, revision: settings.revision, grants: [
      ...[['github.issues', 60], ['github.pulls', 40], ['github.pull', 50]].map(([command, max_calls]) => ({ id: command, version: 1, resource: 'github', max_calls, agent, schedule: false, binding: github })),
      { id: 'external.run', version: 1, resource: 'linux', max_calls: 1, agent, schedule: false, binding: {
        runtime_id: 'rt_dev', executor_id: 'exec-dev', profile_id: 'dev', account: 'developer', os: 'linux', name: '工作机', root: '/', cwd: '.', program: execFileSync('which', ['python3'], { encoding: 'utf8' }).trim(),
        argv: [TOOL, join(root, 'config.json'), { param: 'request', type: 'json' }], env: {}, timeout_ms: 600000, max_output_bytes: 131072,
      } },
    ] })
    expect(saved.ok, JSON.stringify(saved)).toBe(true)
    for (const key of ['issues', 'pulls', 'setup', 'plan', 'run']) {
      const published = await api.rpc(ALICE, 'macro.publish', { workspace_id: id, wish_id: `back-${key}`, open: true, subjects: [] })
      expect(published.release?.state, JSON.stringify(published)).toBe('open')
    }

    // Issues come into the unplanned page
    lab.github((state: Json) => { state.repos['acme/app'].issues = [{ number: 7, state: 'open', updated: '2026-01-01T00:00:00Z', author: 'dev', title: '登录会失败', body: '希望再试一次' }] })
    await open(page, ws, 'backlog')
    await titled(page, '同步 Issue').click()
    await expect.poll(async () => await rows(api, id, 'issues'), { timeout: 60_000 }).toMatchObject([{ 标题: '登录会失败', 仓库: 'app', 编号: 7, 处理: '待整理' }])
    await shot(page, 'backlog')

    // the request each version has: carried out by the Agent, no macro, into this version's own topics
    await open(page, ws, 'config')
    const bench = await newVersion(page, api, ws, '0.8.0')
    await expect(titled(page, '启动开发')).toBeVisible({ timeout: 20_000 })
    const tidy = (await inPage(api, ws, bench, '整理 Topic')).source_id
    expect(tidy).not.toBe('tidy')
    const { payload, key_revs } = (await api.read(ALICE, id, tidy)).content
    expect(payload.program.language).toBe('agent')
    const asked = await api.commit(ALICE, ws, [{ op: 'entity.set_keys', entity_id: tidy, keys: [{ key: 'prompt', value: `${payload.prompt} #rows=[{"主题":"登录重试","说明":"失败后再试一次","来源":"app #7"}]`, expect: { rev: key_revs.prompt } }] }])
    expect(asked.status).toBe('accepted')
    expect(await wishRun(page, api, ALICE, id, tidy)).toMatchObject({ ok: true })
    const topics = (await inPage(api, ws, bench, '主题')).source_id
    expect(await rows(api, id, topics)).toMatchObject([{ 主题: '登录重试', 来源: 'app #7' }])
    expect(await rows(api, id, 'topics')).toEqual([])

    // a development task: its directory on the device, with the private file, the Agent's notes, no secret in the workspace
    await newTask(page, api, ws, '启动开发', { name: '登录重试', goal: '登录失败时重试一次', slug: 'login-retry' }, '0.8.0')
    const task = async () => (await rows(api, id, 'tasks')).find((t) => t.名称 === '登录重试')
    await expect(titled(page, '准备开发环境')).toBeVisible({ timeout: 20_000 })
    await titled(page, '准备开发环境').click()
    await expect(run(page).locator('[data-param="runtime"] option')).toHaveText(['工作机 · Linux'])
    await shot(page, 'setup')
    await confirm(page)
    await done(page)
    const home = join(root, 'work', '0.8.0', 'login-retry')
    expect(await task()).toMatchObject({ Runtime: 'linux', 目录: home, 分支: 'feature/0.8.0/login-retry', 环境: '已准备' })
    expect((await task())['Agent 说明']).toContain('先跑测试再提交')
    expect(readFileSync(join(home, 'app/config/.env'), 'utf8')).toBe(SECRET)
    expect(existsSync(join(home, 'sdk/sdk.txt'))).toBe(true)
    await titled(page, '准备开发环境').click()
    await confirm(page)
    await done(page)
    await expect.poll(async () => (await task()).环境).toBe('沿用原有目录')

    // a plan, made again with one more wish: the same two lines
    for (const hint of ['先补测试', '写细一点']) {
      await titled(page, '生成或调整计划').click()
      await field(page, 'hint').getByRole('textbox').fill(hint)
      await form(page).getByTestId('aiws-ui-submit').click()
      await confirm(page)
      await done(page)
    }
    const todos = await rows(api, id, 'todos')
    expect(todos.map((t) => t.任务项).sort()).toEqual(['写测试（已细化）', '补重试（已细化）'])

    // one line of it carried out
    await pick(page, '补重试')
    await titled(page, '执行 TODO').click()
    await expect(field(page, 'todo')).toContainText('补重试')
    await field(page, 'hint').getByRole('textbox').fill('只改 app')
    await shot(page, 'run-form')
    await form(page).getByTestId('aiws-ui-submit').click()
    await expect(run(page).getByTestId('aiws-device-command-template')).toContainText('workspace.py')
    await shot(page, 'run-confirm')
    await confirm(page)
    await shot(page, 'run-done')
    await done(page)
    expect(readFileSync(join(home, 'app/app.txt'), 'utf8')).toBe('retry\n')
    expect(readFileSync(join(root, 'app/app.txt'), 'utf8')).toBe('ok\n')
    expect((await rows(api, id, 'todos')).find((t) => t.任务项.startsWith('补重试'))).toMatchObject({ 状态: '进行中' })
    await expect.poll(async () => (await task()).状态).toBe('待确认')
    await shot(page, 'task-done')

    // a test that only reports
    await open(page, ws, bench)
    await newTask(page, api, ws, '集成测试', { slug: 'regression' }, '0.8.0')
    await expect(titled(page, '准备开发环境')).toBeVisible({ timeout: 20_000 })
    await titled(page, '准备开发环境').click()
    await confirm(page)
    await done(page)
    await titled(page, '执行 TODO').click()
    await expect(field(page, 'mode').getByRole('combobox')).toHaveValue('只产出报告')
    await form(page).getByTestId('aiws-ui-submit').click()
    await confirm(page)
    await done(page)

    // each start is one line, with its kind, its wish, its goal, the run and what came of it
    const ops = await rows(api, id, 'ops')
    expect(ops.map((o) => [o.对象, o.操作, o.结果]).sort()).toEqual([
      ['登录重试', '准备环境', '已准备'], ['登录重试', '准备环境', '沿用原有目录'],
      ['登录重试', '生成计划', '新增 0，调整 2'], ['登录重试', '生成计划', '新增 2，调整 0'],
      ['补重试（已细化）', '执行', '有新改动，待确认'],
      ['集成测试', '准备环境', '已准备'], ['集成测试', '执行（只产出报告）', '已产出报告'],
    ].sort())
    expect(new Set(ops.map((o) => o.运行)).size).toBe(ops.length)
    const change = ops.find((o) => o.操作 === '执行')
    expect(change).toMatchObject({ 附加意图: '只改 app', 目标: '登录失败时重试一次', 设备: 'linux', 版本: '0.8.0' })
    expect((await api.rpc(ALICE, 'proc.get', { workspace_id: id, run_id: change.运行 })).state).toBe('succeeded')

    // a pull request from the task's branch belongs to its version
    lab.github((state: Json) => { state.repos['acme/app'].pulls = [{ number: 9, state: 'OPEN', title: '登录重试', head: 'feature/0.8.0/login-retry', base: 'main', sha: 'a'.repeat(40), draft: false, author: 'dev', updated: '2026-01-02T00:00:00Z', body: '' }] })
    await open(page, ws, bench)
    await titled(page, '同步 PR').click()
    await expect.poll(async () => await rows(api, id, 'pulls'), { timeout: 60_000 }).toMatchObject([{ 编号: 9, 状态: '待 Review', 版本: '0.8.0' }])

    // the content of the private file and where the device keeps it are in no table and no prompt
    const everything = JSON.stringify(await Promise.all(['tasks', 'todos', 'ops', 'files', 'repos'].map((name) => rows(api, id, name))))
    expect(everything + readFileSync(join(root, 'prompts.log'), 'utf8')).not.toContain('never-in-the-workspace')
    expect(everything).not.toContain(join(root, 'private'))
  })
})
