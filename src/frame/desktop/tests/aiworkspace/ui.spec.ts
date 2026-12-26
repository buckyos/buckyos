/* UI improvement §14 (UI-P01…P13): what opens and when, the floating layout, the main toolbar (name,
 * icon, Surfaces, New), insertion and one-shot placement, tools and view navigation, the object
 * clipboard, sub-modes, the collaboration / share / AI entries and keyboard behaviour. Persistence and
 * commit counts are asserted through kRPC and the dev-override hooks, not only through the DOM. */

import type { Page } from '@playwright/test'
import { MOCK_DESKTOP_FOLDER_KEY, openFromAllApps } from '../e2e/fixtures/desktop'
import { asUser, blockCenter, closePermissions, closeWorkspace, expect, hooks, mainMenu, openCanvas, openPermissions, openWorkspacePage, setCanvasMode, showAllWorkspaces, test, wishCard, workspaceWindow, workspaceOrigin, workspacePage, type Api } from './fixtures'

// eslint-disable-next-line @typescript-eslint/no-explicit-any -- RPC results
type Json = any
const ALICE = 'tok-alice'
const BOB = 'tok-bob'

/** A workspace with one empty free Surface `sf-p` (content folder `sf-p-content`). */
async function blankCanvas(api: Api, title: string) {
  const ws = await api.rpc(ALICE, 'ws.create', { title })
  const r = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'sf-p-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', name: '空白', payload: { kind: 'folder', title: '空白', system: 'surface_content', surface_id: 'sf-p' } },
    { op: 'entity.create', entity_id: 'sf-p', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', name: '空白', payload: { kind: 'surface', layout: { mode: 'free' }, title: '空白', content_folder_id: 'sf-p-content' } },
  ])
  expect(r.status).toBe('accepted')
  return { workspace_id: ws.workspace_id as string, epoch: ws.epoch as string }
}

/** Screen point of a world point on the canvas (the camera transform of the world layer). */
async function screenOf(page: Page, world: { x: number; y: number }) {
  const box = (await page.getByTestId('aiws-canvas').boundingBox())!
  const m = await page.getByTestId('aiws-world').evaluate((el) => new DOMMatrix(getComputedStyle(el).transform))
  return { x: box.x + m.e + world.x * m.a, y: box.y + m.f + world.y * m.d }
}

async function cells(api: Api, workspaceId: string, parentId: string) {
  return (await api.outline(ALICE, workspaceId)).filter((e: { type_id: string; parent_id: string }) => e.type_id === 'buckyos.cell' && e.parent_id === parentId)
}

function overlap(a: { x: number; y: number; width: number; height: number }, b: { x: number; y: number; width: number; height: number }) {
  return a.x < b.x + b.width && a.x + a.width > b.x && a.y < b.y + b.height && a.y + a.height > b.y
}

function pathOf(page: Page) {
  const url = new URL(page.url())
  return url.pathname + url.search
}

test('UI-P01 a normal start reopens the last workspace and Surface; a link wins over it; gone or forbidden targets fall back', async ({ page, api, browser }) => {
  const a = await api.demo(ALICE, 'quarterly', `p01a ${Date.now()}`)
  const b = await api.demo(ALICE, 'quarterly', `p01b ${Date.now()}`)
  await openCanvas(page, ALICE, a.workspace_id)
  await page.getByTestId('aiws-surface-switch').click()
  await page.getByTestId('aiws-surface-item-sf-detail').getByRole('menuitem').click()
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'sf-detail')
  // a reload restores the workspace and its Surface without going through the list
  await page.reload()
  await page.getByTestId('desktop-app-aiworkspace').click()
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', a.workspace_id, { timeout: 30_000 })
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'sf-detail')
  // closing goes back to the list and pauses the restore for this app session
  await closeWorkspace(page)
  await expect(page.getByTestId('aiws-list')).toBeVisible()
  // an access link opens its own workspace and Surface on the workspace's own origin (T4-8); the target leaves the address
  await openWorkspacePage(page, ALICE, b.workspace_id, 'sf-detail')
  await expect(page.getByTestId('aiws-tab').getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', b.workspace_id)
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'sf-detail')
  await expect.poll(() => pathOf(page)).toBe('/w/s')
  expect(new URL(page.url()).origin).toBe(workspaceOrigin(b.workspace_id))
  // a link to a Surface that is gone: the first readable Surface, and it says so
  await page.goto(workspacePage(a.workspace_id, 'sf-gone'))
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', a.workspace_id, { timeout: 30_000 })
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '链接指向的画布' })).toBeVisible()
  // another identity: no access to the link's workspace, nothing of alice's recent state; the list stays usable
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 } })
  const bob = await context.newPage()
  await asUser(bob, BOB)
  await bob.goto(workspacePage(a.workspace_id))
  await expect(bob.getByTestId('aiws-open-error')).toContainText('不存在，或你没有访问权限', { timeout: 30_000 })
  await expect(bob.getByTestId('aiws-list')).toBeVisible()
  expect(await bob.evaluate(() => window.localStorage.getItem('aiworkspace.recent') ?? '')).not.toContain('|bob')
  await context.close()
})

test('UI-P02 three floating toolbars and the bottom-right status area, no navigation there; nothing overlaps from wide to narrow; hit testing matches', async ({ page, api }) => {
  const ws = await api.demo(ALICE, 'quarterly', `p02 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await expect(page.getByTestId('aiws-canvas-tools')).toHaveCount(0)
  for (const width of [0, 1024, 768, 390]) {
    if (width) await workspaceWindow(page, ws.workspace_id).getByTestId('aiws-root').evaluate((root, w) => { root.style.width = `${w}px`; root.style.flex = 'none' }, width)
    await page.waitForTimeout(400)
    await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-size', width === 0 || width >= 1100 ? 'wide' : width >= 760 ? 'medium' : 'narrow')
    const ids = ['aiws-main-toolbar', 'aiws-view-toolbar', 'aiws-object-toolbar', 'aiws-status-row']
    const boxes = await Promise.all(ids.map(async (id) => (await page.getByTestId(id).boundingBox())!))
    for (let i = 0; i < boxes.length; i++) for (let j = i + 1; j < boxes.length; j++) expect(overlap(boxes[i], boxes[j]), `${ids[i]} × ${ids[j]} at ${width}`).toBe(false)
    // the status area is the bottom-right corner of the work area
    const area = (await page.getByTestId('aiws-canvas').boundingBox())!
    const status = boxes[3]
    expect(area.x + area.width - (status.x + status.width)).toBeLessThan(20)
    expect(area.y + area.height - (status.y + status.height)).toBeLessThan(20)
    await mainMenu(page, 'aiws-menu-collab', 'aiws-menu-annotate')
    await expect(page.getByTestId('aiws-side-panel')).toBeVisible()
    await expect(page.getByTestId('aiws-side-panel')).toHaveClass(width === 0 || width >= 1100 ? /aiws-side(?! is-drawer)/ : /is-drawer/)
    await page.keyboard.press('Escape')
    await page.getByTestId('aiws-side-close').click()
    await expect(page.getByTestId('aiws-side-panel')).toHaveCount(0)
  }
  // a click on a Block selects that Block: the effective viewport and the hit coordinates agree (in this narrow window
  // the zoom control is in the collaboration zone's "more", so fit through the main menu)
  await mainMenu(page, 'aiws-menu-view', 'aiws-menu-fit-all')
  const target = await page.getByTestId('aiws-canvas-block-blk-kpi').boundingBox()
  await page.mouse.click(target!.x + target!.width / 2, target!.y + target!.height / 2)
  await expect(page.getByTestId('aiws-selection-blk-kpi')).toBeVisible()
})

test('the collaboration toolbar adds a sticky note with one click, even with a block selected', async ({ page, api }) => {
  const ws = await api.demo(ALICE, 'quarterly', `toolbar note ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await page.getByTestId('aiws-canvas-block-blk-kpi').click()
  await expect(page.getByTestId('aiws-selection-blk-kpi')).toBeVisible()
  const addNote = page.getByTestId('aiws-annotate-start')
  await expect(addNote).toHaveAccessibleName('添加便签')
  await expect(addNote).toHaveAttribute('data-icon', 'note')
  await expect(addNote).toHaveAttribute('title', '添加便签')
  const notes = async () => (await cells(api, ws.workspace_id, 'sf-analysis')).filter((cell: { view_type: string }) => cell.view_type === 'note')
  const before = await notes()
  await addNote.click()
  await expect(page.getByLabel('便签内容')).toBeFocused()
  await expect(page.getByTestId('aiws-annotate-start-list')).toHaveCount(0)
  await expect(page.getByTestId('aiws-side-panel')).toHaveCount(0)
  expect(await notes()).toHaveLength(before.length + 1)
})

test('UI-P03 rename in place: Enter one commit, Esc none, a concurrent rename keeps my input; the preset icon is shared', async ({ page, api, browser }) => {
  const ws = await blankCanvas(api, `p03 ${Date.now()}`)
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read'] }] })
  await openCanvas(page, ALICE, ws.workspace_id)
  const head = await api.headSeq(ALICE, ws.workspace_id)
  // Esc: nothing is written, the blur that follows saves nothing
  await page.getByTestId('aiws-surface-name').click()
  await page.getByTestId('aiws-surface-name-input').fill('不要保存')
  await page.keyboard.press('Escape')
  await page.waitForTimeout(400)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head)
  await expect(page.getByTestId('aiws-surface-name')).toHaveText('空白')
  // Enter: one commit, title and name together
  await page.getByTestId('aiws-surface-name').click()
  await page.getByTestId('aiws-surface-name-input').fill('季度复盘')
  await page.keyboard.press('Enter')
  await expect.poll(async () => (await api.read(ALICE, ws.workspace_id, 'sf-p')).name).toBe('季度复盘')
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head + 1)
  expect((await api.read(ALICE, ws.workspace_id, 'sf-p')).content.payload.title).toBe('季度复盘')
  // an empty name restores the old one
  await page.getByTestId('aiws-surface-name').click()
  await page.getByTestId('aiws-surface-name-input').fill('  ')
  await page.keyboard.press('Enter')
  await expect(page.getByTestId('aiws-surface-name')).toHaveText('季度复盘')
  // someone renames while I edit: my input stays and the refusal is explained
  await page.getByTestId('aiws-surface-name').click()
  await page.getByTestId('aiws-surface-name-input').fill('我的名字')
  const read = await api.read(ALICE, ws.workspace_id, 'sf-p')
  expect((await api.commit(ALICE, ws, [
    { op: 'entity.set_keys', entity_id: 'sf-p', keys: [{ key: 'title', value: '别人的名字', expect: { rev: read.content.key_revs.title } }] },
    { op: 'entity.rename', entity_id: 'sf-p', name: '别人的名字', expect: { rev: read.meta_rev } },
  ])).status).toBe('accepted')
  await page.keyboard.press('Enter')
  await expect(page.getByTestId('aiws-surface-name-error')).toContainText('其他人刚改过')
  await expect(page.getByTestId('aiws-surface-name-input')).toHaveValue('我的名字')
  expect((await api.read(ALICE, ws.workspace_id, 'sf-p')).name).toBe('别人的名字')
  await page.keyboard.press('Escape')
  // the preset icon: a shared Surface property, seen by another client and kept by an export / import
  await page.getByTestId('aiws-surface-icon').click()
  await page.getByTestId('aiws-icon-rocket').click()
  await expect.poll(async () => (await api.outline(ALICE, ws.workspace_id)).find((e: { entity_id: string }) => e.entity_id === 'sf-p')?.icon).toBe('rocket')
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 } })
  const bob = await context.newPage()
  await openCanvas(bob, BOB, ws.workspace_id)
  await expect(bob.getByTestId('aiws-surface-icon')).toHaveAttribute('data-icon', 'rocket')
  await expect(bob.getByTestId('aiws-surface-icon')).toBeDisabled()
  await context.close()
  const exported = await api.rpc(ALICE, 'doc.export', { workspace_id: ws.workspace_id, mode: 'share', self_contained: true })
  const imported = await api.importPackage(ALICE, await api.download(exported.download), 'new')
  expect((await api.outline(ALICE, imported.workspace_id)).find((e: { entity_id: string }) => e.entity_id === 'sf-p')?.icon).toBe('rocket')
})

test('UI-P04 New: a canvas with its content folder in one commit; a template creates a new workspace and leaves this one alone', async ({ page, api }) => {
  const ws = await blankCanvas(api, `p04 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const head = await api.headSeq(ALICE, ws.workspace_id)
  await page.getByTestId('aiws-surface-switch').click()
  await page.getByTestId('aiws-surface-new').click()
  await page.getByLabel('新画布标题').fill('流式草稿')
  await page.getByTestId('aiws-new-flow').check()
  await page.getByRole('option', { name: '看板' }).click()
  await page.getByTestId('aiws-surface-create').click()
  await expect(page.getByTestId('aiws-surface-name')).toHaveText('流式草稿')
  await expect(page.getByTestId('aiws-flow')).toBeVisible()
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head + 1)
  const outline = await api.outline(ALICE, ws.workspace_id)
  const created = outline.find((e: { title?: string; kind?: string }) => e.kind === 'surface' && e.title === '流式草稿')
  expect(created.layout.mode).toBe('flow')
  expect(created.icon).toBe('kanban')
  expect(outline.find((e: { entity_id: string }) => e.entity_id === created.content_folder_id)?.parent_id).toBe('canvas-content')
  // a template: always a new workspace, opened at once
  await mainMenu(page, 'aiws-menu-workspace', 'aiws-menu-new')
  await page.getByTestId('aiws-new-tab-template').click()
  await page.getByTestId('aiws-template-film').click()
  await page.getByLabel('工作区标题', { exact: true }).fill(`p04 模板 ${Date.now()}`)
  await page.getByTestId('aiws-create-template').click()
  await expect(page.getByTestId('aiws-workspace')).toHaveCount(2, { timeout: 60_000 })
  await expect(workspaceWindow(page, ws.workspace_id).getByTestId('aiws-surface-name')).toHaveText('流式草稿')
  await expect(page.getByTestId('aiws-canvas-block-blk-wish-1')).toBeVisible()
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head + 1)
})

test('UI-P05 insertion: one-shot placement (Esc writes nothing), the main menu, the context menu and existing data as a view only', async ({ page, api }) => {
  const ws = await blankCanvas(api, `p05 ${Date.now()}`)
  const data = await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: 'tbl', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'b', name: '清单', payload: { fields: [{ field_id: 'title', name: '标题', type: 'text' }] } }])
  expect(data.status).toBe('accepted')
  await openCanvas(page, ALICE, ws.workspace_id)
  const head = await api.headSeq(ALICE, ws.workspace_id)
  // pick a note, then Esc: zero writes
  await page.getByTestId('aiws-tool-insert-note').click()
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-tool', 'place')
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-tool', 'select')
  // pick a note and click: one commit at the clicked point, then typing goes into the note at once
  await page.getByTestId('aiws-tool-insert-note').click()
  const at = await screenOf(page, { x: 300, y: 260 })
  await page.mouse.move(at.x - 10, at.y - 10)
  await page.mouse.move(at.x, at.y)
  await expect(page.getByTestId('aiws-place-ghost')).toBeVisible()
  await page.mouse.click(at.x, at.y)
  await expect.poll(async () => (await cells(api, ws.workspace_id, 'sf-p')).length).toBe(1)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head + 1)
  const note = (await cells(api, ws.workspace_id, 'sf-p'))[0]
  expect(Math.abs(note.placement.x - 300)).toBeLessThan(3)
  expect(Math.abs(note.placement.y - 260)).toBeLessThan(3)
  const paper = page.getByTestId(`aiws-note-${note.source_id}`)
  const editor = paper.getByLabel('便签内容')
  const body = async () => (await api.read(ALICE, ws.workspace_id, note.source_id)).content.payload.body
  await expect(editor).toBeFocused()
  expect(await body()).toBe('')
  await page.keyboard.type('放置后直接输入')
  await page.getByTestId('aiws-canvas').click({ position: { x: 900, y: 700 } })
  await expect.poll(body).toBe('放置后直接输入')
  await paper.locator('.aiws-note-body').click()
  await page.keyboard.press('Enter')
  await expect(editor).toHaveValue('放置后直接输入')
  await editor.fill('')
  await editor.press('Escape')
  await expect.poll(body).toBe('')
  await expect(paper.locator('.aiws-note-body')).toHaveText('（空便签）')
  await page.getByTestId('aiws-undo').click()
  await expect.poll(body).toBe('放置后直接输入')
  await expect(paper.locator('.aiws-note-body')).toHaveText('放置后直接输入')
  // main menu → 插入 → 布局 → 框: at the centre of the view, without asking for a title
  await mainMenu(page, 'aiws-menu-insert', 'aiws-menu-insert-group-layout')
  // the third level is not clipped by the second
  await expect(page.getByTestId('aiws-main-insert-frame')).toBeInViewport({ ratio: 1 })
  await page.getByTestId('aiws-main-insert-frame').click()
  await expect.poll(async () => (await cells(api, ws.workspace_id, 'sf-p')).some((c: { view_type: string }) => c.view_type === 'frame')).toBe(true)
  // context menu on a blank spot: the shape lands where the menu was opened
  const spot = await screenOf(page, { x: 100, y: 700 })
  await page.mouse.click(spot.x, spot.y, { button: 'right' })
  await page.getByTestId('aiws-menu-insert-shape').click()
  await expect.poll(async () => (await cells(api, ws.workspace_id, 'sf-p')).some((c: { view_type: string }) => c.view_type === 'shape')).toBe(true)
  const shape = (await cells(api, ws.workspace_id, 'sf-p')).find((c: { view_type: string }) => c.view_type === 'shape')
  expect(Math.abs(shape.placement.x - 100)).toBeLessThan(3)
  expect(Math.abs(shape.placement.y - 700)).toBeLessThan(3)
  // existing data: a view of the same table, no new data entity
  const tables = async () => (await api.outline(ALICE, ws.workspace_id)).filter((e: { type_id: string }) => e.type_id === 'buckyos.table-source').length
  expect(await tables()).toBe(1)
  await mainMenu(page, 'aiws-menu-insert', 'aiws-menu-add-data')
  await expect(page.getByTestId('aiws-catalog-existing')).toContainText('与原视图共享数据')
  await page.getByTestId('aiws-picker-data').selectOption('tbl')
  await page.getByTestId('aiws-picker-confirm').click()
  await expect.poll(async () => (await cells(api, ws.workspace_id, 'sf-p')).some((c: { source_id: string }) => c.source_id === 'tbl')).toBe(true)
  expect(await tables()).toBe(1)
  // a sample renderer needs its data first: the catalog does not insert it empty
  await page.getByTestId('aiws-tool-catalog').click()
  await page.getByTestId('aiws-catalog-tab-sample').click()
  await page.getByTestId('aiws-catalog-entry-block-sample.metric').click()
  await expect(page.getByTestId('aiws-catalog-insert')).toBeDisabled()
  await expect(page.getByTestId('aiws-catalog-missing')).toContainText('先选择要显示的数据')
  await page.keyboard.press('Escape')
})

test('UI-P05 right-click cancels placement on blank space or a Block without opening a menu or selecting it', async ({ page, api }) => {
  const ws = await api.demo(ALICE, 'quarterly', `place-cancel ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const head = await api.headSeq(ALICE, ws.workspace_id)
  const blank = await screenOf(page, { x: 600, y: 750 })
  const block = await blockCenter(page, 'blk-kpi')
  for (const { x, y } of [blank, block]) {
    await page.getByTestId('aiws-tool-insert-richtext').click()
    await page.mouse.move(x, y)
    await expect(page.getByTestId('aiws-place-ghost')).toBeVisible()
    await page.mouse.click(x, y, { button: 'right' })
    await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-tool', 'select')
    await expect(page.getByTestId('aiws-place-ghost')).toHaveCount(0)
    await expect(page.getByTestId('aiws-context-menu')).toHaveCount(0)
    await expect(page.getByTestId('aiws-selection-blk-kpi')).toHaveCount(0)
  }
  await page.mouse.click(block.x, block.y, { button: 'right' })
  await expect(page.getByTestId('aiws-context-menu')).toBeVisible()
  await expect(page.getByTestId('aiws-selection-blk-kpi')).toBeVisible()
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head)
})

test('UI-P06 hand tool and space pan, zoom from the presenter toolbar and the main menu; the viewport never writes the document', async ({ page, api }) => {
  const ws = await api.demo(ALICE, 'quarterly', `p06 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const head = await api.headSeq(ALICE, ws.workspace_id)
  const before = (await page.getByTestId('aiws-canvas-block-blk-kpi').boundingBox())!
  // the hand tool drags the view, even over a Block, and never selects
  await page.keyboard.press('h')
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-tool', 'hand')
  await page.mouse.move(before.x + 40, before.y + 40)
  await page.mouse.down()
  await page.mouse.move(before.x - 60, before.y + 90, { steps: 6 })
  await page.mouse.up()
  const after = (await page.getByTestId('aiws-canvas-block-blk-kpi').boundingBox())!
  expect(Math.round(after.x - before.x)).toBe(-100)
  await expect(page.locator('[data-testid^="aiws-selection-"]')).toHaveCount(0)
  await page.keyboard.press('v')
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-tool', 'select')
  // zoom: the panel's preset and the main menu act on the same camera
  await page.getByTestId('aiws-zoom-menu').click()
  await page.getByTestId('aiws-zoom-150').click()
  await expect(page.getByTestId('aiws-zoom')).toHaveText('150%')
  await page.keyboard.press('Escape')
  await mainMenu(page, 'aiws-menu-view', 'aiws-menu-zoom', 'aiws-menu-zoom-50')
  await expect(page.getByTestId('aiws-zoom')).toHaveText('50%')
  // the presenter toolbar can be hidden; the main menu keeps view navigation reachable
  await mainMenu(page, 'aiws-menu-view', 'aiws-menu-zones', 'aiws-menu-pref-view-toolbar')
  await expect(page.getByTestId('aiws-view-toolbar')).toHaveCount(0)
  await mainMenu(page, 'aiws-menu-view', 'aiws-menu-fit-all')
  await expect(page.getByTestId('aiws-canvas')).not.toHaveAttribute('data-zoom', '0.50')
  await mainMenu(page, 'aiws-menu-view', 'aiws-menu-reset-layout')
  await expect(page.getByTestId('aiws-view-toolbar')).toBeVisible()
  await page.waitForTimeout(500)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head)
  expect((await hooks(page)).commits).toBe(0)
})

test('UI-P07 object clipboard: copy a group (new ids, shared data), cut across Surfaces (same identity), editors keep their text clipboard', async ({ page, api }) => {
  const ws = await api.demo(ALICE, 'quarterly', `p07 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  // group the KPI card and the wish, then copy and paste the group: one commit, new identities, same sources
  await page.getByTestId('aiws-canvas-block-blk-kpi').click()
  // (the wish by its title: its request field takes a click itself)
  await wishCard(page, 'wish-analysis').getByTestId('aiws-wish-title').click({ modifiers: ['Shift'] })
  await page.keyboard.press('Control+g')
  await expect.poll(async () => (await api.outline(ALICE, ws.workspace_id)).find((e: { entity_id: string }) => e.entity_id === 'blk-kpi')?.parent_id).not.toBe('sf-analysis')
  const groupId = (await api.outline(ALICE, ws.workspace_id)).find((e: { entity_id: string }) => e.entity_id === 'blk-kpi')?.parent_id as string
  await expect(page.getByTestId(`aiws-selection-${groupId}`)).toBeVisible()
  const head = await api.headSeq(ALICE, ws.workspace_id)
  await page.keyboard.press('Control+c')
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '已复制 1 个对象' })).toBeVisible()
  await page.keyboard.press('Control+v')
  await expect.poll(async () => api.headSeq(ALICE, ws.workspace_id)).toBe(head + 1)
  const outline = await api.outline(ALICE, ws.workspace_id)
  const groups = outline.filter((e: { kind?: string; parent_id: string }) => e.kind === 'group' && e.parent_id === 'sf-analysis')
  expect(groups).toHaveLength(2)
  const copy = groups.find((g: { entity_id: string }) => g.entity_id !== groupId)
  const kids = outline.filter((e: { parent_id: string }) => e.parent_id === copy.entity_id)
  // the shared sales table is referenced; the wish is the Block's own data (it lives in the canvas's content folder) and is cloned (内核架构改进 D05)
  const sources = kids.map((k: { source_id: string }) => k.source_id)
  expect(sources).toContain('sales')
  const wishCopy = sources.find((id: string) => id !== 'sales')
  expect(wishCopy).toBeTruthy()
  expect(wishCopy).not.toBe('wish-analysis')
  expect(outline.find((e: { entity_id: string }) => e.entity_id === wishCopy)).toMatchObject({ type_id: 'buckyos.wish', parent_id: 'sf-analysis-content' })
  expect(kids.some((k: { entity_id: string }) => k.entity_id === 'blk-kpi' || k.entity_id === 'blk-wish')).toBe(false)
  await page.getByTestId('aiws-undo').click()
  await expect.poll(async () => (await api.outline(ALICE, ws.workspace_id)).filter((e: { kind?: string; parent_id: string }) => e.kind === 'group' && e.parent_id === 'sf-analysis')).toHaveLength(1)
  // cut the intro and paste it on the other Surface: moved in one commit, identity and binding kept
  await page.getByTestId('aiws-canvas').click({ position: { x: 600, y: 750 } })
  await page.getByTestId('aiws-canvas-block-blk-intro').click({ position: { x: 20, y: 10 } })
  await page.keyboard.press('Control+x')
  await page.getByTestId('aiws-surface-switch').click()
  await page.getByTestId('aiws-surface-item-sf-detail').getByRole('menuitem').click()
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'sf-detail')
  const beforeCut = await api.headSeq(ALICE, ws.workspace_id)
  await page.getByTestId('aiws-canvas').click({ position: { x: 600, y: 750 } })
  await page.keyboard.press('Control+v')
  await expect.poll(async () => (await api.outline(ALICE, ws.workspace_id)).find((e: { entity_id: string }) => e.entity_id === 'blk-intro')?.parent_id).toBe('sf-detail')
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(beforeCut + 1)
  expect((await api.outline(ALICE, ws.workspace_id)).find((e: { entity_id: string }) => e.entity_id === 'blk-intro')?.source_id).toBe('intro')
  // inside the rich text editor, copy and paste are the editor's: no Block is created
  await page.getByTestId('aiws-canvas-block-blk-intro').dblclick()
  const prose = page.getByTestId('aiws-canvas-block-blk-intro').locator('.aiws-prose[contenteditable="true"]')
  await expect(prose).toBeVisible()
  await prose.click()
  const copied = await page.getByTestId('aiws-notice').filter({ hasText: '已复制' }).count()
  await page.keyboard.press('Control+a')
  await page.keyboard.press('Control+c')
  const blocks = (await cells(api, ws.workspace_id, 'sf-detail')).length
  await page.keyboard.press('End')
  await page.keyboard.press('Control+v')
  await page.waitForTimeout(600)
  expect((await cells(api, ws.workspace_id, 'sf-detail')).length).toBe(blocks)
  expect(await page.getByTestId('aiws-notice').filter({ hasText: '已复制' }).count()).toBeLessThanOrEqual(copied)
})

test('UI-P08 view mode hides creation, the data-source view keeps the session; path editing reopens where it was left', async ({ page, api }) => {
  const ws = await api.demo(ALICE, 'quarterly', `p08 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const session = await page.getByTestId('aiws-workspace').getAttribute('data-session-id')
  await expect(page.getByTestId('aiws-tool-insert-richtext')).toBeVisible()
  await mainMenu(page, 'aiws-menu-surface', 'aiws-menu-canvas-mode', 'aiws-mode-view')
  await expect(page.getByTestId('aiws-mode-note')).toHaveText('查看')
  await expect(page.getByTestId('aiws-tool-insert-richtext')).toHaveCount(0)
  await expect(page.getByTestId('aiws-undo')).toBeVisible()
  await page.getByTestId('aiws-main-menu').click()
  await expect(page.getByTestId('aiws-menu-insert')).toBeDisabled()
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('aiws-main-menu')).toBeFocused()
  await page.getByTestId('aiws-annotate-start').click()
  await expect(page.getByTestId('aiws-note-draft')).toBeVisible()
  await page.getByTestId('aiws-side-close').click()
  // path editing (第三期规划 §7.1); without a presentation path there is nothing to show yet, and the menu says why
  await mainMenu(page, 'aiws-menu-surface', 'aiws-menu-canvas-mode', 'aiws-mode-presentation_edit')
  await expect(page.getByTestId('aiws-path-editor').or(page.getByTestId('aiws-presentation-placeholder'))).toBeVisible()
  await page.getByTestId('aiws-main-menu').click()
  await page.getByTestId('aiws-menu-collab').click()
  await expect(page.getByTestId('aiws-top-play')).toBeDisabled()
  await expect(page.getByTestId('aiws-top-play')).toContainText('还没有演讲路径')
  await page.keyboard.press('Escape')
  // a workspace reopens in the sub-mode it was left in, path editing included
  await closeWorkspace(page)
  await page.locator(`[data-testid="aiws-workspace-card"][data-workspace-id="${ws.workspace_id}"]`).getByTestId('aiws-open').click()
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-mode', 'presentation_edit', { timeout: 30_000 })
  await mainMenu(page, 'aiws-menu-surface', 'aiws-menu-canvas-mode', 'aiws-mode-view')
  // data source and back: same session, the toolbar says where it leads
  const reopened = await page.getByTestId('aiws-workspace').getAttribute('data-session-id')
  await page.getByTestId('aiws-top-sources').click()
  await expect(page.getByTestId('aiws-sources')).toBeVisible()
  await expect(page.getByTestId('aiws-top-canvas')).toHaveAttribute('aria-label', '返回画布')
  await page.getByTestId('aiws-top-canvas').click()
  await expect(page.getByTestId('aiws-canvas')).toBeVisible()
  expect(await page.getByTestId('aiws-workspace').getAttribute('data-session-id')).toBe(reopened)
  expect(reopened).not.toBe(session)
})

test('UI-P10/P11 collaboration opens the permissions; the share link points at the Surface, carries no token and grants nothing', async ({ page, api, browser }) => {
  const ws = await api.demo(ALICE, 'quarterly', `p10 ${Date.now()}`)
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read'] }] })
  await openCanvas(page, ALICE, ws.workspace_id)
  await openPermissions(page)
  await expect(page.getByTestId('aiws-detail-permissions').getByTestId('aiws-permissions')).toHaveAttribute('data-complete', 'true')
  await page.getByTestId('aiws-perm-tab-rules').click()
  await expect(page.locator('[data-testid="aiws-perm-rule"][data-subject="bob"]')).toBeVisible()
  await closePermissions(page)
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  await page.evaluate(() => navigator.clipboard.writeText('before share'))
  await page.getByTestId('aiws-share').click()
  const share = page.getByTestId('aiws-share-panel')
  await expect(share).toHaveAttribute('role', 'dialog')
  await expect(share).toHaveAttribute('aria-modal', 'true')
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('before share')
  const link = await page.getByTestId('aiws-share-link').inputValue()
  // the workspace's own origin, the Surface by id (its slug is for people); the workspace slug is the title's
  expect(new URL(link).origin).toBe(workspaceOrigin(ws.workspace_id))
  expect(new URL(link).pathname.split('/')[1]).toMatch(/^p10-\d+$/)
  expect(new URL(link).searchParams.get('id')).toBe('sf-analysis')
  expect(link).not.toContain('tok-')
  await expect(share).toContainText('不会授予权限')
  await page.getByTestId('aiws-share-copy').click()
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(link)
  await page.keyboard.press('Escape')
  await expect(share).toHaveCount(0)
  await expect(page.getByTestId('aiws-share')).toBeFocused()
  // bob (read only) opens the link: the right Surface, his own grants only, no way to write
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 } })
  const bob = await context.newPage()
  await asUser(bob, BOB)
  await bob.goto(link)
  await expect(bob.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', ws.workspace_id, { timeout: 30_000 })
  await expect(bob.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'sf-analysis')
  await openPermissions(bob)
  await expect(bob.getByTestId('aiws-permissions').getByTestId('aiws-perm-mine')).toBeVisible()
  await expect(bob.getByTestId('aiws-perm-rule-add')).toHaveCount(0)
  await closePermissions(bob)
  await expect(bob.getByTestId('aiws-tool-insert-note')).toHaveCount(0)
  await expect(bob.getByTestId('aiws-presence-unavailable')).toHaveCount(0)
  await bob.getByTestId('aiws-principal').click()
  // the online members (K2): bob first; alice has the Workspace open too
  await expect(bob.getByTestId('aiws-member-me')).toHaveAttribute('data-principal', 'bob')
  await expect(bob.locator('[data-testid="aiws-member-row"][data-principal="alice"]')).toBeVisible({ timeout: 25_000 })
  await expect(bob.getByTestId('aiws-logout')).toBeDisabled()
  await context.close()
})

test('UI-P16 one-click public link: a guest opens it without signing in, reads and annotates under a chosen name, and is sent to log in once it is withdrawn', async ({ page, api, browser }) => {
  const ws = await api.demo(ALICE, 'quarterly', `p16 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await page.getByTestId('aiws-share').click()
  await expect(page.getByTestId('aiws-share-public-state')).toHaveAttribute('data-public', 'false')
  await page.getByTestId('aiws-share-publish').click()
  await expect(page.getByTestId('aiws-share-public-state')).toHaveAttribute('data-public', 'true')
  await expect(page.getByTestId('aiws-share-panel')).toContainText('无需登录')
  const link = await page.getByTestId('aiws-share-link').inputValue()
  expect(link).not.toMatch(/tok-|gt_/)
  // what the click wrote: anonymous access on and `@guest` with read + comment on the canvas, read on what it shows from
  // elsewhere, nothing on the Workspace; the link itself is unchanged
  const all = await api.rpc(ALICE, 'acl.query', { workspace_id: ws.workspace_id, by: 'all' })
  expect(all.anonymous).toBe(true)
  const opened = new Map(all.entries.filter((e: { subject: string }) => e.subject === '@guest').map((e: { resource: { entity_id: string | null }; allow: string[] }) => [e.resource.entity_id, e.allow]))
  expect(opened.get('sf-analysis')).toEqual(['read', 'comment'])
  expect(opened.has(null)).toBe(false)
  await page.keyboard.press('Escape')
  await openPermissions(page)
  await expect(page.getByTestId('aiws-perm-anonymous')).toHaveAttribute('data-on', 'true')
  await closePermissions(page)

  // a guest: no account, no test token, only the link (the dev override's guest mode stands in for "not signed in")
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 } })
  const guest = await context.newPage()
  await asUser(guest, { guest: true })
  const path = link
  await guest.goto(path)
  await expect(guest.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', ws.workspace_id, { timeout: 30_000 })
  await expect(guest.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'sf-analysis')
  await expect(guest.getByTestId('aiws-principal')).toHaveAttribute('data-guest', 'true')
  const principal = (await guest.getByTestId('aiws-principal').getAttribute('data-principal')) ?? ''
  expect(principal).toMatch(/^guest:[a-z2-7]{26}$/)
  const token = await guest.evaluate(() => window.localStorage.getItem('aiworkspace.guest'))
  expect(token).toMatch(/^gt_[A-Za-z0-9_-]{43}$/)
  expect(principal).not.toContain(token!.slice(3, 13))
  // a guest who may not update starts in view mode (控件机制 TODO Q27 修订, 11-12); in edit mode it reads and comments,
  // nothing else: of the insert tools only the note (a note is an annotation), no new workspace, no way to manage the link
  await expect(guest.getByTestId('aiws-mode-note')).toBeVisible()
  await expect(guest.getByTestId('aiws-tool-insert-note')).toHaveCount(0)
  await setCanvasMode(guest, 'edit')
  await expect(guest.getByTestId('aiws-mode-note')).toHaveCount(0)
  await expect(guest.getByTestId('aiws-tool-insert-note')).toBeVisible()
  await expect(guest.getByTestId('aiws-tool-insert-richtext')).toHaveCount(0)
  await expect(guest.getByTestId('aiws-tool-catalog')).toHaveCount(0)
  await expect(guest.getByTestId('aiws-annotate-start')).toBeEnabled()
  await guest.getByTestId('aiws-share').click()
  await expect(guest.getByTestId('aiws-share-public-state')).toHaveAttribute('data-public', 'true')
  await expect(guest.getByTestId('aiws-share-publish')).toHaveCount(0)
  await expect(guest.getByTestId('aiws-share-unpublish')).toHaveCount(0)
  await guest.keyboard.press('Escape')
  await guest.getByTestId('aiws-main-menu').click()
  await expect(guest.getByTestId('aiws-menu-login')).toBeVisible()
  await expect(guest.getByTestId('aiws-back')).toHaveCount(0)
  await guest.keyboard.press('Escape')
  // the guest picks a name and annotates a Block
  await guest.getByTestId('aiws-principal').click()
  await expect(guest.getByTestId('aiws-identity-name')).toHaveText(`访客 ${principal.slice(6, 12)}`)
  await guest.getByTestId('aiws-guest-name').fill('路人甲')
  await expect(guest.getByTestId('aiws-identity-name')).toHaveText('路人甲')
  await expect(guest.getByTestId('aiws-login')).toBeVisible()
  await guest.keyboard.press('Escape')
  await wishCard(guest, 'wish-analysis').getByTestId('aiws-wish-title').click()
  await guest.getByTestId('aiws-near-annotate').click()
  await guest.getByLabel('评论内容').fill('访客的批注')
  await guest.getByTestId('aiws-annotation-save').click()
  await expect(guest.getByTestId('aiws-annotation').filter({ hasText: '访客的批注' }).getByTestId('aiws-annotation-author')).toHaveText('路人甲')
  const notes = (await api.outline(ALICE, ws.workspace_id)).filter((e: { type_id: string }) => e.type_id === 'buckyos.annotation')
  const read = await Promise.all(notes.map((n: { entity_id: string }) => api.read(ALICE, ws.workspace_id, n.entity_id)))
  const mine = read.find((r) => r.content.payload.body === '访客的批注')
  expect(mine.content.payload.author).toBe(principal)
  expect(mine.content.payload.author_name).toBe('路人甲')
  // the guest puts a note on the canvas, types into it at once, and it is signed the same way
  await guest.getByTestId('aiws-side-close').click()
  await guest.getByTestId('aiws-tool-insert-note').click()
  const at = await screenOf(guest, { x: 1000, y: 540 })
  await guest.mouse.move(at.x - 10, at.y - 10)
  await guest.mouse.move(at.x, at.y)
  await guest.mouse.click(at.x, at.y)
  await expect(guest.getByLabel('便签内容')).toBeFocused()
  await guest.keyboard.type('访客的便签')
  const blank = await screenOf(guest, { x: 600, y: 720 })
  await guest.mouse.click(blank.x, blank.y)
  const noteCell = async () => (await cells(api, ws.workspace_id, 'sf-analysis')).find((c: { view_type: string }) => c.view_type === 'note')
  await expect.poll(async () => { const c = await noteCell(); return c ? (await api.read(ALICE, ws.workspace_id, c.source_id)).content.payload.body : null }).toBe('访客的便签')
  const placed = await noteCell()
  const sheet = (await api.read(ALICE, ws.workspace_id, placed.source_id)).content.payload
  expect([sheet.author, sheet.author_name]).toEqual([principal, '路人甲'])
  await expect(guest.getByTestId(`aiws-note-${placed.source_id}`).getByLabel('路人甲')).toBeVisible()
  await expect(page.getByTestId(`aiws-note-${placed.source_id}`)).toContainText('访客的便签')
  // its own note moves under its hand; the owner's Blocks do not
  const box = (await guest.getByTestId(`aiws-canvas-block-${placed.entity_id}`).boundingBox())!
  await guest.mouse.move(box.x + 40, box.y + 40)
  await guest.mouse.down()
  await guest.mouse.move(box.x + 100, box.y + 60, { steps: 4 })
  await guest.mouse.move(box.x + 160, box.y + 80, { steps: 4 })
  await guest.mouse.up()
  await expect.poll(async () => (await noteCell()).placement.x).toBeGreaterThan(placed.placement.x + 100)
  const head = await api.headSeq(ALICE, ws.workspace_id)
  const wishBox = (await guest.getByTestId('aiws-canvas-block-blk-wish').boundingBox())!
  await guest.mouse.move(wishBox.x + 60, wishBox.y + 60)
  await guest.mouse.down()
  await guest.mouse.move(wishBox.x + 160, wishBox.y + 100, { steps: 8 })
  await guest.mouse.up()
  await expect(guest.getByTestId('aiws-near-more')).toBeVisible()
  await guest.keyboard.press('Delete')
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head)
  expect((await cells(api, ws.workspace_id, 'sf-analysis')).find((c: { entity_id: string }) => c.entity_id === 'blk-wish').placement.x).toBe(1040)
  // and the guest removes its note: the Block and the note go together
  await guest.getByTestId(`aiws-canvas-block-${placed.entity_id}`).click()
  await guest.keyboard.press('Delete')
  await expect.poll(async () => (await noteCell()) ?? null).toBeNull()
  expect((await api.outline(ALICE, ws.workspace_id)).some((e: { entity_id: string }) => e.entity_id === placed.source_id)).toBe(false)
  // the owner sees it signed the same way; the same browser is the same guest after a reload
  await expect(page.getByTestId('aiws-canvas-block-blk-wish')).toBeVisible()
  await guest.reload()
  await expect(guest.getByTestId('aiws-principal')).toHaveAttribute('data-principal', principal, { timeout: 30_000 })

  // withdrawn: the guest is out, and a guest with a private link is sent to log in
  await page.getByTestId('aiws-share').click()
  await page.getByTestId('aiws-share-unpublish').click()
  await expect(page.getByTestId('aiws-share-public-state')).toHaveAttribute('data-public', 'false')
  await guest.goto(path)
  await expect(guest).toHaveURL(/\/login\?redirect_url=/, { timeout: 30_000 })
  // the login lives on the Zone host and comes back to the workspace's page
  expect(new URL(guest.url()).origin).toBe(new URL(path).origin.replace(/^http:\/\/aiws-[a-z0-9]+\./, 'http://'))
  expect(decodeURIComponent(new URL(guest.url()).searchParams.get('redirect_url') ?? '')).toContain(workspaceOrigin(ws.workspace_id))
  await context.close()
})

test('UI-P12 the wish tool places a new wish where it is clicked: its card takes the request at once, and nothing runs by itself', async ({ page, api }) => {
  const ws = await api.demo(ALICE, 'quarterly', `p12 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await page.getByTestId('aiws-canvas').click({ position: { x: 600, y: 750 } })
  await page.getByTestId('aiws-tool-insert-wish').click()
  const at = await screenOf(page, { x: 40, y: 700 })
  await page.mouse.move(at.x, at.y)
  await page.mouse.click(at.x, at.y)
  await expect.poll(async () => (await api.outline(ALICE, ws.workspace_id)).filter((e: { type_id: string }) => e.type_id === 'buckyos.wish').length).toBe(2)
  const created = (await api.outline(ALICE, ws.workspace_id)).find((e: { type_id: string; entity_id: string }) => e.type_id === 'buckyos.wish' && e.entity_id !== 'wish-analysis')
  expect((await api.read(ALICE, ws.workspace_id, created.entity_id)).content.payload.executor).toBe('xllm')
  const block = (await cells(api, ws.workspace_id, 'sf-analysis')).find((c: { source_id: string }) => c.source_id === created.entity_id)
  await expect(page.getByTestId(`aiws-canvas-block-${block.entity_id}`)).toBeVisible()
  // the card, not a panel: the request is typed into it at once
  const card = wishCard(page, created.entity_id)
  await expect(card.getByTestId('aiws-wish-prompt')).toBeFocused()
  await page.keyboard.type('按区域汇总销售额')
  await card.getByTestId('aiws-wish-title').click()
  await expect.poll(async () => (await api.read(ALICE, ws.workspace_id, created.entity_id)).content.payload.prompt).toBe('按区域汇总销售额')
  await expect(page.getByTestId('aiws-side-panel')).toHaveCount(0)
  // nothing ran: the next step is the analysis
  await expect(card.getByTestId('aiws-wish-next')).toHaveAttribute('data-action', 'analyze')
  await expect(card.getByTestId('aiws-wish-run')).toHaveCount(0)
  const payload = (await api.read(ALICE, ws.workspace_id, created.entity_id)).content.payload
  expect(payload.last_run ?? null).toBeNull()
  expect(payload.history ?? null).toBeNull()
})

test('UI-P13 keyboard: menus by arrows and Esc with focus back on the trigger; V/H only with the canvas focused; help lists the shortcuts', async ({ page, api }) => {
  const ws = await api.demo(ALICE, 'quarterly', `p13 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await page.getByTestId('aiws-main-menu').focus()
  await page.keyboard.press('Enter')
  await expect(page.getByTestId('aiws-main-menu-list')).toBeVisible()
  await expect(page.getByTestId('aiws-menu-workspace')).toBeFocused()
  await page.keyboard.press('ArrowDown')
  await expect(page.getByTestId('aiws-menu-surface')).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('aiws-main-menu-list')).toHaveCount(0)
  await expect(page.getByTestId('aiws-main-menu')).toBeFocused()
  // help through the menu, closed by Esc
  await mainMenu(page, 'aiws-menu-help', 'aiws-menu-shortcuts')
  await expect(page.getByTestId('aiws-help-dialog')).toContainText('V / H')
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('aiws-help-dialog')).toHaveCount(0)
  // typing in an editor never switches the tool
  await page.getByTestId('aiws-canvas-block-blk-intro').dblclick()
  const prose = page.getByTestId('aiws-canvas-block-blk-intro').locator('.aiws-prose[contenteditable="true"]')
  await prose.click()
  await page.keyboard.type('vh')
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-tool', 'select')
  await page.keyboard.press('Escape')
  await page.getByTestId('aiws-canvas').click({ position: { x: 600, y: 750 } })
  await page.keyboard.press('h')
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-tool', 'hand')
  await page.keyboard.press('v')
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-tool', 'select')
})

test('UI-P01b closing with nothing unsaved asks nothing; the list keeps a New entry for blank workspaces and templates', async ({ page, api }) => {
  const ws = await blankCanvas(api, `p01b ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await closeWorkspace(page)
  await expect(page.getByTestId('aiws-leave-dialog')).toHaveCount(0)
  await expect(page.getByTestId('aiws-list')).toBeVisible()
  await page.getByTestId('aiws-new').click()
  await expect(page.getByTestId('aiws-new-dialog')).toHaveRole('dialog')
  await expect(page.getByTestId('aiws-new-page')).toHaveCount(0)
  await expect(page.getByTestId('aiws-new-tab-canvas')).toHaveCount(0)
  await expect(page.getByTestId('aiws-new-tab-template')).toHaveAttribute('aria-selected', 'true')
  await page.getByTestId('aiws-template-category-demo').click()
  const cards = page.getByTestId('aiws-template-list').getByRole('button')
  await expect(cards).toHaveCount(4)
  const rows = await cards.evaluateAll((items) => items.map((item) => item.getBoundingClientRect().top))
  expect(rows.slice(0, 3)).toEqual([rows[0], rows[0], rows[0]])
  expect(rows[3]).toBeGreaterThan(rows[0])
  await expect(page.getByTestId('aiws-create-template')).toHaveCount(0)
  await page.getByTestId('aiws-template-film').press('Enter')
  await expect(page.getByTestId('aiws-template-detail')).toContainText('剧本')
  await expect(page.getByTestId('aiws-create-template')).toHaveText('从模板创建工作区')
  await page.getByTestId('aiws-template-back').click()
  await expect(page.getByTestId('aiws-template-category-demo')).toHaveAttribute('aria-pressed', 'true')
  await expect(page.getByTestId('aiws-template-film')).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('aiws-new-dialog')).toHaveCount(0)
})

test('UI-P15 a workspace in a browser tab of its own: the address names what is open, back / forward / reload follow it, the Desktop window opens it in a new tab', async ({ page, api, context }) => {
  const a = await api.demo(ALICE, 'quarterly', `p14a ${Date.now()}`)
  const b = await api.demo(ALICE, 'quarterly', `p14b ${Date.now()}`)
  await page.addInitScript((value) => window.localStorage.setItem('aiworkspace.dev', JSON.stringify({ token: value })), ALICE)
  const card = (id: string) => page.locator(`[data-testid="aiws-workspace-card"][data-workspace-id="${id}"]`)
  // the list: no automatic restore in a tab
  await page.goto('/workspace')
  await expect(page.getByTestId('aiws-tab').getByTestId('aiws-list')).toBeVisible({ timeout: 30_000 })
  await expect(page).toHaveTitle('AI 工作区 · alice')
  // (the account has opened other workspaces before: the home may start on "Recent", §9.1)
  await showAllWorkspaces(page)
  // opening goes to the workspace's own origin (T4-8); its address names the workspace
  await card(a.workspace_id).getByTestId('aiws-open').click()
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', a.workspace_id, { timeout: 30_000 })
  await expect.poll(() => new URL(page.url()).origin).toBe(workspaceOrigin(a.workspace_id))
  expect(pathOf(page)).toMatch(/^\/p14a-\d+$/)
  // (the Zone's name is not known on the workspace's origin in the mock runtime)
  await expect(page).toHaveTitle(/p14a .* · AI 工作区/)
  // the workspace fills the tab
  const box = (await page.getByTestId('aiws-root').filter({ has: page.getByTestId('aiws-workspace') }).boundingBox())!
  const viewport = page.viewportSize()!
  expect(Math.round(box.width)).toBe(viewport.width)
  expect(Math.round(box.height)).toBe(viewport.height)
  // closing goes to the list address; opening another one is a new history entry
  await closeWorkspace(page)
  await expect(page.getByTestId('aiws-list')).toBeVisible()
  await expect.poll(() => pathOf(page)).toBe('/workspace')
  await expect(page).toHaveTitle('AI 工作区 · alice')
  // the list keeps the category picked (UI framework PRD §9.3, §12); "Recent" has the first one, not the second
  await expect(page.getByTestId('aiws-home-tab-all')).toHaveAttribute('aria-selected', 'true')
  await page.getByTestId('aiws-home-tab-recent').click()
  await expect(page.getByTestId('aiws-home-grid-recent').locator(':scope > *').first()).toHaveAttribute('data-workspace-id', a.workspace_id)
  await expect(card(b.workspace_id)).toHaveCount(0)
  await showAllWorkspaces(page)
  await card(b.workspace_id).getByTestId('aiws-open').click()
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', b.workspace_id, { timeout: 30_000 })
  await expect.poll(() => new URL(page.url()).origin).toBe(workspaceOrigin(b.workspace_id))
  // back and forward walk the same entries
  await page.goBack()
  await expect(page.getByTestId('aiws-list')).toBeVisible({ timeout: 30_000 })
  await page.goBack()
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', a.workspace_id, { timeout: 30_000 })
  await page.goForward()
  await page.goForward()
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', b.workspace_id, { timeout: 30_000 })
  // switching from the main menu's New dialog / clone lands in the address too: here, the menu's "open workspace" + list
  await mainMenu(page, 'aiws-menu-workspace', 'aiws-menu-open-workspace')
  await expect(page.getByTestId('aiws-list')).toBeVisible()
  await showAllWorkspaces(page)
  await card(a.workspace_id).getByTestId('aiws-open').click()
  await expect.poll(() => new URL(page.url()).origin).toBe(workspaceOrigin(a.workspace_id))
  // a reload reopens what the address names, without the list in between
  await page.reload()
  await expect(page.getByTestId('aiws-opening').or(page.getByTestId('aiws-workspace'))).toBeVisible({ timeout: 30_000 })
  await expect(page.getByTestId('aiws-list')).toHaveCount(0)
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', a.workspace_id, { timeout: 30_000 })
  // back to the Desktop from the main menu
  await mainMenu(page, 'aiws-menu-workspace', 'aiws-menu-home')
  await expect.poll(() => pathOf(page)).toBe('/')
  await expect(page.getByTestId('desktop-app-aiworkspace')).toBeVisible({ timeout: 30_000 })
  await expect(page).toHaveTitle('alice')

  // in a Desktop window, the main menu opens the workspace (and its Surface) in a new tab
  await openCanvas(page, ALICE, b.workspace_id)
  await page.getByTestId('aiws-surface-switch').click()
  await page.getByTestId('aiws-surface-item-sf-detail').getByRole('menuitem').click()
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'sf-detail')
  await expect(page.getByTestId('aiws-menu-home')).toHaveCount(0)
  const opened = context.waitForEvent('page')
  await mainMenu(page, 'aiws-menu-workspace', 'aiws-menu-new-tab')
  const tab = await opened
  await expect(tab.getByTestId('aiws-tab').getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', b.workspace_id, { timeout: 30_000 })
  await expect(tab.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'sf-detail')
  expect(new URL(tab.url()).origin).toBe(workspaceOrigin(b.workspace_id))
  await tab.close()
})

test('P0 stacking (connector plan §9.3): painting and hit testing follow the BlockTree order; front / back change both and move no frame', async ({ page, api }) => {
  const ws = await blankCanvas(api, `stack ${Date.now()}`)
  const shape = (id: string, parent: string, key: string, placement: { x: number; y: number; w: number; h: number }, fill: string) =>
    ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: parent, order_key: key, placement, payload: { view: { type: 'shape' }, title: id, config: { shape: 'rect', fill, stroke: '#4f8df7' } } })
  const r = await api.commit(ALICE, ws, [
    shape('shp-a', 'sf-p', 'b', { x: 200, y: 200, w: 200, h: 140 }, '#fde68a'),
    shape('shp-b', 'sf-p', 'c', { x: 300, y: 260, w: 200, h: 140 }, '#bfdbfe'),
    // a group first in sibling order: its child sits above the group, not above the group's later siblings
    { op: 'entity.create', entity_id: 'grp-g', type_id: 'buckyos.container', parent_id: 'sf-p', order_key: 'a', placement: { x: 650, y: 150, w: 320, h: 260 }, payload: { kind: 'group', layout: { mode: 'free' }, title: '分组' } },
    shape('shp-c', 'grp-g', 'a', { x: 20, y: 40, w: 200, h: 140 }, '#bbf7d0'),
    shape('shp-d', 'sf-p', 'd', { x: 780, y: 260, w: 200, h: 140 }, '#fecaca'),
  ])
  expect(r.status, JSON.stringify(r)).toBe('accepted')
  await openCanvas(page, ALICE, ws.workspace_id)
  await expect(page.getByTestId('aiws-canvas-block-shp-d')).toBeVisible()
  /** The Block drawn on top at a world point (what the eye sees). */
  const paintedAt = async (world: { x: number; y: number }) => {
    const p = await screenOf(page, world)
    return page.evaluate(({ x, y }) => document.elementFromPoint(x, y)?.closest('[data-block-id]')?.getAttribute('data-block-id') ?? null, p)
  }
  /** Click a world point and return what got selected (what the hit test picked). */
  const selectedBy = async (world: { x: number; y: number }) => {
    const p = await screenOf(page, world)
    await page.mouse.click(p.x, p.y)
    await expect(page.locator('[data-testid^="aiws-selection-"]')).toHaveCount(1)
    return (await page.locator('[data-testid^="aiws-selection-"]').getAttribute('data-testid'))!.replace('aiws-selection-', '')
  }
  const frameOrder = () => page.locator('[data-testid="aiws-world"] > [data-block-id]').evaluateAll((els) => els.map((el) => el.getAttribute('data-block-id')))
  const ab = { x: 350, y: 300 }
  const cd = { x: 825, y: 295 }
  // siblings: the later order_key is drawn and hit on top
  expect(await paintedAt(ab)).toBe('shp-b')
  expect(await selectedBy(ab)).toBe('shp-b')
  // across depths: a later sibling of the group is above the group's child
  expect(await paintedAt(cd)).toBe('shp-d')
  expect(await selectedBy(cd)).toBe('shp-d')
  // bring A to front: one commit; drawing and hit testing both follow, and no frame moves in the DOM
  const before = await frameOrder()
  const head = await api.headSeq(ALICE, ws.workspace_id)
  const aOnly = await screenOf(page, { x: 240, y: 300 })
  await page.mouse.click(aOnly.x, aOnly.y, { button: 'right' })
  // more than twelve items: "arrange" is a submenu (UI 框架 PRD §10.3)
  await page.getByTestId('aiws-menu-group-arrange').click()
  await page.getByTestId('aiws-menu-front').click()
  await expect.poll(async () => api.headSeq(ALICE, ws.workspace_id)).toBe(head + 1)
  await expect.poll(() => paintedAt(ab)).toBe('shp-a')
  expect(await selectedBy(ab)).toBe('shp-a')
  expect(await frameOrder()).toEqual(before)
  // and send it back
  await page.mouse.click(aOnly.x, aOnly.y, { button: 'right' })
  await page.getByTestId('aiws-menu-group-arrange').click()
  await page.getByTestId('aiws-menu-back').click()
  await expect.poll(() => paintedAt(ab)).toBe('shp-b')
  expect(await selectedBy(ab)).toBe('shp-b')
})

test('UI-P17 the object toolbar in two columns: sixteen buttons without scrolling (design / run joined the pointer group, UI framework PRD Q3); select / pan, the table group with the standard tables, the shape group with the library open beside it', async ({ page, api }) => {
  const ws = await blankCanvas(api, `p17 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const bar = page.getByTestId('aiws-object-toolbar')
  // the sixteen buttons, top to bottom (the collapse handle is not one of them)
  const ids = await bar.locator(':scope > .aiws-tool-group button.aiws-tool').evaluateAll((els) => els.map((el) => el.getAttribute('data-testid')))
  expect(ids).toEqual(['aiws-tool-pointer', 'aiws-run-toggle', 'aiws-tool-pen', 'aiws-tool-insert-shape-text', 'aiws-tool-insert-richtext', 'aiws-tool-insert-asset', 'aiws-tool-table', 'aiws-tool-insert-mindmap',
    'aiws-tool-insert-shape', 'aiws-tool-insert-connector', 'aiws-tool-insert-frame', 'aiws-tool-insert-wish', 'aiws-tool-insert-note', 'aiws-tool-catalog', 'aiws-undo', 'aiws-redo'])
  // no scroll bar at this window height, nor at a lower one
  for (const height of [1000, 760]) {
    await page.setViewportSize({ width: 1600, height })
    await expect.poll(() => bar.evaluate((el) => el.scrollHeight - el.clientHeight)).toBeLessThanOrEqual(0)
  }
  const canvas = page.getByTestId('aiws-canvas')

  // select / pan: the button opens its column; it shows and goes back to the last one used
  await page.getByTestId('aiws-tool-pointer').click()
  const pointerColumn = page.getByTestId('aiws-tool-pointer-column')
  await expect(pointerColumn).toBeVisible()
  const barBox = (await bar.boundingBox())!
  expect((await pointerColumn.boundingBox())!.x).toBeGreaterThan(barBox.x + barBox.width)
  await pointerColumn.getByTestId('aiws-tool-hand').click()
  await expect(pointerColumn).toHaveCount(0)
  await expect(canvas).toHaveAttribute('data-tool', 'hand')
  await page.getByTestId('aiws-tool-pen').click()
  await expect(canvas).toHaveAttribute('data-tool', 'pen')
  await page.getByTestId('aiws-tool-pointer').click()
  await expect(canvas).toHaveAttribute('data-tool', 'hand')
  await expect(pointerColumn.getByTestId('aiws-tool-hand')).toHaveAttribute('aria-pressed', 'true')
  await pointerColumn.getByTestId('aiws-tool-select').click()
  await expect(canvas).toHaveAttribute('data-tool', 'select')

  // the table group: views, then the standard tables (the schemas the system knows)
  await page.getByTestId('aiws-tool-table').click()
  const tableColumn = page.getByTestId('aiws-tool-table-column')
  expect(await tableColumn.locator('button').evaluateAll((els) => els.map((el) => el.getAttribute('data-testid')))).toEqual(
    ['aiws-tool-insert-table', 'aiws-tool-insert-calendar', 'aiws-tool-insert-todo', 'aiws-tool-insert-map', 'aiws-tool-insert-table-todo', 'aiws-tool-insert-table-calendar'])
  await page.screenshot({ path: 'test-results/aiworkspace/p17-table-column.png' })
  // a to-do table: a new standard table shown as a table view; the view keeps no `standard`
  await tableColumn.getByTestId('aiws-tool-insert-table-todo').click()
  await page.mouse.click(700, 300)
  const tables = async () => (await api.outline(ALICE, ws.workspace_id)).filter((e: Json) => e.type_id === 'buckyos.table-source' && e.schema_id === 'buckyos.todo@1')
  await expect.poll(async () => (await tables()).length).toBe(1)
  const [todo] = await tables()
  await expect.poll(async () => (await cells(api, ws.workspace_id, 'sf-p')).length).toBe(1)
  const [view] = await cells(api, ws.workspace_id, 'sf-p')
  expect(view.view_type).toBe('table')
  expect(view.source_id).toBe(todo.entity_id)
  expect((await api.read(ALICE, ws.workspace_id, view.entity_id)).content.payload.config?.standard).toBeUndefined()
  // again: the workspace has one, so it asks — that one in a new view, or a new table
  await page.keyboard.press('Escape')
  await page.getByTestId('aiws-tool-table').click()
  await tableColumn.getByTestId('aiws-tool-insert-table-todo').click()
  await page.mouse.click(700, 700)
  const chooser = page.getByTestId('aiws-source-chooser')
  await expect(chooser.locator('[data-testid^="aiws-source-"]')).toHaveCount(2)
  await chooser.getByTestId(`aiws-source-${todo.entity_id}`).click()
  await expect.poll(async () => (await cells(api, ws.workspace_id, 'sf-p')).map((c: Json) => c.source_id)).toEqual([todo.entity_id, todo.entity_id])
  expect(await tables()).toHaveLength(1)

  // the shape group: the basic shapes first, the libraries in the same column; kept inside the canvas area
  await page.keyboard.press('Escape')
  await page.getByTestId('aiws-tool-insert-shape').click()
  const shapeColumn = page.getByTestId('aiws-tool-shape-picker')
  await expect(shapeColumn.getByTestId('aiws-shape-kind-diamond')).toBeVisible()
  await expect(shapeColumn.getByTestId('aiws-library-select')).toHaveValue('')
  await shapeColumn.getByTestId('aiws-library-select').selectOption('flowchart')
  await expect(shapeColumn.getByTestId('aiws-library-shape-mxgraph.flowchart.decision')).toBeVisible()
  const area = (await canvas.boundingBox())!
  const column = (await shapeColumn.boundingBox())!
  expect(column.y + column.height).toBeLessThanOrEqual(area.y + area.height)
  await page.screenshot({ path: 'test-results/aiworkspace/p17-shape-column.png' })
  await shapeColumn.getByTestId('aiws-library-shape-mxgraph.flowchart.decision').click()
  await page.mouse.click(1100, 300)
  await expect.poll(async () => (await cells(api, ws.workspace_id, 'sf-p')).filter((c: Json) => c.view_type === 'shape').length).toBe(1)
})

test('workspace apps keep two same-title windows, drafts, selections and edits separate', async ({ page, api }) => {
  const title = '同名工作区 ' + Date.now()
  const a = await api.demo(ALICE, 'quarterly', title)
  const b = await api.demo(ALICE, 'quarterly', title)
  const aId = 'aiws-' + a.workspace_id.slice(3)
  const bId = 'aiws-' + b.workspace_id.slice(3)
  const first = workspaceWindow(page, a.workspace_id)
  const second = workspaceWindow(page, b.workspace_id)
  await openCanvas(page, ALICE, a.workspace_id)
  await mainMenu(page, 'aiws-menu-workspace', 'aiws-menu-add-desktop')
  await expect(page.getByTestId('desktop-app-' + aId)).toHaveCount(1)
  await mainMenu(page, 'aiws-menu-workspace')
  await expect(first.getByTestId('aiws-menu-add-desktop')).toBeDisabled()
  await page.keyboard.press('Escape')
  await page.keyboard.press('Escape')
  const links = () => page.evaluate(key => {
    const folder = JSON.parse(localStorage.getItem(key)!) as { entries: Record<string, { text?: string }> }
    return Object.values(folder.entries).flatMap(row => row.text ? [JSON.parse(row.text)] : [])
  }, MOCK_DESKTOP_FOLDER_KEY)
  expect((await links()).filter(link => link.app === aId)).toEqual([{ app: aId }])
  await page.reload({ waitUntil: 'networkidle' })
  await page.getByTestId('desktop-app-' + aId).click()
  await expect(first.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', a.workspace_id)
  await expect(first).toHaveAttribute('data-window-id', new RegExp('\\|' + aId + '\\|'))
  await first.getByTestId('aiws-canvas-block-blk-kpi').click()
  await expect(first.getByTestId('aiws-selection-blk-kpi')).toBeVisible()
  await first.getByTestId('aiws-surface-switch').click()
  await first.getByTestId('aiws-surface-new').click()
  const draft = first.getByLabel('新画布标题')
  await draft.fill('保留在 A 的草稿')
  await first.getByRole('button', { name: /^(Minimize|最小化)$/ }).click()
  await expect(first).toBeHidden()
  await page.getByTestId('desktop-taskbar-avatar').click()
  await page.getByTestId('taskbar-all-apps').click()
  await page.getByTestId('all-apps-search').fill(title)
  for (const id of [aId, bId]) await expect(page.getByTestId('all-apps-item-' + id)).toContainText(id)
  await page.getByTestId('all-apps-item-' + bId).click()
  await expect(second.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', b.workspace_id)
  await expect(second).toHaveAttribute('data-window-id', new RegExp('\\|' + bId + '\\|'))
  await expect(second.getByTestId('aiws-selection-blk-kpi')).toHaveCount(0)
  const name = second.getByTestId('aiws-surface-name')
  const initial = await name.innerText()
  await name.click()
  await second.getByTestId('aiws-surface-name-input').fill('另一个画布名')
  await page.keyboard.press('Enter')
  await expect(name).toHaveText('另一个画布名')
  await second.getByTestId('aiws-canvas-block-blk-kpi').click()
  await page.keyboard.press('Control+z')
  await expect(name).toHaveText(initial)
  const before = (await second.boundingBox())!
  await second.getByTestId('window-drag-' + bId).hover({ position: { x: 150, y: 12 } })
  await page.mouse.down()
  await page.mouse.move(before.x + 90, before.y + 36, { steps: 8 })
  await page.mouse.up()
  const moved = (await second.boundingBox())!
  expect(moved.x).not.toBe(before.x)
  await second.getByTestId('window-resize-bottom-right-' + bId).hover()
  await page.mouse.down()
  await page.mouse.move(moved.x + moved.width - 100, moved.y + moved.height - 80, { steps: 8 })
  await page.mouse.up()
  const resized = (await second.boundingBox())!
  expect(resized.width).toBeLessThan(moved.width)
  expect(resized.height).toBeLessThan(moved.height)
  await openFromAllApps(page, aId)
  await expect(first).toBeVisible()
  await expect(draft).toHaveValue('保留在 A 的草稿')
  await expect(first.getByTestId('aiws-selection-blk-kpi')).toBeVisible()
  await expect(page.getByTestId('aiws-workspace')).toHaveCount(2)
  await page.keyboard.press('Escape')
  await first.getByTestId('window-drag-' + aId).getByRole('button', { name: /^(Close|关闭)$/ }).click()
  await expect(first).toHaveCount(0)
  await expect(second.getByTestId('aiws-workspace')).toBeVisible()
  expect(await second.boundingBox()).toEqual(resized)
})

test('an explicit workspace launch waits for the directory and targets only that canvas', async ({ page, api }) => {
  const a = await api.demo(ALICE, 'quarterly', 'Recent')
  const b = await api.demo(ALICE, 'quarterly', 'Explicit')
  await openCanvas(page, ALICE, a.workspace_id)
  let release!: () => void
  const gate = new Promise<void>(resolve => { release = resolve })
  const opened: string[] = []
  await page.route('**/kapi/aiworkspace', async route => {
    const { method, params } = route.request().postDataJSON()
    if (method === 'ws.list' && !params.joined_zones) await gate
    if (method === 'ws.get_info' && params.record_open) opened.push(params.workspace_id)
    await route.continue()
  })
  const request = new URLSearchParams({ 'open-app': 'aiws-' + b.workspace_id.slice(3), path: '/w/s?id=sf-detail&p.year=2026' })
  await page.goto('/?' + request)
  await expect(page.getByTestId('desktop-app-files')).toBeVisible()
  expect(opened).toEqual([])
  release()
  await expect(workspaceWindow(page, b.workspace_id).getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'sf-detail')
  await expect(page.getByTestId('aiws-workspace')).toHaveCount(1)
  expect(opened).toEqual([b.workspace_id])
  expect(new URL(page.url()).searchParams.has('open-app')).toBe(false)
})

test('a shared workspace can be pinned and added from its taskbar, losing access removes the window but keeps the file', async ({ page, api }) => {
  const ws = await api.demo(BOB, 'quarterly', 'Shared quarterly ' + Date.now())
  const workspace_id = ws.workspace_id
  const appId = 'aiws-' + workspace_id.slice(3)
  const shared = await api.rpc(BOB, 'acl.set', { workspace_id, changes: [{ subject: 'alice', allow: ['read'] }] })
  expect(shared.ok).toBe(true)
  await page.addInitScript(() => { for (const type of ['phone', 'pad', 'pc']) localStorage.setItem(`buckyos.mock.desktop-state.${type}/taskbar`, JSON.stringify({ v: 1, pinned: true })) })
  await openCanvas(page, ALICE, workspace_id)
  const task = page.getByTestId('taskbar-app-' + appId)
  await expect(page.getByTestId('taskbar-app-running-' + appId)).toBeVisible()
  await task.click({ button: 'right' })
  await page.getByTestId('taskbar-menu-pin-app').click()
  await task.click({ button: 'right' })
  await page.getByTestId('taskbar-menu-desktop').click()
  await expect(page.getByTestId('desktop-app-' + appId)).toHaveCount(1)
  const win = workspaceWindow(page, workspace_id)
  await win.getByTestId('window-drag-' + appId).getByRole('button', { name: /^(Close|关闭)$/ }).click()
  await expect(win).toHaveCount(0)
  await expect(task).toBeVisible()
  await task.click()
  await expect(win.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', workspace_id)
  const revoked = await api.rpc(BOB, 'acl.set', { workspace_id, changes: [{ subject: 'alice', allow: [], deny: [] }] })
  expect(revoked.ok).toBe(true)
  await page.evaluate(() => window.dispatchEvent(new Event('focus')))
  await expect(win).toHaveCount(0)
  await expect(task).toHaveCount(0)
  await expect(page.getByTestId('desktop-app-' + appId)).toHaveCount(0)
  await expect(page.getByTestId('desktop-unavailable-' + appId)).toHaveCount(1)
})
