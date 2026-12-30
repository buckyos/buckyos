/* Documents on canvases (notepads/aiws-document-block-todo.md §5): the card and the text on the canvas, the document
 * opened over it, one document in several places, copies of it, an empty one that goes again. */

import { devices, type BrowserContext, type Page } from '@playwright/test'
import type {} from '../../src/app/aiworkspace/api/testHooks'
import { expect, expectAllCommitted, openCanvas, openWorkspace, openWorkspacePage, phoneRow, test as base, type Api } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'

// The backend's JSON results are inspected ad hoc.
// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any

const PNG = 'iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII='

const test = base.extend<{ user: (token: string, workspaceId: string, open?: typeof openWorkspace) => Promise<Page> }>({
  user: async ({ browser }, use) => {
    const errors: string[] = []
    const contexts: BrowserContext[] = []
    await use(async (token, workspaceId, open = openCanvas) => {
      const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, permissions: ['clipboard-read', 'clipboard-write'] })
      contexts.push(context)
      context.on('page', (page) => page.on('pageerror', (error) => errors.push(String(error))))
      const page = await context.newPage()
      await open(page, token, workspaceId)
      return page
    })
    for (const context of contexts) await context.close()
    expect(errors).toEqual([])
  },
})

type Workspace = { workspace_id: string; epoch: string }
const say = (value: string) => ({ type: 'text', text: value })
const p = (id: string, value = '') => ({ type: 'paragraph', attrs: { block_id: id }, ...(value ? { content: [say(value)] } : {}) })
const h = (id: string, value: string, level = 1) => ({ type: 'heading', attrs: { block_id: id, level }, content: [say(value)] })
const picture = (id: string, asset: string) => ({ type: 'image', attrs: { block_id: id, ref: { entity_id: asset } } })

let created = 0
const key = () => `m${String(++created).padStart(4, '0')}m`
const createDoc = (id: string, content: Json[], folder = 'free-content', more: Json = {}) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.richtext', parent_id: folder, order_key: key(), payload: { content: { type: 'doc', content } }, ...more })
const show = (cell: string, doc: string, at: { x: number; y: number; w?: number; h?: number }, config: Json = null, surface = 'free', more: Json = {}) => ({ op: 'entity.create', entity_id: cell, type_id: 'buckyos.cell', parent_id: surface, order_key: key(), placement: { w: 340, h: 260, ...at }, payload: { view: { type: 'richtext' }, source_ref: { entity_id: doc }, ...(config ? { config } : {}), ...more } })
const canvas = (id: string, title: string, order = 'c') => [
  { op: 'entity.create', entity_id: `${id}-content`, type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: order, payload: { kind: 'folder', system: 'surface_content', surface_id: id, title } },
  { op: 'entity.create', entity_id: id, type_id: 'buckyos.container', parent_id: 'surfaces', order_key: order, payload: { kind: 'surface', layout: { mode: 'free' }, title, content_folder_id: `${id}-content` } },
]

async function commit(api: Api, ws: Workspace, operations: Json[]) {
  const made = await api.commit(ALICE, ws, operations)
  expect(made.status, JSON.stringify(made)).toBe('accepted')
}

const alive = async (api: Api, ws: Workspace, type: string) => ((await api.outline(ALICE, ws.workspace_id)) as Json[]).filter((entity) => entity.type_id === type && !entity.deleted)
const words = (node: Json): string => (node?.text ?? '') + ((node?.content ?? []) as Json[]).map(words).join('')
const block = (page: Page, id: string) => page.getByTestId(`aiws-canvas-block-${id}`)
const card = (page: Page, id: string) => page.getByTestId(`aiws-doc-card-${id}`)
const page_ = (page: Page) => page.getByTestId('aiws-doc-view')
const editorIn = (page: Page, doc: string) => page_(page).getByTestId(`aiws-richtext-${doc}`)
const camera = (page: Page) => page.getByTestId('aiws-canvas').evaluate((el) => (el.querySelector('.aiws-world') as HTMLElement | null)?.style.transform ?? '')

const CARD = { display: 'card' }
const LONG = Array.from({ length: 60 }, (_, i) => p(`l-${i + 1}`, `第 ${i + 1} 段，写得长一点，让页面可以滚动起来，看看回来的时候是不是还在原处。`))

test('DOC01 a document as a card: its title, the words after it, its first picture; no title, only pictures, nothing yet; its text is not an editor', async ({ api, user }) => {
  const ws = await api.freeCanvas(ALICE, `doc01 ${Date.now()}`)
  const file = await api.uploadAsset(ALICE, ws.workspace_id, Buffer.from(PNG, 'base64'))
  await commit(api, ws, [
    { op: 'entity.create', entity_id: 'pic', type_id: 'buckyos.asset-ref', parent_id: 'free-content', order_key: 'a', payload: { object_id: file.object_id, file_name: 'temple.png', media_type: 'image/png', size: file.size } },
    createDoc('guide', [h('g-h', '京都三日'), p('g-1', '清水寺早上人少。'), picture('g-p', 'pic'), p('g-2', '下午去岚山。')]),
    createDoc('plain', [p('p-1', '没有标题的一段话'), p('p-2', '后面一段')]),
    createDoc('photos', [picture('ph-1', 'pic'), p('ph-2')]),
    createDoc('blank', [p('b-1')]),
    show('c-guide', 'guide', { x: 40, y: 40 }, CARD), show('c-named', 'guide', { x: 420, y: 40 }, CARD, 'free', { title: '行程' }),
    show('c-plain', 'plain', { x: 800, y: 40 }, CARD), show('c-photos', 'photos', { x: 40, y: 340 }, CARD), show('c-blank', 'blank', { x: 420, y: 340 }, CARD),
  ])
  const page = await user(ALICE, ws.workspace_id)
  await expect(card(page, 'c-guide').getByTestId('aiws-doc-title')).toHaveText('京都三日')
  await expect(card(page, 'c-guide').getByTestId('aiws-doc-summary')).toHaveText('清水寺早上人少。 下午去岚山。')
  await expect(card(page, 'c-guide').getByTestId('aiws-doc-cover').locator('img')).toBeVisible()
  await expect(card(page, 'c-named').getByTestId('aiws-doc-title')).toHaveText('行程')
  await expect(card(page, 'c-named').getByTestId('aiws-doc-summary')).toContainText('京都三日')
  await expect(card(page, 'c-plain').getByTestId('aiws-doc-title')).toHaveText('没有标题的一段话')
  await expect(card(page, 'c-plain').getByTestId('aiws-doc-summary')).toHaveText('后面一段')
  await expect(card(page, 'c-photos').getByTestId('aiws-doc-title')).toHaveText('未命名文档')
  await expect(card(page, 'c-photos')).toContainText('只有图片')
  await expect(card(page, 'c-blank')).toContainText('还没有内容')
  expect(await page.evaluate(() => Object.keys(window.__aiwsTestHooks?.editors ?? {}))).toEqual([])
  await expect(page.locator('.aiws-prose')).toHaveCount(0)
  // the summary is not written anywhere
  expect((await api.outline(ALICE, ws.workspace_id) as Json[]).find((entity) => entity.entity_id === 'plain').title ?? null).toBeNull()
})

test('DOC02 a card opens over the canvas, is written in, and going back leaves the canvas as it was; opened again it is where it was', async ({ api, user }) => {
  const ws = await api.freeCanvas(ALICE, `doc02 ${Date.now()}`)
  await commit(api, ws, [createDoc('long', [h('l-h', '长文'), ...LONG]), show('c-long', 'long', { x: 120, y: 80 }, CARD), show('c-other', 'long', { x: 520, y: 80 }, CARD)])
  const page = await user(ALICE, ws.workspace_id)
  await expect(card(page, 'c-long').getByTestId('aiws-doc-title')).toHaveText('长文')
  // a click selects, dragging moves, neither opens
  await card(page, 'c-long').getByTestId('aiws-doc-title').click()
  await expect(page_(page)).toHaveCount(0)
  const before = await camera(page)
  await card(page, 'c-long').getByTestId('aiws-doc-open-c-long').click()
  await expect(page_(page)).toHaveAttribute('data-source-id', 'long')
  await expect(page.getByTestId('aiws-doc-name')).toHaveText('长文')
  await expect(editorIn(page, 'long')).toBeVisible()
  await expect(page.getByTestId('aiws-doc-undo')).toBeVisible()
  await expect(page.getByTestId('aiws-doc-tools').getByRole('button')).not.toHaveCount(2)
  await editorIn(page, 'long').locator('[data-block-id="l-40"]').click()
  await page.keyboard.press('End')
  await page.keyboard.type(' 写在展开里')
  await expect.poll(async () => words(await api.ast(ALICE, ws.workspace_id, 'long'))).toContain('回来的时候是不是还在原处。 写在展开里')
  await expect(page.getByTestId('aiws-doc-saved')).toHaveAttribute('data-state', 'committed')
  const top = () => editorIn(page, 'long').locator('[data-block-id="l-40"]').evaluate((el) => Math.round(el.getBoundingClientRect().top))
  const was = await top()
  await page.getByTestId('aiws-doc-back').click()
  await expect(page_(page)).toHaveCount(0)
  expect(await camera(page)).toBe(before)
  await expect(block(page, 'c-long')).toHaveClass(/is-selected/)
  // by the keyboard: Enter on the selected card
  await page.keyboard.press('Enter')
  await expect(editorIn(page, 'long')).toBeFocused()
  expect(Math.abs(await top() - was)).toBeLessThan(4)
  await page.keyboard.type('。')
  await expect.poll(async () => words(await api.ast(ALICE, ws.workspace_id, 'long'))).toContain('写在展开里。')
  await page.keyboard.press('Escape')
  await expect(page_(page)).toHaveCount(0)
  await expectAllCommitted(page)
})

test('DOC03 a new document: found by its old name, written in at once; left empty it goes with its data, Esc first gives the Block back', async ({ api, user }) => {
  const ws = await api.freeCanvas(ALICE, `doc03 ${Date.now()}`)
  const page = await user(ALICE, ws.workspace_id)
  await page.getByTestId('aiws-tool-catalog').click()
  await page.getByTestId('aiws-catalog').waitFor()
  for (const name of ['富文本', 'RichText', 'rich text', '文档']) {
    await page.locator('.aiws-catalog-search').fill(name)
    await expect(page.getByTestId('aiws-catalog-entry-block-richtext')).toContainText('文档')
  }
  await page.keyboard.press('Escape')
  await page.keyboard.press('Escape')
  const place = async (at: { x: number; y: number }) => {
    await page.getByTestId('aiws-tool-insert-richtext').click()
    await page.getByTestId('aiws-canvas').click({ position: at })
    await expect.poll(() => page.evaluate(() => document.activeElement?.classList.contains('ProseMirror'))).toBe(true)
  }
  await place({ x: 300, y: 260 })
  await expect.poll(async () => (await alive(api, ws, 'buckyos.richtext')).length).toBe(1)
  // Esc: selected, still there; a click on the canvas: gone, and nothing is left behind
  await page.keyboard.press('Escape')
  await expect(page.locator('.aiws-frame-block.is-selected')).toHaveCount(1)
  expect((await alive(api, ws, 'buckyos.richtext')).length).toBe(1)
  await page.getByTestId('aiws-canvas').click({ position: { x: 1200, y: 800 } })
  await expect.poll(async () => [(await alive(api, ws, 'buckyos.richtext')).length, (await alive(api, ws, 'buckyos.cell')).length]).toEqual([0, 0])
  // written and taken back again
  await place({ x: 300, y: 260 })
  await page.keyboard.type('想了想')
  for (let i = 0; i < 3; i++) await page.keyboard.press('Backspace')
  await page.getByTestId('aiws-canvas').click({ position: { x: 1200, y: 800 } })
  await expect.poll(async () => [(await alive(api, ws, 'buckyos.richtext')).length, (await alive(api, ws, 'buckyos.cell')).length]).toEqual([0, 0])
  // with a word in it, it stays
  await place({ x: 300, y: 260 })
  await page.keyboard.type('留下来')
  await page.getByTestId('aiws-canvas').click({ position: { x: 1200, y: 800 } })
  await expectAllCommitted(page)
  const [doc] = await alive(api, ws, 'buckyos.richtext')
  await expect.poll(async () => words(await api.ast(ALICE, ws.workspace_id, doc.entity_id))).toBe('留下来')
  // shown as a card from now on: a choice of this Block
  const [cell] = await alive(api, ws, 'buckyos.cell')
  await block(page, cell.entity_id).click()
  await page.getByTestId('aiws-near-document-display').click()
  await page.getByTestId('aiws-near-document-display-card').click()
  await expect(card(page, cell.entity_id).getByTestId('aiws-doc-title')).toHaveText('留下来')
  await expectAllCommitted(page)
  expect((await api.read(ALICE, ws.workspace_id, cell.entity_id)).content.payload.config.display).toBe('card')
})

test('DOC04 one document on two canvases: written once, a link leads to its paragraph, a gone paragraph says so, the way to its other places', async ({ api, user }) => {
  const ws = await api.freeCanvas(ALICE, `doc04 ${Date.now()}`)
  await commit(api, ws, [...canvas('second', '第二张'), createDoc('long', [h('l-h', '长文'), ...LONG]), show('c-a', 'long', { x: 120, y: 80, h: 500 }), show('c-b', 'long', { x: 120, y: 80 }, CARD, 'second')])
  const page = await user(ALICE, ws.workspace_id)
  // the text on the canvas is written where it stands: a double click, and Esc gives the Block back with all of it
  await block(page, 'c-a').locator('[data-block-id="l-1"]').dblclick()
  await expect(block(page, 'c-a').getByTestId('aiws-richtext-long')).toBeFocused()
  await page.keyboard.press('End')
  await page.keyboard.type('画布上写的')
  await page.keyboard.press('Escape')
  await expect(block(page, 'c-a')).toHaveClass(/is-selected/)
  await expect(block(page, 'c-a')).toContainText('画布上写的')
  // from its menu it opens over the canvas
  await page.getByTestId('aiws-near-more').click()
  await page.getByTestId('aiws-near-expand').click()
  await expect(editorIn(page, 'long')).toBeFocused()
  await editorIn(page, 'long').locator('[data-block-id="l-30"]').click()
  await page.getByTestId('aiws-doc-more').click()
  await page.getByTestId('aiws-doc-copy-place').click()
  const link = await page.evaluate(() => navigator.clipboard.readText())
  expect(new URL(link).searchParams.get('at')).toBe('l-30')
  await page.getByTestId('aiws-doc-places').click()
  await page.getByTestId('aiws-doc-go-c-b').click()
  await expect(page_(page)).toHaveCount(0)
  await expect(page.getByTestId('aiws-surface-name')).toContainText('第二张')
  await expect(card(page, 'c-b').getByTestId('aiws-doc-summary')).toContainText('画布上写的')
  // the link, in a window of its own
  const other = await page.context().newPage()
  await openWorkspacePage(other, ALICE, ws.workspace_id, 'free')
  await other.goto(link)
  await expect(editorIn(other, 'long').locator('[data-block-id="l-30"]')).toBeInViewport({ timeout: 30_000 })
  await expect(editorIn(other, 'long').locator('[data-block-id="l-1"]')).not.toBeInViewport()
  await other.goto(link.replace('l-30', 'l-999'))
  await expect(other.getByTestId('aiws-doc-missing')).toBeVisible({ timeout: 30_000 })
  await other.close()
})

test('DOC05 the right to read taken away, or the document deleted, while it is open: its words go at once; a reader reads', async ({ api, user }) => {
  const ws = await api.freeCanvas(ALICE, `doc05 ${Date.now()}`)
  await commit(api, ws, [createDoc('secret', [h('s-h', '预算'), p('s-1', '三百万')]), show('c-s', 'secret', { x: 120, y: 80 }, CARD), createDoc('other', [p('o-1', '另一份')]), show('c-o', 'other', { x: 520, y: 80 }, CARD)])
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read'] }] })
  const page = await user(BOB, ws.workspace_id)
  await card(page, 'c-s').getByTestId('aiws-doc-open-c-s').click()
  await expect(page_(page)).toHaveAttribute('data-editable', 'false')
  await expect(page.getByTestId('aiws-doc-saved')).toHaveText('只读')
  await expect(page.getByTestId('aiws-doc-undo')).toHaveCount(0)
  await expect(page_(page)).toContainText('三百万')
  await page.keyboard.type('写不进去')
  await expect(page_(page)).not.toContainText('写不进去')
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: 'secret', deny: ['read'] }] })
  await expect(page_(page)).toHaveAttribute('data-gone', 'true')
  await expect(page.locator('body')).not.toContainText('三百万')
  await page.getByTestId('aiws-doc-back').click()
  await expect(page.locator('body')).not.toContainText('三百万')
  await expect(page.locator('body')).not.toContainText('预算')
  // deleted by a colleague while it is read
  await card(page, 'c-o').getByTestId('aiws-doc-open-c-o').click()
  await expect(page_(page)).toContainText('另一份')
  await commit(api, ws, [{ op: 'entity.delete', entity_id: 'c-o', expect: { rev: (await api.read(ALICE, ws.workspace_id, 'c-o')).life_rev } }])
  await expect(page_(page)).toHaveAttribute('data-gone', 'true')
  await page.keyboard.press('Escape')
  await expect(page_(page)).toHaveCount(0)
})

test('DOC06 copies: on its canvas a separate one, on another the same one — told there, with a separate copy a press away; the menu names both; the last Block takes the text along', async ({ api, user }) => {
  const ws = await api.freeCanvas(ALICE, `doc06 ${Date.now()}`)
  const file = await api.uploadAsset(ALICE, ws.workspace_id, Buffer.from(PNG, 'base64'))
  await commit(api, ws, [
    ...canvas('second', '第二张'),
    { op: 'entity.create', entity_id: 'pic', type_id: 'buckyos.asset-ref', parent_id: 'free-content', order_key: 'a', payload: { object_id: file.object_id, file_name: 'temple.png', media_type: 'image/png', size: file.size } },
    createDoc('guide', [h('g-h', '京都'), p('g-1', '甲'), picture('g-p', 'pic')]), show('c-guide', 'guide', { x: 120, y: 80 }, CARD),
  ])
  const cells = async () => (await alive(api, ws, 'buckyos.cell')) as Json[]
  const page = await user(ALICE, ws.workspace_id)
  const corner = (id: string) => block(page, id).click({ position: { x: 6, y: 12 } })
  await corner('c-guide')
  await page.keyboard.press('Control+c')
  await page.keyboard.press('Control+v')
  await expect.poll(async () => new Set((await cells()).map((cell) => cell.source_id)).size).toBe(2)
  await expect(page.getByTestId('aiws-same-document')).toHaveCount(0)
  // the menu: the same document once more
  await corner('c-guide')
  await page.getByTestId('aiws-near-more').click()
  await expect(page.getByTestId('aiws-near-duplicate')).toContainText('创建独立副本')
  await page.getByTestId('aiws-near-document-again').click()
  await expect.poll(async () => (await cells()).filter((cell) => cell.source_id === 'guide').length).toBe(2)
  // on another canvas a paste is the same document, and says so
  await corner('c-guide')
  await page.keyboard.press('Control+c')
  await page.getByTestId('aiws-surface-switch').click()
  await page.getByTestId('aiws-surface-item-second').click()
  await expect(page.getByTestId('aiws-surface-name')).toContainText('第二张')
  await page.getByTestId('aiws-canvas').click({ position: { x: 700, y: 400 } })
  await page.keyboard.press('Control+v')
  await expect(page.getByTestId('aiws-same-document')).toContainText('同一份文档')
  const pasted = (await cells()).find((cell) => cell.parent_id === 'second')
  expect(pasted.source_id).toBe('guide')
  await page.getByTestId('aiws-same-document-separate').click()
  await expect(page.getByTestId('aiws-same-document')).toHaveCount(0)
  await expect.poll(async () => (await cells()).find((cell) => cell.entity_id === pasted.entity_id).source_id).not.toBe('guide')
  const own = (await cells()).find((cell) => cell.entity_id === pasted.entity_id).source_id
  await expect(card(page, pasted.entity_id).getByTestId('aiws-doc-cover').locator('img')).toBeVisible()
  await card(page, pasted.entity_id).getByTestId(`aiws-doc-open-${pasted.entity_id}`).click()
  await editorIn(page, own).locator('[data-block-id]').nth(1).click()
  await page.keyboard.press('End')
  await page.keyboard.type('乙')
  await expect.poll(async () => words(await api.ast(ALICE, ws.workspace_id, own))).toBe('京都甲乙')
  expect(words(await api.ast(ALICE, ws.workspace_id, 'guide'))).toBe('京都甲')
  await page.keyboard.press('Escape')
  // the canvas that owns it: one of two Blocks deleted keeps the text, the picture and the copy
  await page.getByTestId('aiws-surface-switch').click()
  await page.getByTestId('aiws-surface-item-free').click()
  await corner('c-guide')
  await page.keyboard.press('Delete')
  await expect.poll(async () => (await cells()).filter((cell) => cell.source_id === 'guide').length).toBe(1)
  expect(words(await api.ast(ALICE, ws.workspace_id, 'guide'))).toBe('京都甲')
  const last = (await cells()).find((cell) => cell.source_id === 'guide')
  await corner(last.entity_id)
  await page.keyboard.press('Delete')
  await expect.poll(async () => (await alive(api, ws, 'buckyos.richtext')).some((doc: Json) => doc.entity_id === 'guide')).toBe(false)
  // the copy and its picture are still there
  expect(words(await api.ast(ALICE, ws.workspace_id, own))).toBe('京都甲乙')
  expect((await alive(api, ws, 'buckyos.asset-ref')).some((asset: Json) => asset.entity_id === 'pic')).toBe(true)
})

test('DOC07 deleting the canvas a document was made on, while another canvas shows it: named and held back, moved out on request', async ({ api, user }) => {
  const ws = await api.freeCanvas(ALICE, `doc07 ${Date.now()}`)
  await commit(api, ws, [...canvas('second', '第二张'), createDoc('guide', [h('g-h', '京都'), p('g-1', '甲')]), show('c-a', 'guide', { x: 120, y: 80 }, CARD), show('c-b', 'guide', { x: 120, y: 80 }, CARD, 'second')])
  const page = await user(ALICE, ws.workspace_id)
  await page.getByTestId('aiws-surface-switch').click()
  await page.getByTestId('aiws-surface-more-free').click()
  await page.getByTestId('aiws-surface-delete-free').click()
  await expect(page.getByTestId('aiws-surface-delete-dialog')).toBeVisible()
  await expect(page.getByTestId('aiws-surface-delete-confirm')).toHaveCount(0)
  await page.getByTestId('aiws-surface-delete-move').click()
  await expect.poll(async () => ((await api.outline(ALICE, ws.workspace_id)) as Json[]).some((entity) => entity.entity_id === 'free')).toBe(false)
  await expect(page.getByTestId('aiws-surface-name')).toContainText('第二张')
  await card(page, 'c-b').getByTestId('aiws-doc-open-c-b').click()
  await expect(editorIn(page, 'guide')).toContainText('甲')
})

test('DOC08 thirty cards: no editors, no document text in the page, few reads; far away and in an export they keep their names', async ({ api, user }) => {
  const ws = await api.freeCanvas(ALICE, `doc08 ${Date.now()}`)
  const thirty = Array.from({ length: 30 }, (_, i) => i + 1)
  await commit(api, ws, thirty.flatMap((i) => [
    createDoc(`doc-${i}a`, [h(`d${i}-h`, `攻略 ${i}`), ...Array.from({ length: 40 }, (_, k) => p(`d${i}-${k}`, `第 ${k + 1} 段，讲讲这一站怎么走、吃什么。`))]),
    show(`c-${i}`, `doc-${i}a`, { x: 40 + ((i - 1) % 6) * 250, y: 40 + Math.floor((i - 1) / 6) * 170, w: 230, h: 150 }, CARD),
  ]))
  const reads: string[] = []
  const page = await user(ALICE, ws.workspace_id, async (page, token, id) => {
    page.on('request', (request) => {
      if (request.method() !== 'POST') return
      const body = request.postData() ?? ''
      const method = /"method":"([\w.]+)"/.exec(body)?.[1]
      if (method?.startsWith('doc.')) reads.push(method)
    })
    await openCanvas(page, token, id)
  })
  await page.keyboard.press('Shift+1')
  for (const i of thirty) await expect(card(page, `c-${i}`).getByTestId('aiws-doc-title')).toHaveText(`攻略 ${i}`)
  const state = await page.evaluate(() => ({ editors: Object.keys(window.__aiwsTestHooks?.editors ?? {}).length, prose: document.querySelectorAll('.aiws-prose').length, blocks: document.querySelectorAll('.aiws-prose [data-block-id]').length }))
  expect(state).toEqual({ editors: 0, prose: 0, blocks: 0 })
  expect(reads.filter((method) => method.startsWith('doc.collab') || method.includes('collab'))).toEqual([])
  expect(reads.length).toBeLessThan(40)
  const box = (await page.getByTestId('aiws-canvas').boundingBox())!
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
  await page.keyboard.down('Control')
  for (let i = 0; i < 12; i++) await page.mouse.wheel(0, 240)
  await page.keyboard.up('Control')
  await expect(block(page, 'c-7')).toContainText('攻略 7')
  await expect(page.getByTestId('aiws-canvas')).not.toContainText('richtext')
})

test('DOC09 comments on a document that is open: on its words, listed beside it, and still there on the canvas', async ({ api, user }) => {
  const ws = await api.freeCanvas(ALICE, `doc09 ${Date.now()}`)
  await commit(api, ws, [createDoc('guide', [h('g-h', '京都'), p('g-1', '清水寺早上人少')]), show('c-guide', 'guide', { x: 120, y: 80 })])
  const page = await user(ALICE, ws.workspace_id)
  await block(page, 'c-guide').click()
  await page.getByTestId('aiws-near-more').click()
  await page.getByTestId('aiws-near-expand').click()
  await expect(page.getByTestId('aiws-doc-name')).toHaveText('京都')
  const first = editorIn(page, 'guide').locator('[data-block-id="g-1"]')
  await first.click()
  await page.keyboard.press('Home')
  await page.keyboard.down('Shift')
  for (let i = 0; i < 3; i++) await page.keyboard.press('ArrowRight')
  await page.keyboard.up('Shift')
  await page.getByTestId('aiws-doc-tools').getByTestId('aiws-near-annotate-text').click()
  await expect(page.getByTestId('aiws-doc-comments-panel').getByTestId('aiws-annotation-draft-target')).toContainText('「清水寺」')
  await page.getByLabel('评论内容').fill('几点开门')
  await page.getByTestId('aiws-annotation-save').click()
  await expect(page.getByTestId('aiws-doc-comment-count')).toHaveText('1')
  await expect(first.locator('.aiws-anno-range')).toHaveText('清水寺')
  await page.getByTestId('aiws-doc-back').click()
  await expect(page_(page)).toHaveCount(0)
  await block(page, 'c-guide').locator('[data-block-id="g-1"]').dblclick()
  await expect(block(page, 'c-guide').locator('.aiws-anno-range')).toHaveText('清水寺')
})

test('DOC11 a note turned into a document: previewed, the picked conclusions in it, on the chosen canvas, linked both ways; pressed again it opens; the discussion is untouched; a commenter cannot', async ({ api, user }) => {
  const ws = await api.freeCanvas(ALICE, `doc11 ${Date.now()}`)
  const file = await api.uploadAsset(ALICE, ws.workspace_id, Buffer.from(PNG, 'base64'))
  const reply = (id: string, body: string) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.annotation', parent_id: 'free-content', order_key: key(), payload: { kind: 'note', body, target: { entity_id: 'note' } } })
  await commit(api, ws, [
    ...canvas('second', '第二张'),
    { op: 'entity.create', entity_id: 'pic', type_id: 'buckyos.asset-ref', parent_id: 'free-content', order_key: 'a', payload: { object_id: file.object_id, file_name: 'temple.png', media_type: 'image/png', size: file.size } },
    { op: 'entity.create', entity_id: 'note', type_id: 'buckyos.annotation', parent_id: 'free-content', order_key: key(), payload: { kind: 'note', body: '第一天去哪\n上午和下午各一处', image_ref: { entity_id: 'pic' }, resolution: { text: '上午清水寺' } } },
    { op: 'entity.create', entity_id: 'note-cell', type_id: 'buckyos.cell', parent_id: 'free', order_key: key(), placement: { x: 100, y: 100, w: 220, h: 220 }, payload: { view: { type: 'note', version: 2 }, source_ref: { entity_id: 'note' } } },
    reply('r-1', '下午岚山'), reply('r-2', '我随便'),
  ])
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read', 'comment'] }] })
  const discussion = async () => (await Promise.all(['note', 'note-cell', 'r-1', 'r-2'].map((id) => api.read(ALICE, ws.workspace_id, id)))).map((read) => JSON.stringify(read.content))
  const before = await discussion()

  const bob = await user(BOB, ws.workspace_id)
  await bob.getByTestId('aiws-note-replies-note').click()
  await expect(bob.getByTestId('aiws-discussion')).toContainText('下午岚山')
  await expect(bob.getByTestId('aiws-note-to-document')).toHaveCount(0)

  const page = await user(ALICE, ws.workspace_id)
  const start = async () => {
    await page.getByTestId('aiws-note-replies-note').click()
    await page.getByTestId('aiws-note-to-document').click()
  }
  await start()
  const dialog = page.getByTestId('aiws-note-document')
  const preview = page.getByTestId('aiws-note-document-preview')
  await expect(page.getByTestId('aiws-note-document-title')).toHaveValue('第一天去哪')
  await expect(preview).toContainText('上午和下午各一处')
  await expect(preview).toContainText('上午清水寺')
  await expect(preview).not.toContainText('下午岚山')
  await expect(preview.locator('img')).toBeVisible()
  await page.getByTestId('aiws-note-document-pick-r-1').check()
  await expect(preview).toContainText('下午岚山')
  await expect(preview.locator('img')).toBeVisible()
  // taken back: nothing was made, nothing was said
  const head = await api.headSeq(ALICE, ws.workspace_id)
  await page.keyboard.press('Escape')
  await expect(dialog).toHaveCount(0)
  await expect(page.getByTestId('aiws-discussion')).toBeVisible()
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head)

  await page.getByTestId('aiws-note-to-document').click()
  await page.getByTestId('aiws-note-document-pick-r-1').check()
  await page.getByTestId('aiws-note-document-canvas').selectOption('free')
  await page.getByTestId('aiws-note-document-create').click()
  await expect(page_(page)).toBeVisible()
  await expect(page.getByTestId('aiws-discussion')).toHaveCount(0)
  await expect(page_(page)).toContainText('下午岚山')
  await expect(page_(page)).not.toContainText('我随便')
  const [made] = await alive(api, ws, 'buckyos.richtext')
  const doc = await api.ast(ALICE, ws.workspace_id, made.entity_id)
  const image = (doc.content as Json[]).find((node) => node.type === 'image').attrs.ref.entity_id
  expect(image).not.toBe('pic')
  expect(await discussion()).toEqual(before)
  const cell = (await alive(api, ws, 'buckyos.cell')).find((one) => one.source_id === made.entity_id) as Json
  expect(cell.parent_id).toBe('free')
  expect(cell.placement.x).toBeGreaterThanOrEqual(320)
  // back to the discussion from the document
  await page_(page).locator('.aiws-object-link').click({ modifiers: ['Control'] })
  await expect(page.getByTestId('aiws-discussion')).toContainText('我随便')
  await page.getByTestId('aiws-annotations-filter-clear').click()
  await page.getByTestId('aiws-doc-back').click()
  await expect(card(page, cell.entity_id).getByTestId('aiws-doc-title')).toHaveText('第一天去哪')
  // again: the one that is there
  await page.getByTestId('aiws-note-replies-note').click()
  await expect(page.getByTestId('aiws-note-to-document')).toContainText('打开整理出的文档')
  await page.getByTestId('aiws-note-to-document').click()
  await expect(page_(page)).toHaveAttribute('data-source-id', made.entity_id)
  expect((await alive(api, ws, 'buckyos.richtext')).length).toBe(1)
  // the note and its picture go: the document keeps its own
  const read = await api.read(ALICE, ws.workspace_id, 'note-cell')
  await commit(api, ws, [{ op: 'entity.delete', entity_id: 'note-cell', expect: { rev: read.life_rev } }])
  await expect(page_(page).locator('.aiws-picture img')).toBeVisible()
})

// eslint-disable-next-line @typescript-eslint/no-unused-vars -- the browser comes from the project, the rest is the phone
const { defaultBrowserType, ...pixel } = devices['Pixel 7']
base('DOC10 on a phone a card opens full screen, is written in with the format bar, and Back leads to the canvas', async ({ api, browser }) => {
  const ws = await api.freeCanvas(ALICE, `doc10 ${Date.now()}`)
  await commit(api, ws, [createDoc('guide', [h('g-h', '京都'), p('g-1', '清水寺')]), show('c-guide', 'guide', { x: 20, y: 60 }, CARD)])
  const context = await browser.newContext(pixel)
  const page = await context.newPage()
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(String(error)))
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'free')
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-phone', 'true')
  await card(page, 'c-guide').getByTestId('aiws-doc-open-c-guide').tap()
  const full = page.getByTestId('aiws-phone-expand')
  await expect(full).toHaveAttribute('data-source-id', 'guide')
  await expect(phoneRow(page).getByTestId('mobile-header-title')).toHaveText('京都')
  await full.locator('[data-block-id="g-1"]').tap()
  await expect(page.getByTestId('aiws-format-bar')).toBeVisible()
  await page.keyboard.press('End')
  await page.keyboard.type('，早上去')
  await expect.poll(async () => words(await api.ast(ALICE, ws.workspace_id, 'guide'))).toBe('京都清水寺，早上去')
  await phoneRow(page).getByTestId('mobile-header-back').tap()
  await expect(full).toHaveCount(0)
  await expect(card(page, 'c-guide').getByTestId('aiws-doc-summary')).toHaveText('清水寺，早上去')
  expect(errors).toEqual([])
  await context.close()
})

const flowPage = (id: string, title: string, order = 'd') => canvas(id, title, order).map((op) => (op.entity_id === id ? { ...op, payload: { ...op.payload, layout: { mode: 'flow' } } } : op))
const onPage = (cell: string, source: string, surface: string, view: Json = { type: 'richtext' }, more: Json = {}) => ({ op: 'entity.create', entity_id: cell, type_id: 'buckyos.cell', parent_id: surface, order_key: key(), payload: { view, source_ref: { entity_id: source }, ...more } })
const toDocument = async (page: Page, surface: string) => {
  await page.getByTestId('aiws-surface-switch').click()
  await page.getByTestId(`aiws-surface-more-${surface}`).click()
  await page.getByTestId(`aiws-surface-to-document-${surface}`).click()
}

test('DOC12 a flow page of text and pictures made into a document: what goes in and what stays is listed first; one card more on the canvas, its own pictures, the page and its comments untouched', async ({ api, user }) => {
  const ws = await api.freeCanvas(ALICE, `doc12 ${Date.now()}`)
  const file = await api.uploadAsset(ALICE, ws.workspace_id, Buffer.from(PNG, 'base64'))
  const asset = (id: string) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.asset-ref', parent_id: 'day-content', order_key: key(), payload: { object_id: file.object_id, file_name: `${id}.png`, media_type: 'image/png', size: file.size } })
  await commit(api, ws, [
    ...flowPage('day', '第一天'),
    createDoc('gone', [p('x-1')]),
    asset('pic-a'), asset('pic-b'),
    createDoc('one', [p('a-1', '清水寺早上人少。'), { type: 'paragraph', attrs: { block_id: 'a-2' }, content: [say('见 '), { type: 'object_link', attrs: { ref: { entity_id: 'gone' }, label: '旧清单' } }] }], 'day-content'),
    createDoc('two', [h('a-1', '下午', 2), p('b-2', '去岚山。'), picture('b-3', 'pic-b')], 'day-content'),
    createDoc('three', [p('c-1', '晚上回酒店。')], 'day-content'),
    onPage('c-one', 'one', 'day'), onPage('c-pic', 'pic-a', 'day', { type: 'asset' }, { title: '清晨的寺' }),
    { op: 'entity.create', entity_id: 'group', type_id: 'buckyos.container', parent_id: 'day', order_key: key(), payload: { kind: 'group', title: '后半天' } },
    onPage('c-two', 'two', 'group'), onPage('c-three', 'three', 'day'),
    createDoc('plan', [{ type: 'paragraph', attrs: { block_id: 'p-1' }, content: [{ type: 'object_link', attrs: { ref: { entity_id: 'day' }, label: '第一天' } }] }]),
    show('c-plan', 'plan', { x: 40, y: 40 }, CARD), show('c-three-too', 'three', { x: 420, y: 40 }),
    { op: 'entity.create', entity_id: 'said', type_id: 'buckyos.annotation', parent_id: 'day-content', order_key: key(), payload: { kind: 'note', body: '几点出发？', target: { entity_id: 'one' } } },
  ])
  const { life_rev } = await api.read(ALICE, ws.workspace_id, 'gone')
  await commit(api, ws, [{ op: 'entity.delete', entity_id: 'gone', expect: { rev: life_rev } }])
  const stays = async () => (await Promise.all(['day', 'c-one', 'one', 'c-pic', 'two', 'c-two', 'three', 'c-three', 'said', 'plan'].map((id) => api.read(ALICE, ws.workspace_id, id)))).map((read) => JSON.stringify(read.content))
  const before = await stays()
  const surfaces = async () => (await alive(api, ws, 'buckyos.container')).filter((entity) => entity.kind === 'surface').map((entity) => entity.entity_id).sort()

  const page = await user(ALICE, ws.workspace_id)
  await toDocument(page, 'day')
  const dialog = page.getByTestId('aiws-page-document')
  const facts = page.getByTestId('aiws-page-document-facts')
  await expect(page.getByTestId('aiws-page-document-title')).toHaveValue('第一天')
  await expect(facts).toContainText('标题 2 个，图片 2 张')
  for (const [kind, count] of [['comments', 1], ['incoming', 1], ['shared', 1], ['links', 1]] as const) await expect(facts.locator(`li[data-kind="${kind}"]`)).toContainText(`${count}`)
  await expect(facts.locator('li')).toHaveCount(4)
  await expect(page.getByTestId('aiws-page-document-preview')).toContainText('晚上回酒店')
  await expect(page.getByTestId('aiws-page-document-canvas')).toHaveValue('free')
  expect(await stays()).toEqual(before)
  await page.getByTestId('aiws-page-document-unlist').check()
  await page.getByTestId('aiws-page-document-create').click()
  await expect(dialog).toHaveCount(0)

  expect(await surfaces()).toEqual(['day', 'free'])
  const cell = (await alive(api, ws, 'buckyos.cell')).find((one) => one.parent_id === 'free' && !['c-plan', 'c-three-too'].includes(one.entity_id)) as Json
  await expect(card(page, cell.entity_id).getByTestId('aiws-doc-title')).toHaveText('第一天')
  const doc = await api.ast(ALICE, ws.workspace_id, cell.source_id)
  expect((doc.content as Json[]).map((node) => (node.type === 'image' ? `[${node.attrs.caption ?? ''}]` : words(node)))).toEqual(['第一天', '清水寺早上人少。', '见 旧清单', '[清晨的寺]', '后半天', '下午', '去岚山。', '[]', '晚上回酒店。', '来自页面：'])
  const ids = (doc.content as Json[]).map((node) => node.attrs.block_id)
  expect(new Set(ids).size).toBe(ids.length)
  const pictures = (doc.content as Json[]).filter((node) => node.type === 'image').map((node) => node.attrs.ref.entity_id)
  expect(pictures.some((id) => ['pic-a', 'pic-b'].includes(id))).toBe(false)
  expect((await stays()).slice(1)).toEqual(before.slice(1))
  expect((await alive(api, ws, 'buckyos.container')).find((entity) => entity.entity_id === 'day')).toMatchObject({ unlisted: true, title: '第一天' })
  // the way back to the page
  await page.getByTestId(`aiws-doc-open-${cell.entity_id}`).click()
  await page_(page).locator('.aiws-object-link').last().click({ modifiers: ['Control'] })
  await expect(page.getByTestId('aiws-flow')).toContainText('清水寺早上人少')
  // taken back in one step
  await page.keyboard.press('ControlOrMeta+z')
  await expect.poll(async () => (await alive(api, ws, 'buckyos.richtext')).map((entity) => entity.entity_id).sort()).toEqual(['one', 'plan', 'three', 'two'])
})

test('DOC13 a page with a table, or with permissions of its own, is not merged: it says why and nothing is written', async ({ api, user }) => {
  const ws = await api.freeCanvas(ALICE, `doc13 ${Date.now()}`)
  await commit(api, ws, [
    ...flowPage('mixed', '清单页', 'd'), ...flowPage('closed', '内部页', 'e'),
    createDoc('m-1', [p('a-1', '要带的东西')], 'mixed-content'), createDoc('s-1', [p('a-1', '只给几个人看')], 'closed-content'),
    { op: 'entity.create', entity_id: 'items', type_id: 'buckyos.table-source', parent_id: 'mixed-content', order_key: key(), name: '物品', payload: { fields: [{ field_id: 'f-1', name: '名称', type: 'text' }] } },
    onPage('c-m', 'm-1', 'mixed'), onPage('c-t', 'items', 'mixed', { type: 'table' }), onPage('c-s', 's-1', 'closed'),
  ])
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: 'closed', allow: ['read'] }] })
  const head = await api.headSeq(ALICE, ws.workspace_id)
  const page = await user(ALICE, ws.workspace_id)
  const refused = page.getByTestId('aiws-page-document-refused')
  for (const [surface, kind] of [['mixed', 'others'], ['closed', 'permissions']] as const) {
    await toDocument(page, surface)
    await expect(refused.locator('li')).toHaveCount(1)
    await expect(refused.locator(`li[data-kind="${kind}"]`)).toBeVisible()
    await expect(page.getByTestId('aiws-page-document-create')).toHaveCount(0)
    await page.keyboard.press('Escape')
    await expect(page.getByTestId('aiws-page-document')).toHaveCount(0)
  }
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head)
})

test('DOC14 a document grows into a canvas: the new page shows the same text, written once for both', async ({ api, user }) => {
  const ws = await api.freeCanvas(ALICE, `doc14 ${Date.now()}`)
  await commit(api, ws, [createDoc('guide', [h('g-h', '京都三日'), p('g-1', '清水寺早上人少。')]), show('c-guide', 'guide', { x: 40, y: 40 }, CARD)])
  const page = await user(ALICE, ws.workspace_id)
  await block(page, 'c-guide').click({ button: 'right' })
  await page.getByRole('menuitem', { name: '扩展为画布' }).click()
  await expect(page.getByTestId('aiws-flow')).toContainText('清水寺早上人少')
  const cells = await alive(api, ws, 'buckyos.cell')
  expect(cells.map((cell) => cell.source_id)).toEqual(['guide', 'guide'])
  expect((await alive(api, ws, 'buckyos.richtext')).map((entity) => entity.entity_id)).toEqual(['guide'])
  const grown = (await alive(api, ws, 'buckyos.container')).find((entity) => entity.kind === 'surface' && entity.entity_id !== 'free')
  expect(grown).toMatchObject({ title: '京都三日', layout: { mode: 'flow' } })
})

test('DOC15 thirty guides with two pictures each, written on one canvas: thirty Blocks more and not one canvas; one of them on a second canvas, written in from a phone, everyone back where they were', async ({ api, user, browser }) => {
  test.setTimeout(420_000)
  const ws = await api.freeCanvas(ALICE, `doc15 ${Date.now()}`)
  await commit(api, ws, canvas('second', '第二张'))
  const surfaces = async () => (await alive(api, ws, 'buckyos.container')).filter((entity) => entity.kind === 'surface').map((entity) => entity.entity_id).sort()
  const before = await surfaces()
  const page = await user(ALICE, ws.workspace_id)
  const paste = (name: string) => page.evaluate(async ({ name, png }) => {
    await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
    const data = new DataTransfer()
    data.items.add(new File([Uint8Array.from(atob(png), (c) => c.charCodeAt(0)), name], name, { type: 'image/png' }))
    document.activeElement?.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
  }, { name, png: PNG })
  const thirty = Array.from({ length: 30 }, (_, i) => i + 1)
  const box = (await page.getByTestId('aiws-canvas').boundingBox())!
  for (const i of thirty) {
    await page.getByTestId('aiws-tool-insert-richtext').click()
    await page.getByTestId('aiws-canvas').click({ position: { x: 400, y: 260 } })
    await expect.poll(() => page.evaluate(() => document.activeElement?.classList.contains('ProseMirror'))).toBe(true)
    await page.keyboard.type(`# 攻略 ${i}`)
    await page.keyboard.press('Enter')
    await page.keyboard.type('早上出发')
    await paste(`morning-${i}.png`)
    await page.keyboard.type('下午换个地方')
    await paste(`afternoon-${i}.png`)
    await page.keyboard.type('晚上回来')
    await page.keyboard.press('Escape')
    await page.keyboard.press('Escape')
    await expect.poll(async () => (await alive(api, ws, 'buckyos.asset-ref')).length).toBe(i * 2)
    await page.mouse.move(box.x + 900, box.y + 600)
    await page.mouse.wheel(0, 900)
  }
  await expectAllCommitted(page)
  expect(await surfaces()).toEqual(before)
  const cells = await alive(api, ws, 'buckyos.cell')
  expect(cells).toHaveLength(30)
  expect(new Set(cells.map((cell) => `${cell.parent_id} ${cell.view_type}`))).toEqual(new Set(['free richtext']))
  const held = new Set<string>()
  for (const cell of cells) {
    const { content } = await api.ast(ALICE, ws.workspace_id, cell.source_id) as Json
    expect(content.map((node: Json) => (node.type === 'image' ? '[图]' : words(node))).join('|')).toMatch(/^攻略 \d+\|早上出发\|\[图\]\|下午换个地方\|\[图\]\|晚上回来$/)
    for (const node of content) if (node.type === 'image') held.add(node.attrs.ref.entity_id)
  }
  expect(held.size).toBe(60)

  // one of them on the second canvas too
  await page.mouse.wheel(0, -900)
  const last = cells.reduce((a, b) => (b.placement.y > a.placement.y ? b : a))
  await block(page, last.entity_id).click({ position: { x: 4, y: 4 } })
  await page.keyboard.press('Control+c')
  await page.getByTestId('aiws-surface-switch').click()
  await page.getByTestId('aiws-surface-item-second').click()
  await expect(page.getByTestId('aiws-surface-name')).toContainText('第二张')
  await page.getByTestId('aiws-canvas').click({ position: { x: 700, y: 400 } })
  await page.keyboard.press('Control+v')
  await expect.poll(async () => (await alive(api, ws, 'buckyos.cell')).filter((cell) => cell.source_id === last.source_id).map((cell) => cell.parent_id).sort()).toEqual(['free', 'second'])
  const there = (await alive(api, ws, 'buckyos.cell')).find((cell) => cell.parent_id === 'second') as Json

  // written in from a phone, which goes back to where it was
  const context = await browser.newContext(pixel)
  const phone = await context.newPage()
  const errors: string[] = []
  phone.on('pageerror', (error) => errors.push(String(error)))
  await openWorkspacePage(phone, ALICE, ws.workspace_id, 'second')
  await expect(phone.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')
  await block(phone, there.entity_id).tap()
  const stood = await camera(phone)
  await phone.getByTestId('aiws-ctxwin').getByTestId('aiws-ctxwin-expand').tap()
  const full = phone.getByTestId('aiws-phone-expand')
  await full.getByText('晚上回来').tap()
  await phone.keyboard.press('End')
  await phone.keyboard.type('，早点睡')
  await expect.poll(async () => words(await api.ast(ALICE, ws.workspace_id, last.source_id))).toContain('晚上回来，早点睡')
  await phoneRow(phone).getByTestId('mobile-header-back').tap()
  await expect(full).toHaveCount(0)
  expect(await camera(phone)).toBe(stood)
  await expect(block(phone, there.entity_id)).toContainText('晚上回来，早点睡')
  expect(errors).toEqual([])
  await context.close()

  // the same on the computer, on both canvases
  await expect(block(page, there.entity_id)).toContainText('晚上回来，早点睡')
  await page.getByTestId('aiws-surface-switch').click()
  await page.getByTestId('aiws-surface-item-free').click()
  await expect(block(page, last.entity_id)).toContainText('晚上回来，早点睡')
  await block(page, last.entity_id).click({ position: { x: 4, y: 4 } })
  const at = await camera(page)
  await page.getByTestId('aiws-near-more').click()
  await page.getByTestId('aiws-near-expand').click()
  await expect(page_(page)).toHaveAttribute('data-source-id', last.source_id)
  await page.getByTestId('aiws-doc-back').click()
  await expect(page_(page)).toHaveCount(0)
  expect(await camera(page)).toBe(at)
  expect(await surfaces()).toEqual(before)
  expect(await alive(api, ws, 'buckyos.cell')).toHaveLength(31)
})
