/* 标准对象的交互改进 (design/workspace/标准对象的交互改进.md §9): object states, hover affordances, the Miro-style
 * selection box with rotation, the icon near toolbar, in-place editing, locking and the version check. */

import { devices, type Page } from '@playwright/test'
import { blockCenter, fitAll, openCanvas, openProperties, setCanvasMode, test, expect, wishCard, wishStageEnded, wishStep, zoomIn, type Api } from './fixtures'

const ALICE = 'tok-alice'
const SHOTS = 'test-results/aiworkspace-objects'

/** The quarterly demo plus a note, a shape and a second rich text on the analysis canvas. */
async function objectsWorkspace(api: Api, title: string) {
  const ws = await api.demo(ALICE, 'quarterly', title)
  await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'note-1', type_id: 'buckyos.annotation', parent_id: 'sf-analysis-content', order_key: 'x1', payload: { kind: 'note', body: '记得核对华南的成本', style: { color: '#fff2cc' } } },
    { op: 'entity.create', entity_id: 'blk-note', type_id: 'buckyos.cell', parent_id: 'sf-analysis', order_key: 'x1', placement: { x: 40, y: 640, w: 220, h: 160 }, payload: { view: { type: 'note' }, source_ref: { entity_id: 'note-1' } } },
    { op: 'entity.create', entity_id: 'blk-shape', type_id: 'buckyos.cell', parent_id: 'sf-analysis', order_key: 'x2', placement: { x: 300, y: 640, w: 160, h: 120 }, payload: { view: { type: 'shape' }, title: '流程', config: { shape: 'ellipse', fill: '#e8f0fe', stroke: '#4f8df7' } } },
  ])
  return ws
}

async function shot(page: Page, name: string) {
  await page.getByTestId('aiws-canvas-view').screenshot({ path: `${SHOTS}/${name}.png` })
}

async function hover(page: Page, blockId: string) {
  const c = await blockCenter(page, blockId)
  await page.mouse.move(c.x - 5, c.y - 5)
  await page.mouse.move(c.x, c.y)
}

/** Hover a wish's card on its title row: its request field (most of an editable card) is a field, which no Block's hover
 * covers. */
async function hoverWish(page: Page) {
  const title = (await wishCard(page, 'wish-analysis').getByTestId('aiws-wish-title').boundingBox())!
  await page.mouse.move(title.x + 5, title.y + title.height / 2 - 2)
  await page.mouse.move(title.x + 10, title.y + title.height / 2)
}

test('OX01/OX02/OX06 resting objects draw no host frame; hover shows the outline and affordances; selection shows round handles', async ({ page, api }) => {
  const ws = await objectsWorkspace(api, `ox01 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await fitAll(page)
  await expect(page.getByTestId('aiws-canvas-block-blk-note')).toBeVisible()
  // OX01: the host frame is transparent and borderless; the types draw their own look
  for (const id of ['blk-intro', 'blk-sales', 'blk-kpi']) {
    const frame = page.getByTestId(`aiws-canvas-block-${id}`)
    await expect(frame).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)')
    await expect(frame).toHaveCSS('border-top-width', '0px')
  }
  await page.mouse.move(5, 500)
  await shot(page, 'ox01-rest-light')

  // OX02: a solid outline at once, the name label after a short delay; nothing while dragging
  await hover(page, 'blk-sales')
  await expect(page.getByTestId('aiws-hover-outline')).toBeVisible()
  await expect(page.getByTestId('aiws-cell-title-blk-sales')).toBeVisible()
  await expect(page.getByTestId('aiws-afford-name')).toHaveCount(0)
  await expect(page.getByTestId('aiws-afford-add-row')).toHaveCount(0)
  await shot(page, 'ox02-hover-table')
  await page.mouse.move(5, 500)
  await expect(page.getByTestId('aiws-afford-name')).toHaveCount(0)
  // a wish: its name; its card carries its own buttons, nothing floats over it (许愿格交互升级 §3.6)
  await hoverWish(page)
  await expect(page.getByTestId('aiws-afford-name')).toBeVisible()
  await expect(page.getByTestId('aiws-afford-wish-run')).toHaveCount(0)
  await expect(page.getByTestId('aiws-afford-open')).toHaveCount(0)
  await shot(page, 'ox02-hover-wish')
  await hover(page, 'blk-note')
  await expect(page.getByTestId('aiws-afford-reply')).toBeVisible()

  // OX06: corner handles are circles, edges resize, the rotation handle sits outside the bottom-left corner
  await page.getByTestId('aiws-canvas-block-blk-shape').click()
  await expect(page.getByTestId('aiws-selection-blk-shape')).toBeVisible()
  for (const h of ['nw', 'ne', 'se', 'sw']) await expect(page.getByTestId(`aiws-handle-${h}`)).toBeVisible()
  await expect(page.getByTestId('aiws-handle-n')).toHaveCount(0)
  await expect(page.getByTestId('aiws-edge-e')).toBeAttached()
  await expect(page.getByTestId('aiws-rotate-handle')).toBeVisible()
  await expect(page.getByTestId('aiws-near-shape-kind')).toBeVisible()
  await shot(page, 'ox06-selected-shape')

  // dragging hides the affordances and the toolbar
  const c = await blockCenter(page, 'blk-shape')
  await page.mouse.move(c.x, c.y)
  await page.mouse.down()
  await page.mouse.move(c.x + 40, c.y + 10, { steps: 4 })
  await expect(page.getByTestId('aiws-near-toolbar')).toHaveCount(0)
  await expect(page.locator('.aiws-afford')).toHaveCount(0)
  await page.mouse.up()
})

test('OX01 dark theme: resting, hovered and selected objects read on the dark canvas', async ({ page, api }) => {
  const ws = await objectsWorkspace(api, `ox01d ${Date.now()}`)
  await page.addInitScript(() => { window.localStorage.setItem('buckyos.prototype.theme.v1', 'dark') })
  await openCanvas(page, ALICE, ws.workspace_id)
  await fitAll(page)
  await expect(page.getByTestId('aiws-canvas-block-blk-note')).toBeVisible()
  await page.mouse.move(5, 500)
  await shot(page, 'ox01-rest-dark')
  await hoverWish(page)
  await expect(page.getByTestId('aiws-afford-name')).toBeVisible()
  await shot(page, 'ox02-hover-wish-dark')
  await page.getByTestId('aiws-canvas-block-blk-note').click()
  await expect(page.getByTestId('aiws-near-note-color')).toBeVisible()
  await shot(page, 'ox06-selected-note-dark')
})

test('OX03/OX13 a wish is its card: its tab, next step and request take the first click without selecting the Block; a press elsewhere on it selects it and a drag moves it; no side panel; the toolbar runs only a macro', async ({ page, api }) => {
  const ws = await objectsWorkspace(api, `ox03 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const block = page.getByTestId('aiws-canvas-block-blk-wish')
  const card = wishCard(page, 'wish-analysis')
  await expect(block).not.toHaveClass(/is-selected/)
  // the next step acts on the first click (the analysis runs) and selects nothing
  await wishStep(page, api, ALICE, ws.workspace_id, 'wish-analysis', 'analyze')
  await expect(block).not.toHaveClass(/is-selected/)
  await expect(page.getByTestId('aiws-side-panel')).toHaveCount(0)
  await shot(page, 'ox13-wish-card')
  // so does a tab, and the request's field takes the caret
  await card.getByTestId('aiws-wish-tab-prompt').click()
  await expect(card).toHaveAttribute('data-tab', 'prompt')
  await card.getByTestId('aiws-wish-prompt').click()
  await expect(card.getByTestId('aiws-wish-prompt')).toBeFocused()
  await expect(block).not.toHaveClass(/is-selected/)
  await card.getByTestId('aiws-wish-prompt').press('Escape')
  // its title is the card itself: a press selects the Block; the toolbar has no run before there is a macro
  await card.getByTestId('aiws-wish-title').click()
  await expect(block).toHaveClass(/is-selected/)
  await expect(page.getByTestId('aiws-near-toolbar')).toBeVisible()
  await expect(page.getByTestId('aiws-near-wish-run')).toHaveCount(0)
  // a drag from there moves it
  const at = (await api.read(ALICE, ws.workspace_id, 'blk-wish')).placement as { x: number; y: number }
  const title = (await card.getByTestId('aiws-wish-title').boundingBox())!
  await page.mouse.move(title.x + 20, title.y + title.height / 2)
  await page.mouse.down()
  await page.mouse.move(title.x + 80, title.y + title.height / 2 + 40, { steps: 8 })
  await page.mouse.up()
  await expect.poll(async () => ((await api.read(ALICE, ws.workspace_id, 'blk-wish')).placement as { x: number }).x).toBeGreaterThan(at.x)
  // coded: the toolbar's run is the card's run button, the macro and nothing else
  await wishStep(page, api, ALICE, ws.workspace_id, 'wish-analysis', 'code', { tab: 'analysis' })
  await card.getByTestId('aiws-wish-title').click()
  await expect(page.getByTestId('aiws-near-wish-run')).toBeEnabled()
  const before = (await api.history(ALICE, ws.workspace_id, 'wish-analysis')).run[0]?.id
  await page.getByTestId('aiws-near-wish-run').click()
  expect((await wishStageEnded(page, api, ALICE, ws.workspace_id, 'wish-analysis', 'run', before)).ok).toBe(true)
  expect((await api.history(ALICE, ws.workspace_id, 'wish-analysis')).results_count).toBe(1)
  await expect(page.getByTestId('aiws-side-panel')).toHaveCount(0)
})

test('OX04/OX12 the table: "+ row" on hover adds a record; filter, fields and new record are toolbar tools, not a bar in the Block', async ({ page, api }) => {
  const ws = await objectsWorkspace(api, `ox04 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await fitAll(page)
  const before = (await api.table(ALICE, ws.workspace_id, { source_id: 'sales', limit: 1 })).total
  await hover(page, 'blk-sales')
  await page.getByTestId('aiws-add-record-blk-sales').hover()
  await page.getByTestId('aiws-add-record-blk-sales').click()
  const frame = page.getByTestId('aiws-canvas-block-blk-sales')
  const form = page.getByTestId('aiws-table-record-panel')
  await expect(form).toHaveAttribute('data-mode', 'new')
  await expect(form.getByLabel('新记录 区域')).toBeFocused()
  await page.keyboard.type('东北')
  await form.getByLabel('新记录 产品').fill('雪地靴')
  await form.getByTestId('aiws-table-record-add').click()
  await expect(form).toHaveCount(0)
  await expect.poll(async () => (await api.table(ALICE, ws.workspace_id, { source_id: 'sales', limit: 1 })).total).toBe(before + 1)
  // editing: no bar inside the Block; the tools are in the near toolbar and show which panel is open
  await expect(frame.locator('.aiws-table-bar')).toHaveCount(0)
  await page.getByTestId('aiws-near-table-filter').click()
  await expect(frame.locator('.aiws-filter-panel')).toBeVisible()
  await expect(page.getByTestId('aiws-near-table-filter')).toHaveAttribute('aria-pressed', 'true')
  await page.getByTestId('aiws-near-table-fields').click()
  const manager = page.getByRole('dialog').getByTestId('aiws-field-manager')
  await expect(manager).toBeVisible()
  await expect(frame.getByTestId('aiws-field-manager')).toHaveCount(0)
  // a plain selection offers the same tools and opens the editor on the right panel
  await page.keyboard.press('Escape')
  await expect(manager).toHaveCount(0)
  await page.mouse.click(600, 860)
  await page.getByTestId('aiws-canvas-block-blk-sales').click({ position: { x: 20, y: 10 } })
  await page.getByTestId('aiws-near-table-filter').click()
  await expect(frame.locator('.aiws-filter-panel')).toBeVisible()
})

test('OX05/OX11 notes: typing starts editing, the colour and size come from the toolbar, a reply is an annotation on the note', async ({ page, api }) => {
  const ws = await objectsWorkspace(api, `ox05 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await fitAll(page)
  const note = page.getByTestId('aiws-canvas-block-blk-note')
  await note.click()
  // a selected note takes typing at once; its look does not change while editing (no frame, no status row)
  await page.keyboard.type('!')
  await expect(note.getByLabel('便签内容')).toBeFocused()
  await expect(note.locator('.aiws-note-meta')).toHaveCount(0)
  await page.keyboard.press('Escape')
  await page.mouse.click(600, 860)
  await expect.poll(async () => (await api.read(ALICE, ws.workspace_id, 'note-1')).content.payload.body).toBe('记得核对华南的成本!')
  // colour and size
  await note.click()
  await page.getByTestId('aiws-near-note-color').click()
  await page.getByTestId('aiws-color-dbe8ff').click()
  await expect.poll(async () => (await api.read(ALICE, ws.workspace_id, 'note-1')).content.payload.style.color).toBe('#dbe8ff')
  await expect(note.locator('.aiws-note')).toHaveCSS('background-color', 'rgb(219, 232, 255)')
  await page.getByTestId('aiws-near-note-size').click()
  await page.getByTestId('aiws-near-note-size-l').click()
  await expect(note.locator('.aiws-note')).toHaveAttribute('data-size', 'l')
  await openProperties(page)
  const looks = page.getByTestId('aiws-props-panel').getByTestId('aiws-note-looks')
  await expect(looks.getByRole('button')).toHaveCount(6)
  const pin = looks.getByRole('button').filter({ has: page.locator('[data-look="pin"]') })
  await pin.click()
  await expect(pin).toHaveAttribute('aria-pressed', 'true')
  await expect.poll(async () => (await api.read(ALICE, ws.workspace_id, 'note-1')).content.payload.style).toMatchObject({ look: 'pin', size: 'l', color: '#dbe8ff' })
  await page.getByTestId('aiws-props-close').click()
  await expect(note.locator('.aiws-note')).toHaveAttribute('data-look', 'pin')
  await page.getByTestId('aiws-near-note-reply').click()
  await expect(page.getByTestId('aiws-annotations-filter')).toContainText('记得核对华南的成本!')
  await page.getByLabel('评论内容').fill('已核对，没问题')
  await page.getByTestId('aiws-annotation-save').click()
  await expect(page.getByTestId('aiws-note-replies-note-1').locator('.aiws-message-count')).toHaveText('1')
  const reply = (await api.outline(ALICE, ws.workspace_id)).find((e: { type_id: string; target_id?: string }) => e.type_id === 'buckyos.annotation' && e.target_id === 'note-1')
  expect(reply).toBeTruthy()
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('aiws-discussion')).toHaveCount(0)
  await page.getByTestId('aiws-note-replies-note-1').click()
  await expect(page.getByTestId('aiws-annotations-filter')).toBeVisible()
  await expect(page.getByTestId('aiws-annotation')).toHaveCount(1)
  await page.getByTestId('aiws-annotations-filter-clear').click()
  await expect(page.getByTestId('aiws-annotations-filter')).toHaveCount(0)
})

test('OX06/OX07 resize by corner and edge (notes keep their proportions), rotate with the handle (Shift snaps 15°), and the turn survives reload, grouping and hit tests', async ({ page, api }) => {
  const ws = await objectsWorkspace(api, `ox07 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await fitAll(page)
  const placement = async (id: string) => (await api.outline(ALICE, ws.workspace_id)).find((e: { entity_id: string }) => e.entity_id === id).placement
  // edge: one direction only
  await page.getByTestId('aiws-canvas-block-blk-shape').click()
  const edge = await page.getByTestId('aiws-handle-ne').boundingBox()
  const east = await page.getByTestId('aiws-handle-se').boundingBox()
  if (!edge || !east) throw new Error('no handles')
  const ex = edge.x + edge.width / 2, ey = (edge.y + east.y) / 2 + edge.height / 2
  await page.mouse.move(ex, ey)
  await page.mouse.down()
  await page.mouse.move(ex + 30, ey + 30, { steps: 5 })
  await expect(page.getByTestId('aiws-gesture-hint')).toContainText('×')
  await page.mouse.up()
  await expect.poll(async () => (await placement('blk-shape')).w).toBeGreaterThan(160)
  expect((await placement('blk-shape')).h).toBe(120)
  // a note's corner keeps the proportions
  await page.getByTestId('aiws-canvas-block-blk-note').click()
  const se = await page.getByTestId('aiws-handle-se').boundingBox()
  if (!se) throw new Error('no se handle')
  await page.mouse.move(se.x + se.width / 2, se.y + se.height / 2)
  await page.mouse.down()
  await page.mouse.move(se.x + 60, se.y + 5, { steps: 5 })
  await page.mouse.up()
  await expect.poll(async () => (await placement('blk-note')).w).toBeGreaterThan(220)
  const resized = await placement('blk-note')
  expect(Math.abs(resized.w / resized.h - 220 / 160)).toBeLessThan(0.02)
  // rotate with Shift: snapped to 15°
  await page.getByTestId('aiws-canvas-block-blk-shape').click()
  const handle = await page.getByTestId('aiws-rotate-handle').boundingBox()
  const box = await page.getByTestId('aiws-canvas-block-blk-shape').boundingBox()
  if (!handle || !box) throw new Error('no rotation handle')
  const centre = { x: box.x + box.width / 2, y: box.y + box.height / 2 }
  await page.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2)
  await page.keyboard.down('Shift')
  await page.mouse.down()
  // a quarter turn clockwise about the centre
  const r = Math.hypot(handle.x + handle.width / 2 - centre.x, handle.y + handle.height / 2 - centre.y)
  const a0 = Math.atan2(handle.y + handle.height / 2 - centre.y, handle.x + handle.width / 2 - centre.x)
  for (let i = 1; i <= 6; i++) { const a = a0 + (Math.PI / 2) * (i / 6) + 0.05; await page.mouse.move(centre.x + r * Math.cos(a), centre.y + r * Math.sin(a)) }
  await expect(page.getByTestId('aiws-gesture-hint')).toContainText('°')
  await page.mouse.up()
  await page.keyboard.up('Shift')
  await expect.poll(async () => (await placement('blk-shape')).rotation).toBe(90)
  await expect(page.getByTestId('aiws-canvas-block-blk-shape')).toHaveAttribute('data-rotation', '90')
  await expect(page.getByTestId('aiws-selection-blk-shape')).toHaveAttribute('transform', /rotate\(90 /)
  // a rotated Block is hit inside its turned shape
  await page.mouse.click(600, 860)
  await page.mouse.click(centre.x, centre.y)
  await expect(page.getByTestId('aiws-selection-blk-shape')).toBeVisible()
  // moving keeps the turn; grouping and ungrouping keep it too
  await page.keyboard.press('ArrowRight')
  await expect.poll(async () => (await placement('blk-shape')).x).toBe(301)
  expect((await placement('blk-shape')).rotation).toBe(90)
  await page.keyboard.down('Shift')
  await page.getByTestId('aiws-canvas-block-blk-note').click()
  await page.keyboard.up('Shift')
  await page.getByTestId('aiws-near-group').click()
  await expect.poll(async () => (await api.outline(ALICE, ws.workspace_id)).find((e: { entity_id: string }) => e.entity_id === 'blk-shape').parent_id).not.toBe('sf-analysis')
  expect((await placement('blk-shape')).rotation).toBe(90)
  // the new group is selected once its Commit is answered: then the shortcut ungroups it
  await expect(page.getByTestId('aiws-near-ungroup')).toBeVisible()
  await page.keyboard.press('Control+Shift+G')
  await expect.poll(async () => (await api.outline(ALICE, ws.workspace_id)).find((e: { entity_id: string }) => e.entity_id === 'blk-shape').parent_id).toBe('sf-analysis')
  expect((await placement('blk-shape')).rotation).toBe(90)
  // after a reload the turn is drawn the same; double-clicking the handle turns it back
  await page.reload()
  await openCanvas(page, ALICE, ws.workspace_id)
  await fitAll(page)
  await expect(page.getByTestId('aiws-canvas-block-blk-shape')).toHaveAttribute('data-rotation', '90')
  await page.getByTestId('aiws-canvas-block-blk-shape').click()
  await page.getByTestId('aiws-rotate-handle').dblclick()
  await expect.poll(async () => (await placement('blk-shape')).rotation ?? 0).toBe(0)
})

test('OX08/OX09 several objects: member outlines and one group box; locked objects keep still, refuse deletion and offer only unlock', async ({ page, api }) => {
  const ws = await objectsWorkspace(api, `ox09 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await fitAll(page)
  await page.getByTestId('aiws-canvas-block-blk-note').click()
  await page.keyboard.down('Shift')
  await page.getByTestId('aiws-canvas-block-blk-shape').click()
  await page.keyboard.up('Shift')
  await expect(page.getByTestId('aiws-multi-selection')).toBeVisible()
  await expect(page.locator('.aiws-selection-box.is-member')).toHaveCount(2)
  await expect(page.getByTestId('aiws-near-group')).toBeVisible()
  await expect(page.getByTestId('aiws-handle-se')).toHaveCount(0)
  // lock the shape
  await page.mouse.click(600, 860)
  await page.getByTestId('aiws-canvas-block-blk-shape').click()
  await page.getByTestId('aiws-near-lock').click()
  await expect.poll(async () => (await api.outline(ALICE, ws.workspace_id)).find((e: { entity_id: string }) => e.entity_id === 'blk-shape').locked).toBe(true)
  await expect(page.getByTestId('aiws-lock-badge')).toBeVisible()
  await expect(page.getByTestId('aiws-handle-se')).toHaveCount(0)
  await expect(page.getByTestId('aiws-rotate-handle')).toHaveCount(0)
  await expect(page.getByTestId('aiws-near-unlock')).toBeVisible()
  await expect(page.getByTestId('aiws-near-shape-kind')).toHaveCount(0)
  await shot(page, 'ox09-locked')
  // dragging does not move it; Delete skips it with a note
  const before = (await api.outline(ALICE, ws.workspace_id)).find((e: { entity_id: string }) => e.entity_id === 'blk-shape').placement
  const c = await blockCenter(page, 'blk-shape')
  await page.mouse.move(c.x, c.y)
  await page.mouse.down()
  await page.mouse.move(c.x + 60, c.y + 40, { steps: 5 })
  await page.mouse.up()
  await page.keyboard.press('Delete')
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '已锁定' })).toBeVisible()
  const after = (await api.outline(ALICE, ws.workspace_id)).find((e: { entity_id: string }) => e.entity_id === 'blk-shape')
  expect(after.placement).toEqual(before)
  expect(after.deleted ?? false).toBe(false)
  // in a selection with others only the unlocked ones move
  await page.keyboard.down('Shift')
  await page.getByTestId('aiws-canvas-block-blk-note').click()
  await page.keyboard.up('Shift')
  await page.keyboard.press('ArrowDown')
  await expect.poll(async () => (await api.outline(ALICE, ws.workspace_id)).find((e: { entity_id: string }) => e.entity_id === 'blk-note').placement.y).toBe(641)
  expect((await api.outline(ALICE, ws.workspace_id)).find((e: { entity_id: string }) => e.entity_id === 'blk-shape').placement).toEqual(before)
  // unlock
  await page.mouse.click(600, 860)
  await page.getByTestId('aiws-canvas-block-blk-shape').click()
  await page.getByTestId('aiws-near-unlock').click()
  await expect(page.getByTestId('aiws-handle-se')).toBeVisible()
  expect((await api.outline(ALICE, ws.workspace_id)).find((e: { entity_id: string }) => e.entity_id === 'blk-shape').locked ?? null).toBeNull()
  // view mode: a selection box, no handles, no type tools
  await setCanvasMode(page, 'view')
  await page.getByTestId('aiws-canvas-block-blk-shape').click()
  await expect(page.getByTestId('aiws-selection-blk-shape')).toBeVisible()
  await expect(page.getByTestId('aiws-handle-se')).toHaveCount(0)
  await expect(page.getByTestId('aiws-near-shape-kind')).toHaveCount(0)
})

test('OX10 rich text: double-click, Enter or typing opens it in place; the format tools are in the near toolbar and follow the caret; links come from a searchable list', async ({ page, api }) => {
  const ws = await objectsWorkspace(api, `ox10 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await fitAll(page)
  const intro = page.getByTestId('aiws-canvas-block-blk-intro')
  // typing on a selected text appends at the end
  await intro.click()
  await expect(page.getByTestId('aiws-near-text-size')).toBeVisible()
  await page.keyboard.type('X')
  const prose = page.getByTestId('aiws-richtext-intro')
  await expect(prose).toBeFocused()
  await expect(prose).toContainText('更新结果。X')
  // no toolbar, lock bar or form inside the Block; the format tools are in the near toolbar
  await expect(intro.locator('.aiws-inline-tools, .aiws-toolbar, .aiws-lock-bar, select')).toHaveCount(0)
  await expect(page.getByTestId('aiws-near-bold')).toBeVisible()
  await expect(page.getByTestId('aiws-near-bold')).toHaveAttribute('aria-pressed', 'false')
  await page.keyboard.press('Shift+ArrowLeft')
  // with a selection the character formats are in the bubble at it as well
  const near = page.getByTestId('aiws-near-toolbar')
  await near.getByTestId('aiws-near-bold').click()
  await expect(near.getByTestId('aiws-near-bold')).toHaveAttribute('aria-pressed', 'true')
  await expect(prose.locator('strong')).toHaveText('X')
  await shot(page, 'ox10-richtext-editing')
  // block type and the searchable link picker
  await page.getByTestId('aiws-near-block-type').click()
  await page.getByTestId('aiws-near-block-type-h2').click()
  await expect(prose.locator('h2')).toHaveCount(1)
  await page.keyboard.press('End')
  await near.getByTestId('aiws-near-link').click()
  await page.getByTestId('aiws-link-kind-link').click()
  await page.getByTestId('aiws-link-search').fill('原始销售')
  await page.getByTestId('aiws-link-pick-sales').click()
  await expect(prose.locator('.aiws-object-link')).toContainText('原始销售数据')
  // Esc leaves the editor with the text committed
  await page.keyboard.press('Escape')
  await page.mouse.click(600, 860)
  await expect.poll(async () => JSON.stringify((await api.read(ALICE, ws.workspace_id, 'intro')).content.content)).toContain('"type":"strong"')
  // a size for the whole Block
  await intro.click()
  await page.getByTestId('aiws-near-text-size').click()
  await page.getByTestId('aiws-near-text-size-l').click()
  await expect(intro.locator('[data-text-size="l"]')).toBeVisible()
})

test('OX10 double-click preserves the canvas viewport, text layout and caret', async ({ page, api }) => {
  const ws = await api.demo(ALICE, 'quarterly', `in-place rich text ${Date.now()}`)
  const result = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'text', type_id: 'buckyos.richtext', parent_id: 'sf-analysis-content', order_key: 'z', payload: {
      content: { type: 'doc', content: [
        { type: 'paragraph', attrs: { block_id: 'title' }, content: [{ type: 'text', text: '机制的思考' }] },
        { type: 'paragraph', attrs: { block_id: 'blank' } },
        { type: 'paragraph', attrs: { block_id: 'line' }, content: [{ type: 'text', text: '第一行' }, { type: 'hard_break' }] },
        { type: 'paragraph', attrs: { block_id: 'session' }, content: [{ type: 'text', text: 'session要不要使用memory?' }] },
        { type: 'paragraph', attrs: { block_id: 'work' }, content: [{ type: 'text', text: 'work是否只读?' }] },
      ] },
    } },
    { op: 'entity.create', entity_id: 'blk-text', type_id: 'buckyos.cell', parent_id: 'sf-analysis', order_key: 'z',
      placement: { x: 200, y: 220, w: 2100, h: 100 }, payload: { view: { type: 'richtext' }, source_ref: { entity_id: 'text' } } },
  ])
  expect(result.status, JSON.stringify(result)).toBe('accepted')
  await openCanvas(page, ALICE, ws.workspace_id)
  await zoomIn(page)
  const block = page.getByTestId('aiws-canvas-block-blk-text')
  const paragraphs = block.locator('.aiws-prose > p')
  await expect(paragraphs).toHaveCount(5)
  const body = page.getByTestId('aiws-block-blk-text')
  await body.evaluate((el) => { el.scrollTop = 40 })
  await expect(body).toHaveJSProperty('scrollTop', 40)
  const layout = () => paragraphs.evaluateAll((ps) => ps.map((p) => {
    const { x, y, height } = p.getBoundingClientRect()
    return { x, y, height }
  }))
  const before = await layout()
  const world = page.getByTestId('aiws-world')
  const transform = await world.evaluate((el) => getComputedStyle(el).transform)
  const point = await paragraphs.nth(3).evaluate((p) => {
    const range = document.createRange()
    range.setStart(p.firstChild!, 'session'.length)
    range.collapse(true)
    const { x, y, height } = range.getBoundingClientRect()
    return { x, y: y + height / 2 }
  })
  await page.mouse.dblclick(point.x, point.y)
  await expect(page.getByTestId('aiws-richtext-text')).toBeFocused()
  await expect(world).toHaveCSS('transform', transform)
  await expect(body).toHaveJSProperty('scrollTop', 40)
  expect(await layout()).toEqual(before)
  await page.keyboard.insertText('|')
  await expect(paragraphs.nth(3)).toHaveText('session|要不要使用memory?')
})

test('OX14 the near toolbar avoids the floating toolbars and moves what does not fit into "more"; the context menu lists the same actions', async ({ page, api }) => {
  const ws = await objectsWorkspace(api, `ox14 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await fitAll(page)
  await page.getByTestId('aiws-canvas-block-blk-intro').dblclick()
  await expect(page.getByTestId('aiws-near-bold')).toBeVisible()
  const slots = () => page.locator('[data-testid="aiws-near-toolbar"] [data-near-index] [data-testid^="aiws-near-"]').evaluateAll((els) => els.map((el) => el.getAttribute('data-testid') ?? ''))
  const full = await slots()
  // the application window narrowed (as UI-P02 does): the toolbar stays inside it and clear of the floating toolbars
  const root = page.getByTestId('aiws-root')
  for (const width of [1024, 768, 560]) {
    await root.evaluate((el, w) => { el.style.width = `${w}px`; el.style.flex = 'none' }, width)
    const area = await page.getByTestId('aiws-canvas').boundingBox()
    if (!area) throw new Error('no canvas')
    await expect.poll(async () => { const b = await page.getByTestId('aiws-near-toolbar').boundingBox(); return b ? b.x + b.width : Infinity }).toBeLessThanOrEqual(area.x + area.width)
    const bar = await page.getByTestId('aiws-near-toolbar').boundingBox()
    const tools = await page.getByTestId('aiws-main-toolbar').boundingBox()
    if (bar && tools) expect(bar.y >= tools.y + tools.height || bar.x >= tools.x + tools.width).toBe(true)
  }
  const shown = await slots()
  expect(shown.length).toBeLessThan(full.length)
  // what does not fit is in "more" (the AI button is the last of the row)
  await page.getByTestId('aiws-near-more').click()
  await expect(page.getByRole('menu').getByTestId('aiws-near-ai')).toBeVisible()
  await page.keyboard.press('Escape')
  await root.evaluate((el) => { el.style.width = ''; el.style.flex = '' })
  // the context menu of a Block: the same actions as "more", delete included
  await page.mouse.click(600, 860)
  await page.getByTestId('aiws-canvas-block-blk-shape').click({ button: 'right' })
  await expect(page.getByTestId('aiws-menu-delete')).toBeVisible()
  // more than twelve items: "arrange" (lock, order, move to canvas) is a submenu (UI 框架 PRD §10.3)
  await page.getByTestId('aiws-menu-group-arrange').click()
  await expect(page.getByTestId('aiws-menu-lock')).toBeVisible()
})

test('OX19 a service on another protocol version stops this page with "please refresh" instead of a broken session', async ({ page, api }) => {
  const ws = await objectsWorkspace(api, `ox19 ${Date.now()}`)
  // the service answers as a newer version would
  await page.route('**/kapi/aiworkspace**', async (route) => {
    const body = route.request().postDataJSON() as { method?: string } | null
    if (body?.method !== 'ws.get_info') { await route.continue(); return }
    const response = await route.fetch()
    const json = await response.json() as { result?: { protocol_version?: string } }
    if (json.result) json.result.protocol_version = '9.9'
    await route.fulfill({ response, json })
  })
  await openCanvas(page, ALICE, ws.workspace_id).catch(() => undefined)
  await expect(page.getByTestId('aiws-stopped')).toContainText('请刷新页面', { timeout: 30_000 })
  await expect(page.getByTestId('aiws-canvas-block-blk-note')).toBeVisible()
})

test.describe('OX15 a tablet (touch, not a phone)', () => {
  const { defaultBrowserType: _browser, ...tablet } = devices['iPad Pro 11 landscape']
  void _browser
  test.use({ ...tablet })

  test('handles are large enough for a finger and the affordances show on selection', async ({ page, api }) => {
    const ws = await objectsWorkspace(api, `ox15 ${Date.now()}`)
    await openCanvas(page, ALICE, ws.workspace_id)
    await fitAll(page)
    await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-pointer', 'touch')
    // (on its title: the card's request field, tabs and buttons take a tap themselves)
    const title = (await wishCard(page, 'wish-analysis').getByTestId('aiws-wish-title').boundingBox())!
    await page.touchscreen.tap(title.x + 10, title.y + title.height / 2)
    await expect(page.getByTestId('aiws-selection-blk-wish')).toBeVisible()
    await expect(page.getByTestId('aiws-handle-se')).toHaveAttribute('r', '7')
    await expect(page.locator('.aiws-handle-hit').first()).toHaveAttribute('r', '22')
    // no hover on touch: the affordances come with the selection
    await expect(page.getByTestId('aiws-afford-name')).toBeVisible()
    await expect(page.getByTestId('aiws-rotate-handle')).toHaveCSS('width', '36px')
    await shot(page, 'ox15-tablet-selected')
  })
})

test('ordinary canvas table hands the first click to the cell and appends once on Tab', async ({ page, api }) => {
  const ws = await api.rpc(ALICE, 'ws.create', { title: `Grid ${Date.now()}` })
  expect((await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'grid-data', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'h', payload: { kind: 'folder', system: 'surface_content', surface_id: 'grid-page' } },
    { op: 'entity.create', entity_id: 'grid-page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'h', payload: { kind: 'surface', title: 'Grid', layout: { mode: 'free' }, content_folder_id: 'grid-data' } },
  ])).status).toBe('accepted')
  await openCanvas(page, ALICE, ws.workspace_id)
  await page.getByTestId('aiws-tool-table').click()
  await page.getByTestId('aiws-tool-insert-table').click()
  await page.mouse.click(560, 330)
  const frame = page.locator('.aiws-frame-block[data-view="table"]')
  await expect(frame.getByRole('columnheader')).toHaveCount(3)
  await expect(frame.getByRole('gridcell')).toHaveCount(6)
  const id = (await frame.getAttribute('data-block-id'))!
  const view = await api.read(ALICE, ws.workspace_id, id)
  const source = view.content.payload.source_ref.entity_id
  const query = () => api.table(ALICE, ws.workspace_id, { source_id: source, limit: 10 })
  const fields = (await api.read(ALICE, ws.workspace_id, source)).content.fields
  const rows = (await query()).rows
  const first = frame.getByTestId(`aiws-cell-${rows[0].record_id}-${fields[0].field_id}`)
  await first.click()
  await first.getByRole('textbox').fill('323')
  await first.getByRole('textbox').press('Enter')
  await expect.poll(async () => (await query()).rows[0].values[fields[0].field_id]).toBe('323')
  const last = frame.getByTestId(`aiws-cell-${rows[1].record_id}-${fields[2].field_id}`)
  await last.click()
  await last.getByRole('textbox').fill('tail')
  await last.getByRole('textbox').press('Tab')
  await expect.poll(async () => (await query()).total).toBe(3)
  const added = (await query()).rows[2]
  await expect(frame.getByTestId(`aiws-cell-${added.record_id}-${fields[0].field_id}`).locator('[data-row]')).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(frame).toBeFocused()
  const name = frame.getByTestId(`aiws-cell-title-${id}`)
  const titleInput = frame.getByTestId(`aiws-cell-title-input-${id}`)
  await first.click()
  await expect(first.getByRole('textbox')).toBeFocused()
  await name.click()
  await expect(frame).toHaveClass(/is-selected/)
  await expect(frame).not.toHaveClass(/is-editing/)
  await expect(titleInput).toHaveCount(0)
  await first.click()
  await first.getByRole('textbox').fill('324')
  await name.dblclick()
  await expect(titleInput).toBeFocused()
  await titleInput.fill('Grid title')
  await titleInput.press('Enter')
  await expect.poll(async () => (await query()).rows[0].values[fields[0].field_id]).toBe('324')
  await expect(name).toHaveText('Grid title')
  await frame.getByTestId('aiws-table-properties').click()
  const properties = page.getByTestId('aiws-table-properties-panel')
  await properties.getByRole('checkbox', { name: '显示表头', exact: true }).click()
  await expect.poll(async () => (await api.read(ALICE, ws.workspace_id, id)).content.payload.config?.show_header).toBe(false)
  await properties.getByRole('combobox', { name: '表格风格', exact: true }).selectOption('striped')
  await page.keyboard.press('Escape')
  await expect(frame.getByRole('columnheader')).toHaveCount(0)
  await frame.getByTestId('aiws-table-toggle-layout').click()
  await expect(frame.getByTestId('aiws-table-card')).toHaveCount(3)
  await openCanvas(page, ALICE, ws.workspace_id)
  await expect(frame.getByTestId('aiws-table-card')).toHaveCount(3)
  await expect(name).toHaveText('Grid title')
  await frame.getByTestId('aiws-table-toggle-layout').click()
  await expect(first).toContainText('324')
  await expect(frame.getByRole('columnheader')).toHaveCount(0)
  await expect(frame.getByTestId(`aiws-table-${id}`)).toHaveAttribute('data-grid-style', 'striped')
})

async function accessGrid(api: Api, title: string, lockRequired: boolean) {
  const ws = await api.freeCanvas(ALICE, title)
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'rows', type_id: 'buckyos.table-source', name: 'Rows', parent_id: 'data', order_key: 'a', payload: {
      fields: [{ field_id: 'title', name: 'Title', type: 'text' }, { field_id: 'flag', name: 'Flag', type: 'boolean' }],
    } },
    { op: 'table.insert_records', source_id: 'rows', records: [{ record_id: 'one', values: { flag: false } }] },
    { op: 'entity.create', entity_id: 'grid', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 40, y: 40, w: 480, h: 240 },
      payload: { title: 'Rows', view: { type: 'table' }, source_ref: { entity_id: 'rows' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  if (lockRequired) {
    const policy = await api.commit(ALICE, ws, [{ op: 'entity.set_write_policy', entity_id: 'rows', policy: 'lock_required', expect: { rev: made.seq } }])
    expect(policy.status, JSON.stringify(policy)).toBe('accepted')
  }
  return ws
}

test('a static grid takes a required lock on first click and toggles a boolean exactly once', async ({ page, api }) => {
  const ws = await accessGrid(api, `first click lock ${Date.now()}`, true)
  await openCanvas(page, ALICE, ws.workspace_id)
  const frame = page.getByTestId('aiws-canvas-block-grid')
  const title = frame.getByTestId('aiws-cell-one-title')
  const holders = async () => (await api.rpc(ALICE, 'lock.list', { workspace_id: ws.workspace_id })).locks.map((lock: { principal: string }) => lock.principal)
  expect(await holders()).toEqual([])
  await title.click()
  await expect.poll(holders).toEqual(['alice'])
  await title.getByRole('textbox').fill('First click')
  await title.getByRole('textbox').press('Enter')
  await expect.poll(async () => (await api.cell(ALICE, ws.workspace_id, 'rows', 'one', 'title')).value).toBe('First click')
  await page.getByTestId('aiws-canvas').click({ position: { x: 850, y: 550 } })
  await expect.poll(holders).toEqual([])
  const seq = await api.headSeq(ALICE, ws.workspace_id)
  await frame.getByTestId('aiws-cell-one-flag').getByRole('checkbox').click()
  await expect.poll(holders).toEqual(['alice'])
  await expect.poll(async () => (await api.cell(ALICE, ws.workspace_id, 'rows', 'one', 'flag')).value).toBe(true)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(seq + 1)
})

test('a lock held by another principal leaves the static grid intact', async ({ page, api }) => {
  const ws = await accessGrid(api, `occupied table lock ${Date.now()}`, true)
  const bob = 'tok-bob'
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read', 'update'] }] })
  const taken = await api.rpc(bob, 'lock.acquire', { workspace_id: ws.workspace_id, session_id: 'other-editor', entity_ids: ['rows'] })
  expect(taken.locks).toHaveLength(1)
  await openCanvas(page, ALICE, ws.workspace_id)
  const frame = page.getByTestId('aiws-canvas-block-grid')
  const before = await api.headSeq(ALICE, ws.workspace_id)
  await frame.getByTestId('aiws-cell-one-flag').click()
  await page.getByTestId('aiws-near-lock-state').click()
  await expect(page.getByTestId('aiws-lock-holder')).toContainText('bob')
  await expect(frame.getByTestId('aiws-cell-one-title').getByRole('textbox')).toHaveCount(0)
  expect((await api.cell(ALICE, ws.workspace_id, 'rows', 'one', 'flag')).value).toBe(false)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(before)
})

test('a reader cannot edit a canvas grid; granting only append adds a row without changing the schema or view', async ({ page, api }) => {
  const ws = await accessGrid(api, `table append only ${Date.now()}`, false)
  const bob = 'tok-bob'
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read'] }] })
  await openCanvas(page, bob, ws.workspace_id)
  const frame = page.getByTestId('aiws-canvas-block-grid')
  const flag = frame.getByTestId('aiws-cell-one-flag')
  await flag.click()
  await expect(frame.getByTestId('aiws-add-record-grid')).toHaveCount(0)
  await expect(flag.getByRole('checkbox')).not.toBeChecked()
  expect((await api.cell(ALICE, ws.workspace_id, 'rows', 'one', 'flag')).value).toBe(false)

  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: '/data/Rows', allow: ['read', 'append'] }] })
  await openCanvas(page, bob, ws.workspace_id)
  const add = frame.getByTestId('aiws-add-record-grid')
  await add.hover()
  await add.click()
  await expect.poll(async () => (await api.table(ALICE, ws.workspace_id, { source_id: 'rows' })).total).toBe(2)
  await expect(frame.getByTestId('aiws-edge-column-grid')).toHaveCount(0)
  expect((await api.read(ALICE, ws.workspace_id, 'rows')).content.fields).toHaveLength(2)
  expect((await api.read(ALICE, ws.workspace_id, 'grid')).content.payload.fields).toBeUndefined()
})

test('sticky notes on a shape stack, expand and detach with their replies', async ({ page, api }) => {
  const ws = await objectsWorkspace(api, 'Shape notes ' + Date.now())
  const made = await api.commit(ALICE, ws, [
    ...Array.from({ length: 5 }, (_, i) => ({
      op: 'entity.create', entity_id: 'tag-' + i, type_id: 'buckyos.annotation', parent_id: 'sf-analysis-content', order_key: 'y' + (i + 1),
      payload: { kind: 'note', body: 'Tag ' + i, target: { entity_id: 'blk-shape' } },
    })),
    { op: 'entity.create', entity_id: 'response', type_id: 'buckyos.annotation', parent_id: 'sf-analysis-content', order_key: 'z1',
      payload: { kind: 'note', body: 'Under review', target: { entity_id: 'tag-2' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await openCanvas(page, ALICE, ws.workspace_id)
  await fitAll(page)
  const stack = page.getByTestId('aiws-attached-blk-shape')
  await expect(stack.locator('.aiws-paper')).toHaveCount(3)
  await stack.getByText('+2', { exact: true }).click()
  const list = page.locator('.aiws-thread-list button')
  await expect(list).toHaveCount(5)
  await list.filter({ hasText: 'Tag 2' }).click()
  await expect(page.getByTestId('aiws-annotation')).toContainText('Under review')
  await page.getByText('取下来', { exact: true }).click()
  await expect(stack.getByText('+1', { exact: true })).toBeVisible()
  await expect(page.getByTestId('aiws-note-tag-2').locator('.aiws-message-count')).toHaveText('1')
  await expect.poll(async () => (await api.read(ALICE, ws.workspace_id, 'tag-2')).content.payload.target).toBeUndefined()
})

test('deleting the last sticky note asks first and undo restores the discussion', async ({ page, api }) => {
  const ws = await objectsWorkspace(api, 'Undo discussion ' + Date.now())
  await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: 'response', type_id: 'buckyos.annotation', parent_id: 'sf-analysis-content', order_key: 'y1',
    payload: { kind: 'note', body: 'Keep me', target: { entity_id: 'note-1' } } }])
  await openCanvas(page, ALICE, ws.workspace_id)
  await fitAll(page)
  const paper = page.getByTestId('aiws-note-note-1')
  await expect(paper.locator('.aiws-message-count')).toHaveText('1')
  await paper.locator('.aiws-note-body').click()
  const confirmations: string[] = []
  page.on('dialog', async (dialog) => { confirmations.push(dialog.message()); await dialog.accept() })
  await page.keyboard.press('Delete')
  await expect(paper).toHaveCount(0)
  expect(confirmations[0]).toContain('1')
  await page.keyboard.press('Control+z')
  await expect(paper.locator('.aiws-message-count')).toHaveText('1')
})
