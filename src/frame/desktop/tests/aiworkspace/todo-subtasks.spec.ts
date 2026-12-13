/* The to-do control's subtasks, status looks, assignees and relative due dates (notepads/aiws-todo-calendar-todo.md §3.2
 * T1–T4, §3.1 R4, §7.2–§7.4): a list that is a tree — indented, folded by its reader, levels changed with Tab, by
 * dragging and from the menu, one Commit each; the first subtask (or assignment) of a table made before them gives the
 * table its field, for someone who may change its structure; statuses with an icon, a colour and a title style, set in
 * the control's settings and chosen where the item is; people as faces; a due date counted from the table's base date.
 * Real backend. */

import { devices, type Locator, type Page } from '@playwright/test'
import { Fingers } from './touchFingers'
import { asUser, openCanvas, test, expect, workspacePage, type Api } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'
const SHOTS = 'test-results/aiworkspace-todo-subtasks'

type Json = Record<string, unknown>
type Ws = { workspace_id: string; epoch: string }

const STATUS = { field_id: 'status', name: 'Status', type: 'select', required: true, default: 'todo', options: [
  { option_id: 'todo', label: 'To do' }, { option_id: 'doing', label: 'In progress', color: 'amber', icon: 'half' }, { option_id: 'done', label: 'Done' }, { option_id: 'skipped', label: 'Not applicable' },
] }
/** A to-do table as it is made today: subtasks (a parent and the tree declaration) and assignees. */
const FIELDS = [
  { field_id: 'title', name: 'Title', type: 'text', required: true },
  STATUS,
  { field_id: 'due', name: 'Due', type: 'date', nullable: true },
  { field_id: 'order', name: 'Order', type: 'text', nullable: true },
  { field_id: 'done_at', name: 'Completed', type: 'datetime', nullable: true },
  { field_id: 'parent', name: 'Parent', type: 'object_ref', ref_purpose: 'record', ref_table: 'tasks', nullable: true },
  { field_id: 'assignee', name: 'Assignee', type: 'person', multiple: true, nullable: true },
  { field_id: 'ext', name: 'Extension', type: 'json', nullable: true },
]
/** One made before subtasks and assignees. */
const OLD_FIELDS = [
  { field_id: 'title', name: 'Title', type: 'text', required: true },
  { field_id: 'status', name: 'Status', type: 'select', required: true, options: [{ option_id: 'todo', label: 'To do' }, { option_id: 'doing', label: 'In progress' }, { option_id: 'done', label: 'Done' }] },
  { field_id: 'due', name: 'Due', type: 'date', nullable: true },
  { field_id: 'order', name: 'Order', type: 'text', nullable: true },
  { field_id: 'done_at', name: 'Completed', type: 'datetime', nullable: true },
  { field_id: 'ext', name: 'Extension', type: 'json', nullable: true },
]

const under = (record: string) => ({ entity_id: 'tasks', version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id: record } })

const TRIP = [
  { record_id: 'pack', values: { title: 'Pack bags', status: 'todo', order: 'b' } },
  { record_id: 'shoes', values: { title: 'Shoes', status: 'todo', order: 'b', parent: under('pack') } },
  { record_id: 'socks', values: { title: 'Socks', status: 'done', order: 'd', done_at: '2026-01-01T10:00:00Z', parent: under('pack') } },
  { record_id: 'book', values: { title: 'Book hotel', status: 'doing', order: 'd', assignee: ['alice', 'bob'] } },
  { record_id: 'visa', values: { title: 'Visa', status: 'todo', order: 'f' } },
  { record_id: 'old', values: { title: 'Renew passport', status: 'done', order: 'h', done_at: '2026-01-01T10:00:00Z' } },
]

/** A free canvas with a to-do table and the control `tl` bound to it, shared with bob. */
async function todoWorkspace(api: Api, title: string, opts: { old?: boolean; records?: Json[]; base?: Json; bobCaps?: string[]; second?: boolean } = {}): Promise<Ws> {
  const ws = await api.freeCanvas(ALICE, title)
  const payload = opts.old ? { title_field_id: 'title', fields: OLD_FIELDS } : { title_field_id: 'title', fields: FIELDS, tree: { parent_field: 'parent', order_field: 'order' }, ...(opts.base ? { base_date: opts.base } : {}) }
  const records = opts.records ?? (opts.old ? [
    { record_id: 'a', values: { title: 'Write the report', status: 'todo', order: 'b' } },
    { record_id: 'b', values: { title: 'Call the bank', status: 'todo', order: 'd' } },
  ] : TRIP)
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'tasks', type_id: 'buckyos.table-source', schema_id: 'buckyos.todo@1', parent_id: 'free-content', order_key: 'a', name: 'Tasks', payload },
    { op: 'entity.create', entity_id: 'tl', type_id: 'buckyos.container', parent_id: 'free', order_key: 'b', placement: { x: 40, y: 40, w: 520, h: 560 },
      payload: { kind: 'todo', layout: { mode: 'data' }, title: 'Trip', bindings: { items: { entity_id: 'tasks' } } } },
    // a second to-do control on the same table
    ...(opts.second ? [{ op: 'entity.create', entity_id: 't2', type_id: 'buckyos.container', parent_id: 'free', order_key: 'c', placement: { x: 600, y: 40, w: 420, h: 560 },
      payload: { kind: 'todo', layout: { mode: 'data' }, title: 'Same table', bindings: { items: { entity_id: 'tasks' } } } }] : []),
    { op: 'table.insert_records', source_id: 'tasks', records },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: opts.bobCaps ?? ['read', 'update', 'append', 'comment'] }] })
  return ws
}

async function values(api: Api, ws: Ws, record: string): Promise<Json> {
  const read = await api.rpc(ALICE, 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'tasks', selector: { kind: 'table_record', record_id: record } }) as { content: { values: Json } }
  return read.content.values
}
/** The record a to-do is under (null: the top level). */
async function parentOf(api: Api, ws: Ws, record: string): Promise<string | null> {
  const ref = (await values(api, ws, record)).parent as { selector?: { record_id?: string } } | null | undefined
  return ref?.selector?.record_id ?? null
}
/** Every to-do by its title: its id and the title of the one it is under. */
async function titles(api: Api, ws: Ws): Promise<Record<string, { id: string; parent: string | null; order: string }>> {
  const rows = (await api.table(ALICE, ws.workspace_id, { source_id: 'tasks', tree: false, limit: 500 })).rows as unknown as { record_id: string; values: { title: string; order?: string; parent?: { selector?: { record_id?: string } } | null } }[]
  const title = new Map(rows.map((r) => [r.record_id, r.values.title]))
  return Object.fromEntries(rows.map((r) => {
    const parent = r.values.parent?.selector?.record_id
    return [r.values.title, { id: r.record_id, parent: parent ? title.get(parent) ?? parent : null, order: r.values.order ?? '' }]
  }))
}
async function table(api: Api, ws: Ws): Promise<{ fields: Array<Json & { field_id: string; options?: Json[] }>; tree: Json | null; base_date: Json | null }> {
  const read = await api.rpc(ALICE, 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'tasks' }) as { content: { fields: Array<Json & { field_id: string }>; payload: { tree?: Json; base_date?: Json } } }
  return { fields: read.content.fields, tree: read.content.payload.tree ?? null, base_date: read.content.payload.base_date ?? null }
}
const statusOptions = async (api: Api, ws: Ws) => ((await table(api, ws)).fields.find((f) => f.field_id === 'status')?.options ?? []) as Array<{ option_id: string; label: string; color?: string; icon?: string }>
async function viewState(api: Api, ws: Ws, who = ALICE): Promise<Json | undefined> {
  const state = await api.rpc(who, 'ws.get_user_state', { workspace_id: ws.workspace_id }) as { entries: Record<string, Json> }
  return state.entries['block:tl/view']
}

/** Select the control (a press on its header) so its body takes input. */
async function activate(page: Page) {
  const head = await page.getByTestId('aiws-todo-head-tl').boundingBox()
  if (!head) throw new Error('the control is not on screen')
  await page.mouse.click(head.x + 200, head.y + 12)
  await expect(page.getByTestId('aiws-data-body-tl')).toHaveAttribute('data-active', 'true')
}

const item = (page: Page, id: string, node = 'title') => page.locator(`[data-proj="tl~${node}~${id}"]`)
const box = async (locator: Locator) => {
  const b = await locator.boundingBox()
  if (!b) throw new Error('not on screen')
  return b
}
const undoCount = async (page: Page) => Number(await page.getByTestId('aiws-undo').getAttribute('data-count'))
const menu = (page: Page, id: string) => page.getByTestId('aiws-todo-itemmenu-tl').getByTestId(`aiws-ctl-menu-${id}`)
async function itemMenu(page: Page, id: string, entry: string) {
  await item(page, id).click({ button: 'right' })
  await menu(page, entry).click()
}
/** An item's details, from its menu (a double click on the title renames it). */
async function openDetail(page: Page, id: string): Promise<Locator> {
  await itemMenu(page, id, 'detail')
  const detail = page.getByTestId('aiws-todo-detail-tl')
  await expect(detail.getByTestId(`aiws-todo-form-${id}`)).toBeVisible()
  return detail
}
/** The control's view menu is the Block's: the ⋯ of its title row. */
async function viewMenu(page: Page, entry: string) {
  await page.getByTestId('aiws-todo-menu-tl').click()
  await page.getByTestId('aiws-context-menu').getByTestId(`aiws-menu-control-${entry}`).click()
}
/** Paste plain text into a field (what Ctrl+V does with a copied list). */
async function paste(field: Locator, text: string) {
  await field.focus()
  await field.evaluate((el, text) => {
    const data = new DataTransfer()
    data.setData('text/plain', text)
    el.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
  }, text)
}
/** Drag a row by its title to a point, showing where it would land before it is let go. */
async function dragRow(page: Page, id: string, to: { x: number; y: number }, mark: 'aiws-todo-into' | 'aiws-todo-insert') {
  const from = await box(item(page, id))
  await page.mouse.move(from.x + 20, from.y + from.height / 2)
  await page.mouse.down()
  await page.mouse.move(from.x + 24, from.y + from.height / 2 - 8, { steps: 3 })
  await page.mouse.move(to.x, to.y, { steps: 8 })
  await expect(page.getByTestId(mark)).toBeVisible()
}

test('TS01 list: subtasks sit indented under their parent, folding is the reader\'s own, a subtask is typed in place, Tab and Shift+Tab change the level', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-tree ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  // a subtask starts one level to the right; a completed one stays under its open parent, a completed tree goes below
  const pack = await box(item(page, 'pack', 'bg'))
  const shoes = await box(item(page, 'shoes', 'bg'))
  const socks = await box(item(page, 'socks', 'bg'))
  const book = await box(item(page, 'book', 'bg'))
  expect(shoes.x - pack.x).toBeGreaterThan(12)
  expect(socks.x).toBeCloseTo(shoes.x, 0)
  expect(book.x).toBeCloseTo(pack.x, 0)
  expect(socks.y).toBeGreaterThan(shoes.y)
  expect(socks.y).toBeLessThan(book.y)
  const doneHead = await box(page.getByTestId('aiws-todo-donehead-tl'))
  expect((await box(item(page, 'old', 'bg'))).y).toBeGreaterThan(doneHead.y)
  expect(socks.y).toBeLessThan(doneHead.y)
  await expect(page.getByTestId('aiws-todo-count-tl')).toContainText('4')
  await expect(item(page, 'pack', 'fold')).toBeVisible()
  await expect(item(page, 'visa', 'fold')).toHaveCount(0)
  await page.screenshot({ path: `${SHOTS}/ts01-tree.png` })

  // the arrow folds: the reader's own state, nothing written to the document
  const head = await api.headSeq(ALICE, ws.workspace_id)
  await item(page, 'pack', 'fold').click()
  await expect(item(page, 'shoes')).toHaveCount(0)
  await expect.poll(async () => (await viewState(api, ws))?.folded).toEqual(['pack'])
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head)
  expect((await viewState(api, ws, BOB))?.folded).toBeUndefined()
  // ← and → fold and unfold the selected parent
  await item(page, 'pack').click()
  await page.keyboard.press('ArrowRight')
  await expect(item(page, 'shoes')).toBeVisible()
  await page.keyboard.press('ArrowLeft')
  await expect(item(page, 'shoes')).toHaveCount(0)
  await item(page, 'pack', 'fold').click()
  await expect(item(page, 'shoes')).toBeVisible()

  // "Add a subtask": a row under the item, Enter keeps adding, Escape ends
  const undos = await undoCount(page)
  await itemMenu(page, 'book', 'subtask')
  const add = page.getByTestId('aiws-todo-subadd-tl')
  await expect(add).toBeFocused()
  expect((await box(add)).x).toBeGreaterThan(book.x + 12)
  await add.fill('Confirm by mail')
  await add.press('Enter')
  await expect(add).toHaveValue('')
  await add.fill('Pay the deposit')
  await add.press('Enter')
  await add.press('Escape')
  await expect(add).toHaveCount(0)
  await expect.poll(async () => (await titles(api, ws))['Pay the deposit']?.parent).toBe('Book hotel')
  const made = await titles(api, ws)
  expect(made['Confirm by mail'].parent).toBe('Book hotel')
  expect(made['Confirm by mail'].order < made['Pay the deposit'].order).toBe(true)
  await expect(page.getByTestId('aiws-undo')).toHaveAttribute('data-count', String(undos + 2))
  await expect(item(page, 'book', 'fold')).toBeVisible()

  // Tab: under the item before it — one Commit, undone as one
  await item(page, 'visa').click()
  await page.keyboard.press('Tab')
  await expect.poll(() => parentOf(api, ws, 'visa')).toBe('book')
  await expect(page.getByTestId('aiws-undo')).toHaveAttribute('data-count', String(undos + 3))
  await expect.poll(async () => (await box(item(page, 'visa', 'bg'))).x).toBeGreaterThan(book.x + 12)
  await page.keyboard.press('Control+z')
  await expect.poll(() => parentOf(api, ws, 'visa')).toBeNull()
  await expect.poll(async () => (await box(item(page, 'visa', 'bg'))).x).toBeCloseTo(book.x, 0)
  // Shift+Tab: out again, to follow what it was under
  await page.keyboard.press('Tab')
  await expect.poll(() => parentOf(api, ws, 'visa')).toBe('book')
  await page.keyboard.press('Shift+Tab')
  await expect.poll(() => parentOf(api, ws, 'visa')).toBeNull()
  const level = await titles(api, ws)
  expect(level.Visa.order > level['Book hotel'].order).toBe(true)
  // the first of its level has nothing to go under
  await item(page, 'pack').click()
  await page.keyboard.press('Tab')
  await page.waitForTimeout(300)
  expect(await parentOf(api, ws, 'pack')).toBeNull()
})

test('TS02 list: a row dragged onto the middle of another becomes its subtask; dragged left it leaves its parent — where it lands is shown first', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-drag-level ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  const undos = await undoCount(page)
  // onto the middle of "Book hotel": its subtask
  const book = await box(item(page, 'book', 'bg'))
  await dragRow(page, 'visa', { x: book.x + 80, y: book.y + book.height / 2 }, 'aiws-todo-into')
  await page.screenshot({ path: `${SHOTS}/ts02-into.png` })
  await page.mouse.up()
  await expect.poll(() => parentOf(api, ws, 'visa')).toBe('book')
  await expect(page.getByTestId('aiws-undo')).toHaveAttribute('data-count', String(undos + 1))
  await expect(item(page, 'book', 'fold')).toBeVisible()

  // "Shoes" dragged below the last row and to the left: the top level, after everything
  const shoes = await box(item(page, 'shoes'))
  const last = await box(item(page, 'visa', 'bg'))
  await dragRow(page, 'shoes', { x: shoes.x + 20 - 70, y: last.y + last.height - 3 }, 'aiws-todo-insert')
  await expect(page.getByTestId('aiws-todo-insert')).toHaveAttribute('data-depth', '0')
  await page.mouse.up()
  await expect.poll(() => parentOf(api, ws, 'shoes')).toBeNull()
  const now = await titles(api, ws)
  expect(now.Shoes.order > now['Book hotel'].order).toBe(true)
  await expect(page.getByTestId('aiws-undo')).toHaveAttribute('data-count', String(undos + 2))

  // the same place held one level in: beside the row above, under its parent
  const again = await box(item(page, 'shoes'))
  const above = await box(item(page, 'visa', 'bg'))
  await dragRow(page, 'shoes', { x: again.x + 20 + 20, y: above.y + above.height - 3 }, 'aiws-todo-insert')
  await expect(page.getByTestId('aiws-todo-insert')).toHaveAttribute('data-depth', '1')
  await page.screenshot({ path: `${SHOTS}/ts02-line.png` })
  await page.mouse.up()
  await expect.poll(() => parentOf(api, ws, 'shoes')).toBe('book')
  const inside = await titles(api, ws)
  expect(inside.Shoes.order > inside.Visa.order).toBe(true)
  await page.keyboard.press('Control+z')
  await expect.poll(() => parentOf(api, ws, 'shoes')).toBeNull()

  // a parent takes what is under it along: "Book hotel" to the top, "Visa" still its subtask
  const first = await box(item(page, 'pack', 'bg'))
  const grip = await box(item(page, 'book'))
  await dragRow(page, 'book', { x: grip.x + 20, y: first.y + 3 }, 'aiws-todo-insert')
  await page.mouse.up()
  await expect.poll(async () => { const now = await titles(api, ws); return now['Book hotel'].order < now['Pack bags'].order }).toBe(true)
  expect(await parentOf(api, ws, 'book')).toBeNull()
  expect(await parentOf(api, ws, 'visa')).toBe('book')
  await expect.poll(async () => (await box(item(page, 'visa', 'bg'))).y < (await box(item(page, 'pack', 'bg'))).y).toBe(true)
})

test('TS03 list: deleting a to-do with subtasks says how many go; "only this one" moves them up; undo brings all back', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-delete ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  // one without subtasks goes at once
  await item(page, 'visa').click()
  await page.keyboard.press('Delete')
  await expect(item(page, 'visa')).toHaveCount(0)
  await expect(page.getByTestId('aiws-todo-confirm-tl')).toHaveCount(0)
  // with subtasks: asked first
  await item(page, 'pack').click()
  await page.keyboard.press('Delete')
  const confirm = page.getByTestId('aiws-todo-confirm-tl')
  await expect(confirm).toBeVisible()
  await expect(confirm).toContainText('Pack bags')
  await expect(confirm.getByTestId('aiws-todo-delete-all')).toContainText('3')
  await page.screenshot({ path: `${SHOTS}/ts03-confirm.png` })
  await confirm.getByTestId('aiws-todo-delete-only').click()
  await expect(item(page, 'pack')).toHaveCount(0)
  await expect(item(page, 'shoes')).toBeVisible()
  await expect.poll(() => parentOf(api, ws, 'shoes')).toBeNull()
  expect(await parentOf(api, ws, 'socks')).toBeNull()
  // they stand where it stood: before "Book hotel"
  const lifted = await titles(api, ws)
  expect(lifted.Shoes.order < lifted['Book hotel'].order).toBe(true)
  expect(lifted['Pack bags']).toBeUndefined()
  await page.keyboard.press('Control+z')
  await expect(item(page, 'pack')).toBeVisible()
  await expect.poll(() => parentOf(api, ws, 'shoes')).toBe('pack')
  // everything under it
  await itemMenu(page, 'pack', 'delete')
  await page.getByTestId('aiws-todo-confirm-tl').getByTestId('aiws-todo-delete-all').click()
  await expect(item(page, 'shoes')).toHaveCount(0)
  await expect.poll(async () => Object.keys(await titles(api, ws)).sort()).toEqual(['Book hotel', 'Renew passport'])
  await page.keyboard.press('Control+z')
  await expect.poll(async () => (await titles(api, ws)).Socks?.parent).toBe('Pack bags')
})

test('TS12 list: an undo that overtakes the table\'s refresh still shows what the service has — the deleted to-do is back, its subtasks under it', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-quick-undo ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  // the table is read slowly: the undo is answered before the refresh that follows the delete
  let slow = false
  await page.route('**/kapi/aiworkspace', async (route) => {
    const rpc = route.request().method() === 'POST' ? route.request().postDataJSON() : null
    if (slow && rpc?.method === 'doc.query') await new Promise((resolve) => setTimeout(resolve, 400))
    await route.continue()
  })
  await item(page, 'pack').click()
  await page.keyboard.press('Delete')
  slow = true
  await page.getByTestId('aiws-todo-confirm-tl').getByTestId('aiws-todo-delete-only').click()
  await expect(item(page, 'pack')).toHaveCount(0)
  await expect.poll(() => parentOf(api, ws, 'shoes')).toBeNull()
  await page.keyboard.press('Control+z')
  await expect.poll(() => parentOf(api, ws, 'shoes')).toBe('pack')
  await expect(item(page, 'pack')).toBeVisible()
  await expect.poll(async () => (await box(item(page, 'shoes', 'bg'))).x - (await box(item(page, 'pack', 'bg'))).x).toBeGreaterThan(12)
})

test('TS13 list: a parent and its subtasks do not follow each other; a tree joins the completed ones once all of it is over', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-independent ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  const y = async (id: string) => (await box(item(page, id, 'bg'))).y
  const doneHead = async () => (await box(page.getByTestId('aiws-todo-donehead-tl'))).y
  // the parent is completed: its open subtask stays open, and the tree stays where it is
  await item(page, 'pack', 'check').click()
  await expect.poll(async () => (await values(api, ws, 'pack')).status).toBe('done')
  expect((await values(api, ws, 'shoes')).status).toBe('todo')
  await expect(page.getByTestId('aiws-todo-count-tl')).toContainText('3')
  expect(await y('pack')).toBeLessThan(await doneHead())
  // its last open subtask is completed: the whole tree is over and moves down together
  await item(page, 'shoes', 'check').click()
  await expect.poll(async () => (await values(api, ws, 'shoes')).status).toBe('done')
  await expect.poll(async () => (await y('pack')) > (await doneHead())).toBe(true)
  expect(await y('shoes')).toBeGreaterThan(await y('pack'))
  expect((await box(item(page, 'shoes', 'bg'))).x).toBeGreaterThan((await box(item(page, 'pack', 'bg'))).x + 12)
  // the parent is reopened: back among the open ones with its completed subtasks under it; they stay completed
  await item(page, 'pack', 'check').click()
  await expect.poll(async () => (await values(api, ws, 'pack')).status).toBe('todo')
  await expect.poll(async () => (await y('socks')) < (await doneHead())).toBe(true)
  expect((await values(api, ws, 'shoes')).status).toBe('done')
  expect((await values(api, ws, 'socks')).status).toBe('done')
})

test('TS14 list: two people make each the other\'s parent — the later one is refused and the tree has no loop', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-loop ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  await item(page, 'visa').click()
  // alice's table is read slowly: she still sees the two side by side when bob's change is in
  let slow = true
  const answers: string[] = []
  await page.route('**/kapi/aiworkspace', async (route) => {
    const rpc = route.request().method() === 'POST' ? route.request().postDataJSON() : null
    if (slow && (rpc?.method === 'doc.query' || rpc?.method === 'doc.read')) await new Promise((resolve) => setTimeout(resolve, 1500))
    if (rpc?.method !== 'doc.commit') { await route.continue(); return }
    const response = await route.fetch()
    answers.push(String((await response.json() as { result?: { status?: string } }).result?.status))
    await route.fulfill({ response })
  })
  const info = await api.rpc(BOB, 'ws.get_info', { workspace_id: ws.workspace_id }) as { epoch: string }
  const book = await api.rpc(BOB, 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'tasks', selector: { kind: 'table_record', record_id: 'book' } }) as { content: { revs: Record<string, number> } }
  const his = await api.commit(BOB, { workspace_id: ws.workspace_id, epoch: info.epoch }, [
    { op: 'table.set_values', source_id: 'tasks', values: [{ record_id: 'book', field_id: 'parent', value: under('visa'), expect: { rev: book.content.revs.parent ?? 0 } }] },
  ])
  expect(his.status, JSON.stringify(his)).toBe('accepted')
  // Tab: "Visa" under "Book hotel", the item before it
  await page.keyboard.press('Tab')
  await expect.poll(() => answers).toEqual(['rejected'])
  slow = false
  expect(await parentOf(api, ws, 'visa')).toBeNull()
  expect(await parentOf(api, ws, 'book')).toBe('visa')
  // what the service has is shown: "Book hotel" under "Visa"
  await expect.poll(async () => (await box(item(page, 'book', 'bg'))).x - (await box(item(page, 'visa', 'bg'))).x).toBeGreaterThan(12)
})

test('TS16 list, the service answering late: a Shift+Tab or a second tick made before the first is answered is carried out after it, not refused', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-turns ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  const answers: string[] = []
  await page.route('**/kapi/aiworkspace', async (route) => {
    const rpc = route.request().method() === 'POST' ? route.request().postDataJSON() : null
    if (rpc?.method !== 'doc.commit') { await route.continue(); return }
    const response = await route.fetch()
    answers.push(String((await response.json() as { result?: { status?: string } }).result?.status))
    await new Promise((resolve) => setTimeout(resolve, 500))
    await route.fulfill({ response })
  })
  const book = await box(item(page, 'book', 'bg'))
  await item(page, 'visa').click()
  await page.keyboard.press('Tab')
  await expect.poll(async () => (await box(item(page, 'visa', 'bg'))).x).toBeGreaterThan(book.x + 12)
  await page.keyboard.press('Shift+Tab')
  await expect.poll(() => answers).toEqual(['accepted', 'accepted'])
  expect(await parentOf(api, ws, 'visa')).toBeNull()
  await expect.poll(async () => (await box(item(page, 'visa', 'bg'))).x).toBeCloseTo(book.x, 0)
  // ticked, and unticked at once
  await item(page, 'visa', 'check').click()
  await item(page, 'visa', 'check').click()
  await expect.poll(() => answers).toEqual(['accepted', 'accepted', 'accepted', 'accepted'])
  expect((await values(api, ws, 'visa')).status).toBe('todo')
  expect((await values(api, ws, 'visa')).done_at ?? null).toBeNull()
  await expect(page.getByTestId('aiws-todo-count-tl')).toContainText('4')
})

test('TS04 quick add: a pasted indented list becomes to-dos with their subtasks in one Commit; a typed line is one to-do', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-paste ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  const undos = await undoCount(page)
  const add = page.getByTestId('aiws-todo-add-tl')
  await paste(add, '- Kyoto\n  - Temples\n    - Kinkaku-ji\n  - Food\n- Osaka\n')
  await expect.poll(async () => (await titles(api, ws))['Kinkaku-ji']?.parent).toBe('Temples')
  const made = await titles(api, ws)
  expect(made.Temples.parent).toBe('Kyoto')
  expect(made.Food.parent).toBe('Kyoto')
  expect(made.Kyoto.parent).toBeNull()
  expect(made.Osaka.parent).toBeNull()
  expect(made.Temples.order < made.Food.order).toBe(true)
  expect(made.Kyoto.order > made.Visa.order && made.Kyoto.order < made.Osaka.order).toBe(true)
  await expect(page.getByTestId('aiws-undo')).toHaveAttribute('data-count', String(undos + 1))
  await expect(item(page, made.Temples.id)).toContainText('Temples')
  // plain indented lines (no list marks) are read the same way
  await paste(add, 'Nara\n\tDeer park\n')
  await expect.poll(async () => (await titles(api, ws))['Deer park']?.parent).toBe('Nara')
  await page.keyboard.press('Escape')
  await activate(page)
  await page.keyboard.press('Control+z')
  await expect.poll(async () => (await titles(api, ws)).Nara).toBeUndefined()
  await page.keyboard.press('Control+z')
  await expect.poll(async () => Object.keys(await titles(api, ws)).length).toBe(TRIP.length)
  // a line typed with a dash is that title
  await add.fill('- not a list')
  await add.press('Enter')
  await expect.poll(async () => (await titles(api, ws))['- not a list']?.parent).toBeNull()
})

test('TS05 a table made before subtasks: the first subtask and the first assignment give it its fields, each with what was asked, in one Commit', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-upgrade ${Date.now()}`, { old: true })
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  expect((await table(api, ws)).tree).toBeNull()
  await expect(item(page, 'a', 'fold')).toHaveCount(0)
  const undos = await undoCount(page)
  // the table is read slowly: the read that follows the upgrade is overtaken by the next one
  let slow = true
  await page.route('**/kapi/aiworkspace', async (route) => {
    const rpc = route.request().method() === 'POST' ? route.request().postDataJSON() : null
    if (slow && (rpc?.method === 'doc.read' || rpc?.method === 'doc.query')) await new Promise((resolve) => setTimeout(resolve, 300))
    await route.continue()
  })
  await itemMenu(page, 'a', 'subtask')
  const add = page.getByTestId('aiws-todo-subadd-tl')
  await add.fill('Collect the numbers')
  await add.press('Enter')
  // the next one, typed at once, waits for the table's new field (it is not added twice)
  await add.fill('Draw the charts')
  await add.press('Enter')
  await add.press('Escape')
  await expect.poll(async () => (await titles(api, ws))['Draw the charts']?.parent).toBe('Write the report')
  slow = false
  const subtasks = await titles(api, ws)
  expect(subtasks['Collect the numbers'].parent).toBe('Write the report')
  expect(subtasks['Collect the numbers'].order < subtasks['Draw the charts'].order).toBe(true)
  const upgraded = await table(api, ws)
  expect(upgraded.tree).toEqual({ parent_field: 'parent', order_field: 'order' })
  expect(upgraded.fields.find((f) => f.field_id === 'parent')).toMatchObject({ type: 'object_ref', ref_purpose: 'record', ref_table: 'tasks' })
  expect(upgraded.fields.filter((f) => f.field_id === 'parent')).toHaveLength(1)
  await expect(page.getByTestId('aiws-undo')).toHaveAttribute('data-count', String(undos + 2))
  await expect(item(page, 'a', 'fold')).toBeVisible()
  // now a tree: Tab works like in any other
  await item(page, 'b').click()
  await page.keyboard.press('Tab')
  await expect.poll(() => parentOf(api, ws, 'b')).toBe('a')

  // "assign" where the people would be, on the row under the mouse
  expect(upgraded.fields.some((f) => f.field_id === 'assignee')).toBe(false)
  await item(page, 'b').hover()
  await page.getByTestId('aiws-todo-assign-b').click()
  const panel = page.getByTestId('aiws-todo-assignpanel-tl')
  await panel.locator('[data-testid="aiws-people-option"][data-principal="bob"]').click()
  await expect.poll(async () => (await values(api, ws, 'b')).assignee).toEqual(['bob'])
  expect((await table(api, ws)).fields.find((f) => f.field_id === 'assignee')).toMatchObject({ type: 'person', multiple: true })
  await expect(item(page, 'b', 'who').getByTestId('aiws-faces')).toHaveAttribute('data-count', '1')
})

test('TS06 a table made before subtasks, without the right to change it: the entries say why; a pasted list is added on one level', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-upgrade-no ${Date.now()}`, { old: true })
  await openCanvas(page, BOB, ws.workspace_id)
  await activate(page)
  await item(page, 'a').click({ button: 'right' })
  for (const entry of ['subtask', 'move-under', 'assign']) {
    await expect(menu(page, entry), entry).toBeDisabled()
    await expect(menu(page, entry), entry).toHaveAttribute('title', /\S/)
  }
  await expect(menu(page, 'toggle')).toBeEnabled()
  await page.keyboard.press('Escape')
  await item(page, 'b').click()
  await page.keyboard.press('Tab')
  // the details say it where a subtask and a person would be given
  const detail = await openDetail(page, 'a')
  await expect(detail.getByTestId('aiws-todo-sub-add')).toBeDisabled()
  await expect(detail.getByTestId('aiws-todo-sub-add')).toHaveAttribute('placeholder', /\S/)
  await expect(detail.getByTestId('aiws-todo-who')).toBeDisabled()
  await detail.getByTestId('aiws-ctl-panel-close').click()
  // a nested list still becomes to-dos: flat, and the control says so
  await paste(page.getByTestId('aiws-todo-add-tl'), '- One\n  - Two\n')
  await expect(page.getByTestId('aiws-todo-addnote-tl')).toBeVisible()
  await expect.poll(async () => Object.keys(await titles(api, ws)).sort()).toEqual(['Call the bank', 'One', 'Two', 'Write the report'])
  const after = await table(api, ws)
  expect(after.tree).toBeNull()
  expect(after.fields.some((f) => f.field_id === 'parent' || f.field_id === 'assignee')).toBe(false)
})

test('TS07 status looks: the settings add, rename, order and dress a status; the picker and "not applicable" where the item is; the board heads its columns with them', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-status ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  // a status with an icon of its own shows it where the check box is; its label is pressed for the list of statuses
  await expect(item(page, 'book', 'check').locator('svg')).toBeVisible()
  await item(page, 'book', 'status').click()
  const picker = page.getByTestId('aiws-todo-statuspick-tl')
  await expect(picker.getByTestId('aiws-todo-status-doing')).toHaveAttribute('aria-checked', 'true')
  await expect(picker.locator('[role="menuitemradio"]')).toHaveCount(4)
  await page.screenshot({ path: `${SHOTS}/ts07-picker.png` })
  await picker.getByTestId('aiws-todo-status-todo').click()
  await expect.poll(async () => (await values(api, ws, 'book')).status).toBe('todo')
  await page.keyboard.press('Control+z')
  await expect.poll(async () => (await values(api, ws, 'book')).status).toBe('doing')

  // "not applicable": over without being done — it joins the completed ones, its parent stays where it is
  await itemMenu(page, 'visa', 'skip')
  await expect.poll(async () => (await values(api, ws, 'visa')).status).toBe('skipped')
  expect((await values(api, ws, 'visa')).done_at ?? null).toBeNull()
  await expect(page.getByTestId('aiws-todo-count-tl')).toContainText('3')
  const doneHead = await box(page.getByTestId('aiws-todo-donehead-tl'))
  await expect.poll(async () => (await box(item(page, 'visa', 'bg'))).y).toBeGreaterThan(doneHead.y)
  // a press on its icon brings it back to the first status
  await item(page, 'visa', 'check').click()
  await expect.poll(async () => (await values(api, ws, 'visa')).status).toBe('todo')

  // the settings: a new status, a name, the order, an icon, a colour, how the title reads
  await viewMenu(page, 'status-settings')
  const settings = page.getByTestId('aiws-status-settings-tl')
  await expect(settings).toBeVisible()
  await settings.getByTestId('aiws-status-new').fill('Waiting')
  await settings.getByTestId('aiws-status-add').click()
  await expect.poll(async () => (await statusOptions(api, ws)).map((o) => o.label)).toEqual(['To do', 'In progress', 'Waiting', 'Done', 'Not applicable'])
  const waiting = (await statusOptions(api, ws))[2].option_id
  await settings.getByTestId('aiws-status-name-doing').fill('Under way')
  await settings.getByTestId('aiws-status-name-doing').press('Enter')
  await expect.poll(async () => (await statusOptions(api, ws))[1].label).toBe('Under way')
  await settings.getByTestId(`aiws-status-up-${waiting}`).click()
  await expect.poll(async () => (await statusOptions(api, ws)).map((o) => o.option_id)).toEqual(['todo', waiting, 'doing', 'done', 'skipped'])
  await settings.getByTestId('aiws-status-look-doing').click()
  const editor = settings.getByTestId('aiws-status-editor-doing')
  await editor.getByTestId('aiws-status-icon-clock').click()
  await expect.poll(async () => (await statusOptions(api, ws)).find((o) => o.option_id === 'doing')?.icon).toBe('clock')
  await editor.getByTestId('aiws-status-color-red').click()
  await expect.poll(async () => (await statusOptions(api, ws)).find((o) => o.option_id === 'doing')?.color).toBe('red')
  await editor.getByTestId('aiws-status-title-dim').click()
  await expect.poll(async () => {
    const read = await api.rpc(ALICE, 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'tl' }) as { content: { payload: { config?: { status_style?: Json } } } }
    return read.content.payload.config?.status_style
  }).toEqual({ doing: 'dim' })
  await page.screenshot({ path: `${SHOTS}/ts07-settings.png` })
  // a status in use is not deleted; "done" never; an unused one goes
  await settings.getByTestId('aiws-status-delete-doing').click()
  await expect(settings.getByTestId('aiws-status-notice-doing')).toBeVisible()
  await expect(settings.getByTestId('aiws-status-delete-done')).toBeDisabled()
  await settings.getByTestId(`aiws-status-delete-${waiting}`).click()
  await expect.poll(async () => (await statusOptions(api, ws)).map((o) => o.option_id)).toEqual(['todo', 'doing', 'done', 'skipped'])
  await page.getByTestId('aiws-todo-statuspanel-tl').getByTestId('aiws-ctl-panel-close').click()
  // the list follows: the renamed label in the status's colour
  await expect(item(page, 'book', 'status')).toHaveText('Under way')

  // the board: a column per status in the table's order, headed by its icon and its name in its colour; a subtask is a
  // card of its own that names its parent
  await page.getByTestId('aiws-todo-mode-board').click()
  const head = page.getByTestId('aiws-board-colhead-doing')
  await expect(head).toContainText('Under way')
  await expect(head.locator('svg')).toHaveCount(2)
  const named = await head.locator('.aiws-board-colname').evaluate((el) => getComputedStyle(el).color)
  const plain = await page.getByTestId('aiws-board-colhead-todo').locator('.aiws-board-colname').evaluate((el) => getComputedStyle(el).color)
  expect(named).not.toBe(plain)
  await expect(page.getByTestId('aiws-board-colhead-skipped')).toBeVisible()
  await expect(item(page, 'shoes', 'parent')).toHaveText('Pack bags')
  await expect(item(page, 'pack', 'parent')).toHaveCount(0)
  await page.screenshot({ path: `${SHOTS}/ts07-board.png` })
})

test('TS08 status settings without the right to change the table: read, with the reason', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-status-ro ${Date.now()}`)
  await openCanvas(page, BOB, ws.workspace_id)
  await activate(page)
  await viewMenu(page, 'status-settings')
  const settings = page.getByTestId('aiws-status-settings-tl')
  await expect(settings.getByTestId('aiws-status-readonly')).toBeVisible()
  await expect(settings.getByTestId('aiws-status-name-doing')).toBeDisabled()
  await expect(settings.getByTestId('aiws-status-delete-doing')).toBeDisabled()
  await expect(settings.getByTestId('aiws-status-new')).toHaveCount(0)
  // what he may do: give an item a status
  await page.getByTestId('aiws-todo-statuspanel-tl').getByTestId('aiws-ctl-panel-close').click()
  await item(page, 'book', 'status').click()
  await page.getByTestId('aiws-todo-statuspick-tl').getByTestId('aiws-todo-status-skipped').click()
  await expect.poll(async () => (await values(api, ws, 'book')).status).toBe('skipped')
})

test('TS15 status looks are the table\'s, the title\'s style is each control\'s: a green "done" without the line here, struck in the other control; a status of one\'s own is still open, "not applicable" is over', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-looks ${Date.now()}`, { second: true, records: [
    { record_id: 'late', values: { title: 'Compare prices', status: 'todo', order: 'b', due: '2020-01-01' } },
    { record_id: 'gone', values: { title: 'Rent a car', status: 'todo', order: 'd', due: '2020-01-01' } },
    { record_id: 'far', values: { title: 'Send postcards', status: 'todo', order: 'f', due: '2099-01-01' } },
    { record_id: 'fin', values: { title: 'Book the flight', status: 'done', order: 'h', due: '2020-01-01', done_at: '2026-01-01T10:00:00Z' } },
  ] })
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  const other = (id: string, node: string) => page.locator(`[data-proj="t2~${node}~${id}"]`)
  const dueColor = (id: string) => item(page, id, 'due').evaluate((el) => getComputedStyle(el.querySelector('*') ?? el).color)
  const struck = (locator: Locator) => locator.evaluate((el) => [el, ...el.querySelectorAll('*')].some((node) => getComputedStyle(node).textDecorationLine.includes('line-through')))
  const iconColor = (locator: Locator) => locator.locator('svg').first().evaluate((el) => { const mark = el.querySelector('path, circle') ?? el; const style = getComputedStyle(mark); return `${style.stroke} ${style.fill}` })
  const late = await dueColor('late')
  expect(late).not.toBe(await dueColor('far'))
  expect(await dueColor('fin')).not.toBe(late)

  // a status of one's own, with an icon and a colour
  await viewMenu(page, 'status-settings')
  const settings = page.getByTestId('aiws-status-settings-tl')
  await settings.getByTestId('aiws-status-new').fill('Quoted')
  await settings.getByTestId('aiws-status-add').click()
  await expect.poll(async () => (await statusOptions(api, ws)).map((o) => o.label)).toContain('Quoted')
  const quoted = (await statusOptions(api, ws)).find((o) => o.label === 'Quoted')!.option_id
  await settings.getByTestId(`aiws-status-look-${quoted}`).click()
  await settings.getByTestId(`aiws-status-editor-${quoted}`).getByTestId('aiws-status-icon-star').click()
  await settings.getByTestId(`aiws-status-editor-${quoted}`).getByTestId('aiws-status-color-purple').click()
  await expect.poll(async () => (await statusOptions(api, ws)).find((o) => o.option_id === quoted)).toMatchObject({ icon: 'star', color: 'purple' })
  // "done": a green check, the title as it is — in this control
  await settings.getByTestId('aiws-status-look-done').click()
  const done = settings.getByTestId('aiws-status-editor-done')
  await done.getByTestId('aiws-status-color-green').click()
  await done.getByTestId('aiws-status-title-plain').click()
  await expect.poll(async () => (await statusOptions(api, ws)).find((o) => o.option_id === 'done')?.color).toBe('green')
  await expect.poll(() => struck(item(page, 'fin'))).toBe(false)
  await page.getByTestId('aiws-todo-statuspanel-tl').getByTestId('aiws-ctl-panel-close').click()
  // the other control on the same table: the same green check, its own title style (struck)
  await expect.poll(() => iconColor(other('fin', 'check'))).toBe(await iconColor(item(page, 'fin', 'check')))
  expect(await iconColor(item(page, 'fin', 'check'))).not.toBe(await iconColor(item(page, 'far', 'check')))
  expect(await struck(other('fin', 'title'))).toBe(true)
  await page.screenshot({ path: `${SHOTS}/ts15-two-controls.png` })

  // the status of one's own is open: what is late in it stays late; "not applicable" is over: it is late no more
  await itemMenu(page, 'late', `status-${quoted}`)
  await expect.poll(async () => (await values(api, ws, 'late')).status).toBe(quoted)
  await expect(item(page, 'late', 'status')).toHaveText('Quoted')
  await expect(other('late', 'status')).toHaveText('Quoted')
  expect(await dueColor('late')).toBe(late)
  await expect(page.getByTestId('aiws-todo-count-tl')).toContainText('3')
  await itemMenu(page, 'gone', 'skip')
  await expect.poll(async () => (await values(api, ws, 'gone')).status).toBe('skipped')
  await expect.poll(() => dueColor('gone')).not.toBe(late)
  await expect(page.getByTestId('aiws-todo-count-tl')).toContainText('2')
})

test('TS09 assignees: faces at the right of a row (three, then +N), pressed to change; "assign" on the row under the mouse; the details; only mine', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-people ${Date.now()}`, { records: [
    ...TRIP.filter((r) => r.record_id !== 'shoes'),
    { record_id: 'shoes', values: { title: 'Shoes', status: 'todo', order: 'b', parent: under('pack'), assignee: ['alice'] } },
    { record_id: 'crowd', values: { title: 'Group photo', status: 'todo', order: 'g', assignee: ['alice', 'bob', 'carol', 'dave'] } },
  ] })
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  const faces = (id: string) => item(page, id, 'who').getByTestId('aiws-faces')
  await expect(faces('book')).toHaveAttribute('data-count', '2')
  await expect(faces('book').locator('.aiws-face')).toHaveCount(2)
  // four people: three faces and "+1"
  await expect(faces('crowd')).toHaveAttribute('data-count', '4')
  await expect(faces('crowd').locator('.aiws-face')).toHaveCount(3)
  await expect(faces('crowd').locator('.aiws-face-more')).toHaveText('+1')
  await expect(item(page, 'visa', 'who')).toHaveCount(0)
  await page.screenshot({ path: `${SHOTS}/ts09-faces.png` })

  // the row under the mouse offers "assign" where the faces would be
  await item(page, 'visa').hover()
  const assign = page.getByTestId('aiws-todo-assign-visa')
  await expect(assign).toBeVisible()
  const due = await box(item(page, 'visa', 'bg'))
  expect((await box(assign)).x).toBeGreaterThan(due.x + due.width / 2)
  await assign.click()
  const panel = page.getByTestId('aiws-todo-assignpanel-tl')
  await panel.locator('[data-testid="aiws-people-option"][data-principal="alice"]').click()
  await expect.poll(async () => (await values(api, ws, 'visa')).assignee).toEqual(['alice'])
  // several people: the list stays open
  await panel.locator('[data-testid="aiws-people-option"][data-principal="bob"]').click()
  await expect.poll(async () => (await values(api, ws, 'visa')).assignee).toEqual(['alice', 'bob'])
  await panel.getByTestId('aiws-ctl-panel-close').click()
  await expect(faces('visa')).toHaveAttribute('data-count', '2')
  // the faces are pressed to change them
  await faces('book').click()
  await page.getByTestId('aiws-todo-assignpanel-tl').locator('[data-testid="aiws-people-option"][data-principal="bob"]').click()
  await expect.poll(async () => (await values(api, ws, 'book')).assignee).toEqual(['alice'])
  await page.getByTestId('aiws-todo-assignpanel-tl').getByTestId('aiws-ctl-panel-close').click()

  // the details have the same field
  const detail = await openDetail(page, 'pack')
  await detail.getByTestId('aiws-todo-who').click()
  await detail.locator('[data-testid="aiws-people-option"][data-principal="bob"]').click()
  await expect.poll(async () => (await values(api, ws, 'pack')).assignee).toEqual(['bob'])
  await expect(detail.getByTestId('aiws-todo-who').getByTestId('aiws-faces')).toHaveAttribute('data-count', '1')
  await detail.getByTestId('aiws-ctl-panel-close').click()

  // "only mine": what is assigned to the reader, a parent kept for its subtask; the reader's own choice
  await viewMenu(page, 'mine')
  await expect(item(page, 'crowd')).toBeVisible()
  await expect(item(page, 'shoes')).toBeVisible()
  await expect(item(page, 'pack')).toBeVisible()
  await expect(item(page, 'socks')).toHaveCount(0)
  await expect(item(page, 'old')).toHaveCount(0)
  await expect.poll(async () => (await viewState(api, ws))?.mine).toBe(true)
  await expect(page.getByTestId('aiws-todo-count-tl')).toContainText('4')
  await page.screenshot({ path: `${SHOTS}/ts09-mine.png` })
  // the board shows the faces on the cards
  await page.getByTestId('aiws-todo-mode-board').click()
  await expect(faces('crowd')).toHaveAttribute('data-count', '4')
  await expect(item(page, 'pack')).toHaveCount(0)
})

test('TS10 relative due: counted from the table\'s base date, written D-3 in the details; without the date it waits and is not late; with it the day shows and lateness follows', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-reldue ${Date.now()}`, { base: { name: 'Departure' }, records: [
    { record_id: 'tickets', values: { title: 'Buy tickets', status: 'todo', order: 'b', due: 'D-3' } },
    { record_id: 'late', values: { title: 'Renew passport', status: 'todo', order: 'd', due: '2020-01-01' } },
    { record_id: 'far', values: { title: 'Send postcards', status: 'todo', order: 'f', due: '2099-01-01' } },
    { record_id: 'plain', values: { title: 'Choose seats', status: 'todo', order: 'h' } },
  ] })
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  const color = (id: string) => item(page, id, 'due').evaluate((el) => getComputedStyle(el.querySelector('*') ?? el).color)
  // the departure is not known: the day reads as written, and nothing counted from it is late
  await expect(item(page, 'tickets', 'due')).toHaveText('D-3')
  expect(await color('late')).not.toBe(await color('far'))
  expect(await color('tickets')).toBe(await color('far'))
  await page.screenshot({ path: `${SHOTS}/ts10-waiting.png` })

  // the details: the due date is written as a day from the base date
  const detail = await openDetail(page, 'tickets')
  const due = detail.getByTestId('aiws-todo-due')
  await expect(due.getByTestId('aiws-reldate')).toHaveAttribute('data-mode', 'relative')
  await expect(due.getByTestId('aiws-reldate-days')).toHaveValue('-3')
  await due.getByTestId('aiws-reldate-days').fill('-5')
  await due.getByTestId('aiws-reldate-days').press('Enter')
  await expect.poll(async () => (await values(api, ws, 'tickets')).due).toBe('D-5')
  await expect(item(page, 'tickets', 'due')).toHaveText('D-5')
  // the base date is set from there
  await due.getByTestId('aiws-reldate-setbase').click()
  await due.getByTestId('aiws-basedate-input').fill('2026-11-19')
  await due.getByTestId('aiws-basedate-save').click()
  await expect.poll(async () => (await table(api, ws)).base_date).toEqual({ date: '2026-11-19', name: 'Departure' })
  // the day it computes to follows the tag; 2026-11-14 is past: late like any other
  await expect(item(page, 'tickets', 'due')).toContainText('D-5')
  await expect(item(page, 'tickets', 'due')).toContainText('14')
  await expect.poll(() => color('tickets')).toBe(await color('late'))
  expect((await values(api, ws, 'tickets')).due).toBe('D-5')
  await page.screenshot({ path: `${SHOTS}/ts10-details.png` })
  // an item without a date takes a relative one the same way
  await detail.getByTestId('aiws-ctl-panel-close').click()
  const other = (await openDetail(page, 'plain')).getByTestId('aiws-todo-due')
  await other.getByTestId('aiws-reldate-relative').click()
  await other.getByTestId('aiws-reldate-days').fill('2')
  await other.getByTestId('aiws-reldate-days').press('Enter')
  await expect.poll(async () => (await values(api, ws, 'plain')).due).toBe('D2')
  await expect(item(page, 'plain', 'due')).toContainText('D2')
  await expect(item(page, 'plain', 'due')).toContainText('21')
})

test.describe('on a phone', () => {
  // eslint-disable-next-line @typescript-eslint/no-unused-vars -- the browser comes from the project, the rest is the phone
  const { defaultBrowserType, ...pixel } = devices['Pixel 7']
  test.use(pixel)

  test('TS11 (Pixel 7) the tree fits the screen; a tap opens the details as a sheet, with the path and the subtasks; a long press on the icon lists the statuses; the menu indents and moves', async ({ page, api }) => {
    const ws = await todoWorkspace(api, `todo-phone ${Date.now()}`, { base: { date: '2026-11-19', name: 'Departure' }, records: [
      ...TRIP.filter((r) => r.record_id !== 'visa'),
      { record_id: 'visa', values: { title: 'Visa', status: 'todo', order: 'f', due: 'D-3', assignee: ['alice'] } },
    ] })
    await asUser(page, ALICE)
    await page.goto(`${workspacePage(ws.workspace_id, 'free')}&block=tl&page=control`)
    await expect(page.getByTestId('aiws-control-page-tl')).toBeVisible({ timeout: 30_000 })
    await expect(page.getByTestId('aiws-control-page-tl')).toHaveAttribute('data-phone', 'true')
    await expect(item(page, 'shoes')).toBeVisible()
    const viewport = page.viewportSize()!
    const fingers = await Fingers.of(page)
    const centre = async (locator: Locator) => { const b = await box(locator); return { x: b.x + b.width / 2, y: b.y + b.height / 2 } }
    const hold = async (locator: Locator) => { await fingers.down(await centre(locator)); await page.waitForTimeout(650); await fingers.up() }
    const sheet = (testId: string) => page.locator('.aiws-sheet-layer').getByTestId(testId)
    // every row inside the screen, subtasks indented; a relative due date is only the day it computes to
    for (const row of await page.locator('[data-node="bg"]').all()) {
      const b = await box(row)
      expect(b.x).toBeGreaterThanOrEqual(0)
      expect(b.x + b.width).toBeLessThanOrEqual(viewport.width + 1)
    }
    expect((await box(item(page, 'shoes', 'bg'))).x).toBeGreaterThan((await box(item(page, 'pack', 'bg'))).x + 12)
    await expect(item(page, 'visa', 'due')).not.toContainText('D-3')
    await expect(item(page, 'visa', 'due')).toContainText('16')
    await expect(item(page, 'visa', 'who').getByTestId('aiws-faces')).toHaveAttribute('data-count', '1')
    await page.screenshot({ path: `${SHOTS}/ts11-list.png` })

    // a tap: the details, a sheet from the bottom; a subtask shows what it is under
    await item(page, 'shoes').tap()
    const detail = sheet('aiws-todo-detail-tl')
    await expect(detail.getByTestId('aiws-todo-form-shoes')).toBeVisible()
    await expect(detail.getByTestId('aiws-todo-path')).toContainText('Pack bags')
    const sheetBox = await box(detail)
    expect(sheetBox.width).toBeGreaterThanOrEqual(viewport.width - 2)
    expect(sheetBox.y + sheetBox.height).toBeGreaterThanOrEqual(viewport.height - 2)
    // up to the parent: its subtasks, and one more typed there
    await detail.getByTestId('aiws-todo-path').locator('[data-record="pack"]').tap()
    await expect(detail.getByTestId('aiws-todo-form-pack')).toBeVisible()
    await expect(detail.getByTestId('aiws-todo-subs').locator('li')).toHaveCount(2)
    await detail.getByTestId('aiws-todo-sub-add').fill('Charger')
    await detail.getByTestId('aiws-todo-sub-add').press('Enter')
    await expect.poll(async () => (await titles(api, ws)).Charger?.parent).toBe('Pack bags')
    await expect(detail.getByTestId('aiws-todo-subs').locator('li')).toHaveCount(3)
    await page.screenshot({ path: `${SHOTS}/ts11-details.png` })
    await page.getByTestId('aiws-sheet-close').tap()
    await expect(detail).toHaveCount(0)

    // a tap on the icon completes; a long press on it lists every status
    await item(page, 'shoes', 'check').tap()
    await expect.poll(async () => (await values(api, ws, 'shoes')).status).toBe('done')
    await hold(item(page, 'book', 'check'))
    const picker = sheet('aiws-todo-statuspick-tl')
    await expect(picker).toBeVisible()
    await expect(picker.locator('[role="menuitemradio"] .aiws-ctl-menu-icon svg')).toHaveCount(4)
    const option = await box(picker.getByTestId('aiws-todo-status-skipped'))
    expect(option.height).toBeGreaterThanOrEqual(44)
    await picker.getByTestId('aiws-todo-status-skipped').tap()
    await expect.poll(async () => (await values(api, ws, 'book')).status).toBe('skipped')

    // a long press on a row: its menu, with the level changes and "move under…"
    await hold(item(page, 'visa'))
    const itemSheet = sheet('aiws-todo-itemmenu-tl')
    await expect(itemSheet.getByTestId('aiws-ctl-menu-indent')).toBeVisible()
    await itemSheet.getByTestId('aiws-ctl-menu-move-under').tap()
    const picking = sheet('aiws-todo-movepanel-tl')
    await picking.locator('[data-testid="aiws-record-option"][data-record="pack"]').tap()
    await expect.poll(() => parentOf(api, ws, 'visa')).toBe('pack')
    await hold(item(page, 'visa'))
    await sheet('aiws-todo-itemmenu-tl').getByTestId('aiws-ctl-menu-outdent').tap()
    await expect.poll(() => parentOf(api, ws, 'visa')).toBeNull()
    await hold(item(page, 'visa'))
    await sheet('aiws-todo-itemmenu-tl').getByTestId('aiws-ctl-menu-subtask').tap()
    const add = page.getByTestId('aiws-todo-subadd-tl')
    await expect(add).toBeVisible()
    await add.fill('Photos')
    await add.press('Enter')
    await expect.poll(async () => (await titles(api, ws)).Photos?.parent).toBe('Visa')
  })
})
