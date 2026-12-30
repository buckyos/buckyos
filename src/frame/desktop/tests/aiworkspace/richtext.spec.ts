/* Writing in a rich text (notepads/aiws-document-block-todo.md §3, §4): what is typed stays, in the order it was typed,
 * whoever else works on the same text; commands do what the place takes; the selection survives tools and modes. Each
 * case is the reproduction of one finding (R1–R13). Order between two people is made by events (the other side's text
 * arrived, a held request was let go), never by a pause. */

import type { BrowserContext, Page, Route } from '@playwright/test'
import type {} from '../../src/app/aiworkspace/api/testHooks'
import { expect, expectAllCommitted, openCanvas, openWorkspace, test as base, type Api } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'

// The backend's JSON results are inspected ad hoc.
// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any

/** Pages whose uncaught errors fail the test. */
const test = base.extend<{ user: (token: string, workspaceId: string, open?: typeof openWorkspace) => Promise<Page> }>({
  user: async ({ browser }, use) => {
    const errors: string[] = []
    const contexts: BrowserContext[] = []
    await use(async (token, workspaceId, open = openWorkspace) => {
      const context = await browser.newContext({ viewport: { width: 1600, height: 1000 } })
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

const text = (node: Json): string => (node?.text ?? '') + ((node?.content ?? []) as Json[]).map(text).join('')
const block = (page: Page, id: string, entity = 'notes') => page.getByTestId(`aiws-richtext-${entity}`).locator(`[data-block-id="${id}"]`)
const drafts = (page: Page) => page.getByTestId('aiws-drafts')

function find(node: Json, id: string): Json | null {
  if (node.attrs?.block_id === id) return node
  for (const child of node.content ?? []) { const found = find(child, id); if (found) return found }
  return null
}

const editorDoc = (page: Page, entity = 'notes'): Promise<Json> => page.evaluate((id) => window.__aiwsTestHooks?.editors[id]?.() as object, entity)
const inEditor = async (page: Page, id: string, entity = 'notes') => text(find(await editorDoc(page, entity), id))
const inBackend = async (api: Api, workspaceId: string, id: string, entity = 'notes') => text(find(await api.ast(ALICE, workspaceId, entity), id))

const blockInfo = async (api: Api, workspaceId: string, id: string): Promise<{ hash: string; struct_rev: number }> => (await api.rpc(ALICE, 'doc.read', { workspace_id: workspaceId, entity_id: 'notes' })).content.blocks[id]

async function both(api: Api, title: string) {
  const ws = await api.sample(ALICE, `${title} ${Date.now()}`)
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read', 'update', 'append', 'comment'] }] })
  return ws
}

/** The browser's selection inside one block, as text offsets with its direction. */
const selection = (page: Page, id: string) => page.evaluate((blockId) => {
  const el = document.querySelector(`[data-testid^="aiws-richtext-"] [data-block-id="${blockId}"]`)
  const sel = window.getSelection()
  if (!el || !sel || !sel.anchorNode || !sel.focusNode || !el.contains(sel.anchorNode) || !el.contains(sel.focusNode)) return null
  const at = (node: Node, offset: number) => { const range = document.createRange(); range.setStart(el, 0); range.setEnd(node, offset); return range.toString().length }
  return { anchor: at(sel.anchorNode, sel.anchorOffset), head: at(sel.focusNode, sel.focusOffset), length: (el.textContent ?? '').length }
}, id)

async function selectChars(page: Page, id: string, from: number, count: number, back = false) {
  await expect(page.getByTestId('aiws-richtext-notes')).toHaveAttribute('contenteditable', 'true')
  await expect(async () => {
    await block(page, id).click()
    await page.keyboard.press('Home')
    for (let i = 0; i < from + (back ? count : 0); i++) await page.keyboard.press('ArrowRight')
    for (let i = 0; i < count; i++) await page.keyboard.press(back ? 'Shift+ArrowLeft' : 'Shift+ArrowRight')
    expect(await selection(page, id)).toMatchObject(back ? { anchor: from + count, head: from } : { anchor: from, head: from + count })
  }).toPass()
}

// ---------------------------------------------------------------- two people, one paragraph

test('RT01 Markdown source and a colleague in the same paragraph: neither overwrites the other (R1)', async ({ api, user }) => {
  const ws = await both(api, 'rt01')
  const alice = await user(ALICE, ws.workspace_id)
  const bob = await user(BOB, ws.workspace_id)
  const original = await inBackend(api, ws.workspace_id, 'n-end')
  await block(alice, 'n-end').click()
  await alice.keyboard.press('End')
  await alice.keyboard.press('Control+/')
  const source = alice.getByTestId('aiws-md-source')
  await expect(source).toBeFocused()
  await block(bob, 'n-end').click()
  await bob.keyboard.press('Home')
  await bob.keyboard.type('BOB-')
  // alice goes on typing without a pause until bob's words are in her document, then types one more
  let typed = ''
  const type = async (char: string) => { await alice.keyboard.type(char); typed += char }
  await expect.poll(async () => { await type(String(typed.length % 10)); return inEditor(alice, 'n-end') }, { intervals: [60], timeout: 20_000 }).toContain('BOB-')
  await type('!')
  await expect.poll(() => inBackend(api, ws.workspace_id, 'n-end'), { timeout: 15_000 }).toBe(`BOB-${original}${typed}`)
  await expect.poll(() => inEditor(bob, 'n-end')).toBe(`BOB-${original}${typed}`)
  await expect(source).toHaveValue(new RegExp(`BOB-${original}${typed.replace('!', '\\!')}$`))
  // the caret is still behind what alice typed
  await alice.keyboard.type('?')
  await expect.poll(() => inBackend(api, ws.workspace_id, 'n-end')).toBe(`BOB-${original}${typed}?`)
  await expectAllCommitted(alice)
})

test('RT02 Markdown over several paragraphs keeps one a colleague put in between; the same words are a conflict with both versions', async ({ api, user }) => {
  const ws = await both(api, 'rt02')
  const alice = await user(ALICE, ws.workspace_id)
  await block(alice, 'n-end').click()
  await alice.keyboard.press('End')
  await alice.keyboard.press('Control+/')
  const source = alice.getByTestId('aiws-md-source')
  await alice.keyboard.type('\n\n第二段原文')
  await expect.poll(async () => text(await api.ast(ALICE, ws.workspace_id, 'notes'))).toContain('第二段原文')
  // both paragraphs are changed in one go in the text area while the agent puts one between them
  await alice.evaluate(() => {
    const area = document.querySelector<HTMLTextAreaElement>('[data-testid="aiws-md-source"]')
    if (!area) throw new Error('no source')
    area.setRangeText('实时列表。', area.value.indexOf('实时视图。'), area.value.indexOf('实时视图。') + 5, 'end')
    area.setRangeText('第二段新文', area.value.indexOf('第二段原文'), area.value.indexOf('第二段原文') + 5, 'end')
    area.dispatchEvent(new Event('compositionstart')) // held as by an input method: nothing is taken over yet
    area.dispatchEvent(new Event('input', { bubbles: true }))
  })
  expect((await api.commit(ALICE, ws, [{ op: 'richtext.insert_blocks', entity_id: 'notes', position: { after: 'n-end' }, blocks: [{ type: 'paragraph', attrs: { block_id: 'agent-p' }, content: [{ type: 'text', text: '中间插入的一段' }] }] }])).status).toBe('accepted')
  await expect.poll(() => inEditor(alice, 'agent-p').catch(() => '')).toBe('中间插入的一段')
  await source.dispatchEvent('compositionend')
  await expect.poll(async () => (await api.ast(ALICE, ws.workspace_id, 'notes')).content.slice(-3).map(text), { timeout: 15_000 }).toEqual([expect.stringContaining('实时列表。'), '中间插入的一段', '第二段新文'])
  await expect(source).toHaveValue(/实时列表。\n\n中间插入的一段\n\n第二段新文$/)

  // the same words, both ways
  await alice.evaluate(() => {
    const area = document.querySelector<HTMLTextAreaElement>('[data-testid="aiws-md-source"]')
    if (!area) throw new Error('no source')
    area.dispatchEvent(new Event('compositionstart'))
    area.setRangeText('我改的写法', area.value.indexOf('中间插入的一段'), area.value.indexOf('中间插入的一段') + 7, 'end')
    area.dispatchEvent(new Event('input', { bubbles: true }))
  })
  const at = await blockInfo(api, ws.workspace_id, 'agent-p')
  expect((await api.commit(ALICE, ws, [{ op: 'richtext.replace_block', entity_id: 'notes', block_id: 'agent-p', expect: { hash: at.hash }, node: { type: 'paragraph', attrs: { block_id: 'agent-p' }, content: [{ type: 'text', text: '对方改的写法' }] } }])).status).toBe('accepted')
  await expect.poll(() => inEditor(alice, 'agent-p')).toBe('对方改的写法')
  await source.dispatchEvent('compositionend')
  await expect(drafts(alice)).toBeVisible()
  await drafts(alice).getByRole('button').first().click()
  await expect(drafts(alice)).toContainText('我改的写法')
  expect(await inBackend(api, ws.workspace_id, 'agent-p')).toBe('对方改的写法')
  // put back: next to the other version, which stays
  await drafts(alice).getByTestId('aiws-draft-put').click()
  await expect.poll(async () => (await api.ast(ALICE, ws.workspace_id, 'notes')).content.map(text)).toEqual(expect.arrayContaining(['对方改的写法', '我改的写法']))
})

for (const [name, act, expected] of [
  ['inserts at the start', async (bob: Page) => { await bob.keyboard.press('Home'); await bob.keyboard.type('ABC') }, (was: string) => `ABC${was}`],
  ['inserts Chinese and emoji at the start', async (bob: Page) => { await bob.keyboard.press('Home'); await bob.keyboard.insertText('雨天😀路线') }, (was: string) => `雨天😀路线${was}`],
  ['deletes at the start', async (bob: Page) => { await bob.keyboard.press('Home'); for (let i = 0; i < 3; i++) await bob.keyboard.press('Delete') }, (was: string) => was.slice(3)],
] as const) {
  test(`RT03 numbers typed at the end stay in order while a colleague ${name} (R13)`, async ({ api, user }) => {
    const ws = await both(api, 'rt03')
    const alice = await user(ALICE, ws.workspace_id)
    const bob = await user(BOB, ws.workspace_id)
    const original = await inBackend(api, ws.workspace_id, 'n-end')
    const changed = expected(original)
    await block(alice, 'n-end').click()
    await alice.keyboard.press('End')
    await block(bob, 'n-end').click()
    await act(bob)
    let typed = ''
    const type = async (char: string) => { await alice.keyboard.type(char); typed += char }
    const arrived = () => alice.evaluate(({ start }) => (document.querySelector('[data-testid="aiws-richtext-notes"] [data-block-id="n-end"]')?.textContent ?? '').startsWith(start), { start: changed.slice(0, 6) })
    await expect.poll(async () => { await type(String.fromCharCode(97 + typed.length % 26)); return arrived() }, { intervals: [80], timeout: 20_000 }).toBe(true)
    const at = await selection(alice, 'n-end')
    expect(at).toEqual({ anchor: at?.length, head: at?.length, length: (changed + typed).length })
    await type('9')
    await type('!')
    for (const read of [() => inBackend(api, ws.workspace_id, 'n-end'), () => inEditor(alice, 'n-end'), () => inEditor(bob, 'n-end')]) await expect.poll(read, { timeout: 15_000 }).toBe(changed + typed)
  })
}

test('RT04 a selection, forward or backward, holds the same words over a colleague’s change; an input method is not disturbed', async ({ api, user }) => {
  const ws = await both(api, 'rt04')
  const alice = await user(ALICE, ws.workspace_id)
  const bob = await user(BOB, ws.workspace_id)
  for (const back of [false, true]) {
    await selectChars(alice, 'n-end', 2, 3, back)
    const before = await alice.evaluate(() => window.getSelection()?.toString())
    await block(bob, 'n-end').click()
    await bob.keyboard.press('Home')
    await bob.keyboard.type(back ? '22' : '11')
    await expect(block(alice, 'n-end')).toContainText(back ? '2211' : '11')
    expect(await alice.evaluate(() => window.getSelection()?.toString())).toBe(before)
    const at = await selection(alice, 'n-end')
    expect((at?.head ?? 0) - (at?.anchor ?? 0)).toBe(back ? -3 : 3)
  }
  // another paragraph changes: the caret stays where it is
  await block(alice, 'n-end').click()
  await alice.keyboard.press('End')
  const caret = await selection(alice, 'n-end')
  await block(bob, 'n-title').click()
  await bob.keyboard.press('Home')
  await bob.keyboard.type('T-')
  await expect(block(alice, 'n-title')).toContainText('T-')
  expect(await selection(alice, 'n-end')).toEqual(caret)
  // composing: the change waits for the committed word
  const was = await inBackend(api, ws.workspace_id, 'n-end')
  const cdp = await alice.context().newCDPSession(alice)
  await cdp.send('Input.imeSetComposition', { text: 'yu', selectionStart: 2, selectionEnd: 2 })
  await block(bob, 'n-end').click()
  await bob.keyboard.press('Home')
  await bob.keyboard.type('33')
  await expect.poll(() => inBackend(api, ws.workspace_id, 'n-end')).toBe(`33${was}`)
  await cdp.send('Input.imeSetComposition', { text: 'yutian', selectionStart: 6, selectionEnd: 6 })
  await cdp.send('Input.insertText', { text: '雨天' })
  await alice.keyboard.type('!')
  await expect.poll(() => inBackend(api, ws.workspace_id, 'n-end'), { timeout: 15_000 }).toBe(`33${was}雨天!`)
  await expect(block(alice, 'n-end')).toHaveText(`33${was}雨天!`)
})

/** Holds the page's next commits until `release`. */
async function hold(page: Page) {
  const waiting: Route[] = []
  let open = false
  await page.route('**/kapi/aiworkspace', async (route) => {
    if (!open && (route.request().postDataJSON() as { method: string }).method === 'doc.commit') { waiting.push(route); return }
    await route.continue()
  })
  return { held: () => waiting.length, release: async () => { open = true; for (const route of waiting.splice(0)) await route.continue() } }
}

test('RT05 an agent moves or rewrites the paragraph I am typing in: my words are in it, once (R2)', async ({ api, user }) => {
  const ws = await both(api, 'rt05')
  const alice = await user(ALICE, ws.workspace_id)
  const original = await inBackend(api, ws.workspace_id, 'n-end')
  await block(alice, 'n-end').click()
  await alice.keyboard.press('End')
  const first = await hold(alice)
  await alice.keyboard.type('迟到的半句')
  await expect.poll(first.held).toBe(1)
  const moved = await blockInfo(api, ws.workspace_id, 'n-end')
  expect((await api.commit(ALICE, ws, [{ op: 'richtext.move_block', entity_id: 'notes', block_id: 'n-end', expect: { struct_rev: moved.struct_rev }, position: { before: 'n-title' } }])).status).toBe('accepted')
  await first.release()
  await expect.poll(async () => (await api.ast(ALICE, ws.workspace_id, 'notes')).content.map((node: Json) => [node.attrs.block_id, text(node)])[0], { timeout: 20_000 }).toEqual(['n-end', `${original}迟到的半句`])
  await expect(block(alice, 'n-end')).toHaveText(`${original}迟到的半句`)
  await alice.keyboard.type('，接着写')
  await expect.poll(() => inBackend(api, ws.workspace_id, 'n-end')).toBe(`${original}迟到的半句，接着写`)
  expect(text(await api.ast(ALICE, ws.workspace_id, 'notes')).split('迟到的半句').length).toBe(2)
  await expectAllCommitted(alice)
  await expect(drafts(alice)).toHaveCount(0)

  // rewritten at another place of the paragraph: both are in it; at the same words: mine is offered back
  const second = await hold(alice)
  await alice.keyboard.type('。再补一句')
  await expect.poll(second.held).toBe(1)
  const replace = async (value: string) => (await api.commit(ALICE, ws, [{ op: 'richtext.replace_block', entity_id: 'notes', block_id: 'n-end', expect: { hash: (await blockInfo(api, ws.workspace_id, 'n-end')).hash }, node: { type: 'paragraph', attrs: { block_id: 'n-end' }, content: [{ type: 'text', text: value }] } }])).status
  expect(await replace(`【已核对】${original}迟到的半句，接着写`)).toBe('accepted')
  await second.release()
  await expect.poll(() => inBackend(api, ws.workspace_id, 'n-end'), { timeout: 20_000 }).toBe(`【已核对】${original}迟到的半句，接着写。再补一句`)
  await expectAllCommitted(alice)
  const third = await hold(alice)
  await alice.keyboard.press('Shift+Home')
  await alice.keyboard.type('我整段重写了')
  await expect.poll(third.held).toBe(1)
  expect(await replace('代理也整段重写了')).toBe('accepted')
  await third.release()
  await expect(block(alice, 'n-end')).toHaveText('代理也整段重写了')
  await drafts(alice).getByRole('button').first().click()
  await expect(drafts(alice)).toContainText('我整段重写了')
  await expectAllCommitted(alice)
  expect(await inBackend(api, ws.workspace_id, 'n-end')).toBe('代理也整段重写了')
})

// ---------------------------------------------------------------- saving, reopening, undo

test('RT06 typed text the server never answered for is there after a reload, once (R3)', async ({ api, user }) => {
  const ws = await api.sample(ALICE, `rt06 ${Date.now()}`)
  const page = await user(ALICE, ws.workspace_id)
  const original = await inBackend(api, ws.workspace_id, 'n-end')
  let cut = true
  await page.route('**/kapi/aiworkspace', async (route) => {
    const { method } = route.request().postDataJSON() as { method: string }
    if (cut && (method === 'doc.commit' || method === 'doc.get_submission')) { await route.abort('connectionreset'); return }
    await route.continue()
  })
  await block(page, 'n-end').click()
  await page.keyboard.press('End')
  await page.keyboard.type('没有送达的半句')
  await expect(page.getByTestId('aiws-save-summary')).toHaveAttribute('data-unsaved', '1')
  page.once('dialog', (dialog) => dialog.accept())
  await page.reload()
  cut = false
  await page.getByTestId('desktop-app-aiworkspace').click()
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', ws.workspace_id, { timeout: 30_000 })
  await expect(block(page, 'n-end')).toHaveText(`${original}没有送达的半句`, { timeout: 15_000 })
  await expect.poll(() => inBackend(api, ws.workspace_id, 'n-end'), { timeout: 15_000 }).toBe(`${original}没有送达的半句`)
  await expectAllCommitted(page)
  await expect(drafts(page)).toHaveCount(0)
  await page.reload()
  await page.getByTestId('desktop-app-aiworkspace').click()
  await expect(block(page, 'n-end')).toHaveText(`${original}没有送达的半句`, { timeout: 30_000 })
  expect(await inBackend(api, ws.workspace_id, 'n-end')).toBe(`${original}没有送达的半句`)
})

async function twoCards(api: Api, title: string) {
  const ws = await api.freeCanvas(ALICE, `${title} ${Date.now()}`)
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'guide', type_id: 'buckyos.richtext', parent_id: 'free-content', order_key: 'a', payload: { content: { type: 'doc', content: [{ type: 'paragraph', attrs: { block_id: 'g-1' }, content: [{ type: 'text', text: '从东口出站' }] }] } } },
    ...['one', 'two'].map((id, i) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: 'free', order_key: 'bc'[i], placement: { x: 60 + i * 420, y: 80, w: 380, h: 220 }, payload: { view: { type: 'richtext' }, source_ref: { entity_id: 'guide' } } })),
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return ws
}

test('RT07 on a canvas, undo still takes back what was typed after the text was left and opened again, also from another Block of it (R6)', async ({ api, user }) => {
  const ws = await twoCards(api, 'rt07')
  const page = await user(ALICE, ws.workspace_id, openCanvas)
  const box = async (id: string) => { const at = await page.getByTestId(`aiws-block-${id}`).boundingBox(); if (!at) throw new Error(id); return at }
  const one = await box('one')
  await page.mouse.dblclick(one.x + 60, one.y + 30)
  await expect(page.getByTestId('aiws-richtext-guide')).toBeFocused()
  await page.keyboard.press('End')
  await page.keyboard.type('XYZ')
  await expect.poll(() => inBackend(api, ws.workspace_id, 'g-1', 'guide')).toBe('从东口出站XYZ')
  await page.mouse.click(one.x + 200, one.y + 420)
  await expect(page.getByTestId('aiws-richtext-guide')).toHaveCount(0)
  const two = await box('two')
  await page.mouse.dblclick(two.x + 60, two.y + 30)
  await expect(page.getByTestId('aiws-richtext-guide')).toBeFocused()
  await page.keyboard.press('Control+z')
  await expect.poll(() => inBackend(api, ws.workspace_id, 'g-1', 'guide')).toBe('从东口出站')
  await page.keyboard.press('Control+Shift+z')
  await expect.poll(() => inBackend(api, ws.workspace_id, 'g-1', 'guide')).toBe('从东口出站XYZ')
  await expectAllCommitted(page)
})

test('RT08 a format command is one step of its own between the words typed around it', async ({ api, user }) => {
  const ws = await api.sample(ALICE, `rt08 ${Date.now()}`)
  const page = await user(ALICE, ws.workspace_id)
  await block(page, 'n-end').click()
  await page.keyboard.press('End')
  await page.keyboard.press('Enter')
  await page.keyboard.type('前')
  await page.keyboard.press('Control+Alt+2')
  await page.keyboard.type('后')
  const last = async () => { const node = (await editorDoc(page)).content.at(-1); return [node.type, text(node)] }
  expect(await last()).toEqual(['heading', '前后'])
  await page.keyboard.press('Control+z')
  expect(await last()).toEqual(['heading', '前'])
  await page.keyboard.press('Control+z')
  expect(await last()).toEqual(['paragraph', '前'])
  await page.keyboard.press('Control+Shift+z')
  await page.keyboard.press('Control+Shift+z')
  expect(await last()).toEqual(['heading', '前后'])
  await expectAllCommitted(page)
})

// ---------------------------------------------------------------- tools, commands, modes

test('RT09 the format bubble stays while its menus are used; a web link is added, changed and taken off (R7)', async ({ api, user }) => {
  const ws = await api.sample(ALICE, `rt09 ${Date.now()}`)
  const page = await user(ALICE, ws.workspace_id)
  const editor = page.getByTestId('aiws-richtext-notes')
  const bubble = page.getByTestId('aiws-format-bubble')
  await selectChars(page, 'n-end', 2, 3)
  await bubble.getByTestId('aiws-near-block-type').click()
  await page.waitForTimeout(1200) // the finding: gone within 800 ms
  await expect(bubble.getByTestId('aiws-near-block-type-h2')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(editor).toBeFocused()
  expect(await selection(page, 'n-end')).toMatchObject({ anchor: 2, head: 5 })
  await bubble.getByTestId('aiws-near-block-type').click()
  await bubble.getByTestId('aiws-near-block-type-h2').click()
  await expect(editor.locator('h2[data-block-id="n-end"]')).toBeVisible()
  await expect(editor).toBeFocused()
  expect(await selection(page, 'n-end')).toMatchObject({ anchor: 2, head: 5 })

  await bubble.getByTestId('aiws-near-link').click()
  const address = page.getByTestId('aiws-link-address')
  await address.fill('不是 网址')
  await expect(page.getByTestId('aiws-link-apply')).toBeDisabled()
  await address.fill('example.com/a')
  await page.waitForTimeout(1200)
  await address.press('Enter')
  const link = block(page, 'n-end').locator('a')
  await expect(link).toHaveAttribute('href', 'https://example.com/a')
  await expect(editor).toBeFocused()
  await bubble.getByTestId('aiws-near-link').click()
  await expect(address).toHaveValue('https://example.com/a')
  await address.fill('name@example.com')
  await page.getByTestId('aiws-link-apply').click()
  await expect(link).toHaveAttribute('href', 'mailto:name@example.com')
  await bubble.getByTestId('aiws-near-link').click()
  await page.getByTestId('aiws-link-remove').click()
  await expect(link).toHaveCount(0)

  // an object of the workspace, found by typing
  await bubble.getByTestId('aiws-near-link').click()
  await page.getByTestId('aiws-link-kind-link').click()
  await page.getByTestId('aiws-link-search').fill('tasks')
  await page.getByTestId('aiws-link-pick-tasks').click()
  await expect(block(page, 'n-end').locator('.aiws-object-link')).toHaveCount(1)
  // pressing elsewhere puts it away
  await selectChars(page, 'n-end', 0, 1)
  await bubble.getByTestId('aiws-near-block-type').click()
  await page.getByTestId('aiws-page-title').click()
  await expect(bubble).toHaveCount(0)
  await expectAllCommitted(page)
})

test('RT10 a command the place does not take does nothing: keys, toolbar and / menu agree (R8, R12)', async ({ api, user }) => {
  const ws = await api.sample(ALICE, `rt10 ${Date.now()}`)
  const page = await user(ALICE, ws.workspace_id)
  await block(page, 'n-end').click()
  await page.keyboard.press('End')
  await page.keyboard.press('Enter')
  await page.keyboard.type('- 一层')
  const list = async () => (await editorDoc(page)).content.at(-1)
  await page.keyboard.press('Control+Alt+2')
  expect((await list()).type).toBe('bullet_list')
  await page.keyboard.press('Shift+Home')
  await page.getByTestId('aiws-format-bubble').getByTestId('aiws-near-block-type').click()
  await expect(page.getByTestId('aiws-near-block-type-h2')).toBeDisabled()
  await page.keyboard.press('Escape')
  await page.keyboard.press('End')
  await page.keyboard.type(' /h2')
  await expect(page.getByTestId('aiws-slash-h2')).toHaveAttribute('aria-disabled', 'true')
  await page.keyboard.press('Enter')
  expect(text(await list())).toBe('一层 /h2')
  await page.keyboard.press('Escape')
  for (let i = 0; i < 4; i++) await page.keyboard.press('Backspace')
  // the kind of a list changes, and the list is left again
  await page.keyboard.press('Control+Shift+7')
  expect((await list()).type).toBe('ordered_list')
  await page.keyboard.press('Control+Shift+7')
  expect((await list()).type).toBe('paragraph')
  await page.keyboard.press('Control+Shift+8')
  // three levels, two items in the last: the second cannot go deeper, and nothing is lost over it
  await page.keyboard.press('End')
  await page.keyboard.press('Enter')
  await page.keyboard.press('Tab')
  await page.keyboard.type('二层')
  await page.keyboard.press('Enter')
  await page.keyboard.press('Tab')
  await page.keyboard.type('三层')
  await page.keyboard.press('Enter')
  await page.keyboard.type('末项')
  const before = await editorDoc(page)
  await page.keyboard.press('Tab')
  await expect(page.getByTestId('aiws-richtext-refused')).toBeVisible()
  expect(await editorDoc(page)).toEqual(before)
  await expect(page.getByTestId('aiws-richtext-notes')).toBeFocused()
  await page.keyboard.type('接着写')
  await expect(page.getByTestId('aiws-richtext-refused')).toHaveCount(0)
  await expectAllCommitted(page)
  await expect.poll(async () => text((await api.ast(ALICE, ws.workspace_id, 'notes')).content.at(-1))).toBe('一层二层三层末项接着写')
  await expect(drafts(page)).toHaveCount(0)
})

test('RT11 a paste past the limits leaves text, selection and the last edit as they are', async ({ api, user }) => {
  const ws = await api.sample(ALICE, `rt11 ${Date.now()}`)
  const page = await user(ALICE, ws.workspace_id)
  await block(page, 'n-end').click()
  await page.keyboard.press('End')
  await page.keyboard.type('先写一句')
  await selectChars(page, 'n-end', 1, 2)
  const before = await editorDoc(page)
  const paste = (value: string) => page.evaluate((data) => {
    const transfer = new DataTransfer()
    transfer.setData('text/plain', data)
    document.querySelector('[data-testid="aiws-richtext-notes"]')?.dispatchEvent(new ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true }))
  }, value)
  for (const [value, words] of [['字'.repeat(500_001), '500000'], [Array.from({ length: 5001 }, (_, i) => `- ${i}`).join('\n'), '5000'], ['字'.repeat(400_000), '分几次']]) {
    await paste(value)
    await expect(page.getByTestId('aiws-richtext-refused')).toContainText(words)
    expect(await editorDoc(page)).toEqual(before)
    expect(await selection(page, 'n-end')).toMatchObject({ anchor: 1, head: 3 })
  }
  await page.keyboard.type('换')
  await expectAllCommitted(page)
  await expect.poll(() => inBackend(api, ws.workspace_id, 'n-end')).toMatch(/^.换.*先写一句$/)
})

test('RT12 to the source and back: the same words stay selected, in the same direction (R9)', async ({ api, user }) => {
  const ws = await api.sample(ALICE, `rt12 ${Date.now()}`)
  const page = await user(ALICE, ws.workspace_id)
  const source = page.getByTestId('aiws-md-source')
  for (const [id, from, count, back] of [['n-end', 2, 3, false], ['n-end', 2, 3, true], ['n-title', 0, 2, false], ['n-ol1p', 1, 2, false]] as const) {
    await selectChars(page, id, from, count, back)
    const words = await page.evaluate(() => window.getSelection()?.toString())
    const was = await selection(page, id)
    await page.keyboard.press('Control+/')
    await expect(source).toBeFocused()
    expect(await source.evaluate((area: HTMLTextAreaElement) => [area.value.slice(area.selectionStart, area.selectionEnd), area.selectionDirection])).toEqual([words, back ? 'backward' : 'forward'])
    await page.keyboard.press('Control+/')
    await expect(page.getByTestId('aiws-richtext-notes')).toBeFocused()
    await expect.poll(() => selection(page, id)).toEqual(was)
  }
  // Shift+Tab takes an indentation off, it never puts one in; the undo of the text area stays
  await page.keyboard.press('Control+/')
  await source.press('Control+End')
  await page.keyboard.type('\n\n- 甲\n    - 乙')
  await page.keyboard.press('Shift+Tab')
  await expect(source).toHaveValue(/- 甲\n- 乙$/)
  await page.keyboard.press('Shift+Tab')
  await expect(source).toHaveValue(/- 甲\n- 乙$/)
  await expect.poll(async () => { const last = (await api.ast(ALICE, ws.workspace_id, 'notes')).content.at(-1); return [last.type, last.content.map(text)] }).toEqual(['bullet_list', ['甲', '乙']])
  // a paragraph made a heading in the source is the same block
  await source.evaluate((area: HTMLTextAreaElement) => { const at = area.value.indexOf('以上为'); area.setSelectionRange(at, at) })
  await page.keyboard.type('## ')
  await expect.poll(async () => find(await api.ast(ALICE, ws.workspace_id, 'notes'), 'n-end')?.type).toBe('heading')
  await expectAllCommitted(page)
})

// ---------------------------------------------------------------- the first key, sizes

test('RT13 on a canvas the first key is not lost: slow load, an input method, fast typing; each key acts where the user is (E5)', async ({ api, user }) => {
  const ws = await twoCards(api, 'rt13')
  const page = await user(ALICE, ws.workspace_id, openCanvas)
  const body = () => inBackend(api, ws.workspace_id, 'g-1', 'guide')
  const editor = page.getByTestId('aiws-richtext-guide')
  const at = await page.getByTestId('aiws-canvas-block-one').boundingBox()
  if (!at) throw new Error('no card')
  const cdp = await page.context().newCDPSession(page)
  // the text loads slowly: every key typed meanwhile is in it, in order
  let slow = true
  await page.route('**/kapi/aiworkspace', async (route) => {
    const { method } = route.request().postDataJSON() as { method: string }
    if (slow && method === 'doc.get_collab_state') await new Promise((resolve) => setTimeout(resolve, 900))
    await route.continue()
  })
  await page.mouse.click(at.x + 60, at.y + 30)
  await expect(editor).toHaveCount(0)
  await page.keyboard.type('abc def')
  await expect(editor).toBeFocused({ timeout: 10_000 })
  await page.keyboard.type('!')
  await expect.poll(body).toBe('从东口出站abc def!')
  slow = false
  // Esc: out of the text (the Block stays selected), then out of the selection
  await page.keyboard.press('Escape')
  await expect(editor).toHaveCount(0)
  await expect(page.getByTestId('aiws-canvas-block-one')).toHaveClass(/is-selected/)
  // an input method on the selected Block: the word goes in whole, nothing of its letters
  const catcher = page.locator('[data-type-catcher]')
  await expect(catcher).toBeFocused()
  await cdp.send('Input.imeSetComposition', { text: 'ni', selectionStart: 2, selectionEnd: 2 })
  await cdp.send('Input.imeSetComposition', { text: 'nihao', selectionStart: 5, selectionEnd: 5 })
  await expect(editor).toHaveCount(0)
  await cdp.send('Input.insertText', { text: '你好' })
  await expect(editor).toBeFocused()
  await cdp.send('Input.imeSetComposition', { text: 'a', selectionStart: 1, selectionEnd: 1 })
  await cdp.send('Input.insertText', { text: '啊' })
  await expect.poll(body).toBe('从东口出站abc def!你好啊')
  // a composition given up writes nothing and opens nothing
  await page.keyboard.press('Escape')
  await expect(catcher).toBeFocused()
  await cdp.send('Input.imeSetComposition', { text: 'x', selectionStart: 1, selectionEnd: 1 })
  await cdp.send('Input.imeSetComposition', { text: '', selectionStart: 0, selectionEnd: 0 })
  await expect(editor).toHaveCount(0)
  // the canvas still has its keys: arrows move the Block, Delete removes it, Ctrl+Z brings it back
  const left = async () => (await page.getByTestId('aiws-canvas-block-one').boundingBox())?.x ?? 0
  const was = await left()
  await page.keyboard.press('Shift+ArrowRight')
  await expect.poll(left).toBeGreaterThan(was + 5)
  await page.keyboard.press('Delete')
  await expect(page.getByTestId('aiws-canvas-block-one')).toHaveCount(0)
  await page.keyboard.press('Control+z')
  await expect(page.getByTestId('aiws-canvas-block-one')).toBeVisible()
  // in the text the same keys are the text's
  await page.mouse.dblclick(at.x + 70, at.y + 30)
  await expect(editor).toBeFocused()
  const place = await page.getByTestId('aiws-canvas-block-one').boundingBox()
  await page.keyboard.press('Control+a')
  await page.keyboard.press('ArrowRight')
  await page.keyboard.press('Backspace')
  await page.keyboard.press('ArrowLeft')
  await page.keyboard.press('Delete')
  await expect.poll(body).toBe('从东口出站abc def!你')
  expect(await page.getByTestId('aiws-canvas-block-one').boundingBox()).toEqual(place)
  await expect(page.getByTestId('aiws-canvas-block-two')).toBeVisible()
  await expectAllCommitted(page)
})

test('RT15 a text that needs the write lock takes it when typing opens it, and what was typed meanwhile goes in (E5)', async ({ api, user }) => {
  const ws = await twoCards(api, 'rt15')
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read', 'update', 'append', 'comment'] }] })
  expect((await api.commit(ALICE, ws, [{ op: 'entity.set_write_policy', entity_id: 'guide', policy: 'lock_required', expect: { rev: (await api.read(ALICE, ws.workspace_id, 'guide')).meta_rev } }])).status).toBe('accepted')
  const page = await user(ALICE, ws.workspace_id, openCanvas)
  const at = await page.getByTestId('aiws-canvas-block-one').boundingBox()
  if (!at) throw new Error('no card')
  await page.route('**/kapi/aiworkspace', async (route) => {
    if ((route.request().postDataJSON() as { method: string }).method.startsWith('lock.')) await new Promise((resolve) => setTimeout(resolve, 800))
    await route.continue()
  })
  await page.mouse.click(at.x + 60, at.y + 30)
  await page.keyboard.type('先打的字 abc')
  await expect(page.getByTestId('aiws-richtext-guide')).toBeFocused({ timeout: 10_000 })
  await page.keyboard.type('!')
  await expect.poll(() => inBackend(api, ws.workspace_id, 'g-1', 'guide')).toBe('从东口出站先打的字 abc!')
  await expectAllCommitted(page)
})

test('RT15 cut and pasted back, or dragged, a paragraph keeps its id and what was said about it; a copy is new (D4)', async ({ api, user }) => {
  const ws = await api.sample(ALICE, `rt15 ${Date.now()}`)
  const read = async () => ((await api.ast(ALICE, ws.workspace_id, 'notes')).content as Json[]).map((node) => [node.attrs.block_id as string, text(node)])
  const before = await read()
  const page = await user(ALICE, ws.workspace_id)
  const whole = async (id: string) => {
    await block(page, id).click()
    await page.keyboard.press('Home')
    await page.keyboard.press('Shift+End')
  }
  const intro = before.find(([id]) => id === 'n-intro')
  const end = before.find(([id]) => id === 'n-end')
  if (!intro || !end) throw new Error('the sample changed')
  await whole('n-intro')
  await page.keyboard.press('ControlOrMeta+x')
  await expect.poll(() => inEditor(page, 'n-intro')).toBe('')
  await block(page, 'n-end').click()
  await page.keyboard.press('End')
  await page.keyboard.press('Enter')
  await page.keyboard.press('ControlOrMeta+v')
  await expect.poll(async () => (await read()).at(-1)).toEqual(intro)
  expect((await read()).filter(([id]) => id === 'n-intro')).toHaveLength(1)
  // pasted once more it is a copy
  await page.keyboard.press('Enter')
  await page.keyboard.press('ControlOrMeta+v')
  await expect.poll(async () => (await read()).filter(([, words]) => words === intro[1]).length).toBe(2)
  const after = await read()
  expect(after.at(-1)?.[0]).not.toBe('n-intro')
  expect(new Set(after.map(([id]) => id)).size).toBe(after.length)
  await expectAllCommitted(page)
})

test('RT14 text sizes S to XL differ in text, headings and code; opening the editor moves no line; long content stays in the card (R10)', async ({ api, user }) => {
  const ws = await api.freeCanvas(ALICE, `rt14 ${Date.now()}`)
  const t = (value: string, marks?: unknown[]) => ({ type: 'text', text: value, ...(marks ? { marks } : {}) })
  const p = (id: string, ...content: unknown[]) => ({ type: 'paragraph', attrs: { block_id: id }, content })
  const long = `https://example.com/${'a'.repeat(160)}`
  const content = (id: string) => ({ type: 'doc', content: [
    { type: 'heading', attrs: { block_id: `${id}-h`, level: 1 }, content: [t('标题')] },
    p(`${id}-p`, t('正文一段，够长就会折行，静态和编辑要在同一行折。')), p(`${id}-empty`),
    { type: 'bullet_list', attrs: { block_id: `${id}-l` }, content: [{ type: 'list_item', attrs: { block_id: `${id}-li` }, content: [p(`${id}-lp`, t('列表项'))] }] },
    p(`${id}-link`, t(long, [{ type: 'link', attrs: { href: long } }])),
    { type: 'code_block', attrs: { block_id: `${id}-c` }, content: [t(`const line = '${'x'.repeat(160)}'`)] },
    { type: 'table', attrs: { block_id: `${id}-t` }, content: [{ type: 'table_row', content: Array.from({ length: 9 }, (_, i) => ({ type: 'table_cell', content: [t(`第 ${i + 1} 列`)] })) }] },
    p(`${id}-end`, t('结尾')),
  ] })
  const sizes = ['s', 'm', 'l', 'xl']
  const made = await api.commit(ALICE, ws, sizes.flatMap((size, i) => [
    { op: 'entity.create', entity_id: `text-${size}`, type_id: 'buckyos.richtext', parent_id: 'free-content', order_key: 'abcd'[i], payload: { content: content(size) } },
    { op: 'entity.create', entity_id: `card-${size}`, type_id: 'buckyos.cell', parent_id: 'free', order_key: 'efgh'[i], placement: { x: 40 + i * 340, y: 60, w: 320, h: 640 }, payload: { view: { type: 'richtext' }, source_ref: { entity_id: `text-${size}` }, config: { text_size: size } } },
  ]))
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const page = await user(ALICE, ws.workspace_id, openCanvas)
  const measure = (size: string) => page.evaluate((id) => {
    const card = document.querySelector<HTMLElement>(`[data-testid="aiws-canvas-block-card-${id}"]`)
    const prose = card?.querySelector<HTMLElement>('.aiws-prose')
    if (!card || !prose) return null
    const box = card.getBoundingClientRect()
    const px = (el: Element | null) => (el ? Math.round(parseFloat(getComputedStyle(el).fontSize) * 10) / 10 : 0)
    return {
      sizes: [px(prose), px(prose.querySelector('h1')), px(prose.querySelector('pre'))],
      lines: [...prose.querySelectorAll('[data-block-id]')].map((el) => { const r = el.getBoundingClientRect(); return [el.getAttribute('data-block-id'), Math.round(r.top - box.top), Math.round(r.height)] }),
      out: [...prose.querySelectorAll<HTMLElement>('p, h1, li, pre, table')].filter((el) => el.getBoundingClientRect().right > box.right + 1).length,
      over: (card.querySelector('.aiws-block-body')?.scrollWidth ?? 0) - (card.querySelector('.aiws-block-body')?.clientWidth ?? 0),
    }
  }, size)
  await expect(page.getByTestId('aiws-canvas-block-card-xl').locator('h1')).toBeVisible()
  const stat = await Promise.all(sizes.map(measure))
  expect(stat.map((item) => item?.sizes[0])).toEqual([12, 13, 17, 22])
  for (const k of [1, 2]) for (let i = 1; i < sizes.length; i++) expect(stat[i]?.sizes[k] ?? 0).toBeGreaterThan(stat[i - 1]?.sizes[k] ?? 0)
  expect(stat.map((item) => [item?.out, item?.over])).toEqual(sizes.map(() => [0, 0]))
  for (const [i, size] of sizes.entries()) {
    await page.getByTestId(`aiws-canvas-block-card-${size}`).locator(`[data-block-id="${size}-p"]`).dblclick()
    await expect(page.getByTestId(`aiws-richtext-text-${size}`)).toBeFocused()
    expect((await measure(size))?.lines).toEqual(stat[i]?.lines)
    await page.keyboard.press('Escape')
  }
})

test('RT16 far more written than one update may hold while nothing could be sent: it goes in parts, whole and in order', async ({ api, user }) => {
  const ws = await api.sample(ALICE, `rt16 ${Date.now()}`)
  const page = await user(ALICE, ws.workspace_id)
  let cut = true
  const sizes: number[] = []
  await page.route('**/kapi/aiworkspace', async (route) => {
    const { method, params } = route.request().postDataJSON() as { method: string; params: Json }
    if (cut && (method === 'doc.commit' || method === 'doc.get_submission')) { await route.abort('connectionreset'); return }
    if (method === 'doc.commit' && params.operations?.[0]?.op === 'richtext.apply_update') sizes.push(params.operations[0].update.length * 3 / 4)
    await route.continue()
  })
  await block(page, 'n-end').click()
  await page.keyboard.press('End')
  const paste = (value: string) => page.evaluate((data) => {
    const transfer = new DataTransfer()
    transfer.setData('text/plain', data)
    document.querySelector('[data-testid="aiws-richtext-notes"]')?.dispatchEvent(new ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true }))
  }, value)
  for (const word of ['甲', '乙', '丙', '丁']) await paste(word.repeat(110_000))
  await page.keyboard.type('写完了')
  await expect(page.getByTestId('aiws-save-summary')).toHaveAttribute('data-unsaved', '1')
  cut = false
  await expect.poll(async () => (await inBackend(api, ws.workspace_id, 'n-end')).length, { timeout: 60_000 }).toBeGreaterThan(440_000)
  await expectAllCommitted(page)
  const saved = await inBackend(api, ws.workspace_id, 'n-end')
  expect(saved.replace(/(.)\1+/g, '$1')).toMatch(/甲乙丙丁写完了$/)
  expect(saved).toBe(await inEditor(page, 'n-end'))
  expect(sizes.length).toBeGreaterThan(1)
  expect(Math.max(...sizes)).toBeLessThanOrEqual(1024 * 1024 + 4)
  await expect(drafts(page)).toHaveCount(0)
})

test('RT17 two Blocks of one text in a window: an answer to the first words does not say the later ones are saved (R5); an answer that got lost is settled by the change stream', async ({ api, user }) => {
  const ws = await twoCards(api, 'rt17')
  const page = await user(ALICE, ws.workspace_id, openCanvas)
  const waiting: (() => void)[] = []
  let hold = true
  await page.route('**/kapi/aiworkspace', async (route) => {
    const { method, params } = route.request().postDataJSON() as { method: string; params: Json }
    if (method !== 'doc.commit' || params.operations?.[0]?.op !== 'richtext.apply_update') { await route.continue(); return }
    if (hold) await new Promise<void>((resolve) => waiting.push(resolve))
    await route.continue()
  })
  const summary = page.getByTestId('aiws-save-summary')
  await page.getByTestId('aiws-canvas-block-one').locator('[data-block-id="g-1"]').dblclick()
  await page.keyboard.press('End')
  await page.keyboard.type('甲写的')
  await expect.poll(() => waiting.length).toBe(1)
  await page.keyboard.press('Escape')
  await page.getByTestId('aiws-canvas-block-two').locator('[data-block-id="g-1"]').dblclick()
  await expect(page.getByTestId('aiws-canvas-block-two').getByTestId('aiws-richtext-guide')).toBeFocused()
  await page.keyboard.press('End')
  await page.keyboard.type('乙写的')
  waiting.splice(0).forEach((go) => go())
  await expect.poll(() => inBackend(api, ws.workspace_id, 'g-1', 'guide')).toBe('从东口出站甲写的')
  await expect.poll(() => waiting.length).toBe(1)
  await expect(summary).toHaveAttribute('data-unsaved', '1')
  hold = false
  waiting.splice(0).forEach((go) => go())
  await expect.poll(() => inBackend(api, ws.workspace_id, 'g-1', 'guide')).toBe('从东口出站甲写的乙写的')
  await expectAllCommitted(page)

  // accepted, but the answer never came: what the change stream brings settles it
  let lose = true
  await page.route('**/kapi/aiworkspace', async (route) => {
    const { method, params } = route.request().postDataJSON() as { method: string; params: Json }
    if (lose && method === 'doc.get_submission') { await route.abort('connectionreset'); return }
    if (!lose || method !== 'doc.commit' || params.operations?.[0]?.op !== 'richtext.apply_update') { await route.fallback(); return }
    await route.fetch()
    await route.abort('connectionreset')
  })
  await page.keyboard.type('，走路五分钟')
  await expect.poll(() => inBackend(api, ws.workspace_id, 'g-1', 'guide')).toBe('从东口出站甲写的乙写的，走路五分钟')
  await expectAllCommitted(page)
  lose = false
  expect(await inEditor(page, 'g-1', 'guide')).toBe('从东口出站甲写的乙写的，走路五分钟')
})
