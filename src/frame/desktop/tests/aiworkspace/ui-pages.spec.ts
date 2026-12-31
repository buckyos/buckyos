/* Front-end macros that make pages from a sample canvas and write rows (notepads/aiws-vibe-coding-console-todo.md P1):
 * one commit with the rights of the person who pressed, no device or Agent, the same page for the same key. */

import type { Page } from '@playwright/test'
import { ALICE, BOB, frontWish } from './commandMacros'
import { expect, openProperties, openWorkspacePage, setCanvasMode, test, type Api } from './fixtures'

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any

const CONTRACT = {
  dialogs: { ask: { title: '创建任务', submit: '创建', fields: [
    { name: 'title', type: 'line', title: '名称' },
    { name: 'kind', type: 'enum', title: '类型', values: ['开发', '测试'] },
  ] } },
  samples: { task: { title: '任务样板' } },
  tables: { tasks: { title: '任务表' } },
  config: { kind: { type: 'enum', title: '默认类型', values: ['开发', '测试'], default: '开发' }, column: { type: 'line', title: '状态列', default: '状态' } },
}
const MAIN = `
export default async function main(ui) {
  const answer = await ui.dialog('ask', { title: '', kind: ui.config.kind })
  if (answer.cancelled) return
  const { title, kind } = answer.values
  const page = await ui.createPage('task', {
    key: title, title, params: { task: title }, open: true,
    rows: { tasks: [{ key: title, fields: { 名称: title, 类型: kind, [ui.config.column]: '未开始', 版本: ui.page.params.version, 页面: ui.newPage } }] },
  })
  return ui.notice(page.created ? '已创建' : '已经建过，打开原来的页面')
}
`
const text = (field_id: string, name: string) => ({ field_id, name, type: 'text' })

/** Folder `v` with the workbench `bench`; `samples` with the page tasks are made from: its goal and check list are each
 * page's own, its records start empty, and it shows the row of the shared `tasks` its parameter names. */
async function workbench(api: Api, name: string) {
  const ws = await api.rpc(ALICE, 'ws.create', { title: name }) as { workspace_id: string; epoch: string }
  const folder = (id: string, order_key: string, title: string) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.container', parent_id: 'surfaces', order_key, name: title, payload: { kind: 'folder', title } })
  const page = (id: string, parent_id: string, title: string, mode: string, params: object) => [
    { op: 'entity.create', entity_id: `${id}-content`, type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: id, payload: { kind: 'folder', system: 'surface_content', surface_id: id, title } },
    { op: 'entity.create', entity_id: id, type_id: 'buckyos.container', parent_id, order_key: 'a', name: title, payload: { kind: 'surface', layout: { mode }, title, content_folder_id: `${id}-content`, config: { params } } },
  ]
  const table = (id: string, title: string, fields: object[]) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.table-source', parent_id: 'one-content', order_key: id, name: title, payload: { fields } })
  const cell = (id: string, parent_id: string, order_key: string, payload: object, placement?: object) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id, order_key, ...(placement ? { placement } : {}), payload })
  const view = (source: string, more: object = {}) => ({ view: { type: 'table' }, source_ref: { entity_id: source }, ...more })
  const done = await api.commit(ALICE, ws, [
    folder('v', 'a', '0.8'), folder('samples', 'b', '样板'),
    ...page('bench', 'v', '工作台', 'free', { embedded: true, definitions: [{ id: 'version', type: 'text', default: 'v0.8' }] }),
    ...page('one', 'samples', '任务', 'flow', { embedded: true, definitions: [{ id: 'task', type: 'text', default: '样板' }] }),
    { op: 'entity.create', entity_id: 'tasks', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'a', name: '任务', payload: { fields: [
      text('name', '名称'), { field_id: 'kind', name: '类型', type: 'select', options: [{ option_id: 'dev', label: '开发' }, { option_id: 'test', label: '测试' }] },
      text('state', '状态'), text('version', '版本'), { field_id: 'page', name: '页面', type: 'object_ref', ref_purpose: 'canvas', nullable: true },
    ] } },
    { op: 'entity.create', entity_id: 'goal-text', type_id: 'buckyos.richtext', parent_id: 'one-content', order_key: 'a', name: '目标', payload: { content: { type: 'doc', content: [{ type: 'paragraph', attrs: { block_id: 'p1' }, content: [{ type: 'text', text: '写下目标' }] }] } } },
    table('checks', '验收清单', [text('item', '检查项')]), table('records', '执行记录', [text('what', '内容')]),
    { op: 'table.insert_records', source_id: 'checks', records: [{ record_id: 'c1', values: { item: '能登录' } }] },
    { op: 'table.insert_records', source_id: 'records', records: [{ record_id: 'r1', values: { what: '样板自己的记录' } }] },
    cell('goal', 'one', 'a', { title: '目标', view: { type: 'richtext' }, source_ref: { entity_id: 'goal-text' } }),
    cell('row', 'one', 'b', view('tasks', { title: '任务信息', filter: { op: 'cmp', field_id: 'name', operator: 'eq', value: { $param: 'task' } } })),
    cell('checks-view', 'one', 'c', view('checks', { title: '验收清单' })),
    cell('records-view', 'one', 'd', view('records', { title: '执行记录' })),
    await frontWish(api, ws.workspace_id, 'front', '创建任务', CONTRACT, MAIN).then((op) => ({ ...op, parent_id: 'data', payload: { ...op.payload, output: undefined } })),
    cell('list', 'bench', 'a', view('tasks', { title: '全部任务' }), { x: 0, y: 0, w: 760, h: 260 }),
    cell('btn', 'bench', 'b', { title: '创建任务', view: { type: 'button' }, on: { click: { kind: 'wish', wish_id: 'front' } } }, { x: 0, y: 300, w: 240, h: 60 }),
  ].map((op) => JSON.parse(JSON.stringify(op))))
  expect(done.status, JSON.stringify(done)).toBe('accepted')
  return ws
}

const block = (page: Page, id: string) => page.locator(`[data-block-id="${id}"], [data-cell-id="${id}"]`).first()
const form = (page: Page) => page.locator('[data-testid="aiws-wish-dialog"][data-kind="ui-form"]')
const note = (page: Page) => page.getByTestId('aiws-ui-note')
const taskOf = async (api: Api, ws: { workspace_id: string }, name: string): Promise<Json> => (await api.table(ALICE, ws.workspace_id, { source_id: 'tasks' })).rows.find((r) => r.values.name === name)
const pageOf = async (api: Api, ws: { workspace_id: string }, name: string): Promise<string> => (await taskOf(api, ws, name))?.values.page?.entity_id
const taskRow = (page: Page, name: string) => page.getByTestId('aiws-row').filter({ hasText: name }).first()
const blocksOf = async (api: Api, ws: { workspace_id: string }, id: string): Promise<Json[]> => (await api.rpc(ALICE, 'doc.outline', { workspace_id: ws.workspace_id })).entities.filter((e: Json) => e.parent_id === id && !e.deleted)
const itemsOf = async (api: Api, ws: { workspace_id: string }, page: string, title: string): Promise<string[]> => {
  const cell = (await blocksOf(api, ws, page)).find((e) => e.title === title)
  return (await api.table(ALICE, ws.workspace_id, { source_id: cell.source_id })).rows.map((r) => String(Object.values(r.values)[0]))
}

async function create(page: Page, title: string) {
  await block(page, 'btn').getByTestId('aiws-macro-button').click()
  await form(page).getByTestId('aiws-ui-field-title').getByRole('textbox').fill(title)
  await form(page).getByTestId('aiws-ui-submit').click()
}

test('a button makes task pages from a sample anybody can redesign: own data, empty records, one row that links it', async ({ page, api }) => {
  test.slow()
  const ws = await workbench(api, `ui pages ${Date.now()}`)
  // what a copy gets is set on the sample's Blocks
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'one')
  await block(page, 'records-view').click()
  await openProperties(page)
  await page.getByTestId('aiws-props-ownership').selectOption('fresh')
  await expect.poll(async () => (await api.read(ALICE, ws.workspace_id, 'records-view')).content.payload.data_ownership).toBe('fresh')

  await openWorkspacePage(page, ALICE, ws.workspace_id, 'bench')
  await block(page, 'btn').click()
  await openProperties(page)
  await expect(page.getByTestId('aiws-ui-unbound-task')).toBeVisible()
  await page.getByTestId('aiws-ui-bind-task').selectOption('one')
  await page.getByTestId('aiws-ui-bind-tasks').selectOption('tasks')
  const data = page.getByTestId('aiws-ui-sample-data')
  await expect(data.locator('[data-how="own"]')).toContainText('目标')
  await expect(data.locator('[data-how="own"]')).toContainText('验收清单')
  await expect(data.locator('[data-how="fresh"]')).toContainText('执行记录')
  await expect(data.locator('[data-how="shared"]')).toContainText('任务')
  await expect.poll(async () => (await api.read(ALICE, ws.workspace_id, 'btn')).content.payload.on.click.ui).toEqual({ samples: { task: { entity_id: 'one' } }, tables: { tasks: { entity_id: 'tasks' } } })
  await page.getByTestId('aiws-props-close').click()

  await setCanvasMode(page, 'view')
  await create(page, '登录')
  await expect.poll(() => pageOf(api, ws, '登录')).toBeTruthy()
  const made = await pageOf(api, ws, '登录')
  const outline = (await api.rpc(ALICE, 'doc.outline', { workspace_id: ws.workspace_id })).entities as Json[]
  expect(outline.find((e) => e.entity_id === made)).toMatchObject({ parent_id: 'v', title: '登录' })
  // the page is open, its Blocks filled for this task
  await expect(taskRow(page, '登录')).toBeVisible({ timeout: 15_000 })
  await expect(page.getByText('写下目标')).toBeVisible()
  if (process.env.AIWS_SHOTS) await page.screenshot({ path: `${process.env.AIWS_SHOTS}/ui-page.png` })
  expect(await itemsOf(api, ws, made, '验收清单')).toEqual(['能登录'])
  expect(await itemsOf(api, ws, made, '执行记录')).toEqual([])
  expect(await itemsOf(api, ws, 'one', '执行记录')).toEqual(['样板自己的记录'])
  expect((await taskOf(api, ws, '登录')).values).toMatchObject({ kind: 'dev', version: 'v0.8', state: '未开始' })

  // the sample gets another check; the page made before has its own changes
  const checks = (await blocksOf(api, ws, made)).find((e) => e.title === '验收清单').source_id
  for (const [source_id, item] of [['checks', '能升级'], [checks, '自己加的']]) {
    expect((await api.commit(ALICE, ws, [{ op: 'table.insert_records', source_id, records: [{ record_id: 'c9', values: { item } }] }])).status).toBe('accepted')
  }
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'bench')
  await setCanvasMode(page, 'view')
  await create(page, '注销')
  await expect.poll(() => pageOf(api, ws, '注销')).toBeTruthy()
  expect(await itemsOf(api, ws, await pageOf(api, ws, '注销'), '验收清单')).toEqual(['能登录', '能升级'])

  // the same task again opens the page there is
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'bench')
  await setCanvasMode(page, 'view')
  await create(page, '登录')
  await expect(taskRow(page, '登录')).toBeVisible({ timeout: 15_000 })
  expect(await pageOf(api, ws, '登录')).toBe(made)
  expect(await itemsOf(api, ws, made, '验收清单')).toEqual(['能登录', '自己加的'])
  expect((await api.table(ALICE, ws.workspace_id, { source_id: 'tasks' })).rows).toHaveLength(2)
})

test('a page that cannot be made whole leaves nothing, and needs the right to add pages', async ({ page, api }) => {
  const ws = await workbench(api, `ui pages refused ${Date.now()}`)
  const count = async () => ((await api.rpc(ALICE, 'doc.outline', { workspace_id: ws.workspace_id })).entities as Json[]).length
  const bind = async (config: object) => {
    const { key_revs } = (await api.read(ALICE, ws.workspace_id, 'btn')).content
    expect((await api.commit(ALICE, ws, [{ op: 'entity.set_keys', entity_id: 'btn', keys: [{ key: 'on', value: { click: { kind: 'wish', wish_id: 'front', ui: { samples: { task: { entity_id: 'one' } }, tables: { tasks: { entity_id: 'tasks' } }, config } } }, expect: { rev: key_revs.on } }] }])).status).toBe('accepted')
  }
  await bind({ column: '没有这一列' })
  const before = await count()
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'bench')
  await setCanvasMode(page, 'view')
  await create(page, '登录')
  const failed = page.locator('[data-testid="aiws-wish-dialog"][data-kind="ui-failed"]')
  await expect(failed.getByTestId('aiws-ui-error')).toContainText('没有这一列')
  expect(await count()).toBe(before)
  // what was typed is still there
  await failed.getByTestId('aiws-ui-back').click()
  await expect(form(page).getByTestId('aiws-ui-field-title').getByRole('textbox')).toHaveValue('登录')
  await page.keyboard.press('Escape')
  await expect(form(page)).toHaveCount(0)

  expect((await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: '/', allow: ['read', 'update'] }] })).ok).toBe(true)
  await openWorkspacePage(page, BOB, ws.workspace_id, 'bench')
  await setCanvasMode(page, 'view')
  await create(page, '登录')
  await expect(failed.getByTestId('aiws-ui-error')).toContainText('没有在这里新建页面的权限')
  expect(await count()).toBe(before)
  await expect(note(page)).toHaveCount(0)
})

const UI = { samples: { task: { entity_id: 'one' } }, tables: { tasks: { entity_id: 'tasks' } } }
const wish = async (api: Api, workspace_id: string, id: string, title: string, contract: object, main: string) => {
  const op = await frontWish(api, workspace_id, id, title, contract, main)
  return { ...op, parent_id: 'data', payload: { ...op.payload, output: undefined } }
}
const pressButton = (id: string, parent_id: string, order_key: string, title: string, wish_id: string, ui: object, placement?: object) =>
  ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id, order_key, ...(placement ? { placement } : {}), payload: { title, view: { type: 'button' }, on: { click: { kind: 'wish', wish_id, ui } } } })
const press = (page: Page, id: string) => block(page, id).getByTestId('aiws-macro-button').click()

test('a new page leaves a link where its button is: a Block like any other, below what is there, once for each page', async ({ page, api }) => {
  test.slow()
  const ws = await workbench(api, `ui page links ${Date.now()}`)
  const MAKE = `
export default async function main(ui) {
  const answer = await ui.dialog('ask', { title: '', kind: '开发' })
  if (answer.cancelled) return
  const { title } = answer.values
  await ui.createPage('task', { key: title, title, params: { task: title }, link: true, rows: { tasks: [{ key: title, fields: { 名称: title, 页面: ui.newPage } }] } })
}
`
  expect((await api.commit(ALICE, ws, [
    await wish(api, ws.workspace_id, 'make', '创建并留链接', CONTRACT, MAKE),
    pressButton('mk', 'bench', 'c', '创建并留链接', 'make', UI, { x: 300, y: 300, w: 240, h: 60 }),
    { op: 'entity.create', entity_id: 'under', type_id: 'buckyos.cell', parent_id: 'bench', order_key: 'd', placement: { x: 320, y: 380, w: 200, h: 100 }, payload: { view: { type: 'button' }, title: '占着位置' } },
    pressButton('mk-flow', 'one', 'e', '创建并留链接', 'make', UI),
  ].map((op) => JSON.parse(JSON.stringify(op))))).status).toBe('accepted')
  const before = await blocksOf(api, ws, 'bench')
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'bench')
  await setCanvasMode(page, 'view')
  const make = async (id: string, title: string) => {
    await press(page, id)
    await form(page).getByTestId('aiws-ui-field-title').getByRole('textbox').fill(title)
    await form(page).getByTestId('aiws-ui-submit').click()
    await expect(form(page)).toHaveCount(0)
    await expect.poll(() => pageOf(api, ws, title)).toBeTruthy()
  }
  await make('mk', '登录')
  await make('mk', '注销')
  await make('mk', '登录')
  const after = await blocksOf(api, ws, 'bench')
  const links = after.filter((e) => !before.some((b) => b.entity_id === e.entity_id))
  expect(links).toHaveLength(2)
  for (const b of before) expect(after.find((e) => e.entity_id === b.entity_id)?.placement).toEqual(b.placement)
  const boxes = after.map((e) => e.placement)
  for (const [i, a] of boxes.entries()) for (const b of boxes.slice(i + 1)) expect(a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h, JSON.stringify([a, b])).toBe(false)
  expect(links.map((e) => e.placement.x)).toEqual([300, 300])

  // it says what the page is called, and a click opens it
  const made = await pageOf(api, ws, '登录')
  const { key_revs } = (await api.read(ALICE, ws.workspace_id, made)).content
  expect((await api.commit(ALICE, ws, [{ op: 'entity.set_keys', entity_id: made, keys: [{ key: 'title', value: '登录和注册', expect: { rev: key_revs.title ?? 0 } }] }])).status).toBe('accepted')
  if (process.env.AIWS_SHOTS) await page.screenshot({ path: `${process.env.AIWS_SHOTS}/ui-page-links.png` })
  await page.locator('.aiws-object-link', { hasText: '登录和注册' }).click()
  await expect(taskRow(page, '登录')).toBeVisible({ timeout: 15_000 })
  await expect(page.locator('[data-surface-id]').first()).toHaveAttribute('data-surface-id', made)

  // on a flow page it comes right after the button
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'one')
  await setCanvasMode(page, 'view')
  await make('mk-flow', '退款')
  expect((await blocksOf(api, ws, 'one')).sort((a, b) => (a.order_key < b.order_key ? -1 : 1)).map((e) => e.entity_id).slice(-2)[0]).toBe('mk-flow')
  await page.locator('.aiws-object-link', { hasText: '退款' }).click()
  await expect(taskRow(page, '退款')).toBeVisible({ timeout: 15_000 })
})

test('the folder of a page leaves the canvas navigation with the row that says so; its links, the search and "show all" still reach it', async ({ page, api }) => {
  const ws = await workbench(api, `ui page folder ${Date.now()}`)
  const contract = { blocks: { list: { kind: 'records', title: '任务列表', shown: true } }, tables: { tasks: {} }, config: { listed: { type: 'boolean', default: false } } }
  const HIDE = `
export default async function main(ui) {
  const [row] = await ui.block('list').records()
  await ui.save({ tasks: [{ id: row.record_id, fields: { 状态: ui.config.listed ? '进行中' : '已收起' } }] }, { pages: [{ page: row.fields.页面, folder: true, listed: ui.config.listed }] })
}
`
  const ui = (listed: boolean) => ({ blocks: { list: { cell_id: 'list' } }, tables: UI.tables, config: { listed } })
  const made = await api.commit(ALICE, ws, [
    { op: 'table.insert_records', source_id: 'tasks', records: [{ record_id: 't1', values: { name: '0.8', page: { entity_id: 'bench' } } }] },
    { op: 'entity.create', entity_id: 'home-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'h', payload: { kind: 'folder', system: 'surface_content', surface_id: 'home', title: '首页' } },
    { op: 'entity.create', entity_id: 'home', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'c', name: '首页', payload: { kind: 'surface', layout: { mode: 'flow' }, title: '首页', content_folder_id: 'home-content' } },
    await wish(api, ws.workspace_id, 'hide', '收起', contract, HIDE),
    pressButton('hide-btn', 'bench', 'c', '收起', 'hide', ui(false), { x: 300, y: 300, w: 240, h: 60 }),
    pressButton('show-btn', 'bench', 'd', '恢复', 'hide', ui(true), { x: 600, y: 300, w: 240, h: 60 }),
  ].map((op) => JSON.parse(JSON.stringify(op))))
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const listed = async () => (await api.rpc(ALICE, 'doc.outline', { workspace_id: ws.workspace_id })).entities.find((e: Json) => e.entity_id === 'v').unlisted !== true
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'bench')
  await setCanvasMode(page, 'view')
  await press(page, 'hide-btn')
  await expect.poll(async () => (await taskOf(api, ws, '0.8')).values.state).toBe('已收起')
  expect(await listed()).toBe(false)
  await page.getByTestId('aiws-surface-switch').click()
  const list = page.getByTestId('aiws-surface-list')
  await expect(list.getByTestId('aiws-surface-item-home')).toBeVisible()
  await expect(list.getByTestId('aiws-surface-folder-v')).toHaveCount(0)
  await expect(list.getByTestId('aiws-surface-item-bench')).toHaveCount(0)
  await list.getByTestId('aiws-surface-search').fill('工作台')
  await expect(list.getByTestId('aiws-surface-item-bench')).toBeVisible()
  await list.getByTestId('aiws-surface-search').fill('')
  await list.getByTestId('aiws-surface-show-all').click()
  await expect(list.getByTestId('aiws-surface-folder-v').getByTestId('aiws-surface-unlisted')).toBeVisible()
  await list.getByTestId('aiws-surface-item-bench').click()
  await press(page, 'show-btn')
  await expect.poll(async () => (await taskOf(api, ws, '0.8')).values.state).toBe('进行中')
  expect(await listed()).toBe(true)
  // a folder is taken out by hand as a canvas is
  await page.getByTestId('aiws-surface-switch').click()
  await list.getByTestId('aiws-surface-more-v').click()
  await page.getByTestId('aiws-surface-listed-v').click()
  await expect.poll(listed).toBe(false)
  await expect(list.getByTestId('aiws-surface-folder-v')).toHaveCount(0)
})
