/* What a table says about itself, and how its Blocks show it (Table 内核与扩展 TODO P0.3, E1–E5): the table's own
 * card and display mode reach a Block that chooses nothing; a display the table names is copied into the Block; a
 * board groups the same rows by a select field; the record form follows the table's form definition, where a position
 * is one input — picked on a map, written as a pair; a card takes its look from the record it shows. */

import { expect, expectAllCommitted, openWorkspacePage, test, type Api } from './fixtures'

const ALICE = 'tok-alice'

type Json = any // eslint-disable-line @typescript-eslint/no-explicit-any

const eq = (field_id: string, value: Json) => ({ op: 'cmp', field_id, operator: 'eq', value })
const CARD = { mode: 'summary', title: 'title', summary: 'address', status: 'category' }
const PLACES_CONFIG = {
  layout: 'cards',
  card: { ...CARD, style: 'compact' },
  form: 'place-edit',
  forms: [{ id: 'place-edit', title: '地点', fields: ['title', 'category', 'address', { editor: 'map-point', title: '位置', fields: { lat: 'lat', lon: 'lon' } }, 'note'] }],
  displays: [
    { id: 'restaurants', title: '餐厅', filter: eq('category', 'food'), sorts: [{ field_id: 'title', direction: 'asc' }], fixed: ['sorts'],
      config: { layout: 'cards', card: { ...CARD, style: 'media' } }, form: 'place-edit', create_defaults: { category: 'food' } },
    { id: 'broken', title: '失效的展示', filter: eq('gone', 'x') },
  ],
}

/** Places that say how they are shown and filled in, and the stops of a plan whose card follows the time of day. */
async function venue(api: Api, title: string) {
  const ws = await api.rpc(ALICE, 'ws.create', { title }) as { workspace_id: string; epoch: string }
  const cell = (id: string, order: string, source: string, name: string, extra: Json = {}) => ({
    op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: 'page', order_key: order,
    payload: { view: { type: 'table' }, source_ref: { entity_id: source }, title: name, ...extra } })
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'h', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'h', name: '地点', payload: { kind: 'surface', layout: { mode: 'flow' }, title: '地点', content_folder_id: 'page-content' } },
    { op: 'entity.create', entity_id: 'places', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'p', name: '地点', payload: { title_field_id: 'title', config: PLACES_CONFIG, fields: [
      { field_id: 'title', name: '名称', type: 'text', required: true },
      { field_id: 'category', name: '分类', type: 'select', nullable: true, options: [{ option_id: 'food', label: '餐饮', color: 'amber' }, { option_id: 'sight', label: '景点', color: 'blue' }, { option_id: 'lodging', label: '住宿', color: 'green' }] },
      { field_id: 'address', name: '地址', type: 'text', nullable: true },
      { field_id: 'lat', name: '纬度', type: 'number', nullable: true },
      { field_id: 'lon', name: '经度', type: 'number', nullable: true },
      { field_id: 'note', name: '备注', type: 'text', nullable: true },
      { field_id: 'url', name: '链接', type: 'text', nullable: true }] } },
    { op: 'table.insert_records', source_id: 'places', records: [
      { record_id: 'ramen', values: { title: '拉面店', category: 'food', address: '京都站前' } },
      { record_id: 'izakaya', values: { title: '居酒屋', category: 'food', lat: 35.0036, lon: 135.7785 } },
      { record_id: 'east', values: { title: '东山', category: 'sight', address: '京都市东山区' } },
      { record_id: 'tbd', values: { title: '待定地点' } }] },
    cell('places-view', 'a', 'places', '地点'),
    { op: 'entity.create', entity_id: 'plan', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'q', name: '行程', payload: { title_field_id: 'title', fields: [
      { field_id: 'title', name: '标题', type: 'text' },
      { field_id: 'period', name: '时段', type: 'select', nullable: true, options: [{ option_id: 'morning', label: '上午', color: 'amber' }, { option_id: 'evening', label: '傍晚', color: 'purple' }] },
      { field_id: 'note', name: '说明', type: 'text', nullable: true }] } },
    { op: 'table.insert_records', source_id: 'plan', records: [
      { record_id: 'am', values: { title: '上午东山', period: 'morning', note: '清水寺' } },
      { record_id: 'pm', values: { title: '傍晚东山', period: 'evening', note: '夜景' } },
      { record_id: 'free', values: { title: '自由活动' } }] },
    cell('plan-view', 'b', 'plan', '行程', { config: { layout: 'cards', card: { mode: 'summary', style: 'cover', title: 'title', period: 'period', summary: 'note',
      appearance: { accent: { field_id: 'period' }, heading: { field_id: 'period', cases: { evening: 'serif' }, default: 'sans' }, radius: 14, size: 99 } } } }),
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return ws
}

const payload = async (api: Api, ws: string, id: string) => (await api.read(ALICE, ws, id)).content.payload as Json
const place = async (api: Api, ws: string, titled: string) => {
  const page = await api.table(ALICE, ws, { source_id: 'places', limit: 200 })
  return page.rows.find((row) => row.values.title === titled)
}

test('TD-1 a table\'s own card reaches a Block that chooses nothing; a display it names is copied into the Block; a board groups the rows by a select field', async ({ page, api }) => {
  const ws = await venue(api, `td-1 ${Date.now()}`)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  const table = page.getByTestId('aiws-table-places-view')
  const frame = page.getByTestId('aiws-cell-frame-places-view')
  // the Block says nothing: the table's layout and card
  await expect(table).toHaveAttribute('data-layout', 'cards')
  await expect(table).toHaveAttribute('data-total', '4')
  await expect(table.locator('.aiws-card-body[data-style="compact"]')).toHaveCount(4)
  expect((await payload(api, ws.workspace_id, 'places-view')).config ?? null).toBeNull()

  // the displays of the table: one that names a field the table does not have cannot be chosen
  await frame.getByTestId('aiws-table-properties').click()
  const displays = page.getByTestId('aiws-table-display')
  await expect(displays.locator('option[value="restaurants"]')).toHaveJSProperty('disabled', false)
  await expect(displays.locator('option[value="broken"]')).toHaveJSProperty('disabled', true)
  await expect(displays.locator('option[value="broken"]')).toHaveAttribute('title', /gone/)
  await displays.selectOption('restaurants')
  await expect(table).toHaveAttribute('data-total', '2')
  await expect(table.locator('.aiws-card-body[data-style="media"]')).toHaveCount(2)
  await expectAllCommitted(page)
  const bound = await payload(api, ws.workspace_id, 'places-view')
  expect(bound.config.display).toBe('restaurants')
  expect(bound.config.create_defaults).toEqual({ category: 'food' })
  expect(bound.filter).toEqual(eq('category', 'food'))
  expect(bound.sorts).toEqual([{ field_id: 'title', direction: 'asc' }])
  // it was copied: the table's definition is as it was
  expect((await payload(api, ws.workspace_id, 'places')).config).toEqual(PLACES_CONFIG)
  await page.keyboard.press('Escape')

  // a record added through the display starts with what the display declares
  await frame.getByTestId('aiws-table-menu-places-view').click()
  await page.getByTestId('aiws-ctl-menu-table-add').click()
  const form = page.getByTestId('aiws-table-record-panel')
  await expect(form.getByLabel('新记录 分类')).toHaveValue('food')
  await form.getByLabel('新记录 名称').fill('荞麦面')
  await form.getByTestId('aiws-table-record-add').click()
  await expect.poll(async () => (await place(api, ws.workspace_id, '荞麦面'))?.values.category).toBe('food')
  await expect(table).toHaveAttribute('data-total', '3')
  await expect(form).toHaveCount(0)

  // the same rows as a board, by the card's status field; a card opens its record
  await frame.getByTestId('aiws-table-board').click()
  await expect(table).toHaveAttribute('data-layout', 'board')
  const lane = (option: string) => table.locator(`[data-testid="aiws-board-lane"][data-option="${option}"]`)
  await expect(table.getByTestId('aiws-board-lane')).toHaveCount(3)
  await expect(lane('food').getByTestId('aiws-board-count')).toHaveText('3')
  await expect(lane('sight').getByTestId('aiws-board-count')).toHaveText('0')
  await lane('food').locator('[data-testid="aiws-board-card"][data-record-id="ramen"]').click()
  await expect(form.getByTestId('aiws-table-record-title')).toContainText('拉面店')
})

test('TD-2 the record form follows the table\'s form definition; a position is one input, picked on a map and written as a pair', async ({ page, api }) => {
  const ws = await venue(api, `td-2 ${Date.now()}`)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  const frame = page.getByTestId('aiws-cell-frame-places-view')
  const table = page.getByTestId('aiws-table-places-view')
  await expect(table).toHaveAttribute('data-total', '4')
  await frame.getByTestId('aiws-table-menu-places-view').click()
  await page.getByTestId('aiws-ctl-menu-table-add').click()
  const form = page.getByTestId('aiws-table-record-panel')
  const point = form.getByTestId('aiws-record-point')
  // what the form asks, in its order: the link is not asked, the two numbers are one input
  await expect(point).toBeVisible()
  await expect(form.getByTestId('aiws-record-field-url')).toHaveCount(0)
  await expect(form.getByTestId('aiws-record-field-lat')).toHaveCount(0)
  const order = await form.locator('[data-testid^="aiws-record-field-"], [data-testid="aiws-record-point"]').evaluateAll((rows) => rows.map((row) => row.getAttribute('data-testid')))
  expect(order).toEqual(['aiws-record-field-title', 'aiws-record-field-category', 'aiws-record-field-address', 'aiws-record-point', 'aiws-record-field-note'])

  // half a position is not a position
  await form.getByLabel('新记录 名称').fill('新店')
  await form.getByTestId('aiws-record-point-lat').fill('35.1')
  await form.getByTestId('aiws-table-record-add').click()
  await expect(point.getByTestId('aiws-table-field-error')).toBeVisible()
  expect(await place(api, ws.workspace_id, '新店')).toBeUndefined()

  // the picker gives the pair back to this input only; leaving it changes nothing
  await form.getByTestId('aiws-record-point-pick').click()
  const picker = page.getByTestId('aiws-point-picker')
  await expect(picker).toBeVisible()
  await picker.getByTestId('aiws-point-picker-lat').fill('34.9')
  await picker.getByTestId('aiws-point-picker-lon').fill('135.7')
  await expect(picker.getByTestId('aiws-point-pin')).toHaveAttribute('data-point', '34.900000,135.700000')
  await picker.getByTestId('aiws-point-picker-cancel').click()
  await expect(picker).toHaveCount(0)
  await expect(form.getByTestId('aiws-record-point-lat')).toHaveValue('35.1')
  await expect(form.getByTestId('aiws-record-point-lon')).toHaveValue('')

  await form.getByTestId('aiws-record-point-pick').click()
  await picker.getByTestId('aiws-point-picker-lat').fill('35.0036')
  await picker.getByTestId('aiws-point-picker-lon').fill('135.7785')
  await expect(picker.getByTestId('aiws-point-pin')).toHaveAttribute('data-point', '35.003600,135.778500')
  // a press on the map moves the pin to that place
  const box = (await picker.getByTestId('aiws-point-picker-map').boundingBox())!
  await page.mouse.click(box.x + box.width / 2 + 60, box.y + box.height / 2 - 40)
  await expect(picker.getByTestId('aiws-point-pin')).not.toHaveAttribute('data-point', '35.003600,135.778500')
  await picker.getByTestId('aiws-point-picker-lat').fill('35.0036')
  await picker.getByTestId('aiws-point-picker-lon').fill('135.7785')
  await picker.getByTestId('aiws-point-picker-use').click()
  await expect(picker).toHaveCount(0)
  await expect(form.getByTestId('aiws-record-point-lat')).toHaveValue('35.0036')
  await expect(form.getByTestId('aiws-record-point-lon')).toHaveValue('135.7785')
  expect(await place(api, ws.workspace_id, '新店')).toBeUndefined()
  await form.getByTestId('aiws-table-record-add').click()
  await expect.poll(async () => (await place(api, ws.workspace_id, '新店'))?.values).toMatchObject({ title: '新店', lat: 35.0036, lon: 135.7785 })
  await expect(form).toHaveCount(0)
  await expectAllCommitted(page)

  // an existing record: the pair is written together, in one Commit, when it is saved
  await table.getByTestId('aiws-table-card').filter({ hasText: '居酒屋' }).click()
  await expect(form.getByTestId('aiws-table-record-title')).toContainText('居酒屋')
  await expect(form.getByTestId('aiws-record-point-lat')).toHaveValue('35.0036')
  const before = await api.headSeq(ALICE, ws.workspace_id)
  await form.getByTestId('aiws-record-point-lon').fill('')
  await form.getByTestId('aiws-record-point-save').click()
  await expect(form.getByTestId('aiws-record-point-error')).toBeVisible()
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(before)
  await form.getByTestId('aiws-record-point-lat').fill('34.5')
  await form.getByTestId('aiws-record-point-lon').fill('135.5')
  await form.getByTestId('aiws-record-point-save').click()
  await expect.poll(async () => (await place(api, ws.workspace_id, '居酒屋'))?.values).toMatchObject({ lat: 34.5, lon: 135.5 })
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(before + 1)
  // cleared together
  await form.getByTestId('aiws-record-point-lat').fill('')
  await form.getByTestId('aiws-record-point-lon').fill('')
  await form.getByTestId('aiws-record-point-save').click()
  await expect.poll(async () => { const values = (await place(api, ws.workspace_id, '居酒屋'))?.values; return [values?.lat ?? null, values?.lon ?? null] }).toEqual([null, null])
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(before + 2)
})

test('TD-3 a card takes its look from the record it shows; a value out of range is clamped, a record without the field keeps the theme', async ({ page, api }) => {
  const ws = await venue(api, `td-3 ${Date.now()}`)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  const table = page.getByTestId('aiws-table-plan-view')
  await expect(table).toHaveAttribute('data-layout', 'cards')
  await expect(table.locator('.aiws-card-body[data-style="cover"]')).toHaveCount(3)
  const look = (text: string) => table.locator('.aiws-table-card-item').filter({ hasText: text }).evaluate((item) => {
    const style = (item as HTMLElement).style
    return { accent: style.getPropertyValue('--cards-accent'), heading: style.getPropertyValue('--card-heading'), radius: style.getPropertyValue('--card-radius'), size: style.getPropertyValue('--card-size') }
  })
  const [morning, evening, free] = [await look('上午东山'), await look('傍晚东山'), await look('自由活动')]
  expect(morning.accent).not.toBe('')
  expect(evening.accent).not.toBe('')
  expect(evening.accent).not.toBe(morning.accent)
  expect(free.accent).toBe('')
  expect(evening.heading).toContain('serif')
  expect(evening.heading).not.toBe(morning.heading)
  expect(free.heading).toBe(morning.heading)
  expect([morning.radius, morning.size]).toEqual(['14px', '28px'])
  // the heading of the evening's card is really set in that family
  const family = (text: string) => table.locator('.aiws-table-card-item').filter({ hasText: text }).locator('strong').first().evaluate((el) => getComputedStyle(el).fontFamily)
  expect(await family('傍晚东山')).not.toBe(await family('上午东山'))
})
