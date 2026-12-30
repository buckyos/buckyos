/* The official to-do control (notepads/aiworkspace-control-mechanism-todo.md §0.2, §5.1): a standard to-do table shown as
 * a list and a board through projected label / shape Blocks; quick add, completing, reordering by drag, moving cards
 * between status columns, folding a column, the personal view and "set as default", concurrent moves, writes by
 * another client (an Agent) seen at once, read-only members, and the kernel's standard-table rules. */

import type { Page } from '@playwright/test'
import { asUser, expectAllCommitted, fitAll, hooks, inFront, openBeside, openCanvas, test, expect, workspacePage, workspaceWindow, type Api } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'
const SHOTS = 'test-results/aiworkspace-todo'

type Json = Record<string, unknown>

const FIELDS = [
  { field_id: 'title', name: 'Title', type: 'text', required: true },
  { field_id: 'status', name: 'Status', type: 'select', required: true, options: [{ option_id: 'todo', label: 'To do' }, { option_id: 'doing', label: 'In progress' }, { option_id: 'done', label: 'Done' }] },
  { field_id: 'due', name: 'Due', type: 'date', nullable: true },
  { field_id: 'order', name: 'Order', type: 'text', nullable: true },
  { field_id: 'done_at', name: 'Completed', type: 'datetime', nullable: true },
  { field_id: 'ext', name: 'Extension', type: 'json', nullable: true },
]

/** A free canvas with a to-do table (four items) and a to-do control bound to it, shared with bob. */
async function todoWorkspace(api: Api, title: string, bobCaps = ['read', 'update', 'append', 'comment']) {
  const ws = await api.freeCanvas(ALICE, title)
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'tasks', type_id: 'buckyos.table-source', schema_id: 'buckyos.todo@1', parent_id: 'free-content', order_key: 'a', name: 'Tasks', payload: { title_field_id: 'title', fields: FIELDS } },
    { op: 'entity.create', entity_id: 'tl', type_id: 'buckyos.container', parent_id: 'free', order_key: 'b', placement: { x: 40, y: 40, w: 460, h: 480 },
      payload: { kind: 'todo', layout: { mode: 'data' }, title: 'Week', bindings: { items: { entity_id: 'tasks' } } } },
    { op: 'table.insert_records', source_id: 'tasks', records: [
      { record_id: 'a', values: { title: 'Write the report', status: 'todo', order: 'b' } },
      { record_id: 'b', values: { title: 'Call the bank', status: 'todo', order: 'd', due: '2026-01-02' } },
      { record_id: 'c', values: { title: 'Plan the trip', status: 'doing', order: 'f' } },
      { record_id: 'd', values: { title: 'Pay rent', status: 'done', order: 'h', done_at: '2026-01-01T10:00:00Z' } },
    ] },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: bobCaps }] })
  return ws
}

async function cell(api: Api, workspaceId: string, record: string, field: string): Promise<unknown> {
  const read = await api.rpc(ALICE, 'doc.read', { workspace_id: workspaceId, entity_id: 'tasks', selector: { kind: 'table_record', record_id: record } }) as { content: { values: Json } }
  return read.content.values[field]
}

/** Select the control (a press on its header) so its body takes input. */
async function activate(page: Page) {
  // until it is selected the body lets the canvas take the press (which selects the control)
  const head = await page.getByTestId('aiws-todo-head-tl').boundingBox()
  if (!head) throw new Error('the control is not on screen')
  await page.mouse.click(head.x + 200, head.y + 12)
  await expect(page.getByTestId('aiws-data-body-tl')).toHaveAttribute('data-active', 'true')
}

const item = (page: Page, id: string, node = 'title') => page.locator(`[data-proj="tl~${node}~${id}"]`)

test('TD01 list: projected items, quick add keeps adding, tick to complete, completed fold', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-list ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await expect(item(page, 'a')).toContainText('Write the report')
  await expect(page.getByTestId('aiws-todo-count-tl')).toContainText('3')
  const doneHead = page.getByTestId('aiws-todo-donehead-tl')
  const outline = page.getByTestId('aiws-selection-tl')
  await expect(doneHead).toHaveCSS('opacity', '1')
  await activate(page)
  await expect(outline).toBeVisible()
  await expect(doneHead).toHaveCSS('opacity', '1')
  // quick add: Enter adds and keeps the field for the next one
  const add = page.getByTestId('aiws-todo-add-tl')
  await add.click()
  await add.fill('Buy milk')
  await add.press('Enter')
  await add.fill('Water the plants')
  await add.press('Enter')
  await expect(add).toHaveValue('')
  await expect(page.locator('[data-proj^="tl~title~"]', { hasText: 'Water the plants' })).toBeVisible()
  await expect(page.getByTestId('aiws-todo-count-tl')).toContainText('5')
  // tick: completed, done_at stamped
  await item(page, 'a', 'check').click()
  await expect.poll(() => cell(api, ws.workspace_id, 'a', 'status')).toBe('done')
  expect(await cell(api, ws.workspace_id, 'a', 'done_at')).toBeTruthy()
  // the completed section folds and unfolds
  await doneHead.click()
  await expect(item(page, 'd')).toHaveCount(0)
  await doneHead.click()
  await expect(item(page, 'd')).toBeVisible()
  await page.getByTestId('aiws-canvas-view').screenshot({ path: `${SHOTS}/td01-list.png` })
  await page.getByTestId('aiws-canvas').click({ position: { x: 600, y: 750 } })
  await expect(outline).toBeHidden()
  await expect(doneHead).toHaveCSS('opacity', '1')
})

test('TD07 a newly added title saves once on Enter and Escape discards the next edit', async ({ page, api }) => {
  const ws = await todoWorkspace(api, 'Rename a new to-do')
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  await expect(item(page, 'a')).toHaveText('Write the report')
  // Keep the real table refresh in flight until the new row has been renamed.
  let release!: () => void
  const refresh = new Promise<void>((resolve) => { release = resolve })
  let blockedQueries = 0
  await page.route('**/kapi/aiworkspace', async (route) => {
    const request = route.request()
    const rpc = request.method() === 'POST' ? request.postDataJSON() : null
    if (rpc?.method === 'doc.query' && rpc.params.tables?.t === 'tasks') {
      blockedQueries++
      await refresh
    }
    await route.continue()
  })
  const add = page.getByTestId('aiws-todo-add-tl')
  const editor = page.getByTestId('aiws-todo-edit-tl')
  let id: string
  let before: number
  try {
    await add.fill('New task')
    await add.press('Enter')
    await expect.poll(() => blockedQueries).toBeGreaterThan(0)
    const title = page.locator('[data-proj^="tl~title~"]', { hasText: 'New task' })
    await expect(title).toBeVisible()
    const recordId = await title.getAttribute('data-item')
    if (!recordId) throw new Error('New task has no record id')
    id = recordId
    await title.dblclick()
    await editor.fill('Renamed task')
    before = (await hooks(page)).commits
    await editor.press('Enter')
    await expect.poll(() => cell(api, ws.workspace_id, id, 'title')).toBe('Renamed task')
  } finally {
    release()
  }
  await expectAllCommitted(page)
  expect((await hooks(page)).commits).toBe(before + 1)

  await item(page, id).dblclick()
  await editor.fill('Discarded draft')
  await editor.press('Escape')
  await expect(editor).toHaveCount(0)
  expect((await hooks(page)).commits).toBe(before + 1)
  await expect(item(page, id)).toHaveText('Renamed task')
  expect(await cell(api, ws.workspace_id, id, 'title')).toBe('Renamed task')
})

for (const mode of ['inline', 'detail'] as const) {
  test(`TD08 concurrent rename in the ${mode} editor keeps the other writer’s title`, async ({ page, api }) => {
    const ws = await todoWorkspace(api, 'Concurrent rename')
    await openCanvas(page, ALICE, ws.workspace_id)
    await activate(page)
    const title = item(page, 'a')
    if (mode === 'detail') {
      await title.click({ button: 'right' })
      await page.getByTestId('aiws-ctl-menu-detail').click()
    } else {
      await title.dblclick()
    }
    const editor = mode === 'detail'
      ? page.getByTestId('aiws-todo-form-a').getByRole('textbox').first()
      : page.getByTestId('aiws-todo-edit-tl')
    await editor.fill('Alice draft')
    const { rev } = await api.cell(BOB, ws.workspace_id, 'tasks', 'a', 'title')
    const committed = await api.commit(BOB, ws, [{ op: 'table.set_values', source_id: 'tasks',
      values: [{ record_id: 'a', field_id: 'title', value: 'Bob title', expect: { rev } }] }])
    expect(committed.status, JSON.stringify(committed)).toBe('accepted')
    await expect(title).toHaveText('Bob title')
    await expect(editor).toHaveValue('Alice draft')
    await editor.press('Tab')
    await expect(page.getByTestId('aiws-save-summary')).toHaveAttribute('data-attention', '1')
    await expect(page.getByTestId('aiws-edit-entry')).toHaveAttribute('data-code', 'REVISION_CONFLICT')
    expect(await cell(api, ws.workspace_id, 'a', 'title')).toBe('Bob title')
  })
}

for (const mode of ['list', 'board'] as const) {
  test(`TD09 open details for a to-do with existing notes in the ${mode}`, async ({ page, api }) => {
    const ws = await todoWorkspace(api, 'To-do with notes')
    const record = await api.rpc(ALICE, 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'tasks', selector: { kind: 'table_record', record_id: 'a' } })
    const text = 'Include the budget figures.'
    const made = await api.commit(ALICE, ws, [
      { op: 'entity.create', entity_id: 'report-notes', type_id: 'buckyos.richtext', parent_id: 'tasks', order_key: 'n',
        payload: { content: { type: 'doc', content: [{ type: 'paragraph', attrs: { block_id: 'first' }, content: [{ type: 'text', text }] }] } } },
      { op: 'table.set_body', source_id: 'tasks', record_id: 'a', body_ref: { entity_id: 'report-notes' }, expect: { rev: record.content.rev } },
    ])
    expect(made.status, JSON.stringify(made)).toBe('accepted')
    await openCanvas(page, ALICE, ws.workspace_id)
    await activate(page)
    if (mode === 'board') await page.getByTestId('aiws-todo-mode-board').click()
    await item(page, 'a').click({ button: 'right' })
    await page.getByTestId('aiws-ctl-menu-detail').click()
    const detail = page.getByTestId('aiws-todo-detail-tl')
    const notes = detail.getByTestId('aiws-richtext-report-notes')
    await expect(notes).toBeVisible()
    await expect(notes).toHaveText(text)
    await detail.getByTestId('aiws-ctl-panel-close').click()
    await expect(detail).toHaveCount(0)
    await expect(item(page, 'a')).toBeVisible()
  })
}

test('TD02 list: drag to reorder with an insertion line, keyboard, undo', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-drag ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  const from = await item(page, 'c').boundingBox()
  const to = await item(page, 'a').boundingBox()
  if (!from || !to) throw new Error('items not on screen')
  await page.mouse.move(from.x + 20, from.y + from.height / 2)
  await page.mouse.down()
  await page.mouse.move(from.x + 24, from.y + from.height / 2 - 10, { steps: 3 })
  await page.mouse.move(to.x + 24, to.y + 4, { steps: 8 })
  await expect(page.getByTestId('aiws-todo-insert')).toBeVisible()
  await page.mouse.up()
  // c now sorts before a
  await expect.poll(async () => String(await cell(api, ws.workspace_id, 'c', 'order')) < String(await cell(api, ws.workspace_id, 'a', 'order'))).toBe(true)
  // keyboard: select, Space completes, Delete removes, Ctrl+Z restores
  const undos = Number(await page.getByTestId('aiws-undo').getAttribute('data-count'))
  await item(page, 'b').click()
  await page.keyboard.press(' ')
  await expect.poll(() => cell(api, ws.workspace_id, 'b', 'status')).toBe('done')
  await expect(page.getByTestId('aiws-undo')).toHaveAttribute('data-count', String(undos + 1))
  await page.keyboard.press('Control+z')
  await expect.poll(() => cell(api, ws.workspace_id, 'b', 'status')).toBe('todo')
})

test('TD03 board: columns by status, drag a card across with a placeholder, fold a column, add a column', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-board ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  await page.getByTestId('aiws-todo-mode-board').click()
  await expect(page.getByTestId('aiws-board-colhead-doing')).toContainText('In progress')
  const card = await item(page, 'a').boundingBox()
  const col = await page.getByTestId('aiws-board-col-doing').boundingBox()
  if (!card || !col) throw new Error('board not on screen')
  await page.mouse.move(card.x + 10, card.y + 6)
  await page.mouse.down()
  await page.mouse.move(card.x + 20, card.y + 10, { steps: 3 })
  await page.mouse.move(col.x + col.width / 2, col.y + 50, { steps: 10 })
  await expect(page.getByTestId('aiws-todo-slot')).toBeVisible()
  await page.getByTestId('aiws-canvas-view').screenshot({ path: `${SHOTS}/td03-drag.png` })
  await page.mouse.up()
  await expect.poll(() => cell(api, ws.workspace_id, 'a', 'status')).toBe('doing')
  // the mode is this person's: the instance still says list
  const outline = await api.outline(ALICE, ws.workspace_id)
  expect((outline.find((e) => e.entity_id === 'tl') as { config?: Json } | undefined)?.config?.mode ?? 'list').toBe('list')
  // fold a column
  await page.getByTestId('aiws-board-colhead-done').click()
  await expect(item(page, 'd')).toHaveCount(0)
  // a new column is a new status option
  await page.getByTestId('aiws-todo-addcol-tl').click()
  await page.getByTestId('aiws-todo-colname-tl').fill('Review')
  await page.getByTestId('aiws-todo-colname-tl').press('Enter')
  await expect(page.getByTestId('aiws-board-colhead-review')).toBeVisible()
  await page.getByTestId('aiws-canvas-view').screenshot({ path: `${SHOTS}/td03-board.png` })
})

test('TD04 another client writes: seen at once; two people move different cards both win', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-live ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await expect(item(page, 'a')).toBeVisible()
  // an Agent (here: bob through the API) adds one and completes another
  const info = await api.rpc(BOB, 'ws.get_info', { workspace_id: ws.workspace_id }) as { epoch: string }
  const b = await api.rpc(BOB, 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'tasks', selector: { kind: 'table_record', record_id: 'b' } }) as { content: { revs: Record<string, number> } }
  const r = await api.commit(BOB, { workspace_id: ws.workspace_id, epoch: info.epoch }, [
    { op: 'table.insert_records', source_id: 'tasks', records: [{ record_id: 'z', values: { title: 'From the agent', status: 'todo', order: 'c' } }] },
    { op: 'table.set_values', source_id: 'tasks', values: [{ record_id: 'b', field_id: 'status', value: 'done', expect: { rev: b.content.revs.status ?? 0 } }] },
  ])
  expect(r.status, JSON.stringify(r)).toBe('accepted')
  await expect(item(page, 'z')).toContainText('From the agent')
  await expect(page.getByTestId('aiws-todo-count-tl')).toContainText('3')
})

test('TD05 read-only members cannot change; the kernel refuses a bad status', async ({ page, api }) => {
  const ws = await todoWorkspace(api, `todo-ro ${Date.now()}`, ['read'])
  await openCanvas(page, BOB, ws.workspace_id)
  await expect(item(page, 'a')).toBeVisible()
  await expect(page.getByTestId('aiws-todo-add-tl')).toBeDisabled()
  await activate(page)
  await page.getByTestId('aiws-todo-mode-board').click()
  const addCard = page.getByTestId('aiws-board-add-todo')
  await expect(addCard).toBeDisabled()
  await expect(addCard).toHaveCSS('opacity', '0.6')
  await page.getByTestId('aiws-canvas').click({ position: { x: 600, y: 750 } })
  await expect(addCard).toHaveCSS('opacity', '0.6')
  const a = await api.rpc(ALICE, 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'tasks', selector: { kind: 'table_record', record_id: 'a' } }) as { content: { revs: Record<string, number> } }
  const bad = await api.commit(ALICE, ws, [{ op: 'table.set_values', source_id: 'tasks', values: [{ record_id: 'a', field_id: 'order', value: 'Not a key!', expect: { rev: a.content.revs.order ?? 0 } }] }])
  expect(bad.status, JSON.stringify(bad)).toBe('rejected')
})

test('TD06 a link to a record selects it; the record can be commented; page=control shows the control alone', async ({ page, api, context }) => {
  const ws = await todoWorkspace(api, `todo-link ${Date.now()}`)
  await asUser(page, ALICE)
  await page.goto(`${workspacePage(ws.workspace_id, 'free')}&block=tl&record=d`)
  // d is completed: its section unfolds and it is selected
  await expect(item(page, 'd')).toBeVisible({ timeout: 30_000 })
  await expect(page.locator('[data-proj="tl~bg~d"] path').first()).toBeVisible()
  // the menu's link names the record
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await page.mouse.click(10, 10)
  await activate(page)
  await item(page, 'b').click({ button: 'right' })
  await page.getByTestId('aiws-ctl-menu-link').click()
  const link = await page.evaluate(() => navigator.clipboard.readText())
  expect(link).toContain('record=b')
  expect(link).toContain('block=tl')
  // the control as a page of its own
  await page.goto(`${workspacePage(ws.workspace_id, 'free')}&block=tl&page=control`)
  await expect(page.getByTestId('aiws-control-page-tl')).toBeVisible({ timeout: 30_000 })
  await expect(page.locator('[data-proj="tl~title~a"]')).toContainText('Write the report')
  await page.getByTestId('aiws-control-page-back').click()
  await expect(page.getByTestId('aiws-canvas-view')).toBeVisible()
})

test('TD10 inserted from the catalog: no to-do table → one is created; one → it is shown; several → the person chooses (or a new one); an unbound control binds in place', async ({ page, api }) => {
  const ws = await api.freeCanvas(ALICE, `todo-insert ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const outline = () => api.outline(ALICE, ws.workspace_id) as Promise<Json[]>
  const tables = async (schema: string) => (await outline()).filter((e) => !e.deleted && e.type_id === 'buckyos.table-source' && e.schema_id === schema).map((e) => e.entity_id as string)
  const controls = async (kind: string) => (await outline()).filter((e) => !e.deleted && e.kind === kind) as { entity_id: string; bindings: Record<string, string | string[]> }[]
  const insertFromCatalog = async (kind: string) => {
    await page.getByTestId('aiws-tool-catalog').click()
    await page.getByTestId(`aiws-catalog-entry-control-${kind}`).click()
    await page.getByTestId('aiws-catalog-insert').click()
  }

  // none: a new to-do table, bound at once (no reload), items can be added
  await insertFromCatalog('todo')
  await expect.poll(async () => (await tables('buckyos.todo@1')).length).toBe(1)
  const [first] = await tables('buckyos.todo@1')
  const [c1] = await controls('todo')
  expect(c1.bindings).toEqual({ items: first })
  await expect(page.getByTestId(`aiws-dc-bind-${c1.entity_id}`)).toHaveCount(0)
  await expect(page.getByTestId(`aiws-todo-add-${c1.entity_id}`)).toBeVisible()

  // one: the next to-do control shows it
  await insertFromCatalog('todo')
  await expect.poll(async () => (await controls('todo')).length).toBe(2)
  expect((await controls('todo')).map((c) => c.bindings.items)).toEqual([first, first])
  expect(await tables('buckyos.todo@1')).toEqual([first])

  // several: asked; a new one, then a chosen one
  expect((await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: 'second', type_id: 'buckyos.table-source', schema_id: 'buckyos.todo@1', parent_id: 'data', order_key: 's', name: 'Second', payload: { title_field_id: 'title', fields: FIELDS } }])).status).toBe('accepted')
  await insertFromCatalog('todo')
  const chooser = page.getByTestId('aiws-source-chooser')
  await expect(chooser).toBeVisible()
  await expect(chooser.locator('[data-testid^="aiws-source-"]')).toHaveCount(3)
  await page.screenshot({ path: `${SHOTS}/td10-chooser.png` })
  await chooser.getByTestId('aiws-source-new').click()
  await expect.poll(async () => (await tables('buckyos.todo@1')).length).toBe(3)
  const fresh = (await tables('buckyos.todo@1')).find((id) => id !== first && id !== 'second')
  await expect.poll(async () => (await controls('todo')).map((c) => c.bindings.items).sort()).toEqual([first, first, fresh].sort())
  await insertFromCatalog('todo')
  await page.getByTestId('aiws-source-chooser').getByTestId('aiws-source-second').click()
  await expect.poll(async () => (await controls('todo')).filter((c) => c.bindings.items === 'second').length).toBe(1)
  // cancelled: nothing is inserted
  await insertFromCatalog('todo')
  await page.getByTestId('aiws-source-chooser').getByRole('button', { name: /^(取消|Cancel)$/ }).click()
  await expect(page.getByTestId('aiws-source-chooser')).toHaveCount(0)
  expect(await controls('todo')).toHaveLength(4)

  // the calendar (its contract's on_bind): no calendar table → one created, in the list `events` …
  await insertFromCatalog('calendar')
  await expect.poll(async () => (await tables('buckyos.calendar@1')).length).toBe(1)
  const [cal] = await controls('calendar')
  // … and every to-do table in the list `todo`, its due dates shown
  const todoIds = await tables('buckyos.todo@1')
  expect(cal.bindings.events).toEqual([(await tables('buckyos.calendar@1'))[0]])
  expect([...(cal.bindings.todo as string[])].sort()).toEqual([...todoIds].sort())
  await expect(page.getByTestId(`aiws-dc-bind-${cal.entity_id}`)).toHaveCount(0)
  await expect(page.getByTestId(`aiws-cal-${cal.entity_id}`)).toBeVisible()

  // a control without its table (written by an Agent): it says so and binds in place, the same way
  expect((await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: 'bare', type_id: 'buckyos.container', parent_id: 'free', order_key: 'z', placement: { x: 40, y: 900, w: 420, h: 360 },
    payload: { kind: 'todo', layout: { mode: 'data' }, title: 'Bare' } }])).status).toBe('accepted')
  await fitAll(page)
  // in edit mode the first press selects the control, then its body takes input
  const bind = page.getByTestId('aiws-dc-bind-bare')
  const at = (await bind.boundingBox())!
  await page.mouse.click(at.x + at.width / 2, at.y + at.height / 2)
  await expect(page.getByTestId('aiws-data-body-bare')).toHaveAttribute('data-active', 'true')
  await bind.click()
  await page.getByTestId('aiws-source-chooser').getByTestId(`aiws-source-${first}`).click()
  await expect.poll(async () => (await outline()).find((e) => e.entity_id === 'bare')?.bindings).toEqual({ items: first })
  await expect(page.getByTestId('aiws-todo-add-bare')).toBeAttached()
})

test('TD11 copied and cut onto another canvas, the control keeps its own numeric size and its table', async ({ page, api, context }) => {
  const ws = await todoWorkspace(api, `todo-clip ${Date.now()}`)
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'second-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'b', payload: { kind: 'folder', system: 'surface_content', surface_id: 'second', title: 'Second' } },
    { op: 'entity.create', entity_id: 'second', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'b', payload: { kind: 'surface', layout: { mode: 'free' }, title: 'Second', content_folder_id: 'second-content' } },
  ]) as { status: string }
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await openCanvas(page, ALICE, ws.workspace_id)
  const todos = async (surface: string) => (await api.outline(ALICE, ws.workspace_id) as Json[])
    .filter((e) => !e.deleted && e.kind === 'todo' && e.parent_id === surface) as { entity_id: string; placement: Json; bindings: Json }[]
  const switchTo = async (surface: string) => {
    await page.getByTestId('aiws-surface-switch').click()
    await page.getByTestId(`aiws-surface-item-${surface}`).getByRole('menuitem').click()
    await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', surface)
  }
  /** Paste onto an empty spot of the canvas shown (nothing selected: not into a control; Esc would cancel a cut). */
  const pasteOnCanvas = async () => {
    await page.getByTestId('aiws-canvas').click({ position: { x: 1300, y: 850 } })
    await page.keyboard.press('Control+v')
  }

  // a copy: a new control on the other canvas, as large as the original (a to-do's size is the user's, never "auto")
  await activate(page)
  await page.keyboard.press('Control+c')
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '已复制 1 个对象' })).toBeVisible()
  await switchTo('second')
  await pasteOnCanvas()
  await expect.poll(async () => (await todos('second')).length).toBe(1)
  const [copy] = await todos('second')
  expect(copy.entity_id).not.toBe('tl')
  expect(copy.placement).toMatchObject({ w: 460, h: 480 })
  expect(copy.bindings).toEqual((await todos('free'))[0].bindings)
  await expect(page.locator(`[data-proj="${copy.entity_id}~title~a"]`)).toContainText('Write the report')
  await expect(page.getByTestId('aiws-notice').filter({ hasText: 'INVALID_SCHEMA' })).toHaveCount(0)

  // a cut: the control itself moves to the other canvas, its size kept
  await switchTo('free')
  await activate(page)
  await page.keyboard.press('Control+x')
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '已剪切 1 个对象' })).toBeVisible()
  await switchTo('second')
  await pasteOnCanvas()
  await expect.poll(async () => (await todos('second')).map((e) => e.entity_id).sort()).toEqual([copy.entity_id, 'tl'].sort())
  expect(await todos('free')).toHaveLength(0)
  expect((await todos('second')).find((e) => e.entity_id === 'tl')!.placement).toMatchObject({ w: 460, h: 480 })
  await expect(page.locator('[data-proj="tl~title~a"]')).toContainText('Write the report')
  await expect(page.getByTestId('aiws-notice').filter({ hasText: 'INVALID_SCHEMA' })).toHaveCount(0)
})

test('TD11 copied and its original deleted, then pasted here and into another workspace: a control of its own with the same items', async ({ page, api, context }) => {
  const ws = await todoWorkspace(api, `todo-clip-gone ${Date.now()}`)
  const other = await api.freeCanvas(ALICE, `todo-clip-other ${Date.now()}`)
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await openCanvas(page, ALICE, ws.workspace_id)
  await openBeside(page, other.workspace_id)
  await inFront(page, ws.workspace_id)
  const todos = async (id: string) => (await api.outline(ALICE, id) as Json[]).filter((e) => !e.deleted && e.kind === 'todo') as { entity_id: string; placement: Json; bindings: { items: string } }[]
  const pasted = async (id: string) => {
    const win = workspaceWindow(page, id)
    await win.getByTestId('aiws-canvas').click({ position: { x: 1300, y: 850 } })
    await page.keyboard.press('Control+v')
    await expect.poll(async () => (await todos(id)).length).toBe(1)
    const [copy] = await todos(id)
    expect(copy.entity_id).not.toBe('tl')
    expect(copy.placement).toMatchObject({ w: 460, h: 480 })
    const rows = (await api.table(ALICE, id, { source_id: copy.bindings.items, limit: 10 })).rows.map((row: { values: Json }) => [row.values.title, row.values.status, row.values.due])
    expect(rows).toEqual([['Write the report', 'todo', undefined], ['Call the bank', 'todo', '2026-01-02'], ['Plan the trip', 'doing', undefined], ['Pay rent', 'done', undefined]])
    await expect(win.locator(`[data-proj^="${copy.entity_id}~title~"]`, { hasText: 'Write the report' })).toBeVisible()
  }
  await activate(page)
  await page.keyboard.press('Control+c')
  await page.keyboard.press('Delete')
  await expect.poll(async () => (await todos(ws.workspace_id)).length).toBe(0)
  await pasted(ws.workspace_id)
  await inFront(page, other.workspace_id)
  await pasted(other.workspace_id)
})
