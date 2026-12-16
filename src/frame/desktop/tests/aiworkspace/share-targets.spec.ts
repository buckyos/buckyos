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
