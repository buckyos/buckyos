/* The tools of a rich text where the selection is (notepads/aiws-richtext-webeditor-todo.md §2.2, §2.3): the format
 * bubble on a canvas and on a document's page, and the text's own menu by the right mouse button and the menu keys. */

import type { BrowserContext, Page } from '@playwright/test'
import type {} from '../../src/app/aiworkspace/api/testHooks'
import { expect, expectAllCommitted, openCanvas, openWorkspace, test as base, type Api } from './fixtures'
import { renderPackage } from './print-package'

const ALICE = 'tok-alice'
const PNG = 'iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII='

// The backend's JSON results are inspected ad hoc.
// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any

/** Pages whose uncaught errors fail the test. */
const test = base.extend<{ user: (workspaceId: string, permissions?: string[]) => Promise<Page> }>({
  user: async ({ browser }, use) => {
    const errors: string[] = []
    const contexts: BrowserContext[] = []
    await use(async (workspaceId, permissions = []) => {
      const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, permissions })
      contexts.push(context)
      context.on('page', (page) => page.on('pageerror', (error) => errors.push(String(error))))
      const page = await context.newPage()
      await openCanvas(page, ALICE, workspaceId)
      return page
    })
    for (const context of contexts) await context.close()
    expect(errors).toEqual([])
  },
})

const words = (value: string, ...marks: Json[]) => ({ type: 'text', text: value, ...(marks.length ? { marks } : {}) })
const p = (id: string, ...content: Json[]) => ({ type: 'paragraph', attrs: { block_id: id }, content })
const LINK = { type: 'link', attrs: { href: 'https://example.com/map' } }

/** A free canvas with one card of a text: two paragraphs, one with a link, a picture, a last paragraph. */
async function card(api: Api, title: string, config: Json = null, last: Json = p('g-4', words('最后一段写在这里'))) {
  const ws = await api.freeCanvas(ALICE, `${title} ${Date.now()}`)
  const file = await api.uploadAsset(ALICE, ws.workspace_id, Buffer.from(PNG, 'base64'))
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'pic', type_id: 'buckyos.asset-ref', parent_id: 'free-content', order_key: 'a', payload: { object_id: file.object_id, file_name: 'pic.png', media_type: 'image/png', size: file.size } },
    { op: 'entity.create', entity_id: 'guide', type_id: 'buckyos.richtext', parent_id: 'free-content', order_key: 'b', payload: { content: { type: 'doc', content: [
      p('g-1', words('从东口出站沿河走到桥头')), p('g-2', words('地图见'), words('官网', LINK), words('首页')), { type: 'image', attrs: { block_id: 'g-3', ref: { entity_id: 'pic' } } }, last,
    ] } } },
    { op: 'entity.create', entity_id: 'one', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'b', placement: { x: 80, y: 200, w: 460, h: 460 }, payload: { view: { type: 'richtext' }, source_ref: { entity_id: 'guide' }, ...(config ? { config } : {}) } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return ws
}

const editor = (page: Page) => page.getByTestId('aiws-richtext-guide')
const bubble = (page: Page) => page.getByTestId('aiws-format-bubble')
const menu = (page: Page) => page.getByTestId('aiws-text-menu')
const editorDoc = (page: Page): Promise<Json> => page.evaluate(() => window.__aiwsTestHooks?.editors.guide?.() as object)
/** The pieces of a paragraph: its words with the marks on them. */
const pieces = async (page: Page, id: string): Promise<string[]> => ((await editorDoc(page)).content as Json[]).find((node) => node.attrs?.block_id === id).content.map((leaf: Json) => `${leaf.text}${(leaf.marks ?? []).map((mark: Json) => `:${mark.type}${mark.attrs?.color ? `=${mark.attrs.color}` : ''}`).join('')}`)

/** Type in the card: the caret is in it. */
async function edit(page: Page) {
  const at = await page.getByTestId('aiws-block-one').boundingBox()
  if (!at) throw new Error('no card')
  await page.mouse.dblclick(at.x + 300, at.y + 400)
  await expect(editor(page)).toBeFocused()
}

/** The browser's selection inside one paragraph, as text offsets. */
const selection = (page: Page, id: string) => page.evaluate((blockId) => {
  const el = document.querySelector(`[data-testid="aiws-richtext-guide"] [data-block-id="${blockId}"]`)
  const sel = window.getSelection()
  if (!el || !sel || !sel.anchorNode || !sel.focusNode || !el.contains(sel.anchorNode) || !el.contains(sel.focusNode)) return null
  const at = (node: Node, offset: number) => { const range = document.createRange(); range.setStart(el, 0); range.setEnd(node, offset); return range.toString().length }
  return { anchor: at(sel.anchorNode, sel.anchorOffset), head: at(sel.focusNode, sel.focusOffset) }
}, id)

/** Where `count` characters of a paragraph are on the screen. */
const chars = (page: Page, id: string, from: number, count: number) => page.evaluate(([blockId, start, length]) => {
  const el = document.querySelector(`[data-testid="aiws-richtext-guide"] [data-block-id="${blockId}"]`)
  if (!el) throw new Error(`no paragraph ${blockId}`)
  const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT)
  const range = document.createRange()
  let seen = 0
  let started = false
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const size = node.textContent?.length ?? 0
    if (!started && start < seen + size) { range.setStart(node, start - seen); started = true }
    if (started && start + length <= seen + size) { range.setEnd(node, start + length - seen); break }
    seen += size
  }
  const box = range.getBoundingClientRect()
  return { left: box.left, right: box.right, top: box.top, bottom: box.bottom, x: (box.left + box.right) / 2, y: (box.top + box.bottom) / 2 }
}, [id, from, count] as const)

/** Drag the mouse over `count` characters; `release` false leaves the button down. */
async function drag(page: Page, id: string, from: number, count: number, release = true) {
  const at = await chars(page, id, from, count)
  await page.mouse.move(at.left + 1, at.y)
  await page.mouse.down()
  await page.mouse.move(at.right - 1, at.y, { steps: 6 })
  await expect.poll(() => selection(page, id)).toEqual({ anchor: from, head: from + count })
  if (release) await page.mouse.up()
  return at
}

const apart = (a: { x: number; y: number; width: number; height: number }, b: { x: number; y: number; width: number; height: number }) => a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y

test('WM01 on a canvas the character formats come to the selection when the mouse lets go; the paragraph tools stay in the near toolbar', async ({ api, user }) => {
  const ws = await card(api, 'wm01')
  const page = await user(ws.workspace_id)
  await edit(page)
  const near = page.getByTestId('aiws-near-toolbar')
  // a caret alone: the near toolbar has everything, nothing floats
  await expect(near.getByTestId('aiws-near-block-type')).toBeVisible()
  await expect(near.getByTestId('aiws-near-bold')).toBeVisible()
  await expect(bubble(page)).toHaveCount(0)

  const at = await drag(page, 'g-4', 1, 3, false)
  await page.waitForTimeout(300)
  await expect(bubble(page)).toHaveCount(0)
  await page.mouse.up()
  await expect(bubble(page)).toBeVisible()
  await expect(bubble(page)).toHaveAttribute('data-side', 'above')
  const box = await bubble(page).boundingBox()
  if (!box) throw new Error('no bubble')
  expect(box.y + box.height).toBeLessThanOrEqual(at.top)
  expect(at.top - (box.y + box.height)).toBeLessThan(24)
  expect(Math.abs(box.x + box.width / 2 - at.x)).toBeLessThan(box.width)
  for (const id of ['bold', 'italic', 'strike', 'code', 'link', 'annotate-text']) await expect(bubble(page).getByTestId(`aiws-near-${id}`)).toBeVisible()
  for (const id of ['block-type', 'list', 'picture', 'markdown-source']) {
    await expect(bubble(page).getByTestId(`aiws-near-${id}`)).toHaveCount(0)
    await expect(near.getByTestId(`aiws-near-${id}`)).toBeVisible()
  }
  await bubble(page).getByTestId('aiws-near-bold').click()
  expect(await pieces(page, 'g-4')).toEqual(['最', '后一段:strong', '写在这里'])
  await expect(editor(page)).toBeFocused()
  expect(await selection(page, 'g-4')).toEqual({ anchor: 1, head: 4 })
  await expect(bubble(page).getByTestId('aiws-near-bold')).toHaveAttribute('aria-pressed', 'true')

  // on the Block's first line the bubble goes under the selection: the near toolbar is above it
  const first = await drag(page, 'g-1', 2, 3)
  await expect(bubble(page)).toHaveAttribute('data-side', 'below')
  const [under, bar] = [await bubble(page).boundingBox(), await near.boundingBox()]
  if (!under || !bar) throw new Error('no bubble or toolbar')
  expect(under.y).toBeGreaterThanOrEqual(first.bottom)
  expect(apart(under, bar)).toBe(true)

  // a finger's selection keeps to the system's handles: the tools are in the near toolbar
  await editor(page).dispatchEvent('pointerdown', { pointerType: 'touch', button: 0, bubbles: true })
  await page.keyboard.press('Shift+ArrowRight')
  await expect.poll(() => selection(page, 'g-1')).toEqual({ anchor: 2, head: 6 })
  await expect(bubble(page)).toHaveCount(0)
  // a picture has its tools in the near toolbar alone
  await editor(page).locator('figure.aiws-picture, .aiws-picture').first().click()
  await expect(near.getByTestId('aiws-near-picture-width')).toBeVisible()
  await expect(bubble(page)).toHaveCount(0)
  await expectAllCommitted(page)
})

test('WM02 the right mouse button opens the text’s own menu: the selection stays, a format goes to it alone, the Block’s menu is in it', async ({ api, user }) => {
  const ws = await card(api, 'wm02')
  const page = await user(ws.workspace_id)
  await edit(page)
  const at = await drag(page, 'g-4', 1, 3)
  await expect(bubble(page)).toBeVisible()
  await page.mouse.click(at.x, at.y, { button: 'right' })
  await expect(menu(page)).toBeVisible()
  await expect(bubble(page)).toHaveCount(0)
  const box = await menu(page).boundingBox()
  if (!box) throw new Error('no menu')
  expect(Math.abs(box.x - at.x)).toBeLessThan(6)
  expect(box.y).toBeLessThanOrEqual(at.y + 6)
  expect(box.y + box.height).toBeGreaterThan(at.y)
  // the selection is still drawn under the menu
  await expect(editor(page).locator('.aiws-held-selection')).toHaveText('后一段')
  for (const id of ['aiws-menu-cut', 'aiws-menu-copy', 'aiws-menu-paste', 'aiws-menu-paste-plain', 'aiws-near-bold', 'aiws-near-italic', 'aiws-near-strike', 'aiws-near-code', 'aiws-menu-clear-format', 'aiws-near-block-type', 'aiws-near-list', 'aiws-menu-link-add', 'aiws-menu-annotate-text', 'aiws-menu-block-menu']) await expect(menu(page).getByTestId(id)).toBeVisible()
  await expect(menu(page).getByTestId('aiws-menu-cut')).toBeEnabled()
  await menu(page).getByTestId('aiws-near-strike').click()
  await expect(menu(page)).toHaveCount(0)
  expect(await pieces(page, 'g-4')).toEqual(['最', '后一段:strike', '写在这里'])
  await expect(editor(page)).toBeFocused()
  expect(await selection(page, 'g-4')).toEqual({ anchor: 1, head: 4 })
  await expect(bubble(page)).toBeVisible()

  // clear formatting: what the menu's own entry does
  await page.mouse.click(at.x, at.y, { button: 'right' })
  await expect(menu(page).getByTestId('aiws-near-strike')).toHaveAttribute('aria-checked', 'true')
  await menu(page).getByTestId('aiws-menu-clear-format').click()
  expect(await pieces(page, 'g-4')).toEqual(['最后一段写在这里'])

  // pressed outside the selection, the caret goes there first
  const other = await chars(page, 'g-1', 5, 1)
  await page.mouse.click(other.left + 1, other.y, { button: 'right' })
  await expect(menu(page)).toBeVisible()
  expect(await selection(page, 'g-1')).toEqual({ anchor: 5, head: 5 })
  await expect(menu(page).getByTestId('aiws-menu-cut')).toBeDisabled()
  await expect(menu(page).getByTestId('aiws-menu-copy')).toBeDisabled()
  await expect(menu(page).getByTestId('aiws-menu-clear-format')).toBeDisabled()
  // the paragraph's kind from the menu
  await menu(page).getByTestId('aiws-near-block-type').hover()
  await menu(page).getByTestId('aiws-near-block-type-h2').click()
  await expect(editor(page).locator('h2[data-block-id="g-1"]')).toBeVisible()
  await expect(editor(page)).toBeFocused()

  // the Block's own menu, without leaving the text
  const again = await chars(page, 'g-1', 5, 1)
  await page.mouse.click(again.left + 1, again.y, { button: 'right' })
  await menu(page).getByTestId('aiws-menu-block-menu').hover()
  await expect(menu(page).getByTestId('aiws-menu-block-menu').locator('xpath=..').getByRole('menu')).toBeVisible()
  expect(await menu(page).getByTestId('aiws-menu-block-menu').locator('xpath=..').getByRole('menu').getByRole('menuitem').count()).toBeGreaterThan(3)
  await page.keyboard.press('Escape')
  await expect(menu(page)).toHaveCount(0)
  await expect(editor(page)).toBeFocused()
  await page.keyboard.type('接着写')
  expect((await pieces(page, 'g-1')).join('')).toBe('从东口出站接着写沿河走到桥头')

  // with Shift the browser's own menu is not taken
  const shown = await page.evaluate(() => new Promise<boolean>((resolve) => {
    window.addEventListener('contextmenu', (event) => { resolve(event.defaultPrevented); event.preventDefault() }, { once: true })
    const target = document.querySelector('[data-testid="aiws-richtext-guide"] [data-block-id="g-4"]')
    const box = target?.getBoundingClientRect()
    target?.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, button: 2, shiftKey: true, clientX: (box?.left ?? 0) + 20, clientY: (box?.top ?? 0) + 8 }))
  }))
  expect(shown).toBe(false)
  await expect(menu(page)).toHaveCount(0)

  // the keys: at the caret
  await page.keyboard.press('Shift+F10')
  await expect(menu(page)).toBeVisible()
  // the focus is in the menu, on the first thing that can be done there (nothing is selected: not cut, not copy)
  await expect(menu(page).getByTestId('aiws-menu-paste')).toBeFocused()
  await page.keyboard.press('Escape')
  await page.keyboard.press('ContextMenu')
  await expect(menu(page)).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(editor(page)).toBeFocused()
  await expectAllCommitted(page)
})

test('WM03 on a link the menu opens, edits and takes it off; on a picture it is the picture’s tools', async ({ api, user }) => {
  const ws = await card(api, 'wm03')
  const page = await user(ws.workspace_id)
  await edit(page)
  const link = await chars(page, 'g-2', 3, 2)
  await page.mouse.click(link.x, link.y, { button: 'right' })
  for (const id of ['link-open', 'link-edit', 'link-remove', 'cut', 'paste']) await expect(menu(page).getByTestId(`aiws-menu-${id}`)).toBeVisible()
  await expect(menu(page).getByTestId('aiws-menu-link-add')).toHaveCount(0)
  await menu(page).getByTestId('aiws-menu-link-edit').click()
  await expect(page.getByTestId('aiws-link-address')).toHaveValue('https://example.com/map')
  await page.getByTestId('aiws-link-address').fill('example.com/new')
  await page.getByTestId('aiws-link-apply').click()
  await expect(editor(page).locator('[data-block-id="g-2"] a')).toHaveAttribute('href', 'https://example.com/new')
  await page.mouse.click(link.x, link.y, { button: 'right' })
  await menu(page).getByTestId('aiws-menu-link-remove').click()
  await expect(editor(page).locator('[data-block-id="g-2"] a')).toHaveCount(0)
  expect(await pieces(page, 'g-2')).toEqual(['地图见官网首页'])
  // without a link: one is added to the selection
  await drag(page, 'g-2', 0, 2)
  const chosen = await chars(page, 'g-2', 0, 2)
  await page.mouse.click(chosen.x, chosen.y, { button: 'right' })
  await menu(page).getByTestId('aiws-menu-link-add').click()
  await page.getByTestId('aiws-link-address').fill('example.com/two')
  await page.getByTestId('aiws-link-apply').click()
  expect(await pieces(page, 'g-2')).toEqual(['地图:link', '见官网首页'])

  // a picture: selected by the press, its tools in the menu
  const picture = editor(page).locator('figure.aiws-picture, .aiws-picture').first()
  await picture.click({ button: 'right' })
  for (const id of ['picture-width', 'picture-words', 'picture-replace', 'picture-up', 'picture-down', 'picture-delete']) await expect(menu(page).getByTestId(`aiws-near-${id}`)).toBeVisible()
  await expect(menu(page).getByTestId('aiws-menu-cut')).toHaveCount(0)
  await expect(menu(page).getByTestId('aiws-menu-block-menu')).toBeVisible()
  await menu(page).getByTestId('aiws-near-picture-words').click()
  await page.getByTestId('aiws-picture-caption').fill('桥头')
  await page.keyboard.press('Enter')
  await expect.poll(async () => ((await editorDoc(page)).content as Json[]).find((node) => node.type === 'image').attrs.caption).toBe('桥头')
  await picture.click({ button: 'right' })
  await menu(page).getByTestId('aiws-near-picture-down').click()
  expect(((await editorDoc(page)).content as Json[]).map((node) => node.attrs.block_id)).toEqual(['g-1', 'g-2', 'g-4', 'g-3'])
  await expectAllCommitted(page)
})

test('WM04 paste from the menu: what Ctrl+V brings, or only its words; refused by the browser, it says which key to press', async ({ api, user }) => {
  const ws = await card(api, 'wm04')
  const page = await user(ws.workspace_id, ['clipboard-read', 'clipboard-write'])
  await edit(page)
  const put = (html: string, plain: string) => page.evaluate(([h, t]) => navigator.clipboard.write([new ClipboardItem({ 'text/html': new Blob([h], { type: 'text/html' }), 'text/plain': new Blob([t], { type: 'text/plain' }) })]), [html, plain])
  const end = async () => { const at = await chars(page, 'g-4', 7, 1); return { x: at.right + 2, y: at.y } }
  await put('<p>带<b>粗体</b>的</p>', '带粗体的')
  let at = await end()
  await page.mouse.click(at.x, at.y, { button: 'right' })
  await menu(page).getByTestId('aiws-menu-paste').click()
  await expect.poll(() => pieces(page, 'g-4')).toEqual(['最后一段写在这里带', '粗体:strong', '的'])
  await expect(editor(page)).toBeFocused()
  at = await end()
  await page.mouse.click(at.x + 60, at.y, { button: 'right' })
  await menu(page).getByTestId('aiws-menu-paste-plain').click()
  await expect.poll(async () => (await pieces(page, 'g-4')).at(-1)).toBe('的带粗体的')
  // words alone: Markdown is read by "粘贴", kept as it is by "粘贴为纯文本"
  await page.evaluate(() => navigator.clipboard.writeText('**很粗**'))
  await page.keyboard.press('Shift+F10')
  await menu(page).getByTestId('aiws-menu-paste').click()
  await expect.poll(async () => (await pieces(page, 'g-4')).at(-1)).toBe('很粗:strong')
  await page.keyboard.press('Home')
  await page.keyboard.press('Shift+F10')
  await menu(page).getByTestId('aiws-menu-paste-plain').click()
  await expect.poll(async () => (await pieces(page, 'g-4'))[0]).toBe('**很粗**最后一段写在这里带')
  // cut and copy of the selection, as the keys do
  await drag(page, 'g-1', 0, 3)
  const chosen = await chars(page, 'g-1', 0, 3)
  await page.mouse.click(chosen.x, chosen.y, { button: 'right' })
  await menu(page).getByTestId('aiws-menu-cut').click()
  await expect.poll(() => pieces(page, 'g-1')).toEqual(['出站沿河走到桥头'])
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('从东口')
  await expectAllCommitted(page)

  // the browser does not let the page read: the key is named, nothing changes
  await page.context().clearPermissions()
  await page.evaluate(() => { navigator.clipboard.read = () => Promise.reject(new DOMException('denied', 'NotAllowedError')) })
  const before = await editorDoc(page)
  await page.keyboard.press('Shift+F10')
  await menu(page).getByTestId('aiws-menu-paste').click()
  await expect(page.getByTestId('aiws-notice').filter({ hasText: 'Ctrl+V' })).toBeVisible()
  expect(await editorDoc(page)).toEqual(before)
})

test('WM05 on a document’s page: the character formats at the selection, the rest in the page’s tools; the menu is the text’s alone', async ({ api, user }) => {
  const ws = await card(api, 'wm05', { display: 'card' })
  const page = await user(ws.workspace_id)
  await page.getByTestId('aiws-doc-open-one').click()
  await expect(page.getByTestId('aiws-doc-view')).toHaveAttribute('data-source-id', 'guide')
  const tools = page.getByTestId('aiws-doc-tools')
  await editor(page).locator('[data-block-id="g-4"]').click()
  await expect(tools.getByTestId('aiws-near-block-type')).toBeVisible()
  await expect(bubble(page)).toHaveCount(0)
  await drag(page, 'g-4', 1, 3)
  await expect(bubble(page)).toBeVisible()
  await expect(bubble(page).getByTestId('aiws-near-italic')).toBeVisible()
  await expect(bubble(page).getByTestId('aiws-near-block-type')).toHaveCount(0)
  await bubble(page).getByTestId('aiws-near-italic').click()
  expect(await pieces(page, 'g-4')).toEqual(['最', '后一段:em', '写在这里'])
  const at = await chars(page, 'g-4', 1, 3)
  await page.mouse.click(at.x, at.y, { button: 'right' })
  await expect(menu(page)).toBeVisible()
  const box = await menu(page).boundingBox()
  if (!box) throw new Error('no menu')
  expect(Math.abs(box.x - at.x)).toBeLessThan(6)
  expect(box.y).toBeLessThanOrEqual(at.y + 6)
  expect(box.y + box.height).toBeGreaterThan(at.y)
  await expect(menu(page).getByTestId('aiws-menu-block-menu')).toHaveCount(0)
  await menu(page).getByTestId('aiws-near-strike').click()
  expect(await pieces(page, 'g-4')).toEqual(['最', '后一段:em:strike', '写在这里'])
  await expect(editor(page)).toBeFocused()
  expect(await selection(page, 'g-4')).toEqual({ anchor: 1, head: 4 })
  await expectAllCommitted(page)
})

// ---------------------------------------------------------------- colour, highlight, underline (§2.1)

const colorOf = (page: Page, selector: string, property: 'color' | 'backgroundColor' = 'color') => editor(page).locator(selector).first().evaluate((el, name) => getComputedStyle(el)[name], property)
/** Pick a colour of the text's own tools (`text-color`, `highlight`) in `where` (the bubble, the near toolbar). */
async function pick(page: Page, where: ReturnType<Page['getByTestId']>, tool: 'text-color' | 'highlight', name: string) {
  await where.getByTestId(`aiws-near-${tool}`).click()
  await page.getByTestId(`aiws-palette-${tool}`).getByTestId(`aiws-color-${name}`).click()
}

test('WM06 a colour goes to the words selected and is stored by its name; the Block’s colour is what the rest has; without a selection it is what is typed next', async ({ api, user }) => {
  const ws = await card(api, 'wm06')
  const page = await user(ws.workspace_id)
  await edit(page)
  const near = page.getByTestId('aiws-near-toolbar')
  // while the text is edited the tools are the selection's: the Block's size waits for the selected state
  await expect(near.getByTestId('aiws-near-text-size')).toHaveCount(0)
  await expect(near.getByTestId('aiws-near-text-color')).toHaveCount(1)
  await drag(page, 'g-4', 1, 3)
  for (const id of ['underline', 'text-color', 'highlight']) await expect(bubble(page).getByTestId(`aiws-near-${id}`)).toBeVisible()
  // the pick takes the focus to the palette's button and back: the selection held on the way is let go at once, so a key
  // pressed next is not taken back
  await bubble(page).getByTestId('aiws-near-text-color').click()
  expect(await page.getByTestId('aiws-palette-text-color').getByTestId('aiws-color-red').evaluate((el: HTMLElement) => { el.click(); return document.querySelectorAll('.aiws-held-selection').length })).toBe(0)
  expect(await pieces(page, 'g-4')).toEqual(['最', '后一段:text_color=red', '写在这里'])
  await expect(editor(page)).toBeFocused()
  expect(await selection(page, 'g-4')).toEqual({ anchor: 1, head: 4 })
  // only names of the palette are offered, no colour of one's own
  await bubble(page).getByTestId('aiws-near-text-color').click()
  const palette = page.getByTestId('aiws-palette-text-color')
  await expect(palette.getByRole('button')).toHaveCount(8)
  await expect(palette.locator('input[type="color"]')).toHaveCount(0)
  await expect(palette.getByTestId('aiws-color-red')).toHaveAttribute('aria-pressed', 'true')
  await page.keyboard.press('Escape')
  await page.keyboard.press('Control+u')
  await pick(page, near, 'highlight', 'teal')
  expect(await pieces(page, 'g-4')).toEqual(['最', '后一段:text_color=red:highlight=teal:underline', '写在这里'])
  await expect.poll(async () => (await api.ast(ALICE, ws.workspace_id, 'guide')).content.at(-1).content[1].marks).toEqual([{ type: 'highlight', attrs: { color: 'teal' } }, { type: 'text_color', attrs: { color: 'red' } }, { type: 'underline' }])
  expect(await colorOf(page, '[data-block-id="g-4"] [data-text-color="red"]')).toBe('rgb(209, 36, 47)')
  expect(await colorOf(page, '[data-block-id="g-4"] mark[data-highlight="teal"]', 'backgroundColor')).toBe('rgb(213, 242, 238)')
  await expect(editor(page).locator('[data-block-id="g-4"] u')).toHaveText('后一段')

  // nothing selected: the colour is what is typed next, as bold is
  const end = await chars(page, 'g-1', 10, 1)
  await page.mouse.click(end.right + 2, end.y)
  await pick(page, near, 'highlight', 'yellow')
  await page.keyboard.type('新字')
  expect(await pieces(page, 'g-1')).toEqual(['从东口出站沿河走到桥头', '新字:highlight=yellow'])
  // "无" and "默认" take the colour off the selection
  await page.keyboard.press('Shift+ArrowLeft')
  await page.keyboard.press('Shift+ArrowLeft')
  await pick(page, near, 'highlight', 'none')
  expect(await pieces(page, 'g-1')).toEqual(['从东口出站沿河走到桥头新字'])

  // the Block selected: its size is back, and its colour is the one of the words that have none of their own
  await page.keyboard.press('Escape')
  await expect(editor(page)).toHaveCount(0)
  await expect(near.getByTestId('aiws-near-text-size')).toBeVisible()
  await near.getByTestId('aiws-near-text-color').click()
  await page.getByTestId('aiws-palette-text-color').getByTestId('aiws-color-0969da').click()
  const shown = page.getByTestId('aiws-canvas-block-one')
  await expect.poll(() => shown.locator('[data-block-id="g-1"]').evaluate((el) => getComputedStyle(el).color)).toBe('rgb(9, 105, 218)')
  expect(await shown.locator('[data-block-id="g-4"] [data-text-color="red"]').evaluate((el) => getComputedStyle(el).color)).toBe('rgb(209, 36, 47)')
  expect((await api.read(ALICE, ws.workspace_id, 'one')).content.payload.config.text_color).toBe('#0969da')

  // back in the text, "默认" gives the words the Block's colour again
  await edit(page)
  await drag(page, 'g-4', 1, 3)
  await pick(page, bubble(page), 'text-color', 'default')
  expect(await pieces(page, 'g-4')).toEqual(['最', '后一段:highlight=teal:underline', '写在这里'])
  expect(await colorOf(page, '[data-block-id="g-4"] u')).toBe('rgb(9, 105, 218)')
  // the menu offers the same colours
  const at = await chars(page, 'g-4', 1, 3)
  await page.mouse.click(at.x, at.y, { button: 'right' })
  await menu(page).getByTestId('aiws-near-text-color').hover()
  await menu(page).getByTestId('aiws-near-text-color').locator('xpath=..').getByRole('menuitem', { name: '紫' }).click()
  expect(await pieces(page, 'g-4')).toEqual(['最', '后一段:text_color=purple:highlight=teal:underline', '写在这里'])
  await expectAllCommitted(page)
})

test('WM07 in the Markdown source the three formats are inline HTML: edited there, a paragraph keeps them; written there, they are made', async ({ api, user }) => {
  const red = { type: 'text_color', attrs: { color: 'red' } }
  const ws = await card(api, 'wm07', null, p('g-4', words('最'), words('后一段', red, { type: 'underline' }), words('写在这里')))
  const page = await user(ws.workspace_id)
  await edit(page)
  await page.keyboard.press('Control+/')
  const source = page.getByTestId('aiws-md-source')
  await expect(source).toBeFocused()
  await expect(source).toHaveValue(/最<span style="color:red"><u>后一段<\/u><\/span>写在这里/)
  await source.evaluate((area: HTMLTextAreaElement) => { const at = area.value.indexOf('写在这里'); area.setSelectionRange(at + 1, at + 1) })
  await page.keyboard.type('又')
  await expect.poll(async () => (await api.ast(ALICE, ws.workspace_id, 'guide')).content.at(-1).content).toEqual([words('最'), words('后一段', red, { type: 'underline' }), words('写又在这里')])
  // typed in the source: the tags make the marks, a colour that is not a name becomes the closest one, a `<` of the text stays one
  await source.press('Control+End')
  await page.keyboard.type('\n\n<mark>黄</mark><mark style="background:#00ffff">青</mark><span style="color:#ff0000">红</span> 1 \\< 2 <b>不是</b>')
  await expect.poll(async () => (await api.ast(ALICE, ws.workspace_id, 'guide')).content.at(-1).content).toEqual([
    words('黄', { type: 'highlight', attrs: { color: 'yellow' } }), words('青', { type: 'highlight', attrs: { color: 'teal' } }), words('红', red), words(' 1 < 2 <b>不是</b>'),
  ])
  await page.keyboard.press('Control+/')
  await expect(editor(page)).toBeFocused()
  await expect(editor(page).locator('mark[data-highlight="teal"]')).toHaveText('青')
  // what programs read: the same tags, with the names
  const body = await api.rpc(ALICE, 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'guide', as: 'body' })
  expect(JSON.stringify(body)).toContain('<mark>黄</mark><mark style=\\"background:teal\\">青</mark><span style=\\"color:red\\">红</span> 1 < 2 <b>不是</b>')
  await expectAllCommitted(page)
})

test('WM08 pasted from another page, words keep bold, links and underline and leave their colours; copied here, they bring them', async ({ api, user }) => {
  const ws = await card(api, 'wm08')
  const page = await user(ws.workspace_id, ['clipboard-read', 'clipboard-write'])
  await edit(page)
  const html = '<p>外<span style="color:#ff0000;background:#ffff00">彩</span><b>粗</b><a href="https://example.com/x">链</a><u>线</u><span style="text-decoration:underline">又线</span><a href="https://example.com/y" style="text-decoration:underline"><u>链线</u></a><mark>标</mark></p>'
  await page.evaluate((h) => navigator.clipboard.write([new ClipboardItem({ 'text/html': new Blob([h], { type: 'text/html' }), 'text/plain': new Blob(['外彩粗链线又线链线标'], { type: 'text/plain' }) })]), html)
  const end = await chars(page, 'g-4', 7, 1)
  await page.mouse.click(end.right + 2, end.y)
  await page.keyboard.press('Control+v')
  await expect.poll(() => pieces(page, 'g-4')).toEqual(['最后一段写在这里外彩', '粗:strong', '链:link', '线又线:underline', '链线:link', '标'])

  // this editor's own copy carries colour and highlight
  await drag(page, 'g-1', 0, 3)
  await pick(page, bubble(page), 'text-color', 'green')
  await pick(page, bubble(page), 'highlight', 'orange')
  await page.keyboard.press('Control+c')
  // the bubble of a first line is under it, over the next line: the caret leaves the selection first. ProseMirror puts its
  // own selection back once, 20 ms after the focus came back from the palette, over a key pressed by then
  await expect(async () => {
    await page.keyboard.press('Control+Home')
    await page.keyboard.press('ArrowDown')
    expect(await selection(page, 'g-2')).toEqual({ anchor: 0, head: 0 })
  }).toPass()
  await page.keyboard.press('Control+v')
  await expect.poll(() => pieces(page, 'g-2')).toEqual(['从东口:text_color=green:highlight=orange', '地图见', '官网:link', '首页'])
  await expectAllCommitted(page)
})

test('WM09 the colours read on the dark theme, which has its own; what an Agent writes as names shows in them', async ({ api, browser }) => {
  const mark = (type: string, color: string) => ({ type, attrs: { color } })
  const ws = await card(api, 'wm09', null, p('g-4', words('红', mark('text_color', 'red')), words('黄', mark('highlight', 'yellow')), words('线', { type: 'underline' }), words('灰底紫字', mark('highlight', 'gray'), mark('text_color', 'purple'))))
  const luminance = (rgb: string) => { const [r, g, b] = (rgb.match(/\d+(\.\d+)?/g) ?? []).map((n) => { const c = Number(n) / 255; return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4 }); return 0.2126 * r + 0.7152 * g + 0.0722 * b }
  const contrast = (a: string, b: string) => { const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x); return (hi + 0.05) / (lo + 0.05) }
  const seen: Record<string, Record<string, string>> = {}
  for (const theme of ['light', 'dark']) {
    const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, colorScheme: theme as 'light' | 'dark' })
    const page = await context.newPage()
    await page.addInitScript((value) => { window.localStorage.setItem('buckyos.prototype.theme.v1', value) }, theme)
    await openCanvas(page, ALICE, ws.workspace_id)
    const shown = page.getByTestId('aiws-canvas-block-one').locator('[data-block-id="g-4"]')
    await expect(shown.locator('u')).toHaveText('线')
    const style = (selector: string, property: 'color' | 'backgroundColor') => shown.locator(selector).first().evaluate((el, name) => getComputedStyle(el)[name], property)
    const paper = await page.getByTestId('aiws-canvas-block-one').evaluate((el) => { for (let at: Element | null = el; at; at = at.parentElement) { const bg = getComputedStyle(at).backgroundColor; if (!/rgba\(.*, 0\)|transparent/.test(bg)) return bg } return 'rgb(255, 255, 255)' })
    seen[theme] = { red: await style('[data-text-color="red"]', 'color'), yellow: await style('mark[data-highlight="yellow"]', 'backgroundColor'), onYellow: await style('mark[data-highlight="yellow"]', 'color'), gray: await style('mark[data-highlight="gray"]', 'backgroundColor'), purple: await style('mark[data-highlight="gray"]', 'color'), paper }
    // coloured words against the page, plain and coloured words against their highlight
    expect(contrast(seen[theme].red, paper), `${theme} red on ${paper}`).toBeGreaterThan(3)
    expect(contrast(seen[theme].onYellow, seen[theme].yellow), `${theme} text on yellow`).toBeGreaterThan(4.5)
    expect(contrast(seen[theme].purple, seen[theme].gray), `${theme} purple on gray`).toBeGreaterThan(3)
    await page.screenshot({ path: test.info().outputPath(`wm09-${theme}.png`) })
    await context.close()
  }
  expect(seen.light.red).toBe('rgb(209, 36, 47)')
  expect(seen.dark.red).not.toBe(seen.light.red)
  expect(seen.dark.yellow).not.toBe(seen.light.yellow)
})

test('WM10 printed, the words keep their colour, highlight and underline, in the light theme’s colours', async ({ page, api }, testInfo) => {
  const mark = (type: string, color: string) => ({ type, attrs: { color } })
  const ws = await api.freeCanvas(ALICE, `wm10 ${Date.now()}`)
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'p', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: '攻略' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'p', payload: { kind: 'surface', layout: { mode: 'flow' }, title: '攻略', content_folder_id: 'page-content' } },
    { op: 'entity.create', entity_id: 'body', type_id: 'buckyos.richtext', parent_id: 'page-content', order_key: 'z', payload: { content: { type: 'doc', content: [p('t-1', words('红', mark('text_color', 'red')), words('黄', mark('highlight', 'yellow')), words('线', { type: 'underline' }), words('青底', mark('highlight', 'teal')))] } } },
    { op: 'entity.create', entity_id: 'body-cell', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'a', payload: { view: { type: 'richtext' }, source_ref: { entity_id: 'body' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await page.goto('about:blank')
  const printed = await renderPackage(page, api, ws.workspace_id, 'page', testInfo)
  const line = printed.locator('[data-block-id="t-1"]').first()
  await expect(line.locator('u')).toHaveText('线')
  expect(await line.locator('[data-text-color="red"]').evaluate((el) => getComputedStyle(el).color)).toBe('rgb(209, 36, 47)')
  // a highlight is a background: the page asks for backgrounds to be printed as they are
  const fill = (name: string) => line.locator(`mark[data-highlight="${name}"]`).evaluate((el) => { const style = getComputedStyle(el); return [style.backgroundColor, style.getPropertyValue('print-color-adjust') || style.getPropertyValue('-webkit-print-color-adjust')] })
  expect(await fill('yellow')).toEqual(['rgb(255, 242, 204)', 'exact'])
  expect(await fill('teal')).toEqual(['rgb(213, 242, 238)', 'exact'])
  await printed.screenshot({ path: testInfo.outputPath('wm10-print.png') })
})

test('WM11 on a flow page the bubble keeps all the tools, and the right button opens the same menu, the Block’s in it', async ({ api, browser }) => {
  const ws = await api.sample(ALICE, `wm11 ${Date.now()}`)
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 } })
  const page = await context.newPage()
  await openWorkspace(page, ALICE, ws.workspace_id)
  await expect(page.getByTestId('aiws-richtext-notes')).toHaveAttribute('contenteditable', 'true')
  await expect(async () => {
    await page.getByTestId('aiws-richtext-notes').locator('[data-block-id="n-end"]').click()
    await page.keyboard.press('Home')
    for (let i = 0; i < 3; i++) await page.keyboard.press('Shift+ArrowRight')
    expect(await page.evaluate(() => String(window.getSelection()))).toHaveLength(3)
  }).toPass()
  // no near toolbar here: the paragraph tools are in the bubble too
  for (const id of ['block-type', 'bold', 'underline', 'text-color', 'highlight', 'list', 'link']) await expect(bubble(page).getByTestId(`aiws-near-${id}`)).toBeVisible()
  const at = await page.evaluate(() => { const box = window.getSelection()!.getRangeAt(0).getBoundingClientRect(); return { x: box.left + box.width / 2, y: box.top + box.height / 2 } })
  await page.mouse.click(at.x, at.y, { button: 'right' })
  await expect(menu(page).getByTestId('aiws-menu-block-menu')).toBeVisible()
  await expect(bubble(page)).toHaveCount(0)
  await menu(page).getByTestId('aiws-near-underline').click()
  const last = async () => (await api.ast(ALICE, ws.workspace_id, 'notes')).content.at(-1).content as Json[]
  await expect.poll(async () => (await last()).map((leaf) => [leaf.text.length, (leaf.marks ?? []).map((mark: Json) => mark.type).join()])[0]).toEqual([3, 'underline'])
  expect((await last())[1].marks).toBeUndefined()
  await context.close()
})
