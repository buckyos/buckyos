/* 流式页交互改进 (design/workspace/流式页交互改进.md): the page as a document — handles, insertion where the user is,
 * keyboard; rich text without an editing step (shortcuts, `/`, format bubble, Markdown paste); the Markdown source
 * ("notepad") mode and its block-level sync; the table as a database grid. Real backend, sample workspace. */

import type { Page } from '@playwright/test'
import { markdownCodec } from '../../src/app/aiworkspace/richtext/markdownSource'
import { buildRichTextSchema } from '../../src/app/aiworkspace/richtext/schema'
import { core, expect, expectAllCommitted, openWorkspace, setCanvasMode, test, type Api } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'

// The backend's JSON results are inspected ad hoc.
// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any

const notes = (page: Page) => page.getByTestId('aiws-richtext-notes')
const frame = (page: Page, cellId: string) => page.getByTestId(`aiws-cell-frame-${cellId}`)

async function order(api: Api, workspaceId: string, parent = 'surface-main'): Promise<string[]> {
  const children = (await api.children(ALICE, workspaceId, parent)) as { entity_id: string; type_id: string; view_type?: string; kind?: string }[]
  return children.filter((child) => child.type_id === 'buckyos.cell' || child.kind === 'group').map((child) => child.entity_id)
}

/** The editor document of the notes (test hook), top-level blocks only. */
async function editorBlocks(page: Page): Promise<Json[]> {
  return page.evaluate(() => (window as unknown as { __aiwsTestHooks: { editors: Record<string, () => { content: unknown[] }> } }).__aiwsTestHooks.editors.notes().content)
}

/** Put the caret on a new line after the last paragraph of the notes. */
async function newLineAtEnd(page: Page) {
  await notes(page).locator('[data-block-id="n-end"]').click()
  await page.keyboard.press('End')
  await page.keyboard.press('Enter')
}

const text = (node: Json): string => (node?.text ?? '') + ((node?.content ?? []) as Json[]).map(text).join('')

test('FP01 the page is a document: no frames, handles on hover, title renamed in place, view mode offers notes only', async ({ page, api }) => {
  const ws = await api.sample(ALICE, `fp01 ${Date.now()}`)
  await openWorkspace(page, ALICE, ws.workspace_id)
  const notesFrame = frame(page, 'cell-notes')
  await expect(notesFrame).toBeVisible()
  // no header row, no type label, no "编辑中": the text is the Block
  await expect(page.locator('[data-testid="aiws-flow"] .aiws-cell-head')).toHaveCount(0)
  await expect(page.getByTestId('aiws-flow')).not.toContainText('编辑中')
  await expect(notesFrame.locator('.aiws-inline-tools')).toHaveCount(0)
  // the handles show for the hovered Block only
  await notesFrame.hover()
  await expect(page.getByTestId('aiws-flow-handle-cell-notes')).toBeVisible()
  await expect(notesFrame.locator('.aiws-flow-gutter')).toHaveCSS('opacity', '1')
  await expect(frame(page, 'cell-info').locator('.aiws-flow-gutter')).toHaveCSS('opacity', '0')
  // a table carries its title line; clicking it renames the Block
  await expect(page.getByTestId('aiws-cell-title-cell-all-tasks')).toHaveText('全部任务')
  await page.getByTestId('aiws-cell-title-cell-all-tasks').click()
  await page.getByTestId('aiws-cell-title-input-cell-all-tasks').fill('任务总表')
  await page.getByTestId('aiws-cell-title-input-cell-all-tasks').press('Enter')
  await expect(page.getByTestId('aiws-cell-title-cell-all-tasks')).toHaveText('任务总表')
  await expect.poll(async () => (await api.read(ALICE, ws.workspace_id, 'cell-all-tasks')).content.payload.title).toBe('任务总表')
  // the page title is renamed where it is shown
  await page.getByTestId('aiws-page-title').click()
  await page.getByTestId('aiws-page-title-input').fill('项目周报')
  await page.getByTestId('aiws-page-title-input').press('Enter')
  await expect(page.getByTestId('aiws-page-title')).toHaveText('项目周报')
  await expect.poll(async () => (await api.read(ALICE, ws.workspace_id, 'surface-main')).content.payload.title).toBe('项目周报')
  await expectAllCommitted(page)
  await setCanvasMode(page, 'view')
  await notesFrame.hover()
  await expect(page.getByTestId('aiws-add-open-surface-main')).toHaveCount(0)
  await expect(page.getByTestId('aiws-flow-continue')).toHaveCount(0)
  await expect(page.getByTestId('aiws-md-toggle')).toHaveCount(0)
  await page.getByTestId('aiws-page-title').click()
  await expect(page.getByTestId('aiws-page-title-input')).toHaveCount(0)
  await notesFrame.hover()
  await page.getByTestId('aiws-flow-plus-cell-notes').click()
  const menu = page.getByTestId('aiws-flow-add-menu')
  await expect(menu.getByRole('menuitem')).toHaveCount(2)
  await expect(menu.getByTestId('aiws-menu-existing-note')).toBeVisible()
  await menu.getByTestId('aiws-flow-add-note').click()
  await page.getByTestId('aiws-note-draft').locator('textarea').fill('查看时留下的讨论')
  await page.getByTestId('aiws-note-draft-save').click()
  await expect(page.getByTestId('aiws-flow')).toContainText('查看时留下的讨论')
  await expectAllCommitted(page)
})

test('FP02 Markdown shortcuts while typing, Backspace undoes one, Markdown pasted as text becomes formatted', async ({ page, api }) => {
  const ws = await api.sample(ALICE, `fp02 ${Date.now()}`)
  await openWorkspace(page, ALICE, ws.workspace_id)
  await newLineAtEnd(page)
  await page.keyboard.type('## 小结')
  await page.keyboard.press('Enter')
  await page.keyboard.type('- 第一条')
  await page.keyboard.press('Enter')
  await page.keyboard.type('第二条')
  // an empty item leaves the list
  await page.keyboard.press('Enter')
  await page.keyboard.press('Enter')
  await page.keyboard.type('这是**重点**和`代码`。')
  await page.keyboard.press('Enter')
  // "> " makes a quote; Backspace right after gives the typed characters back
  await page.keyboard.type('> ')
  await page.keyboard.press('Backspace')
  await page.keyboard.type('不是引用')
  await expectAllCommitted(page)
  const blocks = await editorBlocks(page)
  const heading = blocks.find((node) => node.type === 'heading' && text(node) === '小结')
  expect(heading?.attrs.level).toBe(2)
  const list = blocks.find((node) => node.type === 'bullet_list' && text(node).includes('第一条'))
  expect(list?.content.map(text)).toEqual(['第一条', '第二条'])
  const marked = blocks.find((node) => text(node).startsWith('这是'))
  expect(JSON.stringify(marked)).toContain('{"type":"strong"}')
  expect(JSON.stringify(marked)).toContain('{"type":"code"}')
  expect(text(marked)).toBe('这是重点和代码。')
  expect(blocks.some((node) => node.type === 'paragraph' && text(node) === '> 不是引用')).toBe(true)
  // the backend has the same document
  const ast = await api.ast(ALICE, ws.workspace_id, 'notes')
  expect(JSON.stringify(ast)).toContain('小结')

  // Markdown pasted as plain text
  await page.keyboard.press('Enter')
  await page.evaluate(() => {
    const data = new DataTransfer()
    data.setData('text/plain', '### 粘贴的标题\n\n1. 甲\n2. 乙\n\n[链接](https://example.com)')
    document.querySelector('[data-testid="aiws-richtext-notes"]')?.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
  })
  await expectAllCommitted(page)
  const after = await editorBlocks(page)
  expect(after.find((node) => node.type === 'heading' && text(node) === '粘贴的标题')?.attrs.level).toBe(3)
  expect(after.find((node) => node.type === 'ordered_list')?.content.map(text)).toEqual(['甲', '乙'])
  expect(JSON.stringify(after)).toContain('https://example.com')
})

test('FP03 the / menu: filters, turns the line into a heading, inserts a table right after the text', async ({ page, api }) => {
  const ws = await api.sample(ALICE, `fp03 ${Date.now()}`)
  await openWorkspace(page, ALICE, ws.workspace_id)
  await newLineAtEnd(page)
  await page.keyboard.type('/')
  const menu = page.getByTestId('aiws-slash-menu')
  await expect(menu).toBeVisible()
  await expect(menu.getByTestId('aiws-slash-h1')).toBeVisible()
  await expect(menu.getByTestId('aiws-slash-block-table')).toBeVisible()
  await page.keyboard.type('h3')
  await expect(menu.getByTestId('aiws-slash-h3')).toHaveAttribute('aria-selected', 'true')
  await expect(menu.getByTestId('aiws-slash-bullet')).toHaveCount(0)
  await page.keyboard.press('Enter')
  await expect(menu).toHaveCount(0)
  await page.keyboard.type('三级标题')
  await expectAllCommitted(page)
  const blocks = await editorBlocks(page)
  expect(blocks.find((node) => text(node) === '三级标题')?.attrs.level).toBe(3)
  expect(JSON.stringify(blocks)).not.toContain('/h3')
  // Esc closes the menu and keeps the slash as text
  await page.keyboard.press('Enter')
  await page.keyboard.type('/')
  await expect(menu).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(menu).toHaveCount(0)
  await page.keyboard.press('Backspace')
  // a table from the menu goes right after this text Block
  await page.keyboard.type('/表格')
  await page.getByTestId('aiws-slash-block-table').click()
  await expect.poll(async () => (await order(api, ws.workspace_id)).length).toBe(6)
  const now = await order(api, ws.workspace_id)
  expect(now[0]).toBe('cell-notes')
  expect(now.slice(2)).toEqual(['cell-all-tasks', 'cell-open-tasks', 'cell-info', 'cell-diagram'])
  await expect(frame(page, now[1])).toBeVisible()
  // a new table has a name (a counter, 核心 API 调整 R19): the heading shows it until the Block gets a title
  await expect(page.getByTestId(`aiws-cell-title-${now[1]}`)).toHaveText(/^table-\d+$/)
  await expectAllCommitted(page)
})

test('FP04 Markdown source ("notepad") mode: typed text reaches the rich text block by block, ids survive, the mode is remembered', async ({ page, api }) => {
  const ws = await api.sample(ALICE, `fp04 ${Date.now()}`)
  await openWorkspace(page, ALICE, ws.workspace_id)
  await frame(page, 'cell-notes').hover()
  await page.getByTestId('aiws-md-toggle').first().click()
  const source = page.getByTestId('aiws-md-source')
  await expect(source).toBeVisible()
  await expect(source).toBeFocused()
  const initial = await source.inputValue()
  expect(initial.startsWith('# 本周项目进展\n\n')).toBe(true)
  expect(initial).toContain('[任务 42 详情](entity:task-42-details)')
  expect(initial).toContain('](embed:cell-open-tasks)')
  // typed at the end: new blocks after the last one
  await source.press('Control+End')
  await page.keyboard.type('\n\n> 引用一段\n\n1. 一\n2. 二')
  await expect.poll(async () => JSON.stringify(await api.ast(ALICE, ws.workspace_id, 'notes'))).toContain('引用一段')
  // a change inside one block replaces that block only, keeping its id (annotations stay anchored)
  const value = await source.inputValue()
  await source.fill(value.replace('# 本周项目进展', '# 本周进展').replace('- 对象与稳定引用', '- 对象与**稳定**引用'))
  await expect.poll(async () => JSON.stringify(await api.ast(ALICE, ws.workspace_id, 'notes'))).toContain('本周进展')
  await expectAllCommitted(page)
  const ast = await api.ast(ALICE, ws.workspace_id, 'notes')
  const top = ast.content as Json[]
  expect(top.map((node) => node.attrs?.block_id).slice(0, 5)).toEqual(['n-title', 'n-intro', 'n-list', 'n-embed', 'n-end'])
  expect(text(top[0])).toBe('本周进展')
  expect(top[3].type).toBe('object_embed')
  expect(top[3].attrs.ref.entity_id).toBe('cell-open-tasks')
  expect(JSON.stringify(top[1])).toContain('task-42-details')
  expect(JSON.stringify(top[2])).toContain('{"type":"strong"}')
  expect(top.some((node) => node.type === 'blockquote')).toBe(true)
  expect(top.find((node) => node.type === 'ordered_list')?.content.map(text)).toEqual(['一', '二'])
  // the text the user typed is never rewritten under the caret
  expect(await source.inputValue()).toContain('- 对象与**稳定**引用')
  // remembered on this device: opened again, the text is in source mode
  await openWorkspace(page, ALICE, ws.workspace_id)
  await expect(page.getByTestId('aiws-md-source')).toBeVisible({ timeout: 30_000 })
  // back to the formatted view (Ctrl+/): the caret stays in the text
  await page.getByTestId('aiws-md-source').press('Control+/')
  await expect(page.getByTestId('aiws-md-source')).toHaveCount(0)
  await expect(notes(page).locator('h1')).toHaveText('本周进展')
  await expect(notes(page).locator('blockquote')).toContainText('引用一段')
})

test('FP04 escaped outline survives reopening Markdown source and editing one word', async ({ page, api }) => {
  const ws = await api.sample(ALICE, `escaped outline ${Date.now()}`)
  await openWorkspace(page, ALICE, ws.workspace_id)
  const toggle = frame(page, 'cell-notes').getByTestId('aiws-md-toggle')
  const source = frame(page, 'cell-notes').getByTestId('aiws-md-source')
  const outline = ['\\===', '\\- Agent 核心机制\\', '&#x20; \\- chat_route\\', '&#x20;   \\- 选择runtime\\', '&#x20;     \\- work_simple\\', '&#x20;       \\- 最后一行\\'].join('\n')
  const lines = ['=== - Agent 核心机制', '  - chat_route', '    - 选择runtime', '      - work_simple', '        - 最后一行\\']
  await toggle.click()
  await source.fill(outline)
  await source.press('Control+/')
  await expect(notes(page).locator('p')).toHaveCount(1)
  const storedLines = async () => (await api.ast(ALICE, ws.workspace_id, 'notes')).content[0].content
    .map((node: Json) => node.type === 'hard_break' ? '\n' : node.text).join('').split('\n')
  await expect.poll(storedLines).toEqual(lines)
  await openWorkspace(page, ALICE, ws.workspace_id)
  await toggle.click()
  await source.fill((await source.inputValue()).replace('选择runtime', '选择环境'))
  await source.press('Control+/')
  await expect.poll(storedLines).toEqual(lines.map((line) => line.replace('选择runtime', '选择环境')))
})

test('FP04 a deeply nested Markdown list can be saved verbatim', async ({ page, api }) => {
  const ws = await api.sample(ALICE, `deep outline ${Date.now()}`)
  await openWorkspace(page, ALICE, ws.workspace_id)
  const block = frame(page, 'cell-notes')
  await block.getByTestId('aiws-md-toggle').click()
  const source = block.getByTestId('aiws-md-source')
  const outline = ['- 机制', '  - 任务', '    - 执行', '      - runtime', '        - 子任务'].join('\n')
  await source.fill(outline)
  await source.press('Control+/')
  await expect(source).toHaveValue(outline)
  await block.getByTestId('aiws-md-toggle').click()
  await expect(source).toHaveValue(outline)
  await block.getByTestId('aiws-md-save-plain').click()
  await source.press('Control+/')
  await expect.poll(async () => {
    const { content } = await api.ast(ALICE, ws.workspace_id, 'notes')
    return content.flatMap((p: Json) => p.content ?? []).map((node: Json) => node.type === 'hard_break' ? '\n' : node.text).join('')
  }).toBe(outline)
  await openWorkspace(page, ALICE, ws.workspace_id)
  await expect(notes(page).locator('p')).toHaveCount(1)
  await expect(notes(page).locator('br')).toHaveCount(4)
})

test('FP04 refreshing with a pending source edit keeps the original in local drafts', async ({ page, api }) => {
  const ws = await api.sample(ALICE, `source recovery ${Date.now()}`)
  await openWorkspace(page, ALICE, ws.workspace_id)
  const block = frame(page, 'cell-notes')
  await block.getByTestId('aiws-md-toggle').click()
  const input = '# 变更记录\n\n  \\- 待验证\\'
  await block.getByTestId('aiws-md-source').evaluate((el, value) => {
    (el as HTMLTextAreaElement).value = value
    el.dispatchEvent(new Event('input', { bubbles: true }))
    location.reload()
  }, input)
  await openWorkspace(page, ALICE, ws.workspace_id)
  const drafts = block.getByTestId('aiws-drafts')
  await drafts.getByRole('button').first().click()
  await expect(drafts.locator('textarea[readonly]')).toHaveValue(input)
})

test('Markdown source preserves a literal indented outline, blank lines, and inline formatting on re-edit', () => {
  const wasm = core()
  const schema = buildRichTextSchema(JSON.parse(wasm.richtext_schema()))
  const codec = markdownCodec(wasm, (id) => id)
  const br = { type: 'hard_break' }
  const literal = (text: string) => ({ type: 'text', text })
  const paragraph = schema.nodeFromJSON({ type: 'paragraph', attrs: { block_id: 'outline' }, content: [
    literal('==='), br, literal('- Agent'), br, literal('  - chat_route'), br, literal('    - nested'), br,
    literal('      - deeper'), br, literal('        - deepest'), br, br,
    literal('1. text'), br, literal('\t # **literal** &amp; [ref](entity:ref) \\ '), br,
    { type: 'text', text: 'bold', marks: [{ type: 'strong' }] }, literal(' and '),
    { type: 'text', text: 'code_name', marks: [{ type: 'code' }] }, br, literal('last\\'), br,
  ] })
  const source = codec.toMd(paragraph)
  const parsed = codec.parse(source)
  expect(parsed).toHaveLength(1)
  expect(parsed[0].type).toBe('paragraph')
  expect(schema.nodeFromJSON(parsed[0]).content.toJSON()).toEqual(paragraph.content.toJSON())
})

test('FP05 source mode and a colleague: changes from elsewhere come in, my typing is kept', async ({ browser, api }) => {
  const ws = await api.sample(ALICE, `fp05 ${Date.now()}`)
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read', 'update', 'append', 'comment'] }] })
  const aliceContext = await browser.newContext({ viewport: { width: 1600, height: 1000 } })
  const bobContext = await browser.newContext({ viewport: { width: 1600, height: 1000 } })
  const alice = await aliceContext.newPage()
  const bob = await bobContext.newPage()
  await openWorkspace(alice, ALICE, ws.workspace_id)
  await openWorkspace(bob, BOB, ws.workspace_id)
  await frame(alice, 'cell-notes').hover()
  await alice.getByTestId('aiws-md-toggle').first().click()
  const source = alice.getByTestId('aiws-md-source')
  await source.press('Control+End')
  await alice.keyboard.type('\n\n甲在源码里写的一段')
  await expect.poll(async () => JSON.stringify(await api.ast(ALICE, ws.workspace_id, 'notes'))).toContain('甲在源码里写的一段')
  // bob edits the title in the formatted view
  await notes(bob).locator('[data-block-id="n-title"]').click()
  await bob.keyboard.press('End')
  await bob.keyboard.type('（乙）')
  await expect(source).toHaveValue(/^# 本周项目进展（乙）\n/, { timeout: 20_000 })
  await expect(source).toHaveValue(/甲在源码里写的一段/)
  await aliceContext.close()
  await bobContext.close()
})

test('FP06 keyboard and handles: Esc selects the Block, arrows walk, Ctrl+Shift+arrows and dragging move, menu deletes', async ({ page, api }) => {
  const ws = await api.sample(ALICE, `fp06 ${Date.now()}`)
  await openWorkspace(page, ALICE, ws.workspace_id)
  await notes(page).locator('[data-block-id="n-intro"]').click()
  await page.keyboard.press('Escape')
  await expect(frame(page, 'cell-notes')).toHaveClass(/is-selected/)
  await expect(notes(page)).not.toBeFocused()
  await page.keyboard.press('ArrowDown')
  await expect(frame(page, 'cell-all-tasks')).toHaveClass(/is-selected/)
  await expect(frame(page, 'cell-notes')).not.toHaveClass(/is-selected/)
  await page.keyboard.press('Control+Shift+ArrowUp')
  await expect.poll(() => order(api, ws.workspace_id)).toEqual(['cell-all-tasks', 'cell-notes', 'cell-open-tasks', 'cell-info', 'cell-diagram'])
  await page.keyboard.press('Escape')
  await expect(frame(page, 'cell-all-tasks')).not.toHaveClass(/is-selected/)
  // drag the record before the first Block
  await frame(page, 'cell-info').hover()
  const handle = await page.getByTestId('aiws-flow-handle-cell-info').boundingBox()
  const target = await frame(page, 'cell-all-tasks').boundingBox()
  if (!handle || !target) throw new Error('no boxes')
  await page.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2)
  await page.mouse.down()
  for (let i = 1; i <= 10; i++) await page.mouse.move(handle.x + handle.width / 2 + i, handle.y + (target.y + 6 - handle.y) * i / 10)
  await expect(page.getByTestId('aiws-flow-drop')).toBeVisible()
  await page.mouse.up()
  await expect.poll(() => order(api, ws.workspace_id)).toEqual(['cell-info', 'cell-all-tasks', 'cell-notes', 'cell-open-tasks', 'cell-diagram'])
  await expect.poll(() => page.locator('[data-testid="aiws-flow"] > [data-cell-id]').evaluateAll((nodes) => nodes.map((node) => node.getAttribute('data-cell-id'))))
    .toEqual(['cell-info', 'cell-all-tasks', 'cell-notes', 'cell-open-tasks', 'cell-diagram'])
  // a click on ⋮⋮ selects and opens the menu; deleting the picture Block from it
  await frame(page, 'cell-diagram').hover()
  await page.getByTestId('aiws-flow-handle-cell-diagram').click()
  await expect(frame(page, 'cell-diagram')).toHaveClass(/is-selected/)
  await page.getByTestId('aiws-delete-block-cell-diagram').click()
  await expect(frame(page, 'cell-diagram')).toHaveCount(0)
  await expectAllCommitted(page)
})

test('FP07 insertion where the user is: ＋ before a Block, and a click below the page continues writing', async ({ page, api }) => {
  const ws = await api.sample(ALICE, `fp07 ${Date.now()}`)
  await openWorkspace(page, ALICE, ws.workspace_id)
  await frame(page, 'cell-notes').hover()
  await page.getByTestId('aiws-flow-plus-cell-notes').click()
  await page.getByTestId('aiws-flow-add-richtext').click()
  // a new text right before the notes (the first Block), with the caret in it
  await expect.poll(async () => (await order(api, ws.workspace_id)).length).toBe(6)
  const textCell = (await order(api, ws.workspace_id))[0]
  expect((await order(api, ws.workspace_id))[1]).toBe('cell-notes')
  await expect(frame(page, textCell).locator('.ProseMirror')).toBeFocused()
  await page.keyboard.type('插在说明前面')
  await expectAllCommitted(page)
  const textSource = (await api.read(ALICE, ws.workspace_id, textCell)).content.payload.source_ref.entity_id
  expect(text(await api.ast(ALICE, ws.workspace_id, textSource))).toContain('插在说明前面')
  // ＋ of a later Block inserts between it and the one above
  await frame(page, 'cell-open-tasks').hover()
  await page.getByTestId('aiws-flow-plus-cell-open-tasks').click()
  await page.getByTestId('aiws-flow-add-group').click()
  await expect.poll(async () => (await order(api, ws.workspace_id)).length).toBe(7)
  const placed = await order(api, ws.workspace_id)
  expect(placed).toEqual([textCell, 'cell-notes', 'cell-all-tasks', placed[3], 'cell-open-tasks', 'cell-info', 'cell-diagram'])
  expect(placed[3]).not.toBe(textCell)
  // below the last Block (a picture): a click starts a new text there
  await page.getByTestId('aiws-flow-continue').click()
  await expect.poll(async () => (await order(api, ws.workspace_id)).length).toBe(8)
  const lastCell = (await order(api, ws.workspace_id))[7]
  await expect(frame(page, lastCell).locator('.ProseMirror')).toBeFocused()
  await page.keyboard.type('页尾第一段')
  await expectAllCommitted(page)
  const lastSource = (await api.read(ALICE, ws.workspace_id, lastCell)).content.payload.source_ref.entity_id
  // the last Block is text now: the next click continues it on a new line instead of adding a Block
  await page.getByTestId('aiws-flow-continue').click()
  await expect(frame(page, lastCell).locator('.ProseMirror')).toBeFocused()
  await page.keyboard.type('页尾第二段')
  await expectAllCommitted(page)
  expect((await order(api, ws.workspace_id)).length).toBe(8)
  const ast = await api.ast(ALICE, ws.workspace_id, lastSource)
  expect((ast.content as Json[]).map(text)).toEqual(['页尾第一段', '页尾第二段'])
})

test('FP08 the table as a database grid: required fields for new rows, a typed field from field management, tick boxes, keyboard between cells', async ({ page, api }) => {
  const ws = await api.sample(ALICE, `fp08 ${Date.now()}`)
  await openWorkspace(page, ALICE, ws.workspace_id)
  const all = frame(page, 'cell-all-tasks')
  const rows = async () => (await api.table(ALICE, ws.workspace_id, { source_id: 'tasks' })).rows as { record_id: string; values: Record<string, unknown> }[]
  // field types show as icons in the header; options as pills
  await expect(all.locator('.aiws-th').first().locator('svg')).toBeVisible()
  await expect(all.getByTestId('aiws-cell-task-40-status').locator('.aiws-pill')).toHaveText('完成')
  const add = all.getByTestId('aiws-add-record-cell-all-tasks')
  await add.hover()
  await add.click()
  const form = page.getByTestId('aiws-table-record-panel')
  await form.getByLabel('新记录 任务').fill('第一条新任务')
  await form.getByTestId('aiws-table-record-add-next').click()
  await expect(form.getByLabel('新记录 任务')).toHaveValue('')
  await form.getByLabel('新记录 任务').fill('第二条新任务')
  await form.getByTestId('aiws-table-record-add').click()
  await expect.poll(async () => (await rows()).length).toBe(7)
  await expect(all.getByTestId('aiws-row').filter({ hasText: '第二条新任务' })).toBeVisible()
  await all.getByTestId('aiws-fields-cell-all-tasks').click()
  const manager = page.getByRole('dialog').getByTestId('aiws-field-manager')
  await manager.getByLabel('新字段名').fill('已复核')
  await manager.getByLabel('新字段类型').selectOption('boolean')
  await manager.getByTestId('aiws-add-field').click()
  await all.getByTestId('aiws-fields-cell-all-tasks').click()
  await expect(manager).toHaveCount(0)
  await expect(all.locator('.aiws-th').filter({ hasText: '已复核' })).toBeVisible()
  const fieldId = ((await api.read(ALICE, ws.workspace_id, 'tasks')).content.fields as { field_id: string; name: string }[]).find((f) => f.name === '已复核')?.field_id as string
  // a tick box writes with one click
  await page.getByLabel('已复核 task-41', { exact: true }).check()
  await expect.poll(async () => (await rows()).find((row) => row.record_id === 'task-41')?.values[fieldId]).toBe(true)
  // arrows move between cells; a typed character starts editing with it; Tab commits and moves on
  await all.getByTestId('aiws-cell-task-40-title').locator('button.aiws-cell-value').focus()
  await page.keyboard.press('ArrowDown')
  await expect(all.getByTestId('aiws-cell-task-41-title').locator('button.aiws-cell-value')).toBeFocused()
  for (let i = 0; i < 4; i++) await page.keyboard.press('ArrowRight')
  await expect(all.getByTestId('aiws-cell-task-41-owner').locator('button.aiws-cell-value')).toBeFocused()
  // (an ASCII key: Playwright sends no keydown for characters outside a US layout)
  await page.keyboard.press('Z')
  await expect(page.getByLabel('负责人 task-41', { exact: true })).toHaveValue('Z')
  await page.keyboard.press('Tab')
  await expect.poll(async () => (await rows()).find((row) => row.record_id === 'task-41')?.values.owner).toBe('Z')
  // a row is deleted by ticking its head and deleting from the selection bar, asked first (UI 框架 PRD §7.3)
  const added = (await rows()).find((row) => row.values.title === '第一条新任务')?.record_id as string
  await all.getByTestId('aiws-table-menu-cell-all-tasks').click()
  await page.getByTestId('aiws-ctl-menu-table-select').click()
  await all.getByTestId(`aiws-row-check-${added}`).check()
  await all.getByTestId('aiws-table-selection-delete').click()
  await page.getByTestId('aiws-table-confirm-ok').click()
  await expect.poll(async () => (await rows()).length).toBe(6)
  await expectAllCommitted(page)
})
