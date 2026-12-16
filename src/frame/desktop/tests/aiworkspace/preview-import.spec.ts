/* "Import to AI Workspace…" (notepads/aiws-import-quick-entry-todo.md, T9): every entry opens the handover panel where
 * the user is; the panel asks for the workspace, then the canvas (or makes either); the Desktop's AI Workspace window
 * then goes to that canvas — switching canvas in the workspace it shows, leaving another one, or opening — and the
 * canvas takes the files as dropped ones: a PDF asks, a Markdown outline becomes a mind map, other files are file
 * Blocks. Against the real backend; the Desktop shell is the mock runtime, its Files the mock Zone files. Screenshots
 * go to test-results/aiworkspace-preview-import/. */

import type { Locator, Page } from '@playwright/test'
import { backToList, openCanvas, workspaceWindow, test, expect, type Api } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'
const SHOTS = 'test-results/aiworkspace-preview-import'
/** A zip holding one text file: a DOCX's container without Office parts. */
const DOCX_PLACEHOLDER = 'UEsDBBQAAAAAAOWAeV0IDrw8FgAAABYAAAAPAAAAcGxhY2Vob2xkZXIudHh0bm90IGFuIG9mZmljZSBkb2N1bWVudFBLAQIUAxQAAAAAAOWAeV0IDrw8FgAAABYAAAAPAAAAAAAAAAAAAACAAQAAAABwbGFjZWhvbGRlci50eHRQSwUGAAAAAAEAAQA9AAAAQwAAAAAA'

type Ws = { workspace_id: string; epoch: string }
type Entity = { entity_id: string; deleted?: boolean; parent_id?: string; kind?: string; type_id?: string; title?: string; name?: string }

function canvasOps(id: string, title: string, key: string) {
  return [
    { op: 'entity.create', entity_id: `${id}-content`, type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: key, payload: { kind: 'folder', title, system: 'surface_content', surface_id: id } },
    { op: 'entity.create', entity_id: id, type_id: 'buckyos.container', parent_id: 'surfaces', order_key: key, payload: { kind: 'surface', layout: { mode: 'free' }, title, content_folder_id: `${id}-content` } },
  ]
}

/** A workspace of `token` with free canvases (`[id, title]`). */
async function canvasWorkspace(api: Api, title: string, canvases: [string, string][] = [['sf-p', '画布']], token = ALICE): Promise<Ws> {
  const ws = await api.rpc(token, 'ws.create', { title }) as Ws
  const made = await api.commit(token, ws, canvases.flatMap(([id, name], index) => canvasOps(id, name, String.fromCharCode(105 + index))))
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return ws
}

const live = async (api: Api, ws: Ws | string) => (await api.outline(ALICE, typeof ws === 'string' ? ws : ws.workspace_id) as Entity[]).filter((e) => !e.deleted)
/** What a canvas holds: what is placed on it and the data of its content folder. */
const onCanvas = async (api: Api, ws: Ws | string, surfaceId: string) => (await live(api, ws)).filter((e) => e.parent_id === surfaceId || e.parent_id === `${surfaceId}-content`)

/** The AI Workspace window out of the way (it is maximised over the desktop icons); the import brings it back. */
async function minimizeWorkspaceWindow(page: Page) {
  const windows = page.locator('[data-testid^="window-aiws-"]:visible, [data-testid="window-aiworkspace"]:visible')
  for (const win of (await windows.all()).reverse()) {
    await win.getByRole('button', { name: /^(Minimize|最小化)$/ }).dispatchEvent('click')
  }
}

/** The mock Files window in Documents. */
async function filesInDocuments(page: Page): Promise<Locator> {
  await minimizeWorkspaceWindow(page)
  const preview = page.getByTestId('window-preview')
  if (await preview.isVisible()) await preview.getByRole('button', { name: /^(Minimize|最小化)$/ }).click()
  const files = page.getByTestId('window-files')
  if (!await files.isVisible()) await page.getByTestId('desktop-app-files').click()
  await expect(files).toBeVisible()
  const marker = files.getByRole('cell', { name: /^Friend Contract Draft\.pdf/ }).first()
  const documents = files.getByRole('cell', { name: /^Documents/ }).first()
  await expect(marker.or(documents).first()).toBeVisible()
  if (await documents.isVisible()) await documents.dblclick()
  await expect(marker).toBeVisible()
  return files
}

/** A file of Documents opened in the Preview App. */
async function openInPreview(page: Page, name: RegExp): Promise<Locator> {
  const files = await filesInDocuments(page)
  await files.getByRole('cell', { name }).first().dblclick()
  const preview = page.getByTestId('window-preview').getByTestId('content-preview')
  await expect(preview).toHaveAttribute('data-status', /ready|error/, { timeout: 20_000 })
  return preview
}

/** Preview's More → Import to AI Workspace…. */
async function importFromPreviewMore(page: Page, name: RegExp) {
  const preview = await openInPreview(page, name)
  await preview.hover()
  await page.getByTestId('window-preview').getByTestId('content-preview-more').click()
  await page.getByTestId('content-preview-menu-import-aiws').click()
}

/** Preview's Open with… sheet. */
async function openWithFromPreview(page: Page, name: RegExp): Promise<Locator> {
  const preview = await openInPreview(page, name)
  await preview.hover()
  const more = page.getByTestId('window-preview').getByTestId('content-preview-open-with')
  if (await more.isVisible()) await more.click()
  else {
    await page.getByTestId('window-preview').getByTestId('content-preview-more').click()
    await page.getByTestId('content-preview-menu-open-with').click()
  }
  const sheet = page.getByTestId('preview-open-with')
  await expect(sheet).toBeVisible()
  return sheet
}

const panelOf = (page: Page) => page.getByTestId('aiws-handover')

/** The mock Zone's Kyoto Trip Plan.md as an outline (a heading and its points): a Markdown outline becomes a mind map,
 * as when it is dropped. */
async function kyotoAsOutline(page: Page) {
  const text = '# Kyoto\n\n## Day 1\n\n- Fushimi Inari\n- Gion\n\n## Day 2\n\n- Arashiyama\n'
  await page.evaluate((markdown) => {
    const base64 = btoa(String.fromCharCode(...new TextEncoder().encode(markdown)))
    ;(window as { __mockZoneFiles?: { put(path: string, base64: string, mime?: string): void } }).__mockZoneFiles?.put('/home/Documents/Kyoto Trip Plan.md', base64, 'text/markdown')
  }, text)
}

/** In the panel: the workspace, then (unless the default is wanted) the canvas, then Import. */
async function chooseCanvas(page: Page, workspaceId: string, surfaceId?: string) {
  const panel = panelOf(page)
  await expect(panel).toBeVisible({ timeout: 20_000 })
  await expect(panel).toHaveAttribute('data-step', 'workspace')
  await expect(panel.getByTestId('aiws-handover-loading')).toHaveCount(0, { timeout: 20_000 })
  const row = panel.getByTestId(`aiws-handover-ws-${workspaceId}`).first()
  if (!(await row.isVisible())) await panel.getByTestId('aiws-handover-show-all').click()
  await row.click()
  await expect(panel).toHaveAttribute('data-step', 'canvas')
  if (surfaceId) await panel.getByTestId(`aiws-handover-canvas-${surfaceId}`).click()
  await expect(panel.locator('[data-selected="true"]')).toHaveCount(1, { timeout: 20_000 })
  await panel.getByTestId('aiws-handover-import').click()
  await expect(panel).toHaveCount(0, { timeout: 30_000 })
}

/** The canvas the AI Workspace window shows. */
async function expectShown(page: Page, workspaceId: string, surfaceId: string) {
  const workspace = workspaceWindow(page, workspaceId).getByTestId('aiws-workspace')
  await expect(workspace).toHaveAttribute('data-workspace-id', workspaceId, { timeout: 30_000 })
  await expect(workspace.locator(`[data-testid="aiws-canvas"][data-surface-id="${surfaceId}"], [data-testid="aiws-flow"][data-surface-id="${surfaceId}"]`).first()).toBeVisible({ timeout: 30_000 })
}

test('PV-01 a PDF from Open with…: the panel, the canvas, the ask step, the workspace', async ({ page, api }) => {
  const ws = await canvasWorkspace(api, 'Preview 导入', [['sf-p', '画布'], ['sf-q', '第二张']])
  await openCanvas(page, ALICE, ws.workspace_id)
  const sheet = await openWithFromPreview(page, /^Friend Contract Draft\.pdf/)
  await page.screenshot({ path: `${SHOTS}/pv01-open-with.png` })
  await sheet.getByTestId('preview-open-with-import-aiws').click()
  await expect(sheet).toBeHidden()
  // the panel over Preview: the workspace shown is marked, its canvases follow, the one last open chosen
  const panel = panelOf(page)
  await expect(panel).toBeVisible()
  await expect(panel.getByTestId('aiws-handover-subject')).toHaveText('Friend Contract Draft.pdf')
  await expect(panel.getByTestId(`aiws-handover-ws-${ws.workspace_id}`).first()).toBeVisible({ timeout: 20_000 })
  await page.screenshot({ path: `${SHOTS}/pv01-panel-workspaces.png` })
  await panel.getByTestId(`aiws-handover-ws-${ws.workspace_id}`).first().click()
  await expect(panel.getByTestId('aiws-handover-canvas-sf-p')).toHaveAttribute('data-selected', 'true')
  await page.screenshot({ path: `${SHOTS}/pv01-panel-canvases.png` })
  await panel.getByTestId('aiws-handover-canvas-sf-q').click()
  await panel.getByTestId('aiws-handover-import').click()
  // the window switches to that canvas, which asks as for a dropped PDF
  await expect(page.getByTestId('aiws-pdf-ask')).toBeVisible({ timeout: 30_000 })
  await expectShown(page, ws.workspace_id, 'sf-q')
  await page.screenshot({ path: `${SHOTS}/pv01-ask.png` })
  await page.getByTestId('aiws-pdf-ask-file').click()
  await expect.poll(async () => JSON.stringify(await onCanvas(api, ws, 'sf-q')), { timeout: 30_000 }).toContain('Friend Contract Draft.pdf')
  expect(await onCanvas(api, ws, 'sf-p')).toHaveLength(0)
})

test('PV-02 Markdown becomes a mind map; a DOCX shown converted goes over as the DOCX', async ({ page, api }) => {
  const ws = await canvasWorkspace(api, 'Preview 导入 Office')
  await openCanvas(page, ALICE, ws.workspace_id)
  await kyotoAsOutline(page)

  // a Markdown outline: offered now (any format), it lands as a mind map
  await importFromPreviewMore(page, /^Kyoto Trip Plan\.md/)
  await chooseCanvas(page, ws.workspace_id)
  await expect.poll(async () => (await onCanvas(api, ws, 'sf-p')).length, { timeout: 30_000 }).toBeGreaterThan(0)
  const outline = JSON.stringify(await live(api, ws))
  expect(outline).toMatch(/mindmap/i)

  // what goes over is the original, by its Zone path, read in AI Workspace — never the page Preview showed
  await page.evaluate((zip) => (window as { __mockZoneFiles?: { put(path: string, base64: string, mime?: string): void } }).__mockZoneFiles?.put('/home/Documents/2026 Q1 Review.docx', zip), DOCX_PLACEHOLDER)
  const docx = await openWithFromPreview(page, /^2026 Q1 Review\.docx/)
  await docx.getByTestId('preview-open-with-import-aiws').click()
  await chooseCanvas(page, ws.workspace_id)
  await expect.poll(async () => JSON.stringify(await live(api, ws)), { timeout: 30_000 }).toContain('2026 Q1 Review.docx')
  const stored = JSON.stringify(await live(api, ws))
  expect(stored).toMatch(/"media_type":"(application\/zip|application\/vnd\.openxmlformats-officedocument\.wordprocessingml\.document)","meta_rev":\d+,"name":"2026 Q1 Review\.docx"/)
  expect(stored).not.toContain('text/html')
})

test('HO-01 the panel: cancelling hands nothing over; a read-only canvas says why; a new canvas; a new workspace', async ({ page, api }) => {
  const mine = await canvasWorkspace(api, 'Handover 面板')
  // Bob's workspace, Alice may add to one canvas of it but only view the other
  const shared = await canvasWorkspace(api, 'Handover 共享', [['rw', 'Writable'], ['ro', 'Read only']], BOB)
  expect((await api.rpc(BOB, 'acl.set', { workspace_id: shared.workspace_id, changes: [
    { subject: 'alice', allow: ['read', 'append', 'update', 'structure'] },
    { subject: 'alice', resource: 'ro', deny: ['append', 'update', 'structure'] },
  ] })).ok).not.toBe(false)
  await openCanvas(page, ALICE, mine.workspace_id)
  await kyotoAsOutline(page)

  // cancel: nothing read, nothing handed over, the window stays where it was
  await importFromPreviewMore(page, /^Friend Contract Draft\.pdf/)
  await expect(panelOf(page)).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(panelOf(page)).toHaveCount(0)
  await page.waitForTimeout(500)
  expect(await onCanvas(api, mine, 'sf-p')).toHaveLength(0)

  // read-only canvas: shown, not chosen, with its reason
  await importFromPreviewMore(page, /^Friend Contract Draft\.pdf/)
  const panel = panelOf(page)
  await expect(panel.getByTestId('aiws-handover-loading')).toHaveCount(0, { timeout: 20_000 })
  if (!(await panel.getByTestId(`aiws-handover-ws-${shared.workspace_id}`).first().isVisible())) await panel.getByTestId('aiws-handover-show-all').click()
  await panel.getByTestId(`aiws-handover-ws-${shared.workspace_id}`).first().click()
  const ro = panel.getByTestId('aiws-handover-canvas-ro')
  await expect(ro).toHaveAttribute('data-addable', 'false')
  await expect(ro).toContainText(/not add to it|不能往里添加/)
  await ro.click({ force: true })
  await expect(ro).toHaveAttribute('data-selected', 'false')
  await expect(panel.getByTestId('aiws-handover-canvas-rw')).toHaveAttribute('data-selected', 'true')
  await page.screenshot({ path: `${SHOTS}/ho01-read-only.png` })
  // back to the list, then a new canvas in Alice's workspace
  await panel.getByTestId('aiws-handover-back').click()
  await panel.getByTestId(`aiws-handover-ws-${mine.workspace_id}`).first().click()
  await panel.getByTestId('aiws-handover-new-canvas').click()
  await panel.getByTestId('aiws-handover-new-canvas-title').fill('导入的合同')
  await page.screenshot({ path: `${SHOTS}/ho01-new-canvas.png` })
  await panel.getByTestId('aiws-handover-import').click()
  await expect(page.getByTestId('aiws-pdf-ask')).toBeVisible({ timeout: 30_000 })
  await page.getByTestId('aiws-pdf-ask-file').click()
  await expect.poll(async () => {
    const all = await live(api, mine)
    const made = all.find((e) => e.kind === 'surface' && e.title === '导入的合同')
    return made ? JSON.stringify(all.filter((e) => e.parent_id === (made as { content_folder_id?: string }).content_folder_id)) : ''
  }, { timeout: 30_000 }).toContain('Friend Contract Draft.pdf')

  // a new workspace, named after the file, with a canvas of its own
  await importFromPreviewMore(page, /^Kyoto Trip Plan\.md/)
  await expect(panel.getByTestId('aiws-handover-loading')).toHaveCount(0, { timeout: 20_000 })
  await panel.getByTestId('aiws-handover-new-workspace').click()
  await expect(panel.getByTestId('aiws-handover-new-workspace-title')).toHaveValue('Kyoto Trip Plan')
  await panel.getByTestId('aiws-handover-create-import').click()
  await expect(panel).toHaveCount(0, { timeout: 30_000 })
  const workspace = page.locator(`[data-testid="aiws-workspace"]:not([data-workspace-id="${mine.workspace_id}"])`)
  await expect(workspace).toBeVisible({ timeout: 30_000 })
  const created = await workspace.getAttribute('data-workspace-id')
  expect(created).toBeTruthy()
  const info = await api.rpc(ALICE, 'ws.get_info', { workspace_id: created! }) as { title: string }
  expect(info.title).toBe('Kyoto Trip Plan')
  await expect.poll(async () => JSON.stringify(await live(api, created!)), { timeout: 30_000 }).toMatch(/mindmap/i)
})

test('HO-02 an import opens B independently and another import reuses A', async ({ page, api }) => {
  const first = await canvasWorkspace(api, 'Reuse A')
  const second = await canvasWorkspace(api, 'Reuse B', [['sf-b', 'B 画布']])
  await openCanvas(page, ALICE, first.workspace_id)

  const a = workspaceWindow(page, first.workspace_id)
  const b = workspaceWindow(page, second.workspace_id)
  const firstId = await a.getAttribute('data-window-id')
  await a.evaluate(el => { (el as HTMLElement).dataset.marker = 'same-A' })
  await importFromPreviewMore(page, /^Kyoto Trip Plan\.md/)
  await chooseCanvas(page, second.workspace_id)
  await expectShown(page, second.workspace_id, 'sf-b')
  await expect.poll(async () => (await onCanvas(api, second, 'sf-b')).length, { timeout: 30_000 }).toBeGreaterThan(0)
  await expect(page.getByTestId('aiws-workspace')).toHaveCount(2)
  expect(await b.getAttribute('data-window-id')).not.toBe(firstId)
  await expect(a.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', first.workspace_id)
  expect(await onCanvas(api, first, 'sf-p')).toHaveLength(0)
  await b.getByRole('button', { name: /^(Close|关闭)$/ }).click()
  await expect(b).toHaveCount(0)
  await importFromPreviewMore(page, /^Kyoto Trip Plan\.md/)
  await chooseCanvas(page, first.workspace_id)
  await expectShown(page, first.workspace_id, 'sf-p')
  await expect(a).toHaveAttribute('data-marker', 'same-A')
  await expect(page.getByTestId('aiws-workspace')).toHaveCount(1)
  await expect.poll(async () => (await onCanvas(api, first, 'sf-p')).length, { timeout: 30_000 }).toBeGreaterThan(0)
  await page.screenshot({ path: `${SHOTS}/ho02-reopened.png` })
})

test('HO-03 Files: several files selected are imported at once, one panel', async ({ page, api }) => {
  const ws = await canvasWorkspace(api, 'Files 多选')
  await openCanvas(page, ALICE, ws.workspace_id)
  const files = await filesInDocuments(page)
  await files.getByRole('cell', { name: /^Kyoto Trip Plan\.md/ }).first().click()
  await files.getByRole('cell', { name: /^Friend Contract Draft\.pdf/ }).first().click({ modifiers: ['ControlOrMeta'] })
  await files.getByRole('cell', { name: /^Friend Contract Draft\.pdf/ }).first().click({ button: 'right', modifiers: ['ControlOrMeta'] })
  const item = page.getByRole('menuitem', { name: /Import to AI Workspace…|导入到 AI 工作区…/ })
  await expect(item).toBeVisible()
  await page.screenshot({ path: `${SHOTS}/ho03-files-menu.png` })
  await item.click()
  await expect(panelOf(page).getByTestId('aiws-handover-subject')).toContainText(/and 1 more|等 1 个/)
  await chooseCanvas(page, ws.workspace_id)
  // several files: no ask step; both go onto the canvas, one after the other
  await expect.poll(async () => (await onCanvas(api, ws, 'sf-p')).length, { timeout: 30_000 }).toBeGreaterThanOrEqual(2)
  await expect.poll(async () => JSON.stringify(await live(api, ws)), { timeout: 30_000 }).toContain('Friend Contract Draft.pdf')
})

test('HO-04 a chat attachment is read where it was received and imported', async ({ page, api }) => {
  const ws = await canvasWorkspace(api, 'Chat 导入')
  await openCanvas(page, ALICE, ws.workspace_id)
  await minimizeWorkspaceWindow(page)
  await page.getByTestId('desktop-app-messagehub').click()
  const hub = page.getByTestId('window-messagehub')
  await expect(hub).toBeVisible()
  await hub.getByRole('button', { name: /^Alice Chen .*brief for Friday/ }).click()
  const message = hub.getByTestId('conversation-history').getByTestId('attachment-file').filter({ hasText: 'design-brief.pdf' }).first()
  await expect(message).toBeVisible({ timeout: 20_000 })
  const row = message.locator('xpath=ancestor::*[@data-message-id][1]')
  await row.hover()
  await row.getByTestId('message-actions').click()
  await page.getByTestId('message-import-aiws').click()
  await chooseCanvas(page, ws.workspace_id)
  await expect(page.getByTestId('aiws-pdf-ask')).toBeVisible({ timeout: 30_000 })
  await page.getByTestId('aiws-pdf-ask-file').click()
  await expect.poll(async () => JSON.stringify(await onCanvas(api, ws, 'sf-p')), { timeout: 30_000 }).toContain('design-brief.pdf')
})

test('HO-05 on a phone the panel is a bottom sheet', async ({ page, api }) => {
  const ws = await canvasWorkspace(api, 'Phone 导入')
  await openCanvas(page, ALICE, ws.workspace_id)
  await backToList(page)
  await page.setViewportSize({ width: 390, height: 844 })
  await page.reload({ waitUntil: 'networkidle' })
  await page.getByTestId('desktop-app-files').click()
  const documents = page.getByText(/^Documents$/).first()
  await expect(documents).toBeVisible({ timeout: 20_000 })
  await documents.click()
  await page.getByText(/^Kyoto Trip Plan\.md$/).first().click()
  const preview = page.getByTestId('content-preview')
  await expect(preview).toHaveAttribute('data-status', /ready|error/, { timeout: 20_000 })
  await preview.click()
  await page.getByTestId('content-preview-more').click()
  await page.getByTestId('content-preview-menu-import-aiws').click()
  const sheet = panelOf(page).getByRole('dialog')
  await expect(sheet).toBeVisible()
  const box = await sheet.boundingBox()
  expect(box).not.toBeNull()
  expect(Math.round(box!.y + box!.height)).toBeGreaterThanOrEqual(840)
  expect(Math.round(box!.width)).toBeGreaterThanOrEqual(388)
  await page.screenshot({ path: `${SHOTS}/ho05-phone-sheet.png` })
})
