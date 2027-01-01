/* Pictures between the paragraphs of a rich text (notepads/aiws-document-block-todo.md §6): every way in leads to the
 * same placeholder → upload → picture, typing goes on meanwhile, the asset and the reference to it are one Commit. */

import { deflateSync } from 'node:zlib'
import { devices, type BrowserContext, type Page, type Route } from '@playwright/test'
import type {} from '../../src/app/aiworkspace/api/testHooks'
import { chooseFromDevice, expect, expectAllCommitted, openCanvas, openWorkspace, openWorkspacePage, test as base, type Api } from './fixtures'
import { renderPackage } from './print-package'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'

// The backend's JSON results are inspected ad hoc.
// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any

const PNG = 'iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII='

/** A PNG of that many pixels, one colour. */
function png(width: number, height: number): Buffer {
  const crcTable = Array.from({ length: 256 }, (_, n) => { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c >>> 0 })
  const chunk = (type: string, data: Buffer) => {
    const body = Buffer.concat([Buffer.from(type), data])
    let crc = 0xffffffff
    for (const byte of body) crc = crcTable[(crc ^ byte) & 0xff] ^ (crc >>> 8)
    const head = Buffer.alloc(4)
    head.writeUInt32BE(data.length)
    const tail = Buffer.alloc(4)
    tail.writeUInt32BE((crc ^ 0xffffffff) >>> 0)
    return Buffer.concat([head, body, tail])
  }
  const ihdr = Buffer.alloc(13)
  ihdr.writeUInt32BE(width, 0)
  ihdr.writeUInt32BE(height, 4)
  ihdr.set([8, 2], 8)
  const rows = Buffer.concat(Array.from({ length: height }, () => Buffer.concat([Buffer.from([0]), Buffer.alloc(width * 3, 0x5a)])))
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk('IHDR', ihdr), chunk('IDAT', deflateSync(rows)), chunk('IEND', Buffer.alloc(0))])
}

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
/** The blocks of a document in a line each: `[图]` for a picture, the words of any other. */
const lines = (doc: Json): string[] => ((doc?.content ?? []) as Json[]).map((node) => (node.type === 'image' ? '[图]' : text(node)))
const pictures = (doc: Json): Json[] => ((doc?.content ?? []) as Json[]).filter((node) => node.type === 'image')

const editor = (page: Page, entity = 'guide') => page.getByTestId(`aiws-richtext-${entity}`)
const block = (page: Page, id: string, entity = 'guide') => editor(page, entity).locator(`[data-block-id="${id}"]`)
const waiting = (page: Page) => page.getByTestId('aiws-picture-waiting')
const editorDoc = (page: Page, entity = 'guide'): Promise<Json> => page.evaluate((id) => window.__aiwsTestHooks?.editors[id]?.() as object, entity)
const inEditor = async (page: Page, entity = 'guide') => lines(await editorDoc(page, entity))
const inBackend = async (api: Api, workspaceId: string, entity = 'guide') => lines(await api.ast(ALICE, workspaceId, entity))
const assets = async (api: Api, workspaceId: string) => ((await api.outline(ALICE, workspaceId)) as Json[]).filter((entity) => entity.type_id === 'buckyos.asset-ref' && !entity.deleted)

const p = (id: string, value = '') => ({ type: 'paragraph', attrs: { block_id: id }, ...(value ? { content: [{ type: 'text', text: value }] } : {}) })

/** A document of its own on a canvas, shown by one Block. */
async function guide(api: Api, title: string, content: Json[] = [p('g-1', '甲乙'), p('g-2', '第二段')]) {
  const ws = await api.freeCanvas(ALICE, `${title} ${Date.now()}`)
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'guide', type_id: 'buckyos.richtext', parent_id: 'free-content', order_key: 'b', payload: { content: { type: 'doc', content } } },
    { op: 'entity.create', entity_id: 'card', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'b', placement: { x: 60, y: 60, w: 460, h: 620 }, payload: { view: { type: 'richtext' }, source_ref: { entity_id: 'guide' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return ws
}

async function write(page: Page, id = 'g-1') {
  await page.getByTestId('aiws-canvas-block-card').locator(`[data-block-id="${id}"]`).dblclick()
  await expect(editor(page)).toBeFocused()
}

/** The caret in a paragraph, at rest there: keys pressed while the editor is still coming up may be lost. */
async function caretAt(page: Page, id: string, offset: number) {
  await expect(async () => {
    await block(page, id).click()
    await page.keyboard.press('Home')
    for (let i = 0; i < offset; i++) await page.keyboard.press('ArrowRight')
    const at = await block(page, id).evaluate(async (el) => {
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
      const selection = window.getSelection()
      if (!selection?.focusNode || !selection.isCollapsed || !el.contains(selection.focusNode)) return -1
      const range = document.createRange()
      range.setStart(el, 0)
      range.setEnd(selection.focusNode, selection.focusOffset)
      return range.toString().length
    })
    expect(at).toBe(offset)
  }).toPass({ timeout: 15_000 })
}

interface Pasted { files?: string[]; data?: Record<string, string>; type?: string }

/** A paste as the browser gives it: the picture files and the representations beside them. */
const paste = (page: Page, { files = [], data = {}, type = 'image/png' }: Pasted) => page.evaluate(async ({ files, data, type, png }) => {
  // the caret's last move has reached the editor (its `selectionchange` is a task of its own)
  await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
  const transfer = new DataTransfer()
  for (const name of files) transfer.items.add(new File([Uint8Array.from(atob(png), (c) => c.charCodeAt(0)), name], name, { type }))
  for (const [format, value] of Object.entries(data)) transfer.setData(format, value)
  document.activeElement?.dispatchEvent(new ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true }))
}, { files, data, type, png: PNG })

/** Uploads wait until they are let go; `fail` breaks the ones that are asked for from then on. */
async function holdUploads(page: Page) {
  let open: () => void = () => {}
  let gate = new Promise<void>((resolve) => { open = resolve })
  let broken = false
  await page.route('**/kapi/aiworkspace', async (route: Route) => {
    if ((route.request().postDataJSON() as { method: string } | null)?.method !== 'asset.import_object') { await route.continue(); return }
    await gate
    await (broken ? route.abort('connectionreset') : route.continue()).catch(() => {})
  })
  return {
    release: () => open(),
    hold: () => { gate = new Promise<void>((resolve) => { open = resolve }) },
    fail: (on: boolean) => { broken = on },
  }
}

/** What the page commits from now on. */
function commits(page: Page): Json[] {
  const sent: Json[] = []
  page.on('request', (request) => {
    if (request.method() !== 'POST' || !request.url().includes('/kapi/aiworkspace')) return
    const body = request.postDataJSON() as Json
    if (body?.method === 'doc.commit') sent.push(body.params)
  })
  return sent
}

test('RP01 a screenshot at 甲｜乙: 甲, the picture, 乙; writing goes on while it uploads; one Commit; reload, copy, undo', async ({ api, user }) => {
  const ws = await guide(api, 'rp01')
  const page = await user(ALICE, ws.workspace_id, openCanvas)
  const uploads = await holdUploads(page)
  const sent = commits(page)
  await write(page)
  await caretAt(page, 'g-1', 1)
  await paste(page, { files: ['image.png'] })
  await expect(waiting(page)).toHaveCount(1)
  // typed while the picture is on its way: sent, and behind the picture
  await page.keyboard.type('写')
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['甲写乙', '第二段'])
  await expect(page.getByTestId('aiws-save-summary')).not.toHaveAttribute('data-unsaved', '0')
  expect(await assets(api, ws.workspace_id)).toHaveLength(0)
  uploads.release()
  await expect(waiting(page)).toHaveCount(0)
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['甲', '[图]', '写乙', '第二段'])
  await expectAllCommitted(page)
  const made = sent.filter((commit) => commit.operations.some((op: Json) => op.op === 'entity.create'))
  expect(made).toHaveLength(1)
  expect(made[0].operations.map((op: Json) => op.op)).toContain('richtext.apply_update')
  const [asset] = await assets(api, ws.workspace_id)
  expect(asset.parent_id).toBe('free-content')
  const [picture] = pictures(await api.ast(ALICE, ws.workspace_id, 'guide'))
  expect(picture.attrs.ref.entity_id).toBe(asset.entity_id)
  // the caret did not move
  await page.keyboard.type('字')
  await expect.poll(() => inEditor(page)).toEqual(['甲', '[图]', '写字乙', '第二段'])
  await expect(page.getByTestId(`aiws-picture-${asset.entity_id}`).locator('img')).toBeVisible()
  await expectAllCommitted(page)

  await openCanvas(page, ALICE, ws.workspace_id)
  await expect(page.getByTestId('aiws-canvas-block-card').getByTestId(`aiws-picture-${asset.entity_id}`).locator('img')).toBeVisible()
  await write(page, 'g-2')
  await page.keyboard.press('ControlOrMeta+a')
  await page.keyboard.press('ControlOrMeta+c')
  await page.keyboard.press('ControlOrMeta+End')
  await page.keyboard.press('ControlOrMeta+v')
  await expect.poll(async () => pictures(await editorDoc(page)).length).toBe(2)
  await expect.poll(async () => pictures(await api.ast(ALICE, ws.workspace_id, 'guide')).map((node) => node.attrs.ref.entity_id)).toEqual([asset.entity_id, asset.entity_id])
  const ids = pictures(await api.ast(ALICE, ws.workspace_id, 'guide')).map((node) => node.attrs.block_id)
  expect(new Set(ids).size).toBe(2)
  await page.keyboard.press('ControlOrMeta+z')
  await expect.poll(async () => pictures(await editorDoc(page)).length).toBe(1)
  await expectAllCommitted(page)
})

test('RP02 taking a waiting picture away, trying a failed one again, undo and redo of putting it in; a late upload brings nothing back', async ({ api, user }) => {
  const ws = await guide(api, 'rp02')
  const page = await user(ALICE, ws.workspace_id, openCanvas)
  const uploads = await holdUploads(page)
  await write(page, 'g-2')
  await caretAt(page, 'g-2', 3)
  await paste(page, { files: ['一.png', '二.png', '三.png'] })
  await expect(waiting(page)).toHaveCount(3)
  await waiting(page).nth(1).getByTestId('aiws-picture-remove').click()
  await expect(waiting(page)).toHaveCount(2)
  uploads.fail(true)
  uploads.release()
  await expect(page.getByTestId('aiws-picture-retry')).toHaveCount(2)
  await expect(page.getByTestId('aiws-save-summary')).not.toHaveAttribute('data-unsaved', '0')
  uploads.fail(false)
  await page.getByTestId('aiws-picture-retry').first().click()
  await expect(waiting(page)).toHaveCount(1)
  await page.getByTestId('aiws-picture-retry').click()
  await expect(waiting(page)).toHaveCount(0)
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['甲乙', '第二段', '[图]', '[图]', ''])
  const names = new Map((await assets(api, ws.workspace_id)).map((entity) => [entity.entity_id, entity.name]))
  expect(pictures(await api.ast(ALICE, ws.workspace_id, 'guide')).map((node) => names.get(node.attrs.ref.entity_id))).toEqual(['一.png', '三.png'])
  await expectAllCommitted(page)

  uploads.hold()
  await caretAt(page, 'g-1', 1)
  await paste(page, { files: ['四.png'] })
  await expect(waiting(page)).toHaveCount(1)
  await page.keyboard.press('ControlOrMeta+z')
  await expect(waiting(page)).toHaveCount(0)
  uploads.release()
  await expectAllCommitted(page)
  expect(await inEditor(page)).toEqual(['甲乙', '第二段', '[图]', '[图]', ''])
  expect(await assets(api, ws.workspace_id)).toHaveLength(2)
  await page.keyboard.press('ControlOrMeta+Shift+z')
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['甲', '[图]', '乙', '第二段', '[图]', '[图]', ''])
  await expectAllCommitted(page)
})

test('RP03 HTML with words and pictures keeps their order; the same picture as a file is not taken twice; a web picture is not fetched', async ({ api, user }) => {
  const ws = await guide(api, 'rp03')
  const page = await user(ALICE, ws.workspace_id, openCanvas)
  const asked: string[] = []
  page.on('request', (request) => { if (request.url().includes('pictures.example')) asked.push(request.url()) })
  await write(page, 'g-2')
  await caretAt(page, 'g-2', 3)
  const src = `data:image/png;base64,${PNG}`
  await paste(page, { files: ['image.png'], data: { 'text/plain': '前 中 后', 'text/html': `<p>前<img src="${src}" alt="东口">中</p><p><img src="https://pictures.example/a.png">后</p><p><img src="${src}"></p>` } })
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['甲乙', '第二段前', '[图]', '中', '后', '[图]', ''])
  expect(pictures(await api.ast(ALICE, ws.workspace_id, 'guide'))[0].attrs.alt).toBe('东口')
  await expect(page.getByText('有 1 张网页图片没有粘贴进来')).toBeVisible()
  expect(asked).toEqual([])
  await expectAllCommitted(page)
})

test('RP04 inside a list, a table, a quote or code a picture stands below it and says so; one file, one picture', async ({ api, user }) => {
  const ws = await guide(api, 'rp04', [
    { type: 'bullet_list', attrs: { block_id: 'l' }, content: [{ type: 'list_item', attrs: { block_id: 'li' }, content: [p('lp', '列表项')] }] },
    { type: 'code_block', attrs: { block_id: 'code' }, content: [{ type: 'text', text: 'let a = 1' }] },
    p('g-2', '结尾'),
  ])
  const page = await user(ALICE, ws.workspace_id, openCanvas)
  const uploads = await holdUploads(page)
  await write(page, 'g-2')
  for (const [id, at] of [['lp', 1], ['code', 2]] as const) {
    await block(page, id).click()
    await paste(page, { files: [`${id}.png`] })
    await expect(waiting(page)).toHaveCount(1)
    await expect(waiting(page)).toContainText('已放在它下面')
    uploads.release()
    await expect(waiting(page)).toHaveCount(0)
    await expect.poll(async () => (await inEditor(page)).indexOf('[图]', at)).toBeGreaterThan(-1)
    uploads.hold()
  }
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['列表项', '[图]', 'let a = 1', '[图]', '结尾'])
  await expectAllCommitted(page)
})

test('RP05 a picture is selected, moved, sized, described, replaced and deleted with the keyboard and the tools; typing never replaces it', async ({ api, user }) => {
  const ws = await guide(api, 'rp05')
  const page = await user(ALICE, ws.workspace_id, openCanvas)
  await write(page, 'g-1')
  await caretAt(page, 'g-1', 1)
  await paste(page, { files: ['a.png'] })
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['甲', '[图]', '乙', '第二段'])
  const first = pictures(await api.ast(ALICE, ws.workspace_id, 'guide'))[0]
  // from the start of 乙 the arrow goes to the picture; what is typed there stands below it
  await page.keyboard.press('ArrowLeft')
  await expect(editor(page).locator('figure.ProseMirror-selectednode')).toHaveCount(1)
  await page.keyboard.type('新')
  await expect.poll(() => inEditor(page)).toEqual(['甲', '[图]', '新', '乙', '第二段'])
  await editor(page).locator('figure.aiws-picture').click()
  await page.keyboard.press('Alt+ArrowDown')
  await expect.poll(() => inEditor(page)).toEqual(['甲', '新', '[图]', '乙', '第二段'])
  await page.getByTestId('aiws-near-picture-width').click()
  await page.getByTestId('aiws-near-picture-width-50').click()
  await expect.poll(async () => pictures(await editorDoc(page))[0].attrs.width).toBe(50)
  await page.getByTestId('aiws-near-picture-words').click()
  await page.getByTestId('aiws-picture-caption').fill('东口的指示牌')
  await page.getByTestId('aiws-picture-alt').fill('蓝底白字')
  await page.getByTestId('aiws-picture-words-done').click()
  await expect(editor(page).locator('figcaption')).toHaveText('东口的指示牌')
  await expect.poll(async () => pictures(await api.ast(ALICE, ws.workspace_id, 'guide'))[0].attrs).toEqual({ ...first.attrs, width: 50, caption: '东口的指示牌', alt: '蓝底白字' })
  await editor(page).locator('figure.aiws-picture').click()
  await page.getByTestId('aiws-near-picture-open').click()
  await expect(page.getByRole('dialog')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog')).toHaveCount(0)
  await editor(page).locator('figure.aiws-picture').click()
  await page.keyboard.press('Delete')
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['甲', '新', '乙', '第二段'])
  await page.keyboard.press('ControlOrMeta+z')
  await expect.poll(async () => pictures(await api.ast(ALICE, ws.workspace_id, 'guide'))[0]?.attrs.caption).toBe('东口的指示牌')
  await expectAllCommitted(page)
})

test('RP06 dropped between two paragraphs: a line shows where, the files go there; dragged inside the text a picture keeps its id', async ({ api, user }) => {
  const ws = await guide(api, 'rp06')
  const page = await user(ALICE, ws.workspace_id, openCanvas)
  await write(page, 'g-1')
  const box = await block(page, 'g-2').boundingBox()
  if (!box) throw new Error('no paragraph')
  const at = { clientX: box.x + 40, clientY: box.y + 2 }
  const transfer = await page.evaluateHandle(({ png }) => {
    const t = new DataTransfer()
    for (const name of ['一.png', '二.png']) t.items.add(new File([Uint8Array.from(atob(png), (c) => c.charCodeAt(0)), name], name, { type: 'image/png' }))
    return t
  }, { png: PNG })
  await block(page, 'g-2').dispatchEvent('dragover', { dataTransfer: transfer, ...at })
  await expect(editor(page).locator('.aiws-drop-line')).toHaveCount(1)
  await block(page, 'g-2').dispatchEvent('drop', { dataTransfer: transfer, ...at })
  await expect(editor(page).locator('.aiws-drop-line')).toHaveCount(0)
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['甲乙', '[图]', '[图]', '第二段'])
  await expectAllCommitted(page)
  expect(((await api.outline(ALICE, ws.workspace_id)) as Json[]).filter((entity) => entity.type_id === 'buckyos.cell' && entity.parent_id === 'free' && !entity.deleted).map((entity) => entity.entity_id)).toEqual(['card'])
  const before = pictures(await api.ast(ALICE, ws.workspace_id, 'guide')).map((node) => node.attrs.block_id)
  const figure = editor(page).locator('figure.aiws-picture').first()
  await figure.click()
  await figure.dragTo(block(page, 'g-1'), { targetPosition: { x: 20, y: 2 } })
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['[图]', '甲乙', '[图]', '第二段'])
  expect(pictures(await api.ast(ALICE, ws.workspace_id, 'guide')).map((node) => node.attrs.block_id)).toEqual(before)
  await expectAllCommitted(page)
})

test('RP07 who may only change the text is told before choosing a file and can still use a picture of the workspace', async ({ api, user }) => {
  const ws = await guide(api, 'rp07')
  const uploaded = await api.uploadAsset(ALICE, ws.workspace_id, Buffer.from(PNG, 'base64'))
  const made = await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: 'station', type_id: 'buckyos.asset-ref', parent_id: 'free-content', order_key: 'z', payload: { object_id: uploaded.object_id, file_name: 'station.png' } }])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read', 'comment'] }, { subject: 'bob', scope: 'guide', allow: ['read', 'update', 'comment'] }] })
  const page = await user(BOB, ws.workspace_id, openCanvas)
  await write(page, 'g-1')
  await caretAt(page, 'g-1', 1)
  await paste(page, { files: ['image.png'] })
  await expect(page.getByText('不能往它所在的文件夹里添加文件').first()).toBeVisible()
  await expect(waiting(page)).toHaveCount(0)
  await page.getByTestId('aiws-near-picture').click()
  await expect(page.getByTestId('aiws-picture-file')).toBeDisabled()
  await expect(page.getByTestId('aiws-picture-reason')).toBeVisible()
  await page.getByTestId('aiws-picture-pick-station').click()
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['甲', '[图]', '乙', '第二段'])
  expect(await assets(api, ws.workspace_id)).toHaveLength(1)
  await expectAllCommitted(page)
})

test('RP08 a colleague types above and around a waiting picture: it goes where it was put, between the same words', async ({ api, user }) => {
  const ws = await guide(api, 'rp08')
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read', 'update', 'append', 'comment'] }] })
  const alice = await user(ALICE, ws.workspace_id, openCanvas)
  const bob = await user(BOB, ws.workspace_id, openCanvas)
  const uploads = await holdUploads(alice)
  await write(alice)
  await caretAt(alice, 'g-1', 1)
  await paste(alice, { files: ['image.png'] })
  await expect(waiting(alice)).toHaveCount(1)
  await write(bob)
  await caretAt(bob, 'g-1', 0)
  await bob.keyboard.type('先说：')
  await bob.keyboard.press('End')
  await bob.keyboard.type('。')
  await caretAt(bob, 'g-2', 0)
  await bob.keyboard.press('Enter')
  await expect.poll(() => inEditor(alice)).toEqual(['先说：甲乙。', '', '第二段'])
  uploads.release()
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['先说：甲', '[图]', '乙。', '', '第二段'])
  await expect.poll(() => inEditor(bob)).toEqual(['先说：甲', '[图]', '乙。', '', '第二段'])
  await expect(editor(bob).locator('.aiws-picture-frame img')).toBeVisible()
})

test('RP09 the backend does not take the picture: the words around it are saved, it stands there to be tried again', async ({ api, user }) => {
  const ws = await guide(api, 'rp09')
  const page = await user(ALICE, ws.workspace_id, openCanvas)
  let refuse = true
  await page.route('**/kapi/aiworkspace', async (route) => {
    const body = route.request().postDataJSON() as Json
    const made = body?.method === 'doc.commit' && body.params.operations.find((op: Json) => op.type_id === 'buckyos.asset-ref')
    if (!refuse || !made) { await route.fallback(); return }
    made.payload.object_id = `${made.payload.object_id.slice(0, -4)}zzzz`
    await route.continue({ postData: JSON.stringify(body) })
  })
  await write(page)
  await caretAt(page, 'g-1', 1)
  await paste(page, { files: ['image.png'] })
  await page.keyboard.type('写着')
  const placeholder = waiting(page)
  await expect(placeholder).toHaveAttribute('data-state', 'failed', { timeout: 20_000 })
  await expect.poll(async () => (await inBackend(api, ws.workspace_id)).join('')).toBe('甲写着乙第二段')
  expect(await assets(api, ws.workspace_id)).toHaveLength(0)
  refuse = false
  await placeholder.getByTestId('aiws-picture-retry').click()
  await expect.poll(async () => (await inBackend(api, ws.workspace_id)).filter((line) => line === '[图]')).toHaveLength(1)
  expect((await inBackend(api, ws.workspace_id)).join('')).toMatch(/^甲.*写着乙第二段$/)
  expect(await assets(api, ws.workspace_id)).toHaveLength(1)
  await expect(page.getByTestId('aiws-drafts')).toHaveCount(0)
  await expectAllCommitted(page)
})

test('RP10 a picture Block copied on the canvas and pasted into the text is the same picture; its width is dragged; the Markdown source keeps it as it is', async ({ api, user }) => {
  const ws = await guide(api, 'rp10')
  const uploaded = await api.uploadAsset(ALICE, ws.workspace_id, Buffer.from(PNG, 'base64'))
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'station', type_id: 'buckyos.asset-ref', parent_id: 'free-content', order_key: 'z', payload: { object_id: uploaded.object_id, file_name: 'station.png' } },
    { op: 'entity.create', entity_id: 'station-cell', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'c', placement: { x: 620, y: 60, w: 240, h: 160 }, payload: { view: { type: 'asset' }, source_ref: { entity_id: 'station' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const page = await user(ALICE, ws.workspace_id, openCanvas)
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  await page.getByTestId('aiws-canvas-block-station-cell').click()
  await page.keyboard.press('Control+c')
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '已复制 1 个对象' })).toBeVisible()
  await expect.poll(() => page.evaluate(async () => (await (await navigator.clipboard.read())[0].getType('text/plain')).text())).toBe('station.png')
  await write(page)
  await caretAt(page, 'g-1', 1)
  await page.keyboard.press('Control+v')
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['甲', '[图]', '乙', '第二段'])
  expect(pictures(await api.ast(ALICE, ws.workspace_id, 'guide'))[0].attrs.ref).toMatchObject({ entity_id: 'station' })
  expect(await assets(api, ws.workspace_id)).toHaveLength(1)

  const frame = editor(page).getByTestId('aiws-picture-station')
  await expect(frame).toHaveAttribute('data-state', 'ready')
  await frame.click()
  const handle = page.getByTestId('aiws-picture-handle')
  const from = (await handle.boundingBox())!
  const column = (await editor(page).boundingBox())!
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2)
  await page.mouse.down()
  await page.mouse.move(from.x + from.width / 2 + column.width / 2, from.y + from.height / 2, { steps: 6 })
  await page.mouse.up()
  const width = async () => pictures(await api.ast(ALICE, ws.workspace_id, 'guide'))[0].attrs.width as number
  await expect.poll(width).toBeGreaterThan(30)
  const before = await api.ast(ALICE, ws.workspace_id, 'guide')

  // to the source and back with a word changed elsewhere: the picture, its size and its id are the same
  await page.keyboard.press('Control+/')
  const source = page.getByTestId('aiws-md-source')
  await expect(source).toBeFocused()
  expect(await source.inputValue()).toContain('station')
  await page.keyboard.press('Control+End')
  await page.keyboard.type('，完')
  await page.keyboard.press('Control+/')
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['甲', '[图]', '乙', '第二段，完'])
  const after = await api.ast(ALICE, ws.workspace_id, 'guide')
  expect(after.content.slice(0, 3)).toEqual(before.content.slice(0, 3))
})

test('RP11 pasted into another workspace, words and pictures arrive without a reference that leads nowhere', async ({ api, user }) => {
  const from = await guide(api, 'rp11a')
  const uploaded = await api.uploadAsset(ALICE, from.workspace_id, Buffer.from(PNG, 'base64'))
  const made = await api.commit(ALICE, from, [
    { op: 'entity.create', entity_id: 'station', type_id: 'buckyos.asset-ref', parent_id: 'free-content', order_key: 'z', payload: { object_id: uploaded.object_id, file_name: 'station.png' } },
    { op: 'richtext.insert_blocks', entity_id: 'guide', position: { after: 'g-1' }, blocks: [{ type: 'image', attrs: { block_id: 'pic', ref: { entity_id: 'station' }, caption: '东口' } }] },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const to = await guide(api, 'rp11b', [p('g-1', '另一篇')])
  const page = await user(ALICE, from.workspace_id, openCanvas)
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  await write(page)
  await page.keyboard.press('Control+a')
  await page.keyboard.press('Control+c')
  const other = await page.context().newPage()
  await openCanvas(other, ALICE, to.workspace_id)
  await write(other)
  await caretAt(other, 'g-1', 3)
  await other.keyboard.press('Enter')
  await other.keyboard.press('Control+v')
  await expect.poll(async () => (await inBackend(api, to.workspace_id)).join('|')).toContain('第二段')
  const doc = await api.ast(ALICE, to.workspace_id, 'guide')
  expect(lines(doc).join('|')).toMatch(/^另一篇\|甲乙\|(\[图\]|东口)\|第二段/)
  const known = new Set((await assets(api, to.workspace_id)).map((asset) => asset.entity_id))
  for (const picture of pictures(doc)) expect(known).toContain(picture.attrs.ref.entity_id)
  await expectAllCommitted(other)
})

test('RP12 a file of the Zone pasted into the text comes in as its picture; a file that is no picture is named', async ({ api, user }) => {
  const ws = await guide(api, 'rp12')
  const page = await user(ALICE, ws.workspace_id, openCanvas)
  await write(page)
  await caretAt(page, 'g-1', 1)
  const zone = (path: string, name: string, mime: string) => ({ 'application/vnd.buckyos.content-refs+json': JSON.stringify({ v: 1, items: [{ origin: 'zone', kind: 'file', source: { kind: 'cyfs-path', path }, hints: { name, mime } }] }), 'text/plain': name })
  await paste(page, { data: zone('cyfs:///home/Pictures/sketches/design-sketch.png', 'design-sketch.png', 'image/png') })
  await expect.poll(() => inBackend(api, ws.workspace_id), { timeout: 20_000 }).toEqual(['甲', '[图]', '乙', '第二段'])
  expect(((await assets(api, ws.workspace_id))[0] as Json).name).toContain('design-sketch')
  await expectAllCommitted(page)
})

test('RP13 the notes of a to-do take pictures too: beside its table, seen again in the data page; nothing that belongs to a canvas is offered there', async ({ api, user }) => {
  const ws = await api.freeCanvas(ALICE, `rp13 ${Date.now()}`)
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'tasks', type_id: 'buckyos.table-source', schema_id: 'buckyos.todo@1', parent_id: 'free-content', order_key: 'a', name: 'Tasks', payload: { title_field_id: 'title', fields: [
      { field_id: 'title', name: 'Title', type: 'text' }, { field_id: 'status', name: 'Status', type: 'select', options: [{ option_id: 'todo', label: 'To do' }, { option_id: 'done', label: 'Done' }] },
      { field_id: 'order', name: 'Order', type: 'text', nullable: true }, { field_id: 'due', name: 'Due', type: 'date', nullable: true }, { field_id: 'done_at', name: 'Completed', type: 'datetime', nullable: true }, { field_id: 'ext', name: 'Extension', type: 'json', nullable: true }] } },
    { op: 'entity.create', entity_id: 'tl', type_id: 'buckyos.container', parent_id: 'free', order_key: 'b', placement: { x: 40, y: 40, w: 460, h: 480 }, payload: { kind: 'todo', layout: { mode: 'data' }, title: 'Week', bindings: { items: { entity_id: 'tasks' } } } },
    { op: 'table.insert_records', source_id: 'tasks', records: [{ record_id: 'a', values: { title: '订票', status: 'todo', order: 'b' } }] },
    { op: 'entity.create', entity_id: 'notes-a', type_id: 'buckyos.richtext', parent_id: 'tasks', order_key: 'n', payload: { content: { type: 'doc', content: [p('t-1', '出发前买好')] } } },
    { op: 'table.set_body', source_id: 'tasks', record_id: 'a', body_ref: { entity_id: 'notes-a' }, expect: { rev: 1 } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const page = await user(ALICE, ws.workspace_id, openCanvas)
  const details = async () => {
    const head = (await page.getByTestId('aiws-todo-head-tl').boundingBox())!
    await page.mouse.click(head.x + 200, head.y + 12)
    await expect(page.getByTestId('aiws-data-body-tl')).toHaveAttribute('data-active', 'true')
    await page.locator('[data-proj="tl~title~a"]').click({ button: 'right' })
    await page.getByTestId('aiws-ctl-menu-detail').click()
  }
  await details()
  await expect(editor(page, 'notes-a')).toHaveAttribute('contenteditable', 'true')
  await block(page, 't-1', 'notes-a').click()
  await page.keyboard.press('End')
  await page.keyboard.press('Enter')
  await page.keyboard.type('/')
  const menu = page.getByTestId('aiws-slash-menu')
  await expect(menu.getByTestId('aiws-slash-picture')).toBeVisible()
  await expect(menu.locator('[data-testid^="aiws-slash-block-"]')).toHaveCount(0)
  await page.keyboard.press('Escape')
  await page.keyboard.press('Backspace')
  await paste(page, { files: ['ticket.png'] })
  await expect.poll(() => inBackend(api, ws.workspace_id, 'notes-a')).toEqual(['出发前买好', '[图]', ''])
  const asset = (await assets(api, ws.workspace_id))[0]
  expect(asset.parent_id).toBe('free-content')
  await expectAllCommitted(page)
  await page.keyboard.press('Escape')
  await page.reload()
  await openCanvas(page, ALICE, ws.workspace_id)
  await details()
  await expect(editor(page, 'notes-a').getByTestId(`aiws-picture-${asset.entity_id}`)).toHaveAttribute('data-state', 'ready')
})

test.describe('on a phone', () => {
  test('RP14 a picture from the phone’s own files goes to the caret by touch; a tap selects it, its tools are in the bar over the keyboard', async ({ api, browser }) => {
    const ws = await guide(api, 'rp14')
    // eslint-disable-next-line @typescript-eslint/no-unused-vars -- the browser comes from the project, the rest is the phone
    const { defaultBrowserType, ...pixel } = devices['Pixel 7']
    const context = await browser.newContext(pixel)
    const page = await context.newPage()
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(String(error)))
    await openWorkspacePage(page, ALICE, ws.workspace_id)
    await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')
    await page.getByTestId('aiws-canvas-block-card').tap()
    await page.getByTestId('aiws-ctxwin').getByTestId('aiws-ctxwin-expand').tap()
    await block(page, 'g-1').tap()
    const bar = page.getByTestId('aiws-format-bar')
    await expect(bar).toBeVisible()
    await page.keyboard.press('Home')
    await page.keyboard.press('ArrowRight')
    await bar.getByTestId('aiws-near-picture').tap()
    await chooseFromDevice(page, () => page.getByTestId('aiws-picture-file').tap(), { name: 'photo.png', mimeType: 'image/png', buffer: Buffer.from(PNG, 'base64') })
    await expect.poll(() => inBackend(api, ws.workspace_id), { timeout: 20_000 }).toEqual(['甲', '[图]', '乙', '第二段'])
    const frame = editor(page).locator('.aiws-picture-frame')
    await expect(frame).toHaveAttribute('data-state', 'ready')
    await frame.tap()
    await expect(bar.getByTestId('aiws-near-picture-words')).toBeVisible()
    const [tools, status] = await Promise.all([bar.boundingBox(), page.getByTestId('aiws-status-row').boundingBox()])
    expect(tools!.y + tools!.height).toBeLessThanOrEqual(status!.y + 1)
    await expectAllCommitted(page)
    expect(errors).toEqual([])
    await context.close()
  })
})

/** The browser's selection inside one block, as text offsets. */
const selection = (page: Page, id: string) => block(page, id).evaluate((el) => {
  const at = window.getSelection()
  if (!at?.anchorNode || !at.focusNode || !el.contains(at.anchorNode) || !el.contains(at.focusNode)) return null
  const offset = (node: Node, where: number) => { const range = document.createRange(); range.setStart(el, 0); range.setEnd(node, where); return range.toString().length }
  return [offset(at.anchorNode, at.anchorOffset), offset(at.focusNode, at.focusOffset)]
})

test('RP17 one sitting: a line made a heading, a picture pasted, written on, commented, the source, the picture moved and put back, opened again', async ({ api, user }) => {
  const ws = await guide(api, 'rp17', [p('g-1', '京都第一天'), p('g-2', '清水寺早上人少'), p('g-3', '下午去岚山')])
  const page = await user(ALICE, ws.workspace_id, openCanvas)
  await write(page, 'g-1')
  await caretAt(page, 'g-1', 0)
  await page.keyboard.press('Shift+End')
  expect(await selection(page, 'g-1')).toEqual([0, 5])
  await page.getByTestId('aiws-near-block-type').click()
  await page.getByTestId('aiws-near-block-type-h2').click()
  await expect.poll(async () => (await editorDoc(page)).content[0].type).toBe('heading')
  await expect.poll(() => selection(page, 'g-1')).toEqual([0, 5])
  await expect(editor(page)).toBeFocused()

  await caretAt(page, 'g-2', 7)
  await paste(page, { files: ['temple.png'] })
  await page.keyboard.type('，出口右转')
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['京都第一天', '清水寺早上人少', '[图]', '，出口右转', '下午去岚山'])
  const made = await api.ast(ALICE, ws.workspace_id, 'guide')
  const [first] = pictures(made)
  const [asset] = await assets(api, ws.workspace_id)
  expect(first.attrs.ref.entity_id).toBe(asset.entity_id)

  await caretAt(page, 'g-2', 0)
  for (let i = 0; i < 3; i++) await page.keyboard.press('Shift+ArrowRight')
  expect(await selection(page, 'g-2')).toEqual([0, 3])
  await page.getByTestId('aiws-near-toolbar').getByTestId('aiws-near-annotate-text').click()
  await page.getByLabel('评论内容').fill('几点开门')
  await page.getByTestId('aiws-annotation-save').click()
  await expect(block(page, 'g-2').locator('.aiws-anno-range')).toHaveText('清水寺')
  await expect.poll(async () => ((await api.outline(ALICE, ws.workspace_id)) as Json[]).filter((entity) => entity.type_id === 'buckyos.annotation' && entity.target_id === 'guide').length).toBe(1)

  await write(page, 'g-3')
  await caretAt(page, 'g-3', 5)
  await page.keyboard.press('Control+/')
  const source = page.getByTestId('aiws-md-source')
  await expect(source).toBeFocused()
  expect(await source.inputValue()).toContain('## 京都第一天')
  await page.keyboard.press('Control+End')
  await page.keyboard.type('，坐小火车')
  await page.keyboard.press('Control+/')
  await expect(editor(page)).toBeFocused()
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['京都第一天', '清水寺早上人少', '[图]', '，出口右转', '下午去岚山，坐小火车'])
  expect((await api.ast(ALICE, ws.workspace_id, 'guide')).content.slice(0, 4)).toEqual(made.content.slice(0, 4))

  await editor(page).locator('figure.aiws-picture').click()
  await page.keyboard.press('Alt+ArrowDown')
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['京都第一天', '清水寺早上人少', '，出口右转', '[图]', '下午去岚山，坐小火车'])
  await page.keyboard.press('ControlOrMeta+z')
  await expect.poll(() => inBackend(api, ws.workspace_id)).toEqual(['京都第一天', '清水寺早上人少', '[图]', '，出口右转', '下午去岚山，坐小火车'])
  expect(pictures(await api.ast(ALICE, ws.workspace_id, 'guide'))).toEqual([first])
  await expectAllCommitted(page)

  const [left, kept] = [await editorDoc(page), await api.ast(ALICE, ws.workspace_id, 'guide')]
  expect(lines(left)).toEqual(lines(kept))
  await page.close()
  const again = await user(ALICE, ws.workspace_id, openCanvas)
  await write(again, 'g-2')
  await expect.poll(() => inEditor(again)).toEqual(lines(kept))
  await expect(editor(again).locator('.aiws-picture img')).toBeVisible()
  await expect(block(again, 'g-2').locator('.aiws-anno-range')).toHaveText('清水寺')
  await expect(again.getByTestId('aiws-save-summary')).toHaveAttribute('data-unsaved', '0')
  expect(await api.ast(ALICE, ws.workspace_id, 'guide')).toEqual(kept)
  expect(await assets(api, ws.workspace_id)).toHaveLength(1)
})

test('RP18 four kinds of access: a reader sees the pictures, a commenter also comments, an editor also writes, who may add files also brings pictures in', async ({ api, user }) => {
  const ws = await guide(api, 'rp18')
  const uploaded = await api.uploadAsset(ALICE, ws.workspace_id, Buffer.from(PNG, 'base64'))
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'station', type_id: 'buckyos.asset-ref', parent_id: 'free-content', order_key: 'z', payload: { object_id: uploaded.object_id, file_name: 'station.png', media_type: 'image/png', size: uploaded.size } },
    { op: 'richtext.insert_blocks', entity_id: 'guide', position: { after: 'g-1' }, blocks: [{ type: 'image', attrs: { block_id: 'pic', ref: { entity_id: 'station' }, caption: '东口' } }] },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const kinds: [string[], { comments: boolean; writes: boolean; files: boolean }][] = [
    [['read'], { comments: false, writes: false, files: false }],
    [['read', 'comment'], { comments: true, writes: false, files: false }],
    [['read', 'comment', 'update'], { comments: true, writes: true, files: false }],
    [['read', 'comment', 'update', 'append', 'structure'], { comments: true, writes: true, files: true }],
  ]
  const card = (page: Page) => page.getByTestId('aiws-canvas-block-card')
  for (const [allow, can] of kinds) {
    await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow }] })
    const was = await inBackend(api, ws.workspace_id)
    const page = await user(BOB, ws.workspace_id, openCanvas)
    await expect(card(page).locator('.aiws-picture img'), allow.join()).toBeVisible()
    await expect(card(page).locator('figcaption').first()).toHaveText('东口')
    await card(page).locator('[data-block-id="g-2"]').dblclick()
    if (!can.writes) {
      await page.keyboard.type('写不进去')
      await expect(page.locator('.ProseMirror[contenteditable="true"]')).toHaveCount(0)
      const answer = await api.commit(BOB, ws, [{ op: 'richtext.insert_blocks', entity_id: 'guide', position: { after: 'g-2' }, blocks: [p('no', '硬写')] }])
      expect(answer.status).not.toBe('accepted')
    } else {
      await expect(editor(page)).toBeFocused()
      await caretAt(page, 'g-2', 3)
      await page.keyboard.type(can.files ? '丁' : '丙')
      await expectAllCommitted(page)
      await paste(page, { files: ['bob.png'] })
      if (can.files) await expect.poll(async () => (await assets(api, ws.workspace_id)).length).toBe(2)
      else await expect(page.getByText('不能往它所在的文件夹里添加文件').first()).toBeVisible()
      await expect(waiting(page)).toHaveCount(0)
      await expectAllCommitted(page)
    }
    const commented = await api.commit(BOB, ws, [{ op: 'entity.create', entity_id: `said-${allow.length}`, type_id: 'buckyos.annotation', parent_id: 'free-content', order_key: `s${allow.length}`, payload: { kind: 'note', body: '看过了', target: { entity_id: 'guide' } } }])
    expect(commented.status === 'accepted', `${allow.join()} ${JSON.stringify(commented)}`).toBe(can.comments)
    if (!can.writes) expect(await inBackend(api, ws.workspace_id)).toEqual(was)
    await page.close()
  }
  const doc = await api.ast(ALICE, ws.workspace_id, 'guide')
  expect(lines(doc)).toEqual(['甲乙', '[图]', '第二段丁', '[图]', '丙'])
})

test('RP15 printed: a picture stays on one page with its caption, one taller than a page is drawn smaller; nothing is cut or printed twice', async ({ page, api }, testInfo) => {
  const ws = await api.freeCanvas(ALICE, `rp15 ${Date.now()}`)
  const wide = await api.uploadAsset(ALICE, ws.workspace_id, png(400, 200))
  const tall = await api.uploadAsset(ALICE, ws.workspace_id, png(200, 900))
  const asset = (id: string, file: Json) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.asset-ref', parent_id: 'page-content', order_key: id, payload: { object_id: file.object_id, file_name: `${id}.png`, media_type: 'image/png', size: file.size } })
  const picture = (id: string, entity: string, caption: string) => ({ type: 'image', attrs: { block_id: id, ref: { entity_id: entity }, width: 100, caption } })
  const long = '一段说明文字，写得长一些，好让它占满几行。'.repeat(6)
  const content = [
    ...Array.from({ length: 30 }, (_, i) => [p(`t-${i}`, `${i} ${long}`), ...(i % 3 === 2 ? [picture(`w-${i}`, 'wide', `第 ${i} 段下面的图注`)] : [])]).flat(),
    picture('tall-1', 'tall', '很高的一张图'), p('end', '最后一段'),
  ]
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'p', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: '攻略' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'p', payload: { kind: 'surface', layout: { mode: 'flow' }, title: '攻略', content_folder_id: 'page-content' } },
    asset('wide', wide), asset('tall', tall),
    { op: 'entity.create', entity_id: 'body', type_id: 'buckyos.richtext', parent_id: 'page-content', order_key: 'z', payload: { content: { type: 'doc', content } } },
    { op: 'entity.create', entity_id: 'body-cell', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'a', payload: { view: { type: 'richtext' }, source_ref: { entity_id: 'body' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await page.goto('about:blank')
  const printed = await renderPackage(page, api, ws.workspace_id, 'page', testInfo)
  // every part of the text on a page is the whole text behind a window: what a page shows is what lies inside its window
  const shown = await printed.evaluate(() => [...document.querySelectorAll('.aiws-print-frag')].flatMap((frag, index) => {
    const pane = frag.getBoundingClientRect()
    return [...frag.querySelectorAll('.aiws-picture')].map((figure) => {
      const box = figure.getBoundingClientRect()
      const image = figure.querySelector('img')
      const visible = Math.min(box.bottom, pane.bottom) - Math.max(box.top, pane.top)
      return { id: figure.getAttribute('data-block-id'), index, whole: visible >= box.height - 1, some: visible > 1, caption: figure.querySelector('figcaption')?.textContent ?? '',
        ratio: image ? image.getBoundingClientRect().width / image.getBoundingClientRect().height : 0, loaded: (image?.naturalWidth ?? 0) > 0,
        width: box.width / frag.getBoundingClientRect().width }
    })
  }).filter((entry) => entry.some))
  expect(new Set(shown.map((entry) => entry.index)).size).toBeGreaterThan(2)
  expect(shown.map((entry) => entry.id)).toEqual([...Array.from({ length: 10 }, (_, i) => `w-${i * 3 + 2}`), 'tall-1'])
  expect(shown.filter((entry) => !entry.whole)).toEqual([])
  for (const entry of shown) {
    expect(entry.loaded).toBe(true)
    expect(entry.caption).not.toBe('')
    expect(entry.ratio).toBeCloseTo(entry.id === 'tall-1' ? 200 / 900 : 2, 1)
  }
  expect(shown.at(-1)!.width).toBeLessThan(0.99)
  await printed.close()
})
