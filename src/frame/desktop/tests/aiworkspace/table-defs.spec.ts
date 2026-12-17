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
  await page.route('https://tile.openstreetmap.org/**', route => route.abort())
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
  await expect(form.getByTestId('aiws-record-point-lon')).toBeFocused()
  expect(await place(api, ws.workspace_id, '新店')).toBeUndefined()

  // the picker gives the pair back to this input only; leaving it changes nothing
  await form.getByTestId('aiws-record-point-pick').click()
  const picker = page.getByTestId('aiws-point-picker')
  await expect(picker).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(picker).toHaveCount(0)
  await expect(form.getByTestId('aiws-record-point-lat')).toHaveValue('35.1')
  await form.getByTestId('aiws-record-point-pick').click()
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

test('TD-5 a plain table accepts coordinate pairs in either field and the picker with location and tiles unavailable', async ({ page, context, api }) => {
  const ws = await venue(api, `td-5 ${Date.now()}`)
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await page.route('https://tile.openstreetmap.org/**', route => route.abort())
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await page.getByTestId('aiws-table-menu-places-view').click()
  await page.getByTestId('aiws-ctl-menu-table-add').click()
  const form = page.getByTestId('aiws-table-record-panel')
  const lat = form.getByTestId('aiws-record-point-lat')
  const lon = form.getByTestId('aiws-record-point-lon')
  const preview = form.getByTestId('aiws-record-point-preview')
  const paste = async (input: typeof lat, text: string) => {
    await input.selectText()
    await page.evaluate(value => navigator.clipboard.writeText(value), text)
    await input.press('Control+v')
  }
  const coordinates = '19.516899, -99.172532'
  await form.getByLabel('新记录 名称').fill('晚餐集合')
  await paste(lat, coordinates)
  await expect(lat).toHaveValue('19.516899')
  await expect(lon).toHaveValue('-99.172532')
  await expect(preview.locator('.aiws-point-pin')).toHaveAttribute('data-point', '19.516899,-99.172532')
  await expect(preview.locator('img').first()).toHaveCSS('visibility', 'hidden')
  await paste(lon, '91, 40')
  await expect(form.getByRole('alert')).toHaveText('请按纬度、经度粘贴')
  await expect(lat).toHaveValue('19.516899')
  await expect(lon).toHaveValue('-99.172532')
  await paste(lon, '-98')
  await expect(lon).toHaveValue('-98')
  await expect(lat).toHaveValue('19.516899')
  await expect(form.getByRole('alert')).toHaveCount(0)
  await paste(lon, ' 0， 0 ')
  await expect(preview).toHaveAttribute('data-point', '0.000000,0.000000')
  await form.getByTestId('aiws-record-point-pick').click()
  const picker = page.getByTestId('aiws-point-picker')
  const pin = picker.getByTestId('aiws-point-pin')
  await picker.getByTestId('aiws-point-picker-here').click()
  await expect(picker.getByRole('alert')).toContainText('请允许此网站使用位置')
  await expect(pin).toHaveAttribute('data-point', '0.000000,0.000000')
  await paste(picker.getByTestId('aiws-point-picker-lat'), coordinates)
  await expect(pin).toHaveAttribute('data-point', '19.516899,-99.172532')
  await expect(picker.getByTestId('aiws-point-picker-map')).toHaveAttribute('data-center', '19.51690,-99.17253')
  await paste(picker.getByTestId('aiws-point-picker-lon'), '19,20,21')
  await expect(picker.getByRole('alert')).toHaveText('请按纬度、经度粘贴')
  await expect(pin).toHaveAttribute('data-point', '19.516899,-99.172532')
  await picker.getByTestId('aiws-point-picker-cancel').click()
  await expect(lat).toHaveValue('0')
  await expect(lon).toHaveValue('0')
  await form.getByTestId('aiws-record-point-pick').click()
  await picker.getByTestId('aiws-point-picker-lat').clear()
  await expect(picker.getByTestId('aiws-point-picker-use')).toBeDisabled()
  await paste(picker.getByTestId('aiws-point-picker-lon'), coordinates)
  await picker.getByTestId('aiws-point-picker-use').click()
  await form.getByTestId('aiws-table-record-add').click()
  await expect.poll(async () => (await place(api, ws.workspace_id, '晚餐集合'))?.values).toMatchObject({ lat: 19.516899, lon: -99.172532 })
  await page.getByTestId('aiws-table-card').filter({ hasText: '晚餐集合' }).click()
  await expect(lat).toHaveValue('19.516899')
  await expect(lon).toHaveValue('-99.172532')
  await paste(lon, '0,0')
  expect((await place(api, ws.workspace_id, '晚餐集合'))?.values.lat).toBe(19.516899)
  await form.getByTestId('aiws-record-point-save').click()
  await expect.poll(async () => (await place(api, ws.workspace_id, '晚餐集合'))?.values).toMatchObject({ lat: 0, lon: 0 })

  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: '/', allow: ['read'] }] })
  await openWorkspacePage(page, 'tok-bob', ws.workspace_id, 'page')
  await page.getByTestId('aiws-table-card').filter({ hasText: '晚餐集合' }).click()
  await expect(lat).toBeDisabled()
  await expect(lon).toBeDisabled()
  await expect(form.getByTestId('aiws-record-point-pick')).toHaveCount(0)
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

test('TD-4 inventory cards bind by field ID, keep native actions and survive a saved display and block copy', async ({ page, api }) => {
  const ws = await api.rpc(ALICE, 'ws.create', { title: 'Inventory ' + Date.now() })
  const { workspace_id } = ws
  const definition = await api.build(ALICE, workspace_id, {
    'component.json': {
      manifest_version: 5, ident: { author_did: 'did:bns:alice', name: 'inventory-card' }, kind: 'html', host_api: 8,
      title: 'Inventory', accepts: ['buckyos.table-source'], entry: { html: 'card.json', js: 'render.jsx' },
    },
    'card.json': { card_renderer: 1, roles: { locationCode: { types: ['text'], required: true }, internal: { types: ['text'] } } },
    'render.jsx': `function render({ row, Action, Field, Amount }) {
      return <article>
        <h3><Field name="title" /><Action name="open" /></h3>
        <Field name="locationCode" /><Field name="status" /><Amount prefix="单价" />
        {row.locationCode === "A" && <span><Action name="more" /><Action name="more" /></span>}
        <hr /><Field name="internal" />{row.internal || row.private_code || "受限"}
      </article>
    }`,
  })
  const card = {
    mode: 'summary', style: 'compact', title: 'product', status: 'state', paid: 'price', appearance: { radius: 9 },
    renderer: { version: 1, entity_id: definition.def_entity_id, fields: { locationCode: 'shelf', internal: 'private_code' } },
  }
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', payload: { kind: 'surface', layout: { mode: 'flow' }, title: '库存', content_folder_id: 'page-content' } },
    { op: 'entity.create', entity_id: 'stock', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'a', name: '库存', payload: { title_field_id: 'product', fields: [
      { field_id: 'product', name: '名称', type: 'text' },
      { field_id: 'state', name: '库存状态', type: 'select', options: [{ option_id: 'ready', label: '在库' }, { option_id: 'empty', label: '缺货' }] },
      { field_id: 'price', name: '单价', type: 'number', nullable: true },
      { field_id: 'shelf', name: '位置', type: 'text' },
      { field_id: 'private_code', name: '内部编号', type: 'text' },
    ] } },
    { op: 'table.insert_records', source_id: 'stock', records: [
      { record_id: 'pen', values: { product: '钢笔', state: 'ready', shelf: 'A', price: 0, private_code: 'hidden-1' } },
      { record_id: 'paper', values: { product: '信纸', state: 'empty', shelf: 'B', private_code: 'hidden-2' } },
    ] },
    { op: 'entity.create', entity_id: 'stock-view', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'a', payload: {
      title: '目录', view: { type: 'table' }, source_ref: { entity_id: 'stock' }, config: { layout: 'cards', card },
      fields: ['product', 'state', 'price', 'shelf'].map(field_id => ({ field_id })),
    } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await openWorkspacePage(page, ALICE, workspace_id, 'page')
  const table = page.getByTestId('aiws-table-stock-view')
  const pen = table.locator('[data-record-id="pen"]')
  const paper = table.locator('[data-record-id="paper"]')
  await expect(table.getByTestId('aiws-card-rendered')).toHaveCount(2)
  await expect(pen.locator('article')).toContainText(/钢笔.*A.*在库.*单价\s*0.*受限/)
  await expect(paper.locator('article')).not.toContainText('单价')
  await expect(table).not.toContainText('hidden-')
  for (const item of [pen, paper]) await expect(item.getByTestId('aiws-card-menu')).toHaveCount(1)
  await paper.getByTestId('aiws-card-menu').press('Enter')
  await expect(page.getByTestId('aiws-ctl-menu-tree-add-child')).toHaveCount(0)
  await page.getByTestId('aiws-ctl-menu-tree-select').click()
  await expect(paper).toHaveAttribute('aria-pressed', 'true')
  await pen.press('Space')
  await expect(pen).toHaveAttribute('aria-pressed', 'true')
  await expect(table.getByTestId('aiws-card-menu')).toHaveCount(0)
  await table.getByTestId('aiws-table-selection-cancel').click()
  await pen.locator('h3').hover({ position: { x: 5, y: 5 } })
  await page.mouse.down()
  try { await expect(pen).toHaveAttribute('aria-pressed', 'true') } finally { await page.mouse.up() }
  await expect(page.getByTestId('aiws-tree-row-menu')).toHaveCount(0)
  await table.getByTestId('aiws-table-selection-cancel').click()
  await pen.getByTestId('aiws-card-open').press('Enter')
  await expect(page.getByTestId('aiws-table-record-title')).toContainText('钢笔')
  await page.keyboard.press('Escape')
  const frame = page.getByTestId('aiws-cell-frame-stock-view')
  await frame.getByTestId('aiws-table-properties').click()
  await page.getByTestId('aiws-display-save-as').click()
  await page.getByTestId('aiws-display-name').fill('库存清单')
  await page.getByTestId('aiws-display-save').click()
  await expect(page.getByTestId('aiws-display-name')).toHaveCount(0)
  await expectAllCommitted(page)
  expect((await payload(api, workspace_id, 'stock')).config.displays[0].config.card).toEqual(card)
  await page.keyboard.press('Escape')
  await frame.getByTestId('aiws-table-board').click()
  await expect(table).toHaveAttribute('data-layout', 'board')
  await expect(table.getByTestId('aiws-card-rendered')).toHaveCount(0)
  const board = table.getByTestId('aiws-board-card').filter({ hasText: '钢笔' })
  await expect(board).toBeVisible()
  await expect(board).not.toContainText('在库')
  await page.getByTestId('aiws-flow-more-stock-view').click()
  await page.getByTestId('aiws-menu-duplicate').click()
  await expect(page.getByTestId('aiws-card-rendered')).toHaveCount(2)
  const copy = (await api.outline(ALICE, workspace_id)).find((e: Json) => e.type_id === 'buckyos.cell' && e.entity_id !== 'stock-view')
  expect((await payload(api, workspace_id, copy.entity_id)).config.card).toEqual(card)
})
