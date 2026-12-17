/* What the user shares with BuckyOS from another App of the device, received by a Workspace (`config.share_targets`): the
 * client hands the page a share over App Frame; a table's entry fills in one row to check, a directory's uploads the
 * files. */

import type { Page } from '@playwright/test'
import { openedInClient, sendShare, shareResults } from '../e2e/fixtures/clientShare'
import { asUser, expect, mainMenu, openWorkspacePage, test, type Api } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'
const PLACE = 'https://ndn.buckyos.org/schemas/place/v0.json'
const MAPS = 'https://maps.app.goo.gl/EaNSGkeKnWhrnVNt8'
type Json = Record<string, unknown>

const PLACE_FIELDS = [
  { field_id: 'title', name: 'Name', type: 'text', required: true },
  { field_id: 'address', name: 'Address', type: 'text', nullable: true },
  { field_id: 'lat', name: 'Latitude', type: 'number', nullable: true },
  { field_id: 'lon', name: 'Longitude', type: 'number', nullable: true },
  { field_id: 'category', name: 'Category', type: 'select', nullable: true, options: ['sight', 'food', 'lodging', 'transport', 'shop', 'other'].map((id) => ({ option_id: id, label: id })) },
  { field_id: 'day', name: 'Day', type: 'number', nullable: true },
  { field_id: 'date', name: 'Date', type: 'date', nullable: true },
  { field_id: 'order', name: 'Order', type: 'text', nullable: true },
  { field_id: 'note', name: 'Note', type: 'text', nullable: true },
  { field_id: 'url', name: 'Link', type: 'text', nullable: true },
  { field_id: 'ext', name: 'Extension', type: 'json', nullable: true },
]
const PLACE_TARGET = { id: 'place', title: '加到地点', selectors: [{ schema: PLACE }], to: 'table', target: { entity_id: 'places' },
  fields: { title: '/data/value/name', address: '/data/value/address', lat: '/data/value/geo/lat', lon: '/data/value/geo/lon', url: '/url' } }
const PHOTO_TARGET = { id: 'photos', title: '传到照片', selectors: [{ mime: ['image/*', 'video/*'] }], to: 'directory', target: { entity_id: 'photos' } }

async function workspace(api: Api, title: string, targets: unknown[]) {
  const ws = await api.rpc(ALICE, 'ws.create', { title }) as { workspace_id: string; epoch: string }
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'places', type_id: 'buckyos.table-source', schema_id: 'buckyos.place@1', parent_id: 'data', order_key: 'a', name: 'Places', payload: { title_field_id: 'title', fields: PLACE_FIELDS } },
    { op: 'entity.create', entity_id: 'reading', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'b', name: '资料', payload: { title_field_id: 'f1', fields: [
      { field_id: 'f1', name: '名称', type: 'text', required: true }, { field_id: 'f2', name: '网址', type: 'text', nullable: true }, { field_id: 'f3', name: '数量', type: 'number', nullable: true }] } },
    { op: 'entity.create', entity_id: 'photos', type_id: 'buckyos.dir', parent_id: 'data', order_key: 'c', name: '照片', payload: { members: {} } },
    { op: 'entity.set_props', entity_id: 'root', key: 'config', props: { share_targets: targets } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return ws
}

const rows = async (api: Api, id: string, source: string) => ((await api.table(ALICE, id, { source_id: source, limit: 100 })).rows as { record_id: string; values: Json }[]).map((row) => row.values)

const place = (requestId: string, data: Json = {}, url = MAPS) => ({ requestId, handlerId: 'place', items: [{ kind: 'link', url, title: 'Machu Picchu', data: { schema: PLACE, value: { name: 'Machu Picchu', address: 'Aguas Calientes, Peru', ...data } } }] })

/** What the service finds behind a short link, without asking Google. */
async function resolveTo(page: Page, geo: { lat: number; lon: number } | null, wait?: Promise<void>) {
  await page.route('**/kapi/aiworkspace', async (route) => {
    const body = route.request().postDataJSON() as { method?: string; sys?: [number, string] } | null
    if (body?.method !== 'map.resolve_link') { await route.fallback(); return }
    await wait
    await route.fulfill({ json: { result: { ok: true, geo }, sys: [body.sys?.[0] ?? 0] } })
  })
}

test('a place fills in a row with the position its link names; nothing is written before it is added; the same link is found again', async ({ page, api }) => {
  const ws = await workspace(api, `share place ${Date.now()}`, [PLACE_TARGET])
  await resolveTo(page, { lat: -13.165, lon: -72.549 })
  await openedInClient(page, place('share-place-1'))
  await openWorkspacePage(page, ALICE, ws.workspace_id)
  const card = page.getByTestId('aiws-share-row')
  await expect(card).toContainText('加到地点 · Places')
  await expect(card.getByTestId('aiws-record-field-title').getByRole('textbox')).toHaveValue('Machu Picchu')
  await expect(card.getByTestId('aiws-record-field-address').getByRole('textbox')).toHaveValue('Aguas Calientes, Peru')
  await expect(card.getByTestId('aiws-record-point-lat')).toHaveValue('-13.165')
  await expect(card.getByTestId('aiws-record-field-day')).toHaveCount(0)
  expect(await rows(api, ws.workspace_id, 'places')).toEqual([])
  expect(await shareResults(page)).toEqual([])

  await card.getByTestId('aiws-record-field-title').getByRole('textbox').fill('马丘比丘')
  await card.getByTestId('aiws-share-add').click()
  await expect(card).toHaveCount(0)
  expect(await rows(api, ws.workspace_id, 'places')).toEqual([{ title: '马丘比丘', address: 'Aguas Calientes, Peru', lat: -13.165, lon: -72.549, url: MAPS }])
  await expect.poll(() => shareResults(page)).toEqual([{ requestId: 'share-place-1', status: 'done' }])

  // the window is open already: the same link again
  await sendShare(page, place('share-place-2'))
  await expect(card.getByTestId('aiws-share-existing')).toContainText('马丘比丘')
  await card.getByTestId('aiws-share-open-existing').click()
  await expect(card).toHaveCount(0)
  await expect(page.getByTestId('aiws-table-record-panel')).toContainText('马丘比丘')
  expect(await rows(api, ws.workspace_id, 'places')).toHaveLength(1)
  await expect.poll(() => shareResults(page)).toEqual([{ requestId: 'share-place-1', status: 'done' }, { requestId: 'share-place-2', status: 'canceled' }])
})

test('a place is added without waiting for its position, which follows; one that has none is added as it is', async ({ page, api }) => {
  const ws = await workspace(api, `share late ${Date.now()}`, [PLACE_TARGET])
  let answer = () => {}
  await resolveTo(page, { lat: 35.0037, lon: 135.7788 }, new Promise<void>((resolve) => { answer = resolve }))
  await openedInClient(page, place('share-late-1'))
  await openWorkspacePage(page, ALICE, ws.workspace_id)
  const card = page.getByTestId('aiws-share-row')
  await expect(card.getByTestId('aiws-share-point')).toContainText('正在查找位置')
  await card.getByTestId('aiws-share-add').click()
  await expect(card).toHaveCount(0)
  expect(await rows(api, ws.workspace_id, 'places')).toEqual([{ title: 'Machu Picchu', address: 'Aguas Calientes, Peru', url: MAPS }])
  answer()
  await expect.poll(async () => (await rows(api, ws.workspace_id, 'places'))[0].lat).toBe(35.0037)

  await page.unroute('**/kapi/aiworkspace')
  await resolveTo(page, null)
  await sendShare(page, place('share-late-2', {}, 'https://maps.app.goo.gl/other'))
  await expect(card.getByTestId('aiws-share-point')).toContainText('没有写明位置')
  await card.getByTestId('aiws-share-add').click()
  await expect.poll(async () => (await rows(api, ws.workspace_id, 'places')).length).toBe(2)
})

test('files go into the directory through its upload queue, and the share is done when they are there', async ({ page, api }) => {
  const ws = await workspace(api, `share photos ${Date.now()}`, [PHOTO_TARGET])
  const prefix = `/.buckyos/share/${'r'.repeat(22)}`
  await page.route(`**${prefix}/*`, (route) => route.fulfill({ contentType: 'image/png', body: Buffer.from(`picture ${route.request().url().slice(-1)}`) }))
  const items = ['a.png', 'b.png'].map((name, index) => ({ kind: 'file', name, mime: 'image/png', size: 9, url: `${prefix}/${index}` }))
  await openedInClient(page, { requestId: 'share-photos-1', handlerId: 'photos', items })
  await openWorkspacePage(page, ALICE, ws.workspace_id)
  const card = page.getByTestId('aiws-share-files')
  await expect(card).toContainText('a.png')
  await expect(card).toContainText('b.png')
  expect(await shareResults(page)).toEqual([])
  await card.getByTestId('aiws-share-upload').click()
  await expect(card).toHaveCount(0)
  await expect.poll(() => shareResults(page)).toEqual([{ requestId: 'share-photos-1', status: 'done' }])
  const members = (await api.rpc(ALICE, 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'photos' })).content.payload.members as Json
  expect(Object.keys(members).sort()).toEqual(['a.png', 'b.png'])

  // the client no longer has the files
  await page.unroute(`**${prefix}/*`)
  await page.route(`**${prefix}/*`, (route) => route.fulfill({ status: 404 }))
  await sendShare(page, { requestId: 'share-photos-2', handlerId: 'photos', items })
  await card.getByTestId('aiws-share-upload').click()
  await expect(card.getByTestId('aiws-share-error')).toContainText('重新分享')
  await card.getByTestId('aiws-share-close').click()
  await expect.poll(async () => (await shareResults(page)).at(-1)).toEqual({ requestId: 'share-photos-2', status: 'canceled' })
})

test('an entry that is gone, or whose table the user cannot add to, says so and writes nothing', async ({ page, api }) => {
  const ws = await workspace(api, `share refused ${Date.now()}`, [PLACE_TARGET])
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: '/', allow: ['read', 'comment'] }] })
  await openedInClient(page, place('share-bob-1'))
  await openWorkspacePage(page, BOB, ws.workspace_id)
  const problem = page.getByTestId('aiws-share-problem')
  await expect(problem).toContainText('你现在不能往「Places」里添加')
  await problem.getByTestId('aiws-share-close').click()
  await expect.poll(() => shareResults(page)).toEqual([{ requestId: 'share-bob-1', status: 'canceled' }])

  await sendShare(page, { ...place('share-bob-2'), handlerId: 'removed' })
  await expect(problem).toContainText('不再这样接收分享')
  await problem.getByTestId('aiws-share-close').click()
  expect(await rows(api, ws.workspace_id, 'places')).toEqual([])
})

test('接收分享…: a manager registers a table for links without code, renames and removes it; others read it', async ({ page, api }) => {
  const ws = await workspace(api, `share settings ${Date.now()}`, [])
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: '/', allow: ['read', 'comment'] }] })
  const listed = async (token = ALICE) => ((await api.rpc(token, 'ws.list', {})).workspaces as { workspace_id: string; share_targets?: Json[] }[]).find((item) => item.workspace_id === ws.workspace_id)!.share_targets ?? []
  await openedInClient(page)
  await openWorkspacePage(page, ALICE, ws.workspace_id)
  const openSettings = () => mainMenu(page, 'aiws-menu-workspace', 'aiws-menu-share-targets')
  await openSettings()
  const dialog = page.getByTestId('aiws-share-targets')
  await expect(dialog.getByTestId('aiws-share-targets-empty')).toBeVisible()
  await dialog.getByTestId('aiws-share-target-add').click()
  await dialog.getByTestId('aiws-share-into').selectOption({ label: '资料' })
  await expect(dialog.getByTestId('aiws-share-part-title')).toHaveValue('f1')
  await expect(dialog.getByTestId('aiws-share-part-url')).toHaveValue('f2')
  await expect(dialog.getByTestId('aiws-share-name')).toHaveValue('加到资料')
  await dialog.getByTestId('aiws-share-target-save').click()
  const entry = dialog.getByTestId('aiws-share-target')
  await expect(entry).toContainText('链接 → 资料')
  const [registered] = await listed()
  expect(registered).toMatchObject({ title: '加到资料', selectors: [{ mime: 'text/uri-list' }], to: 'table', target: { entity_id: 'reading' }, fields: { f1: '/title', f2: '/url' } })
  expect(await listed(BOB)).toEqual([])

  await entry.getByRole('textbox').fill('存到资料')
  await entry.getByRole('textbox').press('Enter')
  await expect.poll(async () => (await listed())[0]?.title).toBe('存到资料')
  await dialog.getByRole('button', { name: '关闭' }).last().click()

  // what Chrome shares becomes a row
  await sendShare(page, { requestId: 'share-link-1', handlerId: registered.id as string, items: [{ kind: 'link', url: 'https://example.com/a', title: '一篇文章' }] })
  await page.getByTestId('aiws-share-row').getByTestId('aiws-share-add').click()
  await expect.poll(() => rows(api, ws.workspace_id, 'reading')).toEqual([{ f1: '一篇文章', f2: 'https://example.com/a' }])

  await openSettings()
  await entry.getByTestId('aiws-share-target-remove').click()
  await expect(entry).toHaveCount(0)
  expect(await listed()).toEqual([])

  await asUser(page, BOB)
  await page.reload()
  await openSettings()
  await expect(dialog.getByTestId('aiws-share-targets-reason')).toBeVisible()
  await expect(dialog.getByTestId('aiws-share-target-add')).toBeDisabled()
})

test('files shared with AI Workspace itself are imported into the canvas the user picks', async ({ page, api }) => {
  const title = `share import ${Date.now()}`
  const ws = await api.freeCanvas(ALICE, title)
  const prefix = `/.buckyos/share/${'i'.repeat(22)}`
  await page.route(`**${prefix}/*`, (route) => route.fulfill({ contentType: 'text/plain', body: 'shared notes' }))
  await openedInClient(page, { requestId: 'share-import-1', handlerId: 'share-aiws', items: [{ kind: 'file', name: 'notes.txt', mime: 'text/plain', size: 12, url: `${prefix}/0` }] })
  await asUser(page, ALICE)
  await page.goto('/workspace')
  const panel = page.getByTestId('aiws-handover')
  await expect(panel).toContainText('notes.txt')
  await expect(panel).toBeVisible()
  expect(await shareResults(page)).toEqual([])
  await panel.getByTestId('aiws-handover-ws-search').fill(title)
  await panel.getByTestId(`aiws-handover-ws-${ws.workspace_id}`).click()
  await panel.getByTestId('aiws-handover-canvas-free').click()
  await panel.getByTestId('aiws-handover-import').click()
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', ws.workspace_id)
  await expect.poll(() => shareResults(page), { timeout: 30_000 }).toEqual([{ requestId: 'share-import-1', status: 'done' }])
})

async function placeForm(page: Page, api: Api) {
  const ws = await workspace(api, `manual places ${Date.now()}`, [])
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', payload: { kind: 'surface', layout: { mode: 'flow' }, title: 'Places', content_folder_id: 'page-content' } },
    { op: 'entity.create', entity_id: 'places-view', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'a', payload: { view: { type: 'table' }, source_ref: { entity_id: 'places' }, title: 'Places' } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await page.route('https://tile.openstreetmap.org/**', route => route.abort())
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  const panel = page.getByTestId('aiws-table-record-panel')
  const open = async () => {
    await page.getByTestId('aiws-table-menu-places-view').click()
    await page.getByTestId('aiws-ctl-menu-table-add').click()
    await expect(panel).toHaveAttribute('data-mode', 'new')
  }
  const paste = (text: string) => panel.getByTestId('aiws-place-paste').evaluate((node, text) => {
    const clipboardData = new DataTransfer()
    clipboardData.setData('text/plain', text)
    clipboardData.setData('text/html', '<iframe src="https://www.google.com/maps/embed?pb=!3d1!4d2"></iframe>')
    node.dispatchEvent(new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }))
  }, text)
  const field = (id: string) => panel.getByTestId('aiws-record-field-' + id).getByRole('textbox')
  await open()
  return { open, paste, panel, title: field('title'), address: field('address'), link: field('url'),
    lat: panel.getByTestId('aiws-record-point-lat'), lon: panel.getByTestId('aiws-record-point-lon'),
    add: panel.getByTestId('aiws-table-record-add'), lookup: panel.getByTestId('aiws-place-lookup'),
    saved: () => rows(api, ws.workspace_id, 'places') }
}

test('a pasted map link names a place, never the viewport or embedded map, and replaces drafts only after confirmation', async ({ page, api }) => {
  const calls: string[] = []
  page.on('request', request => {
    if (request.url().endsWith('/kapi/aiworkspace') && request.postDataJSON()?.method === 'map.resolve_link') calls.push(request.postDataJSON().params.url)
  })
  const { open, paste, panel, title, address, link, lat, lon, add, lookup, saved } = await placeForm(page, api)
  const url = 'https://www.google.com/maps/place/Casa/@42.3,13.05,15z/data=!3d19.516899!4d-99.172532'
  await title.fill('Manual')
  await paste('0， 0')
  await paste('Casa\nCalle 12\n' + url)
  await expect(title).toHaveValue('Manual')
  await expect(lat).toHaveValue('0')
  await expect(lon).toHaveValue('0')
  await panel.getByTestId('aiws-place-replace').click()
  await expect(title).toHaveValue('Casa')
  await expect(address).toHaveValue('Calle 12')
  await expect(link).toHaveValue(url)
  await expect(lat).toHaveValue('19.516899')
  await expect(lon).toHaveValue('-99.172532')
  await expect(panel.locator('iframe')).toHaveCount(0)
  expect(await saved()).toEqual([])
  await add.click()
  await expect(panel).toHaveCount(0)
  expect(await saved()).toEqual([{ title: 'Casa', address: 'Calle 12', url, lat: 19.516899, lon: -99.172532 }])

  await open()
  await paste(url)
  await panel.getByTestId('aiws-place-open-existing').click()
  await expect(panel).toHaveAttribute('data-mode', 'edit')
  await expect(title).toHaveValue('Casa')
  await panel.getByTestId('aiws-table-record-close').click()
  await open()
  await paste('<iframe src="https://www.google.com/maps/embed?pb=!3d1!4d2"></iframe>')
  await expect(panel.getByRole('alert')).toContainText('请按纬度、经度粘贴')
  await expect(link).toHaveValue('')
  await expect(lat).toHaveValue('')
  await expect(panel.locator('iframe')).toHaveCount(0)
  await panel.getByTestId('aiws-table-record-close').click()
  for (const other of ['https://www.google.com/maps/place/Casa/@42.3,13.05,15z', 'https://www.google.com/maps/embed?pb=!3d1!4d2']) {
    await open()
    await paste(other)
    await expect(lookup).toContainText('未找到坐标，可在地图上标出或稍后补充')
    await expect(link).toHaveValue(other)
    await expect(lat).toHaveValue('')
    await expect(lon).toHaveValue('')
    await expect(panel.getByTestId('aiws-place-open-existing')).toHaveCount(0)
    await panel.getByTestId('aiws-table-record-close').click()
  }
  expect(await saved()).toHaveLength(1)
  expect(calls).toEqual([])
})

test.describe('manual place entry on a phone', () => {
  test.use({ viewport: { width: 393, height: 851 }, isMobile: true, hasTouch: true })

  test('a short link alone can be named by hand, with or without an answer', async ({ page, api }) => {
    await resolveTo(page, { lat: 0, lon: -99.172532 })
    const { open, paste, title, address, link, lat, lon, lookup, panel, add, saved } = await placeForm(page, api)
    await paste(MAPS)
    await expect(link).toHaveValue(MAPS)
    await expect(title).toHaveValue('')
    await expect(lon).toHaveValue('-99.172532')
    await expect(lat).toHaveValue('0')
    await title.fill('First')
    await add.click()
    await expect(panel).toHaveCount(0)
    await page.unroute('**/kapi/aiworkspace')
    await resolveTo(page, null)
    await open()
    await paste('Second\nCalle 23\n' + MAPS + 'x')
    await expect(lookup).toContainText('未找到坐标')
    await expect(title).toHaveValue('Second')
    await expect(address).toHaveValue('Calle 23')
    await expect(lat).toHaveValue('')
    await add.click()
    await expect(panel).toHaveCount(0)
    expect(await saved()).toEqual(expect.arrayContaining([
      { title: 'First', url: MAPS, lat: 0, lon: -99.172532 },
      { title: 'Second', url: MAPS + 'x', address: 'Calle 23' },
    ]))
  })
})

test('late lookups never write to a corrected, closed or submitted manual draft', async ({ page, api }) => {
  const { open, paste, title, link, lat, lon, lookup, panel, add, saved } = await placeForm(page, api)
  for (const change of ['point', 'link', 'close', 'next', 'submit']) {
    let release = () => {}
    await resolveTo(page, { lat: 55, lon: 83 }, new Promise<void>(resolve => { release = resolve }))
    const isLookup = (request: import('@playwright/test').Request) => request.url().endsWith('/kapi/aiworkspace') && request.postDataJSON()?.method === 'map.resolve_link'
    const requested = page.waitForRequest(isLookup)
    await paste(MAPS)
    await requested
    await expect(lookup).toContainText('正在查找位置')
    await title.fill(change === 'next' ? 'First' : 'Manual')
    if (change === 'point') {
      await lat.fill('0')
      await lon.fill('-23')
    } else if (change === 'link') {
      await link.fill('https://www.google.com/maps/place/Elsewhere')
    } else if (change === 'next') {
      await panel.getByTestId('aiws-table-record-add-next').click()
      await expect(title).toHaveValue('')
      await expect(link).toHaveValue('')
      await expect(panel.getByTestId('aiws-place-open-existing')).toHaveCount(0)
    } else {
      if (change === 'submit') await add.click()
      else await panel.getByTestId('aiws-table-record-close').click()
      await expect(panel).toHaveCount(0)
      await open()
    }
    const response = page.waitForResponse(r => isLookup(r.request()))
    release()
    await (await response).finished()
    await page.unroute('**/kapi/aiworkspace')
    await expect(lookup).toHaveCount(0)
    await expect(lat).toHaveValue(change === 'point' ? '0' : '')
    await expect(lon).toHaveValue(change === 'point' ? '-23' : '')
    await expect(panel.getByTestId('aiws-place-replace')).toHaveCount(0)
    await panel.getByTestId('aiws-table-record-close').click()
    if (change !== 'submit') await open()
  }
  const places = await saved()
  expect(places).toHaveLength(2)
  expect(places).toEqual(expect.arrayContaining([{ title: 'First', url: MAPS }, { title: 'Manual', url: MAPS }]))
})

test('a timed out short link keeps the manual draft even when the service eventually finds a point', async ({ page, api }) => {
  const { paste, title, link, lat, lon, lookup, saved } = await placeForm(page, api)
  let release = () => {}
  await resolveTo(page, { lat: 1, lon: 2 }, new Promise<void>(resolve => { release = resolve }))
  await paste(MAPS)
  await expect(lookup).toContainText('正在查找位置')
  await title.fill('Manual')
  await expect(lookup).toContainText('未找到坐标', { timeout: 10_000 })
  const response = page.waitForResponse(r => r.url().endsWith('/kapi/aiworkspace') && r.request().postDataJSON()?.method === 'map.resolve_link')
  release()
  await (await response).finished()
  await expect(title).toHaveValue('Manual')
  await expect(link).toHaveValue(MAPS)
  await expect(lat).toHaveValue('')
  await expect(lon).toHaveValue('')
  expect(await saved()).toEqual([])
})

test('an embedded map received from the device cannot supply a place position', async ({ page, api }) => {
  const ws = await workspace(api, `shared embedded map ${Date.now()}`, [PLACE_TARGET])
  const url = 'https://www.google.com/maps/embed?pb=!3d1!4d2'
  await openedInClient(page, place('share-embed', { geo: { lat: 1, lon: 2 } }, url))
  await openWorkspacePage(page, ALICE, ws.workspace_id)
  const card = page.getByTestId('aiws-share-row')
  await expect(card.getByTestId('aiws-record-point-lat')).toHaveValue('')
  await expect(card.getByTestId('aiws-record-point-lon')).toHaveValue('')
  await card.getByTestId('aiws-share-add').click()
  await expect(card).toHaveCount(0)
  expect(await rows(api, ws.workspace_id, 'places')).toEqual([{ title: 'Machu Picchu', address: 'Aguas Calientes, Peru', url }])
  await page.getByRole('button', { name: '查看地点', exact: true }).click()
  await expect(page.getByTestId('aiws-table-record-panel')).toContainText('Machu Picchu')
})

test('changing a shared link before the answer prevents the old location from being saved', async ({ page, api }) => {
  const ws = await workspace(api, `correct shared link ${Date.now()}`, [PLACE_TARGET])
  let answer = () => {}
  await resolveTo(page, { lat: 35, lon: 135 }, new Promise<void>(resolve => { answer = resolve }))
  await openedInClient(page, place('share-correction'))
  await openWorkspacePage(page, ALICE, ws.workspace_id)
  const card = page.getByTestId('aiws-share-row')
  await expect(card.getByTestId('aiws-share-point')).toContainText('正在查找位置')
  const changed = 'https://www.google.com/maps/place/Machu+Picchu'
  await card.getByTestId('aiws-record-field-url').getByRole('textbox').fill(changed)
  const response = page.waitForResponse(r => r.url().endsWith('/kapi/aiworkspace') && r.request().postDataJSON()?.method === 'map.resolve_link')
  answer()
  await (await response).finished()
  await expect(card.getByTestId('aiws-share-point')).toHaveCount(0)
  await expect(card.getByTestId('aiws-record-point-lat')).toHaveValue('')
  await card.getByTestId('aiws-share-add').click()
  await expect(card).toHaveCount(0)
  expect(await rows(api, ws.workspace_id, 'places')).toEqual([{ title: 'Machu Picchu', address: 'Aguas Calientes, Peru', url: changed }])
})

test('a failed short-link lookup leaves the address and manual point intact', async ({ page, api }) => {
  const { paste, title, address, link, lat, lon, lookup } = await placeForm(page, api)
  await page.route('**/kapi/aiworkspace', route => route.request().postDataJSON()?.method === 'map.resolve_link' ? route.abort() : route.fallback())
  await address.fill('Calle 12')
  await paste('0, -23')
  await paste('Restaurant\n' + MAPS)
  await expect(lookup).toContainText('未找到坐标')
  await expect(title).toHaveValue('Restaurant')
  await expect(address).toHaveValue('Calle 12')
  await expect(link).toHaveValue(MAPS)
  await expect(lat).toHaveValue('0')
  await expect(lon).toHaveValue('-23')
})
