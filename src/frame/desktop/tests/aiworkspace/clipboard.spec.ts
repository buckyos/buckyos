/* The canvas and the system clipboard (design/desktop/BuckyOS 剪贴板管理与拖拽支持规范.md §3, §7, §8): a Block copy
 * leaves readable text on the system clipboard and pastes back only through its handle; text copied elsewhere after it
 * is pasted as that text (a text Block), never as the earlier Block; Zone references pasted or dropped take the path of
 * a dropped file (a PDF asks "as a file / its pages"); a Zone address asks "file or text"; a file dropped on a
 * directory editor on the canvas becomes one directory item and nothing on the canvas; a spreadsheet's copy (a table
 * and a picture of its cells) is pasted as the table. Screenshots go to test-results/aiworkspace-clipboard/. */

import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import type { Page } from '@playwright/test'
import { expect, openCanvas, openWorkspacePage, test, type Api } from './fixtures'

const ALICE = 'tok-alice'
const SHOTS = 'test-results/aiworkspace-clipboard'
const CONTENT_REFS = 'application/vnd.buckyos.content-refs+json'
const PDF_PATH = 'cyfs:///home/Documents/Friend Contract Draft.pdf'
const PDF_NAME = 'Friend Contract Draft.pdf'
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII=', 'base64')
/** The shared table importer's clipboard samples. */
const fixture = (path: string) => readFileSync(resolve('../aiworkspace/fixtures/table', path), 'utf8')

// eslint-disable-next-line @typescript-eslint/no-explicit-any -- API results, read field by field
type Json = Record<string, any>

/** A free canvas "Free" with a shape "Quarterly goals" and, when asked, a directory Block. */
async function canvasWith(api: Api, title: string, directory = false) {
  const ws = await api.freeCanvas(ALICE, title)
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'goal', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 120, y: 120, w: 200, h: 110 },
      payload: { view: { type: 'shape' }, title: 'Quarterly goals', config: { shape: 'rect', fill: '#e8f0fe', stroke: '#4f8df7' } } },
    ...(directory ? [
      { op: 'entity.create', entity_id: 'box', type_id: 'buckyos.dir', parent_id: 'free-content', order_key: 'a', name: 'Box', payload: { members: {} } },
      { op: 'entity.create', entity_id: 'box-cell', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'b', placement: { x: 420, y: 120, w: 480, h: 320 }, payload: { view: { type: 'directory' }, source_ref: { entity_id: 'box' } } },
    ] : []),
  ]) as { status: string }
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return ws
}

const cellsOf = async (api: Api, workspaceId: string) => (await api.outline(ALICE, workspaceId)).filter((e: Json) => e.type_id === 'buckyos.cell' && e.parent_id === 'free' && !e.deleted)

/** A paste the canvas receives with these representations (a synthetic event: parsing and dispatch, §8). */
async function paste(page: Page, data: Record<string, string>) {
  await page.evaluate((reps) => {
    const transfer = new DataTransfer()
    for (const [format, value] of Object.entries(reps)) transfer.setData(format, value)
    document.body.dispatchEvent(new ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true }))
  }, data)
}

const zoneRefs = (path: string, name: string) => JSON.stringify({ v: 1, items: [{ origin: 'zone', kind: 'file', source: { kind: 'cyfs-path', path }, hints: { name, mime: 'application/pdf' } }] })

test('CB-01 a Block copy leaves readable text; text copied elsewhere afterwards is pasted as text, not as the Block', async ({ page, context, api }) => {
  const ws = await canvasWith(api, `cb-01 ${Date.now()}`)
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await openCanvas(page, ALICE, ws.workspace_id)
  await page.getByTestId('aiws-canvas-block-goal').click()
  await page.keyboard.press('Control+c')
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '已复制 1 个对象' })).toBeVisible()
  // the system clipboard: the Block's text for people, no marker, id or JSON
  const copied = await page.evaluate(async () => {
    const [item] = await navigator.clipboard.read()
    return { types: item.types, text: await (await item.getType('text/plain')).text(), html: item.types.includes('text/html') ? await (await item.getType('text/html')).text() : '' }
  })
  expect(copied.text).toBe('Quarterly goals')
  expect(copied.html).toContain('Quarterly goals')
  expect(copied.html).toContain('data-buckyos-transfer')
  // pasted back with its handle: a new Block
  await page.keyboard.press('Control+v')
  await expect.poll(async () => (await cellsOf(api, ws.workspace_id)).filter((e: Json) => e.title === 'Quarterly goals').length).toBe(2)
  // another App copies text: the next paste is that text, the Block does not come back (§3.5)
  await page.evaluate(() => navigator.clipboard.writeText('周五发版 https://example.com/release'))
  await page.getByTestId('aiws-canvas').click({ position: { x: 900, y: 700 } })
  await page.keyboard.press('Control+v')
  await expect.poll(async () => (await cellsOf(api, ws.workspace_id)).filter((e: Json) => e.view_type === 'richtext').length).toBe(1)
  expect((await cellsOf(api, ws.workspace_id)).filter((e: Json) => e.title === 'Quarterly goals')).toHaveLength(2)
  const text = (await cellsOf(api, ws.workspace_id)).find((e: Json) => e.view_type === 'richtext')!
  const doc = JSON.stringify((await api.read(ALICE, ws.workspace_id, text.source_id)).content)
  expect(doc).toContain('周五发版')
  expect(doc).toContain('"href":"https://example.com/release"')
  await page.screenshot({ path: `${SHOTS}/cb01-text-pasted.png` })
  // an outside paste of nothing the canvas takes says what it takes
  await paste(page, { 'text/plain': '   ' })
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '画布接受对象' })).toBeVisible()
})

test('CB-02 Zone references pasted and dropped take the drop path of a file: a PDF asks "as a file / its pages"', async ({ page, api }) => {
  const ws = await canvasWith(api, `cb-02 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const before = (await cellsOf(api, ws.workspace_id)).length
  await paste(page, { [CONTENT_REFS]: zoneRefs(PDF_PATH, PDF_NAME), 'text/plain': PDF_NAME })
  const ask = page.getByTestId('aiws-pdf-ask')
  await expect(ask).toBeVisible({ timeout: 20_000 })
  await page.screenshot({ path: `${SHOTS}/cb02-paste-ask.png` })
  await ask.getByTestId('aiws-pdf-ask-file').click()
  await expect.poll(async () => (await cellsOf(api, ws.workspace_id)).filter((e: Json) => e.view_type === 'asset').length, { timeout: 30_000 }).toBe(1)
  expect(JSON.stringify(await api.outline(ALICE, ws.workspace_id))).toContain(PDF_NAME)
  // dropped at a point: the same ask; cancelling leaves the canvas as it was
  const main = page.locator('.aiws-canvas-main')
  const dt = await page.evaluateHandle(([format, value]) => { const t = new DataTransfer(); t.setData(format, value); t.setData('text/plain', 'x'); return t }, [CONTENT_REFS, zoneRefs(PDF_PATH, PDF_NAME)])
  await main.dispatchEvent('dragover', { dataTransfer: dt, clientX: 700, clientY: 500 })
  await main.dispatchEvent('drop', { dataTransfer: dt, clientX: 700, clientY: 500 })
  await expect(ask).toBeVisible({ timeout: 20_000 })
  await ask.press('Escape')
  await expect(ask).toHaveCount(0)
  await page.waitForTimeout(400)
  expect((await cellsOf(api, ws.workspace_id)).length).toBe(before + 1)
  // references from a newer major version are not read: the text below them is pasted instead
  await paste(page, { [CONTENT_REFS]: JSON.stringify({ v: 2, items: [] }), 'text/plain': 'just words' })
  await expect.poll(async () => (await cellsOf(api, ws.workspace_id)).filter((e: Json) => e.view_type === 'richtext').length).toBe(1)
})

test('CB-03 a Zone address pasted on the canvas asks: the file it names, or the text', async ({ page, api }) => {
  const ws = await canvasWith(api, `cb-03 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await paste(page, { 'text/plain': PDF_PATH })
  const ask = page.getByTestId('aiws-paste-ask')
  await expect(ask).toBeVisible()
  await page.screenshot({ path: `${SHOTS}/cb03-address-ask.png` })
  // nothing is read before the choice
  await ask.getByTestId('aiws-paste-ask-text').click()
  await expect.poll(async () => (await cellsOf(api, ws.workspace_id)).filter((e: Json) => e.view_type === 'richtext').length).toBe(1)
  await paste(page, { 'text/plain': PDF_PATH })
  await ask.getByTestId('aiws-paste-ask-file').click()
  await expect(page.getByTestId('aiws-pdf-ask')).toBeVisible({ timeout: 20_000 })
  await page.getByTestId('aiws-pdf-ask').press('Escape')
  // cancelled: nothing at all
  await paste(page, { 'text/plain': PDF_PATH })
  await ask.getByTestId('aiws-paste-ask-cancel').click()
  await page.waitForTimeout(400)
  expect((await cellsOf(api, ws.workspace_id)).filter((e: Json) => e.view_type === 'richtext' || e.view_type === 'asset')).toHaveLength(1)
})

test('CB-04 a file dropped on a directory editor on the canvas adds one directory item and nothing on the canvas', async ({ page, api }) => {
  const ws = await canvasWith(api, `cb-04 ${Date.now()}`, true)
  await openCanvas(page, ALICE, ws.workspace_id)
  await page.getByTestId('aiws-canvas-block-box-cell').click({ position: { x: 20, y: 12 } })
  await page.keyboard.press('Enter')
  const editor = page.locator('[data-testid="aiws-directory"][data-variant="edit"]')
  await expect(editor).toBeVisible()
  const before = (await cellsOf(api, ws.workspace_id)).length
  const dt = await page.evaluateHandle(() => { const t = new DataTransfer(); t.items.add(new File(['dropped bytes'], 'dropped.txt', { type: 'text/plain' })); return t })
  await editor.dispatchEvent('dragover', { dataTransfer: dt })
  await editor.dispatchEvent('drop', { dataTransfer: dt })
  await expect.poll(async () => Object.keys((await api.read(ALICE, ws.workspace_id, 'box')).content.payload.members ?? {}), { timeout: 20_000 }).toEqual(['dropped.txt'])
  await page.waitForTimeout(600)
  expect((await cellsOf(api, ws.workspace_id)).length).toBe(before)
})

test('CB-05 a resource Block copied also offers its file: its name as text, an obj:// link and the Zone reference list', async ({ page, context, api }) => {
  const ws = await api.freeCanvas(ALICE, `cb-05 ${Date.now()}`)
  const note = await api.uploadAsset(ALICE, ws.workspace_id, Buffer.from('meeting notes'))
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'doc', type_id: 'buckyos.asset-ref', parent_id: 'free-content', order_key: 'a', name: 'notes.txt', payload: { object_id: note.object_id, file_name: 'notes.txt' } },
    { op: 'entity.create', entity_id: 'doc-cell', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 120, y: 120, w: 240, h: 160 }, payload: { view: { type: 'asset' }, source_ref: { entity_id: 'doc' } } },
  ]) as { status: string }
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await openCanvas(page, ALICE, ws.workspace_id)
  await page.getByTestId('aiws-canvas-block-doc-cell').click()
  // the file's facts are read once it is selected (a copy event cannot wait for them)
  await page.waitForTimeout(800)
  // the copy event itself: every format it puts on the clipboard (recorded as they are written)
  await page.evaluate(() => {
    const written: Record<string, string> = {}
    const setData = DataTransfer.prototype.setData
    DataTransfer.prototype.setData = function (format: string, value: string) { written[format.toLowerCase()] = value; return setData.call(this, format, value) }
    ;(window as { __copied?: Record<string, string> }).__copied = written
  })
  await page.keyboard.press('Control+c')
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '已复制 1 个对象' })).toBeVisible()
  const data = await page.evaluate(() => (window as { __copied?: Record<string, string> }).__copied ?? {})
  expect(data['text/plain']).toBe('notes.txt')
  expect(data['text/uri-list']).toBe(`obj://${note.object_id}`)
  const refs = JSON.parse(data['application/vnd.buckyos.content-refs+json'])
  expect(refs).toMatchObject({ v: 1, items: [{ origin: 'zone', kind: 'file', source: { kind: 'object-id', objectId: note.object_id }, hints: { name: 'notes.txt' } }] })
  expect(JSON.parse(data['application/vnd.buckyos.transfer+json'])).toMatchObject({ v: 1 })
  expect(data['text/html']).toContain(`href="obj://${note.object_id}"`)
  expect(Object.values(data).join('\n')).not.toContain('aiws-clipboard')
})

/** A paste carrying text formats and a picture, as the browser hands what an Office App or a web page copied. */
async function pasteWithPicture(page: Page, data: Record<string, string>) {
  await page.evaluate(([reps, b64]) => {
    const transfer = new DataTransfer()
    for (const [format, value] of Object.entries(reps)) transfer.setData(format, value)
    transfer.items.add(new File([Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))], 'image.png', { type: 'image/png' }))
    document.body.dispatchEvent(new ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true }))
  }, [data, PNG.toString('base64')] as const)
}

test('CB-06 a spreadsheet copy carries a picture of its cells: the table is pasted, a picture from a page stays a picture', async ({ page, api }) => {
  const ws = await canvasWith(api, `cb-06 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const before = (await cellsOf(api, ws.workspace_id)).length
  // Excel: HTML table, TSV and a bitmap of the selection
  await pasteWithPicture(page, { 'text/html': fixture('clipboard/excel.html'), 'text/plain': fixture('clipboard/excel.txt') })
  const dialog = page.getByTestId('aiws-table-dialog')
  await expect(dialog).toBeVisible()
  await expect(dialog.getByTestId('aiws-table-size')).toContainText('3 行 × 4 列')
  await page.screenshot({ path: `${SHOTS}/cb06-excel-table.png` })
  await dialog.press('Escape')
  await expect(dialog).toHaveCount(0)
  await page.waitForTimeout(400)
  expect((await cellsOf(api, ws.workspace_id)).length).toBe(before)
  // a picture copied from a web page (its HTML is the <img>): the picture
  await pasteWithPicture(page, { 'text/html': '<meta charset="utf-8"><img src="https://example.com/chart.png">' })
  await expect.poll(async () => (await cellsOf(api, ws.workspace_id)).filter((e: Json) => e.view_type === 'asset').length, { timeout: 30_000 }).toBe(1)
  await expect(dialog).toHaveCount(0)
})

test('CB-07 a paste shortcut pastes once, whether its event comes at once, late (macOS: through the app menu) or never', async ({ page, context, api }) => {
  const ws = await canvasWith(api, `cb-07 ${Date.now()}`)
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await openCanvas(page, ALICE, ws.workspace_id)
  const texts = async () => {
    const cells = (await cellsOf(api, ws.workspace_id)).filter((e: Json) => e.view_type === 'richtext')
    return Promise.all(cells.map(async (e: Json) => JSON.stringify((await api.read(ALICE, ws.workspace_id, e.source_id)).content)))
  }
  const count = (all: string[], text: string) => all.filter((doc) => doc.includes(text)).length
  /** ⌘V with `clipboard` on the system clipboard and its paste event (carrying `carried`) `after` ms after the keydown,
   * or none. A synthetic keydown: the browser does nothing for it itself. */
  const shortcutPaste = (clipboard: string, carried: string, after: number | null) => page.evaluate(async ({ clipboard, carried, after }) => {
    await navigator.clipboard.writeText(clipboard)
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'v', code: 'KeyV', metaKey: true, bubbles: true, cancelable: true }))
    if (after === null) return
    await new Promise((resolve) => setTimeout(resolve, after))
    const transfer = new DataTransfer()
    transfer.setData('text/plain', carried)
    document.body.dispatchEvent(new ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true }))
  }, { clipboard, carried, after })
  const settle = async () => { await page.keyboard.press('Escape'); await page.keyboard.press('Escape') }

  // the event right after the keydown (Windows, Linux): it is the paste, the async clipboard is not read
  await shortcutPaste('alpha from the clipboard', 'alpha from the event', 10)
  await expect.poll(async () => (await texts()).length).toBe(1)
  expect(count(await texts(), 'alpha from the event')).toBe(1)
  await settle()
  // the same clipboard's event long after (it went through the app menu): the fallback pasted it, once
  await shortcutPaste('beta', 'beta', 600)
  await expect.poll(async () => (await texts()).length).toBe(2)
  await page.waitForTimeout(1200)
  expect(count(await texts(), 'beta')).toBe(1)
  await settle()
  // no event at all (Safari with nothing selected): the async clipboard
  await shortcutPaste('gamma', '', null)
  await expect.poll(async () => (await texts()).length).toBe(3)
  await page.waitForTimeout(1200)
  expect(count(await texts(), 'gamma')).toBe(1)
  await settle()
  // a late paste of something else is a paste of its own
  await shortcutPaste('delta', 'epsilon', 600)
  await expect.poll(async () => (await texts()).length).toBe(5)
  const all = await texts()
  expect([count(all, 'delta'), count(all, 'epsilon')]).toEqual([1, 1])
})

async function largeTable(page: Page, api: Api) {
  const ws = await api.freeCanvas(ALICE, `cb-08 source ${Date.now()}`)
  const records = Array.from({ length: 1001 }, (_, i) => ({ record_id: `r${String(i).padStart(4, '0')}`, values: { model: `模型 ${i}`, code: String(i).padStart(6, '0') } }))
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'models', type_id: 'buckyos.table-source', parent_id: 'free-content', order_key: 'a', name: '必备模型',
      payload: { fields: [{ field_id: 'model', name: '模型', type: 'text' }, { field_id: 'code', name: '编号', type: 'text' }] } },
    { op: 'table.insert_records', source_id: 'models', records },
    { op: 'entity.create', entity_id: 'grid', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 120, y: 120, w: 800, h: 340 },
      payload: { view: { type: 'table' }, title: '必备模型', source_ref: { entity_id: 'models' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'free')
  await expect(page.getByTestId('aiws-cell-r0000-model')).toContainText('模型 0')
  await page.getByTestId('aiws-canvas-block-grid').click({ position: { x: 20, y: 12 } })
  return { ws, records }
}

test('CB-08 a whole table Block duplicates locally and pastes with all its rows in another workspace', async ({ page, context, api }) => {
  const target = await api.freeCanvas(ALICE, `cb-08 target ${Date.now()}`)
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  const { ws, records } = await largeTable(page, api)
  await page.keyboard.press('Control+c')
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '已复制 1001 行为表格' })).toBeVisible()
  await page.keyboard.press('Control+v')
  await expect.poll(async () => (await cellsOf(api, ws.workspace_id)).map((cell) => cell.view_type)).toEqual(['table', 'table'])
  const duplicate = (await cellsOf(api, ws.workspace_id)).find((cell) => cell.entity_id !== 'grid')!
  expect(duplicate.source_id).not.toBe('models')
  expect((await api.table(ALICE, ws.workspace_id, { source_id: duplicate.source_id, limit: 1 })).total).toBe(records.length)

  await openWorkspacePage(page, ALICE, target.workspace_id, 'free')
  await page.getByTestId('aiws-canvas').click({ position: { x: 500, y: 300 } })
  await page.keyboard.press('Control+v')
  const dialog = page.getByTestId('aiws-table-dialog')
  await expect(dialog.getByTestId('aiws-table-title')).toHaveValue('必备模型')
  await expect(dialog.getByTestId('aiws-table-name-1')).toHaveValue('编号')
  await expect(dialog.getByTestId('aiws-table-type-1')).toHaveValue('text')
  await dialog.getByTestId('aiws-table-start').click()
  await expect.poll(async () => (await cellsOf(api, target.workspace_id)).map((cell) => cell.view_type)).toEqual(['table'])
  const [copy] = await cellsOf(api, target.workspace_id)
  const first = await api.table(ALICE, target.workspace_id, { source_id: copy.source_id, limit: 1000 })
  expect(first.total).toBe(records.length)
  const last = await api.table(ALICE, target.workspace_id, { source_id: copy.source_id, cursor: first.next_cursor! })
  expect([...first.rows, ...last.rows].map((row) => row.values)).toEqual(records.map(({ values }) => ({ c1: values.model, c2: values.code })))
})

test('CB-09 a table Block offers the filtered view in column order through both the shortcut and the menu', async ({ page, context, api }) => {
  const ws = await api.freeCanvas(ALICE, `cb-09 ${Date.now()}`)
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'models', type_id: 'buckyos.table-source', parent_id: 'free-content', order_key: 'a', name: 'Models',
      payload: { fields: [{ field_id: 'name', name: '名称', type: 'text' }, { field_id: 'cost', name: '费用', type: 'number' }, { field_id: 'team', name: '部门', type: 'text' }] } },
    { op: 'table.insert_records', source_id: 'models', records: [
      { record_id: 'r1', values: { name: 'Alpha', cost: 12, team: 'A' } },
      { record_id: 'r2', values: { name: 'Beta', cost: 34, team: 'B' } },
    ] },
    { op: 'entity.create', entity_id: 'grid', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 120, y: 120, w: 800, h: 340 },
      payload: { view: { type: 'table' }, title: '模型 & "预算"', source_ref: { entity_id: 'models' },
        fields: [{ field_id: 'cost' }, { field_id: 'name' }], filter: { op: 'cmp', field_id: 'team', operator: 'eq', value: 'A' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'free')
  await expect(page.getByTestId('aiws-cell-r1-name')).toContainText('Alpha')
  const block = page.getByTestId('aiws-canvas-block-grid')
  await block.click({ position: { x: 20, y: 12 } })
  for (const via of ['shortcut', 'menu']) {
    await page.evaluate(() => navigator.clipboard.writeText(''))
    if (via === 'shortcut') await page.keyboard.press('Control+c')
    else {
      await block.click({ position: { x: 20, y: 12 }, button: 'right' })
      await page.getByTestId('aiws-context-menu').getByTestId('aiws-menu-copy').click()
    }
    await expect.poll(() => page.evaluate(async () => (await navigator.clipboard.readText()).replace(/\r\n/g, '\n'))).toBe('费用\t名称\n12\tAlpha\n')
    const html = await page.evaluate(async () => (await (await navigator.clipboard.read())[0].getType('text/html')).text())
    expect(html).toContain('data-buckyos-transfer')
    expect(html).toContain('data-buckyos-table')
    expect(html).not.toMatch(/部门|Beta/)
    await paste(page, { 'text/html': html.replace('data-buckyos-transfer', 'data-removed') })
    const dialog = page.getByTestId('aiws-table-dialog')
    await expect(dialog.getByTestId('aiws-table-title')).toHaveValue('模型 & "预算"')
    await expect(dialog.getByTestId('aiws-table-type-0')).toHaveValue('number')
    await dialog.press('Escape')
  }
})

test('CB-10 a large table still pastes locally when only the native copy event is available', async ({ page, api }) => {
  await page.addInitScript(() => Object.defineProperty(navigator, 'clipboard', { value: undefined }))
  const { ws, records } = await largeTable(page, api)
  await page.keyboard.press('Control+c')
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '这张表只能粘贴到当前窗口的同一工作区' })).toBeVisible()
  await page.keyboard.press('Control+v')
  await expect.poll(async () => (await cellsOf(api, ws.workspace_id)).map((cell) => cell.view_type)).toEqual(['table', 'table'])
  const duplicate = (await cellsOf(api, ws.workspace_id)).find((cell) => cell.entity_id !== 'grid')!
  expect((await api.table(ALICE, ws.workspace_id, { source_id: duplicate.source_id, limit: 1 })).total).toBe(records.length)
})
