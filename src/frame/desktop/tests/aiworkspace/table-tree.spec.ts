/* A tree table and relative dates in the table editor (notepads/aiws-tree-table-todo.md H4–H6;
 * notepads/aiws-todo-calendar-todo.md R4): the grid and the cards show a tree table as its tree — indent, fold arrows,
 * what is folded being each person's own, `expand_depth`, the path to a filter's match lighter and uncounted, a grouped
 * view flat with a hint, the row limit counting matches; its edits — a sub-item, a level in or out by key, a drop on a
 * row or between two, "move to…", deleting with what is under a record or alone, a pasted list, the parent as a path in
 * the form — each one undoable Commit; a table turned into a tree and back; dates counted from the table's base date
 * shown, typed and edited in cells and forms, the base date declared, set and removed with the values converted; person
 * and record fields made in the field manager; and on a phone the tree moved left with a line per level at the edge. */

import { devices, type Locator, type Page } from '@playwright/test'
import { Fingers } from './touchFingers'
import { expect, expectAllCommitted, openWorkspacePage, test, type Api } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'
const SHOTS = 'test-results/aiworkspace-table-tree'

type Json = Record<string, unknown>
type Ws = { workspace_id: string; epoch: string }
type Row = { record_id: string; values: Record<string, unknown>; tree?: { depth: number; has_children: boolean; context?: boolean } }

const FIELDS = [
  { field_id: 'title', name: 'Title', type: 'text' },
  { field_id: 'status', name: 'Status', type: 'select', nullable: true, options: [{ option_id: 'todo', label: 'To do' }, { option_id: 'doing', label: 'Doing', color: 'amber' }, { option_id: 'done', label: 'Done', color: '#2e7d32' }] },
  { field_id: 'due', name: 'Due', type: 'date', nullable: true },
  { field_id: 'at', name: 'At', type: 'datetime', nullable: true },
  { field_id: 'parent', name: 'Parent', type: 'object_ref', ref_purpose: 'record', ref_table: 'plan', nullable: true },
  { field_id: 'order', name: 'Order', type: 'text', nullable: true },
]
const under = (record: string) => ({ entity_id: 'plan', version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id: record } })

/** tickets › (compare › budget, book); hotel › onsen; pack. */
const TRIP = [
  { record_id: 'tickets', values: { title: 'Buy tickets', status: 'todo', due: 'D-3', order: 'b' } },
  { record_id: 'compare', values: { title: 'Compare flights', status: 'done', due: 'D-5', order: 'b', parent: under('tickets') } },
  { record_id: 'budget', values: { title: 'Check budget', order: 'b', parent: under('compare') } },
  { record_id: 'book', values: { title: 'Book seats', status: 'doing', order: 'd', parent: under('tickets') } },
  { record_id: 'hotel', values: { title: 'Book hotel', status: 'todo', due: '2027-03-20', order: 'd' } },
  { record_id: 'onsen', values: { title: 'Find an onsen', order: 'b', parent: under('hotel') } },
  { record_id: 'pack', values: { title: 'Pack bags', status: 'todo', due: 'D-1', order: 'f' } },
]

/** A flow page with the table `plan` (a tree; its dates count from "Departure") and its table Block `view`, shared
 * with bob. */
async function treeWorkspace(api: Api, title: string, opts: { base?: Json | null; tree?: boolean; records?: Json[]; view?: Json; fields?: Json[]; home?: string } = {}): Promise<Ws> {
  const ws = await api.rpc(ALICE, 'ws.create', { title }) as Ws
  const base = opts.base === undefined ? { name: 'Departure', date: '2027-03-24' } : opts.base
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: 'Trip' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', payload: { kind: 'surface', layout: { mode: 'flow' }, title: 'Trip', content_folder_id: 'page-content' } },
    { op: 'entity.create', entity_id: 'plan', type_id: 'buckyos.table-source', parent_id: opts.home ?? 'page-content', order_key: 'a', name: 'Plan',
      payload: { title_field_id: 'title', fields: opts.fields ?? FIELDS, ...(opts.tree === false ? {} : { tree: { parent_field: 'parent', order_field: 'order' } }), ...(base ? { base_date: base } : {}) } },
    { op: 'entity.create', entity_id: 'view', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'b',
      payload: { view: { type: 'table' }, source_ref: { entity_id: 'plan' }, fields: [{ field_id: 'title', width: 260 }, { field_id: 'status' }, { field_id: 'due' }], ...opts.view } },
    { op: 'table.insert_records', source_id: 'plan', records: opts.records ?? TRIP },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const acl = await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read', 'update', 'append', 'delete', 'comment'] }] })
  expect(acl.ok, JSON.stringify(acl)).toBe(true)
  return ws
}

const table = (page: Page) => page.getByTestId('aiws-table-view')
const rowIds = (page: Page) => table(page).getByTestId('aiws-row').evaluateAll((els) => els.map((el) => `${el.getAttribute('data-record-id')}:${el.getAttribute('data-tree-depth')}`))
const row = (page: Page, id: string) => table(page).locator(`[data-testid="aiws-row"][data-record-id="${id}"]`)
const fold = (page: Page, id: string) => table(page).getByTestId(`aiws-tree-fold-${id}`)
const cell = (page: Page, id: string, field: string) => table(page).getByTestId(`aiws-cell-${id}-${field}`)
const viewState = async (api: Api, ws: Ws, key: string, token = ALICE) => ((await api.rpc(token, 'ws.get_user_state', { workspace_id: ws.workspace_id })).entries[key] ?? null) as Json | null
const cellPayload = async (api: Api, ws: Ws) => (await api.read(ALICE, ws.workspace_id, 'view')).content.payload as Json
const tablePayload = async (api: Api, ws: Ws) => (await api.read(ALICE, ws.workspace_id, 'plan')).content as { payload: Json; fields: { field_id: string; name: string; type: string; ref_purpose?: string; ref_table?: string; multiple?: boolean }[]; base?: Json }
/** The table as its tree, by the service (`id:depth` in tree order). */
const treeOf = async (api: Api, ws: Ws) => ((await api.table(ALICE, ws.workspace_id, { source_id: 'plan', tree: true })).rows as Row[]).map((r) => `${r.record_id}:${r.tree?.depth ?? 0}`)
const values = async (api: Api, ws: Ws) => Object.fromEntries(((await api.table(ALICE, ws.workspace_id, { source_id: 'plan', tree: false })).rows as Row[]).map((r) => [r.record_id, r.values]))
const menu = (page: Page, id: string) => page.getByTestId(`aiws-ctl-menu-${id}`)
async function openMenu(page: Page) {
  await table(page).getByTestId('aiws-table-menu-view').click()
}

const FULL = ['tickets:0', 'compare:1', 'budget:2', 'book:1', 'hotel:0', 'onsen:1', 'pack:0']

test('TT01 H4 a tree table shows as its tree: indent, fold arrows each person\'s own, expand_depth, flat, grouped, the row limit', async ({ page, api }) => {
  const ws = await treeWorkspace(api, `tree view ${Date.now()}`)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await expect(table(page)).toHaveAttribute('data-tree', 'true')
  await expect.poll(() => rowIds(page)).toEqual(FULL)
  // the first column is indented a level at a time behind the fold arrow; a row without sub-items has no arrow
  const lead = (id: string) => cell(page, id, 'title').locator('.aiws-tree-lead')
  const x0 = (await lead('tickets').boundingBox())!.x
  expect(Math.round((await lead('compare').boundingBox())!.x - x0)).toBe(18)
  expect(Math.round((await lead('budget').boundingBox())!.x - x0)).toBe(36)
  await expect(fold(page, 'tickets')).toHaveAttribute('aria-expanded', 'true')
  await expect(fold(page, 'pack')).toHaveCount(0)
  await expect(table(page).getByTestId('aiws-table-count-view')).toContainText('7')
  await page.screenshot({ path: `${SHOTS}/tt01-tree.png` })

  // folding is this person's view state: no commit, the other member still sees everything
  const head = await api.headSeq(ALICE, ws.workspace_id)
  await fold(page, 'tickets').click()
  await expect.poll(() => rowIds(page)).toEqual(['tickets:0', 'hotel:0', 'onsen:1', 'pack:0'])
  await expect(fold(page, 'tickets')).toHaveAttribute('aria-expanded', 'false')
  await expect.poll(async () => (await viewState(api, ws, 'block:view/view'))?.folded).toEqual(['tickets'])
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head)
  expect(await viewState(api, ws, 'block:view/view', BOB)).toBeNull()
  // the count is of records, not of the rows left on screen
  await expect(table(page).getByTestId('aiws-table-count-view')).toContainText('7')
  await fold(page, 'tickets').click()
  await expect.poll(() => rowIds(page)).toEqual(FULL)
  await expect.poll(async () => await viewState(api, ws, 'block:view/view')).toBeNull()

  // the view's own depth: only the top level, until this person unfolds a row
  const depth = await api.commit(ALICE, ws, [{ op: 'entity.set_keys', entity_id: 'view', keys: [{ key: 'config', value: { expand_depth: 1 }, expect: { rev: 0 } }] }])
  expect(depth.status, JSON.stringify(depth)).toBe('accepted')
  await expect.poll(() => rowIds(page)).toEqual(['tickets:0', 'hotel:0', 'pack:0'])
  await fold(page, 'tickets').click()
  await expect.poll(() => rowIds(page)).toEqual(['tickets:0', 'compare:1', 'book:1', 'hotel:0', 'pack:0'])
  await expect.poll(async () => (await viewState(api, ws, 'block:view/view'))?.unfolded).toEqual(['tickets'])
  const config = (await cellPayload(api, ws)).config as Json
  expect(config).toEqual({ expand_depth: 1 })
  const clear = await api.commit(ALICE, ws, [{ op: 'entity.unset_keys', entity_id: 'view', keys: [{ key: 'config', expect: { rev: (await api.read(ALICE, ws.workspace_id, 'view')).content.key_revs.config } }] }])
  expect(clear.status, JSON.stringify(clear)).toBe('accepted')
  await expect.poll(() => rowIds(page)).toEqual(FULL)

  // flat: the view's own key, one undoable Commit; back to the tree
  await openMenu(page)
  await menu(page, 'table-tree-flat').click()
  await expect(table(page)).toHaveAttribute('data-tree', 'flat')
  await expect.poll(async () => (await cellPayload(api, ws)).tree).toBe(false)
  await expect(table(page).locator('.aiws-tree-lead')).toHaveCount(0)
  await expect(table(page).getByTestId('aiws-row')).toHaveCount(7)
  await openMenu(page)
  await menu(page, 'table-tree-show').click()
  await expect(table(page)).toHaveAttribute('data-tree', 'true')
  await expect.poll(async () => (await cellPayload(api, ws)).tree).toBeUndefined()

  // a grouped view is flat and says so
  const grouped = await api.commit(ALICE, ws, [{ op: 'entity.set_keys', entity_id: 'view', keys: [{ key: 'group', value: { field_id: 'status' }, expect: { rev: 0 } }] }])
  expect(grouped.status, JSON.stringify(grouped)).toBe('accepted')
  await expect(table(page).locator('.aiws-tree-lead')).toHaveCount(0)
  await expect(table(page).getByTestId('aiws-diagnostics-view')).toContainText('分组时不按树显示')
  const ungroup = await api.commit(ALICE, ws, [{ op: 'entity.unset_keys', entity_id: 'view', keys: [{ key: 'group', expect: { rev: (await api.read(ALICE, ws.workspace_id, 'view')).content.key_revs.group } }] }])
  expect(ungroup.status, JSON.stringify(ungroup)).toBe('accepted')
  await expect.poll(() => rowIds(page)).toEqual(FULL)

  // the row limit counts records in tree order
  const limit = await api.commit(ALICE, ws, [{ op: 'entity.set_keys', entity_id: 'view', keys: [{ key: 'row_limit', value: 3, expect: { rev: 0 } }] }])
  expect(limit.status, JSON.stringify(limit)).toBe('accepted')
  await expect.poll(() => rowIds(page)).toEqual(['tickets:0', 'compare:1', 'budget:2'])
  await expect(table(page).getByTestId('aiws-table-count-view')).toHaveAttribute('data-limited', 'true')
})

const title = (page: Page, id: string) => cell(page, id, 'title').locator('[data-col]')
const undoButton = (page: Page) => page.getByTestId('aiws-undo')
/** One step back, and the tree the service has afterwards. */
async function undoTo(page: Page, api: Api, ws: Ws, tree: string[]) {
  await undoButton(page).click()
  await expect.poll(() => treeOf(api, ws)).toEqual(tree)
  await expect.poll(() => rowIds(page)).toEqual(tree)
}
/** The row's menu: its grip (shown while the pointer is over the row), then the button beside it. */
async function rowMenu(page: Page, id: string, item: string) {
  await cell(page, id, 'title').hover()
  await table(page).getByTestId(`aiws-row-handle-${id}`).click()
  await page.getByTestId(`aiws-row-menu-${id}`).click()
  await menu(page, item).click()
}
const byTitle = async (api: Api, ws: Ws) => ((await api.table(ALICE, ws.workspace_id, { source_id: 'plan', tree: true })).rows as Row[]).map((r) => `${r.values.title ?? ''}:${r.tree?.depth ?? 0}`)

test('TT02 H5 a sub-item, a level in and out by key and from the row menu: each one Commit that undo takes back', async ({ page, api }) => {
  const ws = await treeWorkspace(api, `tree edit ${Date.now()}`)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await expect.poll(() => rowIds(page)).toEqual(FULL)

  // Alt+Shift+→: the last sub-item of the row above it at its level
  await title(page, 'pack').focus()
  const head = await api.headSeq(ALICE, ws.workspace_id)
  await page.keyboard.press('Alt+Shift+ArrowRight')
  const indented = ['tickets:0', 'compare:1', 'budget:2', 'book:1', 'hotel:0', 'onsen:1', 'pack:1']
  await expect.poll(() => treeOf(api, ws)).toEqual(indented)
  await expect.poll(() => rowIds(page)).toEqual(indented)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head + 1)
  await undoTo(page, api, ws, FULL)

  // Alt+Shift+←: the next sibling of its parent; the siblings after it stay where they are
  await title(page, 'compare').focus()
  await page.keyboard.press('Alt+Shift+ArrowLeft')
  const outdented = ['tickets:0', 'book:1', 'compare:0', 'budget:1', 'hotel:0', 'onsen:1', 'pack:0']
  await expect.poll(() => treeOf(api, ws)).toEqual(outdented)
  await expect.poll(() => rowIds(page)).toEqual(outdented)
  await undoTo(page, api, ws, FULL)
  // nothing above at its level, already at the top: said in place, nothing written
  await title(page, 'tickets').focus()
  await page.keyboard.press('Alt+Shift+ArrowRight')
  await expect(table(page).getByTestId('aiws-table-note')).toContainText('上面没有同级的项')
  await page.keyboard.press('Alt+Shift+ArrowLeft')
  await expect(table(page).getByTestId('aiws-table-note')).toContainText('已经在最上层')
  expect(await treeOf(api, ws)).toEqual(FULL)

  // the row menu has the same two, and "add sub-item": the new one is the last under it
  await rowMenu(page, 'book', 'tree-outdent')
  await expect.poll(() => treeOf(api, ws)).toEqual(['tickets:0', 'compare:1', 'budget:2', 'book:0', 'hotel:0', 'onsen:1', 'pack:0'])
  await expect(table(page).getByTestId('aiws-table-note')).toHaveCount(0)
  await undoTo(page, api, ws, FULL)
  await rowMenu(page, 'hotel', 'tree-add-child')
  await expect(table(page).getByTestId('aiws-row')).toHaveCount(8)
  await expect.poll(async () => (await treeOf(api, ws)).length).toBe(8)
  const added = (await treeOf(api, ws))[6]
  expect((await treeOf(api, ws)).slice(4, 7)).toEqual(['hotel:0', 'onsen:1', added])
  expect(added).toMatch(/:1$/)
  await undoTo(page, api, ws, FULL)

  // "+" at the end of the title while the pointer is over the row: a sub-item of a row that had none
  await cell(page, 'pack', 'title').hover()
  await table(page).getByTestId('aiws-tree-add-pack').click()
  await expect(table(page).getByTestId('aiws-row')).toHaveCount(8)
  await expect.poll(async () => (await treeOf(api, ws)).slice(6).map((r) => r.split(':')[1])).toEqual(['0', '1'])
  await expect(fold(page, 'pack')).toHaveAttribute('aria-expanded', 'true')
  await page.screenshot({ path: `${SHOTS}/tt02-child.png` })
  await undoTo(page, api, ws, FULL)
  await expectAllCommitted(page)
})

test('TT03 H5 a row dropped on a row or between two at the level under the pointer; "move to…" and the selection move the topmost only', async ({ page, api }) => {
  const ws = await treeWorkspace(api, `tree drag ${Date.now()}`)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await expect.poll(() => rowIds(page)).toEqual(FULL)
  const box = async (locator: Locator) => (await locator.boundingBox())!
  const grab = async (id: string) => {
    await cell(page, id, 'title').hover()
    const grip = await box(table(page).getByTestId(`aiws-row-handle-${id}`))
    await page.mouse.move(grip.x + grip.width / 2, grip.y + grip.height / 2)
    await page.mouse.down()
  }
  // the middle of a row: its last sub-item
  await grab('pack')
  const hotel = await box(row(page, 'hotel'))
  await page.mouse.move(hotel.x + 200, hotel.y + hotel.height / 2, { steps: 8 })
  await expect(row(page, 'hotel')).toHaveAttribute('data-drop', 'child')
  await page.screenshot({ path: `${SHOTS}/tt03-drop-child.png` })
  await page.mouse.up()
  const asChild = ['tickets:0', 'compare:1', 'budget:2', 'book:1', 'hotel:0', 'onsen:1', 'pack:1']
  await expect.poll(() => treeOf(api, ws)).toEqual(asChild)
  await expect.poll(() => rowIds(page)).toEqual(asChild)
  await undoTo(page, api, ws, FULL)

  // between two rows: the level is the one under the pointer, within what the place allows (below budget: 1 … 3)
  const dropAfterBudget = async (level: number) => {
    await grab('pack')
    const budget = await box(row(page, 'budget'))
    const first = await box(cell(page, 'budget', 'title'))
    await page.mouse.move(first.x + level * 18 + 9, budget.y + budget.height - 3, { steps: 8 })
    await expect(row(page, 'budget')).toHaveAttribute('data-drop', 'after')
    expect(await row(page, 'budget').evaluate((el) => el.style.getPropertyValue('--aiws-drop-depth'))).toBe(String(Math.min(3, Math.max(1, level))))
    if (level === 1) await page.screenshot({ path: `${SHOTS}/tt03-drop-between.png` })
    await page.mouse.up()
  }
  await dropAfterBudget(1)
  await expect.poll(() => treeOf(api, ws)).toEqual(['tickets:0', 'compare:1', 'budget:2', 'pack:1', 'book:1', 'hotel:0', 'onsen:1'])
  await undoTo(page, api, ws, FULL)
  await dropAfterBudget(2)
  await expect.poll(() => treeOf(api, ws)).toEqual(['tickets:0', 'compare:1', 'budget:2', 'pack:2', 'book:1', 'hotel:0', 'onsen:1'])
  await undoTo(page, api, ws, FULL)
  await dropAfterBudget(3)
  await expect.poll(() => treeOf(api, ws)).toEqual(['tickets:0', 'compare:1', 'budget:2', 'pack:3', 'book:1', 'hotel:0', 'onsen:1'])
  await undoTo(page, api, ws, FULL)
  // level 0 is not a place there (book below stays under tickets): the nearest one that is
  await dropAfterBudget(0)
  await expect.poll(() => treeOf(api, ws)).toEqual(['tickets:0', 'compare:1', 'budget:2', 'pack:1', 'book:1', 'hotel:0', 'onsen:1'])
  await undoTo(page, api, ws, FULL)

  // "move to…": the tree to choose from; the row itself and what is under it cannot be chosen
  await rowMenu(page, 'compare', 'tree-move-to')
  const picker = page.getByTestId('aiws-tree-move-pop')
  const option = (id: string) => picker.locator(`[data-testid="aiws-record-option"][data-record="${id}"]`)
  await expect(option('compare')).toHaveAttribute('aria-disabled', 'true')
  await expect(option('budget')).toHaveAttribute('aria-disabled', 'true')
  await expect(option('tickets')).not.toHaveAttribute('aria-disabled', 'true')
  await option('budget').click({ force: true })
  await expect(picker).toBeVisible()
  await page.screenshot({ path: `${SHOTS}/tt03-move-to.png` })
  await option('hotel').click()
  const moved = ['tickets:0', 'book:1', 'hotel:0', 'onsen:1', 'compare:1', 'budget:2', 'pack:0']
  await expect.poll(() => treeOf(api, ws)).toEqual(moved)
  await expect.poll(() => rowIds(page)).toEqual(moved)
  await undoTo(page, api, ws, FULL)
  // … and to the top level
  await rowMenu(page, 'budget', 'tree-move-to')
  await picker.getByTestId('aiws-record-none').click()
  await expect.poll(() => treeOf(api, ws)).toEqual(['tickets:0', 'compare:1', 'book:1', 'hotel:0', 'onsen:1', 'pack:0', 'budget:0'])
  await undoTo(page, api, ws, FULL)

  // several selected: only the topmost of them move, what is under them follows (one Commit, one undo)
  await openMenu(page)
  await menu(page, 'table-select').click()
  await table(page).getByTestId('aiws-row-check-compare').check()
  await table(page).getByTestId('aiws-row-check-budget').check()
  await table(page).getByTestId('aiws-row-check-pack').check()
  const before = await api.headSeq(ALICE, ws.workspace_id)
  await table(page).getByTestId('aiws-table-selection-move').click()
  await expect(option('budget')).toHaveAttribute('aria-disabled', 'true')
  await option('hotel').click()
  const many = ['tickets:0', 'book:1', 'hotel:0', 'onsen:1', 'compare:1', 'budget:2', 'pack:1']
  await expect.poll(() => treeOf(api, ws)).toEqual(many)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(before + 1)
  await undoTo(page, api, ws, FULL)
  await table(page).getByTestId('aiws-table-selection-outdent').click()
  await expect.poll(() => treeOf(api, ws)).toEqual(['tickets:0', 'book:1', 'compare:0', 'budget:1', 'hotel:0', 'onsen:1', 'pack:0'])
  await undoTo(page, api, ws, FULL)
  await table(page).getByTestId('aiws-table-selection-cancel').click()
  await expectAllCommitted(page)
})

test('TT04 H6 deleting a record with sub-items says what goes along and offers "only this one"; each is one Commit', async ({ page, api }) => {
  const ws = await treeWorkspace(api, `tree delete ${Date.now()}`)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await expect.poll(() => rowIds(page)).toEqual(FULL)
  const confirm = page.getByTestId('aiws-table-confirm')
  // with what is under it
  const head = await api.headSeq(ALICE, ws.workspace_id)
  await rowMenu(page, 'tickets', 'delete-rows')
  await expect(confirm).toContainText('删除 Buy tickets 和 3 个子项')
  await expect(confirm.getByTestId('aiws-tree-delete-only')).toBeVisible()
  await page.screenshot({ path: `${SHOTS}/tt04-delete.png` })
  await confirm.getByTestId('aiws-table-confirm-ok').click()
  const rest = ['hotel:0', 'onsen:1', 'pack:0']
  await expect.poll(() => treeOf(api, ws)).toEqual(rest)
  await expect.poll(() => rowIds(page)).toEqual(rest)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head + 1)
  await undoTo(page, api, ws, FULL)

  // only this one: its sub-items move up one level, into its place
  await rowMenu(page, 'tickets', 'delete-rows')
  await confirm.getByTestId('aiws-tree-delete-only').click()
  const lifted = ['compare:0', 'budget:1', 'book:0', 'hotel:0', 'onsen:1', 'pack:0']
  await expect.poll(() => treeOf(api, ws)).toEqual(lifted)
  await expect.poll(() => rowIds(page)).toEqual(lifted)
  await undoTo(page, api, ws, FULL)

  // a record without sub-items is asked about as before
  await rowMenu(page, 'pack', 'delete-rows')
  await expect(confirm).toContainText('删除 1 条记录')
  await expect(confirm.getByTestId('aiws-tree-delete-only')).toHaveCount(0)
  await confirm.getByRole('button', { name: '取消' }).click()
  await expect(confirm).toHaveCount(0)

  // several selected, one of them under another: the sub-items not chosen themselves are counted
  await openMenu(page)
  await menu(page, 'table-select').click()
  await table(page).getByTestId('aiws-row-check-tickets').check()
  await table(page).getByTestId('aiws-row-check-book').check()
  await table(page).getByTestId('aiws-row-check-hotel').check()
  await table(page).getByTestId('aiws-table-selection-delete').click()
  await expect(confirm).toContainText('删除 3 条记录和它们的 3 个子项')
  await confirm.getByTestId('aiws-table-confirm-ok').click()
  await expect.poll(() => treeOf(api, ws)).toEqual(['pack:0'])
  await expect(table(page)).not.toHaveAttribute('data-selecting', 'true')
  await undoTo(page, api, ws, FULL)

  // from the record's own form: the same question; the form closes with its record
  await rowMenu(page, 'hotel', 'open-record')
  const form = page.getByTestId('aiws-table-record-panel')
  await expect(form).toHaveAttribute('data-record-id', 'hotel')
  await form.getByTestId('aiws-table-record-more').click()
  await menu(page, 'record-delete').click()
  await expect(confirm).toContainText('删除 Book hotel 和 1 个子项')
  await confirm.getByTestId('aiws-table-confirm-ok').click()
  await expect(form).toHaveCount(0)
  await expect.poll(() => treeOf(api, ws)).toEqual(['tickets:0', 'compare:1', 'budget:2', 'book:1', 'pack:0'])
  await expectAllCommitted(page)
})

/** A paste the focused element receives (a synthetic event, as the clipboard specs do). */
async function paste(page: Page, data: Record<string, string>) {
  await page.evaluate((items) => {
    const transfer = new DataTransfer()
    for (const [type, text] of Object.entries(items)) transfer.setData(type, text)
    ;(document.activeElement ?? document.body).dispatchEvent(new ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true }))
  }, data)
}

test('TT05 H5 an indented list pasted becomes records level by level; rows copied from a tree view are an indented list', async ({ page, context, api }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  const ws = await treeWorkspace(api, `tree clipboard ${Date.now()}`)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await expect.poll(() => rowIds(page)).toEqual(FULL)
  const titles = ['Buy tickets:0', 'Compare flights:1', 'Check budget:2', 'Book seats:1', 'Book hotel:0', 'Find an onsen:1', 'Pack bags:0']
  expect(await byTitle(api, ws)).toEqual(titles)

  // a markdown list, in the row the focus is in: its siblings after it, their sub-items under them — one Commit
  await title(page, 'hotel').focus()
  const head = await api.headSeq(ALICE, ws.workspace_id)
  await paste(page, { 'text/plain': '- Clothes\n  - Shirts\n  - Socks\n    - Wool\n- Papers' })
  const pasted = [...titles.slice(0, 6), 'Clothes:0', 'Shirts:1', 'Socks:1', 'Wool:2', 'Papers:0', 'Pack bags:0']
  await expect.poll(() => byTitle(api, ws)).toEqual(pasted)
  await expect(table(page).getByTestId('aiws-row')).toHaveCount(12)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head + 1)
  await page.screenshot({ path: `${SHOTS}/tt05-pasted.png` })
  await undoButton(page).click()
  await expect.poll(() => byTitle(api, ws)).toEqual(titles)

  // plain lines, indented ones under the line above; pasted under a parent they are its sub-items' siblings
  await title(page, 'budget').focus()
  await paste(page, { 'text/plain': 'Seat map\n  Window\nMeals' })
  await expect.poll(() => byTitle(api, ws)).toEqual(['Buy tickets:0', 'Compare flights:1', 'Check budget:2', 'Seat map:2', 'Window:3', 'Meals:2', 'Book seats:1', 'Book hotel:0', 'Find an onsen:1', 'Pack bags:0'])
  await undoButton(page).click()
  await expect.poll(() => byTitle(api, ws)).toEqual(titles)
  // one line is no list: the table leaves it alone
  await title(page, 'budget').focus()
  await paste(page, { 'text/plain': 'just words' })
  await page.waitForTimeout(300)
  expect(await byTitle(api, ws)).toEqual(titles)

  // copied: the text is the indented list of titles, the typed table is still there
  await openMenu(page)
  await menu(page, 'table-copy').click()
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe('- Buy tickets\n  - Compare flights\n    - Check budget\n  - Book seats\n- Book hotel\n  - Find an onsen\n- Pack bags')
  const html = await page.evaluate(async () => { const items = await navigator.clipboard.read(); return await (await items[0].getType('text/html')).text() })
  expect(html).toContain('data-buckyos-table')
  // a date counted from the base date leaves as the day it computes to
  expect(html).toContain('2027-03-21')
  // … and what was copied pastes back as that list
  await title(page, 'pack').focus()
  await paste(page, { 'text/plain': '- Buy tickets\n  - Compare flights' })
  await expect.poll(() => byTitle(api, ws)).toEqual([...titles, 'Buy tickets:0', 'Compare flights:1'])
})

const FLAT_FIELDS = FIELDS.filter((f) => f.field_id !== 'parent' && f.field_id !== 'order' && f.field_id !== 'due' && f.field_id !== 'at')
const FLAT = TRIP.map((r) => ({ record_id: r.record_id, values: { title: r.values.title, ...(r.values.status ? { status: r.values.status } : {}) } }))
const option = (within: Locator, id: string) => within.locator(`[data-testid="aiws-record-option"][data-record="${id}"]`)
const NO_STRUCTURE = '没有修改字段的权限'

test('TT06 H5 H3 the record form shows the parent as a path and moves the record; a table is turned into a tree and back; without the right the menu says why', async ({ page, api, browser }) => {
  const ws = await treeWorkspace(api, `tree form ${Date.now()}`)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await expect.poll(() => rowIds(page)).toEqual(FULL)
  // the form: where the record is, as a path; the order key is not a field a person fills
  await rowMenu(page, 'budget', 'open-record')
  const form = page.getByTestId('aiws-table-record-panel')
  await expect(form).toHaveAttribute('data-record-id', 'budget')
  const path = form.getByTestId('aiws-tree-path')
  await expect(path).toHaveText('Buy tickets›Compare flights')
  await expect(form.getByText('Order', { exact: true })).toHaveCount(0)
  await path.click()
  const picker = page.getByTestId('aiws-tree-move-pop')
  await expect(option(picker, 'budget')).toHaveAttribute('aria-disabled', 'true')
  await expect(option(picker, 'compare')).toHaveAttribute('aria-selected', 'true')
  await page.screenshot({ path: `${SHOTS}/tt06-form-path.png` })
  await option(picker, 'hotel').click()
  const moved = ['tickets:0', 'compare:1', 'book:1', 'hotel:0', 'onsen:1', 'budget:1', 'pack:0']
  await expect.poll(() => treeOf(api, ws)).toEqual(moved)
  await expect(path).toHaveText('Book hotel')
  await form.getByTestId('aiws-table-record-close').click()
  await undoTo(page, api, ws, FULL)

  // a member who may edit records but not the table's fields: the tree edits are theirs, its declaration is not
  const other = await browser.newContext({ viewport: { width: 1600, height: 1000 } })
  const bob = await other.newPage()
  await openWorkspacePage(bob, BOB, ws.workspace_id, 'page')
  await expect.poll(() => rowIds(bob)).toEqual(FULL)
  await openMenu(bob)
  await expect(menu(bob, 'table-tree-off')).toBeDisabled()
  await expect(menu(bob, 'table-tree-off')).toHaveAttribute('title', NO_STRUCTURE)
  await expect(menu(bob, 'table-tree-flat')).toBeEnabled()
  await menu(bob, 'table-base-date').click()
  const locked = bob.getByTestId('aiws-basedate-panel')
  await expect(locked.getByTestId('aiws-basedate-locked')).toHaveText(NO_STRUCTURE)
  for (const id of ['aiws-basedate-set', 'aiws-basedate-remove', 'aiws-basedate-name']) await expect(locked.getByTestId(id), id).toBeDisabled()
  await bob.getByTestId('aiws-table-base-view').getByTestId('aiws-ctl-panel-close').click()
  await title(bob, 'pack').focus()
  await bob.keyboard.press('Alt+Shift+ArrowRight')
  const indented = ['tickets:0', 'compare:1', 'budget:2', 'book:1', 'hotel:0', 'onsen:1', 'pack:1']
  await expect.poll(() => treeOf(api, ws)).toEqual(indented)
  await expect.poll(() => rowIds(page)).toEqual(indented)
  await other.close()

  // a table that is no tree: made one from its menu — two fields, not columns of this Block — and flat again
  const flat = await treeWorkspace(api, `tree make ${Date.now()}`, { tree: false, base: null, fields: FLAT_FIELDS, records: FLAT, view: { fields: [{ field_id: 'title', width: 260 }, { field_id: 'status' }] } })
  await openWorkspacePage(page, ALICE, flat.workspace_id, 'page')
  await expect(table(page).getByTestId('aiws-row')).toHaveCount(7)
  await expect(table(page)).not.toHaveAttribute('data-tree', /./)
  await expect(fold(page, 'tickets')).toHaveCount(0)
  // (records without an order key keep the table's own order)
  const order = (await rowIds(page)).map((r) => r.split(':')[0])
  const above = order[order.indexOf('compare') - 1]
  const head = await api.headSeq(ALICE, flat.workspace_id)
  await openMenu(page)
  await expect(menu(page, 'table-tree-show')).toHaveCount(0)
  await expect(menu(page, 'table-tree-flat')).toHaveCount(0)
  await menu(page, 'table-tree-on').click()
  await expect(table(page)).toHaveAttribute('data-tree', 'true')
  expect(await api.headSeq(ALICE, flat.workspace_id)).toBe(head + 1)
  const made = await tablePayload(api, flat)
  const decl = made.payload.tree as { parent_field: string; order_field: string }
  expect(made.fields.find((f) => f.field_id === decl.parent_field)).toMatchObject({ name: '父项', type: 'object_ref', ref_purpose: 'record', ref_table: 'plan' })
  expect(made.fields.find((f) => f.field_id === decl.order_field)).toMatchObject({ name: '顺序', type: 'text' })
  await expect(table(page).getByTestId(/^aiws-th-/)).toHaveCount(2)
  await title(page, 'compare').focus()
  await page.keyboard.press('Alt+Shift+ArrowRight')
  const first = order.map((id) => `${id}:${id === 'compare' ? 1 : 0}`)
  await expect.poll(() => treeOf(api, flat)).toEqual(first)
  await expect.poll(() => rowIds(page)).toEqual(first)
  await expect(fold(page, above)).toHaveAttribute('aria-expanded', 'true')
  await page.screenshot({ path: `${SHOTS}/tt06-made-tree.png` })
  await openMenu(page)
  await menu(page, 'table-tree-off').click()
  await expect(table(page)).not.toHaveAttribute('data-tree', /./)
  await expect(fold(page, above)).toHaveCount(0)
  await expect(table(page).getByTestId('aiws-row')).toHaveCount(7)
  expect((await tablePayload(api, flat)).payload.tree).toBeUndefined()
  // the parents stay as values: declared again, the tree is back
  await undoButton(page).click()
  await expect(table(page)).toHaveAttribute('data-tree', 'true')
  await expect.poll(() => rowIds(page)).toEqual(first)
  await expectAllCommitted(page)
})

test('TT07 a person field for several people and a record field are made in the field manager; their cells are edited from a list beside the cell', async ({ page, api }) => {
  const ws = await treeWorkspace(api, `tree fields ${Date.now()}`)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await expect.poll(() => rowIds(page)).toEqual(FULL)
  const fieldOf = async (name: string) => (await tablePayload(api, ws)).fields.find((f) => f.name === name)
  await table(page).getByTestId('aiws-fields-view').click()
  const manager = page.getByTestId('aiws-field-manager')
  await manager.getByLabel('新字段名').fill('Who')
  await manager.getByLabel('新字段类型').selectOption('person')
  await manager.getByTestId('aiws-field-new-multiple').check()
  await manager.getByTestId('aiws-add-field').click()
  await expect.poll(() => fieldOf('Who')).toMatchObject({ type: 'person', multiple: true })
  await manager.getByLabel('新字段名').fill('Needs')
  await manager.getByLabel('新字段类型').selectOption('record')
  await expect(manager.getByTestId('aiws-field-new-ref-table')).toHaveValue('plan')
  await page.screenshot({ path: `${SHOTS}/tt07-field-manager.png` })
  await manager.getByTestId('aiws-add-field').click()
  await expect.poll(() => fieldOf('Needs')).toMatchObject({ type: 'object_ref', ref_purpose: 'record', ref_table: 'plan' })
  await table(page).getByTestId('aiws-fields-view').click()
  const who = (await fieldOf('Who'))!.field_id
  const needs = (await fieldOf('Needs'))!.field_id
  await expect(table(page).getByTestId(`aiws-th-${who}`)).toBeVisible()
  await expect(table(page).getByTestId(`aiws-th-${needs}`)).toBeVisible()

  // people: ticked in the list beside the cell, written when the list is left
  const pop = page.getByTestId('aiws-cell-editor-pop')
  await cell(page, 'pack', who).locator('[data-col]').click()
  const people = pop.getByTestId('aiws-people-option')
  await expect(people.first()).toBeVisible()
  const ids = await people.evaluateAll((els) => els.map((el) => el.getAttribute('data-principal') ?? ''))
  expect(ids.length).toBeGreaterThanOrEqual(2)
  await people.nth(0).click()
  await people.nth(1).click()
  await expect(people.nth(1)).toHaveAttribute('aria-selected', 'true')
  await page.screenshot({ path: `${SHOTS}/tt07-people.png` })
  await pop.getByTestId('aiws-ctl-panel-close').click()
  await expect.poll(async () => [...((await values(api, ws)).pack[who] as string[] ?? [])].sort()).toEqual(ids.slice(0, 2).sort())
  await expect(cell(page, 'pack', who).getByTestId('aiws-faces')).toBeVisible()

  // a record: chosen from the table's tree; a record of its own table cannot name itself — its sub-items it can
  // (only the parent field places records)
  await cell(page, 'hotel', needs).locator('[data-col]').click()
  await expect(option(pop, 'hotel')).toHaveAttribute('aria-disabled', 'true')
  await expect(option(pop, 'onsen')).not.toHaveAttribute('aria-disabled', 'true')
  await page.keyboard.press('Escape')
  await expect(pop).toHaveCount(0)
  await cell(page, 'pack', needs).locator('[data-col]').click()
  await expect(option(pop, 'pack')).toHaveAttribute('aria-disabled', 'true')
  await option(pop, 'onsen').click()
  await expect.poll(async () => (await values(api, ws)).pack[needs]).toMatchObject({ entity_id: 'plan', selector: { kind: 'table_record', record_id: 'onsen' } })
  await expect(cell(page, 'pack', needs)).toContainText('Find an onsen')
  await expect(pop).toHaveCount(0)
  // the form has the same two controls
  await rowMenu(page, 'pack', 'open-record')
  const form = page.getByTestId('aiws-table-record-panel')
  await expect(form.getByTestId('aiws-field-people')).toBeVisible()
  await expect(form.getByTestId('aiws-field-record')).toContainText('Find an onsen')
  await page.screenshot({ path: `${SHOTS}/tt07-form.png` })
  await expectAllCommitted(page)
})

test('TT08 H4 R4 a filter in a tree keeps the way to a match, lighter and uncounted; dates counted from the base date are shown both ways, filtered by, typed into a cell, edited beside it and in the form', async ({ page, api }) => {
  const ws = await treeWorkspace(api, `reldate ${Date.now()}`, {
    view: { fields: [{ field_id: 'title', width: 220 }, { field_id: 'status' }, { field_id: 'due', width: 200 }, { field_id: 'at', width: 280 }], filter: { op: 'cmp', field_id: 'status', operator: 'eq', value: 'done' } },
  })
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  // the saved filter: one match, its parent above it as the way to it
  await expect.poll(() => rowIds(page)).toEqual(['tickets:0', 'compare:1'])
  await expect(row(page, 'tickets')).toHaveAttribute('data-context', 'true')
  await expect(row(page, 'compare')).not.toHaveAttribute('data-context', 'true')
  await expect(table(page)).toHaveAttribute('data-matched', '1')
  await expect(table(page).getByTestId('aiws-table-count-view')).toHaveText('1 条记录')
  await page.screenshot({ path: `${SHOTS}/tt08-context.png` })
  await table(page).getByTestId('aiws-table-chip-remove').click()
  await expect.poll(() => rowIds(page)).toEqual(FULL)

  // a condition counted from the base date: "by 4 days before"
  await table(page).getByTestId('aiws-filter-open-view').click()
  const panel = page.getByTestId('aiws-filter-panel')
  await panel.getByLabel('筛选字段').selectOption('due')
  await panel.getByLabel('筛选运算符').selectOption('lte')
  await panel.getByTestId('aiws-reldate-relative').click()
  await panel.getByTestId('aiws-reldate-days').fill('-4')
  await panel.getByTestId('aiws-reldate-days').press('Enter')
  await panel.getByTestId('aiws-filter-apply').click()
  await expect.poll(() => rowIds(page)).toEqual(['tickets:0', 'compare:1', 'hotel:0'])
  await expect(table(page)).toHaveAttribute('data-matched', '2')
  await expect(table(page).getByTestId('aiws-table-chip')).toContainText('D-4')
  await page.screenshot({ path: `${SHOTS}/tt08-filter.png` })
  await table(page).getByTestId('aiws-table-chip-remove').click()
  await expect.poll(() => rowIds(page)).toEqual(FULL)
  await table(page).getByTestId('aiws-filter-open-view').click()
  await expect(panel).toHaveCount(0)

  // shown both ways; a concrete date as it was
  const due = (id: string) => cell(page, id, 'due')
  await expect(due('tickets')).toHaveText(/^D-3 · .*3月21日$/)
  await expect(due('hotel')).toHaveText('2027-03-20')
  // typed into a cell: -2, D-4, D0 9:15
  const pop = page.getByTestId('aiws-cell-editor-pop')
  await due('pack').locator('[data-col]').focus()
  await page.keyboard.type('-2', { delay: 80 })
  await expect(pop.getByTestId('aiws-reldate')).toHaveAttribute('data-mode', 'relative')
  await expect(pop.getByTestId('aiws-reldate-days')).toHaveValue('-2')
  await expect(pop.getByTestId('aiws-reldate-meaning')).toContainText('3月22日')
  await page.screenshot({ path: `${SHOTS}/tt08-typed.png` })
  await page.keyboard.press('Enter')
  await expect.poll(async () => (await values(api, ws)).pack.due).toBe('D-2')
  await expect(due('pack')).toHaveText(/^D-2 · .*3月22日$/)
  await expect(pop).toHaveCount(0)
  await due('compare').locator('[data-col]').focus()
  await page.keyboard.type('D-4', { delay: 80 })
  await expect(pop.getByTestId('aiws-reldate-days')).toHaveValue('-4')
  await page.keyboard.press('Enter')
  await expect.poll(async () => (await values(api, ws)).compare.due).toBe('D-4')
  await cell(page, 'tickets', 'at').locator('[data-col]').focus()
  await page.keyboard.type('D0 9:15', { delay: 80 })
  await page.keyboard.press('Enter')
  await expect.poll(async () => (await values(api, ws)).tickets.at).toBe('D0T09:15')
  await expect(cell(page, 'tickets', 'at')).toHaveText(/^D0 09:15 · .*3月24日 09:15$/)
  // a whole date typed where the days go is that date, kept as written
  await due('book').locator('[data-col]').focus()
  await page.keyboard.type('2027-03-18', { delay: 60 })
  await expect(pop.getByTestId('aiws-reldate-meaning')).toContainText('3月18日')
  await page.keyboard.press('Enter')
  await expect.poll(async () => (await values(api, ws)).book.due).toBe('2027-03-18')
  await expect(due('book')).toHaveText('2027-03-18')
  await expect(pop).toHaveCount(0)

  // beside the cell: a day later with the step, written when the editor is left; then fixed to the day it means
  await due('tickets').locator('[data-col]').click()
  await expect(pop.getByTestId('aiws-reldate-days')).toHaveValue('-3')
  await pop.getByTestId('aiws-reldate-plus').click()
  await expect(pop.getByTestId('aiws-reldate-meaning')).toContainText('3月22日')
  await pop.getByTestId('aiws-ctl-panel-close').click()
  await expect.poll(async () => (await values(api, ws)).tickets.due).toBe('D-2')
  await expect(pop).toHaveCount(0)
  await due('tickets').locator('[data-col]').click()
  await pop.getByTestId('aiws-reldate-fix').click()
  await expect.poll(async () => (await values(api, ws)).tickets.due).toBe('2027-03-22')
  await expect(due('tickets')).toHaveText('2027-03-22')
  // … and a concrete date written as counted from the base date
  await due('hotel').locator('[data-col]').click()
  await expect(pop.getByTestId('aiws-reldate')).toHaveAttribute('data-mode', 'concrete')
  await pop.getByTestId('aiws-reldate-makerel').click()
  await expect.poll(async () => (await values(api, ws)).hotel.due).toBe('D-4')

  // the form has the same editor
  await rowMenu(page, 'pack', 'open-record')
  const form = page.getByTestId('aiws-table-record-panel')
  await expect(form).toHaveAttribute('data-record-id', 'pack')
  const days = form.getByTestId('aiws-reldate-days').first()
  await expect(days).toHaveValue('-2')
  await days.fill('-6')
  await days.press('Enter')
  await expect.poll(async () => (await values(api, ws)).pack.due).toBe('D-6')
  await expect(due('pack')).toHaveText(/^D-6 · .*3月18日$/)
  await page.screenshot({ path: `${SHOTS}/tt08-form.png` })
  await expectAllCommitted(page)
})

test('TT09 R4 the base date in the table\'s menu: another day, a name, cleared, removed with its values converted in one Commit; declared, and set from a date\'s editor', async ({ page, api }) => {
  const ws = await treeWorkspace(api, `base date ${Date.now()}`)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await expect.poll(() => rowIds(page)).toEqual(FULL)
  const due = (id: string) => cell(page, id, 'due')
  const panel = page.getByTestId('aiws-basedate-panel')
  const declared = async (of: Ws) => (await tablePayload(api, of)).payload.base_date as Json | undefined
  const openPanel = async () => { await openMenu(page); await menu(page, 'table-base-date').click(); await expect(panel).toBeVisible() }
  const setDay = async (day: string) => {
    await panel.getByTestId('aiws-basedate-set').click()
    await panel.getByTestId('aiws-basedate-input').fill(day)
    await panel.getByTestId('aiws-basedate-save').click()
    await expect(panel).toHaveAttribute('data-date', day)
  }
  await openPanel()
  await expect(panel).toHaveAttribute('data-declared', 'true')
  await expect(panel).toHaveAttribute('data-date', '2027-03-24')
  await expect(panel.getByTestId('aiws-basedate-current')).toContainText('Departure')
  // another day: every date counted from it moves along
  await setDay('2027-04-01')
  await expect(due('tickets')).toHaveText(/^D-3 · .*3月29日$/)
  expect((await declared(ws))?.date).toBe('2027-04-01')
  // its name
  await panel.getByTestId('aiws-basedate-name').fill('Kickoff')
  await panel.getByTestId('aiws-basedate-name').press('Enter')
  await expect.poll(async () => (await declared(ws))?.name).toBe('Kickoff')
  await expect(panel.getByTestId('aiws-basedate-current')).toContainText('Kickoff')
  // cleared: the dates say only how they are counted
  await panel.getByTestId('aiws-basedate-clear').click()
  await expect(panel).toHaveAttribute('data-date', '')
  await expect(due('tickets')).toHaveText('D-3')
  await page.screenshot({ path: `${SHOTS}/tt09-unknown.png` })
  // not removed while what its three values mean is unknown
  const leaving = page.getByTestId('aiws-basedate-leaving')
  await panel.getByTestId('aiws-basedate-remove').click()
  await expect(leaving).toContainText('有 3 个值是相对Kickoff写的')
  await expect(leaving.getByTestId('aiws-basedate-convert')).toHaveCount(0)
  await leaving.getByRole('button', { name: '取消' }).click()
  await expect(leaving).toHaveCount(0)
  expect(await declared(ws)).toBeTruthy()
  // set again and removed: the values become the days they meant, in the same Commit
  await setDay('2027-03-24')
  const head = await api.headSeq(ALICE, ws.workspace_id)
  await panel.getByTestId('aiws-basedate-remove').click()
  await expect(leaving).toContainText('有 3 个值是相对它写的')
  await page.screenshot({ path: `${SHOTS}/tt09-remove.png` })
  await leaving.getByTestId('aiws-basedate-convert').click()
  await expect(panel).toHaveCount(0)
  await expect.poll(() => declared(ws)).toBeUndefined()
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head + 1)
  const after = await values(api, ws)
  expect([after.tickets.due, after.compare.due, after.pack.due, after.hotel.due]).toEqual(['2027-03-21', '2027-03-19', '2027-03-23', '2027-03-20'])
  await expect(due('tickets')).toHaveText('2027-03-21')
  // one step back: the base date and the three values counted from it
  await undoButton(page).click()
  await expect.poll(async () => (await values(api, ws)).tickets.due).toBe('D-3')
  expect((await declared(ws))?.date).toBe('2027-03-24')
  await expect(due('tickets')).toHaveText(/^D-3 · .*3月21日$/)

  // a table without one: declared with a name only; its day set right where a date is being written
  const plain = await treeWorkspace(api, `base declare ${Date.now()}`, { base: null, records: TRIP.map((r) => ({ ...r, values: Object.fromEntries(Object.entries(r.values).filter(([key, value]) => key !== 'due' || !String(value).startsWith('D'))) })) })
  await openWorkspacePage(page, ALICE, plain.workspace_id, 'page')
  await expect.poll(() => rowIds(page)).toEqual(FULL)
  await openPanel()
  await expect(panel).toHaveAttribute('data-declared', 'false')
  await panel.getByTestId('aiws-basedate-name').fill('Launch')
  await panel.getByTestId('aiws-basedate-declare').click()
  await expect(panel).toHaveAttribute('data-declared', 'true')
  expect(await declared(plain)).toMatchObject({ name: 'Launch' })
  await expect(panel.getByTestId('aiws-basedate-current')).toContainText('Launch')
  await page.getByTestId('aiws-table-base-view').getByTestId('aiws-ctl-panel-close').click()
  const pop = page.getByTestId('aiws-cell-editor-pop')
  await due('pack').locator('[data-col]').focus()
  await page.keyboard.type('-3', { delay: 80 })
  await pop.getByTestId('aiws-reldate-setbase').click()
  await pop.getByTestId('aiws-basedate-input').fill('2027-05-10')
  await pop.getByTestId('aiws-basedate-save').click()
  await expect(pop.getByTestId('aiws-reldate-meaning')).toContainText('5月7日')
  await page.screenshot({ path: `${SHOTS}/tt09-set-in-place.png` })
  await pop.getByTestId('aiws-reldate-days').press('Enter')
  await expect.poll(async () => (await values(api, plain)).pack.due).toBe('D-3')
  expect((await declared(plain))?.date).toBe('2027-05-10')
  await expect(due('pack')).toHaveText(/^D-3 · .*5月7日$/)
  await expectAllCommitted(page)
})

test('TT10 H4 the table itself in the data mode: flat or tree and what is folded are the person\'s own; cards show the tree in one column', async ({ page, api }) => {
  const ws = await treeWorkspace(api, `tree data ${Date.now()}`, { home: 'data' })
  await openWorkspacePage(page, ALICE, ws.workspace_id)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')
  if (await page.getByTestId('aiws-top-sources').isVisible()) await page.getByTestId('aiws-top-sources').click()
  await expect(page.getByTestId('aiws-sources')).toBeVisible()
  await page.getByTestId('aiws-tree-plan').dblclick()
  const own = page.getByTestId('aiws-table-source:plan')
  const ids = () => own.getByTestId('aiws-row').evaluateAll((els) => els.map((el) => `${el.getAttribute('data-record-id')}:${el.getAttribute('data-tree-depth')}`))
  const ownMenu = async (item: string) => { await own.getByTestId('aiws-table-menu-source:plan').click(); await menu(page, item).click() }
  await expect.poll(ids).toEqual(FULL)
  await expect(own).toHaveAttribute('data-tree', 'true')
  const head = await api.headSeq(ALICE, ws.workspace_id)
  await own.getByTestId('aiws-tree-fold-hotel').click()
  const folded = ['tickets:0', 'compare:1', 'budget:2', 'book:1', 'hotel:0', 'pack:0']
  await expect.poll(ids).toEqual(folded)
  await expect.poll(async () => (await viewState(api, ws, 'tableview:plan'))?.folded).toEqual(['hotel'])
  // flat: here it is the person's own choice, not a change of the workspace
  await ownMenu('table-tree-flat')
  await expect(own).toHaveAttribute('data-tree', 'flat')
  await expect(own.getByTestId('aiws-row')).toHaveCount(7)
  await expect(own.getByTestId('aiws-tree-fold-tickets')).toHaveCount(0)
  await expect.poll(async () => (await viewState(api, ws, 'tableview:plan'))?.tree).toBe(false)
  await ownMenu('table-tree-show')
  await expect(own).toHaveAttribute('data-tree', 'true')
  await expect.poll(ids).toEqual(folded)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head)
  expect(await viewState(api, ws, 'tableview:plan', BOB)).toBeNull()
  await page.screenshot({ path: `${SHOTS}/tt10-data-mode.png` })

  // cards: one column, each card as far in as its level, the fold arrow in its title
  await ownMenu('table-layout-cards')
  await expect(own).toHaveAttribute('data-layout', 'cards')
  const cards = own.locator('.aiws-table-card-item')
  await expect.poll(() => cards.evaluateAll((els) => els.map((el) => el.getAttribute('data-tree-depth')))).toEqual(['0', '1', '2', '1', '0', '0'])
  const left = await own.getByTestId('aiws-table-card').evaluateAll((els) => els.map((el) => Math.round(el.getBoundingClientRect().x)))
  expect(left.map((x) => x - left[0])).toEqual([0, 18, 36, 18, 0, 0])
  await own.getByTestId('aiws-tree-fold-hotel').click()
  await expect(cards).toHaveCount(7)
  await page.screenshot({ path: `${SHOTS}/tt10-cards.png` })
})

test.describe('on a phone', () => {
  // eslint-disable-next-line @typescript-eslint/no-unused-vars -- the browser comes from the project, the rest is the phone
  const { defaultBrowserType, ...pixel } = devices['Pixel 7']
  test.use(pixel)

  /** A finger held still on an element (a long press), through real touch input. */
  async function longPress(page: Page, target: Locator) {
    await target.evaluate((el) => el.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'instant' }))
    const r = (await target.boundingBox())!
    const fingers = await Fingers.of(page)
    await fingers.down({ x: r.x + r.width / 2, y: r.y + r.height / 2 })
    await page.waitForTimeout(800)
    await fingers.up()
  }

  test('TT11 H4 H5 a tree on a phone: a long press opens the row\'s menu with "move to…"; a deep tree moves left with a line per level at the edge, a tap or a swipe on a cut row brings it back', async ({ page, api }) => {
    // one more level than the title column has room for
    const ws = await treeWorkspace(api, `tree phone ${Date.now()}`, {
      records: [...TRIP, { record_id: 'quote', values: { title: 'Ask for a quote', order: 'b', parent: under('budget') } }],
      view: { fields: [{ field_id: 'title' }, { field_id: 'status' }, { field_id: 'due' }] },
    })
    const all = ['tickets:0', 'compare:1', 'budget:2', 'quote:3', 'book:1', 'hotel:0', 'onsen:1', 'pack:0']
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
    await expect(table(page)).toHaveAttribute('data-layout', 'cards')
    const cards = table(page).locator('.aiws-table-card-item')
    await expect.poll(() => cards.evaluateAll((els) => els.map((el) => el.getAttribute('data-tree-depth')))).toEqual(all.map((r) => r.split(':')[1]))
    const card = (id: string) => table(page).locator(`[data-testid="aiws-table-card"][data-record-id="${id}"]`)
    // a date counted from the base date: where it is narrow, the day it means
    await expect(card('tickets')).toContainText('3月21日')
    await expect(card('tickets')).not.toContainText('D-3')
    await page.screenshot({ path: `${SHOTS}/tt11-cards.png` })
    // a long press: the row's menu (selecting is its first entry)
    await longPress(page, card('pack'))
    const rowMenu = page.getByTestId('aiws-tree-row-menu')
    await expect(rowMenu).toBeVisible()
    for (const id of ['tree-select', 'tree-add-child', 'tree-indent', 'tree-outdent', 'tree-move-to', 'tree-delete']) await expect(menu(page, id), id).toBeVisible()
    await expect(menu(page, 'tree-outdent')).toBeDisabled()
    await page.screenshot({ path: `${SHOTS}/tt11-menu.png` })
    await menu(page, 'tree-move-to').tap()
    const picker = page.getByTestId('aiws-tree-move-pop')
    await expect(option(picker, 'pack')).toHaveAttribute('aria-disabled', 'true')
    await option(picker, 'hotel').tap()
    const moved = ['tickets:0', 'compare:1', 'budget:2', 'quote:3', 'book:1', 'hotel:0', 'onsen:1', 'pack:1']
    await expect.poll(() => treeOf(api, ws)).toEqual(moved)
    await expect.poll(() => cards.evaluateAll((els) => els.map((el) => el.getAttribute('data-tree-depth')))).toEqual(moved.map((r) => r.split(':')[1]))
    // … and selecting from it
    await longPress(page, card('pack'))
    await menu(page, 'tree-select').tap()
    await expect(table(page)).toHaveAttribute('data-selecting', 'true')
    await expect(card('pack')).toHaveAttribute('aria-pressed', 'true')
    await table(page).getByTestId('aiws-table-selection-cancel').tap()

    // the grid: the title column has room for two levels, the tree has three — one moves out, a line stands for it
    await table(page).getByTestId('aiws-table-menu-view').tap()
    await menu(page, 'table-layout-grid').tap()
    await expect(table(page)).toHaveAttribute('data-layout', 'grid')
    const scroll = table(page).getByTestId('aiws-table-scroll-view')
    const edge = table(page).getByTestId('aiws-tree-edge')
    await expect(scroll).toHaveAttribute('data-tree-shifted', /^[12]$/)
    const levels = (await scroll.getAttribute('data-tree-shifted'))!
    await expect(edge).toHaveAttribute('data-levels', levels)
    await expect(edge.locator('i')).toHaveCount(Number(levels))
    const lead = (id: string) => cell(page, id, 'title').locator('.aiws-tree-lead')
    const start = async (id: string) => Math.round((await lead(id).boundingBox())!.x - (await cell(page, id, 'title').boundingBox())!.x)
    await expect.poll(async () => await start('quote') - await start('budget')).toBe(18)
    expect(await start('tickets')).toBeLessThan(await start('compare'))
    expect(await start('tickets')).toBeLessThan(0)
    await page.screenshot({ path: `${SHOTS}/tt11-shifted.png` })
    // a tap on a row whose start is cut brings the tree back; nothing else happens
    await cell(page, 'tickets', 'title').tap()
    await expect(edge).toHaveCount(0)
    await expect(scroll).not.toHaveAttribute('data-tree-shifted', /./)
    await expect(page.getByTestId('aiws-table-record-panel')).toHaveCount(0)
    await page.screenshot({ path: `${SHOTS}/tt11-back.png` })
    // opened again, it is moved as before; a swipe to the right over a cut row does the same
    await page.reload()
    await expect(table(page)).toHaveAttribute('data-layout', 'grid')
    await expect(edge).toHaveAttribute('data-levels', levels)
    const hotel = (await cell(page, 'hotel', 'title').boundingBox())!
    const fingers = await Fingers.of(page)
    await fingers.drag(page, [{ x: hotel.x + 20, y: hotel.y + hotel.height / 2 }], [{ x: hotel.x + 120, y: hotel.y + hotel.height / 2 }])
    await expect(edge).toHaveCount(0)
  })

  test('Summary cards can move actions to the top menu and place the amount next to status independently', async ({ page, api }) => {
    await page.setViewportSize({ width: 390, height: 844 })
    const fields = [...FIELDS,
      { field_id: 'lead', name: 'Lead', type: 'person', multiple: true, nullable: true },
      { field_id: 'actual', name: 'Actual', type: 'number', nullable: true },
      { field_id: 'estimate', name: 'Estimate', type: 'currency', currency: 'MXN', nullable: true }]
    const card = { mode: 'summary', style: 'media', title: 'title', date: 'due', status: 'status', assignee: 'lead', paid: 'actual', quote: 'estimate', action: 'open' }
    const ws = await treeWorkspace(api, 'summary card menu ' + Date.now(), { fields, base: null,
      records: [
        { record_id: 'stay', values: { title: 'Central Plaza Hotel', due: '2027-04-03', order: 'b', status: 'doing', lead: ['bob'], actual: 0, estimate: '1122' } },
        { record_id: 'room', values: { title: 'Courtyard room', parent: under('stay'), order: 'b', status: 'todo', estimate: '2100' } },
        { record_id: 'taxi', values: { title: 'Airport pickup', order: 'c', status: 'todo' } },
      ],
      view: { fields: fields.map(f => ({ field_id: f.field_id })), config: { layout: 'cards', card } },
    })
    const configure = async (options: Json) => {
      const rev = (await api.read(ALICE, ws.workspace_id, 'view')).content.key_revs.config
      const value = { layout: 'cards', card: { ...card, ...options } }
      const result = await api.commit(ALICE, ws, [{ op: 'entity.set_keys', entity_id: 'view', keys: [{ key: 'config', value, expect: { rev } }] }])
      expect(result.status, JSON.stringify(result)).toBe('accepted')
    }
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
    const item = (id: string) => table(page).locator('.aiws-table-card-item').filter({ has: page.locator(`[data-record-id="${id}"]`) })
    const stay = item('stay')
    const footer = stay.locator('.aiws-card-actions')
    const order = () => stay.locator('.aiws-card-tail .aiws-card-field').evaluateAll(els => els.map(el => el.getAttribute('data-field-id')))
    await expect(footer.getByTestId('aiws-card-child')).toBeVisible()
    await expect(footer.getByTestId('aiws-card-menu')).toBeVisible()
    await expect.poll(order).toEqual(['status', 'lead', 'actual'])

    await configure({ amount_position: 'status' })
    await expect.poll(order).toEqual(['status', 'actual', 'lead'])
    await expect(footer.getByTestId('aiws-card-child')).toBeVisible()
    await configure({ actions: 'menu' })
    await expect.poll(order).toEqual(['status', 'lead', 'actual'])
    await expect(footer).toHaveCount(0)

    await configure({ actions: 'menu', amount_position: 'status' })
    await expect.poll(order).toEqual(['status', 'actual', 'lead'])
    await expect(stay.getByTestId('aiws-card-amount')).toHaveText(/实付\s*0/)
    await expect(item('room').getByTestId('aiws-card-amount')).toBeVisible()
    await expect(item('room').getByTestId('aiws-card-amount')).toContainText(/报价.*2,100/)
    await expect(item('taxi')).toBeVisible()
    await expect(item('taxi').getByTestId('aiws-card-amount')).toHaveCount(0)
    await expect(table(page).locator('.aiws-card-actions')).toHaveCount(0)
    const more = stay.getByTestId('aiws-card-menu')
    for (const width of [390, 320]) {
      await page.setViewportSize({ width, height: 844 })
      await expect(more).toBeInViewport()
      await expect(stay.getByTestId('aiws-card-amount')).toBeInViewport()
      const box = (await stay.boundingBox())!
      const button = (await more.boundingBox())!
      const time = (await stay.locator('time').boundingBox())!
      const status = (await stay.getByTestId('aiws-card-status').boundingBox())!
      const amount = (await stay.getByTestId('aiws-card-amount').boundingBox())!
      expect(Math.abs(button.y + button.height / 2 - time.y - time.height / 2)).toBeLessThan(6)
      expect(Math.abs(status.y + status.height / 2 - amount.y - amount.height / 2)).toBeLessThan(3)
      expect(amount.x).toBeGreaterThanOrEqual(status.x + status.width)
      expect(Math.abs(button.y - box.y)).toBeLessThan(24)
      expect(Math.abs(box.x + box.width - button.x - button.width)).toBeLessThan(24)
      expect(await stay.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThan(2)
    }
    await more.tap()
    await expect(page.getByTestId('aiws-tree-row-menu')).toBeVisible()
    await expect(menu(page, 'tree-add-child')).toBeEnabled()
    await expect(page.getByTestId('aiws-table-record-panel')).toHaveCount(0)
  })
})

test('B5 A picker can add a referenced record and that record lists its incoming references', async ({ page, api }) => {
  const ws = await treeWorkspace(api, 'references ' + Date.now(), {
    tree: false,
    fields: [FIELDS[0], { field_id: 'needs', name: 'Requires', type: 'object_ref', ref_purpose: 'record', ref_table: 'plan', nullable: true }],
    records: [{ record_id: 'pack', values: { title: 'Pack bags' } }],
    view: { fields: [{ field_id: 'title' }, { field_id: 'needs' }] },
  })
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await cell(page, 'pack', 'needs').locator('[data-col]').click()
  await page.getByTestId('aiws-ref-new').click()
  await page.getByTestId('aiws-ref-field-title').getByRole('textbox').fill('Check luggage allowance')
  await page.getByTestId('aiws-ref-create').click()
  await expect(cell(page, 'pack', 'needs')).toContainText('Check luggage allowance')
  const rows = await values(api, ws)
  const id = Object.keys(rows).find(id => id !== 'pack')!
  expect(rows.pack.needs).toMatchObject(under(id))
  await rowMenu(page, id, 'open-record')
  await page.getByTestId('aiws-record-links').locator('summary').click()
  const link = page.getByTestId('aiws-record-backlink')
  await expect(link).toContainText('Pack bags')
  await link.click()
  await expect(page.getByTestId('aiws-table-record-panel')).toHaveAttribute('data-record-id', 'pack')
})

test('B4 A personal filter and sort apply before paging and ignore removed fields without discarding other preferences', async ({ page, api }) => {
  const records = Array.from({ length: 350 }, (_, n) => ({
    record_id: 'r' + n, values: { title: 'Row ' + String(n).padStart(3, '0'), status: n >= 348 ? 'done' : 'todo' },
  }))
  const ws = await treeWorkspace(api, 'paging ' + Date.now(), { tree: false, records })
  const key = 'block:view/table'
  const filter = { op: 'cmp', field_id: 'status', operator: 'eq', value: 'done' }
  const sorts = [{ field_id: 'title', direction: 'desc' }]
  const layout = { desktop: 'grid' }
  await api.rpc(ALICE, 'ws.set_user_state', { workspace_id: ws.workspace_id, entries: { [key]: {
    filter: { op: 'and', args: [filter, { ...filter, field_id: 'gone' }] },
    sorts: [{ field_id: 'removed', direction: 'asc' }, ...sorts], layout,
  } } })
  const head = await api.headSeq(ALICE, ws.workspace_id)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await expect(table(page)).toHaveAttribute('data-total', '2')
  await expect(table(page).getByTestId('aiws-row').first()).toHaveAttribute('data-record-id', 'r349')
  await expect.poll(() => viewState(api, ws, key)).toEqual({ filter, sorts, layout })
  await expect.poll(() => viewState(api, ws, key, BOB)).toBeNull()
  await table(page).getByTestId('aiws-filter-open-view').click()
  await table(page).getByTestId('aiws-filter-clear').click()
  await expect(table(page)).toHaveAttribute('data-total', '350')
  await expect.poll(() => viewState(api, ws, key)).toEqual({ layout })
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head)
})

test('A1 a dated tree keeps manual order and moves a whole folded subtree across days in a single commit', async ({ page, api }) => {
  const ws = await treeWorkspace(api, 'dated tree ' + Date.now(), {
    base: { name: 'Start', date: null },
    records: [
      { record_id: 'later', values: { title: '09:00', due: 'D2', order: 'c' } },
      { record_id: 'first', values: { title: '15:00', due: 'D2', order: 'b' } },
      { record_id: 'nested', values: { title: '35 min', due: 'D2', parent: under('first'), order: 'a' } },
      { record_id: 'target', values: { title: 'D10', due: 'D10', order: 'b' } },
      { record_id: 'blank', values: { title: 'Unscheduled', order: 'a' } },
    ],
    view: { config: { tree_date_field: 'due' }, sorts: [{ field_id: 'due', direction: 'asc' }] },
  })
  const original = ['first:0', 'nested:1', 'later:0', 'target:0', 'blank:0']
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await expect.poll(() => rowIds(page)).toEqual(original)
  await fold(page, 'first').click()
  const head = await api.headSeq(ALICE, ws.workspace_id)
  await rowMenu(page, 'first', 'tree-move-to')
  await option(page.getByTestId('aiws-tree-move-pop'), 'target').click()
  await expect.poll(async () => (await values(api, ws)).nested.due).toBe('D10')
  const moved = await values(api, ws)
  expect(moved.first.due).toBe('D10')
  expect(moved.first.parent).toMatchObject(under('target'))
  expect(moved.nested.parent).toMatchObject(under('first'))
  expect(moved.later.due).toBe('D2')
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head + 1)
  await page.reload()
  await expect.poll(() => rowIds(page)).toEqual(['later:0', 'target:0', 'first:1', 'blank:0'])
  await fold(page, 'first').click()
  await cell(page, 'first', 'due').locator('[data-col]').focus()
  await page.keyboard.type('D0', { delay: 80 })
  await page.keyboard.press('Enter')
  await expect.poll(async () => (await values(api, ws)).nested.due).toBe('D0')
  await expect.poll(() => rowIds(page)).toEqual(original)
  expect((await values(api, ws)).first.parent).toBeUndefined()
  await rowMenu(page, 'later', 'tree-add-child')
  await expect.poll(async () => Object.keys(await values(api, ws)).length).toBe(6)
  const child = Object.values(await values(api, ws)).find(r => (r.parent as {selector?: {record_id?:string}})?.selector?.record_id === 'later')
  expect(child?.due).toBe('D2')
  expect(child?.order).toMatch(/^[a-z0-9]+$/)
  await expectAllCommitted(page)
})

test('A summary tree in a Flow table keeps dates and single-column cards, reveals filtered children and scrolls across pages', async ({ page, api }) => {
  const fields = [...FIELDS,
    { field_id: 'finish', name: 'Until', type: 'date', nullable: true },
    { field_id: 'lead', name: 'Lead', type: 'person', multiple: true, nullable: true },
    { field_id: 'description', name: 'Details', type: 'text', nullable: true },
    { field_id: 'photo', name: 'Icon', type: 'object_ref', ref_purpose: 'image', nullable: true },
    { field_id: 'estimate', name: 'Estimate', type: 'number', nullable: true },
    { field_id: 'actual', name: 'Actual', type: 'number', nullable: true },
    { field_id: 'unit', name: 'Unit', type: 'text', nullable: true }]
  const card = { mode: 'summary', style: 'media', title: 'title', date: 'due', end_date: 'finish', status: 'status',
    thumbnail: 'photo', assignee: 'lead', paid: 'actual', quote: 'estimate', currency: 'unit', summary: 'description' }
  const records = [
    { record_id: 'opening', values: { title: 'Opening', order: 'b', due: '2027-04-03', finish: '2027-04-04', status: 'todo', actual: 0, estimate: 1122, unit: 'CNY' } },
    { record_id: 'stage', values: { title: 'Prepare stage', order: 'c', parent: under('opening'), description: 'light check', status: 'doing', estimate: 60000, unit: 'JPY' } },
    ...Array.from({ length: 207 }, (_, i) => ({ record_id: 'r' + i, values: { title: 'Session ' + i, order: 'd' + String(i).padStart(3, '0') + 'a' } })),
  ]
  const ws = await treeWorkspace(api, 'summary-tree ' + Date.now(), { fields, records, base: null, view: {
    fields: fields.map(f => ({ field_id: f.field_id })), config: { layout: 'cards', card, expand_depth: 1 },
  } })
  const head = await api.headSeq(ALICE, ws.workspace_id)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  const list = table(page).getByTestId('aiws-table-scroll-view')
  const cardAt = (id: string) => list.locator('[data-record-id="' + id + '"]')
  const root = cardAt('opening')
  const child = cardAt('stage')
  const search = table(page).getByTestId('aiws-card-search')
  await expect(list).toHaveAttribute('data-mode', 'summary')
  await expect(table(page).getByTestId('aiws-card-count')).toContainText('208')
  await expect(root).toContainText('2027-04-03 – 2027-04-04')
  await expect(root.locator('.aiws-card-placeholder')).toBeVisible()
  await expect(root.getByTestId('aiws-card-amount')).toContainText('实付')
  await expect(root.getByTestId('aiws-card-amount')).not.toContainText('1,122')
  await expect(child).toHaveCount(0)
  await search.fill('light check')
  await expect(child).toBeVisible()
  await expect(root).toHaveAttribute('data-context', 'true')
  await expect(table(page)).toHaveAttribute('data-matched', '1')
  await search.clear()
  await expect(child).toHaveCount(0)
  await fold(page, 'opening').click()
  await expect(child).toBeVisible()
  expect((await child.boundingBox())!.y).toBeGreaterThan((await root.boundingBox())!.y)
  await expect(child.getByTestId('aiws-card-amount')).toContainText('60,000')
  await expect(child.getByTestId('aiws-card-amount')).toContainText('报价')
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head)
  await root.getByTestId('aiws-card-status').click()
  await expect(page.getByTestId('aiws-table-record-panel')).toHaveCount(0)
  await page.getByTestId('aiws-card-quick').getByRole('option', { name: 'Done' }).click()
  await expect(root.getByTestId('aiws-card-status')).toContainText('Done')
  await expectAllCommitted(page)
  await child.getByTestId('aiws-card-assignee').click()
  const bob = page.getByTestId('aiws-people-picker').locator('[data-principal="bob"]')
  await bob.click()
  await page.getByTestId('aiws-card-quick').getByRole('button', { name: '保存' }).click()
  await expect(child.getByTestId('aiws-card-assignee')).toContainText('bob')
  await expectAllCommitted(page)
  await fold(page, 'opening').click()
  await table(page).getByTestId('aiws-filter-open-view').click()
  const filter = page.getByTestId('aiws-filter-panel')
  await filter.getByTestId('aiws-filter-row').locator('select').first().selectOption('lead')
  await filter.getByTestId('aiws-field-people').click()
  await bob.click()
  await page.keyboard.press('Escape')
  await filter.getByTestId('aiws-filter-apply').click()
  await expect(table(page)).toHaveAttribute('data-matched', '1')
  await expect(child).toBeVisible()
  await filter.getByTestId('aiws-filter-clear').click()
  await expect(child).toHaveCount(0)
  await table(page).getByTestId('aiws-filter-open-view').click()
  await fold(page, 'opening').click()
  await child.getByTestId('aiws-card-amount').click()
  await expect(page.getByTestId('aiws-record-field-estimate').locator('input')).toBeFocused()
  await page.getByTestId('aiws-table-record-close').click()
  const host = page.getByTestId('aiws-flow-host')
  expect(await list.evaluate(el => getComputedStyle(el).overflowY)).toBe('visible')
  await expect.poll(async () => {
    await host.evaluate(el => { el.scrollTop = el.scrollHeight })
    return cardAt('r206').count()
  }).toEqual(1)
  await expect(cardAt('r206')).toBeInViewport()
  await host.evaluate(el => { el.scrollTop = 0 })
  await expect(root).toBeInViewport()
  await page.getByTestId('aiws-table-properties').click()
  await page.getByTestId('aiws-setup-cards').click()
  await expect(page.getByTestId('aiws-card-mode').locator('[value="grouped"]')).toHaveCount(0)
  await expect(page.getByTestId('aiws-card-field-assignee')).toHaveValue('lead')
  await page.getByTestId('aiws-card-field-assignee').selectOption('')
  await page.getByTestId('aiws-card-save').click()
  await expect(page.getByTestId('aiws-card-setup-panel')).toHaveCount(0)
  await expectAllCommitted(page)
  const saved = (await cellPayload(api, ws)).config as { card: Json; item_style?: string }
  expect(saved.card.mode).toBe('summary')
  expect(saved.card.assignee).toBeUndefined()
  expect(saved.item_style).toBeUndefined()
})

async function setSummaryCard(api: Api, ws: Ws, card: Json) {
  const rev = (await api.read(ALICE, ws.workspace_id, 'view')).content.key_revs.config
  const result = await api.commit(ALICE, ws, [{ op: 'entity.set_keys', entity_id: 'view',
    keys: [{ key: 'config', value: { layout: 'cards', card }, expect: { rev } }] }])
  expect(result.status, JSON.stringify(result)).toBe('accepted')
}

test('Card renderer · workspace package, rebinding, read-only actions and live revocation', async ({ api, page }) => {
  const fields = [...FIELDS,
    { field_id: 'category', name: 'Category', type: 'select', options: [{ option_id: 'lodging', label: 'Stay' }] },
    { field_id: 'charge', name: 'Charge', type: 'select', options: [{ option_id: 'included', label: 'Included' }] },
    { field_id: 'preview', name: 'Photo', type: 'object_ref', ref_purpose: 'image', nullable: true },
    { field_id: 'total', name: 'Total', type: 'number' },
  ]
  const card = { mode: 'summary', title: 'title', status: 'status', thumbnail: 'preview', kind: 'category', paid: 'total' }
  const ws = await treeWorkspace(api, 'Card permissions ' + Date.now(), { fields, base: null,
    records: ['root', 'child'].map((id, i) => ({ record_id: id, values: {
      title: i ? 'Room' : 'Hotel', category: 'lodging', charge: 'included', status: 'doing', total: i ? 12 : 48, order: 'b', ...(i ? { parent: under('root') } : {}),
    } })),
    view: { fields: fields.map(f => ({ field_id: f.field_id })), config: { layout: 'cards', card } },
  })
  const { workspace_id } = ws
  const source = await api.freeCanvas(ALICE, 'Card author ' + Date.now())
  const built = await api.build(ALICE, source.workspace_id, 'card-renderer/')
  const pkg_id = 'card-sample-' + Date.now()
  const saved = await api.rpc(ALICE, 'ext.install', { from: { workspace_id: source.workspace_id, entity_ids: [built.def_entity_id] }, package: { name: pkg_id, version: '0.1.0' } })
  expect(saved.pkg_id, JSON.stringify(saved)).toBe(pkg_id)
  const imported = await api.rpc(ALICE, 'ext.import', { workspace_id, items: [{ pkg_id, ident: built.ident }] })
  expect(imported.status, JSON.stringify(imported)).toBe('accepted')
  const renderer = { entity_id: imported.def_entity_id, version: 1, fields: { billing: 'charge' } }
  expect(renderer.entity_id).not.toBe(built.def_entity_id)
  const photo = await api.uploadAsset(ALICE, workspace_id, Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII=', 'base64'))
  const attached = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'image', type_id: 'buckyos.asset-ref', parent_id: 'data', order_key: 'a', payload: { object_id: photo.object_id, file_name: 'Hotel.png' } },
    { op: 'table.set_values', source_id: 'plan', values: [{ record_id: 'root', field_id: 'preview', value: { entity_id: 'image', version: { mode: 'live_head' } }, expect: { rev: 0 } }] },
  ])
  expect(attached.status, JSON.stringify(attached)).toBe('accepted')
  await setSummaryCard(api, ws, { ...card, renderer })
  await openWorkspacePage(page, BOB, workspace_id, 'page')
  const root = table(page).locator('[data-record-id="root"]')
  const child = table(page).locator('[data-record-id="child"]')
  const custom = root.getByTestId('aiws-card-rendered')
  await expect(custom.locator('img')).toBeVisible()
  await expect(child).toContainText(/分摊\s*12/)
  await custom.getByTestId('aiws-card-menu').click()
  await expect(menu(page, 'tree-add-child')).toBeVisible()
  const revoke = async (resource: string, deny: string[]) => {
    const acl = await api.rpc(ALICE, 'acl.set', { workspace_id, changes: [{ subject: 'bob', resource, deny }] })
    expect(acl.ok, JSON.stringify(acl)).toBe(true)
  }
  await revoke('plan', ['append', 'update', 'delete'])
  await expect(menu(page, 'tree-add-child')).toHaveCount(0)
  await expect(custom.getByTestId('aiws-card-status')).toHaveCount(0)
  await expect(custom.locator('[data-field-id="status"]')).toHaveText('Doing')
  await revoke('image', ['read'])
  await expect(custom).toBeVisible()
  await expect(custom.locator('img')).toHaveCount(0)
  await revoke(renderer.entity_id, ['read'])
  await expect(custom).toHaveCount(0)
  await expect(root.locator('.aiws-card-main')).toContainText('Hotel')
  await expect(root.locator('img')).toHaveCount(0)
  await page.keyboard.press('Escape')
  const head = await api.headSeq(ALICE, workspace_id)
  await root.press('Enter')
  await expect(page.getByTestId('aiws-table-record-panel')).toHaveAttribute('data-record-id', 'root')
  expect(await api.headSeq(ALICE, workspace_id)).toBe(head)
})

test('Card renderer · one bad row, collaborative updates, virtual scrolling and style changes', async ({ api, page }, info) => {
  const card = { mode: 'summary', title: 'title', status: 'status', actions: 'menu' }
  const records = Array.from({ length: 211 }, (_, i) => ({
    record_id: 'r' + i, values: { title: i === 1 ? 'Bad row' : 'Session ' + i, status: 'todo', order: 'b' + String(i).padStart(3, '0') + 'a' },
  }))
  const ws = await treeWorkspace(api, 'Sessions ' + Date.now(), { records, base: null, view: { config: { layout: 'cards', card } } })
  const { buildProgram } = await import('../../src/app/aiworkspace/ui/table/cardProgram')
  const { createHash } = await import('node:crypto')
  const source = `function render({ row, Field, Action }) {
      if (row.title === "Bad row") return <Action name="unsupported" />
      return <article><header>{row.title}</header><Field name="status" /><Action name="more" /></article>
    }`
  const program = { version: 1, sourceHash: createHash('sha256').update(source).digest('hex'), ops: buildProgram(source) }
  const built = await api.build(ALICE, ws.workspace_id, {
    'component.json': { manifest_version: 5, kind: 'html', host_api: 8, title: 'Session',
      ident: { author_did: 'did:bns:alice', name: 'session' }, accepts: ['buckyos.table-source'], entry: { html: 'card.json', js: 'render.jsx' } },
    'card.json': { card_renderer: 1, program },
    'render.jsx': source,
  })
  const renderer = { entity_id: built.def_entity_id, version: 1 }
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  const cardAt = (id: string) => table(page).locator('[data-record-id="' + id + '"]')
  const root = cardAt('r0')
  const host = page.getByTestId('aiws-flow-host')
  const workers = () => page.workers().filter(worker => worker.url().includes('card.worker')).length
  const profile = async (custom: boolean) => {
    await page.reload()
    const first = custom ? root.locator('article') : root.locator('.aiws-card-main')
    const firstMs = await page.waitForFunction(selector => {
      const el = document.querySelector('[data-record-id="r0"] ' + selector)
      if (el?.textContent?.includes('Session 0') && el.getBoundingClientRect().height) return Math.round(performance.now())
    }, custom ? 'article' : '.aiws-card-main').then(value => value.jsonValue())
    await expect(cardAt('r1').locator('.aiws-card-main')).toContainText('Bad row')
    if (custom) await expect(cardAt('r2').locator('article')).toContainText('Session 2')
    const slowFrames = await host.evaluate(async el => {
      let last = 0, slow = 0
      for (let i = 0; i <= 60; i++) {
        const now = await new Promise<number>(resolve => requestAnimationFrame(resolve))
        if (last && now - last > 25) slow++
        last = now
        el.scrollTop = i * 90
      }
      return slow
    })
    const session = await page.context().newCDPSession(page)
    await session.send('HeapProfiler.collectGarbage')
    const { usedSize } = await session.send('Runtime.getHeapUsage')
    await session.detach()
    const instances = workers()
    console.log('Card metrics', { custom, firstMs, slowFrames, heap: usedSize, instances })
    await info.attach(custom ? 'renderer' : 'builtin', { contentType: 'application/json',
      body: JSON.stringify({ firstMs, slowFrames, mainHeapMiB: Math.round(usedSize / 1048576), instances }) })
    expect(instances).toBe(custom ? 1 : 0)
    expect(await table(page).getByTestId('aiws-table-card').count()).toBeLessThan(40)
    await expect.poll(async () => {
      await host.evaluate(el => { el.scrollTop = el.scrollHeight })
      return cardAt('r210').count()
    }).toBe(1)
    const end = cardAt('r210')
    if (custom) await expect(end.locator('article')).toContainText('Session 210')
    await expect(end).toBeInViewport()
    await host.evaluate(el => { el.scrollTop = 0 })
    await expect(first).toBeInViewport()
  }
  await profile(false)
  await setSummaryCard(api, ws, { ...card, renderer })
  await expect(root.locator('article')).toContainText('Session 0')
  await profile(true)
  const first = (await api.table(BOB, ws.workspace_id, { source_id: 'plan', tree: false })).rows.find(r => r.record_id === 'r0')!
  const updated = 'Workshop ' + 'W'.repeat(320)
  const edit = await api.commit(BOB, ws, [{ op: 'table.set_values', source_id: 'plan',
    values: [{ record_id: 'r0', field_id: 'title', value: updated, expect: { rev: first.revs.title } }] }])
  expect(edit.status, JSON.stringify(edit)).toBe('accepted')
  await expect(root.locator('article header')).toHaveText(updated)
  await expect.poll(async () => {
    const top = (await root.boundingBox())!
    return Math.round((await cardAt('r1').boundingBox())!.y - top.y - top.height)
  }).toBeGreaterThanOrEqual(0)
  for (const bad of [{ ...renderer, version: 999 }, { ...renderer, entity_id: 'gone' }]) {
    await setSummaryCard(api, ws, { ...card, renderer: bad })
    await expect(root.locator('.aiws-card-main')).toContainText(updated)
    await expect.poll(workers).toBe(0)
    await setSummaryCard(api, ws, { ...card, renderer })
    await expect(root.locator('article header')).toHaveText(updated)
  }
  await setSummaryCard(api, ws, card)
  await expect(root.locator('.aiws-card-main')).toContainText(updated)
  await expect.poll(workers).toBe(0)
})

test('A fixed tree partition owns every inserted row and scopes moves, dates and deletion to that partition', async ({ page, api }) => {
  const ws = await treeWorkspace(api, `tree partitions ${Date.now()}`, {
    fields: [...FIELDS, { field_id: 'branch', name: 'Branch', type: 'text' }],
    view: {
      config: { partition_field: 'branch', create_defaults: { branch: 'left' }, tree_date_field: 'due' },
      fields: ['title', 'due', 'branch'].map(field_id => ({ field_id })),
    },
    records: [
      { record_id: 'first', values: { title: 'First', branch: 'left', due: 'D0', order: 'b' } },
      { record_id: 'next', values: { title: 'Next', branch: 'left', due: 'D1', order: 'd' } },
      { record_id: 'foreign', values: { title: 'Foreign', branch: 'right', due: 'D0', order: 'c' } },
      { record_id: 'linked', values: { title: 'Foreign child', branch: 'right', due: 'D0', order: 'b', parent: under('first') } },
    ],
  })
  const before = await values(api, ws)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await expect.poll(() => rowIds(page)).toEqual(['first:0', 'next:0'])
  await cell(page, 'first', 'branch').locator('[data-col]').focus()
  await page.keyboard.type('right')
  await expect(cell(page, 'first', 'branch').locator('input')).toHaveCount(0)
  await title(page, 'first').focus()
  await page.keyboard.type('Edited')
  await page.keyboard.press('Enter')
  await expect.poll(async () => (await values(api, ws)).first.title).toBe('Edited')
  await rowMenu(page, 'first', 'tree-add-child')
  await expect(table(page).getByTestId('aiws-row')).toHaveCount(3)
  await title(page, 'first').focus()
  await paste(page, { 'text/plain': '- New root\n  - Sub-item' })
  await expect(table(page).getByTestId('aiws-row')).toHaveCount(5)
  const added = Object.entries(await values(api, ws)).filter(([id]) => !before[id])
  expect(added).toHaveLength(3)
  for (const [, row] of added) expect(row).toMatchObject({ branch: 'left', due: 'D0' })
  const root = added.find(([, row]) => row.title === 'New root')!
  expect(added.find(([, row]) => row.title === 'Sub-item')![1].parent).toMatchObject(under(root[0]))
  await rowMenu(page, 'first', 'tree-move-to')
  const picker = page.getByTestId('aiws-tree-move-pop')
  await expect(option(picker, 'next')).toBeVisible()
  await expect(option(picker, 'foreign')).toHaveCount(0)
  await expect(option(picker, 'linked')).toHaveCount(0)
  await option(picker, 'next').click()
  await expect.poll(async () => (await values(api, ws)).first.due).toBe('D1')
  await cell(page, 'first', 'due').locator('[data-col]').focus()
  await page.keyboard.type('D2', { delay: 80 })
  await page.keyboard.press('Enter')
  await expect.poll(async () => (await values(api, ws)).first.due).toBe('D2')
  const edited = await values(api, ws)
  expect(edited.linked).toEqual(before.linked)
  expect(edited.foreign).toEqual(before.foreign)
  await rowMenu(page, 'first', 'delete-rows')
  await page.getByTestId('aiws-table-confirm-ok').click()
  await expect.poll(async () => (await values(api, ws)).first).toBeUndefined()
  const after = await values(api, ws)
  expect(after.foreign).toEqual(before.foreign)
  expect(after.linked).toBeDefined()
  expect(Object.keys(after)).toHaveLength(5)
  await expectAllCommitted(page)
})
