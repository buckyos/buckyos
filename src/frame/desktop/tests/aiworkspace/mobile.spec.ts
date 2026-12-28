/* UI improvement §16 (UI-M01…M07), UI 框架 PRD §6: the canvas on a phone. An emulated Pixel 7 (touch, small screen)
 * opens a workspace in its tab: a free canvas in view mode under the phone's title zone (the system's one title row:
 * the canvas and workspace names, the picker, the phone's main menu in its "more"), and Miro-style touch gestures driven through real multi-touch input (CDP), not synthetic DOM
 * events; a flow page in edit mode (§16.5). What the phone does to the view is asserted on the camera transform; that it
 * leaves the shared work state alone, through a desktop. */

import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { devices, type CDPSession, type Page } from '@playwright/test'
import { expect, expectAllCommitted, openPhoneMenu, openWorkspacePage, phoneMoreEntries, phoneRow, test, type Api } from './fixtures'

const ALICE = 'tok-alice'
// eslint-disable-next-line @typescript-eslint/no-unused-vars -- the browser comes from the project, the rest is the phone
const { defaultBrowserType, ...pixel } = devices['Pixel 7']
test.use(pixel)

interface Point { x: number; y: number }

/** Fingers on the screen, in page coordinates (one touch event per call, like a real digitizer). */
class Fingers {
  private readonly cdp: CDPSession
  constructor(cdp: CDPSession) { this.cdp = cdp }
  static async of(page: Page) { return new Fingers(await page.context().newCDPSession(page)) }
  down(...points: Point[]) { return this.cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: points.map((p, id) => ({ x: p.x, y: p.y, id })) }) }
  move(...points: Point[]) { return this.cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: points.map((p, id) => ({ x: p.x, y: p.y, id })) }) }
  up() { return this.cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] }) }
  async tap(p: Point) { await this.down(p); await this.up() }
  /** Drag the given fingers from `from` to `to` in `steps` frames, then rest (no flick) unless `flick`. */
  async drag(page: Page, from: Point[], to: Point[], { steps = 8, flick = false } = {}) {
    await this.down(...from)
    for (let i = 1; i <= steps; i += 1) {
      await this.move(...from.map((f, n) => ({ x: f.x + ((to[n].x - f.x) * i) / steps, y: f.y + ((to[n].y - f.y) * i) / steps })))
      await page.waitForTimeout(16)
    }
    if (!flick) await page.waitForTimeout(150)
    await this.up()
  }
}

/** "more" of the phone's title row, then the entries by test id, each a tap (a group opens as a sheet, one level in). */
const phoneMenu = (page: Page, ...testIds: string[]) => openPhoneMenu(page, testIds)

/** What the title row's "more" lists of the screen's menu (its first level), closed again. */
async function moreEntries(page: Page): Promise<string[]> {
  await phoneRow(page).getByTestId('mobile-header-more').tap()
  const entries = await phoneMoreEntries(page)
  await page.keyboard.press('Escape')
  await expect(page.locator('[data-menu-source]')).toHaveCount(0)
  return entries
}

const zoomOf = async (page: Page) => Number(await page.getByTestId('aiws-canvas').getAttribute('data-zoom'))

async function openOnPhone(page: Page, workspaceId: string) {
  await openWorkspacePage(page, ALICE, workspaceId)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')
  await expect(page.getByTestId('aiws-canvas')).toBeVisible()
}

/** The camera as the world layer shows it: screen = origin + world × zoom (page coordinates). */
async function camera(page: Page) {
  const box = (await page.getByTestId('aiws-canvas').boundingBox())!
  const m = await page.getByTestId('aiws-world').evaluate((el) => new DOMMatrix(getComputedStyle(el).transform))
  return { zoom: m.a, toScreen: (w: Point) => ({ x: box.x + m.e + w.x * m.a, y: box.y + m.f + w.y * m.d }), toWorld: (s: Point) => ({ x: (s.x - box.x - m.e) / m.a, y: (s.y - box.y - m.f) / m.d }), box }
}

/** Wait until the camera stopped moving (animations and glides end), then read it. */
async function settled(page: Page) {
  let previous = ''
  await expect.poll(async () => {
    const now = await page.getByTestId('aiws-world').evaluate((el) => getComputedStyle(el).transform)
    const still = now === previous
    previous = now
    return still
  }, { intervals: [120] }).toBe(true)
  return camera(page)
}

type Camera = Awaited<ReturnType<typeof camera>>

/** The Blocks of the quarterly demo's first canvas (world rectangles). */
const BLOCKS = [{ x: 40, y: 40, w: 900, h: 120 }, { x: 40, y: 190, w: 900, h: 420 }, { x: 980, y: 190, w: 420, h: 300 }, { x: 980, y: 40, w: 420, h: 130 }, { x: 960, y: 520, w: 1100, h: 820 }]

/** A screen point over blank canvas, clear of the toolbar and the status area. */
function blankSpot(cam: Camera): Point {
  for (let y = cam.box.y + 120; y < cam.box.y + cam.box.height - 100; y += 16) {
    for (let x = cam.box.x + 40; x < cam.box.x + cam.box.width - 40; x += 16) {
      const w = cam.toWorld({ x, y })
      if (!BLOCKS.some((b) => w.x > b.x - 20 && w.x < b.x + b.w + 20 && w.y > b.y - 20 && w.y < b.y + b.h + 20)) return { x, y }
    }
  }
  throw new Error('no blank canvas on screen')
}

function quarterly(api: Api, title: string) {
  return api.demo(ALICE, 'quarterly', title)
}

test('UI-M01 a phone opens the canvas in view mode under its title zone, the system\'s one title row: the canvas over the workspace, the picker, its main menu; it writes nothing a desktop would inherit except the canvas it chose', async ({ page, api, browser }) => {
  const ws = await quarterly(api, `phone ${Date.now()}`)
  await openOnPhone(page, ws.workspace_id)
  const viewport = page.viewportSize()!

  // view mode only, the phone's title zone (UI 框架 PRD §6.1): no desktop title zone, collaboration zone or object toolbar
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-phone', 'true')
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-mode', 'view')
  await expect(page.getByTestId('aiws-main-toolbar')).toHaveCount(0)
  await expect(page.getByTestId('aiws-view-toolbar')).toHaveCount(0)
  await expect(page.getByTestId('aiws-object-toolbar')).toHaveCount(0)
  // one title row, the page's own on this origin (mobile-app-frame TODO T4.2): the canvas over the workspace, the picker
  // and the main menu in its "more"; the workspace draws no bar of its own
  const header = phoneRow(page)
  await expect(header).toHaveCount(1)
  await expect(header.getByTestId('mobile-header-title')).toHaveText('经营分析')
  await expect(header.getByTestId('mobile-header-subtitle')).toContainText('phone')
  for (const id of ['mobile-header-back', 'mobile-header-list', 'mobile-header-more']) {
    const b = (await header.getByTestId(id).boundingBox())!
    expect(b.x, id).toBeGreaterThanOrEqual(0)
    expect(b.x + b.width, id).toBeLessThanOrEqual(viewport.width)
  }
  for (const gone of ['aiws-phone-tools', 'aiws-main-menu', 'aiws-surface-switch']) await expect(page.getByTestId(gone), gone).toHaveCount(0)

  // a first visit on the phone shows the whole canvas (zoomed out to fit, never above 100%)
  const first = await settled(page)
  expect(first.zoom).toBeLessThan(1)
  for (const id of ['blk-intro', 'blk-frame', 'blk-kpi']) {
    const b = (await page.getByTestId(`aiws-canvas-block-${id}`).boundingBox())!
    expect(b.x, id).toBeGreaterThanOrEqual(0)
    expect(b.x + b.width, id).toBeLessThanOrEqual(viewport.width)
  }

  // the picker over the screen below the row (UI 框架 PRD §4.1.1): a phone makes flow pages and folders (§6.5, Q9), every
  // row has its menu
  await header.getByTestId('mobile-header-title-button').tap()
  await expect(header.getByTestId('mobile-header-title-button')).toHaveAttribute('aria-expanded', 'true')
  const list = page.getByTestId('aiws-surface-list')
  await expect(list).toBeVisible()
  expect((await list.getByTestId('aiws-phone-note').boundingBox())!.y).toBeGreaterThanOrEqual((await header.boundingBox())!.height)
  await expect(list.getByTestId('aiws-phone-note')).toBeVisible()
  await expect(list.getByTestId('aiws-surface-new')).toContainText('新建流式页')
  await expect(list.getByTestId('aiws-surface-new-folder')).toBeVisible()
  await expect(list.getByTestId('aiws-surface-more-sf-detail')).toBeVisible()
  const listBox = (await list.boundingBox())!
  expect(listBox.x + listBox.width).toBeLessThanOrEqual(viewport.width)
  await list.getByTestId('aiws-surface-item-sf-detail').getByRole('menuitem').tap()
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'sf-detail')
  await expect(header.getByTestId('mobile-header-title')).toHaveText('数据明细')
  await expect(list).toHaveCount(0)

  // the phone's own viewport: zoom with the menu's 视图; a desktop afterwards still edits, at its own viewport
  await phoneMenu(page, 'aiws-menu-view', 'aiws-menu-zoom', 'aiws-menu-zoom-25')
  await expect.poll(() => zoomOf(page)).toBe(0.25)
  await page.waitForTimeout(1500) // the user work state goes out after 0.8 s
  // a desktop of its own: a context made in this file starts from the phone it uses (Pixel 7: touch, a phone's screen)
  const desktop = await browser.newContext({ userAgent: devices['Desktop Chrome'].userAgent, isMobile: false, hasTouch: false, deviceScaleFactor: 1,
    viewport: { width: 1600, height: 1000 }, screen: { width: 1600, height: 1000 } })
  const other = await desktop.newPage()
  await openWorkspacePage(other, ALICE, ws.workspace_id)
  await expect(other.getByTestId('aiws-workspace')).not.toHaveAttribute('data-phone', 'true')
  await expect(other.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'sf-detail')
  await expect(other.getByTestId('aiws-canvas')).toHaveAttribute('data-mode', 'edit')
  await expect(other.getByTestId('aiws-main-toolbar')).toBeVisible()
  await expect(other.getByTestId('aiws-zoom')).toHaveText('100%')
  await desktop.close()

  // Back closes the picker; at the canvas it goes back to the workspace list
  await header.getByTestId('mobile-header-title-button').tap()
  await expect(list).toBeVisible()
  await header.getByTestId('mobile-header-back').tap()
  await expect(list).toHaveCount(0)
  await expect(page.getByTestId('aiws-canvas')).toBeVisible()
  await header.getByTestId('mobile-header-back').tap()
  await expect(page.getByTestId('aiws-list')).toBeVisible({ timeout: 30_000 })
  await expect.poll(() => new URL(page.url()).pathname).toBe('/workspace')
})

test('UI-M02 touch gestures on the phone canvas: pan and glide, pinch, double tap, two-finger tap, tap to select, long press, scrolling a selected Block', async ({ page, api }) => {
  const ws = await quarterly(api, `gestures ${Date.now()}`)
  // enough rows that the sales table scrolls inside its Block
  const more = Array.from({ length: 40 }, (_, i) => ({ record_id: `x-${i}`, values: { region: '西南', product: `型号 ${i}`, revenue: 1000 + i, cost: 500, target: 1000, prev: 900 } }))
  expect((await api.commit(ALICE, ws, [{ op: 'table.insert_records', source_id: 'sales', records: more }])).status).toBe('accepted')
  await openOnPhone(page, ws.workspace_id)
  const seq = await api.headSeq(ALICE, ws.workspace_id)
  const fingers = await Fingers.of(page)

  // one finger pans; the world point under the finger follows it
  let cam = await settled(page)
  const start = blankSpot(cam)
  const grabbed = cam.toWorld(start)
  await fingers.drag(page, [start], [{ x: start.x - 60, y: start.y - 120 }])
  cam = await settled(page)
  const after = cam.toScreen(grabbed)
  expect(Math.abs(after.x - (start.x - 60))).toBeLessThan(3)
  expect(Math.abs(after.y - (start.y - 120))).toBeLessThan(3)

  // a flick glides on after the finger lifts
  const flickFrom = blankSpot(cam)
  const flicked = cam.toWorld(flickFrom)
  await fingers.drag(page, [flickFrom], [{ x: flickFrom.x, y: flickFrom.y + 90 }], { steps: 3, flick: true })
  const lifted = (await camera(page)).toScreen(flicked)
  cam = await settled(page)
  expect(cam.toScreen(flicked).y - lifted.y).toBeGreaterThan(20)

  // pinch: three times the finger distance is three times the zoom, about the midpoint
  cam = await settled(page)
  const zoom0 = cam.zoom
  const mid = { x: cam.box.x + cam.box.width / 2, y: cam.box.y + cam.box.height / 2 }
  const anchor = cam.toWorld(mid)
  await fingers.drag(page, [{ x: mid.x - 30, y: mid.y }, { x: mid.x + 30, y: mid.y }], [{ x: mid.x - 90, y: mid.y }, { x: mid.x + 90, y: mid.y }], { steps: 10 })
  cam = await settled(page)
  expect(cam.zoom / zoom0).toBeGreaterThan(2.8)
  expect(cam.zoom / zoom0).toBeLessThan(3.2)
  const kept = cam.toScreen(anchor)
  expect(Math.abs(kept.x - mid.x)).toBeLessThan(4)
  expect(Math.abs(kept.y - mid.y)).toBeLessThan(4)
  expect(Math.abs(await zoomOf(page) - cam.zoom)).toBeLessThan(0.01)

  // two-finger tap zooms out ×2 about the fingers; double tap on a blank spot zooms in ×2 there
  const zoom1 = cam.zoom
  await fingers.down({ x: mid.x - 30, y: mid.y }, { x: mid.x + 30, y: mid.y })
  await fingers.up()
  cam = await settled(page)
  expect(cam.zoom / zoom1).toBeCloseTo(0.5, 2)
  const spot = blankSpot(cam)
  const spotWorld = cam.toWorld(spot)
  const zoom2 = cam.zoom
  await fingers.tap(spot)
  await fingers.tap(spot)
  cam = await settled(page)
  expect(cam.zoom / zoom2).toBeCloseTo(2, 2)
  const still = cam.toScreen(spotWorld)
  expect(Math.abs(still.x - spot.x)).toBeLessThan(2)
  expect(Math.abs(still.y - spot.y)).toBeLessThan(2)

  // double tap on a Block zooms to it (no editing in view mode); first the whole canvas again, from the menu's 视图
  await phoneMenu(page, 'aiws-menu-view', 'aiws-menu-fit-all')
  cam = await settled(page)
  const sales = cam.toScreen({ x: 40 + 450, y: 190 + 60 })
  await fingers.tap(sales)
  await fingers.tap(sales)
  cam = await settled(page)
  const fitted = (await page.getByTestId('aiws-canvas-block-blk-sales').boundingBox())!
  expect(Math.abs(fitted.width - (cam.box.width - 24 - 48))).toBeLessThan(4)
  expect(fitted.x).toBeGreaterThanOrEqual(cam.box.x)
  await expect(page.locator('.aiws-frame-block.is-editing')).toHaveCount(0)

  // a tap selects the Block under the finger (its context window shows, UI 框架 PRD §6.4); a tap on a blank spot clears it
  await page.waitForTimeout(400)
  const center = { x: fitted.x + fitted.width / 2, y: fitted.y + fitted.height / 2 }
  const scroller = page.getByTestId('aiws-canvas-block-blk-sales').locator('.aiws-table-scroll')
  await fingers.tap({ x: center.x, y: (fitted.y + (await scroller.boundingBox())!.y) / 2 })
  await expect(page.getByTestId('aiws-selection-blk-sales')).toBeVisible()
  await expect(page.getByTestId('aiws-ctxwin')).toBeVisible()
  await expect(page.getByTestId('aiws-near-toolbar')).toHaveCount(0)
  // the selected table scrolls under one finger; the camera stays
  expect(await scroller.evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(true)
  const reference = { x: 490, y: 400 }
  const before = (await camera(page)).toScreen(reference)
  await fingers.drag(page, [{ x: center.x, y: center.y + 60 }], [{ x: center.x, y: center.y - 60 }])
  expect(await scroller.evaluate((el) => el.scrollTop)).toBeGreaterThan(50)
  const unmoved = (await settled(page)).toScreen(reference)
  expect(Math.abs(unmoved.y - before.y)).toBeLessThan(1)
  await page.waitForTimeout(400)
  const blank = (await camera(page)).toScreen({ x: 40 + 450, y: 190 + 420 + 40 })
  await fingers.tap(blank)
  await expect(page.getByTestId('aiws-selection-blk-sales')).toHaveCount(0)

  // a long press opens the Block's context menu (inside the screen), selecting the Block
  await page.waitForTimeout(400)
  await fingers.down(center)
  await page.waitForTimeout(700)
  await fingers.up()
  const menu = page.getByTestId('aiws-context-menu')
  await expect(menu).toBeVisible()
  await expect(menu.getByTestId('aiws-menu-relations')).toBeVisible()
  await expect(menu.getByTestId('aiws-menu-copy')).toHaveCount(0)
  await expect(page.getByTestId('aiws-selection-blk-sales')).toBeVisible()
  const menuBox = (await menu.boundingBox())!
  expect(menuBox.x + menuBox.width).toBeLessThanOrEqual(page.viewportSize()!.width)
  await menu.getByTestId('aiws-menu-relations').tap()
  await expect(page.locator('[data-testid="aiws-side-panel"][data-tab="relations"]')).toBeVisible()
  // no gesture wrote the document
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(seq)
})

test('UI-M03 the guide on a phone (第三期规划 §7.3): offered in the phone\'s menu, taps turn its pages, the canvas stays put', async ({ page, api }) => {
  const ws = await api.rpc(ALICE, 'ws.create', { title: `m03 ${Date.now()}` }) as { workspace_id: string; epoch: string }
  const fixture = JSON.parse(readFileSync(resolve('../aiworkspace/fixtures/presentation/commits.json'), 'utf8')) as { commits: { operations: Record<string, unknown>[] }[] }
  for (const [index, commit] of fixture.commits.entries()) expect((await api.commit(ALICE, ws, commit.operations, `presentation/${index + 1}`)).status).toBe('accepted')
  await openOnPhone(page, ws.workspace_id)
  // the phone's menu (UI 框架 PRD §6.1): 协作 → 使用引导 ▸ → the guide
  await phoneMenu(page, 'aiws-menu-collab', 'aiws-menu-guides')
  await page.getByTestId('aiws-main-menu-list').locator('.aiws-menu-phone > .aiws-menu-entry > button[role="menuitem"]').first().tap()
  await expect(page.getByTestId('aiws-guide')).toHaveAttribute('data-step', 'g1')
  await page.screenshot({ path: 'test-results/aiworkspace-presentation/m03-guide.png' })
  await page.getByTestId('aiws-guide-next').tap()
  await expect(page.getByTestId('aiws-guide')).toHaveAttribute('data-step', 'g2')
  await page.getByTestId('aiws-guide-close').tap()
  await expect(page.getByTestId('aiws-guide')).toHaveCount(0)
})

test('UI-M04 notes on a phone: a public link guest long-presses blank canvas, writes the note and finds it where it asked; the menu\'s 评论 comments on the selection', async ({ page, api }) => {
  const ws = await quarterly(api, `m04 ${Date.now()}`)
  // public: anonymous access on and `@guest` reading and commenting (权限需求 §4.2)
  await api.rpc(ALICE, 'acl.set_anonymous', { workspace_id: ws.workspace_id, enabled: true })
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: '@guest', allow: ['read', 'comment'] }] })
  await openWorkspacePage(page, { guest: true }, ws.workspace_id)
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-mode', 'view')
  // who this guest is: the "me" row of the online members, from the status bar (UI 框架 PRD §6.1)
  const online = page.getByTestId('aiws-status-online')
  await online.tap()
  const members = page.getByTestId('aiws-members-sheet')
  await expect(members).toBeVisible()
  const workspace = (await page.getByTestId('aiws-workspace').boundingBox())!
  const panel = (await members.boundingBox())!
  const backdrop = members.locator('..')
  expect(await backdrop.boundingBox()).toEqual(workspace)
  expect(panel.x).toBeCloseTo(workspace.x, 0)
  expect(panel.width).toBeCloseTo(workspace.width, 0)
  expect(panel.y + panel.height).toBeCloseTo(workspace.y + workspace.height, 0)
  const principal = await members.getByTestId('aiws-member-me').getAttribute('data-principal')
  expect(principal).toMatch(/guest/)
  const guestName = members.getByTestId('aiws-guest-name')
  await guestName.tap()
  await expect(guestName).toBeFocused()
  await members.getByTestId('aiws-members-sheet-close').tap()
  await expect(online).toHaveAttribute('aria-expanded', 'false')
  await online.tap()
  await backdrop.tap({ position: { x: 8, y: 8 } })
  await expect(members).toHaveCount(0)
  const fingers = await Fingers.of(page)
  const notes = async () => (await api.outline(ALICE, ws.workspace_id)).filter((e: { type_id: string; view_type?: string; parent_id: string }) => e.type_id === 'buckyos.cell' && e.view_type === 'note' && e.parent_id === 'sf-analysis')
  const seq = await api.headSeq(ALICE, ws.workspace_id)

  // a long press on blank canvas offers a note there; it is written first, then placed where the finger was
  const cam = await settled(page)
  const spot = blankSpot(cam)
  const world = cam.toWorld(spot)
  await fingers.down(spot)
  await page.waitForTimeout(700)
  await fingers.up()
  const menu = page.getByTestId('aiws-context-menu')
  await expect(menu.getByTestId('aiws-menu-insert-note')).toHaveText('添加便签')
  await page.screenshot({ path: 'test-results/aiworkspace-mobile/m04-menu.png' })
  await menu.getByTestId('aiws-menu-insert-note').tap()
  const draft = page.getByTestId('aiws-note-draft')
  await expect(draft).toBeVisible()
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(seq)
  await draft.getByLabel('便签内容').fill('手机上的便签')
  await page.screenshot({ path: 'test-results/aiworkspace-mobile/m04-draft.png' })
  await draft.getByTestId('aiws-note-draft-save').tap()
  await expect.poll(async () => (await notes()).length).toBe(1)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(seq + 1)
  const [placed] = await notes()
  expect(Math.abs(placed.placement.x - world.x)).toBeLessThan(3)
  expect(Math.abs(placed.placement.y - world.y)).toBeLessThan(3)
  const sheet = (await api.read(ALICE, ws.workspace_id, placed.source_id)).content.payload
  expect([sheet.body, sheet.kind, sheet.author]).toEqual(['手机上的便签', 'note', principal])
  // the drawer closes on a phone: the note is on the canvas
  await expect(page.getByTestId('aiws-side-panel')).toHaveCount(0)
  const paper = page.getByTestId(`aiws-note-${placed.source_id}`)
  await expect(paper).toContainText('手机上的便签')
  await page.screenshot({ path: 'test-results/aiworkspace-mobile/m04-placed.png' })

  await settled(page)
  const bounds = (await paper.boundingBox())!
  const center = { x: bounds.x + bounds.width / 2, y: bounds.y + bounds.height / 2 }
  await fingers.down(center)
  await page.waitForTimeout(650)
  await fingers.move({ x: center.x + 40, y: center.y + 20 })
  await fingers.up()
  await expect.poll(async () => (await notes())[0].placement.x).toBeGreaterThan(placed.placement.x)
  await expect(page.getByTestId(`aiws-selection-${placed.entity_id}`)).toBeVisible()
  await phoneMenu(page, 'aiws-menu-collab', 'aiws-menu-annotate')
  await expect(page.getByTestId('aiws-discussion')).toContainText('手机上的便签')
  await expect(page.getByTestId('aiws-discussion')).not.toContainText(principal!)
  await expect(page.getByTestId('aiws-side-panel')).toHaveCount(0)
  await page.screenshot({ path: 'test-results/aiworkspace-mobile/m04-annotate.png' })
})

test('a sticky note on a phone pans with a swipe, moves after a hold and opens its discussion on tap', async ({ page, api }) => {
  const ws = await api.freeCanvas(ALICE, 'Hold to move ' + Date.now())
  const placement = { x: 120, y: 120, w: 220, h: 160 }
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'n', type_id: 'buckyos.annotation', parent_id: 'free-content', order_key: 'a', payload: { kind: 'note', body: '记得带上材料' } },
    { op: 'entity.create', entity_id: 'card', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement, payload: { view: { type: 'note', version: 2 }, source_ref: { entity_id: 'n' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await openOnPhone(page, ws.workspace_id)
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-mode', 'view')
  await expect(page.getByTestId('aiws-note-n')).toBeVisible()
  const fingers = await Fingers.of(page)
  const center = { x: 230, y: 200 }
  const start = (await settled(page)).toScreen(center)
  await fingers.drag(page, [start], [{ x: start.x + 35, y: start.y }])
  const cam = await settled(page)
  const from = cam.toScreen(center)
  expect(from.x).toBeGreaterThan(start.x + 20)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(made.seq)
  await fingers.down(from)
  await page.waitForTimeout(650)
  const preview = { x: from.x + 40, y: from.y + 30 }
  await fingers.move(preview)
  await fingers.down(preview, { x: from.x - 60, y: from.y })
  await fingers.up()
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(made.seq)
  await fingers.down(from)
  await page.waitForTimeout(650)
  await fingers.move({ x: from.x - 50, y: from.y + 40 })
  await fingers.up()
  await expect(page.getByTestId('aiws-context-menu')).toHaveCount(0)
  await expect(page.getByTestId('aiws-discussion')).toHaveCount(0)
  await expect.poll(() => api.headSeq(ALICE, ws.workspace_id)).toBe(made.seq + 1)
  const moved = (await api.outline(ALICE, ws.workspace_id)).find((e: { entity_id: string }) => e.entity_id === 'card').placement
  expect(moved).toMatchObject({ w: placement.w, h: placement.h })
  expect(Math.abs(moved.x - placement.x + 50 / cam.zoom)).toBeLessThan(2)
  expect(Math.abs(moved.y - placement.y - 40 / cam.zoom)).toBeLessThan(2)
  await page.getByTestId('aiws-ctxwin-inspector').tap()
  const looks = page.getByTestId('aiws-note-looks')
  await looks.getByRole('button').filter({ has: page.locator('[data-look="tape"]') }).tap()
  await expect(page.getByTestId('aiws-note-n')).toHaveAttribute('data-look', 'tape')
  await page.getByTestId('aiws-props-close').tap()
  await page.getByTestId('aiws-note-replies-n').tap()
  await expect(page.getByTestId('aiws-discussion')).toContainText('记得带上材料')
  await page.getByTestId('aiws-annotations-filter-clear').tap()
  await expect(page.getByTestId('aiws-discussion')).toHaveCount(0)
})

test('UI-M05 a mind map on a phone (脑图 R14): read and fold only — a tap selects a node, its fold handle folds the branch, nothing is written', async ({ page, api }) => {
  const ws = await api.rpc(ALICE, 'ws.create', { title: `phone mindmap ${Date.now()}` }) as { workspace_id: string; epoch: string }
  const fixture = JSON.parse(readFileSync(resolve('../aiworkspace/fixtures/mindmap/commits.json'), 'utf8')) as { commits: { operations: Record<string, unknown>[] }[] }
  for (const commit of fixture.commits.slice(0, 3)) expect((await api.commit(ALICE, ws, commit.operations) as { status: string }).status).toBe('accepted')
  await api.rpc(ALICE, 'ws.set_user_state', { workspace_id: ws.workspace_id, entries: { 'surface:active': 's-mind' } })
  await openOnPhone(page, ws.workspace_id)
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-mode', 'view')
  const fingers = await Fingers.of(page)
  const seq = (await api.rpc(ALICE, 'ws.get_info', { workspace_id: ws.workspace_id })).head_seq
  await expect(page.getByTestId('aiws-canvas-block-right-3')).toBeVisible()
  const node = (await page.getByTestId('aiws-canvas-block-right-3').boundingBox())!
  await fingers.tap({ x: node.x + node.width / 2, y: node.y + node.height / 2 })
  await expect(page.getByTestId('aiws-selection-right-3')).toBeVisible()
  const fold = (await page.getByTestId('aiws-fold-right-3').boundingBox())!
  await fingers.tap({ x: fold.x + fold.width / 2, y: fold.y + fold.height / 2 })
  await expect(page.getByTestId('aiws-canvas-block-right-3-1')).toHaveCount(0)
  await expect(page.getByTestId('aiws-fold-right-3')).toHaveText('3')
  // view mode: no editing tools, no commit
  await expect(page.getByTestId('aiws-near-mindmap-add-child')).toHaveCount(0)
  expect((await api.rpc(ALICE, 'ws.get_info', { workspace_id: ws.workspace_id })).head_seq).toBe(seq)
})

test('UI-M06 extension controls on a phone (扩展控件 M6; 控件机制 G22, H3): they run — an HTML control by itself, a tap elsewhere does not stop it, a composite lays out; looking writes nothing', async ({ page, api }) => {
  const ws = await api.freeCanvas(ALICE, `phone ext ${Date.now()}`)
  const card = await api.build(ALICE, ws.workspace_id, 'hello-card')
  const board = await api.build(ALICE, ws.workspace_id, 'hello-board')
  const task = { op: 'entity.create', entity_id: 'task', type_id: 'buckyos.record', parent_id: 'data', order_key: 't', name: 'task',
    payload: { schema: { properties: [{ key: 'title', name: 'title', type: 'text' }, { key: 'status', name: 'status', type: 'text' }] }, props: { title: 'Phone', status: 'open' } } }
  const cell = (id: string, parent: string, placement: Record<string, unknown>, slot?: string) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: parent, order_key: 'm', placement,
    payload: { view: { type: 'html' }, def_ref: { entity_id: card.def_entity_id }, bindings: { task: { entity_id: 'task' } }, ...(slot ? { slot } : {}) } })
  expect((await api.commit(ALICE, ws, [task, cell('hc', 'free', { x: 20, y: 20, w: 240, h: 120 }),
    { op: 'entity.create', entity_id: 'board', type_id: 'buckyos.container', parent_id: 'free', order_key: 'b', placement: { x: 20, y: 200, w: 'auto', h: 'auto' }, payload: { kind: 'composite', def_ref: { entity_id: board.def_entity_id } } },
    cell('bc', 'board', { x: 'auto', y: 'auto', w: 240, h: 120 }, 'cards')])).status).toBe('accepted')
  await openOnPhone(page, ws.workspace_id)
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-mode', 'view')
  const seq = (await api.rpc(ALICE, 'ws.get_info', { workspace_id: ws.workspace_id })).head_seq
  // phones run controls like any view mode (G22): HTML controls by themselves (owner 11-12), one in a composite's slot too
  await expect(page.getByTestId('aiws-html-active-hc')).toBeVisible()
  await expect(page.getByTestId('aiws-html-active-bc')).toBeVisible()
  await expect(page.locator('.aiws-html-frame')).toHaveCount(2)
  await expect(page.frameLocator('.aiws-html-frame').first().locator('#title')).toHaveText('Phone')
  // a tap on the empty canvas selects nothing and stops nothing
  const fingers = await Fingers.of(page)
  const viewport = page.viewportSize()!
  await fingers.tap({ x: viewport.width - 30, y: viewport.height - 120 })
  await page.waitForTimeout(500)
  await expect(page.locator('.aiws-html-frame')).toHaveCount(2)
  await expect(page.getByTestId('aiws-html-active-hc')).toBeVisible()
  await expect(page.getByTestId('aiws-composite-chrome-board')).toBeVisible()
  expect((await api.rpc(ALICE, 'ws.get_info', { workspace_id: ws.workspace_id })).head_seq).toBe(seq)
})

test('UI-M07 a phone edits a flow page (§16.5): typing in place, ＋ inserts above, ⋮⋮ moves (menu or finger) and deletes, undo leading the title row\'s menu; a free canvas stays view only', async ({ page, api }) => {
  const ws = await api.sample(ALICE, `phone flow ${Date.now()}`)
  // a free canvas after the page
  expect((await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'free-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'z', payload: { kind: 'folder', system: 'surface_content', surface_id: 'free', title: 'Free' } },
    { op: 'entity.create', entity_id: 'free', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'z', payload: { kind: 'surface', layout: { mode: 'free' }, title: 'Free', content_folder_id: 'free-content' } },
  ])).status).toBe('accepted')
  const order = async () => ((await api.children(ALICE, ws.workspace_id, 'surface-main')) as { entity_id: string; type_id: string }[])
    .filter((child) => child.type_id === 'buckyos.cell').map((child) => child.entity_id)
  const frame = (id: string) => page.getByTestId(`aiws-cell-frame-${id}`)
  const viewport = page.viewportSize()!
  await openWorkspacePage(page, ALICE, ws.workspace_id)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')

  // the page opens in edit mode under the phone's title row; undo and redo lead its menu once there is something to undo
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-phone', 'true')
  await expect(page.getByTestId('aiws-flow')).toHaveAttribute('data-mode', 'edit')
  await expect(page.getByTestId('aiws-main-toolbar')).toHaveCount(0)
  await expect(page.getByTestId('aiws-object-toolbar')).toHaveCount(0)
  await expect(page.getByTestId('aiws-phone-tools')).toHaveCount(0)
  const header = phoneRow(page)
  expect(await moreEntries(page)).not.toContain('aiws-menu-undo')
  // the first Block starts below the row
  expect((await frame('cell-notes').boundingBox())!.y).toBeGreaterThanOrEqual((await header.boundingBox())!.height)
  await expect(page.getByTestId('aiws-flow-continue')).toBeVisible()
  // both handles sit in the left margin, on the screen
  for (const id of ['aiws-flow-plus-cell-notes', 'aiws-flow-handle-cell-notes']) {
    const b = (await page.getByTestId(id).boundingBox())!
    expect(b.x, id).toBeGreaterThanOrEqual(0)
    expect(b.x + b.width, id).toBeLessThanOrEqual((await frame('cell-notes').boundingBox())!.x + 1)
  }
  await page.screenshot({ path: 'test-results/aiworkspace-mobile/m07-page.png' })

  // a tap puts the caret in the text; typing reaches the document
  await page.getByTestId('aiws-richtext-notes').locator('[data-block-id="n-end"]').tap()
  await page.keyboard.press('End')
  await page.keyboard.press('Enter')
  await page.keyboard.type('typed on a phone')
  await expect.poll(async () => JSON.stringify(await api.ast(ALICE, ws.workspace_id, 'notes'))).toContain('typed on a phone')

  // the Block being edited shows ＋ on the line above it: it inserts before the Block; its menu stays on the screen
  await expect(page.getByTestId('aiws-flow-plus-cell-notes')).toBeVisible()
  await expect(page.getByTestId('aiws-flow-plus-cell-all-tasks')).toBeHidden()
  const notesPlus = (await page.getByTestId('aiws-flow-plus-cell-notes').boundingBox())!
  const notesGrip = (await page.getByTestId('aiws-flow-handle-cell-notes').boundingBox())!
  expect(Math.abs(notesPlus.x - notesGrip.x)).toBeLessThan(1)
  expect(notesPlus.y + notesPlus.height).toBeLessThanOrEqual(notesGrip.y + 1)
  await page.getByTestId('aiws-flow-plus-cell-notes').tap()
  const addMenu = page.getByTestId('aiws-flow-add-menu')
  await expect(addMenu).toBeVisible()
  const addBox = (await addMenu.boundingBox())!
  expect(addBox.x).toBeGreaterThanOrEqual(0)
  expect(addBox.x + addBox.width).toBeLessThanOrEqual(viewport.width)
  await addMenu.getByTestId('aiws-flow-add-table').tap()
  await expect.poll(async () => (await order()).length).toBe(6)
  const added = (await order())[0]
  expect(await order()).toEqual([added, 'cell-notes', 'cell-all-tasks', 'cell-open-tasks', 'cell-info', 'cell-diagram'])
  await expect(frame(added)).toBeVisible()

  // ⋮⋮ opens the Block's menu: move down, twice
  await page.getByTestId(`aiws-flow-handle-${added}`).tap()
  await page.getByTestId('aiws-flow-block-menu').getByTestId(`aiws-down-${added}`).tap()
  await expect.poll(order).toEqual(['cell-notes', added, 'cell-all-tasks', 'cell-open-tasks', 'cell-info', 'cell-diagram'])
  await page.getByTestId(`aiws-flow-handle-${added}`).tap()
  await page.getByTestId('aiws-flow-block-menu').getByTestId(`aiws-down-${added}`).tap()
  await expect.poll(order).toEqual(['cell-notes', 'cell-all-tasks', added, 'cell-open-tasks', 'cell-info', 'cell-diagram'])
  await expect.poll(() => page.locator('[data-testid="aiws-flow"] > [data-cell-id]').evaluateAll((nodes) => nodes.map((node) => node.getAttribute('data-cell-id'))))
    .toEqual(['cell-notes', 'cell-all-tasks', added, 'cell-open-tasks', 'cell-info', 'cell-diagram'])

  // a finger on ⋮⋮ drags the Block: dropped on the lower half of the table below, it goes after it
  const fingers = await Fingers.of(page)
  await page.getByTestId('aiws-flow-host').evaluate((host, id) => {
    const grip = host.querySelector(`[data-testid="aiws-flow-handle-${id}"]`)!
    host.scrollTop += grip.getBoundingClientRect().top - 160
  }, added)
  await page.waitForTimeout(200)
  const grip = (await page.getByTestId(`aiws-flow-handle-${added}`).boundingBox())!
  const below = (await frame('cell-open-tasks').boundingBox())!
  const from = { x: grip.x + grip.width / 2, y: grip.y + grip.height / 2 }
  const to = { x: from.x, y: Math.min(below.y + below.height * 0.75, viewport.height - 80) }
  expect(to.y).toBeGreaterThan(below.y + below.height / 2)
  await fingers.down(from)
  for (let i = 1; i <= 12; i += 1) {
    await fingers.move({ x: from.x, y: from.y + ((to.y - from.y) * i) / 12 })
    await page.waitForTimeout(16)
  }
  await expect(page.getByTestId('aiws-flow-drop')).toBeVisible()
  await fingers.up()
  await expect.poll(order).toEqual(['cell-notes', 'cell-all-tasks', 'cell-open-tasks', added, 'cell-info', 'cell-diagram'])

  // delete from the menu; undo in the title row's menu brings it back
  await page.getByTestId(`aiws-flow-handle-${added}`).tap()
  await page.getByTestId('aiws-flow-block-menu').getByTestId(`aiws-delete-block-${added}`).tap()
  await expect.poll(async () => (await order()).length).toBe(5)
  await expectAllCommitted(page)
  await phoneMenu(page, 'aiws-menu-undo')
  await expect.poll(order).toEqual(['cell-notes', 'cell-all-tasks', 'cell-open-tasks', added, 'cell-info', 'cell-diagram'])
  await expect(frame(added)).toBeVisible()
  await expect.poll(() => moreEntries(page)).toContain('aiws-menu-redo')

  // the picker says what a phone may edit; a free canvas is still view only, without undo / redo
  await header.getByTestId('mobile-header-title-button').tap()
  const list = page.getByTestId('aiws-surface-list')
  await expect(list.getByTestId('aiws-phone-note')).toContainText('流式页')
  await list.getByTestId('aiws-surface-item-free').getByRole('menuitem').tap()
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-mode', 'view')
  const entries = await moreEntries(page)
  expect(entries).not.toContain('aiws-menu-undo')
  expect(entries).toContain('aiws-menu-view')
})

test('phone object tree finds a distant child inside a folded group without changing the canvas', async ({ page, api }) => {
  const ws = await api.freeCanvas(ALICE, '比赛手册')
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'team', type_id: 'buckyos.container', parent_id: 'free', order_key: 'a',
      placement: { x: 0, y: 0, w: 16200, h: 240 }, payload: { kind: 'group', layout: { mode: 'free' }, title: '赛程' } },
    ...Array.from({ length: 80 }, (_, i) => ({
      op: 'entity.create', entity_id: 'game-' + i, type_id: 'buckyos.cell', parent_id: 'team', order_key: 'k' + String(i).padStart(2, '0') + 'a',
      placement: { x: i * 200, y: 40, w: 160, h: 120 }, payload: { view: { type: 'shape' }, title: i === 79 ? '总决赛' : '常规赛 ' + (i + 1), config: { shape: 'rect' } },
    })),
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await openOnPhone(page, ws.workspace_id)
  const header = phoneRow(page)
  const toggle = header.getByTestId('mobile-header-list')
  const title = header.getByTestId('mobile-header-title-button')
  const tree = page.getByTestId('aiws-phone-tree')
  const seq = await api.headSeq(ALICE, ws.workspace_id)
  await expect(page.getByTestId('aiws-start-note')).toHaveCount(0)
  await title.tap()
  await toggle.tap()
  await expect(title).toHaveAttribute('aria-expanded', 'false')
  await expect(toggle).toHaveAttribute('aria-pressed', 'true')
  await expect(page.getByTestId('aiws-surface-list')).toHaveCount(0)
  await expect(tree.getByTestId('aiws-phone-object-game-0')).toBeVisible()
  expect(await tree.locator('[data-depth]').count()).toBeLessThan(40)
  await tree.getByRole('button', { name: '折叠“赛程”' }).tap()
  await expect(tree.getByTestId('aiws-phone-object-game-0')).toHaveCount(0)
  await tree.getByRole('searchbox').fill('总决赛')
  await expect(tree.getByTestId('aiws-phone-object-game-79').locator('small')).toHaveText('赛程')
  await tree.getByRole('button', { name: '总决赛' }).tap()
  await expect(tree).toHaveCount(0)
  await expect(toggle).toHaveAttribute('aria-pressed', 'false')
  await expect(page.getByTestId('aiws-selection-game-79')).toBeVisible()
  const target = (await page.getByTestId('aiws-canvas-block-game-79').boundingBox())!
  expect(Math.abs(target.x + target.width / 2 - page.viewportSize()!.width / 2)).toBeLessThan(3)
  await toggle.tap()
  await expect(tree.getByTestId('aiws-phone-object-game-79')).toHaveAttribute('aria-current', 'location')
  await page.screenshot({ path: 'test-results/aiworkspace-mobile/objects.png', scale: 'css', animations: 'disabled' })
  await header.getByTestId('mobile-header-back').tap()
  await expect(tree).toHaveCount(0)
  await expect(page.getByTestId('aiws-canvas')).toBeVisible()
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(seq)
})

test('phone album shares its drawer with canvas objects and releases its header and images on revocation', async ({ page, api }) => {
  const ws = await api.freeCanvas(ALICE, '摄影课')
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII=', 'base64')
  const photo = await api.uploadAsset(ALICE, ws.workspace_id, png)
  const cell = (id: string, fill: string, config: object) => ({
    op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: 'free', order_key: id,
    placement: { x: 0, y: 0, w: 360, h: 600, viewport: { anchor: 'top-left', w: 360, h: 600, device: 'phone', fill } },
    payload: { view: { type: 'directory' }, title: id, source_ref: { entity_id: 'media' }, config },
  })
  const operations = [
    { op: 'entity.create', entity_id: 'media', type_id: 'buckyos.dir', parent_id: 'free-content', order_key: 'a',
      name: 'Photos', payload: { members: { 'frame.png': { kind: 'file', object_id: photo.object_id } } } },
    cell('album', 'primary', { layout: 'photos', accept: 'media', mode: 'wall', wall: true, mobile_album: {} }),
    cell('plain', 'alternate', { layout: 'photos' }),
    { op: 'entity.set_props', entity_id: 'free', key: 'config', props: { extend_to_edges: { entity_id: 'album' } } },
  ]
  const made = await api.rpc(ALICE, 'doc.commit', { workspace_id: ws.workspace_id, epoch: ws.epoch,
    protocol_version: '1.3', idempotency_key: 'album', operations })
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const share = (rule: object) => api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', ...rule }] })
  await share({ resource: '/', allow: ['read'] })
  await page.setViewportSize({ width: 320, height: 568 })
  await openWorkspacePage(page, 'tok-bob', ws.workspace_id, 'free')
  const seq = await api.headSeq(ALICE, ws.workspace_id)
  const header = phoneRow(page)
  const title = header.getByTestId('mobile-header-title')
  const toggle = header.getByTestId('mobile-header-list')
  const tree = page.getByTestId('aiws-phone-tree')
  const album = page.getByTestId('aiws-mobile-album')
  const pill = album.locator('.aiws-album-pill')
  const group = tree.getByTestId('aiws-phone-outline-group-')
  await expect(title).toHaveText('照片墙')
  await expect(album).toHaveCount(1)
  await toggle.tap()
  await expect(tree).toHaveAccessibleName('地点大纲')
  await expect(group).toHaveAttribute('aria-current', 'location')
  await expect(group.locator('[data-thumb]')).toBeVisible()
  await tree.getByRole('searchbox').fill('不存在')
  await expect(tree.getByRole('status')).toBeVisible()
  await expect(album.locator('[data-album-section]')).toHaveCount(1)
  await tree.getByRole('searchbox').fill('没有地点')
  await group.tap()
  await expect(tree).toHaveCount(0)
  const row = page.getByTestId('aiws-status-row')
  await row.evaluate(el => { Object.assign(el.style, { width: '220px', pointerEvents: 'auto', opacity: '0' }) })
  await expect.poll(async () => {
    const rect = (await pill.boundingBox())!
    return rect.y + rect.height <= (await row.boundingBox())!.y
  }).toBe(true)
  await pill.getByTestId('aiws-album-switch').tap()
  await row.evaluate(el => el.removeAttribute('style'))
  await expect(title).toHaveText('全部照片')
  await expect(album.getByTestId('aiws-directory-device')).toHaveCount(0)
  await page.setViewportSize({ width: 844, height: 390 })
  const insets = await page.addStyleTag({ content: `
    .aiws-canvas-main { --aiws-inset-top: 83px; --aiws-inset-bottom: 21px; }
    .aiws-canvas-main > .aiws-floating-safe { left: 44px; right: 44px; }
  ` })
  await expect.poll(async () => {
    const rect = (await pill.boundingBox())!
    return rect.x >= 44 && rect.y + rect.height <= 390 - 21
  }).toBe(true)
  await expect.poll(async () => (await album.locator('h3').boundingBox())!.y).toBeGreaterThanOrEqual(83)
  const status = row.getByTestId('aiws-status')
  await status.tap()
  await expect(status).toHaveAttribute('aria-expanded', 'true')
  await status.tap()
  await insets.evaluate(el => el.parentNode?.removeChild(el))
  await page.setViewportSize({ width: 390, height: 844 })
  await expect.poll(async () => (await pill.boundingBox())!.x).toBeLessThan(44)
  await toggle.tap()
  await expect(tree).toHaveAccessibleName('照片大纲')
  await expect(group).toContainText('没有日期')
  await tree.getByTestId('aiws-outline-group-place').tap()
  await expect(group).toContainText('没有地点')
  await tree.getByTestId('aiws-outline-filter-mine').tap()
  await expect(tree.getByRole('status')).toBeVisible()
  await expect(album.getByTestId('aiws-directory-member')).toHaveCount(0)
  await tree.getByTestId('aiws-outline-clear').tap()
  await expect(tree.getByTestId('aiws-outline-group-place')).toHaveAttribute('aria-pressed', 'true')
  await expect(album.getByTestId('aiws-directory-member')).toHaveCount(1)
  await tree.getByTestId('aiws-phone-tree-objects').tap()
  await tree.getByTestId('aiws-phone-object-plain').tap()
  await expect(title).toHaveText('Free')
  await expect(page.getByTestId('aiws-floating-plain').locator('.aiws-dir-head')).toBeVisible()
  await expect(pill).toHaveCount(0)
  await toggle.tap()
  await tree.getByTestId('aiws-phone-object-album').tap()
  await expect(title).toHaveText('全部照片')
  await toggle.tap()
  await expect(group.locator('[data-thumb]')).toBeVisible()
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(seq)
  await share({ resource: 'media', deny: ['read'] })
  await expect(album).toHaveCount(0)
  await expect(group).toHaveCount(0)
  await expect(title).toHaveText('Free')
  await expect(tree).toHaveAccessibleName('对象树')
})

test('phone contents follows headings and jumps within a long text without opening the keyboard', async ({ page, api }) => {
  const ws = await api.freeCanvas(ALICE, '阅读画报')
  const paragraph = (block_id: string, text: string, level?: number) => ({
    type: level ? 'heading' : 'paragraph', attrs: { block_id, level }, content: [{ type: 'text', text }],
  })
  const content = [
    paragraph('overview', '比赛回顾', 1),
    ...Array.from({ length: 32 }, (_, i) => paragraph('p' + i, '上半场的攻防与阵容变化')),
    paragraph('ending', '第四节决胜时刻', 2),
    ...Array.from({ length: 32 }, (_, i) => paragraph('q' + i, '关键回合与球员表现')),
  ]
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'b', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: '金州勇士' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'b', payload: { kind: 'surface', layout: { mode: 'flow' }, title: '金州勇士', content_folder_id: 'page-content' } },
    { op: 'entity.create', entity_id: 'article', type_id: 'buckyos.richtext', parent_id: 'page-content', order_key: 'a', payload: { content: { type: 'doc', content } } },
    { op: 'entity.create', entity_id: 'story', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'a', payload: { view: { type: 'richtext' }, source_ref: { entity_id: 'article' } } },
    { op: 'entity.create', entity_id: 'end', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'b', payload: { view: { type: 'label' }, title: '下场预告' } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  const heading = page.getByTestId('aiws-richtext-article').locator('[data-block-id="ending"]')
  await expect(heading).toBeVisible()
  await expect(heading).not.toBeInViewport()
  const header = phoneRow(page)
  const toggle = header.getByTestId('mobile-header-list')
  const tree = page.getByTestId('aiws-phone-tree')
  await toggle.tap()
  await expect(tree).toHaveAccessibleName('画布目录')
  await expect(tree.locator('[data-depth="0"]')).toContainText('比赛回顾')
  await expect(tree.locator('[data-depth="1"]')).toContainText('第四节决胜时刻')
  await expect(tree.locator('[data-depth="2"]')).toContainText('下场预告')
  await page.screenshot({ path: 'test-results/aiworkspace-mobile/contents.png', scale: 'css', animations: 'disabled' })
  await tree.getByRole('button', { name: '第四节决胜时刻', exact: true }).tap()
  await expect(tree).toHaveCount(0)
  await expect(heading).toBeInViewport()
  const top = (await heading.boundingBox())!.y
  expect(top).toBeGreaterThanOrEqual((await header.boundingBox())!.height)
  expect(top).toBeLessThan(140)
  await expect(page.getByTestId('aiws-richtext-article')).not.toBeFocused()
  await toggle.tap()
  await expect(tree.getByRole('button', { name: '第四节决胜时刻', exact: true })).toHaveAttribute('aria-current', 'location')
  await header.getByTestId('mobile-header-title-button').tap()
  await expect(tree).toHaveCount(0)
  await page.screenshot({ path: 'test-results/aiworkspace-mobile/title-picker.png', scale: 'css', animations: 'disabled' })
  await page.getByTestId('aiws-surface-item-free').getByRole('menuitem').tap()
  await toggle.tap()
  await expect(tree).toHaveAccessibleName('对象树')
  await expect(tree.getByRole('status')).toContainText('还没有内容')
  await page.getByTestId('aiws-phone-nav-shade').tap({ position: { x: page.viewportSize()!.width - 10, y: 150 } })
  await expect(tree).toHaveCount(0)
})

test('phone reading contents visits only the published regions in reading order', async ({ page, api }) => {
  const ws = await api.freeCanvas(ALICE, '赛季')
  const items = Array.from({ length: 32 }, (_, i) => ({ entity_id: 'week-' + i }))
  const made = await api.commit(ALICE, ws, [
    ...items.map(({ entity_id }, i) => ({
      op: 'entity.create', entity_id, type_id: 'buckyos.cell', parent_id: 'free', order_key: 'k' + String(i).padStart(2, '0') + 'a',
      placement: { x: 10, y: i * 100, w: 220, h: 80 }, payload: { view: { type: 'label' }, title: '第' + (i + 1) + '周' },
    })),
    { op: 'entity.set_props', entity_id: 'free', key: 'config', props: { reading: { regions: items.slice(1).reverse().map(item => ({ items: [item] })) } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await openWorkspacePage(page, ALICE, ws.workspace_id)
  const reading = page.getByTestId('aiws-reading')
  const last = reading.locator('[data-cell-id="week-1"]')
  await expect(last).toBeVisible()
  await expect(last).not.toBeInViewport()
  await phoneRow(page).getByTestId('mobile-header-list').tap()
  const tree = page.getByTestId('aiws-phone-tree')
  await expect(tree.locator('[data-depth]').first()).toHaveText('第32周')
  await tree.getByRole('searchbox').fill('第1周')
  await expect(tree.getByRole('status')).toBeVisible()
  await tree.getByRole('searchbox').fill('第2周')
  await tree.getByRole('button', { name: '第2周' }).tap()
  await expect(last).toBeInViewport()
  await expect(tree).toHaveCount(0)
})
