/* What the share panel shares: the canvas shown, or the whole Workspace. A canvas is opened with its content folder and
 * `read` on what it shows from elsewhere (`acl.query` by canvas); everything else in the Workspace stays closed. */

import type { Page } from '@playwright/test'
import { asUser, expect, openCanvas, test, workspacePage, type Api } from './fixtures'

const ALICE = 'tok-alice'
const GUEST = 'gt_YWl3cy1ndWVzdC10b2tlbi1maXh0dXJlLTMyYnl0ZXM'

type Ws = { workspace_id: string; epoch: string }
type Rule = { subject: string; resource: { entity_id: string | null }; allow: string[]; deny: string[] }

/** Two canvases, each with a text of its own, and the tables `orders` and `stock` in `/data`; the first shows `orders`. */
async function twoCanvases(api: Api, title: string): Promise<Ws> {
  const ws = await api.rpc(ALICE, 'ws.create', { title }) as Ws
  const table = (id: string, name: string, key: string) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.table-source', parent_id: 'data', order_key: key, name, payload: { fields: [{ field_id: 'f', name: '品名', type: 'text' }] } })
  const canvas = (id: string, title: string, key: string) => [
    { op: 'entity.create', entity_id: `${id}-content`, type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: key, payload: { kind: 'folder', system: 'surface_content', surface_id: id, title } },
    { op: 'entity.create', entity_id: id, type_id: 'buckyos.container', parent_id: 'surfaces', order_key: key, payload: { kind: 'surface', layout: { mode: 'free' }, title, content_folder_id: `${id}-content` } },
    { op: 'entity.create', entity_id: `${id}-text`, type_id: 'buckyos.richtext', parent_id: `${id}-content`, order_key: 'a', name: `${title}正文`, payload: { content: { type: 'doc', content: [{ type: 'paragraph', attrs: { block_id: 'p' }, content: [{ type: 'text', text: `${title}的文字` }] }] } } },
    { op: 'entity.create', entity_id: `${id}-cell`, type_id: 'buckyos.cell', parent_id: id, order_key: 'a', placement: { x: 80, y: 80, w: 360, h: 200 }, payload: { view: { type: 'richtext' }, source_ref: { entity_id: `${id}-text` } } },
  ]
  const made = await api.commit(ALICE, ws, [table('orders', '订单', 'x'), table('stock', '库存', 'y'), ...canvas('plan', '计划', 'x'), ...canvas('cost', '成本', 'y'), show('plan', 'orders', 80)])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return ws
}

/** A Block on a canvas showing a table kept in `/data`. */
function show(canvas: string, table: string, x: number) {
  return { op: 'entity.create', entity_id: `${canvas}-${table}`, type_id: 'buckyos.cell', parent_id: canvas, order_key: `m${x}v`, placement: { x, y: 340, w: 360, h: 240 }, payload: { view: { type: 'table' }, source_ref: { entity_id: table } } }
}

async function rules(api: Api, ws: Ws, subject: string): Promise<Record<string, string[]>> {
  const all = await api.rpc(ALICE, 'acl.query', { workspace_id: ws.workspace_id, by: 'all' })
  return Object.fromEntries((all.entries as Rule[]).filter((e) => e.subject === subject && e.allow.length).map((e) => [e.resource.entity_id ?? '/', e.allow]))
}

/** Which of the Workspace's contents `token` reads. */
async function reads(api: Api, ws: Ws, token: string): Promise<string[]> {
  const ids = ['plan', 'plan-text', 'orders', 'cost', 'cost-text', 'stock']
  const { results } = await api.rpc(token, 'doc.read', { workspace_id: ws.workspace_id, targets: ids.map((entity_id) => ({ entity_id })) })
  return ids.filter((_, i) => results[i]?.content)
}

async function openShare(page: Page) {
  await page.getByTestId('aiws-share').click()
  await expect(page.getByTestId('aiws-share-public-state')).toBeVisible()
}

async function showCanvas(page: Page, id: string) {
  await page.getByTestId('aiws-surface-switch').click()
  await page.getByTestId(`aiws-surface-item-${id}`).getByRole('menuitem').click()
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', id)
}

test('a canvas made public opens that canvas and what it shows, nothing else; the whole Workspace is the other choice, and is taken back to the canvas', async ({ page, browser, api }) => {
  const ws = await twoCanvases(api, `share ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await showCanvas(page, 'plan')
  await openShare(page)
  const state = page.getByTestId('aiws-share-public-state')
  await expect(page.getByTestId('aiws-share-scope-canvas')).toBeChecked()
  await expect(page.getByTestId('aiws-share-publish')).toHaveText('公开这张画布')
  // what goes along is said before it is done
  await expect(page.getByTestId('aiws-share-shown')).toContainText('订单')
  await page.getByTestId('aiws-share-publish').click()
  await expect(state).toHaveAttribute('data-scope', 'canvas')
  expect(await rules(api, ws, '@guest')).toEqual({ plan: ['read', 'comment'], 'plan-content': ['read', 'comment'], orders: ['read'] })
  const link = await page.getByTestId('aiws-share-link').inputValue()
  expect(new URL(link).searchParams.get('id')).toBe('plan')

  const context = await browser.newContext({ viewport: { width: 1400, height: 900 } })
  const guest = await context.newPage()
  await asUser(guest, { guest: true })
  await guest.goto(link)
  await expect(guest.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'plan', { timeout: 30_000 })
  await expect(guest.getByTestId('aiws-canvas-block-plan-cell')).toContainText('计划的文字')
  await expect(guest.getByTestId('aiws-canvas-block-plan-orders')).toContainText('品名')
  await expect(guest.getByText('成本')).toHaveCount(0)
  // the Workspace's own address opens on what is open, and says the same in the share panel
  await guest.goto(workspacePage(ws.workspace_id))
  await expect(guest.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'plan', { timeout: 30_000 })
  await openShare(guest)
  await expect(guest.getByTestId('aiws-share-public-state')).toHaveAttribute('data-public', 'true')
  await expect(guest.getByTestId('aiws-share-scope-canvas')).toHaveCount(0)
  await context.close()
  expect(await reads(api, ws, GUEST)).toEqual(['plan', 'plan-text', 'orders'])

  // the other canvas is not public, and the panel says what is
  await page.getByTestId('aiws-share-close').click()
  await showCanvas(page, 'cost')
  await openShare(page)
  await expect(state).toHaveAttribute('data-public', 'false')
  await expect(page.getByTestId('aiws-share-apart')).toContainText('计划')

  // the whole Workspace: its own link, its own button
  await page.getByTestId('aiws-share-scope-workspace').check()
  await expect(page.getByTestId('aiws-share-panel')).toContainText('分享这个工作区')
  expect(new URL(await page.getByTestId('aiws-share-link').inputValue()).searchParams.get('id')).toBeNull()
  await expect(page.getByTestId('aiws-share-publish')).toHaveText('公开整个工作区')
  await page.getByTestId('aiws-share-publish').click()
  await expect(state).toHaveAttribute('data-scope', 'workspace')
  expect(await reads(api, ws, GUEST)).toEqual(['plan', 'plan-text', 'orders', 'cost', 'cost-text', 'stock'])

  // back to one canvas: the panel says the whole is open, and narrows it
  await page.getByTestId('aiws-share-scope-canvas').check()
  await expect(state).toContainText('公开的是整个工作区')
  await page.getByTestId('aiws-share-publish').click()
  await expect(state).toHaveAttribute('data-scope', 'canvas')
  expect(await reads(api, ws, GUEST)).toEqual(['plan', 'plan-text', 'orders', 'cost', 'cost-text'])

  // withdrawn one at a time: the last one ends anonymous access
  await page.getByTestId('aiws-share-unpublish').click()
  await expect(state).toHaveAttribute('data-public', 'false')
  expect(await reads(api, ws, GUEST)).toEqual(['plan', 'plan-text', 'orders'])
  await page.getByTestId('aiws-share-close').click()
  await showCanvas(page, 'plan')
  await openShare(page)
  await expect(state).toHaveAttribute('data-public', 'true')
  await page.getByTestId('aiws-share-unpublish').click()
  await expect(state).toHaveAttribute('data-public', 'false')
  expect((await api.rpc(ALICE, 'acl.query', { workspace_id: ws.workspace_id, by: 'all' })).anonymous).toBe(false)
  expect(await rules(api, ws, '@guest')).toEqual({})
})

test('a public canvas that comes to show more says what visitors miss, and what two public canvases show stays until both are withdrawn', async ({ page, api }) => {
  const ws = await twoCanvases(api, `share more ${Date.now()}`)
  const added = await api.commit(ALICE, ws, [show('cost', 'orders', 80)])
  expect(added.status, JSON.stringify(added)).toBe('accepted')
  await openCanvas(page, ALICE, ws.workspace_id)
  const state = page.getByTestId('aiws-share-public-state')
  for (const id of ['plan', 'cost']) {
    await showCanvas(page, id)
    await openShare(page)
    await page.getByTestId('aiws-share-publish').click()
    await expect(state).toHaveAttribute('data-scope', 'canvas')
    await page.getByTestId('aiws-share-close').click()
  }
  expect((await api.commit(ALICE, ws, [show('plan', 'stock', 480)])).status).toBe('accepted')
  await showCanvas(page, 'plan')
  await expect(page.getByTestId('aiws-canvas-block-plan-stock')).toBeVisible()
  await openShare(page)
  await expect(page.getByTestId('aiws-share-missing')).toContainText('库存')
  await page.getByTestId('aiws-share-include').click()
  await expect(page.getByTestId('aiws-share-missing')).toHaveCount(0)
  expect(await reads(api, ws, GUEST)).toEqual(['plan', 'plan-text', 'orders', 'cost', 'cost-text', 'stock'])
  await page.getByTestId('aiws-share-unpublish').click()
  await expect(state).toHaveAttribute('data-public', 'false')
  expect(await reads(api, ws, GUEST)).toEqual(['orders', 'cost', 'cost-text'])
})

test('an entry link made for a canvas lets its people into that canvas only; one for the whole Workspace is the other choice', async ({ page, browser, api }) => {
  const ws = await twoCanvases(api, `share entry ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await showCanvas(page, 'plan')
  await openShare(page)
  await page.getByTestId('aiws-share-tab-entries').click()
  const entries = page.getByTestId('aiws-share-entries')
  const where = entries.getByTestId('aiws-share-entry-where')
  const listed = async () => (await api.rpc(ALICE, 'ws.list_entries', { workspace_id: ws.workspace_id })).entries as { entry_id: string; group_id: string }[]
  const create = async (preset: string, expires: string, count: number) => {
    await entries.getByTestId('aiws-share-entry-preset').selectOption(preset)
    await entries.getByTestId('aiws-share-entry-expires').selectOption(expires)
    await entries.getByTestId('aiws-share-entry-create').click()
    await expect(entries.getByTestId('aiws-share-entry')).toHaveCount(count)
  }
  await entries.getByTestId('aiws-share-entry-guest').check()
  for (const method of ['password', 'did_login', 'oauth']) await entries.getByTestId(`aiws-share-entry-${method}`).uncheck()
  await expect(where).toContainText('画布「计划」')
  await expect(entries.getByTestId('aiws-share-entry-shown')).toContainText('订单')
  await create('editor', '', 1)
  await expect(entries.getByTestId('aiws-share-entry-group')).toContainText('计划 · ')
  expect(await rules(api, ws, '@canvas-editor-plan')).toEqual({
    plan: ['read', 'append', 'update', 'delete', 'structure', 'comment'],
    'plan-content': ['read', 'append', 'update', 'delete', 'structure', 'comment'],
    orders: ['read'],
  })
  // two links with one preset lead into one group
  await create('commenter', '', 2)
  await create('commenter', '7', 3)
  expect((await listed()).map((e) => e.group_id).sort()).toEqual(['canvas-commenter-plan', 'canvas-commenter-plan', 'canvas-editor-plan'])
  const commenting = (await listed()).find((e) => e.group_id === 'canvas-commenter-plan')!.entry_id
  expect((await api.rpc(GUEST, 'ws.join_entry', { entry_id: commenting })).group_id).toBe('canvas-commenter-plan')
  expect(await reads(api, ws, GUEST)).toEqual(['plan', 'plan-text', 'orders'])
  const context = await browser.newContext({ viewport: { width: 1400, height: 900 } })
  const guest = await context.newPage()
  await asUser(guest, { guest: true })
  await guest.goto(`${workspacePage(ws.workspace_id)}?entry=${encodeURIComponent(commenting)}`)
  await expect(guest.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'plan', { timeout: 30_000 })
  await expect(guest.getByTestId('aiws-canvas-block-plan-orders')).toContainText('品名')
  await expect(guest.getByText('成本')).toHaveCount(0)
  await context.close()

  await page.getByTestId('aiws-share-scope-workspace').check()
  await expect(where).toContainText('这个工作区')
  await expect(entries.getByTestId('aiws-share-entry-shown')).toHaveCount(0)
  await create('reader', '', 4)
  expect(await rules(api, ws, '@share-read')).toEqual({ '/': ['read'] })
  // a group chosen by name has rules of its own: the panel's choice says nothing about it
  await entries.getByTestId('aiws-share-entry-preset').selectOption('@share-read')
  await expect(where).toHaveCount(0)
})
