/* Copy, paste and drag between AI Workspace windows of one Desktop on a real Zone, with the real keyboard, mouse and
 * system clipboard (design/desktop/BuckyOS 剪贴板管理与拖拽支持规范.md §8):
 *
 *   BUCKYOS_UI_DV_BASE_URL=https://test.buckyos.io BUCKYOS_TEST_ADMIN_PASSWORD=… \
 *     pnpm exec playwright test --config=playwright.dv.config.ts tests/dv/aiworkspace.clipboard.spec.ts
 */
import { randomUUID } from 'node:crypto'
import type { Locator, Page } from '@playwright/test'
import type { Operation, WorkspaceSummary } from '../../src/app/aiworkspace/api/types'
import { inFront, openBeside, workspaceWindow } from '../aiworkspace/fixtures'
import { expect, expectDesktopWorkspace, openDesktopList, screenshot, test, type Actor } from './aiworkspace.fixtures'

// eslint-disable-next-line @typescript-eslint/no-explicit-any -- API results, read field by field
type Json = Record<string, any>
type Ws = { workspace_id: string; epoch: string }

test.use({ viewport: { width: 1600, height: 1000 } })

/** 320 × 180 pixels of one colour. */
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAUAAAAC0CAIAAABqhmJGAAABk0lEQVR42u3TAQkAAAzDsMm5qAu+rOsYBKKg0MweUCoSgIEBAwMGBgMDBgYMDBgYDAwYGDAwGBgwMGBgwMBgYMDAgIEBA4OBAQMDBgYDAwYGDAwYGAwMGBgwMGBgMDBgYMDAYGDAwICBAQODgQEDAwYGA6sABgYMDBgYDAwYGDAwYGAwMGBgwMBgYMDAgIEBA4OBAQMDBgYMDAYGDAwYGAwMGBgwMGBgMDBgYMDAgIHBwICBAQODgQEDAwYGDAwGBgwMGBgMDBgYMDBgYDAwYGDAwICBwcCAgQEDg4EBAwMGBgwMBgYMDBgYMDAYGDAwYGAwMGBgwMCAgcHAgIEBAwMGBgMDBgYMDAYGDAwYGDAwGBgwMGBgMDBgYMDAgIHBwICBAQMDBgYDAwYGDAwGBgwMGBgwMBgYMDBgYMDAYGDAwICBwcCAgQEDAwYGAwMGBgwMBlYBDAwYGDAwGBgwMGBgwMBgYMDAgIHBwICBAQMDBgYDAwYGDAwYGAwMGBgwMBgYMDBgYMDAYGDAwICBAQNDtwduld0Oq3RjeQAAAABJRU5ErkJggg==', 'base64')
const WORDS = 'What the picture shows'

async function upload(actor: Actor, ws: Ws, bytes: Buffer): Promise<string> {
  const bucket = `user/aiworkspace/${actor.userId}/assets`
  const key = `${ws.workspace_id}/dv-${randomUUID()}`
  const put = await actor.page.request.put(`/bucket/v1/${bucket}/${key}`, { headers: { Authorization: `Bearer ${actor.client.token}` }, data: bytes })
  expect(put.ok(), await put.text()).toBe(true)
  return (await actor.client.ok<{ object_id: string }>('asset.import_object', { workspace_id: ws.workspace_id, bucket_id: bucket, key })).object_id
}

async function commit(actor: Actor, ws: Ws, operations: Json[]) {
  const made = await actor.client.commit(ws, operations as Operation[])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
}
async function freeCanvas(actor: Actor): Promise<Ws> {
  const ws = await actor.client.ok<WorkspaceSummary>('ws.create', { title: actor.client.prefix })
  actor.client.owned.add(ws.workspace_id)
  await commit(actor, ws, [
    { op: 'entity.create', entity_id: 'free-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'free', title: 'Free' } },
    { op: 'entity.create', entity_id: 'free', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', payload: { kind: 'surface', layout: { mode: 'free' }, title: 'Free', content_folder_id: 'free-content' } },
  ])
  return { workspace_id: ws.workspace_id, epoch: ws.epoch }
}
const block = (id: string, order: string, at: [number, number, number, number], view: string, source: string | null, more: Json = {}): Json => ({
  op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: 'free', order_key: order, placement: { x: at[0], y: at[1], w: at[2], h: at[3] },
  payload: { view: { type: view }, ...(source ? { source_ref: { entity_id: source } } : {}), ...more } })
const data = (id: string, type: string, order: string, name: string, payload: Json): Json => ({ op: 'entity.create', entity_id: id, type_id: type, parent_id: 'free-content', order_key: order, name, payload })
const text = (id: string, order: string, words: string): Json =>
  data(id, 'buckyos.richtext', order, id, { content: { type: 'doc', content: [{ type: 'paragraph', attrs: { block_id: 'p' }, content: [{ type: 'text', text: words }] }] } })

const read = async (actor: Actor, ws: Ws, entity: string) => (await actor.client.ok<{ content: Json }>('doc.read', { workspace_id: ws.workspace_id, entity_id: entity })).content
const cells = async (actor: Actor, ws: Ws) => (await actor.client.ok<{ entities: Json[] }>('doc.outline', { workspace_id: ws.workspace_id })).entities
  .filter((e) => e.type_id === 'buckyos.cell' && e.parent_id === 'free' && !e.deleted)
const views = async (actor: Actor, ws: Ws) => (await cells(actor, ws)).map((e) => e.view_type as string).sort()
const saying = async (actor: Actor, ws: Ws, cell: Json): Promise<string> => {
  const say = (node: Json): string => node.text ?? (node.content ?? []).map(say).join('')
  const content = await read(actor, ws, cell.source_id)
  return say(content.payload?.content ?? content.content)
}
const rows = async (actor: Actor, ws: Ws, source: string) => (await actor.client.table(ws, { source_id: source, limit: 100 })).rows.map((row) => row.values)
const systemText = (page: Page) => page.evaluate(async () => (await navigator.clipboard.readText()).replace(/\r\n/g, '\n'))

/** Opens the workspaces, each in its own window of this Desktop; the last one is in front. */
async function open(actor: Actor, ...list: Ws[]) {
  await actor.page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  await openDesktopList(actor.page)
  const [first, ...others] = list
  await actor.page.locator(`[data-testid="aiws-workspace-card"][data-workspace-id="${first.workspace_id}"]`).getByTestId('aiws-open').click()
  await expectDesktopWorkspace(actor.page, first.workspace_id, { maximize: true })
  for (const ws of others) await openBeside(actor.page, ws.workspace_id)
}
/** An empty spot of the canvas, clear of the status panel a new workspace shows. */
const EMPTY = { x: 1080, y: 640 }
async function selectAll(page: Page, ws: Ws) {
  const at = (await workspaceWindow(page, ws.workspace_id).getByTestId('aiws-canvas').boundingBox())!
  await page.mouse.move(at.x + EMPTY.x, at.y + EMPTY.y)
  await page.mouse.down()
  await page.mouse.move(at.x + 600, at.y + 400)
  await page.mouse.move(at.x + 62, at.y + 62)
  await page.mouse.up()
}
async function copyAll(page: Page, ws: Ws) {
  await page.evaluate(() => navigator.clipboard.writeText('OLD'))
  await selectAll(page, ws)
  await page.keyboard.press('Control+c')
  await expect.poll(() => systemText(page)).not.toBe('OLD')
}
async function pasteOn(page: Page, ws: Ws) {
  await workspaceWindow(page, ws.workspace_id).getByTestId('aiws-canvas').click({ position: EMPTY })
  await page.keyboard.press('Control+v')
}

test('[clipboard] Blocks copied and deleted are pasted whole in another workspace of the same Desktop', async ({ owner }, info) => {
  test.setTimeout(180_000)
  const { page } = owner
  const from = await freeCanvas(owner)
  const to = await freeCanvas(owner)
  const picture = await upload(owner, from, PNG)
  const sales = [['Apples', 12], ['Pears', 30]].map(([item, amount], i) => ({ record_id: `s${i}`, values: { item, amount } }))
  await commit(owner, from, [
    text('words', 'a', WORDS), block('b-text', 'a', [0, 0, 300, 180], 'richtext', 'words'),
    data('sales', 'buckyos.table-source', 'b', 'Sales', { title_field_id: 'item', fields: [{ field_id: 'item', name: 'Item', type: 'text' }, { field_id: 'amount', name: 'Amount', type: 'number' }] }),
    { op: 'table.insert_records', source_id: 'sales', records: sales },
    block('b-table', 'b', [340, 0, 300, 200], 'table', 'sales'),
    block('b-chart', 'c', [680, 0, 260, 200], 'sample.bar-chart', 'sales', { config: { value: 'amount', by: 'item' } }),
    data('pic', 'buckyos.asset-ref', 'd', 'chart.png', { object_id: picture, file_name: 'chart.png' }), block('b-pic', 'd', [0, 260, 200, 180], 'asset', 'pic'),
    data('box', 'buckyos.dir', 'e', 'Box', { members: { 'chart.png': { kind: 'file', object_id: picture } } }), block('b-dir', 'e', [340, 260, 400, 220], 'directory', 'box'),
  ])
  await open(owner, to, from)
  const expected = ['asset', 'directory', 'richtext', 'sample.bar-chart', 'table']
  await copyAll(page, from)
  await page.keyboard.press('Delete')
  await expect.poll(() => views(owner, from)).toEqual([])
  await inFront(page, to.workspace_id)
  await pasteOn(page, to)
  await expect.poll(() => views(owner, to), { timeout: 30_000 }).toEqual(expected)
  await expect(page.getByTestId('aiws-table-dialog')).toHaveCount(0)
  const made = Object.fromEntries((await cells(owner, to)).map((e) => [e.view_type as string, e]))
  expect(await saying(owner, to, made.richtext)).toBe(WORDS)
  expect(made['sample.bar-chart'].source_id).toBe(made.table.source_id)
  expect(await rows(owner, to, made.table.source_id)).toEqual(sales.map((row) => row.values))
  expect((await read(owner, to, made.asset.source_id)).payload).toMatchObject({ object_id: picture, file_name: 'chart.png' })
  expect((await read(owner, to, made.directory.source_id)).payload.members).toMatchObject({ 'chart.png': { object_id: picture } })
  const win = workspaceWindow(page, to.workspace_id)
  await expect.poll(() => win.getByTestId(`aiws-canvas-block-${made.asset.entity_id}`).locator('img').first().evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0)
  await expect(win.locator('[data-testid="aiws-notice"][data-kind="error"]')).toHaveCount(0)
  await screenshot(page, info, 'pasted-in-another-workspace')
})

test('[clipboard] a picture and words copied together are pasted once each, also after a reload from the object’s address', async ({ owner }, info) => {
  test.setTimeout(150_000)
  const { page } = owner
  const from = await freeCanvas(owner)
  const picture = await upload(owner, from, PNG)
  await commit(owner, from, [
    data('pic', 'buckyos.asset-ref', 'a', 'chart.png', { object_id: picture, file_name: 'chart.png' }), block('b-pic', 'a', [0, 0, 200, 200], 'asset', 'pic'),
    text('words', 'b', WORDS), block('b-text', 'b', [240, 0, 300, 200], 'richtext', 'words'),
  ])
  await open(owner, from)
  await copyAll(page, from)
  // what the event wrote at once is completed when the text has been read
  await expect.poll(() => systemText(page)).toBe(`chart.png\n\n${WORDS}`)
  await pasteOn(page, from)
  await expect.poll(() => views(owner, from)).toEqual(['asset', 'asset', 'richtext', 'richtext'])
  // the Desktop's own record is gone: what is left is the marked link and the words beside it
  await page.reload()
  await open(owner, from)
  await pasteOn(page, from)
  await expect.poll(() => views(owner, from), { timeout: 30_000 }).toEqual(['asset', 'asset', 'asset', 'richtext', 'richtext', 'richtext'])
  const win = workspaceWindow(page, from.workspace_id)
  for (const cell of await cells(owner, from)) {
    if (cell.view_type === 'richtext') { expect(await saying(owner, from, cell)).toBe(WORDS); continue }
    expect((await read(owner, from, cell.source_id)).payload.file_name).toBe('chart.png')
    await expect.poll(() => win.getByTestId(`aiws-canvas-block-${cell.entity_id}`).locator('img').first().evaluate((img: HTMLImageElement) => [img.naturalWidth, img.naturalHeight])).toEqual([320, 180])
  }
  await screenshot(page, info, 'pasted-after-a-reload')
})

test('[clipboard] photos dragged out of a directory: all that are selected, and a cut waiting on the canvas is still moved', async ({ owner }, info) => {
  test.setTimeout(150_000)
  const { page } = owner
  const ws = await freeCanvas(owner)
  const members: Json = {}
  for (const name of ['a.png', 'b.png', 'c.png']) members[name] = { kind: 'file', object_id: await upload(owner, ws, Buffer.concat([PNG, Buffer.from(name)])) }
  await commit(owner, ws, [
    block('goal', 'a', [900, 60, 200, 110], 'shape', null, { title: 'Quarterly goals', config: { shape: 'rect' } }),
    data('photos', 'buckyos.dir', 'a', 'Photos', { members }), block('album', 'b', [40, 60, 560, 460], 'directory', 'photos'),
  ])
  await open(owner, ws)
  const win = workspaceWindow(page, ws.workspace_id)
  const editing = win.locator('[data-testid="aiws-directory"][data-variant="edit"]')
  const member = (name: string) => editing.locator(`[data-testid="aiws-directory-member"][data-name="${name}"]`)
  const edit = async () => {
    await win.getByTestId('aiws-canvas-block-album').click({ position: { x: 20, y: 12 } })
    await page.keyboard.press('Enter')
    await expect(editing).toBeVisible()
  }
  const drag = async (from: Locator, x: number, y: number) => {
    const box = (await from.boundingBox())!
    await page.mouse.move(box.x + 60, box.y + box.height / 2)
    await page.mouse.down()
    await page.mouse.move(box.x + 90, box.y + box.height / 2 + 10, { steps: 4 })
    await page.mouse.move(x, y, { steps: 8 })
    await page.mouse.up()
  }
  const placement = async () => (await cells(owner, ws)).find((e) => e.entity_id === 'goal')?.placement
  const before = await placement()
  await win.getByTestId('aiws-canvas-block-goal').click()
  await page.keyboard.press('Control+x')
  await edit()
  const at = (await win.getByTestId('aiws-canvas-block-album').boundingBox())!
  await drag(member('a.png'), at.x + 300, at.y + 30)
  await pasteOn(page, ws)
  await expect.poll(placement).not.toEqual(before)
  expect(await views(owner, ws)).toEqual(['directory', 'shape'])

  await edit()
  await member('a.png').click({ button: 'right' })
  await page.getByTestId('aiws-directory-select').click()
  for (const name of ['b.png', 'c.png']) await member(name).getByTestId('aiws-directory-open').click()
  await drag(member('b.png'), at.x + 900, at.y + 560)
  await expect.poll(() => views(owner, ws)).toEqual(['asset', 'asset', 'asset', 'directory', 'shape'])
  await screenshot(page, info, 'three-photos-dragged')
})
