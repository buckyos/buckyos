/* The calendar's relative dates (notepads/aiws-todo-calendar-todo.md §3.1 R3 / R4, §3.3 C1–C3, §7.1, §7.5): events and
 * due dates counted from a table's base date sit where they compute to, tagged with their day (`D-3`); while the base
 * date is not set they wait in one list — the top of the agenda, a line above the other views — where the date is set
 * in place; a move keeps what is relative relative; a to-do is moved to another day by dragging, and one that may not be
 * changed says why where it is pressed. The reader is in Shanghai, the trip's times are written for Tokyo; the week
 * shown is 2026-11-16 … 22 (Monday first) and the departure, once set, is Thursday the 19th. */

import { devices, type Locator, type Page } from '@playwright/test'
import { openCanvas, openWorkspacePage, test, expect, type Api } from './fixtures'

test.use({ timezoneId: 'Asia/Shanghai' })

const ALICE = 'tok-alice'
const BOB = 'tok-bob'
const SHOTS = 'test-results/aiworkspace-calendar'
const DEPARTURE = '2026-11-19'

type Json = Record<string, unknown>
type Ws = { workspace_id: string; epoch: string }

const EVENT_FIELDS = [
  { field_id: 'title', name: 'Title', type: 'text', required: true },
  { field_id: 'all_day', name: 'All day', type: 'boolean', nullable: true },
  { field_id: 'start', name: 'Start', type: 'datetime', nullable: true },
  { field_id: 'end', name: 'End', type: 'datetime', nullable: true },
  { field_id: 'start_date', name: 'Start date', type: 'date', nullable: true },
  { field_id: 'end_date', name: 'End date', type: 'date', nullable: true },
  { field_id: 'status', name: 'Status', type: 'select', nullable: true, options: [{ option_id: 'confirmed', label: 'Confirmed' }, { option_id: 'tentative', label: 'Tentative' }, { option_id: 'cancelled', label: 'Cancelled' }] },
  { field_id: 'ext', name: 'Extension', type: 'json', nullable: true },
]

const todoFields = (table: string) => [
  { field_id: 'title', name: 'Title', type: 'text', required: true },
  { field_id: 'status', name: 'Status', type: 'select', required: true, options: [
    { option_id: 'todo', label: 'To do' }, { option_id: 'doing', label: 'In progress', color: 'amber', icon: 'half' }, { option_id: 'done', label: 'Done' }, { option_id: 'skipped', label: 'Not applicable' },
  ] },
  { field_id: 'due', name: 'Due', type: 'date', nullable: true },
  { field_id: 'order', name: 'Order', type: 'text', nullable: true },
  { field_id: 'done_at', name: 'Completed', type: 'datetime', nullable: true },
  { field_id: 'parent', name: 'Parent', type: 'object_ref', ref_purpose: 'record', ref_table: table, nullable: true },
  { field_id: 'assignee', name: 'Assignee', type: 'person', multiple: true, nullable: true },
  { field_id: 'ext', name: 'Extension', type: 'json', nullable: true },
]

const recordRef = (table: string, record: string) => ({ entity_id: table, version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id: record } })
/** The departure is one cell of the trip's plan: the calendar and the to-do list both count from it. */
const DEPARTURE_REF = { entity_id: 'plan', version: { mode: 'live_head' }, selector: { kind: 'table_cell', record_id: 'trip', field_id: 'departure' } }

/** A trip: a plan (its departure date), a calendar and a to-do list counting from the departure, and a second to-do
 * list with a base date of its own ("Move-in day", not set) — all on one calendar control `cal`. */
async function tripWorkspace(api: Api, title: string, opts: { departure?: string; surface?: 'free' | 'flow'; view?: Json; plans?: boolean } = {}): Promise<Ws> {
  const flow = opts.surface === 'flow'
  const ws = flow ? await api.rpc(ALICE, 'ws.create', { title }) as Ws : await api.freeCanvas(ALICE, title)
  const folder = flow ? 'page-content' : 'free-content'
  const ops: Json[] = flow ? [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: 'Trip' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', payload: { kind: 'surface', layout: { mode: 'flow' }, title: 'Trip', content_folder_id: 'page-content' } },
  ] : []
  const bindings: Json = { events: [{ entity_id: 'events' }], todo: [{ entity_id: 'todos' }, { entity_id: 'errands' }] }
  ops.push(
    { op: 'entity.create', entity_id: 'plan', type_id: 'buckyos.table-source', parent_id: folder, order_key: 'a', name: 'Plan', payload: { title_field_id: 'title', fields: [
      { field_id: 'title', name: 'Title', type: 'text', required: true }, { field_id: 'departure', name: 'Departure', type: 'date', nullable: true },
    ] } },
    { op: 'table.insert_records', source_id: 'plan', records: [{ record_id: 'trip', values: { title: 'Kyoto', ...(opts.departure ? { departure: opts.departure } : {}) } }] },
    { op: 'entity.create', entity_id: 'events', type_id: 'buckyos.table-source', schema_id: 'buckyos.calendar@1', parent_id: folder, order_key: 'b', name: 'Events',
      payload: { title_field_id: 'title', fields: EVENT_FIELDS, base_date: { ref: DEPARTURE_REF, name: 'Departure', tz: 'Asia/Tokyo' } } },
    { op: 'entity.create', entity_id: 'todos', type_id: 'buckyos.table-source', schema_id: 'buckyos.todo@1', parent_id: folder, order_key: 'c', name: 'Packing',
      payload: { title_field_id: 'title', fields: todoFields('todos'), tree: { parent_field: 'parent', order_field: 'order' }, base_date: { ref: DEPARTURE_REF, name: 'Departure' } } },
    { op: 'entity.create', entity_id: 'errands', type_id: 'buckyos.table-source', schema_id: 'buckyos.todo@1', parent_id: folder, order_key: 'd', name: 'Errands',
      payload: { title_field_id: 'title', fields: todoFields('errands'), tree: { parent_field: 'parent', order_field: 'order' }, base_date: { name: 'Move-in day' } } },
  )
  if (opts.plans) {
    bindings.plans = [{ entity_id: 'stops' }]
    bindings.choices = [{ entity_id: 'options' }]
    ops.push(
      { op: 'entity.create', entity_id: 'options', type_id: 'buckyos.table-source', parent_id: folder, order_key: 'f', name: 'Choices',
        payload: { title_field_id: 'title', fields: [EVENT_FIELDS[0]] } },
      { op: 'entity.create', entity_id: 'stops', type_id: 'buckyos.table-source', parent_id: folder, order_key: 'g', name: 'Stops',
        payload: { title_field_id: 'title', base_date: { ref: DEPARTURE_REF, name: 'Departure', tz: 'Asia/Tokyo' }, fields: [
          EVENT_FIELDS[0],
          { field_id: 'when', name: 'When', type: 'date', nullable: true },
          { field_id: 'time', name: 'Local time', type: 'text', nullable: true },
          { field_id: 'period', name: 'Period', type: 'text', nullable: true },
          { field_id: 'duration_min', name: 'Length', type: 'number', nullable: true },
          { field_id: 'choice', name: 'Choice', type: 'object_ref', ref_purpose: 'record', ref_table: 'options', nullable: true },
        ] } },
      { op: 'table.add_field', source_id: 'options', field: { field_id: 'selected', name: 'Selected', type: 'object_ref', ref_purpose: 'record', ref_table: 'stops', nullable: true } },
      { op: 'table.insert_records', source_id: 'options', records: [{ record_id: 'lunch', values: { title: 'Lunch', selected: 'a' } }] },
      { op: 'table.insert_records', source_id: 'stops', records: [
        { record_id: 'a', values: { title: 'Noodles', when: 'D1', time: '13:00', duration_min: 90, choice: 'lunch' } },
        { record_id: 'b', values: { title: 'Sushi', when: 'D1', time: '12:30', choice: 'lunch' } },
        { record_id: 'p', values: { title: 'Park', when: 'D0', period: 'Morning' } },
        { record_id: 'u', values: { title: 'Museum' } },
      ] },
    )
  }
  const config = opts.plans ? { plan_fields: { date: 'when' } } : {}
  ops.push(
    flow
      ? { op: 'entity.create', entity_id: 'cal', type_id: 'buckyos.container', parent_id: 'page', order_key: 'e', payload: { kind: 'calendar', layout: { mode: 'data' }, title: 'Trip', bindings, config } }
      : { op: 'entity.create', entity_id: 'cal', type_id: 'buckyos.container', parent_id: 'free', order_key: 'e', placement: { x: 20, y: 20, w: 1200, h: 720 }, payload: { kind: 'calendar', layout: { mode: 'data' }, title: 'Trip', bindings, config } },
    { op: 'table.insert_records', source_id: 'events', records: [
      { record_id: 'flight', values: { title: 'Flight', start: 'D0T09:15', end: 'D0T11:15' } },
      { record_id: 'onsen', values: { title: 'Onsen', all_day: true, start_date: 'D1', end_date: 'D3' } },
    ] },
    { op: 'table.insert_records', source_id: 'todos', records: [
      { record_id: 'tickets', values: { title: 'Buy tickets', status: 'todo', due: 'D-3', order: 'a', assignee: ['alice', 'bob'] } },
      { record_id: 'print', values: { title: 'Print them', status: 'done', due: 'D-3', order: 'a', parent: recordRef('todos', 'tickets') } },
      { record_id: 'passport', values: { title: 'Renew passport', status: 'doing', due: '2026-11-18', order: 'b' } },
    ] },
    { op: 'table.insert_records', source_id: 'errands', records: [{ record_id: 'keys', values: { title: 'Collect the keys', status: 'todo', due: 'D2', order: 'a' } }] },
  )
  const made = await api.commit(ALICE, ws, ops)
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await api.rpc(ALICE, 'ws.set_user_state', { workspace_id: ws.workspace_id, entries: { 'block:cal/view': opts.view ?? { view: 'week', date: '2026-11-16', week_start: 0 } } })
  return ws
}

async function values(api: Api, ws: Ws, table: string, record: string): Promise<Json> {
  const read = await api.rpc(ALICE, 'doc.read', { workspace_id: ws.workspace_id, entity_id: table, selector: { kind: 'table_record', record_id: record } }) as { content: { values: Json } }
  return read.content.values
}

async function activate(page: Page) {
  const head = await page.getByTestId('aiws-cal-head-cal').boundingBox()
  if (!head) throw new Error('the calendar is not on screen')
  await page.mouse.click(head.x + head.width / 2, head.y + 14)
  await expect(page.getByTestId('aiws-data-body-cal')).toHaveAttribute('data-active', 'true')
}

/** A node of a timed event's block (its key is the record). */
const node = (page: Page, item: string, part = 'title') => page.locator(`[data-proj="cal~${part}~${item}"]`)
/** A node of a bar or an agenda row (their keys go on after the item). */
const bar = (page: Page, item: string, part = 'title') => page.locator(`[data-proj^="cal~${part}~${item}#"], [data-proj^="cal~${part}~${item}@2"]`)
const todo = (page: Page, record: string, part = 'title', table = 'todos') => bar(page, `todo:${record}@${table}`, part)
/** A row of the list of what waits for a base date. */
const waiting = (page: Page, item: string, part = 'title') => page.locator(`[data-proj="cal~${part}~${item}@wait"]`)

/** The width of a day's column in the week view. */
async function dayWidth(page: Page): Promise<{ x: number; y: number; w: number }> {
  const grid = await page.getByTestId('aiws-cal-grid-cal').boundingBox()
  if (!grid) throw new Error('no time grid')
  return { x: grid.x + 54, y: grid.y, w: (grid.width - 54) / 7 }
}

/** Open an item's details: two presses on it (its nodes lie over one another, so by coordinates). */
async function open(page: Page, item: Locator, at = { x: 30, y: 8 }) {
  const box = await item.boundingBox()
  if (!box) throw new Error('the item is not on screen')
  await page.mouse.dblclick(box.x + at.x, box.y + at.y)
}

async function drag(page: Page, from: { x: number; y: number }, by: { x: number; y: number }) {
  await page.mouse.move(from.x, from.y)
  await page.mouse.down()
  await page.mouse.move(from.x + 5, from.y + 3, { steps: 3 })
  await page.mouse.move(from.x + by.x, from.y + by.y, { steps: 8 })
  await page.mouse.up()
}

test('TR07 calendar projects the selected plan without making calendar records', async ({ page, api }) => {
  const ws = await tripWorkspace(api, `plan calendar ${Date.now()}`, { plans: true, view: { view: 'agenda', date: '2026-11-16', week_start: 0 } })
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  await expect(waiting(page, 'plan:a@stops', 'time')).toHaveText('D1 13:00')
  await expect(waiting(page, 'plan:b@stops')).toHaveCount(0)
  await expect(waiting(page, 'plan:p@stops')).toContainText('Morning')
  await expect(waiting(page, 'plan:u@stops')).toContainText('Museum')
  const departure = page.locator('[data-testid="aiws-cal-wait-group"][data-base="Departure"]')
  await departure.getByTestId('aiws-cal-wait-set').click()
  await departure.getByTestId('aiws-basedate-input').fill(DEPARTURE)
  await departure.getByTestId('aiws-basedate-save').click()
  await expect(waiting(page, 'plan:a@stops')).toHaveCount(0)
  await expect(waiting(page, 'plan:u@stops')).toBeVisible()
  await expect(bar(page, 'plan:a@stops')).toContainText('Noodles')
  await page.getByTestId('aiws-cal-view-week').click()
  await expect(node(page, 'plan:a@stops', 'time')).toContainText('12:00')
  await expect(node(page, 'plan:b@stops')).toHaveCount(0)
  await expect(bar(page, 'plan:p@stops')).toContainText('Morning')
  await expect(node(page, 'plan:a@stops', 'resize')).toHaveCount(0)
  await node(page, 'plan:a@stops').click()
  await expect(page.getByTestId('aiws-table-record-panel')).toHaveAttribute('data-record-id', 'a')
  const events = await api.rpc(ALICE, 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'events' }) as { content: { record_count: number } }
  expect(events.content.record_count).toBe(2)
  expect((await values(api, ws, 'stops', 'a')).when).toBe('D1')
})

test('CR01 with the base date set, relative events and due dates sit on their days, tagged D-3 / D0; a time is the trip zone\'s; a to-do by its status, people and parent', async ({ page, api }) => {
  const ws = await tripWorkspace(api, `cal-rel ${Date.now()}`, { departure: DEPARTURE })
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  const days = await dayWidth(page)
  const column = async (box: { x: number } | null) => Math.floor((box!.x - days.x + 4) / days.w)

  // D0 09:15 in Tokyo is Thursday 08:15 for a reader in Shanghai
  await expect(node(page, 'flight', 'rel')).toHaveText('D0')
  await expect(node(page, 'flight')).toContainText('Flight')
  await expect(node(page, 'flight', 'time')).toContainText('08:15')
  expect(await column(await node(page, 'flight', 'bg').boundingBox())).toBe(3)
  // all day D1 – D3: Friday to Sunday, three days
  await expect(bar(page, 'onsen', 'bg')).toHaveCount(1)
  const onsen = (await bar(page, 'onsen', 'bg').boundingBox())!
  expect(await column(onsen)).toBe(4)
  expect(Math.round(onsen.width / days.w)).toBe(3)
  await expect(bar(page, 'onsen', 'rel')).toHaveText('D1')
  // nothing waits for the departure any more: the line above the days is about the other list's date only
  await expect(page.getByTestId('aiws-cal-waitline-cal').getByTestId('aiws-cal-waitline-open')).toContainText('Move-in day')
  await expect(page.getByTestId('aiws-cal-waitline-cal').getByTestId('aiws-cal-waitline-open')).toContainText('1')

  // due three days before departure: Monday, with its status icon, the tag and the two people it is given to
  await expect(todo(page, 'tickets')).toContainText('Buy tickets')
  await expect(todo(page, 'tickets', 'rel')).toHaveText('D-3')
  await expect(todo(page, 'tickets', 'icon')).toBeVisible()
  await expect(todo(page, 'tickets', 'who').getByTestId('aiws-faces')).toHaveAttribute('data-count', '2')
  expect(await column(await todo(page, 'tickets', 'bg').boundingBox())).toBe(0)
  // a subtask after its parent's title, struck because it is done
  await expect(todo(page, 'print')).toContainText('Buy tickets › Print them')
  await expect(todo(page, 'print').locator('.aiws-label-text')).toHaveCSS('text-decoration-line', 'line-through')
  await expect(todo(page, 'tickets').locator('.aiws-label-text')).toHaveCSS('text-decoration-line', 'none')
  // a concrete due date has no tag
  await expect(todo(page, 'passport')).toContainText('Renew passport')
  await expect(todo(page, 'passport', 'rel')).toHaveCount(0)
  expect(await column(await todo(page, 'passport', 'bg').boundingBox())).toBe(2)
  await page.getByTestId('aiws-canvas-view').screenshot({ path: `${SHOTS}/cr01-week.png` })

  // the details: as written, then what it computes to
  const panel = page.getByTestId('aiws-cal-popover-cal')
  await open(page, node(page, 'flight', 'bg'), { x: 30, y: 40 })
  await expect(panel.getByTestId('aiws-cal-detail-when')).toContainText('D0 09:15 – D0 11:15 · ')
  await expect(panel.getByTestId('aiws-cal-detail-when')).toContainText('08:15')
  await panel.getByTestId('aiws-ctl-panel-close').click()
  await open(page, todo(page, 'tickets', 'bg'), { x: 60, y: 8 })
  await expect(panel.getByTestId('aiws-cal-detail')).toHaveAttribute('data-status', 'todo')
  await expect(panel.getByTestId('aiws-cal-detail-when')).toContainText('D-3 · ')
  await expect(panel.getByTestId('aiws-cal-detail-assignee').getByTestId('aiws-faces')).toHaveAttribute('data-count', '2')
  await page.getByTestId('aiws-canvas-view').screenshot({ path: `${SHOTS}/cr01-todo-detail.png` })
  await panel.getByTestId('aiws-ctl-panel-close').click()

  // the month and the agenda carry the same tags
  await page.getByTestId('aiws-cal-view-month').click()
  await expect(bar(page, 'flight')).toContainText('08:15')
  await expect(bar(page, 'flight', 'rel')).toHaveText('D0')
  await expect(todo(page, 'tickets', 'rel')).toHaveText('D-3')
  await page.getByTestId('aiws-canvas-view').screenshot({ path: `${SHOTS}/cr01-month.png` })
  await page.getByTestId('aiws-cal-view-agenda').click()
  await expect(bar(page, 'flight', 'rel')).toHaveText('D0')
  await expect(todo(page, 'print')).toContainText('Buy tickets › Print them')
  await expect(page.getByTestId('aiws-cal-wait-cal').getByTestId('aiws-cal-wait-group')).toHaveCount(1)
  await page.getByTestId('aiws-canvas-view').screenshot({ path: `${SHOTS}/cr01-agenda.png` })
})

test('CR02 while the base date is not set: nothing is placed, a line above the days opens the list (by base date, by day and clock), the agenda has it on top; setting the date in place puts everything on its day', async ({ page, api }) => {
  const ws = await tripWorkspace(api, `cal-wait ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  await expect(todo(page, 'passport')).toContainText('Renew passport')
  await expect(node(page, 'flight')).toHaveCount(0)
  await expect(todo(page, 'tickets')).toHaveCount(0)

  // two base dates are waited for: the line counts everything, the list names each
  const line = page.getByTestId('aiws-cal-waitline-cal')
  await expect(line.getByTestId('aiws-cal-waitline-open')).toContainText('5')
  await expect(line.getByTestId('aiws-cal-waitline-set')).toHaveCount(0)
  await line.getByTestId('aiws-cal-waitline-open').click()
  const panel = page.getByTestId('aiws-cal-popover-cal')
  const groups = panel.getByTestId('aiws-cal-wait-group')
  await expect(groups).toHaveCount(2)
  await expect(groups.nth(0)).toHaveAttribute('data-base', 'Departure')
  await expect(groups.nth(1)).toHaveAttribute('data-base', 'Move-in day')
  // by day, all-day first, then by the clock as written
  await expect(groups.nth(0).locator('[data-node="time"]')).toHaveText(['D-3', 'D-3', 'D0 09:15', 'D1 – D3'])
  await expect(groups.nth(0).locator('[data-node="title"]')).toHaveText(['Print them', 'Buy tickets', 'Flight', 'Onsen'])
  await expect(groups.nth(1).locator('[data-node="title"]')).toHaveText(['Collect the keys'])
  await page.getByTestId('aiws-canvas-view').screenshot({ path: `${SHOTS}/cr02-waiting.png` })

  // a row opens the item: what it means, and the date can be set from there
  await waiting(page, 'flight').click()
  await expect(panel.getByTestId('aiws-cal-detail-when')).toHaveText('D0 09:15 – D0 11:15')
  await expect(panel.getByTestId('aiws-cal-detail-waits')).toContainText('Departure')
  await panel.getByTestId('aiws-cal-detail-setbase').click()
  await expect(panel.getByTestId('aiws-basedate-form')).toBeVisible()
  await panel.getByTestId('aiws-ctl-panel-close').click()

  // the agenda: the list on top of the days; the departure is set right there, where it is kept (the plan's cell)
  await page.getByTestId('aiws-cal-view-agenda').click()
  const top = page.getByTestId('aiws-cal-agenda-cal').getByTestId('aiws-cal-wait-cal')
  await expect(top.getByTestId('aiws-cal-wait-group')).toHaveCount(2)
  await expect(waiting(page, 'todo:print@todos')).toContainText('Buy tickets › Print them')
  const listBox = (await top.boundingBox())!
  const firstDay = (await page.locator('.aiws-cal-agenda-day').first().boundingBox())!
  expect(listBox.y + listBox.height).toBeLessThanOrEqual(firstDay.y + 1)
  await page.getByTestId('aiws-canvas-view').screenshot({ path: `${SHOTS}/cr02-agenda.png` })
  await top.getByTestId('aiws-cal-wait-group').nth(0).getByTestId('aiws-cal-wait-set').click()
  await top.getByTestId('aiws-basedate-input').fill(DEPARTURE)
  await top.getByTestId('aiws-basedate-save').click()
  await expect.poll(async () => (await values(api, ws, 'plan', 'trip')).departure).toBe(DEPARTURE)
  await expect(top.getByTestId('aiws-cal-wait-group')).toHaveCount(1)
  await expect(waiting(page, 'flight')).toHaveCount(0)
  await expect(bar(page, 'flight')).toContainText('Flight')
  await expect(bar(page, 'flight', 'rel')).toHaveText('D0')
  await expect(todo(page, 'tickets', 'rel')).toHaveText('D-3')
  // no record was rewritten
  expect((await values(api, ws, 'events', 'flight')).start).toBe('D0T09:15')
  expect((await values(api, ws, 'todos', 'tickets')).due).toBe('D-3')

  // the week: one base date is left, named on the line, with "set" beside it
  await page.getByTestId('aiws-cal-view-week').click()
  await expect(node(page, 'flight', 'time')).toContainText('08:15')
  await expect(line.getByTestId('aiws-cal-waitline-open')).toContainText('Move-in day')
  await line.getByTestId('aiws-cal-waitline-set').click()
  await panel.getByTestId('aiws-basedate-input').fill('2026-11-17')
  await panel.getByTestId('aiws-basedate-save').click()
  await expect(line).toHaveCount(0)
  await expect(panel).toHaveCount(0)
  await expect(todo(page, 'keys', 'title', 'errands')).toContainText('Collect the keys')
  await expect(todo(page, 'keys', 'rel', 'errands')).toHaveText('D2')
  const read = await api.rpc(ALICE, 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'errands' }) as { content: { payload: { base_date: Json } } }
  expect(read.content.payload.base_date).toEqual({ date: '2026-11-17', name: 'Move-in day' })
  await page.getByTestId('aiws-canvas-view').screenshot({ path: `${SHOTS}/cr02-set.png` })
})

test('CR03 a move keeps what is relative relative: a due date dragged a day later (D-3 → D-2), a concrete one stays concrete; an event dragged, resized and edited in the form; "specific date" fixes it', async ({ page, api }) => {
  const ws = await tripWorkspace(api, `cal-drag ${Date.now()}`, { departure: DEPARTURE })
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  const days = await dayWidth(page)
  const centre = async (item: ReturnType<typeof node>) => { const b = (await item.boundingBox())!; return { x: b.x + Math.min(40, b.width / 2), y: b.y + b.height / 2 } }

  // a to-do: its due date, one day later
  await drag(page, await centre(todo(page, 'tickets', 'bg')), { x: days.w, y: 0 })
  await expect.poll(async () => (await values(api, ws, 'todos', 'tickets')).due).toBe('D-2')
  await expect(todo(page, 'tickets', 'rel')).toHaveText('D-2')
  await drag(page, await centre(todo(page, 'passport', 'bg')), { x: days.w, y: 0 })
  await expect.poll(async () => (await values(api, ws, 'todos', 'passport')).due).toBe('2026-11-19')
  await page.keyboard.press('Control+z')
  await expect.poll(async () => (await values(api, ws, 'todos', 'passport')).due).toBe('2026-11-18')

  // an event: a day and an hour later, then its end by the bottom edge
  const flight = (await node(page, 'flight', 'bg').boundingBox())!
  await drag(page, { x: flight.x + 10, y: flight.y + 10 }, { x: days.w, y: 48 })
  await expect.poll(async () => (await values(api, ws, 'events', 'flight')).start).toBe('D1T10:15')
  expect((await values(api, ws, 'events', 'flight')).end).toBe('D1T12:15')
  await expect(node(page, 'flight', 'rel')).toHaveText('D1')
  const moved = (await node(page, 'flight', 'bg').boundingBox())!
  await drag(page, { x: moved.x + 20, y: moved.y + moved.height - 2 }, { x: 0, y: 24 })
  await expect.poll(async () => (await values(api, ws, 'events', 'flight')).end).toBe('D1T12:45')
  expect((await values(api, ws, 'events', 'flight')).start).toBe('D1T10:15')
  // all day: one day earlier, both ends
  await drag(page, await centre(bar(page, 'onsen', 'bg')), { x: -days.w, y: 0 })
  await expect.poll(async () => (await values(api, ws, 'events', 'onsen')).start_date).toBe('D0')
  expect((await values(api, ws, 'events', 'onsen')).end_date).toBe('D2')

  // the form: the day counted from the departure, with what it means; the end follows the start
  const panel = page.getByTestId('aiws-cal-popover-cal')
  await open(page, node(page, 'flight', 'bg'), { x: 30, y: 40 })
  await panel.getByTestId('aiws-cal-detail-edit').click()
  await expect(panel.getByTestId('aiws-cal-form-relative')).toHaveAttribute('aria-checked', 'true')
  await expect(panel.getByTestId('aiws-cal-form-rel-start-days')).toHaveValue('1')
  await panel.getByTestId('aiws-cal-form-rel-start-plus').click()
  await expect(panel.getByTestId('aiws-cal-form-rel-end-days')).toHaveValue('2')
  await expect(panel.getByTestId('aiws-cal-form-meaning')).toContainText('09:15')
  await page.getByTestId('aiws-canvas-view').screenshot({ path: `${SHOTS}/cr03-form.png` })
  await panel.getByTestId('aiws-cal-form-save').click()
  await expect.poll(async () => (await values(api, ws, 'events', 'flight')).start).toBe('D2T10:15')
  expect((await values(api, ws, 'events', 'flight')).end).toBe('D2T12:45')

  // "specific date": the same time, fixed (Saturday 10:15 in Tokyo, 09:15 here)
  await open(page, node(page, 'flight', 'bg'), { x: 30, y: 40 })
  await panel.getByTestId('aiws-cal-detail-edit').click()
  await panel.getByTestId('aiws-cal-form-concrete').click()
  await expect(panel.getByTestId('aiws-cal-form-start-date')).toHaveValue('2026-11-21')
  await expect(panel.getByTestId('aiws-cal-form-start-time')).toHaveValue('09:15')
  await panel.getByTestId('aiws-cal-form-save').click()
  await expect.poll(async () => (await values(api, ws, 'events', 'flight')).start).toBe('2026-11-21T01:15:00.000Z')
  expect((await values(api, ws, 'events', 'flight')).end).toBe('2026-11-21T03:45:00.000Z')
  await expect(node(page, 'flight', 'rel')).toHaveCount(0)

  // a new event, made relative: Tuesday 14:00 here is D-2 15:00 in the trip's zone (the all-day row above the grid
  // has lost a lane since the to-do moved: the grid is measured again)
  const grid = await dayWidth(page)
  await page.mouse.click(grid.x + grid.w * 1.5, grid.y + (14 - 8) * 48 + 8 + 10)
  await page.getByTestId('aiws-cal-quick-title').fill('Pick up yen')
  await page.getByTestId('aiws-cal-quick-more').click()
  await panel.getByTestId('aiws-cal-form-relative').click()
  await expect(panel.getByTestId('aiws-cal-form-rel-start-days')).toHaveValue('-2')
  await expect(panel.getByTestId('aiws-cal-form-rel-start-time')).toHaveValue('15:00')
  await panel.getByTestId('aiws-cal-form-save').click()
  const rows = async () => (await api.table(ALICE, ws.workspace_id, { source_id: 'events', limit: 100 }) as { rows: { record_id: string; values: Json }[] }).rows
  await expect.poll(async () => (await rows()).find((r) => r.values.title === 'Pick up yen')?.values.start).toBe('D-2T15:00')
  expect((await rows()).find((r) => r.values.title === 'Pick up yen')!.values.end).toBe('D-2T16:00')
})

test('CR06 undo asked for while the answer to a move is on its way takes back that move, not the one before it', async ({ page, api }) => {
  const ws = await tripWorkspace(api, `cal-undo ${Date.now()}`, { departure: DEPARTURE })
  await openCanvas(page, ALICE, ws.workspace_id)
  await activate(page)
  const days = await dayWidth(page)
  const centre = async (item: ReturnType<typeof node>) => { const b = (await item.boundingBox())!; return { x: b.x + Math.min(40, b.width / 2), y: b.y + b.height / 2 } }
  await drag(page, await centre(todo(page, 'tickets', 'bg')), { x: days.w, y: 0 })
  await expect.poll(async () => (await values(api, ws, 'todos', 'tickets')).due).toBe('D-2')
  await expect(todo(page, 'tickets', 'rel')).toHaveText('D-2')
  const head = await api.headSeq(ALICE, ws.workspace_id)
  // the next move is held back on its way to the service; the undo is pressed meanwhile
  let sent = () => {}
  const onItsWay = new Promise<void>((resolve) => { sent = resolve })
  await page.route('**/kapi/**', async (route) => {
    if ((route.request().postData() ?? '').includes('"doc.commit"')) { sent(); await new Promise((resolve) => setTimeout(resolve, 800)) }
    await route.continue()
  })
  await drag(page, await centre(todo(page, 'passport', 'bg')), { x: days.w, y: 0 })
  await onItsWay
  await page.keyboard.press('Control+z')
  await expect.poll(() => api.headSeq(ALICE, ws.workspace_id)).toBe(head + 2)
  await page.unroute('**/kapi/**')
  expect((await values(api, ws, 'todos', 'passport')).due).toBe('2026-11-18')
  expect((await values(api, ws, 'todos', 'tickets')).due).toBe('D-2')
})

test('CR04 a member who may not change the to-do list cannot drag a due date and reads why where they pressed', async ({ page, api }) => {
  const ws = await tripWorkspace(api, `cal-readonly ${Date.now()}`, { departure: DEPARTURE })
  const acl = await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [
    { subject: 'bob', resource: '/', allow: ['read', 'update', 'append', 'comment'] }, { subject: 'bob', resource: 'todos', deny: ['update'] },
  ] })
  expect(acl.ok, JSON.stringify(acl)).toBe(true)
  await api.rpc(BOB, 'ws.set_user_state', { workspace_id: ws.workspace_id, entries: { 'block:cal/view': { view: 'week', date: '2026-11-16', week_start: 0 } } })
  await openCanvas(page, BOB, ws.workspace_id)
  await activate(page)
  const days = await dayWidth(page)
  const item = (await todo(page, 'tickets', 'bg').boundingBox())!
  const why = page.getByTestId('aiws-cal-why-cal')
  await expect(why).toHaveCount(0)
  await drag(page, { x: item.x + 40, y: item.y + item.height / 2 }, { x: days.w, y: 0 })
  await expect(why).toBeVisible()
  await expect(why).toHaveText('你只能查看这些数据')
  // under what was pressed
  const note = (await why.boundingBox())!
  expect(note.y).toBeGreaterThanOrEqual(item.y + item.height - 1)
  expect(note.y).toBeLessThan(item.y + item.height + 12)
  await page.getByTestId('aiws-canvas-view').screenshot({ path: `${SHOTS}/cr04-why.png` })
  expect((await values(api, ws, 'todos', 'tickets')).due).toBe('D-3')
  expect(await todo(page, 'tickets', 'bg').boundingBox()).toEqual(item)
  // the events are theirs to move
  const flight = (await node(page, 'flight', 'bg').boundingBox())!
  await drag(page, { x: flight.x + 10, y: flight.y + 10 }, { x: 0, y: 48 })
  await expect.poll(async () => (await values(api, ws, 'events', 'flight')).start).toBe('D0T10:15')
  await expect(why).toHaveCount(0)
})

test.describe('on a phone', () => {
  // eslint-disable-next-line @typescript-eslint/no-unused-vars -- the browser comes from the project, the rest is the phone
  const { defaultBrowserType, ...pixel } = devices['Pixel 7']
  test.use({ ...pixel, timezoneId: 'Asia/Shanghai' })

  test('CR05 (Pixel 7) the agenda: what waits on top, a row in the sheet, the date set in place; then the days with their tags, a subtask without its parent\'s title', async ({ page, api }) => {
    const ws = await tripWorkspace(api, `cal-phone ${Date.now()}`, { surface: 'flow', view: { date: '2026-11-16', week_start: 0 } })
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
    await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-phone', 'true')
    const cal = page.getByTestId('aiws-cal-cal')
    await cal.scrollIntoViewIfNeeded()
    await expect(cal).toHaveAttribute('data-view', 'agenda')
    const top = cal.getByTestId('aiws-cal-wait-cal')
    await expect(top.getByTestId('aiws-cal-wait-group')).toHaveCount(2)
    // narrow: the parent's title is left out
    await expect(waiting(page, 'todo:print@todos')).toHaveText('Print them')
    const viewport = page.viewportSize()!
    const list = (await top.boundingBox())!
    expect(list.x).toBeGreaterThanOrEqual(0)
    expect(list.x + list.width).toBeLessThanOrEqual(viewport.width + 1)
    await page.screenshot({ path: `${SHOTS}/cr05-waiting.png` })

    // a row: the item in the bottom sheet
    await waiting(page, 'flight').tap()
    const sheet = page.getByTestId('aiws-cal-popover-cal')
    await expect(sheet.getByTestId('aiws-cal-detail-when')).toHaveText('D0 09:15 – D0 11:15')
    await expect(sheet.getByTestId('aiws-cal-detail-waits')).toContainText('Departure')
    await page.screenshot({ path: `${SHOTS}/cr05-sheet.png` })
    await page.getByTestId('aiws-sheet-close').tap()
    await expect(sheet).toHaveCount(0)

    // the departure, set in the list
    await top.getByTestId('aiws-cal-wait-group').nth(0).getByTestId('aiws-cal-wait-set').tap()
    await top.getByTestId('aiws-basedate-input').fill(DEPARTURE)
    await top.getByTestId('aiws-basedate-save').tap()
    await expect.poll(async () => (await values(api, ws, 'plan', 'trip')).departure).toBe(DEPARTURE)
    await expect(top.getByTestId('aiws-cal-wait-group')).toHaveCount(1)
    await expect(bar(page, 'flight')).toContainText('Flight')
    await expect(bar(page, 'flight', 'rel')).toHaveText('D0')
    await expect(bar(page, 'flight', 'time')).toContainText('08:15')
    await expect(todo(page, 'print')).toHaveText('Print them')
    await expect(todo(page, 'tickets', 'who').getByTestId('aiws-faces')).toHaveAttribute('data-count', '2')
    // every row stays inside the screen
    for (const row of await cal.locator('[data-node="bg"]').all()) {
      const box = (await row.boundingBox())!
      expect(box.x + box.width).toBeLessThanOrEqual(viewport.width + 1)
    }
    await page.screenshot({ path: `${SHOTS}/cr05-agenda.png` })
  })
})
