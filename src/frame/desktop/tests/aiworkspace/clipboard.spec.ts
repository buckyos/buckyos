/* The canvas and the system clipboard (design/desktop/BuckyOS 剪贴板管理与拖拽支持规范.md §3, §7, §8): a Block copy
 * leaves readable text on the system clipboard and pastes back only through its handle; text copied elsewhere after it
 * is pasted as that text (a text Block), never as the earlier Block; Zone references pasted or dropped take the path of
 * a dropped file (a PDF asks "as a file / its pages"); a Zone address asks "file or text"; a file dropped on a
 * directory editor on the canvas becomes one directory item and nothing on the canvas; a spreadsheet's copy (a table
 * and a picture of its cells) is pasted as the table. Screenshots go to test-results/aiworkspace-clipboard/. */

import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import type { Page } from '@playwright/test'
import { expect, inFront, openBeside, openCanvas, openWorkspacePage, test, workspaceWindow, type Api } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'
const SHOTS = 'test-results/aiworkspace-clipboard'
const CONTENT_REFS = 'application/vnd.buckyos.content-refs+json'
const PDF_PATH = 'cyfs:///home/Documents/Friend Contract Draft.pdf'
const PDF_NAME = 'Friend Contract Draft.pdf'
/** A picture of the mock Zone. */
const PICTURE_PATH = 'cyfs:///home/Pictures/sketches/design-sketch.png'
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
async function paste(page: Page, data: Record<string, string>, selector = 'body') {
  await page.locator(selector).first().evaluate((target, reps) => {
    const transfer = new DataTransfer()
    for (const [format, value] of Object.entries(reps)) transfer.setData(format, value)
    target.dispatchEvent(new ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true }))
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
  await page.addInitScript(() => {
    const write = navigator.clipboard.write.bind(navigator.clipboard)
    navigator.clipboard.write = (items) => { (window as { __writtenIn?: string }).__writtenIn = window.event?.type ?? 'nothing'; return write(items) }
  })
  await openCanvas(page, ALICE, ws.workspace_id)
  await page.evaluate(() => navigator.clipboard.writeText('OLD'))
  // copied right after it is selected: what is not read yet is written when it arrived
  await page.getByTestId('aiws-canvas-block-doc-cell').click()
  await page.keyboard.press('Control+c')
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '已复制 1 个对象' })).toBeVisible()
  await expect.poll(() => systemText(page)).toBe('notes.txt')
  // begun once the copy event is over: Firefox and Safari refuse a write that the event's own overtakes
  expect(await page.evaluate(() => (window as { __writtenIn?: string }).__writtenIn)).toBe('nothing')
  const html = await systemHtml(page)
  expect(html).toContain(`href="obj://${note.object_id}"`)
  expect(html).toContain('data-buckyos-transfer')
  expect(html).not.toContain('aiws-clipboard')
  // the copy event itself, the file's facts known now: every format it puts on the clipboard (recorded as they are written)
  await page.evaluate(() => {
    const written: Record<string, string> = {}
    const setData = DataTransfer.prototype.setData
    DataTransfer.prototype.setData = function (format: string, value: string) { written[format.toLowerCase()] = value; return setData.call(this, format, value) }
    ;(window as { __copied?: Record<string, string> }).__copied = written
  })
  await page.keyboard.press('Control+c')
  await expect.poll(() => page.evaluate(() => Object.keys((window as { __copied?: Record<string, string> }).__copied ?? {}).length)).toBeGreaterThan(3)
  const written = await page.evaluate(() => (window as { __copied?: Record<string, string> }).__copied ?? {})
  expect(written['text/plain']).toBe('notes.txt')
  expect(written['text/uri-list']).toBe(`obj://${note.object_id}`)
  expect(JSON.parse(written[CONTENT_REFS])).toMatchObject({ v: 1, items: [{ origin: 'zone', kind: 'file', source: { kind: 'object-id', objectId: note.object_id }, hints: { name: 'notes.txt' } }] })
  expect(JSON.parse(written['application/vnd.buckyos.transfer+json'])).toMatchObject({ v: 1 })
  expect(Object.values(written).join('\n')).not.toContain('aiws-clipboard')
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

test('CB-08 a whole table Block duplicates locally; pasted in another workspace after a reload it asks as an import and has all its rows', async ({ page, context, api }) => {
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

// ---- copies between workspaces and after the original is gone (§2.1): the data comes along

const para = (id: string, ...content: Json[]): Json => ({ type: 'paragraph', attrs: { block_id: id }, content })
const words = (text: string, ...marks: Json[]): Json => ({ type: 'text', text, ...(marks.length ? { marks } : {}) })
const PLAIN = (...texts: string[]): Json => ({ type: 'doc', content: texts.map((text, i) => para(`p${i}`, words(text))) })
const RICH: Json = { type: 'doc', content: [
  { type: 'heading', attrs: { level: 2, block_id: 'h' }, content: [words('发版说明')] },
  para('p', words('本周 '), words('必须', { type: 'strong' }), words(' 完成，见 '), words('清单', { type: 'link', attrs: { href: 'https://example.com/list' } })),
  { type: 'bullet_list', attrs: { block_id: 'l' }, content: ['测试', '发布'].map((text, i) => ({ type: 'list_item', attrs: { block_id: `i${i}` }, content: [para(`ip${i}`, words(text))] })) },
] }
const TODO_FIELDS = [
  { field_id: 'title', name: 'Title', type: 'text', required: true },
  { field_id: 'status', name: 'Status', type: 'select', required: true, options: [{ option_id: 'todo', label: 'To do' }, { option_id: 'done', label: 'Done' }] },
  { field_id: 'due', name: 'Due', type: 'date', nullable: true },
  { field_id: 'order', name: 'Order', type: 'text', nullable: true },
  { field_id: 'done_at', name: 'Completed', type: 'datetime', nullable: true },
  { field_id: 'ext', name: 'Extension', type: 'json', nullable: true },
]
const EVENT_FIELDS = [
  { field_id: 'title', name: 'Title', type: 'text', required: true },
  { field_id: 'all_day', name: 'All day', type: 'boolean', nullable: true },
  ...['start', 'end'].map((id) => ({ field_id: id, name: id, type: 'datetime', nullable: true })),
  ...['start_date', 'end_date'].map((id) => ({ field_id: id, name: id, type: 'date', nullable: true })),
  { field_id: 'status', name: 'Status', type: 'select', nullable: true, options: ['confirmed', 'tentative', 'cancelled'].map((id) => ({ option_id: id, label: id })) },
  { field_id: 'ext', name: 'Extension', type: 'json', nullable: true },
]
const block = (id: string, order: string, at: [number, number, number, number], view: string, source: string | null, more: Json = {}): Json => ({
  op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: 'free', order_key: order, placement: { x: at[0], y: at[1], w: at[2], h: at[3] },
  payload: { view: { type: view }, ...(source ? { source_ref: { entity_id: source } } : {}), ...more } })
const data = (id: string, type: string, order: string, name: string | null, payload: Json, more: Json = {}): Json => ({ op: 'entity.create', entity_id: id, type_id: type, parent_id: 'free-content', order_key: order, ...(name ? { name } : {}), payload, ...more })
const control = (id: string, order: string, at: [number, number, number, number], kind: string, payload: Json): Json => ({
  op: 'entity.create', entity_id: id, type_id: 'buckyos.container', parent_id: 'free', order_key: order, placement: { x: at[0], y: at[1], w: at[2], h: at[3] }, payload: { kind, ...payload } })

const SALES = [{ field_id: 'item', name: '品类', type: 'text' }, { field_id: 'amount', name: '金额', type: 'number' }, { field_id: 'memo', name: '备注', type: 'text' }]
const SALE_ROWS = [['苹果', 12, 'a'], ['香蕉', 30, 'b'], ['樱桃', 7, 'c']].map(([item, amount, memo], i) => ({ record_id: `s${i}`, values: { item, amount, memo } }))
const salesTable = (): Json[] => [
  data('sales', 'buckyos.table-source', 'd', '销售', { title_field_id: 'item', fields: SALES }),
  { op: 'table.insert_records', source_id: 'sales', records: SALE_ROWS },
]

/** A free canvas "Free" with these on it. */
async function canvasOf(api: Api, title: string, operations: Json[]) {
  const ws = await api.freeCanvas(ALICE, `${title} ${Date.now()}`)
  const made = await api.commit(ALICE, ws, operations) as { status: string }
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return ws
}
const live = async (api: Api, id: string, where: (e: Json) => boolean) => (await api.outline(ALICE, id)).filter((e: Json) => !e.deleted && where(e)) as Json[]
const onFree = (api: Api, id: string) => live(api, id, (e) => e.parent_id === 'free' && (e.type_id === 'buckyos.cell' || e.type_id === 'buckyos.container'))
const contentOf = async (api: Api, id: string, entity: string) => (await api.read(ALICE, id, entity)).content
const rowsOf = async (api: Api, id: string, source: string) => (await api.table(ALICE, id, { source_id: source, limit: 1000 })).rows.map((row) => row.values as Json)
const systemText = (page: Page) => page.evaluate(async () => (await navigator.clipboard.readText()).replace(/\r\n/g, '\n'))
const systemHtml = (page: Page) => page.evaluate(async () => (await (await navigator.clipboard.read())[0].getType('text/html')).text())
const resetClipboard = (page: Page) => page.evaluate(() => navigator.clipboard.writeText('OLD'))
const notice = (page: Page, text: string | RegExp) => page.getByTestId('aiws-notice').filter({ hasText: text, visible: true })

/** Paste on an empty spot, nothing selected. */
async function pasteIn(page: Page, workspaceId: string) {
  await workspaceWindow(page, workspaceId).getByTestId('aiws-canvas').click({ position: { x: 1250, y: 830 } })
  await page.keyboard.press('Control+v')
}
/** Selects a Block or a control by a press on its top left corner, nothing else selected. */
async function pick(page: Page, workspaceId: string, id: string) {
  const win = workspaceWindow(page, workspaceId)
  await win.getByTestId('aiws-canvas').click({ position: { x: 1250, y: 830 } })
  const box = await win.getByTestId(`aiws-canvas-block-${id}`).boundingBox()
  if (!box) throw new Error(`${id} is not on screen`)
  await page.mouse.click(box.x + 14, box.y + 8)
}
/** Selects everything a box touches (window coordinates of the canvas). */
async function sweep(page: Page, workspaceId: string, from: [number, number], to: [number, number]) {
  const canvas = (await workspaceWindow(page, workspaceId).getByTestId('aiws-canvas').boundingBox())!
  await page.mouse.move(canvas.x + from[0], canvas.y + from[1])
  await page.mouse.down()
  await page.mouse.move(canvas.x + (from[0] + to[0]) / 2, canvas.y + (from[1] + to[1]) / 2)
  await page.mouse.move(canvas.x + to[0], canvas.y + to[1])
  await page.mouse.up()
}
/** Selects everything on the part of the canvas in view. */
const sweepAll = (page: Page, workspaceId: string) => sweep(page, workspaceId, [1300, 850], [62, 62])
async function copySelected(page: Page, workspaceId: string, count = 1) {
  await page.keyboard.press('Control+c')
  await expect(workspaceWindow(page, workspaceId).getByTestId('aiws-notice').filter({ hasText: count === 1 ? /已复制 (1 个对象|\d+ 行为表格)/ : `已复制 ${count} 个对象` }).first()).toBeVisible()
}

test('CB-11 each kind of Block copied into another workspace on the same desktop is that Block, with its data', async ({ page, context, api }) => {
  test.setTimeout(240_000)
  const from = await api.freeCanvas(ALICE, `cb-11 from ${Date.now()}`)
  const picture = await api.uploadAsset(ALICE, from.workspace_id, PNG)
  const made = await api.commit(ALICE, from, [
    data('text', 'buckyos.richtext', 'a', '说明', { content: RICH }),
    block('b-text', 'a', [0, 0, 300, 200], 'richtext', 'text'),
    data('memo', 'buckyos.annotation', 'b', null, { kind: 'note', body: '周五发版', style: { color: '#ffd6a5' } }),
    block('b-note', 'b', [340, 0, 220, 200], 'note', 'memo'),
    ...salesTable(),
    block('b-table', 'c', [600, 0, 500, 200], 'table', 'sales', { sorts: [{ field_id: 'amount', direction: 'desc' }] }),
    block('b-chart', 'd', [1140, 0, 300, 200], 'sample.bar-chart', 'sales', { config: { value: 'amount', by: 'item' } }),
    data('tasks', 'buckyos.table-source', 'e', 'Tasks', { title_field_id: 'title', fields: TODO_FIELDS }, { schema_id: 'buckyos.todo@1' }),
    { op: 'table.insert_records', source_id: 'tasks', records: [{ record_id: 'a', values: { title: '写报告', status: 'todo', order: 'b', due: '2026-01-02' } }, { record_id: 'b', values: { title: '交房租', status: 'done', order: 'd' } }] },
    control('b-todo', 'e', [0, 240, 300, 300], 'todo', { layout: { mode: 'data' }, title: '本周', bindings: { items: { entity_id: 'tasks' } } }),
    data('events', 'buckyos.table-source', 'f', 'Events', { title_field_id: 'title', fields: EVENT_FIELDS }, { schema_id: 'buckyos.calendar@1' }),
    { op: 'table.insert_records', source_id: 'events', records: [{ record_id: 'e', values: { title: '评审会', start: '2026-03-02T09:00:00Z', end: '2026-03-02T10:00:00Z' } }] },
    control('b-cal', 'f', [340, 240, 500, 300], 'calendar', { layout: { mode: 'data' }, title: '日程', bindings: { events: { entity_id: 'events' } } }),
    control('b-map', 'g', [880, 240, 300, 200], 'mindmap', { title: '计划' }),
    { op: 'entity.create', entity_id: 'centre', type_id: 'buckyos.cell', parent_id: 'b-map', order_key: 'a', payload: { view: { type: 'mindnode' }, title: '中心' } },
    { op: 'entity.create', entity_id: 'leaf', type_id: 'buckyos.cell', parent_id: 'centre', order_key: 'a', payload: { view: { type: 'mindnode' }, title: '分支' } },
    data('pic', 'buckyos.asset-ref', 'g', 'chart.png', { object_id: picture.object_id, file_name: 'chart.png' }),
    block('b-pic', 'h', [1220, 240, 200, 200], 'asset', 'pic'),
    data('box', 'buckyos.dir', 'h', '资料', { members: { 'chart.png': { kind: 'file', object_id: picture.object_id }, 子目录: { kind: 'folder' } } }),
    block('b-dir', 'i', [1220, 480, 300, 200], 'directory', 'box'),
  ]) as { status: string }
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const to = await api.freeCanvas(ALICE, `cb-11 to ${Date.now()}`)
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await openCanvas(page, ALICE, from.workspace_id)
  await openBeside(page, to.workspace_id)
  const head = await api.headSeq(ALICE, from.workspace_id)
  const seen = new Set<string>()
  /** Copies one Block over; what stands in the other workspace for it. */
  const bring = async (id: string): Promise<Json> => {
    await inFront(page, from.workspace_id)
    await resetClipboard(page)
    if (id === 'b-map') await sweep(page, from.workspace_id, [925, 285], [1150, 375])
    else await pick(page, from.workspace_id, id)
    await copySelected(page, from.workspace_id)
    await expect.poll(() => systemText(page)).not.toBe('OLD')
    await inFront(page, to.workspace_id)
    await pasteIn(page, to.workspace_id)
    let added: Json[] = []
    await expect.poll(async () => { added = (await onFree(api, to.workspace_id)).filter((e) => !seen.has(e.entity_id)); return added.length }, { message: id }).toBe(1)
    await expect(page.getByTestId('aiws-table-dialog')).toHaveCount(0)
    seen.add(added[0].entity_id)
    return added[0]
  }
  const text = await bring('b-text')
  expect(text.view_type).toBe('richtext')
  expect((await contentOf(api, to.workspace_id, text.source_id)).payload?.content ?? (await contentOf(api, to.workspace_id, text.source_id)).content).toEqual((await contentOf(api, from.workspace_id, 'text')).payload?.content ?? (await contentOf(api, from.workspace_id, 'text')).content)
  const note = await bring('b-note')
  expect(note.view_type).toBe('note')
  expect((await contentOf(api, to.workspace_id, note.source_id)).payload).toMatchObject({ kind: 'note', body: '周五发版', style: { color: '#ffd6a5' } })
  const table = await bring('b-table')
  expect(table.view_type).toBe('table')
  expect((await contentOf(api, to.workspace_id, table.entity_id)).payload.sorts).toEqual([{ field_id: 'amount', direction: 'desc' }])
  expect(await rowsOf(api, to.workspace_id, table.source_id)).toEqual(expect.arrayContaining(SALE_ROWS.map((row) => row.values)))
  const chart = await bring('b-chart')
  expect(chart.view_type).toBe('sample.bar-chart')
  expect(await rowsOf(api, to.workspace_id, chart.source_id)).toEqual(SALE_ROWS.map(({ values: { item, amount } }) => ({ item, amount })))
  const todo = await bring('b-todo')
  expect(todo.kind).toBe('todo')
  expect((await rowsOf(api, to.workspace_id, todo.bindings.items)).map((row) => [row.title, row.status, row.due])).toEqual([['写报告', 'todo', '2026-01-02'], ['交房租', 'done', undefined]])
  const calendar = await bring('b-cal')
  expect(calendar.kind).toBe('calendar')
  expect((await rowsOf(api, to.workspace_id, calendar.bindings.events)).map((row) => row.title)).toEqual(['评审会'])
  const map = await bring('b-map')
  expect(map.kind).toBe('mindmap')
  const nodes = await live(api, to.workspace_id, (e) => e.view_type === 'mindnode')
  expect(nodes.map((e) => [e.title, e.parent_id === map.entity_id]).sort()).toEqual([['中心', true], ['分支', false]].sort())
  const pic = await bring('b-pic')
  expect(pic.view_type).toBe('asset')
  expect((await contentOf(api, to.workspace_id, pic.source_id)).payload).toMatchObject({ object_id: picture.object_id, file_name: 'chart.png' })
  const dir = await bring('b-dir')
  expect(dir.view_type).toBe('directory')
  expect((await contentOf(api, to.workspace_id, dir.source_id)).payload.members).toMatchObject({ 'chart.png': { kind: 'file', object_id: picture.object_id }, 子目录: { kind: 'folder' } })
  await expect(workspaceWindow(page, to.workspace_id).getByText('写报告').first()).toBeVisible()
  await page.screenshot({ path: `${SHOTS}/cb11-target.png` })
  // copying writes nothing where it was copied from
  expect(await api.headSeq(ALICE, from.workspace_id)).toBe(head)
})

/** What a rich text Block says, line by line. */
const docOf = async (api: Api, id: string, source: string): Promise<Json> => { const content = await contentOf(api, id, source); return content.payload?.content ?? content.content }
const textOf = (node: Json): string => node.text ?? (node.content ?? []).map(textOf).join('')

/** Two tables, a chart of the first, and a group with a table, a rich text and a picture. */
async function mixedCanvas(api: Api, title: string) {
  const ws = await api.freeCanvas(ALICE, `${title} ${Date.now()}`)
  const picture = await api.uploadAsset(ALICE, ws.workspace_id, PNG)
  const made = await api.commit(ALICE, ws, [
    ...salesTable(),
    data('stock', 'buckyos.table-source', 'e', '库存', { title_field_id: 'item', fields: [{ field_id: 'item', name: '品类', type: 'text' }] }),
    { op: 'table.insert_records', source_id: 'stock', records: [{ record_id: 'k', values: { item: '梨' } }] },
    block('t1', 'a', [0, 0, 420, 200], 'table', 'sales'),
    block('ch', 'b', [440, 0, 260, 200], 'sample.bar-chart', 'sales', { config: { value: 'amount', by: 'item' } }),
    block('t2', 'c', [720, 0, 300, 200], 'table', 'stock'),
    control('grp', 'd', [0, 240, 700, 260], 'group', { layout: { mode: 'free' }, title: '一组' }),
    data('text', 'buckyos.richtext', 'f', '说明', { content: PLAIN('组里的话') }),
    data('pic', 'buckyos.asset-ref', 'g', 'chart.png', { object_id: picture.object_id, file_name: 'chart.png' }),
    { ...block('g-text', 'a', [10, 10, 200, 100], 'richtext', 'text'), parent_id: 'grp' },
    { ...block('g-pic', 'b', [230, 10, 160, 100], 'asset', 'pic'), parent_id: 'grp' },
    { ...block('g-table', 'c', [410, 10, 280, 220], 'table', 'stock'), parent_id: 'grp' },
  ]) as { status: string }
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return { ws, picture }
}

test('CB-12 tables, a chart of one of them and a group come over together, sharing what they shared; one undo takes them away', async ({ page, context, api }) => {
  test.setTimeout(180_000)
  const { ws: from, picture } = await mixedCanvas(api, 'cb-12 from')
  const to = await api.freeCanvas(ALICE, `cb-12 to ${Date.now()}`)
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await openCanvas(page, ALICE, from.workspace_id)
  await openBeside(page, to.workspace_id)
  await inFront(page, from.workspace_id)
  await sweepAll(page, from.workspace_id)
  await copySelected(page, from.workspace_id, 4)
  await inFront(page, to.workspace_id)
  const before = (await api.outline(ALICE, to.workspace_id)).filter((e: Json) => !e.deleted).map((e: Json) => e.entity_id).sort()
  const head = await api.headSeq(ALICE, to.workspace_id)
  await pasteIn(page, to.workspace_id)
  await expect.poll(async () => (await onFree(api, to.workspace_id)).length).toBe(4)
  await expect(page.getByTestId('aiws-table-dialog')).toHaveCount(0)
  // one paste is one commit
  expect(await api.headSeq(ALICE, to.workspace_id)).toBe(head + 1)
  const pasted = await onFree(api, to.workspace_id)
  const group = pasted.find((e) => e.kind === 'group')!
  const inside = await live(api, to.workspace_id, (e) => e.parent_id === group.entity_id)
  const chart = pasted.find((e) => e.view_type === 'sample.bar-chart')!
  const tables = pasted.filter((e) => e.view_type === 'table')
  expect(tables).toHaveLength(2)
  // the table and the chart of it are of one table, the other one is the group's too
  expect(tables.map((e) => e.source_id)).toContain(chart.source_id)
  const other = tables.find((e) => e.source_id !== chart.source_id)!
  expect(inside.map((e) => e.view_type).sort()).toEqual(['asset', 'richtext', 'table'])
  expect(inside.find((e) => e.view_type === 'table')!.source_id).toBe(other.source_id)
  expect((await rowsOf(api, to.workspace_id, chart.source_id)).map((row) => row.item)).toEqual(['苹果', '香蕉', '樱桃'])
  expect(await rowsOf(api, to.workspace_id, other.source_id)).toEqual([{ item: '梨' }])
  expect(textOf(await docOf(api, to.workspace_id, inside.find((e) => e.view_type === 'richtext')!.source_id))).toBe('组里的话')
  expect((await contentOf(api, to.workspace_id, inside.find((e) => e.view_type === 'asset')!.source_id)).payload.object_id).toBe(picture.object_id)
  await page.keyboard.press('Control+z')
  await expect.poll(async () => (await api.outline(ALICE, to.workspace_id)).filter((e: Json) => !e.deleted).map((e: Json) => e.entity_id).sort()).toEqual(before)
})

test('CB-13 copied and deleted at once: pasted on the same canvas, another canvas and another workspace with all its contents', async ({ page, context, api }) => {
  test.setTimeout(240_000)
  const from = await canvasOf(api, 'cb-13 from', [
    data('text', 'buckyos.richtext', 'a', '说明', { content: RICH }),
    ...salesTable(),
    block('b-text', 'a', [0, 0, 300, 200], 'richtext', 'text'),
    block('b-table', 'b', [340, 0, 500, 200], 'table', 'sales'),
    block('b-chart', 'c', [880, 0, 300, 200], 'sample.bar-chart', 'sales', { config: { value: 'amount', by: 'item' } }),
    { op: 'entity.create', entity_id: 'second-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'b', payload: { kind: 'folder', system: 'surface_content', surface_id: 'second', title: 'Second' } },
    { op: 'entity.create', entity_id: 'second', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'b', payload: { kind: 'surface', layout: { mode: 'free' }, title: 'Second', content_folder_id: 'second-content' } },
  ])
  const to = await api.freeCanvas(ALICE, `cb-13 to ${Date.now()}`)
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await openCanvas(page, ALICE, from.workspace_id)
  await openBeside(page, to.workspace_id)
  await inFront(page, from.workspace_id)
  const win = workspaceWindow(page, from.workspace_id)
  const complete = async (id: string, surface: string) => {
    let blocks: Json[] = []
    await expect.poll(async () => { blocks = await live(api, id, (e) => e.parent_id === surface && e.type_id === 'buckyos.cell'); return blocks.length }).toBe(3)
    const text = blocks.find((e) => e.view_type === 'richtext')!
    const table = blocks.find((e) => e.view_type === 'table')!
    expect(textOf(await docOf(api, id, text.source_id))).toBe('发版说明本周 必须 完成，见 清单测试发布')
    expect(await rowsOf(api, id, table.source_id)).toEqual(SALE_ROWS.map((row) => row.values))
    expect(blocks.find((e) => e.view_type === 'sample.bar-chart')!.source_id).toBe(table.source_id)
    await expect(page.locator('[data-testid="aiws-notice"][data-kind="error"]')).toHaveCount(0)
  }
  // copied and deleted without a pause: the deletion waits for what is being read
  await sweepAll(page, from.workspace_id)
  await page.keyboard.press('Control+c')
  await page.keyboard.press('Delete')
  await expect.poll(async () => (await onFree(api, from.workspace_id)).length).toBe(0)
  expect(await live(api, from.workspace_id, (e) => ['text', 'sales'].includes(e.entity_id))).toHaveLength(0)
  await pasteIn(page, from.workspace_id)
  await complete(from.workspace_id, 'free')
  await win.getByTestId('aiws-surface-switch').click()
  await page.getByTestId('aiws-surface-item-second').getByRole('menuitem').click()
  await expect(win.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'second')
  await pasteIn(page, from.workspace_id)
  await complete(from.workspace_id, 'second')
  await inFront(page, to.workspace_id)
  await pasteIn(page, to.workspace_id)
  await complete(to.workspace_id, 'free')
})

test('CB-14 a picture and a text copied together are both pasted once, without the file name as text', async ({ page, context, api }) => {
  const ws = await api.freeCanvas(ALICE, `cb-14 ${Date.now()}`)
  const picture = await api.uploadAsset(ALICE, ws.workspace_id, PNG)
  const made = await api.commit(ALICE, ws, [
    data('pic', 'buckyos.asset-ref', 'a', 'chart.png', { object_id: picture.object_id, file_name: 'chart.png' }),
    data('text', 'buckyos.richtext', 'b', '说明', { content: PLAIN('图里是三月的数据') }),
    block('b-pic', 'a', [0, 0, 200, 200], 'asset', 'pic'),
    block('b-text', 'b', [240, 0, 300, 200], 'richtext', 'text'),
  ]) as { status: string }
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await openCanvas(page, ALICE, ws.workspace_id)
  await resetClipboard(page)
  await sweepAll(page, ws.workspace_id)
  await copySelected(page, ws.workspace_id, 2)
  await expect.poll(() => systemText(page)).toBe('chart.png\n\n图里是三月的数据')
  const html = await systemHtml(page)
  const types = await page.evaluate(async () => (await navigator.clipboard.read())[0].types)
  expect(types.join()).not.toContain('content-refs')
  await pasteIn(page, ws.workspace_id)
  await expect.poll(async () => (await onFree(api, ws.workspace_id)).map((e) => e.view_type).sort()).toEqual(['asset', 'asset', 'richtext', 'richtext'])
  // without its handle (another tab): the file and the words beside it
  // (the mock Desktop knows no object of the backend: the link names one of its pictures)
  await paste(page, { 'text/html': html.replace('data-buckyos-transfer', 'data-removed').replace(`obj://${picture.object_id}`, PICTURE_PATH), 'text/plain': 'chart.png\n\n图里是三月的数据' })
  await expect.poll(async () => (await onFree(api, ws.workspace_id)).map((e) => e.view_type).sort(), { timeout: 30_000 }).toEqual(['asset', 'asset', 'asset', 'richtext', 'richtext', 'richtext'])
  for (const cell of (await onFree(api, ws.workspace_id)).filter((e) => e.view_type === 'richtext')) expect(textOf(await docOf(api, ws.workspace_id, cell.source_id))).toBe('图里是三月的数据')
})

test('CB-15 a PDF pasted with words: the choice cancelled leaves the canvas as it was', async ({ page, api }) => {
  const ws = await canvasWith(api, `cb-15 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const refs = JSON.parse(zoneRefs(PDF_PATH, PDF_NAME)).items[0]
  const html = await page.evaluate(async ([ref]) => {
    const { contentRefsHtml } = await import('/node_modules/buckyos/dist/transfer.mjs' as string) as { contentRefsHtml: (refs: unknown[]) => string }
    return `${contentRefsHtml([ref])}<p>请在周五前看完</p>`
  }, [refs])
  const head = await api.headSeq(ALICE, ws.workspace_id)
  const ask = page.getByTestId('aiws-pdf-ask')
  await paste(page, { 'text/html': html, 'text/plain': `${PDF_NAME}\n请在周五前看完` })
  await expect(ask).toBeVisible({ timeout: 20_000 })
  await ask.press('Escape')
  await expect(ask).toHaveCount(0)
  // what comes next is pasted, the cancelled words are not
  await paste(page, { 'text/plain': '之后的话' })
  await expect.poll(async () => (await cellsOf(api, ws.workspace_id)).length).toBe(2)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head + 1)
  // taken as a file: the words come too, once
  await paste(page, { 'text/html': html, 'text/plain': `${PDF_NAME}\n请在周五前看完` })
  await ask.getByTestId('aiws-pdf-ask-file').click()
  await expect.poll(async () => (await cellsOf(api, ws.workspace_id)).map((e: Json) => e.view_type).sort(), { timeout: 30_000 }).toEqual(['asset', 'richtext', 'richtext', 'shape'])
  const said = await Promise.all((await cellsOf(api, ws.workspace_id)).filter((e: Json) => e.view_type === 'richtext').map(async (e: Json) => textOf(await docOf(api, ws.workspace_id, e.source_id))))
  expect(said.sort()).toEqual(['之后的话', '请在周五前看完'].sort())
})

test('CB-16 what is off the screen or too small to read is copied with its words, never as a type name', async ({ page, context, api }) => {
  const ws = await canvasOf(api, 'cb-16', [
    data('near', 'buckyos.richtext', 'a', null, { content: PLAIN('近处的话') }),
    data('far', 'buckyos.richtext', 'b', null, { content: PLAIN('远处的话', '第二段') }),
    control('grp', 'a', [0, 0, 6000, 5000], 'group', { layout: { mode: 'free' } }),
    { ...block('b-near', 'a', [20, 20, 300, 200], 'richtext', 'near'), parent_id: 'grp' },
    { ...block('b-far', 'b', [5600, 4700, 300, 200], 'richtext', 'far'), parent_id: 'grp' },
  ])
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await openCanvas(page, ALICE, ws.workspace_id)
  const copyAll = async () => {
    await resetClipboard(page)
    await sweepAll(page, ws.workspace_id)
    await page.keyboard.press('Control+c')
    await expect.poll(() => systemText(page)).toBe('近处的话\n远处的话\n第二段')
    expect(await systemHtml(page)).not.toMatch(/richtext|富文本/)
  }
  await copyAll()
  const canvas = page.getByTestId('aiws-canvas')
  const box = (await canvas.boundingBox())!
  await page.mouse.move(box.x + 800, box.y + 500)
  await page.keyboard.down('Control')
  await expect(async () => {
    await page.mouse.wheel(0, 600)
    expect(Number(await canvas.getAttribute('data-zoom'))).toBeLessThanOrEqual(0.1)
  }).toPass({ timeout: 20_000 })
  await page.keyboard.up('Control')
  await copyAll()
})

test('CB-17 a formatted text pasted after a reload, and a piece of a web page, keep their format and nothing dangerous', async ({ page, context, api }) => {
  const ws = await canvasOf(api, 'cb-17', [
    data('text', 'buckyos.richtext', 'a', null, { content: RICH }),
    block('b-text', 'a', [0, 0, 300, 200], 'richtext', 'text'),
  ])
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'free')
  await resetClipboard(page)
  await page.getByTestId('aiws-canvas-block-b-text').click({ position: { x: 14, y: 8 } })
  await page.keyboard.press('Control+c')
  await expect.poll(() => systemText(page)).toContain('发版说明')
  await page.reload()
  await page.getByTestId('aiws-canvas').click({ position: { x: 1200, y: 800 } })
  await page.keyboard.press('Control+v')
  await expect.poll(async () => (await cellsOf(api, ws.workspace_id)).length).toBe(2)
  const made = (await cellsOf(api, ws.workspace_id)).find((e: Json) => e.entity_id !== 'b-text')!
  expect(made.source_id).not.toBe('text')
  const shape = (node: Json): Json => ({ type: node.type, ...(node.text ? { text: node.text } : {}), ...(node.attrs?.level ? { level: node.attrs.level } : {}), ...(node.marks ? { marks: node.marks.map((m: Json) => [m.type, m.attrs?.href].filter(Boolean)) } : {}), ...(node.content ? { content: node.content.map(shape) } : {}) })
  expect(shape(await docOf(api, ws.workspace_id, made.source_id))).toEqual(shape(RICH))

  await paste(page, { 'text/plain': '标题', 'text/html': `<html><head><style>p{color:red}</style></head><body><!--StartFragment--><h1>标题</h1>
    <p>一段 <b>粗</b> 和 <a href="https://example.com/a">链接</a><a href="javascript:alert(1)">坏链接</a><script>window.__pwned = 1</script></p>
    <ul><li>甲</li><li>乙</li></ul><!--EndFragment--></body></html>` })
  await expect.poll(async () => (await cellsOf(api, ws.workspace_id)).length).toBe(3)
  const web = (await cellsOf(api, ws.workspace_id)).find((e: Json) => !['b-text', made.entity_id].includes(e.entity_id))!
  const doc = await docOf(api, ws.workspace_id, web.source_id)
  expect(doc.content.map((node: Json) => node.type)).toEqual(['heading', 'paragraph', 'bullet_list'])
  const flat = JSON.stringify(doc)
  expect(flat).toContain('"href":"https://example.com/a"')
  expect(flat).toContain('坏链接')
  expect(flat).not.toMatch(/javascript:|__pwned|color:red/)
  expect(await page.evaluate(() => (window as { __pwned?: number }).__pwned)).toBeUndefined()
})

test('CB-18 what only works in its own workspace is named, everything else is pasted', async ({ page, context, api }) => {
  const from = await canvasOf(api, 'cb-18 from', [
    data('text', 'buckyos.richtext', 'a', '说明', { content: PLAIN('带得走的话') }),
    data('wish', 'buckyos.wish', 'b', '每周总结', { title: '每周总结', prompt: '写一份总结', executor: 'xllm', output_mode: 'overwrite', output: { container_id: 'free-content', surface_id: 'free', name: '结果' } }),
    block('b-text', 'a', [0, 0, 300, 200], 'richtext', 'text'),
    block('b-wish', 'b', [340, 0, 360, 220], 'wish', 'wish'),
  ])
  const to = await api.freeCanvas(ALICE, `cb-18 to ${Date.now()}`)
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await openCanvas(page, ALICE, from.workspace_id)
  await openBeside(page, to.workspace_id)
  await inFront(page, from.workspace_id)
  await sweepAll(page, from.workspace_id)
  await copySelected(page, from.workspace_id, 2)
  await inFront(page, to.workspace_id)
  await pasteIn(page, to.workspace_id)
  await expect(notice(page, '没有粘贴：每周总结')).toBeVisible()
  await expect.poll(async () => (await onFree(api, to.workspace_id)).map((e) => e.view_type)).toEqual(['richtext'])
  await page.screenshot({ path: `${SHOTS}/cb18-left-out.png` })
})

test('CB-19 without a clipboard that waits for its data the copy says what only pastes in this window; pasting there is complete', async ({ page, api }) => {
  await page.addInitScript(() => Object.defineProperty(navigator, 'clipboard', { value: undefined }))
  const { ws } = await mixedCanvas(api, 'cb-19')
  let hold: (() => void) | null = null
  const held = new Promise<void>((resolve) => { hold = resolve })
  let block = false
  await page.route('**/kapi/aiworkspace', async (route) => {
    const rpc = route.request().method() === 'POST' ? route.request().postDataJSON() : null
    if (block && rpc?.method === 'doc.read' && JSON.stringify(rpc.params).includes('"pic"')) await held
    await route.continue()
  })
  await openCanvas(page, ALICE, ws.workspace_id)
  await expect(page.getByTestId('aiws-canvas-block-g-pic')).toBeVisible()
  block = true
  await sweepAll(page, ws.workspace_id)
  await page.keyboard.press('Control+c')
  hold!()
  await expect(notice(page, '只能在当前窗口里粘贴')).toBeVisible()
  await pasteIn(page, ws.workspace_id)
  await expect.poll(async () => (await onFree(api, ws.workspace_id)).length).toBe(8)
  const groups = (await onFree(api, ws.workspace_id)).filter((e) => e.kind === 'group')
  for (const group of groups) expect((await live(api, ws.workspace_id, (e) => e.parent_id === group.entity_id)).map((e) => e.view_type).sort()).toEqual(['asset', 'richtext', 'table'])
})

test('CB-20 a file is not taken out of a workspace by someone who may not export it', async ({ page, context, api }) => {
  const from = await api.freeCanvas(ALICE, `cb-20 from ${Date.now()}`)
  const picture = await api.uploadAsset(ALICE, from.workspace_id, PNG)
  const made = await api.commit(ALICE, from, [
    data('pic', 'buckyos.asset-ref', 'a', 'secret.png', { object_id: picture.object_id, file_name: 'secret.png' }),
    data('text', 'buckyos.richtext', 'b', '说明', { content: PLAIN('可以带走的话') }),
    block('b-pic', 'a', [0, 0, 200, 200], 'asset', 'pic'),
    block('b-text', 'b', [240, 0, 300, 200], 'richtext', 'text'),
  ]) as { status: string }
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await api.rpc(ALICE, 'acl.set', { workspace_id: from.workspace_id, changes: [{ subject: 'bob', resource: '/', allow: ['read', 'update', 'append'] }] })
  const to = await api.freeCanvas(BOB, `cb-20 to ${Date.now()}`)
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await openCanvas(page, BOB, from.workspace_id)
  await openBeside(page, to.workspace_id)
  await inFront(page, from.workspace_id)
  await resetClipboard(page)
  await sweepAll(page, from.workspace_id)
  await copySelected(page, from.workspace_id, 2)
  await expect.poll(() => systemText(page)).toContain('可以带走的话')
  expect(await systemHtml(page)).not.toContain(picture.object_id)
  await inFront(page, to.workspace_id)
  await pasteIn(page, to.workspace_id)
  await expect(notice(page, '没有粘贴：secret.png。你没有从原工作区导出文件的权限')).toBeVisible()
  const pasted = (await api.outline(BOB, to.workspace_id)).filter((e: Json) => !e.deleted && e.parent_id === 'free')
  expect(pasted.map((e: Json) => e.view_type)).toEqual(['richtext'])
  expect((await api.outline(BOB, to.workspace_id)).filter((e: Json) => !e.deleted && e.type_id === 'buckyos.asset-ref')).toHaveLength(0)
})

test('CB-21 after a reload: a table asks as an import, a file is a file, a formatted text keeps its format, a to-do list is its words', async ({ page, context, api }) => {
  test.setTimeout(180_000)
  const ws = await api.freeCanvas(ALICE, `cb-21 ${Date.now()}`)
  const picture = await api.uploadAsset(ALICE, ws.workspace_id, PNG)
  const made = await api.commit(ALICE, ws, [
    ...salesTable(),
    data('text', 'buckyos.richtext', 'a', null, { content: RICH }),
    data('pic', 'buckyos.asset-ref', 'b', 'chart.png', { object_id: picture.object_id, file_name: 'chart.png' }),
    data('tasks', 'buckyos.table-source', 'e', 'Tasks', { title_field_id: 'title', fields: TODO_FIELDS }, { schema_id: 'buckyos.todo@1' }),
    { op: 'table.insert_records', source_id: 'tasks', records: [{ record_id: 'a', values: { title: '写报告', status: 'todo', order: 'b' } }, { record_id: 'b', values: { title: '交房租', status: 'todo', order: 'd' } }] },
    block('b-table', 'a', [0, 0, 460, 200], 'table', 'sales'),
    block('b-pic', 'b', [500, 0, 200, 200], 'asset', 'pic'),
    block('b-text', 'c', [740, 0, 300, 200], 'richtext', 'text'),
    control('b-todo', 'd', [0, 240, 320, 300], 'todo', { layout: { mode: 'data' }, title: '本周', bindings: { items: { entity_id: 'tasks' } } }),
  ]) as { status: string }
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'free')
  const carry = async (id: string, contains: string, mark = '') => {
    await resetClipboard(page)
    await page.getByTestId('aiws-canvas').click({ position: { x: 1200, y: 800 } })
    const box = (await page.getByTestId(`aiws-canvas-block-${id}`).boundingBox())!
    await page.mouse.click(box.x + 14, box.y + 8)
    await page.keyboard.press('Control+c')
    await expect.poll(() => systemText(page)).toContain(contains)
    const before = new Set((await cellsOf(api, ws.workspace_id)).map((e: Json) => e.entity_id))
    // what was not read yet when the event fired follows it
    await expect.poll(() => systemHtml(page)).toContain(mark)
    const html = await systemHtml(page)
    await page.reload()
    await expect(page.getByTestId(`aiws-canvas-block-${id}`)).toBeVisible()
    await page.getByTestId('aiws-canvas').click({ position: { x: 1200, y: 800 } })
    // the mock Desktop knows no object of the backend: a file's link names one of its pictures
    if (html.includes('obj://')) await paste(page, { 'text/html': html.replace(`obj://${picture.object_id}`, PICTURE_PATH), 'text/plain': contains })
    else await page.keyboard.press('Control+v')
    return async () => {
      let added: Json[] = []
      await expect.poll(async () => { added = (await cellsOf(api, ws.workspace_id)).filter((e: Json) => !before.has(e.entity_id)); return added.length }, { message: id, timeout: 30_000 }).toBe(1)
      await expect(page.locator('[data-testid="aiws-notice"][data-kind="error"]')).toHaveCount(0)
      return added[0]
    }
  }
  await carry('b-table', '苹果')
  const dialog = page.getByTestId('aiws-table-dialog')
  await expect(dialog.getByTestId('aiws-table-title')).toHaveValue('销售')
  await dialog.press('Escape')
  const pic = await (await carry('b-pic', 'chart.png', 'obj://'))()
  expect(pic.view_type).toBe('asset')
  const text = await (await carry('b-text', '发版说明'))()
  expect((await docOf(api, ws.workspace_id, text.source_id)).content.map((node: Json) => node.type)).toEqual(['heading', 'paragraph', 'bullet_list'])
  const todo = await (await carry('b-todo', '写报告'))()
  expect(todo.view_type).toBe('richtext')
  expect((await docOf(api, ws.workspace_id, todo.source_id)).content.map(textOf).join('\n')).toBe('本周\n写报告\n交房租')
})

test('CB-22 a filtered table with a hidden column brings into another workspace what it shows, and nothing else', async ({ page, context, api }) => {
  const from = await canvasOf(api, 'cb-22 from', [
    ...salesTable(),
    block('b-table', 'a', [0, 0, 460, 260], 'table', 'sales', {
      filter: { op: 'cmp', field_id: 'amount', operator: 'gt', value: 10 }, fields: [{ field_id: 'item' }, { field_id: 'amount' }] }),
  ])
  const to = await api.freeCanvas(ALICE, `cb-22 to ${Date.now()}`)
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await openCanvas(page, ALICE, from.workspace_id)
  await openBeside(page, to.workspace_id)
  await inFront(page, from.workspace_id)
  await pick(page, from.workspace_id, 'b-table')
  await copySelected(page, from.workspace_id)
  await inFront(page, to.workspace_id)
  await pasteIn(page, to.workspace_id)
  await expect.poll(async () => (await onFree(api, to.workspace_id)).map((e) => e.view_type)).toEqual(['table'])
  const [table] = await onFree(api, to.workspace_id)
  expect((await contentOf(api, to.workspace_id, table.source_id)).fields.map((f: Json) => f.name)).toEqual(['品类', '金额'])
  expect(await rowsOf(api, to.workspace_id, table.source_id)).toEqual([{ item: '苹果', amount: 12 }, { item: '香蕉', amount: 30 }])
  // on the same workspace the whole table stays behind the view
  await inFront(page, from.workspace_id)
  await pasteIn(page, from.workspace_id)
  await expect.poll(async () => (await onFree(api, from.workspace_id)).length).toBe(2)
  const copy = (await onFree(api, from.workspace_id)).find((e) => e.entity_id !== 'b-table')!
  expect(await rowsOf(api, from.workspace_id, copy.source_id)).toHaveLength(3)
})

test('CB-10 a large table still pastes locally when only the native copy event is available', async ({ page, api }) => {
  await page.addInitScript(() => Object.defineProperty(navigator, 'clipboard', { value: undefined }))
  const { ws, records } = await largeTable(page, api)
  await page.keyboard.press('Control+c')
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '只能在当前窗口里粘贴：必备模型' })).toBeVisible()
  await page.keyboard.press('Control+v')
  await expect.poll(async () => (await cellsOf(api, ws.workspace_id)).map((cell) => cell.view_type)).toEqual(['table', 'table'])
  const duplicate = (await cellsOf(api, ws.workspace_id)).find((cell) => cell.entity_id !== 'grid')!
  expect((await api.table(ALICE, ws.workspace_id, { source_id: duplicate.source_id, limit: 1 })).total).toBe(records.length)
})

test('RT-01 links and embedded objects of elsewhere pasted into a rich text are their words; the workspace\'s own stay links', async ({ page, api }) => {
  const ws = await canvasOf(api, 'rt-01', [
    data('text', 'buckyos.richtext', 'a', '说明', { content: PLAIN('开头') }),
    block('b-text', 'a', [0, 0, 420, 300], 'richtext', 'text'),
    { op: 'entity.create', entity_id: 'goal', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'b', placement: { x: 600, y: 0, w: 200, h: 110 }, payload: { view: { type: 'shape' }, title: '季度目标', config: { shape: 'rect' } } },
  ])
  await openCanvas(page, ALICE, ws.workspace_id)
  await page.getByTestId('aiws-canvas-block-b-text').dblclick()
  const prose = page.getByTestId('aiws-canvas-block-b-text').locator('.aiws-prose[contenteditable="true"]')
  await expect(prose).toBeVisible()
  await prose.click()
  await page.keyboard.press('Control+End')
  await page.keyboard.press('Enter')
  const link = (id: string, label: string) => `<span class="aiws-object-link" data-ref='{"entity_id":"${id}"}' data-label="${label}">${label}</span>`
  await paste(page, {
    'text/html': `<p>见 ${link('elsewhere', '外面的目标')} 和 ${link('goal', '季度目标')}</p><div class="aiws-embed" data-ref='{"entity_id":"foreign"}'>别处的图表</div><p>结尾</p>`,
    'text/plain': '见 外面的目标 和 季度目标\n别处的图表\n结尾',
  }, '.aiws-prose[contenteditable="true"]')
  const lines = async () => (await docOf(api, ws.workspace_id, 'text')).content.map((node: Json) => (node.content ?? []).map((child: Json) => (child.type === 'object_link' ? `[${child.attrs.ref.entity_id}]` : child.text ?? child.type)).join(''))
  await expect.poll(lines).toEqual(['开头', '见 外面的目标 和 [goal]', '别处的图表', '结尾'])
  await expect(page.locator('[data-testid="aiws-notice"][data-kind="error"]')).toHaveCount(0)
  await expect(prose.locator('.aiws-object-link')).toHaveText(['季度目标'])
  // the link that stayed opens what it names
  await prose.locator('.aiws-object-link').click({ modifiers: ['Control'] })
  await expect(page.getByTestId('aiws-selection-goal')).toBeVisible()
})

test('CP-01 a mind map the browser does not let be copied says so, and never that it was', async ({ page, api }) => {
  const ws = await canvasOf(api, 'cp-01', [
    control('mm', 'a', [40, 40, 400, 300], 'mindmap', { title: '计划', layout: { mode: 'tree' } }),
    { op: 'entity.create', entity_id: 'centre', type_id: 'buckyos.cell', parent_id: 'mm', order_key: 'a', payload: { view: { type: 'mindnode' }, title: '中心' } },
  ])
  await page.addInitScript(() => {
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: () => Promise.reject(new DOMException('refused', 'NotAllowedError')) } })
    document.execCommand = () => false
  })
  await openCanvas(page, ALICE, ws.workspace_id)
  const box = (await page.getByTestId('aiws-canvas-block-mm').boundingBox())!
  await page.mouse.click(box.x + 4, box.y + 4)
  await expect(page.getByTestId('aiws-selection-mm')).toBeVisible()
  await page.keyboard.press('Shift+F10')
  await page.getByTestId('aiws-menu-mindmap-copy-markdown').click()
  await expect(notice(page, '复制失败')).toBeVisible()
  await expect(notice(page, '已复制')).toHaveCount(0)
})
