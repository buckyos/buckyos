import { readFileSync } from 'node:fs'
import { floatingPage, viewport } from '../../../aiworkspace/examples/floating-block/template'
import { devices } from '@playwright/test'
import { expect, fitAll, openPhoneMenu, openWorkspacePage, phoneRow, mainMenu, openCanvas, setCanvasMode, test, type Api } from './fixtures'
import type { Locator, Page } from '@playwright/test'

const user = 'tok-alice'
type Workspace = { workspace_id: string; epoch: string }

async function commit(api: Api, ws: Workspace, operations: object[]) {
  const r = await api.rpc(user, 'doc.commit', { workspace_id: ws.workspace_id, epoch: ws.epoch, protocol_version: '1.3',
    idempotency_key: `float/${Date.now()}/${Math.random()}`, operations })
  expect(r.status, JSON.stringify(r)).toBe('accepted')
}

async function sample(api: Api, mode: 'free' | 'flow') {
  const ws = await api.rpc(user, 'ws.create', { title: `Floating ${mode} ${Date.now()}` }) as Workspace
  const def = await api.build(user, ws.workspace_id, 'floating-block/controls/trip-days')
  await commit(api, ws, floatingPage(mode, def.def_entity_id))
  return ws
}

async function localBox(page: Page, item: Locator) {
  const a = (await page.locator('.aiws-canvas-main').boundingBox())!
  const b = (await item.boundingBox())!
  return [b.x - a.x, a.y + a.height - b.y - b.height, b.width, b.height]
}

// Force a physical intersection independent of obstacle avoidance. Count dispatches on both layers.
async function hit(top: Locator, low: Locator, touch = false) {
  const r = (await top.boundingBox())!
  await low.evaluate((el, r) => {
    const host = el.parentElement!.getBoundingClientRect()
    el.style.left = `${r.x - host.x}px`
    el.style.top = `${r.y - host.y}px`
  }, r)
  expect(await top.evaluate((el) => {
    const b = el.getBoundingClientRect()
    return el.contains(document.elementFromPoint(b.x + 10, b.y + 10))
  })).toBe(true)
  for (const [i, target] of [top, low].entries()) {
    await target.evaluate((el, index) => {
      const key = `hit${index}`
      const data = document.body.dataset
      data[key] = '0'
      const controller = new AbortController()
      el.addEventListener('pointerdown', () => { data[key] = String(Number(data[key]) + 1) }, { capture: true, signal: controller.signal })
      document.addEventListener('pointerup', () => controller.abort(), { once: true, capture: true })
    }, i)
  }
  const position = { x: 10, y: 10 }
  if (touch) await top.tap({ position })
  else await top.click({ position })
  expect(await low.page().evaluate(() => [document.body.dataset.hit0, document.body.dataset.hit1])).toEqual(['1','0'])
}

for (const mode of ['free','flow'] as const) test(`${mode}: viewport HTML keeps one live input and no layout commits`, async ({ page, api }) => {
  await page.route('https://tile.openstreetmap.org/**', (route) => route.abort())
  const ws = await sample(api, mode)
  await openCanvas(page, user, ws.workspace_id)
  const bar = page.getByTestId('aiws-floating-days')
  await expect(bar).toBeVisible()
  await expect(bar.locator('iframe')).toHaveCount(0)
  await expect(page.getByTestId('aiws-cell-frame-days')).toHaveCount(0)
  await expect(page.getByTestId('aiws-canvas-block-days')).toHaveCount(0)
  await setCanvasMode(page, 'view')
  const start = bar.getByTestId('aiws-html-start-days')
  if (await start.isVisible()) await start.click()
  const frame = bar.frameLocator('iframe')
  await frame.getByText('12/13').click()
  await expect(frame.getByText('12/13')).toHaveAttribute('aria-pressed', 'true')
  await frame.locator('#plan').click()
  await frame.locator('input').fill('Beach')
  const before = await localBox(page, bar)
  expect(before.slice(2)).toEqual([336, 56])
  const head = async () => (await api.rpc(user, 'ws.get_info', { workspace_id: ws.workspace_id })).head_seq
  const seq = await head()
  if (mode === 'free') {
    for (const zoom of [50, 200]) {
      await page.getByTestId('aiws-zoom-menu').click()
      await page.getByTestId(`aiws-zoom-${zoom}`).click()
      await page.keyboard.press('Escape')
      expect(await localBox(page, bar)).toEqual(before)
    }
    await page.mouse.move(700, 450)
    await page.mouse.down({ button: 'middle' })
    await page.mouse.move(560, 340, { steps: 4 })
    await page.mouse.up({ button: 'middle' })
  } else {
    await expect(page.getByTestId('aiws-map-places-map')).toBeVisible()
    await expect(page.getByTestId('aiws-cell-frame-places-table')).toBeVisible()
    const top = await page.getByTestId('aiws-flow-host').evaluate((e) => { e.scrollTop = e.scrollHeight; return e.scrollTop })
    expect(top).toBeGreaterThan(0)
  }
  await expect(page.locator('[data-block-id=days]')).toHaveCount(1)
  await expect(frame.locator('input')).toHaveValue('Beach')
  expect(await localBox(page, bar)).toEqual(before)
  expect(await head()).toBe(seq)
  await page.setViewportSize({ width: 1260, height: 820 })
  await expect(bar).toHaveCSS('width', '336px')
  await expect(frame.locator('input')).toHaveValue('Beach')
  expect((await api.read(user, ws.workspace_id, 'days')).placement.viewport).toEqual(viewport)
})

test('design: drag once, cancel, collapse, restore and unpin', async ({ page, api }) => {
  const ws = await sample(api, 'free')
  await openCanvas(page, user, ws.workspace_id)
  const bar = page.getByTestId('aiws-floating-days')
  await bar.click()
  const move = page.getByTestId('aiws-float-move-days')
  const read = () => api.read(user, ws.workspace_id, 'days')
  const initial = await read()
  const drag = async (cancel: boolean) => {
    await move.hover()
    const r = (await move.boundingBox())!
    await page.mouse.down()
    await page.mouse.move(r.x + r.width / 2 + 20, r.y + r.height / 2 - 30, { steps: 6 })
    if (cancel) await page.keyboard.press('Escape')
    await page.mouse.up()
  }
  await drag(true)
  expect((await read()).struct_rev).toBe(initial.struct_rev)
  await drag(false)
  await expect.poll(async () => (await read()).placement.viewport.dx).toBe(36)
  expect((await read()).struct_rev).toBe(initial.struct_rev + 1)
  await mainMenu(page, 'aiws-menu-view', 'aiws-menu-floating')
  const modal = page.getByTestId('aiws-floating-list')
  await expect(modal).toBeVisible()
  expect(await bar.evaluate((el) => {
    const b = el.getBoundingClientRect()
    return el.contains(document.elementFromPoint(b.x + 10, b.y + 10))
  })).toBe(false)
  await page.getByTestId('aiws-hide-days').click()
  await expect(bar).toHaveCount(0)
  await page.getByTestId('aiws-locate-days').click()
  await expect(bar).toBeFocused()
  const more = page.getByTestId('aiws-floating-more-days')
  await more.click()
  await expect(page.getByTestId('aiws-menu-viewport')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(more).toBeFocused()
  await more.click()
  await page.getByTestId('aiws-menu-viewport').click()
  await expect(bar).toHaveCount(0)
  expect((await read()).placement).toEqual({ x: 20000, y: 30000, w: 400, h: 80, rotation: 15 })
})

test('composite cards, host hit order, and template instances', async ({ page, api }) => {
  const ws = await sample(api, 'free')
  const card = await api.build(user, ws.workspace_id, 'hello-card')
  const board = await api.build(user, ws.workspace_id, 'hello-board')
  await commit(api, ws, [
    { op: 'entity.create', entity_id: 'task', type_id: 'buckyos.record', parent_id: 'page-content', order_key: 't', name: 'task',
      payload: { schema: { properties: ['title','status'].map((key) => ({ key, name: key, type: 'text' })) }, props: { title: 'Pack', status: 'open' } } },
    { op: 'entity.create', entity_id: 'panel', type_id: 'buckyos.container', parent_id: 'page', order_key: 'z',
      placement: { x: 420, y: 160, w: 'auto', h: 'auto', viewport: { anchor: 'top-right', w: 320, h: 240 } },
      payload: { kind: 'composite', def_ref: { entity_id: board.def_entity_id } } },
    ...['c1','c2'].map((id) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: 'panel', order_key: id,
      placement: { x: 'auto', y: 'auto', w: 240, h: 120 }, payload: { view: { type: 'html' }, slot: 'cards', bindings: { task: { entity_id: 'task' } }, def_ref: { entity_id: card.def_entity_id } } })),
  ])
  await openCanvas(page, user, ws.workspace_id)
  const panel = page.getByTestId('aiws-floating-panel')
  await expect(panel.getByTestId('aiws-composite-title-panel')).toBeVisible()
  await expect(panel.locator('[data-block-id^=c]')).toHaveCount(2)
  await panel.click()
  await expect(page.getByTestId('aiws-floating-more-panel')).toBeVisible()
  const bar = page.getByTestId('aiws-floating-days')
  const move = page.getByTestId('aiws-float-move-panel')
  await move.hover()
  await page.mouse.down()
  const pos = (await bar.boundingBox())!
  await page.mouse.move(pos.x + pos.width / 2, pos.y + 12, { steps: 5 })
  expect(await bar.evaluate((el) => {
    const b = el.getBoundingClientRect()
    return el.contains(document.elementFromPoint(b.x + b.width / 2, b.y + 12))
  })).toBe(true)
  await page.keyboard.press('Escape')
  await page.mouse.up()
  await panel.focus()
  await page.keyboard.press('Control+]')
  await expect.poll(async () => (await api.read(user, ws.workspace_id, 'panel')).order_key).not.toBe('z')
  await hit(bar, panel)
  await expect(page.getByTestId('aiws-floating-more-days')).toBeVisible()
  await hit(page.getByTestId('aiws-near-more'), bar)
  await expect(page.getByTestId('aiws-near-more')).toHaveAttribute('aria-expanded', 'true')
  await page.keyboard.press('Escape')
  await hit(page.getByTestId('aiws-zoom-menu'), bar)
  await expect(page.getByTestId('aiws-zoom-panel')).toBeVisible()
  await page.keyboard.press('Escape')
  await setCanvasMode(page, 'view')
  await expect(panel.locator('iframe')).toHaveCount(2)
  const inside = (id: string) => panel.locator(`[data-block-id=${id}]`).frameLocator('iframe')
  await expect(inside('c2').locator('#title')).toHaveText('Pack')
  await inside('c1').locator('#done').click()
  await expect(inside('c2').locator('#done')).toBeDisabled()
  const pkg = `floating-${Date.now()}`
  const installed = await api.rpc(user, 'ext.install', { from: { workspace_id: ws.workspace_id, templates: ['workspace','canvas'].map((category) => ({
    surfaces: ['page'], template: { id: category, title: category, category },
  })) }, package: { name: pkg, version: '1.0.0' } })
  expect(installed.templates, JSON.stringify(installed)).toHaveLength(2)
  const made = await api.rpc(user, 'ext.create_from_template', { pkg_id: pkg, template_id: 'workspace', title: `Clone ${Date.now()}` })
  for (const seed of ['one','two']) {
    const result = await api.rpc(user, 'ext.add_from_template', { workspace_id: made.workspace_id, pkg_id: pkg, template_id: 'canvas', parent_id: 'surfaces', title: seed, id_seed: seed })
    expect(result.ok, JSON.stringify(result)).toBeTruthy()
  }
  const tree: { entity_id: string; parent_id?: string; kind?: string; slot?: string; placement?: { viewport?: { role?: string } } }[] = await api.outline(user, made.workspace_id)
  expect(tree.filter((e) => e.placement?.viewport?.role === 'toolbar')).toHaveLength(3)
  const panels = tree.filter((e) => e.placement?.viewport && e.kind === 'composite')
  expect(panels).toHaveLength(3)
  const tasks = new Set<string>()
  for (const p of panels) {
    const cards = tree.filter((e) => e.parent_id === p.entity_id && e.slot === 'cards')
    expect(cards).toHaveLength(2)
    const bound = await Promise.all(cards.map(async (c: { entity_id: string }) => (await api.read(user, made.workspace_id, c.entity_id)).content.payload.bindings.task.entity_id))
    expect(bound[0]).toEqual(bound[1])
    tasks.add(bound[0])
  }
  expect(tasks.size).toBe(3)
})

test('320px touch window restores the bar independently of desktop', async ({ browser, page, api }) => {
  const ws = await sample(api, 'free')
  await openCanvas(page, user, ws.workspace_id)
  const desktop = page.getByTestId('aiws-floating-days')
  await expect(desktop).toBeVisible()
  const before = await localBox(page, desktop)
  const phone = await browser.newPage({ ...devices['Pixel 7'], viewport: { width: 320, height: 620 } })
  try {
    await openWorkspacePage(phone, user, ws.workspace_id, 'page')
    const bar = phone.getByTestId('aiws-floating-days')
    await expect(bar).toBeVisible()
    expect((await localBox(phone, bar))[2]).toBeLessThanOrEqual(320)
    await openPhoneMenu(phone, ['aiws-menu-view', 'aiws-menu-floating'])
    await phone.getByTestId('aiws-hide-days').tap()
    await expect(bar).toHaveCount(0)
    await phone.getByTestId('aiws-locate-days').tap()
    await expect(bar).toBeVisible()
    await expect(bar.getByTestId('aiws-float-move-days')).toHaveCount(0)
    await phone.setViewportSize({ width: 620, height: 320 })
    await expect(bar).toBeVisible()
    expect(await localBox(page, desktop)).toEqual(before)
    expect((await api.read(user, ws.workspace_id, 'days')).placement.viewport).toEqual(viewport)
  } finally {
    await phone.close()
  }
})

test('flow duplicate, undo, unpin and pin from properties keep the original order', async ({ page, api }) => {
  await page.route('https://tile.openstreetmap.org/**', (route) => route.abort())
  const ws = await sample(api, 'flow')
  await openCanvas(page, user, ws.workspace_id)
  const bar = page.getByTestId('aiws-floating-days')
  await bar.click()
  await page.getByTestId('aiws-floating-more-days').click()
  await page.getByTestId('aiws-menu-duplicate').click()
  await expect(page.locator('[data-floating-id]')).toHaveCount(2)
  const copies = (await api.outline(user, ws.workspace_id)).filter((e: { placement?: { viewport?: object } }) => e.placement?.viewport)
  expect(copies.map((e: { placement: { viewport: { dx: number } } }) => e.placement.viewport.dx)).toEqual([16, 32])
  await mainMenu(page, 'aiws-menu-edit', 'aiws-menu-undo')
  await expect(page.locator('[data-floating-id]')).toHaveCount(1)
  await bar.click()
  await page.getByTestId('aiws-floating-more-days').click()
  await page.getByTestId('aiws-menu-viewport').click()
  const cell = page.getByTestId('aiws-cell-frame-days')
  await expect(cell).toBeVisible()
  const read = () => api.read(user, ws.workspace_id, 'days')
  expect((await read()).order_key).toBe('a')
  expect((await read()).placement).toBeFalsy()
  await cell.click()
  await page.keyboard.press('F2')
  await page.getByTestId('aiws-pin').click()
  await page.getByTestId('aiws-viewport-dx').fill('25')
  await page.getByTestId('aiws-viewport-apply').click()
  await expect(bar).toBeVisible()
  await expect(cell).toHaveCount(0)
  expect((await read()).placement.viewport.dx).toBe(25)
})

test('fit, keyboard, resize, concurrent drag and App recovery stay in the correct window', async ({ page, api }) => {
  const ws = await sample(api, 'free')
  await openCanvas(page, user, ws.workspace_id)
  const read = () => api.read(user, ws.workspace_id, 'days')
  const bar = page.getByTestId('aiws-floating-days')
  await fitAll(page)
  await page.keyboard.press('Escape')
  await expect.poll(async () => (await page.getByTestId('aiws-canvas-block-text-0').boundingBox())?.width ?? 0).toBeGreaterThan(160)
  await bar.click()
  await page.keyboard.press('ArrowRight')
  await expect.poll(async () => (await read()).placement.viewport.dx).toBe(17)
  await expect.poll(async () => (await localBox(page, bar))[0]).toBe(17)
  const handle = page.getByTestId('aiws-float-resize-days')
  const box = (await handle.boundingBox())!
  await handle.hover()
  await page.mouse.down()
  await page.mouse.move(box.x + box.width / 2 + 20, box.y + box.height / 2 - 10, { steps: 4 })
  await page.mouse.up()
  await expect.poll(async () => (await read()).placement.viewport.w).toBe(356)
  const move = page.getByTestId('aiws-float-move-days')
  await move.hover()
  await page.mouse.down()
  await page.mouse.move(620, 560)
  const old = await read()
  await commit(api, ws, [{ op: 'tree.place', entity_id: 'days', expect: { rev: old.struct_rev },
    placement: { ...old.placement, viewport: { ...viewport, dx: 64 } } }])
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '本次调整已取消' })).toBeVisible()
  await page.mouse.up()
  expect((await read()).struct_rev).toBe(old.struct_rev + 1)
  await mainMenu(page, 'aiws-menu-view', 'aiws-menu-floating')
  await page.getByTestId('aiws-hide-days').click()
  await page.keyboard.press('Escape')
  await commit(api, ws, [{ op: 'entity.set_props', entity_id: 'page', key: 'config',
    props: { toolbar: { zones: { title: { hidden: true }, tools: { hidden: true }, collab: { hidden: true } } } } }])
  await page.locator('.aiws-floating-restore').click()
  await page.getByTestId('aiws-locate-days').click()
  await expect(bar).toBeVisible()
  expect((await read()).placement.viewport.dx).toBe(64)
})

test('a floating template from a non-manager needs consent and a reader cannot change layout', async ({ page, api }) => {
  const ws = await sample(api, 'free')
  const target = await api.freeCanvas('tok-bob', `Untrusted ${Date.now()}`)
  await api.rpc('tok-bob', 'acl.set', { workspace_id: target.workspace_id, changes: [{ subject: 'alice', resource: '/', allow: ['read','update','append','structure'] }] })
  const name = `float-consent-${Date.now()}`
  await api.rpc(user, 'ext.install', { from: { workspace_id: ws.workspace_id, templates: [
    { surfaces: ['page'], template: { id: 'bar', title: 'Bar', category: 'canvas' } },
  ] }, package: { name, version: '1.0.0' } })
  const added = await api.rpc(user, 'ext.add_from_template', { workspace_id: target.workspace_id, pkg_id: name,
    template_id: 'bar', parent_id: 'surfaces', title: 'Added' })
  expect(added.trusted_html, JSON.stringify(added)).toBe(false)
  const days = (await api.outline(user, target.workspace_id)).find((e: { placement?: { viewport?: object } }) => e.placement?.viewport)
  await api.rpc('tok-bob', 'acl.set', { workspace_id: target.workspace_id, changes: [{ subject: 'alice', resource: '/', allow: ['read'] }] })
  await api.rpc(user, 'ws.set_user_state', { workspace_id: target.workspace_id, entries: { 'canvas:mode': 'view' } })
  await openWorkspacePage(page, user, target.workspace_id, days.parent_id)
  const bar = page.getByTestId(`aiws-floating-${days.entity_id}`)
  const start = bar.getByTestId(`aiws-html-start-${days.entity_id}`)
  await expect(start).toHaveAttribute('data-untrusted', 'true')
  await expect(bar.locator('iframe')).toHaveCount(0)
  await start.click()
  await expect(bar.getByRole('alertdialog')).toBeVisible()
  await expect(bar.locator('iframe')).toHaveCount(0)
  await expect(bar.locator('.aiws-floating-move')).toHaveCount(0)
  await bar.getByTestId(`aiws-html-run-untrusted-${days.entity_id}`).click()
  await expect(bar.locator('iframe')).toHaveCount(1)
  const old = await api.read('tok-bob', target.workspace_id, days.entity_id)
  const removed = await api.commit('tok-bob', target, [{ op: 'entity.delete', entity_id: days.entity_id, expect: { rev: old.life_rev } }])
  expect(removed.status, JSON.stringify(removed)).toBe('accepted')
  await expect(bar).toHaveCount(0)
})

test('a floating data control takes zoom and touch without scrolling the flow page', async ({ browser, api }) => {
  const ws = await sample(api, 'flow')
  const map = await api.read(user, ws.workspace_id, 'places-map')
  await commit(api, ws, [{ op: 'tree.place', entity_id: 'places-map', expect: { rev: map.struct_rev },
    placement: { viewport: { anchor: 'top-right', dx: 10, dy: 10, w: 360, h: 300 } } }])
  const page = await browser.newPage({ ...devices['Pixel 7'] })
  try {
    await page.route('https://tile.openstreetmap.org/**', (route) => route.abort())
    await openWorkspacePage(page, user, ws.workspace_id, 'page')
    const panel = page.getByTestId('aiws-floating-places-map')
    const flow = page.getByTestId('aiws-flow-host')
    await expect(panel).toBeVisible()
    await expect(flow.getByTestId('aiws-map-places-map')).toHaveCount(0)
    await panel.tap()
    const zoom = () => panel.getByTestId('aiws-map-places-map').getAttribute('data-zoom')
    const prev = await zoom()
    const top = await flow.evaluate((el) => el.scrollTop)
    await panel.getByTestId('aiws-map-zoomout-places-map').tap()
    await expect.poll(zoom).not.toBe(prev)
    expect(await flow.evaluate((el) => el.scrollTop)).toBe(top)
    expect((await api.read(user, ws.workspace_id, 'places-map')).placement.viewport.h).toBe(300)
  } finally {
    await page.close()
  }
})

test('context tools and the phone formatting bar receive the overlap tap', async ({ api, page, browser }) => {
  const ws = await sample(api, 'free')
  await openCanvas(page, user, ws.workspace_id)
  await page.getByTestId('aiws-tool-pen').click()
  await hit(page.getByTestId('aiws-ink-done'), page.getByTestId('aiws-floating-days'))
  await expect(page.getByTestId('aiws-ink-bar')).toHaveCount(0)
  const doc = await api.sample(user, `Format ${Date.now()}`)
  await commit(api, doc, [{ op: 'entity.create', entity_id: 'bar', type_id: 'buckyos.cell', parent_id: 'surface-main',
    order_key: 'z', placement: { viewport }, payload: { view: { type: 'label' }, title: 'Trip' } }])
  const phone = await browser.newPage({ ...devices['Pixel 7'] })
  try {
    await openWorkspacePage(phone, user, doc.workspace_id, 'surface-main')
    await phone.getByTestId('aiws-richtext-notes').locator('[data-block-id="n-end"]').tap()
    const bold = phone.getByTestId('aiws-format-bar').getByTestId('aiws-near-bold')
    await expect(bold).toBeVisible()
    await phone.keyboard.press('End')
    await phone.keyboard.press('Enter')
    await hit(bold, phone.getByTestId('aiws-floating-bar'), true)
    await phone.keyboard.type('Bold')
    await expect.poll(async () => JSON.stringify(await api.ast(user, doc.workspace_id, 'notes'))).toContain('"marks":[{"type":"strong"}],"text":"Bold"')
  } finally {
    await phone.close()
  }
})

test('HTML shares the existing four-slot budget and releases its slot when collapsed', async ({ page, api }) => {
  const ws = await sample(api, 'free')
  const days = await api.read(user, ws.workspace_id, 'days')
  await commit(api, ws, Array.from({ length: 4 }, (_, i) => ({
    op: 'entity.create', entity_id: `more-${i}`, type_id: 'buckyos.cell', parent_id: 'page', order_key: `p${i}x`,
    placement: { viewport: { ...viewport, dy: 88 + 64 * i } }, payload: days.content.payload,
  })))
  await openCanvas(page, user, ws.workspace_id)
  await setCanvasMode(page, 'view')
  const frames = page.locator('[data-floating-id]')
  await expect(frames).toHaveCount(5)
  await expect(frames.locator('iframe')).toHaveCount(4)
  const first = (await frames.filter({ has: page.locator('iframe') }).first().getAttribute('data-floating-id'))!
  await mainMenu(page, 'aiws-menu-view', 'aiws-menu-floating')
  await page.getByTestId(`aiws-hide-${first}`).click()
  await expect(frames).toHaveCount(4)
  await expect(frames.locator('iframe')).toHaveCount(4)
})

test('presentation editor and show skip the floating subtree even inside the first frame', async ({ page, api }) => {
  const ws = await api.rpc(user, 'ws.create', { title: `Show ${Date.now()}` }) as Workspace
  const fixture = JSON.parse(readFileSync('../aiworkspace/fixtures/presentation/commits.json', 'utf8'))
  for (const batch of fixture.commits) await commit(api, ws, batch.operations)
  const def = await api.build(user, ws.workspace_id, 'floating-block/controls/trip-days')
  await commit(api, ws, [{ op: 'entity.create', entity_id: 'days', type_id: 'buckyos.cell', parent_id: 's-launch', order_key: 'z',
    placement: { x: 200, y: 100, w: 336, h: 56, viewport },
    payload: { view: { type: 'html' }, def_ref: { entity_id: def.def_entity_id } } }])
  await openCanvas(page, user, ws.workspace_id)
  await expect(page.getByTestId('aiws-floating-days')).toBeVisible()
  await setCanvasMode(page, 'presentation_edit')
  await expect(page.getByTestId('aiws-path-editor')).toBeVisible()
  const days = page.locator('[data-block-id=days], [data-floating-id=days]')
  await expect(days).toHaveCount(0)
  await mainMenu(page, 'aiws-menu-collab', 'aiws-top-play')
  await page.getByTestId('aiws-start-show-go').click()
  await expect(page.getByTestId('aiws-show')).toHaveAttribute('data-step', 's1')
  await expect(days).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('aiws-show')).toHaveCount(0)
  await setCanvasMode(page, 'edit')
  await expect(page.getByTestId('aiws-floating-days')).toBeVisible()
})


test('a phone HTML block can draw behind both bars and receive inset changes without restarting', async ({ browser, api }) => {
  const ws = await api.freeCanvas(user, 'Fullscreen HTML')
  const def = await api.build(user, ws.workspace_id, {
    'component.json': { manifest_version: 7, ident: { author_did: 'did:bns:alice', name: 'banner' }, kind: 'html', host_api: 8,
      title: 'Banner', allow_no_source: true, default_size: { w: 390, h: 640 }, entry: { html: 'view.html', js: 'behavior.js' } },
    'view.html': '<input style="margin-top:var(--aiws-inset-top, 0px);margin-bottom:var(--aiws-inset-bottom, 0px)">',
    'behavior.js': 'aiws.ready()',
  })
  await commit(api, ws, [
    { op: 'entity.create', entity_id: 'banner', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a',
      payload: { view: { type: 'html' }, def_ref: { entity_id: def.def_entity_id } },
      placement: { x: 0, y: 0, w: 390, h: 640, viewport: { anchor: 'top-left', device: 'phone', w: 390, h: 640, fill: 'primary' } } },
    { op: 'entity.set_keys', entity_id: 'free', keys: [{ key: 'config', value: { interactive: true }, expect: { rev: 0 } }] },
  ])
  const phone = await browser.newPage({ ...devices['Pixel 7'], viewport: { width: 390, height: 844 } })
  try {
    await openWorkspacePage(phone, user, ws.workspace_id, 'free')
    const block = phone.getByTestId('aiws-floating-banner')
    const input = block.frameLocator('iframe').locator('input')
    const row = (await phoneRow(phone).boundingBox())!
    await expect(block).toHaveCSS('top', row.height + 'px')
    await expect(input).toHaveCSS('margin-top', '0px')
    await expect(input).toHaveCSS('margin-bottom', '0px')
    const initial = (await block.boundingBox())!
    await input.fill('Museum')
    await commit(api, ws, [{ op: 'entity.set_props', entity_id: 'free', key: 'config', props: {
      extend_to_top: { entity_id: 'banner' }, extend_to_bottom: { entity_id: 'banner' },
    } }])
    await expect(block).toHaveCSS('top', '0px')
    await expect(input).toHaveCSS('margin-top', row.height + 'px')
    const extended = (await block.boundingBox())!
    const bottom = extended.y + extended.height - initial.y - initial.height
    expect(bottom).toBeGreaterThan(0)
    await expect(input).toHaveCSS('margin-bottom', bottom + 'px')
    for (const inset of ['114px', '0px']) {
      await phone.getByTestId('aiws-tab').evaluate((el, value) => el.style.setProperty('--buckyos-inset-top', value), inset)
      await expect(input).toHaveCSS('margin-top', inset)
      await expect(block).toHaveCSS('top', '0px')
      await expect(input).toHaveValue('Museum')
    }
    await commit(api, ws, [{ op: 'entity.set_props', entity_id: 'free', key: 'config', props: { extend_to_bottom: null } }])
    await expect(input).toHaveCSS('margin-bottom', '0px')
    await expect(input).toHaveValue('Museum')
  } finally { await phone.close() }
})

test('M01–M03 phone primary, alternate, record detail, rotate and return without a placement write', async ({ page, browser, api }) => {
  const ws = await sample(api, 'flow')
  await commit(api, ws, [{ op: 'entity.set_keys', entity_id: 'page', keys: [{ key: 'config', value: { interactive: true }, expect: { rev: 0 } }] }])
  const geometry = { x: 86, y: 120, w: 720, h: 460 }
  const placements = [
    ['days', { viewport: { ...viewport, anchor: 'top-left', phone: { anchor: 'bottom-left', w: 208 } } }],
    ['places-map', { ...geometry, viewport: { anchor: 'top-left', w: 720, h: 460, device: 'phone', fill: 'primary' } }],
    ['places-table', { ...geometry, y: 620, rotation: 5, viewport: { anchor: 'top-left', w: 720, h: 460, device: 'phone', fill: 'alternate' } }],
  ] as const
  for (const [id, placement] of placements) {
    const before = await api.read(user, ws.workspace_id, id)
    await commit(api, ws, [{ op: 'tree.place', entity_id: id, placement, expect: { rev: before.struct_rev } }])
  }
  const head = async () => (await api.rpc(user, 'ws.get_info', { workspace_id: ws.workspace_id })).head_seq
  const seq = await head()
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.route('https://tile.openstreetmap.org/**', (route) => route.abort())
  await openCanvas(page, user, ws.workspace_id)
  const desktopBar = page.getByTestId('aiws-floating-days')
  await expect(desktopBar).toHaveAttribute('data-anchor', 'top-left')
  await expect(desktopBar.locator('.aiws-floating-select')).toHaveCount(0)
  await page.getByTestId('aiws-run-toggle').click()
  await expect(desktopBar.locator('.aiws-floating-select')).toHaveCount(1)
  await expect(page.getByTestId('aiws-map-places-map')).toBeVisible()
  await expect(page.getByTestId('aiws-cell-frame-places-table')).toBeVisible()
  const phone = await browser.newPage({ ...devices['Pixel 7'], viewport: { width: 390, height: 844 } })
  try {
    await phone.route('https://tile.openstreetmap.org/**', (route) => route.abort())
    await openWorkspacePage(phone, user, ws.workspace_id, 'page')
    const bar = phone.getByTestId('aiws-floating-days')
    const map = phone.getByTestId('aiws-floating-places-map')
    const table = phone.getByTestId('aiws-floating-places-table')
    await expect(bar).toHaveAttribute('data-anchor','bottom-left')
    await expect(map).toBeVisible()
    await expect(phone.getByTestId('aiws-map-places-map')).toHaveCount(1)
    await expect(phone.getByTestId('aiws-cell-frame-places-table')).toHaveCount(0)
    expect((await map.boundingBox())!.height).toBeGreaterThan(500)
    await openPhoneMenu(phone, ['aiws-menu-view', 'aiws-menu-floating'])
    await phone.getByTestId('aiws-locate-places-table').tap()
    await expect(map).not.toBeVisible()
    await expect(table.getByTestId('aiws-table-places-table')).toHaveAttribute('data-layout','cards')
    await table.getByTestId('aiws-table-card').first().tap()
    await expect(phone.getByTestId('aiws-table-record-panel')).toBeVisible()
    await phone.getByTestId('aiws-table-record-close').tap()
    await expect(phone.getByTestId('aiws-table-record-panel')).not.toBeVisible()
    await expect(table).toBeVisible()
    for (const [width,height] of [[320,620],[620,320]]) {
      await phone.setViewportSize({ width, height })
      await expect(bar).toBeVisible()
      await expect(table).toBeVisible()
      await expect(phone.locator('[data-block-id=places-table]')).toHaveCount(1)
      await expect.poll(async () => (await table.boundingBox())!.width).toBeGreaterThan(width - 20)
    }
    const last = table.locator('[data-testid="aiws-table-card"][data-record-id="place-9"]')
    await table.getByTestId('aiws-table-scroll-places-table').evaluate((el) => { el.scrollTop = el.scrollHeight })
    await expect(last).toBeInViewport()
    await last.tap()
    await expect(phone.getByTestId('aiws-table-record-panel')).toHaveAttribute('data-record-id', 'place-9')
    await phone.getByTestId('aiws-table-record-close').tap()
    await phoneRow(phone).getByTestId('mobile-header-back').tap()
    await expect(map).toBeVisible()
    await phoneRow(phone).getByTestId('mobile-header-back').tap()
    await expect(map).not.toBeVisible()
    await expect(phone.getByTestId('aiws-cell-frame-places-table')).toBeVisible()
    for (const [id, placement] of placements) expect((await api.read(user, ws.workspace_id, id)).placement).toEqual(placement)
    expect(await head()).toBe(seq)
    for (const id of ['places-map', 'places-table']) {
      await openPhoneMenu(phone, ['aiws-menu-view', 'aiws-menu-floating'])
      await phone.getByTestId(`aiws-locate-${id}`).tap()
      await expect(phone.getByTestId(`aiws-floating-${id}`)).toBeVisible()
    }
    const removed = await api.read(user, ws.workspace_id, 'places-table')
    await commit(api, ws, [{ op: 'entity.delete', entity_id: 'places-table', expect: { rev: removed.life_rev } }])
    await expect(map).toBeVisible()
    await phoneRow(phone).getByTestId('mobile-header-back').tap()
    await expect(map).not.toBeVisible()
  } finally {
    await phone.close()
  }
})
