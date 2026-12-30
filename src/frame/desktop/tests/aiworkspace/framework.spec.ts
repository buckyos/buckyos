/* The UI framework (UI 框架 PRD §3.3, §4): actions registered once and shown by the tool zones and the main menu;
 * the main menu's height rules; the collaboration zone's 播放 and 宏 (wishes holding a program, Q27; its runs in the work
 * log, K3); the status bar's panel; the canvas layer of the toolbar configuration. Acceptance scenarios of §15 by
 * number. */

import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import type { Page } from '@playwright/test'
import { core, expect, mainMenu, openCanvas, openProperties, openStatus, setCanvasMode, test, wishStep, workspaceWindow, zoomIn, type Api } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'
const PRESENTATION = resolve('../aiworkspace/fixtures/presentation/commits.json')

/** The presentation fixture (a presentation path `path-intro` and a guide `path-guide`), without the entities named. */
async function showWorkspace(api: Api, title: string, without: string[] = []) {
  const ws = await api.rpc(ALICE, 'ws.create', { title }) as { workspace_id: string; epoch: string }
  const fixture = JSON.parse(readFileSync(PRESENTATION, 'utf8')) as { commits: { operations: Record<string, unknown>[] }[] }
  for (const [index, commit] of fixture.commits.entries()) {
    const operations = commit.operations.filter((op) => !without.includes(op.entity_id as string))
    if (operations.length === 0) continue
    const result = await api.commit(ALICE, ws, operations, `presentation/${index + 1}`)
    expect(result.status, JSON.stringify(result)).toBe('accepted')
  }
  return ws
}

async function openAs(browser: import('@playwright/test').Browser, token: string, workspaceId: string): Promise<{ page: Page; close: () => Promise<void> }> {
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 } })
  const page = await context.newPage()
  await openCanvas(page, token, workspaceId)
  return { page, close: () => context.close() }
}

test('§15-1 an action registered for the collaboration zone shows there and in the main menu "协作" with one name, icon and reason', async ({ page, api }) => {
  const ws = await api.demo(ALICE, 'quarterly', `f01 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  // an extension's action: declared for the collaboration zone and the collaboration group, nothing else
  await page.evaluate(() => {
    const w = window as unknown as { __aiwsTestHooks: { actions: { register(def: object): () => void } }; __pinged?: number; __blocked?: boolean }
    w.__blocked = true
    w.__pinged = 0
    w.__aiwsTestHooks.actions.register({
      id: 'test.ping', icon: 'flask', phone: true, label: () => '测试动作',
      menu: { group: 'collab', order: 99, id: 'test-ping' }, zone: { zone: 'collab', order: 25, testId: 'aiws-collab-test-ping' },
      reason: () => (w.__blocked ? '测试用的不可用原因' : null),
      run: () => { w.__pinged = (w.__pinged ?? 0) + 1 },
    })
  })
  const tool = page.getByTestId('aiws-view-toolbar').getByTestId('aiws-collab-test-ping')
  await expect(tool).toBeVisible()
  await expect(tool).toHaveAttribute('aria-label', '测试动作')
  await expect(tool).toHaveAttribute('data-icon', 'flask')
  await expect(tool).toHaveAttribute('data-action', 'test.ping')
  await expect(tool).toBeDisabled()
  await expect(tool).toHaveAttribute('title', '测试用的不可用原因')
  await mainMenu(page, 'aiws-menu-collab')
  const entry = page.getByTestId('aiws-menu-test-ping')
  await expect(entry).toContainText('测试动作')
  await expect(entry).toBeDisabled()
  await expect(entry).toHaveAttribute('title', '测试用的不可用原因')
  await page.keyboard.press('Escape')
  // available: both entries run the same action
  await page.evaluate(() => { (window as unknown as { __blocked: boolean }).__blocked = false })
  await mainMenu(page, 'aiws-menu-collab', 'aiws-menu-test-ping')
  expect(await page.evaluate(() => (window as unknown as { __pinged: number }).__pinged)).toBe(1)
  await expect(tool).toBeEnabled()
  await tool.click()
  expect(await page.evaluate(() => (window as unknown as { __pinged: number }).__pinged)).toBe(2)
  // the zone keeps its order: play, macro, the new action, comment …
  const order = await page.getByTestId('aiws-view-toolbar').locator('[data-action]').evaluateAll((els) => els.map((el) => el.getAttribute('data-action')))
  expect(order.indexOf('test.ping')).toBeLessThan(order.indexOf('collab.comment'))
  // gone with its registration
  await page.evaluate(() => {
    const w = window as unknown as { __aiwsTestHooks: { actions: { get(id: string): object; register(def: object): () => void } } }
    const def = w.__aiwsTestHooks.actions.get('test.ping')
    w.__aiwsTestHooks.actions.register(def)()
  })
  await expect(tool).toHaveCount(0)
})

test('§15-2 the main menu: groups only on its first level (at most nine, no scrolling in a 480px-high window), at most twelve entries below', async ({ page, api }) => {
  const ws = await api.demo(ALICE, 'quarterly', `f02 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const aiwsRoot = workspaceWindow(page, ws.workspace_id).getByTestId('aiws-root')
  await aiwsRoot.evaluate((root) => { root.style.height = '480px'; root.style.flex = 'none' })
  await page.waitForTimeout(300)
  await page.getByTestId('aiws-main-menu').click()
  const list = page.getByTestId('aiws-main-menu-list')
  const rows = list.locator(':scope > .aiws-menu-entry > button')
  const ids = await rows.evaluateAll((els) => els.map((el) => el.getAttribute('data-testid')))
  expect(ids).toEqual(['aiws-menu-workspace', 'aiws-menu-surface', 'aiws-menu-insert', 'aiws-menu-edit', 'aiws-menu-view', 'aiws-menu-collab', 'aiws-menu-data-mode', 'aiws-menu-help'])
  expect(ids.length).toBeLessThanOrEqual(9)
  const root = (await aiwsRoot.boundingBox())!
  const box = (await list.boundingBox())!
  expect(box.y + box.height).toBeLessThanOrEqual(root.y + root.height)
  expect(await list.evaluate((el) => el.scrollHeight <= el.clientHeight + 1)).toBe(true)
  // every group but data mode opens a second level of at most twelve entries
  for (const id of ids.filter((id) => id !== 'aiws-menu-data-mode')) {
    await page.getByTestId(id!).click()
    const sub = list.locator(':scope > .aiws-menu-entry > .aiws-submenu')
    await expect(sub).toBeVisible()
    expect(await sub.locator(':scope > .aiws-menu-entry').count(), id!).toBeLessThanOrEqual(12)
  }
  await page.keyboard.press('Escape')
  // data mode is a row of its own, and leads back
  await mainMenu(page, 'aiws-menu-data-mode')
  await expect(page.getByTestId('aiws-sources')).toBeVisible()
  await mainMenu(page, 'aiws-menu-data-mode')
  await expect(page.getByTestId('aiws-canvas-view')).toBeVisible()
})

test('§4.1.2 in a narrow window the third level of the menu stays reachable (to the left, or moved in over the menus above)', async ({ page, api }) => {
  const ws = await api.demo(ALICE, 'quarterly', `f02n ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const aiwsRoot = workspaceWindow(page, ws.workspace_id).getByTestId('aiws-root')
  for (const width of [768, 390]) {
    await aiwsRoot.evaluate((root, w) => { root.style.width = `${w}px`; root.style.flex = 'none' }, width)
    await page.waitForTimeout(400)
    await mainMenu(page, 'aiws-menu-view', 'aiws-menu-panels', 'aiws-menu-side-annotations')
    await expect(page.locator('[data-testid="aiws-side-panel"][data-tab="annotations"]')).toBeVisible()
    await page.getByTestId('aiws-side-close').click()
    await mainMenu(page, 'aiws-menu-insert', 'aiws-menu-import-file')
    const root = (await aiwsRoot.boundingBox())!
    const pdf = (await page.getByTestId('aiws-menu-import-pdf').boundingBox())!
    expect(pdf.x).toBeGreaterThanOrEqual(root.x)
    expect(pdf.x + pdf.width).toBeLessThanOrEqual(root.x + root.width)
    await page.keyboard.press('Escape')
  }
})

test('§4.3 the tool selection zone: design / run in the pointer group (on a flow page alone); in a low window the object group gives way from the bottom, pointer and history stay', async ({ page, api }) => {
  const ws = await api.demo(ALICE, 'quarterly', `f43 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const bar = page.getByTestId('aiws-object-toolbar')
  const pointerGroup = bar.locator(':scope > .aiws-tool-group').first()
  await expect(pointerGroup.getByTestId('aiws-run-toggle')).toBeVisible()
  await expect(page.getByTestId('aiws-view-toolbar').getByTestId('aiws-run-toggle')).toHaveCount(0)
  const aiwsRoot = workspaceWindow(page, ws.workspace_id).getByTestId('aiws-root')
  await aiwsRoot.evaluate((root) => { root.style.height = '480px'; root.style.flex = 'none' })
  await expect(bar).toHaveAttribute('data-hidden', /^[1-9]/)
  expect(await bar.evaluate((el) => el.scrollHeight - el.clientHeight)).toBeLessThanOrEqual(0)
  for (const id of ['aiws-tool-pointer', 'aiws-run-toggle', 'aiws-tool-pen', 'aiws-tool-catalog', 'aiws-undo', 'aiws-redo']) await expect(bar.getByTestId(id)).toBeVisible()
  await expect(bar.getByTestId('aiws-tool-insert-note')).toHaveCount(0)
  await aiwsRoot.evaluate((root) => { root.style.height = '' })
  await expect(bar.getByTestId('aiws-tool-insert-note')).toBeVisible()
  await expect(bar).not.toHaveAttribute('data-hidden')
})

test('§15-5 播放: one path starts it at once; a path and a guide drop down; no path: path editing for structure, nothing for a reader', async ({ page, api, browser }) => {
  // one presentation path, no guide: the click opens "开始放映" for that path
  const one = await showWorkspace(api, `f05a ${Date.now()}`, ['path-guide'])
  await openCanvas(page, ALICE, one.workspace_id)
  const play = page.getByTestId('aiws-collab-play')
  await expect(play).not.toHaveAttribute('aria-haspopup', 'menu')
  await expect(play).toHaveAttribute('title', '放映：五分钟介绍')
  await play.click()
  await expect(page.getByTestId('aiws-start-show')).toBeVisible()
  await expect(page.getByTestId('aiws-start-path')).toHaveValue('path-intro')
  await page.keyboard.press('Escape')
  // a path and a guide: a drop-down of both, then a public presentation
  const two = await showWorkspace(api, `f05b ${Date.now()}`)
  await openCanvas(page, ALICE, two.workspace_id)
  await expect(play).toHaveAttribute('aria-haspopup', 'menu')
  await play.click()
  const list = page.getByTestId('aiws-collab-play-list')
  await expect(list.getByTestId('aiws-play-path-path-intro')).toBeVisible()
  await expect(list.getByTestId('aiws-play-guide-path-guide')).toBeVisible()
  await expect(list.getByTestId('aiws-play-public')).toBeVisible()
  await list.getByTestId('aiws-play-guide-path-guide').click()
  await expect(page.getByTestId('aiws-guide')).toHaveAttribute('data-step', 'g1')
  await page.keyboard.press('Escape')
  // no path: whoever may structure the canvas is led to path editing, a reader is shown nothing
  const none = await api.demo(ALICE, 'quarterly', `f05c ${Date.now()}`)
  await api.rpc(ALICE, 'acl.set', { workspace_id: none.workspace_id, changes: [{ subject: 'bob', allow: ['read'] }] })
  await openCanvas(page, ALICE, none.workspace_id)
  await expect(play).toHaveAttribute('title', '还没有演示路径：进入路径编辑创建')
  await play.click()
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-mode', 'presentation_edit')
  const bob = await openAs(browser, BOB, none.workspace_id)
  await expect(bob.page.getByTestId('aiws-view-toolbar')).toBeVisible()
  await expect(bob.page.getByTestId('aiws-collab-play')).toHaveCount(0)
  await bob.close()
})

test('播放 on a flow page is shown disabled: a click says to switch to a free canvas and starts nothing; on a free canvas it plays again', async ({ page, api }) => {
  const flowPage = [
    { op: 'entity.create', entity_id: 'flow-page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'y', name: '页', payload: { kind: 'folder', title: '页', system: 'surface_content', surface_id: 'flow-page' } },
    { op: 'entity.create', entity_id: 'flow-page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'y', name: '页', payload: { kind: 'surface', layout: { mode: 'flow' }, title: '页', content_folder_id: 'flow-page-content' } },
  ]
  const goTo = async (surfaceId: string) => {
    await page.getByTestId('aiws-surface-switch').click()
    await page.getByTestId(`aiws-surface-item-${surfaceId}`).getByRole('menuitem').click()
  }
  const reason = '流式页上不能播放：请先切换到一张自由画布'
  const play = page.getByTestId('aiws-collab-play')
  const note = page.getByTestId('aiws-collab-play-reason')
  // the pointer itself: Playwright's click waits for an `aria-disabled` element to become enabled
  const press = async () => {
    const box = (await play.boundingBox())!
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2)
  }
  // a path and a guide (a drop-down on a free canvas)
  const ws = await showWorkspace(api, `f05d ${Date.now()}`)
  expect(((await api.commit(ALICE, ws, flowPage)) as { status: string }).status).toBe('accepted')
  await openCanvas(page, ALICE, ws.workspace_id)
  await expect(play).toHaveAttribute('aria-haspopup', 'menu')
  await expect(play).not.toHaveAttribute('aria-disabled', 'true')
  await goTo('flow-page')
  await expect(page.getByTestId('aiws-flow-host')).toBeVisible()
  await expect(play).toHaveAttribute('aria-disabled', 'true')
  await expect(play).toHaveAttribute('title', reason)
  await press()
  await expect(note).toHaveText(reason)
  await expect(page.getByTestId('aiws-collab-play-list')).toHaveCount(0)
  await expect(page.getByTestId('aiws-start-show')).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(note).toHaveCount(0)
  await goTo('s-launch')
  await expect(play).not.toHaveAttribute('aria-disabled', 'true')
  await play.click()
  await expect(page.getByTestId('aiws-collab-play-list').getByTestId('aiws-play-path-path-intro')).toBeVisible()
  await page.keyboard.press('Escape')
  // no path: on a flow page the click does not lead to path editing either
  const none = await api.demo(ALICE, 'quarterly', `f05e ${Date.now()}`)
  expect(((await api.commit(ALICE, none, flowPage)) as { status: string }).status).toBe('accepted')
  await openCanvas(page, ALICE, none.workspace_id)
  await goTo('flow-page')
  await expect(page.getByTestId('aiws-flow-host')).toBeVisible()
  await expect(play).toHaveAttribute('aria-disabled', 'true')
  await press()
  await expect(note).toHaveText(reason)
  await expect(page.getByTestId('aiws-presentation-placeholder')).toHaveCount(0)
})

async function addSecondMacro(api: Api, ws: { workspace_id: string; epoch: string }) {
  // a second wish holding the same macro (its task contract and program), on the same canvas
  const coded = (await api.read(ALICE, ws.workspace_id, 'wish-analysis')).content.payload
  expect(coded.program.api_version).toBe(3)
  const now = await api.outline(ALICE, ws.workspace_id) as { entity_id: string; parent_id?: string; order_key?: string }[]
  const lastNow = (parent: string) => now.filter((e) => e.parent_id === parent).map((e) => e.order_key ?? '').sort().at(-1)
  const second = await api.commit(ALICE, { workspace_id: ws.workspace_id, epoch: ws.epoch }, [
    { op: 'entity.create', entity_id: 'wish-second', type_id: 'buckyos.wish', parent_id: 'sf-analysis-content', order_key: core().order_key_between(lastNow('sf-analysis-content'), undefined), name: '第二个宏',
      payload: { title: '第二个宏', prompt: coded.prompt, executor: 'xllm', output_mode: 'overwrite', inputs: coded.inputs, analysis: coded.analysis, program: coded.program,
        output: { container_id: 'sf-analysis-content', surface_id: 'sf-analysis', name: '第二个宏的结果' } } },
    { op: 'entity.create', entity_id: 'blk-wish-second', type_id: 'buckyos.cell', parent_id: 'sf-analysis', order_key: core().order_key_between(lastNow('sf-analysis'), undefined),
      placement: { x: 1460, y: 560, w: 420, h: 300 }, payload: { view: { type: 'wish' }, source_ref: { entity_id: 'wish-second' } } },
  ])
  expect(second.status, JSON.stringify(second)).toBe('accepted')
}

test('§15-6 宏: two macros on the canvas drop down — wishes holding a program, never one without; running one is the card\'s run, its start and end are in the work log, and it comes first next time', async ({ page, api }) => {
  test.slow()
  // the scripted model (mock-llm.mjs) analyses and codes the wish in this browser
  const ws = await api.demo(ALICE, 'quarterly', `f06 ${Date.now()}`)
  // a wish beside the demo's that never got a macro, on the same canvas
  const outline = await api.outline(ALICE, ws.workspace_id) as { entity_id: string; parent_id?: string; order_key?: string }[]
  const last = (parent: string) => outline.filter((e) => e.parent_id === parent).map((e) => e.order_key ?? '').sort().at(-1)
  const result = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'wish-plain', type_id: 'buckyos.wish', parent_id: 'sf-analysis-content', order_key: core().order_key_between(last('sf-analysis-content'), undefined), name: '没有宏的许愿格',
      payload: { title: '没有宏的许愿格', prompt: '按产品汇总「原始销售数据」的销售额', executor: 'xllm', output_mode: 'overwrite', inputs: [{ entity_id: 'sales', version: { mode: 'follow' } }],
        output: { container_id: 'sf-analysis-content', surface_id: 'sf-analysis', name: '没有宏的结果' } } },
    { op: 'entity.create', entity_id: 'blk-wish-plain', type_id: 'buckyos.cell', parent_id: 'sf-analysis', order_key: core().order_key_between(last('sf-analysis'), undefined),
      placement: { x: 1460, y: 190, w: 420, h: 300 }, payload: { view: { type: 'wish' }, source_ref: { entity_id: 'wish-plain' } } },
  ])
  expect(result.status, JSON.stringify(result)).toBe('accepted')
  await openCanvas(page, ALICE, ws.workspace_id)
  // no macro yet: the entry is not shown
  await expect(page.getByTestId('aiws-view-toolbar')).toBeVisible()
  const macro = page.getByTestId('aiws-collab-macro')
  await expect(macro).toHaveCount(0)
  // the demo's wish analysed: still no macro
  await wishStep(page, api, ALICE, ws.workspace_id, 'wish-analysis', 'analyze')
  await page.waitForTimeout(1000) // the freshness of both wishes is in
  await expect(macro).toHaveCount(0)
  // coded: written as the stage ends — now it holds a macro
  await wishStep(page, api, ALICE, ws.workspace_id, 'wish-analysis', 'code')
  await expect(macro).toBeVisible()
  await addSecondMacro(api, ws)
  // two macros: a drop-down of the two, without the wish that has none
  await expect(macro).toHaveAttribute('aria-haspopup', 'menu', { timeout: 15_000 })
  await macro.click()
  const list = page.getByTestId('aiws-collab-macro-list')
  await expect(list.locator('[data-testid^="aiws-macro-"]')).toHaveCount(2)
  await expect(list.getByTestId('aiws-macro-wish-analysis')).toBeVisible()
  await expect(list.getByTestId('aiws-macro-wish-plain')).toHaveCount(0)
  await list.getByTestId('aiws-macro-wish-second').click()
  // the same run as the card's run button: it writes its results when it ends; its start and its end are entries of
  // the status bar's work log (K3), not notices
  await expect.poll(async () => ((await api.runs(ALICE, ws.workspace_id, 'wish-second')) as { stage: string }[])[0]?.stage, { timeout: 30_000 }).toBe('run')
  await expect.poll(async () => (await api.history(ALICE, ws.workspace_id, 'wish-second')).results_count, { timeout: 30_000 }).toBe(1)
  await openStatus(page)
  const log = page.getByTestId('aiws-status-log')
  const entry = (phase: string) => log.locator(`[data-testid="aiws-status-log-entry"][data-kind="run"][data-phase="${phase}"][data-target="wish-second"]`)
  await expect(entry('end')).toBeVisible({ timeout: 30_000 })
  await expect(entry('start')).toBeVisible()
  await expect(entry('start').getByTestId('aiws-status-log-text')).toHaveText('开始运行宏「第二个宏」')
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '第二个宏' })).toHaveCount(0)
  // the one used last comes first, per workspace (user state)
  await macro.click()
  await expect(list.locator('[data-testid^="aiws-macro-"]').first()).toHaveAttribute('data-testid', 'aiws-macro-wish-second')
  await page.keyboard.press('Escape')
  await expect.poll(async () => (await api.rpc(ALICE, 'ws.get_user_state', { workspace_id: ws.workspace_id })).entries['ui:recent-macro']).toBe('wish-second')
  // the main menu lists the same macros under 协作 ▸ 运行宏, the wish without one not among them
  await mainMenu(page, 'aiws-menu-collab', 'aiws-menu-macros')
  await expect(page.getByTestId('aiws-macro-wish-second')).toBeVisible()
  await expect(page.getByTestId('aiws-macro-wish-plain')).toHaveCount(0)
  await page.keyboard.press('Escape')
})

test('a canvas button saves the selected macro, runs only that macro in view mode and can be unbound', async ({ page, api }) => {
  test.slow()
  const ws = await api.demo(ALICE, 'quarterly', `macro-button ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await wishStep(page, api, ALICE, ws.workspace_id, 'wish-analysis', 'analyze')
  await wishStep(page, api, ALICE, ws.workspace_id, 'wish-analysis', 'code')
  await addSecondMacro(api, ws)

  await page.getByTestId('aiws-tool-catalog').click()
  await page.getByTestId('aiws-catalog-entry-block-button').click()
  await page.getByTestId('aiws-catalog-title').fill('更新销售汇总')
  const picker = page.getByTestId('aiws-button-macro')
  await expect(picker).toHaveValue('')
  await picker.selectOption('wish-analysis')
  await page.getByTestId('aiws-catalog-insert').click()
  const frame = page.locator('[data-block-id][data-view="button"]')
  const button = frame.getByTestId('aiws-macro-button')
  await expect(button).toContainText('更新销售汇总')
  const cellId = (await frame.getAttribute('data-block-id'))!
  const handler = async () => (await api.read(ALICE, ws.workspace_id, cellId)).content.payload.on?.click
  expect(await handler()).toEqual({ kind: 'wish', wish_id: 'wish-analysis' })
  await openProperties(page)
  await expect(picker).toHaveValue('wish-analysis')
  await picker.selectOption('wish-second')
  await expect.poll(handler).toEqual({ kind: 'wish', wish_id: 'wish-second' })
  await page.getByTestId('aiws-props-close').click()

  await openCanvas(page, ALICE, ws.workspace_id)
  await expect(page.getByTestId('aiws-run-toggle')).toHaveAttribute('data-interactive', 'false')
  await frame.click()
  await expect(frame).toHaveClass(/is-selected/)
  await openProperties(page)
  await expect(picker).toHaveValue('wish-second')
  await page.getByTestId('aiws-props-close').click()
  expect(await api.runs(ALICE, ws.workspace_id, 'wish-second')).toHaveLength(0)

  await setCanvasMode(page, 'view')
  await expect(button).toBeEnabled()
  await button.click()
  await expect.poll(async () => (await api.history(ALICE, ws.workspace_id, 'wish-second')).results_count, { timeout: 30_000 }).toBe(1)
  expect((await api.runs(ALICE, ws.workspace_id, 'wish-second')).map(run => run.stage)).toEqual(['run'])
  expect((await api.history(ALICE, ws.workspace_id, 'wish-analysis')).run).toHaveLength(0)

  await setCanvasMode(page, 'edit')
  await frame.click()
  await openProperties(page)
  await picker.selectOption('')
  await expect.poll(handler).toBeUndefined()
  await page.getByTestId('aiws-props-close').click()
  await setCanvasMode(page, 'view')
  await expect(button).toBeDisabled()
})

test('a manual macro created in the button picker is selected automatically and saved with the button', async ({ page, api }) => {
  const { workspace_id } = await api.freeCanvas(ALICE, `button picker ${Date.now()}`)
  await openCanvas(page, ALICE, workspace_id)
  await page.getByTestId('aiws-tool-catalog').click()
  await page.getByTestId('aiws-catalog-entry-block-button').click()
  await page.getByTestId('aiws-catalog-title').fill('一键生成')
  await page.getByTestId('aiws-button-new-macro').click()
  const dialog = page.getByTestId('aiws-new-macro-dialog')
  await dialog.getByTestId('aiws-new-macro-title').fill('生成报告')
  await dialog.getByTestId('aiws-new-macro-save').click()
  await expect(dialog).toHaveCount(0)
  const picker = page.getByTestId('aiws-button-macro')
  await expect(picker.locator('option:checked')).toHaveText('生成报告')
  const wishId = await picker.inputValue()
  await page.getByTestId('aiws-catalog-insert').click()
  const frame = page.locator('[data-block-id][data-view="button"]')
  await expect(frame.getByTestId('aiws-macro-button')).toContainText('一键生成')
  const cellId = (await frame.getAttribute('data-block-id'))!
  expect((await api.read(ALICE, workspace_id, cellId)).content.payload.on.click).toEqual({ kind: 'wish', wish_id: wishId })
  expect(await api.runs(ALICE, workspace_id, wishId)).toHaveLength(0)
  await openProperties(page)
  await page.getByTestId('aiws-button-new-macro').click()
  await dialog.getByTestId('aiws-new-macro-title').fill('生成明细')
  await dialog.getByTestId('aiws-new-macro-code').fill(`export default async function main(aiws) {
  aiws.declare({ inputs: {} })
  aiws.result.text('details', '明细')
}`)
  await dialog.getByTestId('aiws-new-macro-save').click()
  await expect(picker.locator('option:checked')).toHaveText('生成明细')
  const replacement = await picker.inputValue()
  expect(replacement).not.toBe(wishId)
  await expect.poll(async () => (await api.read(ALICE, workspace_id, cellId)).content.payload.on.click.wish_id).toBe(replacement)
  await page.getByTestId('aiws-props-close').click()
  await openCanvas(page, ALICE, workspace_id)
  await setCanvasMode(page, 'view')
  await frame.getByTestId('aiws-macro-button').click()
  await expect.poll(async () => (await api.history(ALICE, workspace_id, replacement)).results_count, { timeout: 30_000 }).toBe(1)
  expect(await api.runs(ALICE, workspace_id, wishId)).toHaveLength(0)
})

test('the status dot tracks pending preferences while the connection stays live', async ({ page, api }) => {
  const ws = await showWorkspace(api, `status sync ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const status = page.getByTestId('aiws-status')
  const dot = status.locator('.aiws-dot')
  await expect(status).toHaveText('')
  const initial = await dot.evaluate(el => getComputedStyle(el).backgroundColor)
  const ink = await status.evaluate(el => getComputedStyle(el).color)
  let blockWrites = true
  await page.route('**/kapi/aiworkspace', route => {
    if (blockWrites && route.request().postDataJSON()?.method === 'ws.set_user_state') return route.abort('connectionreset')
    return route.continue()
  })
  await zoomIn(page)
  await expect(status).toHaveText('待同步')
  await expect(status.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')
  await expect(status).toHaveAttribute('data-tone', 'warning')
  await expect(dot).not.toHaveCSS('background-color', initial)
  const label = status.getByTestId('aiws-userstate-sync')
  await expect(label).toHaveCSS('color', ink)
  await expect(label).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)')
  await status.click()
  const detail = page.getByTestId('aiws-status-connection').getByText(/视口、面板偏好/)
  await expect(detail).toBeVisible()
  blockWrites = false
  await zoomIn(page)
  await expect(status).toHaveText('')
  await expect(dot).toHaveCSS('background-color', initial)
  await expect(detail).toHaveCount(0)
  await status.click()
})

test('§15-8 the status bar: the online count and the commit state collapsed; in place it opens what needs attention, the connection and the work log, by itself on a new problem; alerts stay; a canvas configuration hides zones, never the alerts nor the status bar (Q28)', async ({ page, api }) => {
  const ws = await showWorkspace(api, `f08 ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  const bubble = page.getByTestId('aiws-status-row').locator('.aiws-status-bubble')
  const status = bubble.getByTestId('aiws-status')
  await expect(status.getByTestId('aiws-conn')).toBeVisible()
  await expect(status.getByText('没有未提交的修改')).toBeHidden()
  // presence (K2): the window is registered from the start; alone, one online
  const online = bubble.getByTestId('aiws-status-online')
  await expect(online).toHaveText('在线 1', { timeout: 20_000 })
  const statusBox = (await status.boundingBox())!
  const onlineBox = (await online.boundingBox())!
  expect(statusBox.x + statusBox.width).toBeLessThanOrEqual(onlineBox.x + 1)
  // the guide offer is a notice above the status bar: not part of the panel, not folded with it
  const offer = page.getByTestId('aiws-notice').filter({ hasText: '使用引导「首次使用」' })
  await expect(offer).toBeVisible()
  await expect(page.getByTestId('aiws-status-detail')).toHaveCount(0)
  await status.click()
  const panel = page.getByTestId('aiws-status-detail')
  await expect(panel).toBeVisible()
  await expect(status).toHaveAttribute('aria-expanded', 'true')
  // nothing needs attention: the connection part, folded, and the work log (K3) with the fixture's Commits
  await expect(page.getByTestId('aiws-status-attention')).toHaveCount(0)
  expect(await page.getByTestId('aiws-status-connection').evaluate((el) => (el as HTMLDetailsElement).open)).toBe(false)
  await expect(page.getByTestId('aiws-status-log')).toBeVisible()
  await expect(page.getByTestId('aiws-status-log-entry').first()).toBeVisible({ timeout: 20_000 })
  // at most half the work area
  const area = (await page.getByTestId('aiws-canvas').boundingBox())!
  expect((await panel.boundingBox())!.height).toBeLessThanOrEqual(area.height / 2 + 1)
  await expect(offer).toBeVisible()
  // open or closed is the person's preference, across Workspaces (K4)
  await expect.poll(async () => (await api.rpc(ALICE, 'user.get_prefs', {})).prefs['status.expanded']).toBe(true)
  await panel.getByRole('button', { name: '收起工作区状态' }).click()
  await expect(panel).toHaveCount(0)
  await expect(status).toHaveAttribute('aria-expanded', 'false')
  await expect(status).toBeFocused()
  await status.press('Enter')
  await expect(panel).toBeVisible()
  const members = page.getByTestId('aiws-members-popover')
  await online.click()
  await expect(members).toBeVisible()
  await expect(panel).toHaveCount(0)
  await expect(status).toHaveAttribute('aria-expanded', 'false')
  await online.click()
  await expect(members).toHaveCount(0)
  await expect(panel).toHaveCount(0)
  await online.click()
  await expect(members).toBeVisible()
  await status.press('Enter')
  await expect(panel).toBeVisible()
  await expect(members).toHaveCount(0)
  await expect(online).toHaveAttribute('aria-expanded', 'false')
  await status.click()
  await expect(panel).toHaveCount(0)
  await expect(offer).toBeVisible()
  // a new problem opens it by itself: someone renames the canvas while I do
  await page.getByTestId('aiws-surface-name').click()
  await page.getByTestId('aiws-surface-name-input').fill('我的名字')
  const read = await api.read(ALICE, ws.workspace_id, 's-launch')
  expect((await api.commit(ALICE, ws, [
    { op: 'entity.set_keys', entity_id: 's-launch', keys: [{ key: 'title', value: '别人的名字', expect: { rev: read.content.key_revs.title } }] },
    { op: 'entity.rename', entity_id: 's-launch', name: '别人的名字', expect: { rev: read.meta_rev } },
  ])).status).toBe('accepted')
  await page.keyboard.press('Enter')
  await expect(panel).toBeVisible()
  await expect(status).toHaveText('待处理')
  await expect(status).toHaveAttribute('data-tone', 'danger')
  await expect(page.getByTestId('aiws-status-attention').getByTestId('aiws-edit-entry')).toHaveAttribute('data-state', 'needs_attention')
  await page.keyboard.press('Escape')
  // the canvas layer of the toolbar configuration (§4.6): it hides the collaboration zone and an object of the tool
  // selection zone for everyone; the alerts are not configurable, and the status bar is never hidden (Q28): a layer
  // saying so is ignored — the online count and the commit state stay
  const surface = await api.read(ALICE, ws.workspace_id, 's-launch')
  expect((await api.commit(ALICE, ws, [{ op: 'entity.set_keys', entity_id: 's-launch', keys: [{ key: 'config', expect: { rev: surface.content.key_revs.config ?? 0 },
    value: { ...(surface.content.payload.config ?? {}), toolbar: { zones: { collab: { hidden: true }, tools: { items: [{ id: 'insert:wish', action: 'block.insert', args: { entry: 'wish' }, hidden: true }] }, status: { hidden: true } } } } }] }])).status).toBe('accepted')
  await expect(page.getByTestId('aiws-view-toolbar')).toHaveCount(0)
  await expect(page.getByTestId('aiws-tool-insert-wish')).toHaveCount(0)
  await expect(page.getByTestId('aiws-tool-insert-note')).toBeVisible()
  await expect(status).toBeVisible()
  await expect(page.getByTestId('aiws-status-online')).toHaveText('在线 1')
  await expect(status.getByTestId('aiws-conn')).toBeVisible()
  await expect(offer).toBeVisible()
})
