/* The official map control (notepads/site-group-trip-story-todo.md T18–T20): a standard place table (`buckyos.place@1`)
 * shown as pins on OpenStreetMap tiles — numbered in each day's order, a line joining a day's places, one day at a time —
 * the credit always at the bottom right, tapping a pin for the place and "Navigate here", "Navigate in order" for a day
 * (Google Maps; a phone's links take at most three stops in between, so a longer day comes in consecutive links), placing
 * a point to locate a place or add one, and moving the map by drag, wheel, buttons and pinch without moving the canvas.
 * The tiles never leave the test: every request to the tile server is answered with a small stub image and counted. */

import { deflateSync } from 'node:zlib'
import { devices, type Page } from '@playwright/test'
import { Fingers } from './touchFingers'
import { test as offlineTest, openDesktop, openCard, prepareOffline, serviceWorkerReady } from './offline-fixtures'
import { openCanvas, openWorkspacePage, test, expect, type Api } from './fixtures'

const ALICE = 'tok-alice'
const SHOTS = 'test-results/aiworkspace-map'
const TILE_HOST = 'https://tile.openstreetmap.org/'

type Json = Record<string, unknown>

const FIELDS = [
  { field_id: 'title', name: 'Name', type: 'text', required: true },
  { field_id: 'address', name: 'Address', type: 'text', nullable: true },
  { field_id: 'lat', name: 'Latitude', type: 'number', nullable: true },
  { field_id: 'lon', name: 'Longitude', type: 'number', nullable: true },
  { field_id: 'category', name: 'Category', type: 'select', nullable: true, options: ['sight', 'food', 'lodging', 'transport', 'shop', 'other'].map((id) => ({ option_id: id, label: id[0].toUpperCase() + id.slice(1) })) },
  { field_id: 'day', name: 'Day', type: 'number', nullable: true },
  { field_id: 'date', name: 'Date', type: 'date', nullable: true },
  { field_id: 'order', name: 'Order', type: 'text', nullable: true },
  { field_id: 'note', name: 'Note', type: 'text', nullable: true },
  { field_id: 'url', name: 'Link', type: 'text', nullable: true },
  { field_id: 'ext', name: 'Extension', type: 'json', nullable: true },
]

/** Kyoto: day 1 five places (one more than a phone's link takes from here), day 2 two with a location and one with only an
 * address, one place not planned. */
const PLACES = [
  { record_id: 'hotel', values: { title: 'Hotel Granvia', lat: 34.9858, lon: 135.7588, category: 'lodging', day: 1, date: '2027-04-12', order: 'a' } },
  { record_id: 'kiyomizu', values: { title: 'Kiyomizu-dera', lat: 34.9949, lon: 135.785, category: 'sight', day: 1, order: 'b', url: 'https://www.kiyomizudera.or.jp/' } },
  { record_id: 'ninenzaka', values: { title: 'Ninenzaka', lat: 34.9982, lon: 135.7809, category: 'shop', day: 1, order: 'c' } },
  { record_id: 'yasaka', values: { title: 'Yasaka Shrine', lat: 35.0037, lon: 135.7788, category: 'sight', day: 1, order: 'd' } },
  { record_id: 'pontocho', values: { title: 'Pontocho', lat: 35.0049, lon: 135.7709, category: 'food', day: 1, order: 'e', note: 'Dinner at 19:00' } },
  { record_id: 'inari', values: { title: 'Fushimi Inari Taisha', lat: 34.9671, lon: 135.7727, category: 'sight', day: 2, order: 'a' } },
  { record_id: 'nishiki', values: { title: 'Nishiki Market', lat: 35.005, lon: 135.7649, category: 'food', day: 2, order: 'b' } },
  { record_id: 'tea', values: { title: 'Tea ceremony', address: 'Higashiyama, Kyoto', category: 'other', day: 2, order: 'c' } },
  { record_id: 'arashiyama', values: { title: 'Arashiyama', lat: 35.0094, lon: 135.6668, category: 'sight' } },
]

const CRC = Array.from({ length: 256 }, (_, n) => { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c >>> 0 })
function crc32(b: Buffer): number { let c = 0xffffffff; for (const x of b) c = CRC[(c ^ x) & 0xff] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0 }
function chunk(type: string, data: Buffer): Buffer {
  const len = Buffer.alloc(4); len.writeUInt32BE(data.length)
  const body = Buffer.concat([Buffer.from(type, 'ascii'), data])
  const crc = Buffer.alloc(4); crc.writeUInt32BE(crc32(body))
  return Buffer.concat([len, body, crc])
}
/** A 256 px tile of one colour. */
function tilePng(): Buffer {
  const w = 256, h = 256
  const ihdr = Buffer.alloc(13); ihdr.writeUInt32BE(w, 0); ihdr.writeUInt32BE(h, 4); ihdr[8] = 8; ihdr[9] = 2
  const rows = Buffer.alloc((w * 3 + 1) * h)
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) rows.set([232, 228, 220], y * (w * 3 + 1) + 1 + x * 3)
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk('IHDR', ihdr), chunk('IDAT', deflateSync(rows)), chunk('IEND', Buffer.alloc(0))])
}
const TILE = tilePng()

/** Answer every tile request here (nothing reaches the tile server) and remember what was asked, with its referrer policy. */
async function stubTiles(page: Page, failFirstWalk = false) {
  const seen = { urls: [] as string[], referrers: [] as (string | undefined)[], walks: [] as URL[] }
  await page.context().route('**/route/v1/foot/**', async (route) => {
    const url = new URL(route.request().url())
    seen.walks.push(url)
    if (failFirstWalk && seen.walks.length === 1) {
      await route.fulfill({ json: { code: 'NoRoute' } })
      return
    }
    const stops = url.pathname.split('/').pop()!.split(';').map((p) => p.split(',').map(Number))
    const coordinates = [stops[0]]
    for (let i = 1; i < stops.length; i++) {
      const [x, y] = stops[i - 1], [lon, lat] = stops[i]
      coordinates.push([(x + lon) / 2 + 0.0004, (y + lat) / 2 - 0.0004], stops[i])
    }
    await route.fulfill({ json: { code: 'Ok', routes: [{ distance: 650, duration: 470, geometry: { type: 'LineString', coordinates } }] } })
  })
  await page.context().route(/^https:\/\/[^/]*tile\.openstreetmap\.org\//, async (route) => {
    seen.urls.push(route.request().url())
    seen.referrers.push(await route.request().headerValue('referer') ?? undefined)
    await route.fulfill({ status: 200, contentType: 'image/png', body: TILE, headers: { 'cache-control': 'max-age=604800' } })
  })
  return seen
}

/** A workspace with the place table and a map on a free canvas (`free`), or on a flow page (`page`). */
async function mapWorkspace(api: Api, title: string, surface: 'free' | 'flow' = 'free', places: { record_id: string; values: Json }[] = PLACES, table: Json = {}) {
  const ws = surface === 'free' ? await api.freeCanvas(ALICE, title) : await api.rpc(ALICE, 'ws.create', { title }) as { workspace_id: string; epoch: string }
  const folder = surface === 'free' ? 'free-content' : 'page-content'
  const ops: Json[] = surface === 'free' ? [] : [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: 'Trip' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', payload: { kind: 'surface', layout: { mode: 'flow' }, title: 'Trip', content_folder_id: 'page-content' } },
  ]
  ops.push(
    { op: 'entity.create', entity_id: 'places', type_id: 'buckyos.table-source', schema_id: 'buckyos.place@1', parent_id: folder, order_key: 'a', name: 'Places', payload: { title_field_id: 'title', fields: FIELDS, ...table } },
    surface === 'free'
      ? { op: 'entity.create', entity_id: 'map', type_id: 'buckyos.container', parent_id: 'free', order_key: 'b', placement: { x: 20, y: 20, w: 900, h: 620 },
        payload: { kind: 'map', layout: { mode: 'data' }, title: 'Kyoto', bindings: { places: [{ entity_id: 'places' }] } } }
      : { op: 'entity.create', entity_id: 'map', type_id: 'buckyos.container', parent_id: 'page', order_key: 'b',
        payload: { kind: 'map', layout: { mode: 'data' }, title: 'Kyoto', bindings: { places: [{ entity_id: 'places' }] } } },
  )
  if (places.length) ops.push({ op: 'table.insert_records', source_id: 'places', records: places })
  const made = await api.commit(ALICE, ws, ops)
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return ws
}

async function rows(api: Api, workspaceId: string): Promise<{ record_id: string; values: Json }[]> {
  return (await api.table(ALICE, workspaceId, { source_id: 'places', limit: 100 }) as { rows: { record_id: string; values: Json }[] }).rows
}

const pin = (page: Page, record: string) => page.locator(`[data-proj="map~pin~places/${record}"]`)
const num = (page: Page, record: string) => page.locator(`[data-proj="map~num~places/${record}"]`)
const zoomOf = async (page: Page) => Number(await page.getByTestId('aiws-map-map').getAttribute('data-zoom'))
const centerOf = async (page: Page) => page.getByTestId('aiws-map-map').getAttribute('data-center')
async function expectPlaceAt(page: Page, api: Api, workspaceId: string, title: string, point: { x: number; y: number }) {
  await expect.poll(async () => (await rows(api, workspaceId)).length).toBe(PLACES.length + 1)
  const added = (await rows(api, workspaceId)).find((r) => r.values.title === title)!
  const marker = pin(page, added.record_id)
  await expect(marker).toBeVisible()
  const box = (await marker.boundingBox())!
  expect(Math.abs(box.x + box.width / 2 - point.x)).toBeLessThan(2)
  expect(Math.abs(box.y + box.height - point.y)).toBeLessThan(2)
  return added.values
}
/** The OpenStreetMap credit sits in the bottom-right corner of the map (also after something was scrolled into view). */
async function expectCreditInCorner(page: Page) {
  const vb = (await page.getByTestId('aiws-map-view-map').boundingBox())!, cb = (await page.getByTestId('aiws-map-credit-map').boundingBox())!
  expect(Math.abs(vb.x + vb.width - (cb.x + cb.width))).toBeLessThan(2)
  expect(Math.abs(vb.y + vb.height - (cb.y + cb.height))).toBeLessThan(2)
}
const params = (href: string) => {
  const q = new URL(href).searchParams
  return { origin: q.get('origin'), waypoints: q.get('waypoints')?.split('|') ?? [], destination: q.get('destination'), api: q.get('api') }
}

test('MP01 pins by day, the credit, tiles only in view; a pin opens the place; a day in order; locate and add by a tap', async ({ page, api }) => {
  const tiles = await stubTiles(page)
  const ws = await mapWorkspace(api, `map ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const view = page.getByTestId('aiws-map-view-map')

  // every place with a location is a pin, numbered in its day; the one with only an address is listed under the map
  for (const p of PLACES.filter((x) => 'lat' in x.values)) await expect(pin(page, p.record_id)).toBeVisible()
  await expect(pin(page, 'tea')).toHaveCount(0)
  await expect(num(page, 'kiyomizu')).toContainText('2')
  await expect(num(page, 'nishiki')).toContainText('2')
  await expect(page.getByTestId('aiws-map-unlocated-map')).toContainText('1')
  await expect(page.locator('[data-route="day:1"] polyline')).toHaveCount(2)

  // the credit OpenStreetMap asks for: shown, linked, in the bottom-right corner of the map
  const credit = page.getByTestId('aiws-map-credit-map')
  const link = credit.getByRole('link', { name: '© OpenStreetMap contributors' })
  await expect(link).toHaveAttribute('href', 'https://www.openstreetmap.org/copyright')
  await expectCreditInCorner(page)
  const vb = (await view.boundingBox())!

  // tiles: the standard address, plain images with the page's referrer, the ones in view (fetched from the tile server only)
  const imgs = view.locator('.aiws-map-tiles > img')
  await expect.poll(() => imgs.count()).toBeGreaterThan(0)
  const srcs = await imgs.evaluateAll((els) => els.map((el) => (el as HTMLImageElement).src))
  expect(srcs.every((s) => /^https:\/\/tile\.openstreetmap\.org\/\d+\/\d+\/\d+\.png$/.test(s)), srcs.join()).toBe(true)
  expect(await imgs.first().getAttribute('referrerpolicy')).toBe('strict-origin-when-cross-origin')
  await expect.poll(() => srcs.every((s) => tiles.urls.includes(s))).toBe(true)
  expect(tiles.urls.every((u) => u.startsWith(TILE_HOST))).toBe(true)
  expect(tiles.referrers.every((r) => typeof r === 'string' && r.startsWith('http')), tiles.referrers.join()).toBe(true)
  await page.screenshot({ path: `${SHOTS}/mp01-all.png` })

  // the control takes input once selected; the wheel and a drag move the map, not the canvas
  await page.mouse.click(vb.x + vb.width / 2, vb.y - 20)
  await expect(page.getByTestId('aiws-data-body-map')).toHaveAttribute('data-active', 'true')
  const world = page.getByTestId('aiws-world')
  const worldBefore = await world.evaluate((el) => getComputedStyle(el).transform)
  const z0 = await zoomOf(page)
  await page.mouse.move(vb.x + vb.width / 2, vb.y + vb.height / 2)
  await page.mouse.wheel(0, -300)
  await expect.poll(() => zoomOf(page)).toBeGreaterThan(z0)
  const c0 = await centerOf(page)
  await page.mouse.down()
  await page.mouse.move(vb.x + vb.width / 2 + 120, vb.y + vb.height / 2 + 60, { steps: 8 })
  await page.mouse.up()
  await expect.poll(() => centerOf(page)).not.toBe(c0)
  expect(await world.evaluate((el) => getComputedStyle(el).transform)).toBe(worldBefore)
  const z1 = await zoomOf(page)
  await page.getByTestId('aiws-map-zoomout-map').click()
  await expect.poll(() => zoomOf(page)).toBeCloseTo(z1 - 1, 5)
  await page.getByTestId('aiws-map-fit-map').click()
  await expect(pin(page, 'arashiyama')).toBeInViewport()
  await expect(pin(page, 'inari')).toBeInViewport()
  const shown = await imgs.evaluateAll((els) => els.map((el) => (el as HTMLImageElement).src))
  await expect.poll(() => shown.every((s) => tiles.urls.includes(s))).toBe(true)
  expect(tiles.urls.every((u) => u.startsWith(TILE_HOST))).toBe(true)

  // a pin: the place, "Navigate here" to its coordinates
  await num(page, 'kiyomizu').click()
  const popover = page.getByTestId('aiws-map-popover-map')
  await expect(popover.getByTestId('aiws-map-detail')).toContainText('Kiyomizu-dera')
  await expect(popover.getByTestId('aiws-map-overview')).toHaveCount(0)
  await expect(popover.getByTestId('aiws-map-open-place')).toHaveAttribute('href', /maps\/search\/.*query=34.9949%2C135.785/)
  await popover.getByTestId('aiws-panel-expand').click()
  await expect(popover.getByTestId('aiws-map-detail')).not.toContainText('Sight')
  await expect(popover.getByTestId('aiws-map-place-tags')).toHaveCount(0)
  await expect(popover.getByRole('tab')).toHaveText(['Overview', '打卡样式', '编辑地点'])
  await expect(popover.getByTestId('aiws-map-tab-itinerary')).toHaveCount(0)
  await expect(popover.getByRole('link', { name: 'www.kiyomizudera.or.jp' })).toHaveAttribute('href', PLACES[1].values.url!)
  await expect(popover.getByTestId('aiws-map-detail-when')).toContainText('第 1 天')
  await expect(popover.getByTestId('aiws-map-navigate-here')).toHaveAttribute('href', 'https://www.google.com/maps/dir/?api=1&destination=34.9949%2C135.785')
  await expect(popover.getByTestId('aiws-map-navigate-here')).toHaveAttribute('target', '_blank')
  await expectCreditInCorner(page)
  await page.keyboard.press('Escape')
  await expect(popover.getByTestId('aiws-map-overview')).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(popover).toHaveCount(0)

  // one day: its pins, its line, "Navigate in order" as one link on a computer (nine stops in between at most)
  await page.getByTestId('aiws-map-day-day-2').click()
  await expect(pin(page, 'hotel')).toHaveCount(0)
  await expect(pin(page, 'arashiyama')).toHaveCount(0)
  await expect(pin(page, 'inari')).toBeVisible()
  await expect(page.locator('[data-route="day:2"]')).toHaveCount(1)
  await expect(page.locator('[data-route="day:1"]')).toHaveCount(0)
  const go = page.getByTestId('aiws-map-navigate-day-map')
  await expect(go).toHaveAttribute('href', /^https:\/\/www\.google\.com\/maps\/dir\/\?api=1&/)
  expect(params((await go.getAttribute('href'))!)).toEqual({ api: '1', origin: null, waypoints: ['34.9671,135.7727', '35.005,135.7649'], destination: 'Higashiyama, Kyoto' })
  await page.screenshot({ path: `${SHOTS}/mp01-day2.png` })

  // the place without a location: placed by a tap on the map, latitude and longitude in one Commit
  await page.getByTestId('aiws-map-unlocated-map').click()
  await page.getByTestId('aiws-map-locate-tea').click()
  await expect(page.getByTestId('aiws-map-picking-map')).toContainText('Tea ceremony')
  await page.mouse.click(vb.x + vb.width / 2, vb.y + vb.height / 2)
  await expect(page.getByTestId('aiws-map-picking-map')).toHaveCount(0)
  await expect.poll(async () => typeof (await rows(api, ws.workspace_id)).find((r) => r.record_id === 'tea')?.values.lat).toBe('number')
  const tea = (await rows(api, ws.workspace_id)).find((r) => r.record_id === 'tea')!.values
  expect(Math.abs((tea.lat as number) - 35)).toBeLessThan(0.2)
  expect(Math.abs((tea.lon as number) - 135.75)).toBeLessThan(0.2)
  await expect(pin(page, 'tea')).toBeVisible()
  await expect(page.getByTestId('aiws-map-unlocated-map')).toHaveCount(0)

  // a new place: + then a tap; it joins the day shown, at its end
  await page.getByTestId('aiws-map-add-map').click()
  await expect(page.getByTestId('aiws-map-picking-map')).toBeVisible()
  await page.mouse.click(vb.x + vb.width / 3, vb.y + vb.height / 3)
  await page.getByTestId('aiws-map-new-title').fill('Philosopher\'s Path')
  await page.getByTestId('aiws-map-new-add').click()
  await expect.poll(async () => (await rows(api, ws.workspace_id)).some((r) => r.values.title === 'Philosopher\'s Path')).toBe(true)
  const added = (await rows(api, ws.workspace_id)).find((r) => r.values.title === 'Philosopher\'s Path')!.values
  expect(added.day).toBe(2)
  expect(String(added.order) > 'c').toBe(true)
  expect(typeof added.lat === 'number' && typeof added.lon === 'number').toBe(true)

  // all days again; the edit form writes a field on its own
  await page.getByTestId('aiws-map-day-all').click()
  await expect(pin(page, 'hotel')).toBeVisible()
  await num(page, 'pontocho').click()
  await popover.getByTestId('aiws-panel-expand').click()
  await popover.getByTestId('aiws-map-tab-style').click()
  await expect(popover.getByTestId('aiws-place-style').locator('fieldset')).toBeVisible()
  await popover.getByTestId('aiws-map-tab-edit').click()
  await page.getByTestId('aiws-map-detail-edit').click()
  await popover.getByTestId('aiws-record-point-pick').click()
  await page.getByTestId('aiws-point-picker-lat').fill('0')
  await page.getByTestId('aiws-point-picker-cancel').click()
  await expect(popover.getByTestId('aiws-record-point-lat')).toHaveValue('35.0049')
  const note = page.getByTestId('aiws-map-form-pontocho').getByLabel('Note', { exact: true })
  await note.fill('Dinner at 19:30')
  await note.press('Tab')
  await expect.poll(async () => (await rows(api, ws.workspace_id)).find((r) => r.record_id === 'pontocho')?.values.note).toBe('Dinner at 19:30')
  await page.screenshot({ path: `${SHOTS}/mp01-edit.png` })
})

test('MP03 right-click adds a place at the chosen point on the selected day', async ({ page, api }) => {
  await stubTiles(page)
  const ws = await mapWorkspace(api, `map-menu ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const view = page.getByTestId('aiws-map-view-map')
  await expect(pin(page, 'hotel')).toBeVisible()
  const box = (await view.boundingBox())!
  await page.mouse.click(box.x + box.width / 2, box.y - 20)
  await page.getByTestId('aiws-map-day-day-2').click()
  await page.getByTestId('aiws-map-zoomout-map').click()
  const addHere = page.getByTestId('aiws-ctl-menu-add-here')
  await num(page, 'inari').click({ button: 'right' })
  await expect(addHere).toHaveCount(0)
  const point = { x: Math.round(box.x + box.width * 0.3), y: Math.round(box.y + box.height * 0.6) }
  await page.mouse.click(point.x, point.y, { button: 'right' })
  await expect(addHere).toHaveText('在此添加地点')
  await page.keyboard.press('Escape')
  await expect(addHere).toHaveCount(0)
  await page.mouse.click(point.x, point.y, { button: 'right' })
  await addHere.click()
  await expect(page.getByTestId('aiws-map-picking-map')).toHaveCount(0)
  await page.getByTestId('aiws-map-new-title').fill('Kyoto Tower')
  await page.getByTestId('aiws-map-new-add').click()
  const added = await expectPlaceAt(page, api, ws.workspace_id, 'Kyoto Tower', point)
  expect(added.day).toBe(2)
  expect(String(added.order) > 'c').toBe(true)
  await page.getByRole('button', { name: '查看地点', exact: true }).click()
  await expect(page.getByTestId('aiws-table-record-title')).toHaveText('Kyoto Tower')
})

test('MP21 paste into a plain map’s place table, retry a failed insert and open the saved record outside the selected day', async ({ page, api, context }) => {
  await stubTiles(page)
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  const ws = await mapWorkspace(api, `map-paste ${Date.now()}`)
  const inserts: Json[][] = []
  let lookups = 0
  await page.route('**/kapi/aiworkspace', async route => {
    const body = route.request().postDataJSON()
    if (body?.method === 'map.resolve_link') lookups++
    if (body?.method === 'doc.commit' && body.params.operations?.some((op: Json) => op.op === 'table.insert_records')) {
      inserts.push(body.params.operations)
      if (inserts.length === 1) {
        await route.fulfill({ json: { sys: [body.sys[0]], result: { status: 'rejected', code: 'QUOTA_LIMIT', retryable: false, detail: 'Workspace full' } } })
        return
      }
    }
    await route.continue()
  })
  await openCanvas(page, ALICE, ws.workspace_id)
  await expect(pin(page, 'hotel')).toBeVisible()
  const box = (await page.getByTestId('aiws-map-view-map').boundingBox())!
  await page.mouse.click(box.x + box.width / 2, box.y - 20)
  const day = page.getByTestId('aiws-map-day-day-2')
  await day.click()
  const form = page.getByTestId('aiws-table-record-panel')
  const title = form.getByTestId('aiws-record-field-title').getByRole('textbox')
  const open = async () => {
    await page.getByTestId('aiws-map-add-map').click()
    await page.getByTestId('aiws-map-paste-map').click()
    await expect(page.getByTestId('aiws-map-picking-map')).toHaveCount(0)
    await expect(form.getByTestId('aiws-place-paste')).toBeFocused()
  }
  await open()
  await title.fill('Cancelled')
  await form.getByTestId('aiws-table-record-close').click()
  await expect(form).toHaveCount(0)
  expect(inserts).toHaveLength(0)

  await open()
  await page.evaluate(() => navigator.clipboard.writeText('19.516899, -99.172532'))
  await page.keyboard.press('Control+v')
  await expect(form.getByTestId('aiws-record-point-preview')).toHaveAttribute('data-point', '19.516899,-99.172532')
  await expect(title).toHaveValue('')
  const add = form.getByTestId('aiws-table-record-add')
  await add.click()
  await expect(title).toBeFocused()
  await title.fill('晚餐集合')
  await add.click()
  await expect(form.getByTestId('aiws-table-record-status')).toContainText('Workspace full')
  await expect(title).toHaveValue('晚餐集合')
  await expect(form.getByTestId('aiws-record-point-lon')).toHaveValue('-99.172532')
  expect(await rows(api, ws.workspace_id)).toHaveLength(PLACES.length)
  await add.dblclick()
  await expect(form).toHaveCount(0)
  await page.getByRole('button', { name: '查看地点', exact: true }).click()
  const saved = await rows(api, ws.workspace_id)
  expect(saved).toHaveLength(PLACES.length + 1)
  const place = saved.find(row => row.values.title === '晚餐集合')!
  expect(place.values).toMatchObject({ lat: 19.516899, lon: -99.172532 })
  expect(inserts).toHaveLength(2)
  expect(inserts[1]).toMatchObject([{ op: 'table.insert_records', source_id: 'places', records: [{ record_id: place.record_id }] }])
  expect(lookups).toBe(0)
  await expect(form).toHaveAttribute('data-record-id', place.record_id)
  await expect(form.getByTestId('aiws-record-point-lat')).toHaveValue('19.516899')
  await expect(form.getByTestId('aiws-record-point-lon')).toHaveValue('-99.172532')
  await expect(day).toHaveAttribute('aria-checked', 'true')
  await expect(pin(page, place.record_id)).toHaveCount(0)
})

test('MP23 a map tap carries the name and point into the table form when more fields are required', async ({ page, api }) => {
  await stubTiles(page)
  const ws = await mapWorkspace(api, `map-required ${Date.now()}`, 'free', [], {
    fields: [...FIELDS, { field_id: 'area', type: 'text', name: 'Area', required: true }],
    config: { form: 'spot', forms: [{ id: 'spot', fields: ['title', 'lat', 'lon'] }] },
  })
  await openCanvas(page, ALICE, ws.workspace_id)
  await expect(page.getByTestId('aiws-map-empty-map')).toBeVisible()
  const box = (await page.getByTestId('aiws-map-view-map').boundingBox())!
  await page.mouse.click(box.x + box.width / 2, box.y - 20)
  await page.getByTestId('aiws-map-add-map').click()
  await page.mouse.click(box.x + box.width / 3, box.y + box.height / 2)
  await page.getByTestId('aiws-map-new-title').fill('Dinner')
  await page.getByTestId('aiws-map-new-add').click()
  const form = page.getByTestId('aiws-table-record-panel')
  await expect(form.getByTestId('aiws-record-field-title').getByRole('textbox')).toHaveValue('Dinner')
  await expect(form.getByTestId('aiws-record-point-preview')).toBeVisible()
  expect(await rows(api, ws.workspace_id)).toEqual([])
  const lon = form.getByTestId('aiws-record-point-lon')
  const original = await lon.inputValue()
  await lon.fill('')
  await form.getByTestId('aiws-table-record-add').click()
  await expect(lon).toBeFocused()
  await lon.pressSequentially(original)
  await expect(lon).toHaveValue(original)
  await form.getByTestId('aiws-record-field-area').getByRole('textbox').fill('East')
  await form.getByTestId('aiws-table-record-add').click()
  await expect(form).toHaveCount(0)
  expect(await rows(api, ws.workspace_id)).toMatchObject([{ values: { title: 'Dinner', lon: Number(original), area: 'East' } }])
})

const WALK = {
  points: [{ lat: 34.9949, lon: 135.785 }, { lat: 34.9955, lon: 135.782 }, { lat: 34.9982, lon: 135.7809 }],
  metres: 800, seconds: 610,
}
const ROUTES = [
  { from: 'hotel', to: 'kiyomizu', mode: 'transit', segments: [
    { mode: 'walking', to: { title: 'Central', lat: 34.9902, lon: 135.761 }, path: [{ lat: 34.989, lon: 135.7588 }] },
    { mode: 'transit', line: 'Bus 5', to: { title: 'East Gate', lat: 34.995, lon: 135.778 } },
    { mode: 'walking' },
  ] },
  { from: 'kiyomizu', to: 'ninenzaka', mode: 'walking', walk: WALK },
  { from: 'ninenzaka', to: 'yasaka', mode: 'driving' },
  { from: 'inari', to: 'tea', mode: 'bicycling' },
]

async function setRoutes(api: Api, ws: { workspace_id: string; epoch: string }) {
  const result = await api.commit(ALICE, ws, [{ op: 'entity.set_props', entity_id: 'map', key: 'config', props: { routes: ROUTES }, expect: { routes: 0 } }])
  expect(result.status, JSON.stringify(result)).toBe('accepted')
}

test('MP06 routes follow day filters, transfers join arcs to dashed walks, navigation starts at the chosen place', async ({ page, api }) => {
  const { walks } = await stubTiles(page)
  const ws = await mapWorkspace(api, `map-routes ${Date.now()}`)
  await setRoutes(api, ws)
  await openCanvas(page, ALICE, ws.workspace_id)
  const view = page.getByTestId('aiws-map-view-map')
  const box = (await view.boundingBox())!
  await page.mouse.click(box.x + box.width / 2, box.y - 20)
  await page.getByTestId('aiws-map-day-day-1').click()
  const lines = page.getByTestId('aiws-map-routes-map')
  await expect(lines.locator('[data-mode="walking"][stroke-dasharray]')).toHaveCount(3)
  await expect(lines.locator('circle')).toHaveCount(2)
  await expect(lines.locator('[data-route="day:1"]')).toHaveCount(0)
  for (const mode of ['transit', 'driving']) {
    await expect(lines.locator(`[data-mode="${mode}"] path`).last()).toHaveAttribute('d', /^M.+ Q/)
    await expect(lines.locator(`[data-mode="${mode}"]`)).not.toHaveAttribute('stroke-dasharray')
  }
  const walk = lines.locator('[data-route="route:0:0"] polyline').last()
  const before = await walk.getAttribute('points')
  expect(before!.split(' ')).toHaveLength(5)
  expect(walks.map((url) => url.pathname.split('/').pop())).toEqual([
    '135.7588,34.9858;135.7588,34.989;135.761,34.9902', '135.778,34.995;135.785,34.9949',
  ])
  const endpoint = (process.env.VITE_AIWS_WALKING_URL ?? 'https://routing.openstreetmap.de/routed-foot').replace(/\/+$/, '')
  expect(walks.every((url) => url.href.startsWith(`${endpoint}/route/v1/foot/`))).toBe(true)
  expect(walks.every((url) => url.searchParams.get('overview') === 'full' && url.searchParams.get('geometries') === 'geojson')).toBe(true)
  await expect(page.getByTestId('aiws-map-walk-total')).toContainText('2.1 公里 · 约 26 分钟')
  await page.getByTestId('aiws-map-zoomin-map').click()
  await expect(walk).not.toHaveAttribute('points', before!)
  await page.getByTestId('aiws-map-fit-map').click()
  const open = page.getByTestId('aiws-map-route-list-map')
  await expect(open).toContainText('3')
  await open.click()
  const row = page.getByTestId('aiws-map-route-0')
  await expect(row.getByRole('listitem')).toHaveCount(3)
  await expect(row).toContainText('Bus 5')
  await expect(row).toContainText('Central → East Gate')
  await expect(row).toContainText('1.3 公里 · 约 16 分钟')
  await expect(row.getByRole('listitem').first()).toContainText('650 米 · 约 8 分钟')
  await expect(page.getByTestId('aiws-map-route-1')).toContainText('800 米 · 约 11 分钟')
  const link = (await row.getByRole('link', { name: '导航 Hotel Granvia → Kiyomizu-dera' }).getAttribute('href'))!
  expect(params(link)).toEqual({ api: '1', origin: '34.9858,135.7588', waypoints: [], destination: '34.9949,135.785' })
  expect(new URL(link).searchParams.get('travelmode')).toBe('transit')
  const walkLink = new URL((await row.getByRole('link', { name: '导航 Hotel Granvia → Central' }).getAttribute('href'))!)
  expect(walkLink.searchParams.get('travelmode')).toBe('walking')
  expect(walkLink.searchParams.get('destination')).toBe('34.9902,135.761')
  await page.screenshot({ path: `${SHOTS}/mp06-routes.png` })
  const zoom = await zoomOf(page)
  await row.getByRole('button', { name: 'Hotel Granvia → Central' }).click()
  await expect.poll(() => zoomOf(page)).toBeGreaterThan(zoom)
  await expect(page.locator('.aiws-map-walk-label').filter({ hasText: '650 米 · 约 8 分钟' }).first()).toBeVisible()
  await page.screenshot({ path: `${SHOTS}/mp06-walk.png` })
  expect(walks).toHaveLength(2)
  await page.getByTestId('aiws-map-day-day-2').click()
  await expect(lines).toHaveCount(0)
  await open.click()
  await expect(page.getByTestId('aiws-map-route-3')).toContainText('部分地点缺少坐标')
  await expect(page.getByTestId('aiws-map-route-3').getByRole('link')).toHaveAttribute('href', /travelmode=bicycling/)
})

test('MP07 create a transit route, edit the walk, then delete and return to automatic lines', async ({ page, api }) => {
  await stubTiles(page)
  const ws = await mapWorkspace(api, `map-edit-routes ${Date.now()}`, 'flow')
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await page.getByTestId('aiws-map-day-day-1').click()
  await page.getByTestId('aiws-map-route-list-map').click()
  await page.getByRole('button', { name: '添加路线' }).click()
  const form = page.getByTestId('aiws-map-route-editor')
  await form.getByLabel('起点').selectOption('places/hotel')
  await form.getByLabel('终点').selectOption('places/yasaka')
  await form.getByLabel('出行方式').selectOption('transit')
  await form.getByRole('button', { name: '添加换乘点' }).click()
  await form.getByLabel('第 1 段').selectOption('walking')
  await form.getByLabel('选择换乘点').selectOption('places/kiyomizu')
  await form.getByLabel('线路名称或编号').fill('Line 2')
  await page.screenshot({ path: `${SHOTS}/mp07-editor.png` })
  await form.getByRole('button', { name: '保存' }).click()
  const row = page.getByTestId('aiws-map-route-0')
  await expect(row).toContainText('Line 2')
  await expect(page.locator('[data-route="day:1"]')).toHaveCount(0)
  const saved = async () => (await api.read(ALICE, ws.workspace_id, 'map')).content.payload.config?.routes
  await expect.poll(saved).toEqual([{
    from: { entity_id: 'places', record_id: 'hotel' }, to: { entity_id: 'places', record_id: 'yasaka' }, mode: 'transit',
    segments: [{ mode: 'walking', to: { entity_id: 'places', record_id: 'kiyomizu' } }, { mode: 'transit', line: 'Line 2' }],
  }])
  await row.getByLabel('编辑路线').click()
  await form.locator('summary').click()
  await form.locator('textarea').fill('999, 135')
  await form.getByRole('button', { name: '保存' }).click()
  await expect(form.getByRole('alert')).toBeVisible()
  await form.locator('textarea').fill('34.991, 135.76')
  await form.getByRole('button', { name: '保存' }).click()
  await expect.poll(async () => (await saved())[0].segments[0].path).toEqual([{ lat: 34.991, lon: 135.76 }])
  await row.getByLabel('编辑路线').click()
  await form.getByRole('button', { name: '删除路线' }).click()
  await expect.poll(saved).toBeUndefined()
  await expect(page.locator('[data-route="day:1"] polyline')).toHaveCount(2)
})

test('MP10 a failed walk has no direct line and retry completes only the missing part of the total', async ({ page, api }) => {
  const { walks } = await stubTiles(page, true)
  const ws = await mapWorkspace(api, `map-walk-failure ${Date.now()}`, 'flow')
  await setRoutes(api, ws)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  const total = page.getByTestId('aiws-map-walk-total')
  await expect(total).toContainText('1.45 公里 · 约 18 分钟 · 另有 1 段未计入')
  await expect(page.locator('[data-route="route:0:0"]')).toHaveCount(0)
  await expect(page.locator('[data-mode="walking"][stroke-dasharray]')).toHaveCount(2)
  await total.getByRole('button', { name: '重新规划步行路线' }).click()
  await expect(total).toContainText('2.1 公里 · 约 26 分钟')
  await expect(page.locator('[data-mode="walking"][stroke-dasharray]')).toHaveCount(3)
  expect(walks).toHaveLength(3)
  expect(walks[2].href).toEqual(walks[0].href)
})

test('MP11 keep supplied walking data until a stop changes', async ({ page, api }) => {
  const { walks } = await stubTiles(page)
  const ws = await mapWorkspace(api, `map-walk-edit ${Date.now()}`, 'flow')
  const set = await api.commit(ALICE, ws, [{ op: 'entity.set_props', entity_id: 'map', key: 'config', props: { routes: [ROUTES[1]] }, expect: { routes: 0 } }])
  expect(set.status).toBe('accepted')
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  const saved = async () => (await api.read(ALICE, ws.workspace_id, 'map')).content.payload.config?.routes[0]
  await page.getByTestId('aiws-map-route-list-map').click()
  const row = page.getByTestId('aiws-map-route-0')
  await expect(row).toContainText('800 米 · 约 11 分钟')
  const form = page.getByTestId('aiws-map-route-editor')
  await row.getByLabel('编辑路线').click()
  await form.getByRole('button', { name: '保存' }).click()
  await expect(row).toBeVisible()
  expect((await saved()).walk).toEqual(WALK)
  expect(walks).toHaveLength(0)
  await row.getByLabel('编辑路线').click()
  await form.getByLabel('终点').selectOption('places/yasaka')
  await form.getByRole('button', { name: '保存' }).click()
  await expect(row).toContainText('650 米 · 约 8 分钟')
  expect((await saved()).walk).toBeUndefined()
  expect(walks).toHaveLength(1)
})

test('MP12 daily walking order skips unlocated legs and doesn’t join across days', async ({ page, api }) => {
  const { walks } = await stubTiles(page)
  const ws = await mapWorkspace(api, `map-walk-day ${Date.now()}`, 'flow')
  const set = await api.commit(ALICE, ws, [{ op: 'entity.set_props', entity_id: 'map', key: 'config', props: { travel_mode: 'walking', day: 2 }, expect: { travel_mode: 0, day: 0 } }])
  expect(set.status).toBe('accepted')
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await expect(page.getByTestId('aiws-map-walk-total')).toContainText('650 米 · 约 8 分钟 · 另有 1 段未计入')
  await expect(page.locator('[data-mode="walking"][stroke-dasharray]')).toHaveCount(1)
  await page.getByTestId('aiws-map-route-list-map').click()
  await expect(page.getByTestId('aiws-map-route-rows')).toContainText('部分地点缺少坐标')
  expect(walks).toHaveLength(1)
})

test('MP13 repeated walks share a request and each count toward the daily total', async ({ page, api }) => {
  const { walks } = await stubTiles(page)
  const ws = await mapWorkspace(api, `map-repeated-walk ${Date.now()}`, 'flow')
  const route = { from: 'hotel', to: 'kiyomizu', mode: 'walking' }
  const props = { routes: [route, { from: 'kiyomizu', to: 'hotel', mode: 'transit' }, route], lines: false }
  const set = await api.commit(ALICE, ws, [{ op: 'entity.set_props', entity_id: 'map', key: 'config', props, expect: { routes: 0, lines: 0 } }])
  expect(set.status).toBe('accepted')
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await expect(page.getByTestId('aiws-map-route-list-map')).toContainText('3')
  await expect(page.getByTestId('aiws-map-walk-total')).toHaveCount(0)
  expect(walks).toHaveLength(0)
  await page.getByTestId('aiws-map-route-list-map').click()
  await expect(page.getByTestId('aiws-map-route-rows')).toContainText('1.3 公里 · 约 16 分钟')
  expect(walks).toHaveLength(1)
})

test('MP09 a stale route edit cannot overwrite a concurrent update', async ({ page, api }) => {
  await stubTiles(page)
  const ws = await mapWorkspace(api, `map-shared-routes ${Date.now()}`, 'flow')
  await setRoutes(api, ws)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await page.getByTestId('aiws-map-route-list-map').click()
  await page.getByTestId('aiws-map-route-0').getByLabel('编辑路线').click()
  const form = page.getByTestId('aiws-map-route-editor')
  await form.getByLabel('线路名称或编号').fill('Bus 12')
  const read = async () => (await api.read(ALICE, ws.workspace_id, 'map')).content
  const rev = (await read()).key_revs['p:config.routes']
  const result = await api.commit(ALICE, ws, [{ op: 'entity.set_props', entity_id: 'map', key: 'config', props: { routes: ROUTES.slice(1) }, expect: { routes: rev } }])
  expect(result.status, JSON.stringify(result)).toBe('accepted')
  await expect(page.getByTestId('aiws-map-route-list-map')).toContainText('3')
  await form.getByRole('button', { name: '保存' }).click()
  await expect(form.getByRole('alert')).toContainText('路线已更新')
  expect((await read()).payload.config.routes).toEqual(ROUTES.slice(1))
})

test('MP14 location is requested on click and can be retried after permission is denied', async ({ page, context, api }) => {
  await stubTiles(page)
  await context.grantPermissions([])
  const ws = await mapWorkspace(api, `map-location ${Date.now()}`, 'flow')
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  const map = page.getByTestId('aiws-map-map')
  const button = map.getByRole('button', { name: '显示当前位置' })
  const marker = map.getByRole('img', { name: '当前位置' })
  await expect(pin(page, 'hotel')).toBeVisible()
  const before = await centerOf(page)
  const records = await rows(api, ws.workspace_id)
  await expect(map.getByRole('alert')).toHaveCount(0)
  await button.click()
  await expect(map.getByRole('alert')).toContainText('请允许此网站使用位置')
  await expect(marker).toHaveCount(0)
  expect(await centerOf(page)).toBe(before)

  await context.grantPermissions(['geolocation'])
  await context.setGeolocation({ latitude: 35.001, longitude: 135.761 })
  await button.click()
  await expect(marker).toBeVisible()
  await page.getByRole('button', { name: '仅自己查看' }).click()
  await expect(page.getByTestId('aiws-map-person')).toHaveCount(0)
  await expect(map.getByRole('alert')).toHaveCount(0)
  await expect(map).toHaveAttribute('data-center', '35.00100,135.76100')
  expect(await zoomOf(page)).toBeGreaterThanOrEqual(15)
  const view = page.getByTestId('aiws-map-view-map')
  const box = (await view.boundingBox())!
  const dot = (await marker.boundingBox())!
  expect(Math.abs(dot.x + dot.width / 2 - box.x - box.width / 2)).toBeLessThan(2)
  expect(Math.abs(dot.y + dot.height / 2 - box.y - box.height / 2)).toBeLessThan(2)
  await view.screenshot({ path: `${SHOTS}/mp14-location.png` })
  await context.setGeolocation({ latitude: 35.002, longitude: 135.762 })
  await page.getByTestId('aiws-map-zoomin-map').click()
  const zoom = await zoomOf(page)
  expect(await centerOf(page)).toBe('35.00100,135.76100')
  await button.click()
  await expect(map).toHaveAttribute('data-center', '35.00200,135.76200')
  await expect(page.getByTestId('aiws-map-consent')).toBeVisible()
  await page.keyboard.press('Escape')
  expect(await zoomOf(page)).toBe(zoom)
  await expect(marker).toHaveCount(1)
  await page.getByTestId('aiws-map-fit-map').click()
  await expect.poll(() => centerOf(page)).toBe(before)
  expect((await marker.boundingBox())!.x).toBeGreaterThan(dot.x + 5)
  expect(await rows(api, ws.workspace_id)).toEqual(records)
  expect((await api.rpc(ALICE, 'map.locations', { workspace_id: ws.workspace_id, entity_id: 'map' })).locations).toEqual([])
  await page.reload()
  await expect(pin(page, 'hotel')).toBeVisible()
  await expect(marker).toHaveCount(0)
})

test('MP17 a guest sees just the last confirmed pin until its owner withdraws without locating again', async ({ page, browser, context, api }) => {
  await stubTiles(page)
  await context.grantPermissions(['geolocation'])
  await context.setGeolocation({ latitude: 35.001, longitude: 135.761 })
  const ws = await mapWorkspace(api, `map-public ${Date.now()}`, 'flow', [])
  const target = { workspace_id: ws.workspace_id, entity_id: 'map' }
  await page.addInitScript(() => {
    const canvas = document.createElement('canvas')
    const brush = canvas.getContext('2d')!
    brush.fillStyle = '#6479de'
    brush.fillRect(0, 0, canvas.width, canvas.height)
    const account = { user_id: 'alice', user_name: 'Alice', user_type: 'admin', profile: { avatar: canvas.toDataURL() } }
    localStorage.setItem('buckyos.mock.control-panel.v1', JSON.stringify({ account }))
  })
  await api.rpc(ALICE, 'acl.set_anonymous', { workspace_id: ws.workspace_id, enabled: true })
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: '@guest', allow: ['read'] }] })
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  const locate = page.getByTestId('aiws-map-show-location-map')
  const consent = page.getByTestId('aiws-map-consent')
  const publish = consent.getByRole('button', { name: '公开 24 小时' })
  await locate.click()
  await expect(consent).toContainText('包括匿名访客')
  await expect(consent).toContainText('24 小时后自动隐藏')
  expect((await api.rpc(ALICE, 'map.locations', target)).locations).toEqual([])
  await publish.click()
  const own = page.getByTestId('aiws-map-person')
  await expect(own).toHaveAttribute('data-principal', 'alice')
  const first = (await api.rpc(ALICE, 'map.locations', target)).locations
  expect(first).toEqual([expect.objectContaining({ principal: 'alice', lat: 35.001, lon: 135.761 })])
  await context.setGeolocation({ latitude: 35.002, longitude: 135.762 })
  await locate.click()
  await consent.getByRole('button', { name: '保留上次位置' }).click()
  expect((await api.rpc(ALICE, 'map.locations', target)).locations).toEqual(first)
  await locate.click()
  await publish.click()
  await expect(consent).toHaveCount(0)
  const next = (await api.rpc(ALICE, 'map.locations', target)).locations
  expect(next).toEqual([expect.objectContaining({ principal: 'alice', lat: 35.002, lon: 135.762 })])
  expect(next[0].expires_ms - next[0].shared_ms).toBe(86400000)
  const guest = await browser.newPage()
  try {
    await stubTiles(guest)
    await openWorkspacePage(guest, { guest: true }, ws.workspace_id, 'page')
    const pin = guest.getByTestId('aiws-map-person')
    await expect(pin).toBeInViewport()
    await expect(pin).toHaveAccessibleName(/alice/)
    await expect(pin.locator('img')).toHaveJSProperty('naturalWidth', 64)
    await expect(guest.getByTestId('aiws-map-location-map')).toHaveCount(0)
    await expect(guest.getByTestId('aiws-map-map')).toHaveAttribute('data-center', '35.00200,135.76200')
    await pin.click()
    const list = guest.getByTestId('aiws-map-people-panel')
    await expect(list.locator('time')).toHaveAttribute('datetime', new Date(next[0].shared_ms).toISOString())
    await expect(list.getByText('撤回我的位置')).toHaveCount(0)
    await guest.keyboard.press('Escape')
    await guest.context().grantPermissions(['geolocation'])
    await guest.context().setGeolocation({ latitude: 35.003, longitude: 135.763 })
    await guest.getByTestId('aiws-map-show-location-map').click()
    await expect(guest.getByTestId('aiws-map-location-map')).toBeVisible()
    await expect(guest.getByTestId('aiws-map-consent')).toHaveCount(0)
    await context.grantPermissions([])
    await page.reload()
    await page.getByTestId('aiws-map-people').click()
    await page.getByRole('button', { name: '撤回我的位置' }).click()
    await expect(own).toHaveCount(0)
    expect((await api.rpc(ALICE, 'map.locations', target)).locations).toEqual([])
    await expect(guest.getByTestId('aiws-map-people')).toHaveCount(0, { timeout: 15000 })
    await expect(guest.getByTestId('aiws-map-location-map')).toBeVisible()
  } finally {
    await guest.close()
  }
})

test('MP18 overlapping pins are listed separately and expire on the server clock while the list is open', async ({ page, api }) => {
  await stubTiles(page)
  const ws = await mapWorkspace(api, `map-expire ${Date.now()}`, 'flow', [])
  const target = { workspace_id: ws.workspace_id, entity_id: 'map', location: { lat: 35, lon: 135 } }
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: '/', allow: ['read'] }] })
  await api.rpc(ALICE, 'map.set_location', target)
  await api.rpc('tok-bob', 'map.set_location', target)
  await page.route('**/kapi/aiworkspace', async (route) => {
    if (route.request().postDataJSON()?.method !== 'map.locations') return route.continue()
    const response = await route.fetch()
    const json = await response.json()
    json.result.server_ms = json.result.locations[0].expires_ms - 3000
    await route.fulfill({ response, json })
  })
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  const pins = page.getByTestId('aiws-map-person')
  await expect(pins).toHaveCount(2)
  await page.getByTestId('aiws-map-people').click()
  const list = page.getByTestId('aiws-map-people-panel')
  await expect(list.locator('time')).toHaveCount(2)
  await expect(list).toContainText('暂无公开位置', { timeout: 6000 })
  await expect(pins).toHaveCount(0)
  await expect(page.getByTestId('aiws-map-empty-map')).toBeVisible()
})

test('MP16 a pending request disables the button and a timeout leaves the canvas map usable', async ({ page, api }) => {
  await stubTiles(page)
  const ws = await mapWorkspace(api, `map-timeout ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const view = page.getByTestId('aiws-map-view-map')
  const box = (await view.boundingBox())!
  await page.mouse.click(box.x + box.width / 2, box.y - 20)
  await page.evaluate(() => {
    navigator.geolocation.getCurrentPosition = (_success, failure) => {
      window.addEventListener('location-timeout', () => failure?.({ code: 3 } as GeolocationPositionError), { once: true })
    }
  })
  const button = view.getByTestId('aiws-map-show-location-map')
  await button.click()
  await expect(button).toBeDisabled()
  await expect(button).toHaveAccessibleName('正在定位…')
  await page.getByTestId('aiws-map-day-day-1').click()
  const before = await centerOf(page)
  await page.evaluate(() => window.dispatchEvent(new Event('location-timeout')))
  const error = page.getByTestId('aiws-map-map').getByRole('alert')
  await expect(error).toContainText('定位超时')
  await expect(button).toBeEnabled()
  await error.getByRole('button', { name: '关闭' }).click()
  await expect(error).toHaveCount(0)
  expect(await centerOf(page)).toBe(before)
})

test.describe('on a phone', () => {
  // eslint-disable-next-line @typescript-eslint/no-unused-vars -- the browser comes from the project, the rest is the phone
  const { defaultBrowserType, ...pixel } = devices['Pixel 7']
  test.use(pixel)

  test('MP15 a reader can locate their device on an empty map', async ({ page, context, api }) => {
    await stubTiles(page)
    await context.grantPermissions(['geolocation'])
    await context.setGeolocation({ latitude: -33.8688, longitude: 151.2093 })
    const ws = await mapWorkspace(api, `map-location-reader ${Date.now()}`, 'flow', [])
    await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: '/', allow: ['read'] }] })
    await openWorkspacePage(page, 'tok-bob', ws.workspace_id, 'page')
    const empty = page.getByTestId('aiws-map-empty-map')
    await expect(empty).toBeVisible()
    await page.getByTestId('aiws-map-show-location-map').tap()
    await expect(page.getByTestId('aiws-map-location-map')).toBeInViewport()
    await expect(page.getByTestId('aiws-map-consent')).toBeVisible()
    await page.screenshot({ path: `${SHOTS}/mp15-consent.png` })
    await page.getByRole('button', { name: '公开 24 小时' }).tap()
    await expect(page.getByTestId('aiws-map-person')).toHaveAttribute('data-principal', 'bob')
    await expect(empty).toHaveCount(0)
    expect(await centerOf(page)).toBe('-33.86880,151.20930')
    await expectCreditInCorner(page)
    await page.screenshot({ path: `${SHOTS}/mp15-reader.png` })
    expect(await rows(api, ws.workspace_id)).toHaveLength(0)
  })

  test('MP08 a reader can view and navigate a route in the sheet without editing it', async ({ page, api }) => {
    await stubTiles(page)
    const ws = await mapWorkspace(api, `map-read-routes ${Date.now()}`, 'flow')
    await setRoutes(api, ws)
    await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: '/', allow: ['read'] }] })
    await openWorkspacePage(page, 'tok-bob', ws.workspace_id, 'page')
    await page.getByTestId('aiws-map-route-list-map').tap()
    const list = page.getByTestId('aiws-map-route-rows')
    await expect(list.getByRole('link')).toHaveCount(7)
    await expect(list).toContainText('Bus 5')
    await expect(list).toContainText('2.1 公里 · 约 26 分钟')
    await expect(list.getByRole('button', { name: /添加路线|编辑路线/ })).toHaveCount(0)
    await page.screenshot({ path: `${SHOTS}/mp08-sheet.png` })
  })

  test('MP02 (Pixel 7) a flow page: tap a pin for the place in a sheet; a five-stop day in consecutive links of three stops in between; pinch and drag move the map only', async ({ page, api }) => {
    const tiles = await stubTiles(page)
    const ws = await mapWorkspace(api, `map-phone ${Date.now()}`, 'flow')
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
    await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-phone', 'true')
    const view = page.getByTestId('aiws-map-view-map')
    await view.scrollIntoViewIfNeeded()
    await expect(pin(page, 'hotel')).toBeVisible()
    await expect(page.getByTestId('aiws-map-credit-map').getByRole('link', { name: '© OpenStreetMap contributors' })).toBeInViewport()
    await expect.poll(() => tiles.urls.length).toBeGreaterThan(0)

    // one day; a pin: the place in the bottom sheet, with "Navigate here"
    await page.getByTestId('aiws-map-day-day-1').tap()
    await expect(pin(page, 'inari')).toHaveCount(0)
    await num(page, 'yasaka').tap()
    const sheet = page.getByTestId('aiws-map-popover-map')
    await expect(sheet).toBeVisible()
    await expect(sheet.getByTestId('aiws-map-detail')).toContainText('Yasaka Shrine')
    await expect(sheet.getByTestId('aiws-map-navigate-here')).toHaveAttribute('href', 'https://www.google.com/maps/dir/?api=1&destination=35.0037%2C135.7788')
    const attribution = sheet.getByTestId('aiws-map-credit-map')
    await expect(attribution).toBeInViewport()
    expect((await attribution.boundingBox())!.y).toBeLessThan((await sheet.boundingBox())!.y)
    await page.screenshot({ path: `${SHOTS}/mp02-sheet.png` })
    const fingers = await Fingers.of(page)
    const grip = sheet.getByTestId('aiws-panel-expand')
    const slide = async (dy: number) => {
      const box = (await grip.boundingBox())!
      const point = { x: box.x + box.width / 2, y: box.y + box.height / 2 }
      await fingers.drag(page, [point], [{ ...point, y: point.y + dy }])
    }
    await slide(-90)
    await expect(sheet.getByTestId('aiws-map-overview')).toBeVisible()
    await slide(90)
    await expect(grip).toHaveAttribute('aria-expanded', 'false')
    await slide(90)
    await expect(sheet).toHaveCount(0)
    await expectCreditInCorner(page)

    // day 1 has five stops: from here, three in between and the fourth, then on from the fourth to the fifth
    await page.getByTestId('aiws-map-navigate-day-map').tap()
    const legs = page.getByTestId('aiws-map-legs')
    await expect(legs.locator('a')).toHaveCount(2)
    const first = params((await legs.getByTestId('aiws-map-leg-0').getAttribute('href'))!)
    const second = params((await legs.getByTestId('aiws-map-leg-1').getAttribute('href'))!)
    expect(first).toEqual({ api: '1', origin: null, waypoints: ['34.9858,135.7588', '34.9949,135.785', '34.9982,135.7809'], destination: '35.0037,135.7788' })
    expect(second).toEqual({ api: '1', origin: '35.0037,135.7788', waypoints: [], destination: '35.0049,135.7709' })
    await expect(legs.getByTestId('aiws-map-leg-1')).toContainText('Yasaka Shrine')
    await page.screenshot({ path: `${SHOTS}/mp02-legs.png` })
    await page.getByTestId('aiws-sheet-close').tap()

    // two fingers pinch the map, one finger drags it; the page does not scroll
    const box = (await view.boundingBox())!
    const mid = { x: box.x + box.width / 2, y: box.y + box.height / 2 }
    const scroll = await page.evaluate(() => document.scrollingElement?.scrollTop ?? 0)
    const z0 = await zoomOf(page)
    await fingers.drag(page, [{ x: mid.x - 30, y: mid.y }, { x: mid.x + 30, y: mid.y }], [{ x: mid.x - 90, y: mid.y }, { x: mid.x + 90, y: mid.y }])
    await expect.poll(() => zoomOf(page)).toBeGreaterThan(z0 + 1)
    const c0 = await centerOf(page)
    await fingers.drag(page, [{ x: mid.x, y: mid.y + 60 }], [{ x: mid.x + 80, y: mid.y - 40 }])
    await expect.poll(() => centerOf(page)).not.toBe(c0)
    expect(await page.evaluate(() => document.scrollingElement?.scrollTop ?? 0)).toBe(scroll)
    expect(tiles.urls.every((u) => u.startsWith(TILE_HOST))).toBe(true)
  })

  test('MP04 only a stationary single touch opens the name sheet and adds at the initial touch', async ({ page, api }) => {
    await stubTiles(page)
    const ws = await mapWorkspace(api, `map-hold ${Date.now()}`, 'flow')
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
    const view = page.getByTestId('aiws-map-view-map')
    await view.scrollIntoViewIfNeeded()
    await expect(pin(page, 'hotel')).toBeVisible()
    await page.getByTestId('aiws-map-zoomout-map').tap()
    const box = (await view.boundingBox())!
    const point = { x: Math.round(box.x + box.width * 0.3), y: Math.round(box.y + box.height * 0.35) }
    const other = { x: point.x + 80, y: point.y + 60 }
    const fingers = await Fingers.of(page)
    const title = page.getByTestId('aiws-map-new-title')
    await fingers.down(point)
    await fingers.move(other)
    await page.waitForTimeout(600)
    await fingers.up()
    await expect(title).toHaveCount(0)
    await fingers.down(point, other)
    await page.waitForTimeout(600)
    await fingers.up()
    await expect(title).toHaveCount(0)
    await fingers.down(point)
    await fingers.move({ x: point.x + 4, y: point.y + 3 })
    await expect(title).toBeVisible()
    await fingers.up()
    await expect(page.getByTestId('aiws-map-picking-map')).toHaveCount(0)
    await title.fill('Riverside')
    await page.getByTestId('aiws-map-new-add').tap()
    await expectPlaceAt(page, api, ws.workspace_id, 'Riverside', point)
  })

  test('MP22 a phone can open a new place from the map and add just the name, then set the position', async ({ page, api }) => {
    await stubTiles(page)
    const ws = await mapWorkspace(api, `map-phone-paste ${Date.now()}`, 'flow', [])
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
    await page.getByTestId('aiws-map-add-map').tap()
    await page.getByTestId('aiws-map-paste-map').tap()
    const form = page.getByTestId('aiws-table-record-panel')
    await expect(form.getByTestId('aiws-place-paste')).toBeVisible()
    await form.getByTestId('aiws-record-field-title').getByRole('textbox').fill('只知道店名')
    await form.getByTestId('aiws-table-record-add').tap()
    await page.getByRole('button', { name: '查看地点', exact: true }).tap()
    const [saved] = await rows(api, ws.workspace_id)
    expect(saved.values).toEqual({ title: '只知道店名' })
    await form.getByTestId('aiws-record-point-lon').evaluate(el => {
      const data = new DataTransfer()
      data.setData('text/plain', ' 0， 0 ')
      el.dispatchEvent(new ClipboardEvent('paste', { bubbles: true, cancelable: true, clipboardData: data }))
    })
    await expect(form.getByTestId('aiws-record-point-preview')).toHaveAttribute('data-point', '0.000000,0.000000')
    await form.getByTestId('aiws-record-point-save').tap()
    await expect.poll(() => rows(api, ws.workspace_id)).toMatchObject([{ record_id: saved.record_id, values: { title: '只知道店名', lat: 0, lon: 0 } }])
  })

  test('MP05 a read-only map offers neither shortcut', async ({ page, api }) => {
    await stubTiles(page)
    const ws = await mapWorkspace(api, `map-read ${Date.now()}`, 'flow')
    await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: '/', allow: ['read'] }] })
    await openWorkspacePage(page, 'tok-bob', ws.workspace_id, 'page')
    const view = page.getByTestId('aiws-map-view-map')
    await view.scrollIntoViewIfNeeded()
    await expect(pin(page, 'hotel')).toBeVisible()
    await expect(page.getByTestId('aiws-map-add-map')).toHaveCount(0)
    await expect(page.getByTestId('aiws-map-paste-map')).toHaveCount(0)
    const box = (await view.boundingBox())!
    const point = { x: box.x + 55, y: box.y + 80 }
    const fingers = await Fingers.of(page)
    await fingers.down(point)
    await page.waitForTimeout(600)
    await fingers.up()
    await expect(page.getByTestId('aiws-map-popover-map')).toHaveCount(0)
    await page.mouse.click(point.x, point.y, { button: 'right' })
    await expect(page.getByTestId('aiws-map-popover-map')).toHaveCount(0)
  })
})

test('B12 Table, detail and label navigate by place, without retaining a revoked destination', async ({ api, page }) => {
  const ws = await mapWorkspace(api, 'place references ' + Date.now(), 'flow')
  const records = ['hotel', 'tea'].map((record_id) => ({
    record_id, values: { title: record_id, stop: { entity_id: 'places', version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id } }, status: 'ready' },
  }))
  const added = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'visits', type_id: 'buckyos.table-source', parent_id: 'page-content', order_key: 'c', name: 'Visits',
      payload: { title_field_id: 'title', fields: [
        { field_id: 'title', name: 'Visit', type: 'text' },
        { field_id: 'stop', name: 'Destination', type: 'object_ref', ref_purpose: 'record', ref_table: 'places', nullable: true },
        { field_id: 'status', name: 'Status', type: 'select', nullable: true, options: [{ option_id: 'ready', label: 'Ready', color: 'green', icon: 'check' }] },
      ] } },
    { op: 'table.insert_records', source_id: 'visits', records },
    { op: 'entity.create', entity_id: 'stops', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'a',
      payload: { view: { type: 'table' }, source_ref: { entity_id: 'visits' }, config: { travel_mode: 'walking' } } },
    { op: 'entity.create', entity_id: 'meeting', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'aa',
      payload: { view: { type: 'label' }, source_ref: { entity_id: 'visits' }, config: { field_id: 'stop', record_id: 'tea', travel_mode: 'transit' } } },
  ])
  expect(added.status, JSON.stringify(added)).toBe('accepted')
  const acl = (change: Json) => api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', ...change }] })
  await acl({ resource: '/', allow: ['read', 'update'] })
  await stubTiles(page)
  await openWorkspacePage(page, 'tok-bob', ws.workspace_id, 'page')
  const table = page.getByTestId('aiws-table-stops')
  const label = page.getByTestId('aiws-label-meeting')
  const hotel = table.getByTestId('aiws-cell-hotel-stop')
  await expect(hotel).toContainText('Hotel Granvia')
  await expect(hotel.getByTestId('aiws-place-link')).toHaveAttribute('href', /destination=34.9858%2C135.7588&travelmode=walking/)
  await expect(table.getByTestId('aiws-cell-tea-stop').getByTestId('aiws-place-link')).toHaveAttribute('href', /destination=Higashiyama%2C\+Kyoto&travelmode=walking/)
  await expect(table.getByTestId('aiws-cell-hotel-status').locator('[data-icon=check]')).toBeVisible()
  await expect(label).toContainText('Tea ceremony')
  await expect(label.getByTestId('aiws-place-link')).toHaveAttribute('href', /travelmode=transit/)
  await table.getByTestId('aiws-cell-hotel-title').hover()
  await table.getByTestId('aiws-row-handle-hotel').click()
  await page.getByTestId('aiws-row-menu-hotel').click()
  await page.getByTestId('aiws-ctl-menu-open-record').click()
  const panel = page.getByTestId('aiws-table-record-panel')
  await expect(panel.getByTestId('aiws-place-link')).toHaveAttribute('href', /travelmode=walking/)
  await expect(panel.locator('[data-icon=check]')).toBeVisible()
  await page.getByTestId('aiws-table-record-close').click()
  await acl({ resource: 'places', deny: ['read'] })
  await expect(hotel).toBeVisible()
  await expect(table.getByTestId('aiws-place-link')).toHaveCount(0)
  await expect(hotel).not.toContainText('Hotel Granvia')
  await expect(label).not.toContainText('Tea ceremony')
  await expect(label.getByTestId('aiws-place-link')).toHaveCount(0)
})

offlineTest('MP19 a visit walk prepares once, ignores stale responses and reloads long geometry from workspace storage', async ({ page, api, net, context }) => {
  await stubTiles(page)
  const requests: number[][][] = []
  let release = () => {}
  const slow = new Promise<void>(resolve => { release = resolve })
  await context.route('**/route/v1/foot/**', async route => {
    const stops = new URL(route.request().url()).pathname.split('/').pop()!.split(';').map(p => p.split(',').map(Number))
    requests.push(stops)
    if (requests.length === 1) await slow
    if (requests.length === 2) { await route.abort('timedout'); return }
    const coordinates = requests.length === 3 ? [stops[0], ...Array.from({ length: 710 }, (_, i) => [135.76 + i / 50000, 34.99 + i / 50000]), ...stops.slice(1)] : stops
    await route.fulfill({ json: { code: 'Ok', routes: [{ distance: 650, duration: 470, geometry: { type: 'LineString', coordinates } }] } })
  })
  const ws = await api.freeCanvas(ALICE, 'visit map ' + Date.now())
  const ref = (record_id: string) => ({ entity_id: 'places', version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id } })
  const stop_fields = { view_order: true, title: 'title', date: 'day', kind: 'type', segment_kind: 'leg', origin: 'from', destination: 'to', duration_min: 'minutes',
    method: 'mode', exit_lat: 'north', exit_lon: 'east', path: 'via', walk: 'result', walk_asset: 'geometry', prepare_walks: 'Prepare', default_color: '#155577' }
  const source = (entity_id: string, fields: unknown[], order_key: string) => ({
    op: 'entity.create', type_id: 'buckyos.table-source', entity_id, order_key, parent_id: 'free-content',
    payload: { title_field_id: 'title', fields },
  })
  const fields = (type: string, ...ids: string[]) => ids.map(field_id => ({ field_id, name: field_id, type, nullable: true }))
  const setup = await api.commit(ALICE, ws, [
    { ...source('places', [...FIELDS.map(f => f.options ? { ...f, options: f.options.map(o => ({ ...o, color: '#8a3818' })) } : f),
      ...fields('number', 'north', 'east')], 'a'), schema_id: 'buckyos.place@1' },
    source('agenda', [...fields('text', 'title', 'type', 'mode', 'day'), ...fields('json', 'result', 'via'), ...fields('number', 'minutes'),
      ...fields('object_ref', 'from', 'to').map(f => ({ ...f, ref_table: 'places', ref_purpose: 'record' })),
      { ...fields('object_ref', 'geometry')[0], target_types: ['buckyos.asset-ref'] }], 'b'),
    { op: 'table.insert_records', source_id: 'places', records: [
      { record_id: 'room', values: { title: 'Room', category: 'lodging', lat: 34.985, lon: 135.758, north: 34.99, east: 135.76 } },
      { record_id: 'venue', values: { title: 'Hall', lat: 35.01, lon: 135.78, north: 35.02, east: 135.79 } },
    ] },
    { op: 'table.insert_records', source_id: 'agenda', records: [{ record_id: 'transfer', values: {
      title: 'Meet', day: '2027-03-17', type: 'leg', from: ref('room'), to: ref('venue'), minutes: 35, mode: 'walking', via: [{ lat: 35, lon: 135.77 }],
    } }] },
    { op: 'entity.create', entity_id: 'agenda-cards', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 940, y: 20, w: 350, h: 520 },
      payload: { view: { type: 'table' }, source_ref: { entity_id: 'agenda' }, bindings: { places: { entity_id: 'places' } },
        fields: [{ field_id: 'title' }, { field_id: 'day' }], config: { layout: 'cards', stop_fields, card: { mode: 'timeline', title: 'title', date: 'day' } } } },
    { op: 'entity.create', entity_id: 'map', type_id: 'buckyos.container', parent_id: 'free', order_key: 'b', placement: { x: 20, y: 20, w: 900, h: 620 },
      payload: { kind: 'map', layout: { mode: 'data' }, bindings: { places: [{ entity_id: 'places' }],
        stops: { entity_id: 'agenda', selector: { kind: 'table_view', cell_id: 'agenda-cards' } } }, config: { stop_fields } } },
  ])
  expect(setup.status, JSON.stringify(setup)).toBe('accepted')
  const head = await api.headSeq(ALICE, ws.workspace_id)
  const row = async () => (await api.table(ALICE, ws.workspace_id, { source_id: 'agenda' })).rows[0].values
  const moveExit = async (value: number) => {
    const room = (await api.table(ALICE, ws.workspace_id, { source_id: 'places' })).rows.find(r => r.record_id === 'room')!
    const moved = await api.commit(ALICE, ws, [{ op: 'table.set_values', source_id: 'places', values: [
      { record_id: 'room', field_id: 'north', value, expect: { rev: room.revs.north } },
    ] }])
    expect(moved.status).toBe('accepted')
  }
  await openDesktop(page, net, ALICE)
  await openCard(page, ws.workspace_id)
  const total = page.getByTestId('aiws-map-walk-total')
  const prepare = page.getByTestId('aiws-prepare-walks-map')
  const arrow = page.getByTestId('aiws-map-arrow-transfer')
  const card = page.getByTestId('aiws-table-card')
  const activate = async (page: Page) => {
    const head = (await page.getByTestId('aiws-map-head-map').boundingBox())!
    await page.mouse.click(head.x + head.width / 2, head.y + head.height / 2)
    await expect(page.getByTestId('aiws-data-body-map')).toHaveAttribute('data-active', 'true')
  }
  await expect(total).toContainText('步行路线待规划')
  await expect(pin(page, 'room').locator('path')).toHaveCSS('fill', 'rgb(138, 56, 24)')
  await expect(card).toContainText('Room → Hall')
  await expect(card.getByTestId('aiws-card-route')).toContainText('步行路线待规划')
  expect(requests).toEqual([])
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head)
  await expect(arrow).toHaveCount(0)
  await activate(page)
  await expect(prepare).toBeEnabled()
  await prepare.click()
  await expect.poll(() => requests.length).toBe(1)
  expect(requests[0]).toEqual([[135.76, 34.99], [135.77, 35], [135.78, 35.01]])
  await moveExit(34.991)
  await expect(prepare).toBeEnabled()
  release()
  await prepare.click()
  await expect(total).toContainText('重新规划步行路线')
  expect((await row()).result).toBeUndefined()
  await prepare.click()
  await expect(total).toContainText('650 米 · 约 8 分钟')
  await expect(arrow).toHaveCSS('color', 'rgb(21, 85, 119)')
  const direction = await arrow.evaluate(button => {
    const m = new DOMMatrix(getComputedStyle(button).transform)
    return [Math.sign(m.a), Math.sign(m.b)]
  })
  expect(direction).toEqual([1, -1])
  await expect(card).toContainText('35 分钟')
  await expect(card.getByTestId('aiws-card-route')).toContainText('650 米 · 约 8 分钟')
  await arrow.click()
  await expect(card).toHaveAttribute('data-current-stop', 'true')
  const saved = await row()
  expect(saved.minutes).toBe(35)
  expect(saved.result).toMatchObject({ metres: 650, seconds: 470 })
  expect(saved.result).not.toHaveProperty('points')
  expect(saved.geometry).toHaveProperty('entity_id')
  await prepareOffline(page, net, ALICE, ws.workspace_id)
  await serviceWorkerReady(page)
  await expect(total).toContainText('650 米 · 约 8 分钟')
  await net.down()
  await context.setOffline(true)
  await page.close()
  const cold = await context.newPage()
  await openDesktop(cold, net, ALICE)
  await openCard(cold, ws.workspace_id)
  await expect(cold.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'replica')
  await expect(cold.getByTestId('aiws-card-route')).toContainText('650 米 · 约 8 分钟')
  await activate(cold)
  await expect(cold.getByTestId('aiws-map-arrow-transfer')).toBeVisible()
  expect(requests).toHaveLength(3)
  await net.up()
  await context.setOffline(false)
  await moveExit(34.992)
  await expect(cold.getByTestId('aiws-map-arrow-transfer')).toHaveCount(0)
  await expect(cold.getByTestId('aiws-map-walk-total')).toContainText('步行路线待规划')
  await expect(cold.getByTestId('aiws-card-route')).toContainText('步行路线待规划')
  expect(requests).toHaveLength(3)
  await cold.getByTestId('aiws-prepare-walks-map').click()
  await expect(cold.getByTestId('aiws-map-walk-total')).toContainText('650 米 · 约 8 分钟')
  await expect.poll(async () => (await row()).result).toMatchObject({ points: [
    { lat: 34.992, lon: 135.76 }, { lat: 35, lon: 135.77 }, { lat: 35.01, lon: 135.78 },
  ] })
  expect((await row()).geometry).toBeUndefined()
  expect(requests).toHaveLength(4)
})

test('MP20 overlapping places use both IDs for keyboard selection, links, discussions and edits', async ({ page, api }) => {
  await stubTiles(page)
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.addInitScript(() => {
    Object.defineProperty(navigator, 'share', { configurable: true, value: async (data: ShareData) => { document.documentElement.dataset.shared = JSON.stringify(data) } })
  })
  const locations = PLACES.slice(0, 3).map((p, i) => ({ ...p, values: { ...p.values, title: '清水寺参道东侧入口与游客服务中心 ' + i, lat: 35, lon: i === 2 ? 135.00045 : 135 } }))
  const ws = await mapWorkspace(api, '重叠地点', 'free', locations)
  const added = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'second', type_id: 'buckyos.table-source', schema_id: 'buckyos.place@1', parent_id: 'free-content', order_key: 'b', name: '第二张表',
      payload: { title_field_id: 'title', fields: FIELDS } },
    { op: 'table.insert_records', source_id: 'second', records: [{ record_id: 'hotel', values: { title: '另一个入口', note: '二号入口', lat: 35, lon: 135 } }] },
    { op: 'entity.set_props', entity_id: 'map', key: 'bindings', props: { places: [{ entity_id: 'places' }, { entity_id: 'second' }] } },
  ])
  expect(added.status, JSON.stringify(added)).toBe('accepted')
  await openCanvas(page, ALICE, ws.workspace_id)
  const headBox = (await page.getByTestId('aiws-map-head-map').boundingBox())!
  await page.mouse.click(headBox.x + headBox.width / 2, headBox.y + headBox.height / 2)
  await pin(page, 'hotel').getByRole('button').press('Enter')
  const panel = page.getByTestId('aiws-map-popover-map')
  const detail = panel.getByTestId('aiws-map-detail')
  const tabs = panel.getByRole('tablist', { name: '切换地点' })
  await expect(tabs.getByRole('tab')).toHaveCount(4)
  await expect(panel.getByTestId('aiws-panel-expand')).toBeFocused()
  await expect(detail).toHaveAttribute('data-table-id', 'places')
  await expect(panel.getByTestId('aiws-map-action-set')).toHaveCount(0)
  await expect(detail.getByTestId('aiws-map-place-photos')).toHaveCount(0)
  const zoom = await zoomOf(page)
  const center = await centerOf(page)
  const head = await api.headSeq(ALICE, ws.workspace_id)
  await panel.getByTestId('aiws-panel-expand').click()
  await tabs.getByTestId('aiws-map-place-places/hotel').press('End')
  await expect(detail).toHaveAttribute('data-table-id', 'second')
  await expect(detail).toHaveAttribute('data-record-id', 'hotel')
  await expect(detail.getByRole('tabpanel')).toContainText('二号入口')
  await panel.getByTestId('aiws-map-detail-link').click()
  const shared = JSON.parse((await page.locator('html').getAttribute('data-shared'))!)
  expect(shared.title).toBe('另一个入口')
  expect(Object.fromEntries(new URL(shared.url).searchParams)).toMatchObject({ record: 'hotel', occ: 'place:second', block: 'map' })
  await page.evaluate(() => {
    Object.defineProperty(navigator, 'share', { value: undefined })
    Object.defineProperty(navigator, 'clipboard', { value: {
      writeText: async (url: string) => { document.documentElement.dataset.copied = url },
    } })
  })
  await panel.getByTestId('aiws-map-detail-link').click()
  await expect(page.locator('html')).toHaveAttribute('data-copied', shared.url)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head)
  await detail.getByTestId('aiws-map-discussion').click()
  await detail.locator('textarea').fill('请到二号入口集合')
  await detail.getByTestId('aiws-annotation-save').click()
  await detail.locator('.aiws-record-discussions').getByText('请到二号入口集合').click()
  const thread = page.getByTestId('aiws-discussion')
  await thread.locator('textarea').fill('收到')
  await thread.getByTestId('aiws-annotation-save').click()
  await expect(thread.getByRole('log')).toContainText('收到')
  await page.keyboard.press('Escape')
  await expect(thread).toHaveCount(0)
  await expect(detail.locator('.aiws-record-discussions')).toContainText('请到二号入口集合')
  await page.keyboard.press('Escape')
  await expect(detail.getByTestId('aiws-map-discussion')).toContainText('1 条讨论')
  await tabs.getByTestId('aiws-map-place-places/hotel').click()
  await expect(detail.getByTestId('aiws-map-discussion')).not.toContainText('二号入口')
  await expect(panel.getByTestId('aiws-map-overview')).toBeVisible()
  expect(await zoomOf(page)).toBe(zoom)
  expect(await centerOf(page)).toBe(center)
  await tabs.getByTestId('aiws-map-place-second/hotel').click()
  await panel.getByTestId('aiws-map-tab-edit').click()
  await panel.getByTestId('aiws-map-detail-edit').click()
  await expect(panel.getByLabel('Note', { exact: true })).toHaveValue('二号入口')
  await page.keyboard.press('Escape')
  await expect(panel.getByTestId('aiws-map-edit-description')).toHaveValue('二号入口')
  await page.keyboard.press('Escape')
  await page.keyboard.press('Escape')
  await expect(panel).toHaveCount(0)
  await page.getByTestId('aiws-map-zoomin-map').click()
  await pin(page, 'hotel').getByRole('button').press('Enter')
  await expect(tabs.getByRole('tab')).toHaveCount(3)
  await expect(detail).toHaveAttribute('data-table-id', 'places')
  await expect(tabs.getByTestId('aiws-map-place-places/ninenzaka')).toHaveCount(0)
  await page.goto(shared.url)
  await expect(detail).toHaveAttribute('data-table-id', 'second')
  await expect(detail).toHaveAttribute('data-record-id', 'hotel')
})
