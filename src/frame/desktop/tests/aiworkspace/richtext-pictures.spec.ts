/* Pictures between the paragraphs of a rich text (notepads/aiws-document-block-todo.md §6): every way in leads to the
 * same placeholder → upload → picture, typing goes on meanwhile, the asset and the reference to it are one Commit. */

import type { BrowserContext, Page, Route } from '@playwright/test'
import type {} from '../../src/app/aiworkspace/api/testHooks'
import { expect, expectAllCommitted, openCanvas, openWorkspace, test as base, type Api } from './fixtures'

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
