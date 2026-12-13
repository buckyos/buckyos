/* The official map control (notepads/site-group-trip-story-todo.md T18–T20): a standard place table (`buckyos.place@1`)
 * shown as pins on OpenStreetMap tiles — numbered in each day's order, a line joining a day's places, one day at a time —
 * the credit always at the bottom right, tapping a pin for the place and "Navigate here", "Navigate in order" for a day
 * (Google Maps; a phone's links take at most three stops in between, so a longer day comes in consecutive links), placing
 * a point to locate a place or add one, and moving the map by drag, wheel, buttons and pinch without moving the canvas.
 * The tiles never leave the test: every request to the tile server is answered with a small stub image and counted. */

import { deflateSync } from 'node:zlib'
import { devices, type Page } from '@playwright/test'
import { Fingers } from './touchFingers'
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
async function stubTiles(page: Page): Promise<{ urls: string[]; referrers: (string | undefined)[] }> {
  const seen = { urls: [] as string[], referrers: [] as (string | undefined)[] }
  await page.context().route(/^https:\/\/[^/]*tile\.openstreetmap\.org\//, async (route) => {
    seen.urls.push(route.request().url())
    seen.referrers.push(await route.request().headerValue('referer') ?? undefined)
    await route.fulfill({ status: 200, contentType: 'image/png', body: TILE, headers: { 'cache-control': 'max-age=604800' } })
  })
  return seen
}

/** A workspace with the place table and a map on a free canvas (`free`), or on a flow page (`page`). */
async function mapWorkspace(api: Api, title: string, surface: 'free' | 'flow' = 'free') {
  const ws = surface === 'free' ? await api.freeCanvas(ALICE, title) : await api.rpc(ALICE, 'ws.create', { title }) as { workspace_id: string; epoch: string }
  const folder = surface === 'free' ? 'free-content' : 'page-content'
  const ops: Json[] = surface === 'free' ? [] : [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: 'Trip' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', payload: { kind: 'surface', layout: { mode: 'flow' }, title: 'Trip', content_folder_id: 'page-content' } },
  ]
  ops.push(
    { op: 'entity.create', entity_id: 'places', type_id: 'buckyos.table-source', schema_id: 'buckyos.place@1', parent_id: folder, order_key: 'a', name: 'Places', payload: { title_field_id: 'title', fields: FIELDS } },
    surface === 'free'
      ? { op: 'entity.create', entity_id: 'map', type_id: 'buckyos.container', parent_id: 'free', order_key: 'b', placement: { x: 20, y: 20, w: 900, h: 620 },
        payload: { kind: 'map', layout: { mode: 'data' }, title: 'Kyoto', bindings: { places: [{ entity_id: 'places' }] } } }
      : { op: 'entity.create', entity_id: 'map', type_id: 'buckyos.container', parent_id: 'page', order_key: 'b',
        payload: { kind: 'map', layout: { mode: 'data' }, title: 'Kyoto', bindings: { places: [{ entity_id: 'places' }] } } },
    { op: 'table.insert_records', source_id: 'places', records: PLACES },
  )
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
  await expect(popover.getByTestId('aiws-map-detail')).toContainText('Sight')
  await expect(popover.getByTestId('aiws-map-detail-when')).toContainText('第 1 天')
  await expect(popover.getByTestId('aiws-map-navigate-here')).toHaveAttribute('href', 'https://www.google.com/maps/dir/?api=1&destination=34.9949%2C135.785')
  await expect(popover.getByTestId('aiws-map-navigate-here')).toHaveAttribute('target', '_blank')
  await expectCreditInCorner(page)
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
  await page.getByTestId('aiws-map-detail-edit').click()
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
})

const ROUTES = [
  { from: 'hotel', to: 'kiyomizu', mode: 'transit', segments: [
    { mode: 'walking', to: { title: 'Central', lat: 34.9902, lon: 135.761 }, path: [{ lat: 34.989, lon: 135.7588 }] },
    { mode: 'transit', line: 'Bus 5', to: { title: 'East Gate', lat: 34.995, lon: 135.778 } },
    { mode: 'walking' },
  ] },
  { from: 'kiyomizu', to: 'ninenzaka', mode: 'walking' },
  { from: 'ninenzaka', to: 'yasaka', mode: 'driving' },
  { from: 'inari', to: 'tea', mode: 'bicycling' },
]

async function setRoutes(api: Api, ws: { workspace_id: string; epoch: string }) {
  const result = await api.commit(ALICE, ws, [{ op: 'entity.set_props', entity_id: 'map', key: 'config', props: { routes: ROUTES }, expect: { routes: 0 } }])
  expect(result.status, JSON.stringify(result)).toBe('accepted')
}

test('MP06 routes follow day filters, transfers join arcs to dashed walks, navigation starts at the chosen place', async ({ page, api }) => {
  await stubTiles(page)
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
  expect(before!.split(' ')).toHaveLength(3)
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

test.describe('on a phone', () => {
  // eslint-disable-next-line @typescript-eslint/no-unused-vars -- the browser comes from the project, the rest is the phone
  const { defaultBrowserType, ...pixel } = devices['Pixel 7']
  test.use(pixel)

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
    await page.screenshot({ path: `${SHOTS}/mp02-sheet.png` })
    await page.getByTestId('aiws-sheet-close').tap()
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
    const fingers = await Fingers.of(page)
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

  test('MP05 a read-only map offers neither shortcut', async ({ page, api }) => {
    await stubTiles(page)
    const ws = await mapWorkspace(api, `map-read ${Date.now()}`, 'flow')
    await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: '/', allow: ['read'] }] })
    await openWorkspacePage(page, 'tok-bob', ws.workspace_id, 'page')
    const view = page.getByTestId('aiws-map-view-map')
    await view.scrollIntoViewIfNeeded()
    await expect(pin(page, 'hotel')).toBeVisible()
    await expect(page.getByTestId('aiws-map-add-map')).toHaveCount(0)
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
