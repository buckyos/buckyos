/**
 * AI Workspace（cases/ws.md）。每个测试的标题以用例编号开头。
 *
 * 黑盒：走 Zone 的登录页登录，在界面上操作，按用户看得到的结果判断。每个用例新建自己的工作区（名字带本次运行的标记），
 * 不碰别人的数据。工作区开在桌面的 AI Workspace 窗口里；分享、公开课这些要用工作区自己的地址的，按链接打开。
 *
 * 剪贴板、离线、公开课的脚本只在 chrome 项目上跑（要用 Chromium 的权限和网络控制）；其它浏览器上记 NOT_RUN，原因写在结果里。
 */
import { readFileSync } from 'node:fs'
import type { Locator, Page } from '@playwright/test'
import { accountOf, peerKey, zoneKey } from '../lib/env.ts'
import { expect, Rt, test } from '../lib/rt.ts'
import {
  addText, blockAction, blockRect, canvasBlocks, canvasPoint, chooseFromDevice, createFirstCanvas, createFromTemplate, createWorkspace, dragBy,
  editCell, fitAll, flowBlockMenu, flowBlocks, flowInsertAbove, flowMenuHas, flowOrder, freeSnapshot, grantRole, gridValues, idOf, importFromMenu,
  isPhoneView, L, mainMenu, notices, openCanvasList, openLink, openLinkAs, openWorkspace, openWorkspaceApp, placeAt, press, redo, setZoom, shareLink,
  toList, undo, waitSaved, WS_SAMPLES, wishStage,
} from '../lib/ws.ts'

// ---------------------------------------------------------------- 本文件的小工具

/** 登录、打开 AI Workspace、新建本用例的空白工作区。 */
async function freshWorkspace(rt: Rt, label: string) {
  const session = await rt.signIn('owner')
  await openWorkspaceApp(session.page)
  const name = rt.name(label)
  const id = await createWorkspace(session.page, name)
  return { ...session, name, id }
}

/** 计划项不要求在手机上做的用例，在手机项目上不执行。 */
function desktopOnly(rt: Rt) {
  if (rt.isPhone) rt.notApplicable('这条计划项不要求手机')
}

/** 要用 Chromium 的权限（剪贴板、麦克风）或网络控制的脚本，只在 chrome（调试时 chromium）项目上跑。 */
function chromeOnly(rt: Rt, why: string) {
  desktopOnly(rt)
  if (rt.device !== 'chrome' && rt.device !== 'chromium') rt.notApplicable(`脚本只在 Chrome 上跑：${why}；其它浏览器按 cases/ws.md 人工执行`)
}

async function timed<T>(rt: Rt, label: string, act: () => Promise<T>): Promise<T> {
  const started = Date.now()
  const out = await act()
  rt.timing(label, Date.now() - started)
  return out
}

const blockIds = (page: Page) => canvasBlocks(page).evaluateAll((els) => els.map((el) => el.getAttribute('data-block-id') ?? ''))

/** 自由画布上做一个加对象的动作，等新对象出现并保存好，返回它（思维导图、待办带着子对象时取最大的那个框）。 */
async function newBlock(page: Page, act: () => Promise<unknown>): Promise<Locator> {
  const before = new Set(await blockIds(page))
  await act()
  let added: string[] = []
  await expect.poll(async () => {
    added = (await blockIds(page)).filter((id) => !before.has(id))
    return added.length
  }, { timeout: 120_000 }).toBeGreaterThan(0)
  const sized = await Promise.all(added.map(async (id) => ({ id, r: await blockRect(page.getByTestId(`aiws-canvas-block-${id}`)) })))
  const top = sized.sort((a, b) => b.r.w * b.r.h - a.r.w * a.r.h)[0].id
  await page.keyboard.press('Escape')
  await waitSaved(page, 60_000)
  return page.getByTestId(`aiws-canvas-block-${top}`)
}

/** 在自由画布上点选一个对象（先按 Esc 退出编辑、清掉原来的选择）。 */
async function select(page: Page, block: Locator, add = false) {
  if (!add) await page.keyboard.press('Escape')
  await block.click({ modifiers: add ? ['Shift'] : [], position: { x: 12, y: 12 } })
  await expect(block).toHaveClass(/is-selected/)
}

/** 画布列表里名字是 title 的那一行。 */
function surfaceRow(list: Locator, title: string): Locator {
  return list.locator('[data-testid^="aiws-surface-item-"], [data-testid^="aiws-surface-folder-"]').filter({ hasText: title })
}

/** 画布列表里一行的「⋯」菜单中的一项（rename 重命名、move 移动、delete 删除）。 */
async function surfaceMenu(page: Page, list: Locator, title: string, item: 'rename' | 'move' | 'delete') {
  const row = surfaceRow(list, title)
  const id = await row.getAttribute('data-entity-id')
  if (!isPhoneView(page)) await row.hover()
  await press(page, page.getByTestId(`aiws-surface-more-${id}`))
  await press(page, page.getByTestId(`aiws-surface-${item}-${id}`))
  return id ?? ''
}

async function closeList(page: Page) {
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('aiws-surface-list')).toHaveCount(0)
}

/** 画布列表里各行的名字（按显示顺序，带层级），用来比较关掉再打开前后是否一样。 */
async function canvasTree(page: Page): Promise<string[]> {
  const list = await openCanvasList(page)
  const rows = await list.locator('[data-entity-id][data-depth]').evaluateAll((els) => els.map((el) => `${el.getAttribute('data-depth')}:${(el.textContent ?? '').trim()}`))
  await closeList(page)
  return rows
}

/**
 * 把内容放进系统剪贴板，等于用户在别的应用里复制了它（Excel、网页、文本编辑器放进剪贴板的就是这几种格式）。
 * 这是用例的前置条件，不是被测的动作；被测的是之后在画布上按 Ctrl+V。
 */
async function putOnClipboard(page: Page, items: Record<string, string>) {
  await page.evaluate(async (data) => {
    const blobs: Record<string, Blob> = {}
    for (const [type, value] of Object.entries(data)) blobs[type] = new Blob([value], { type })
    await navigator.clipboard.write([new ClipboardItem(blobs)])
  }, items)
}

/** 读系统剪贴板里的文字：复制出去的结果，用户会粘到别的应用里看；脚本直接读同一份内容。 */
async function clipboardText(page: Page): Promise<string> {
  return page.evaluate(() => navigator.clipboard.readText())
}

/** 在画布空白处点一下，让画布拿到键盘（粘贴落在这里）。 */
async function focusCanvas(page: Page, fx = 0.6, fy = 0.55) {
  await page.keyboard.press('Escape')
  const p = await canvasPoint(page, fx, fy)
  await page.mouse.click(p.x, p.y)
}

/** 撤销按钮上记着能撤销几步（data-count）。 */
async function undoDepth(page: Page): Promise<number> {
  return Number((await page.getByTestId('aiws-undo').getAttribute('data-count')) ?? '0')
}

/** PDF 的页数：数页对象。Chromium 打出来的 PDF 页对象不压缩，数得到；数不到时返回 0。 */
function pdfPages(file: string): number {
  return (readFileSync(file).toString('latin1').match(/\/Type\s*\/Page(?![s\w])/g) ?? []).length
}

/** 主菜单「画布 › 导出可打印 PDF…」，在对话框里选「下载到本设备」，保存下载到的 PDF 作为证据。 */
async function printToDevice(rt: Rt, page: Page, label: string) {
  await mainMenu(page, 'aiws-menu-surface', 'aiws-menu-export-pdf')
  const dialog = page.getByTestId('aiws-print-dialog')
  await expect(dialog).toBeVisible({ timeout: 60_000 })
  await expect(dialog.getByTestId('aiws-print-pages')).toHaveText(/\d/, { timeout: 120_000 })
  const said = Number(((await dialog.getByTestId('aiws-print-pages').textContent()) ?? '').match(/\d+/)?.[0] ?? '0')
  const missingFonts = await dialog.getByTestId('aiws-print-fonts-missing').isVisible()
  await rt.shot(page, `${label}-打印对话框`)
  const started = Date.now()
  const download = page.waitForEvent('download', { timeout: 300_000 })
  await dialog.getByTestId('aiws-print-device').click()
  const file = await download
  const path = rt.info.outputPath(`${label}.pdf`)
  await file.saveAs(path)
  rt.timing(`${label}：导出 PDF`, Date.now() - started)
  await expect(dialog.getByTestId('aiws-print-done')).toBeVisible({ timeout: 60_000 })
  await rt.evidence(`${label}.pdf`, path, 'application/pdf')
  expect(readFileSync(path).subarray(0, 5).toString('latin1'), '下载到的是 PDF').toBe('%PDF-')
  const pages = pdfPages(path)
  if (pages > 0) expect(pages, '对话框说的页数和 PDF 的页数一样').toBe(said)
  else await rt.note(`${label}：页数`, `对话框说 ${said} 页；脚本数不出 PDF 的页数，人工核对`)
  await dialog.getByTestId('aiws-print-cancel').click()
  return { path, pages: said, missingFonts }
}

// ---------------------------------------------------------------- WS-01 新建和编辑

test('WS-01.1 自由画布：加六种对象，移动、缩放、组合、锁定、删除，撤销重做，关掉再打开', async ({ rt }) => {
  test.setTimeout(1_200_000)
  const { page, name, id } = await freshWorkspace(rt, 'Free canvas')
  if (isPhoneView(page)) {
    // 产品不在手机上新建、编辑自由画布：新建画布时自由画布不可选，并写明原因（计划 §5.1）
    const list = await openCanvasList(page)
    await press(page, list.getByTestId('aiws-surface-new'))
    await expect(page.getByTestId('aiws-new-free')).toBeDisabled()
    await expect(page.getByTestId('aiws-new-phone-flow')).toBeVisible()
    await rt.shot(page, '手机上新建画布-自由画布不可选')
    await rt.note('手机', `界面说明：${await page.getByTestId('aiws-new-phone-flow').textContent()}`)
    return
  }
  const photo = rt.sample(WS_SAMPLES.photo)
  const pdf = rt.sample(WS_SAMPLES.pdf)
  await createFirstCanvas(page, 'free')
  // 缩小到 50%，六个对象放得开、互不重叠
  await setZoom(page, 50)
  const at = (fx: number, fy: number) => canvasPoint(page, fx, fy)
  const lines = [`Free canvas ${rt.tag}`, 'Second line: English and 中文']

  const text = await timed(rt, '加文字', () => newBlock(page, async () => addText(page, lines, await at(0.2, 0.3))))
  const image = await timed(rt, '加图片', () => newBlock(page, async () => {
    await page.getByTestId('aiws-tool-insert-asset').click()
    await chooseFromDevice(page, photo)
    await placeAt(page, await at(0.5, 0.3))
  }))
  await expect(image.getByTestId('aiws-asset-image')).toBeVisible({ timeout: 60_000 })
  const file = await timed(rt, '加文件', () => newBlock(page, async () => {
    await page.getByTestId('aiws-tool-insert-asset').click()
    await chooseFromDevice(page, pdf)
    await placeAt(page, await at(0.8, 0.3))
  }))
  const todo = await timed(rt, '加待办', () => newBlock(page, async () => {
    await page.getByTestId('aiws-tool-table').click()
    await page.getByTestId('aiws-tool-table-column').getByTestId('aiws-tool-insert-todo').click()
    await placeAt(page, await at(0.2, 0.75))
  }))
  const mindmap = await timed(rt, '加思维导图', () => newBlock(page, async () => {
    await page.getByTestId('aiws-tool-insert-mindmap').click()
    await placeAt(page, await at(0.5, 0.75))
  }))
  const table = await timed(rt, '加表格', () => newBlock(page, async () => {
    await page.getByTestId('aiws-tool-table').click()
    await page.getByTestId('aiws-tool-table-column').getByTestId('aiws-tool-insert-table').click()
    await placeAt(page, await at(0.8, 0.75))
  }))
  for (const block of [text, image, file, todo, mindmap, table]) await expect(block).toBeVisible()
  await rt.shot(page, '六种对象')

  // 移动：拖动文字；撤销回到原处，重做再回来
  const textStart = await blockRect(text)
  await timed(rt, '移动', async () => {
    await select(page, text)
    await dragBy(page, text, 120, 60)
    await expect.poll(() => blockRect(text).then((r) => r.x)).not.toBe(textStart.x)
    await waitSaved(page)
  })
  const textMoved = await blockRect(text)
  await undo(page)
  await expect.poll(() => blockRect(text)).toEqual(textStart)
  await redo(page)
  await expect.poll(() => blockRect(text)).toEqual(textMoved)

  // 缩放：拖图片右下角的把手
  const imageStart = await blockRect(image)
  await timed(rt, '缩放', async () => {
    await select(page, image)
    const handle = (await page.getByTestId('aiws-handle-se').boundingBox())!
    await page.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2)
    await page.mouse.down()
    await page.mouse.move(handle.x + 40, handle.y + 30, { steps: 6 })
    await page.mouse.up()
    await expect.poll(() => blockRect(image).then((r) => r.w)).toBeGreaterThan(imageStart.w)
    await waitSaved(page)
  })
  const imageResized = await blockRect(image)
  await undo(page)
  await expect.poll(() => blockRect(image)).toEqual(imageStart)
  await redo(page)
  await expect.poll(() => blockRect(image)).toEqual(imageResized)

  // 组合：选中文字和图片，「组合」；撤销后组合框消失，重做又出现
  const groups = page.locator('[data-testid^="aiws-canvas-block-"].is-group:not(.is-control)')
  const groupsBefore = await groups.count()
  await timed(rt, '组合', async () => {
    await select(page, text)
    await select(page, image, true)
    await blockAction(page, 'group')
    await expect(groups).toHaveCount(groupsBefore + 1)
    await waitSaved(page)
  })
  await undo(page)
  await expect(groups).toHaveCount(groupsBefore)
  await redo(page)
  await expect(groups).toHaveCount(groupsBefore + 1)

  // 锁定：锁住文件，拖不动、删不掉；解锁
  await timed(rt, '锁定', async () => {
    await select(page, file)
    await blockAction(page, 'lock')
    await expect(file).toHaveAttribute('data-locked', 'true')
    await expect(page.getByTestId('aiws-lock-badge')).toBeVisible()
    await waitSaved(page)
  })
  const fileRect = await blockRect(file)
  await dragBy(page, file, 100, 50)
  await page.keyboard.press('Delete')
  await expect(file).toBeVisible()
  expect(await blockRect(file), '锁定的对象拖不动').toEqual(fileRect)
  await rt.shot(page, '锁定的文件')
  await undo(page)
  await expect(file).not.toHaveAttribute('data-locked', 'true')
  await redo(page)
  await expect(file).toHaveAttribute('data-locked', 'true')

  // 删除：另放一段文字，选中按 Delete；撤销回来，重做再删
  const doomed = await newBlock(page, async () => addText(page, [`Text to delete ${rt.tag}`], await at(0.35, 0.55)))
  const doomedId = await idOf(doomed)
  await timed(rt, '删除', async () => {
    await select(page, doomed)
    await page.keyboard.press('Delete')
    await expect(page.getByTestId(`aiws-canvas-block-${doomedId}`)).toHaveCount(0)
    await waitSaved(page)
  })
  await undo(page)
  await expect(page.getByTestId(`aiws-canvas-block-${doomedId}`)).toBeVisible()
  await redo(page)
  await expect(page.getByTestId(`aiws-canvas-block-${doomedId}`)).toHaveCount(0)
  await waitSaved(page)

  // 关掉再打开：每个对象的位置、大小、是否锁定都和关之前一样
  const before = await freeSnapshot(page)
  await rt.shot(page, '关闭前')
  await toList(page)
  await openWorkspace(page, name, id)
  await expect.poll(async () => (await freeSnapshot(page)).length, { timeout: 30_000 }).toBe(before.length)
  const after = await freeSnapshot(page)
  expect(after, '关掉再打开后的对象').toEqual(before)
  for (const line of lines) await expect(canvasBlocks(page).filter({ hasText: lines[0] }).first()).toContainText(line)
  await expect(page.getByTestId(`aiws-canvas-block-${await idOf(image)}`).getByTestId('aiws-asset-image')).toBeVisible({ timeout: 60_000 })
  await expect(page.getByTestId(`aiws-canvas-block-${doomedId}`)).toHaveCount(0)
  await rt.shot(page, '重新打开后')
  await rt.note('对象', JSON.stringify(after))
})

test('WS-01.2 流式页：加六种对象，上移下移、锁定、删除，撤销重做，关掉再打开', async ({ rt }) => {
  test.setTimeout(1_200_000)
  const photo = rt.sample(WS_SAMPLES.photo)
  const pdf = rt.sample(WS_SAMPLES.pdf)
  const { page, name, id } = await freshWorkspace(rt, 'Flow page')
  await createFirstCanvas(page, 'flow')
  const lines = [`Flow page ${rt.tag}`, 'Second line: English and 日本語', 'Third line 12345']
  const text = await timed(rt, '加文字', async () => idOf(await addText(page, lines)))
  // 其余对象都插在文字上方，插完的顺序是：表格、待办、思维导图、图片、文件、文字
  const table = await timed(rt, '加表格', () => flowInsertAbove(page, text, 'table'))
  const todo = await timed(rt, '加待办', () => flowInsertAbove(page, text, 'todo'))
  const mindmap = await timed(rt, '加思维导图', () => flowInsertAbove(page, text, 'mindmap'))
  const image = await timed(rt, '加图片', () => flowInsertAbove(page, text, 'asset', { file: photo }))
  const file = await timed(rt, '加文件', () => flowInsertAbove(page, text, 'asset', { file: pdf }))
  expect(await flowOrder(page)).toEqual([table, todo, mindmap, image, file, text])
  await expect(page.locator(`[data-cell-id="${image}"]`).getByTestId('aiws-asset-image')).toBeVisible({ timeout: 60_000 })
  await rt.shot(page, '六种对象')

  // 下移、上移
  await timed(rt, '下移', async () => {
    await flowBlockMenu(page, table, 'down')
    await expect.poll(() => flowOrder(page)).toEqual([todo, table, mindmap, image, file, text])
    await waitSaved(page)
  })
  await undo(page)
  await expect.poll(() => flowOrder(page)).toEqual([table, todo, mindmap, image, file, text])
  await redo(page)
  await expect.poll(() => flowOrder(page)).toEqual([todo, table, mindmap, image, file, text])
  await flowBlockMenu(page, text, 'up')
  await expect.poll(() => flowOrder(page)).toEqual([todo, table, mindmap, image, text, file])
  await waitSaved(page)

  // 锁定：锁住以后对象菜单里只给「解锁」；撤销后又是「锁定」
  await timed(rt, '锁定', async () => {
    await flowBlockMenu(page, image, 'lock')
    await waitSaved(page)
  })
  expect(await flowMenuHas(page, image, 'aiws-menu-unlock'), '锁定后菜单里是「解锁」').toBe(true)
  await undo(page)
  expect(await flowMenuHas(page, image, 'aiws-menu-lock'), '撤销后菜单里是「锁定」').toBe(true)
  await redo(page)
  expect(await flowMenuHas(page, image, 'aiws-menu-unlock')).toBe(true)

  // 删除
  await timed(rt, '删除', async () => {
    await flowBlockMenu(page, mindmap, 'delete')
    await expect.poll(() => flowOrder(page)).toEqual([todo, table, image, text, file])
    await waitSaved(page)
  })
  await undo(page)
  await expect.poll(() => flowOrder(page)).toEqual([todo, table, mindmap, image, text, file])
  await redo(page)
  await expect.poll(() => flowOrder(page)).toEqual([todo, table, image, text, file])
  await waitSaved(page)

  // 关掉再打开：顺序、文字、图片都在，锁定还在
  const before = await flowOrder(page)
  await rt.shot(page, '关闭前')
  await toList(page)
  await openWorkspace(page, name, id)
  await expect.poll(() => flowOrder(page), { timeout: 30_000 }).toEqual(before)
  const reopened = flowBlocks(page).filter({ hasText: lines[0] })
  for (const line of lines) await expect(reopened).toContainText(line)
  await expect(page.locator(`[data-cell-id="${image}"]`).getByTestId('aiws-asset-image')).toBeVisible({ timeout: 60_000 })
  expect(await flowMenuHas(page, image, 'aiws-menu-unlock'), '重新打开后仍是锁定的').toBe(true)
  await rt.shot(page, '重新打开后')
})

test('WS-01.3 画布：新建、重命名、移进文件夹、删除，撤销重做，关掉再打开', async ({ rt }) => {
  test.setTimeout(900_000)
  const { page, name, id } = await freshWorkspace(rt, 'Canvas management')
  await createFirstCanvas(page, 'flow')
  const second = `Second canvas ${rt.tag}`
  const renamed = `Renamed ${rt.tag}`
  const folder = `Folder ${rt.tag}`
  const third = `Third canvas ${rt.tag}`

  // 新建：桌面上建自由画布，手机上只能建流式页
  await timed(rt, '新建画布', async () => {
    const list = await openCanvasList(page)
    await press(page, list.getByTestId('aiws-surface-new'))
    await page.getByLabel(L('New canvas title', '新画布标题')).fill(second)
    if (!isPhoneView(page)) await page.getByTestId('aiws-new-free').check()
    await press(page, page.getByTestId('aiws-surface-create'))
    await expect(page.getByTestId(isPhoneView(page) ? 'aiws-flow' : 'aiws-canvas')).toBeVisible({ timeout: 30_000 })
    await waitSaved(page)
  })
  let list = await openCanvasList(page)
  await expect(surfaceRow(list, second)).toHaveCount(1)
  await closeList(page)
  await undo(page)
  list = await openCanvasList(page)
  await expect(surfaceRow(list, second)).toHaveCount(0)
  await closeList(page)
  await redo(page)
  list = await openCanvasList(page)
  await expect(surfaceRow(list, second)).toHaveCount(1)

  // 重命名
  await timed(rt, '重命名画布', async () => {
    await surfaceMenu(page, list, second, 'rename')
    const input = page.getByTestId('aiws-surface-rename-input')
    await input.fill(renamed)
    await input.press('Enter')
    await expect(surfaceRow(list, renamed)).toHaveCount(1)
    await waitSaved(page)
  })
  await closeList(page)
  await undo(page)
  list = await openCanvasList(page)
  await expect(surfaceRow(list, second)).toHaveCount(1)
  await closeList(page)
  await redo(page)
  list = await openCanvasList(page)
  await expect(surfaceRow(list, renamed)).toHaveCount(1)

  // 新建文件夹，把画布移进去
  await press(page, list.getByTestId('aiws-surface-new-folder'))
  await page.getByTestId('aiws-surface-folder-input').fill(folder)
  await press(page, page.getByTestId('aiws-surface-folder-create'))
  await expect(surfaceRow(list, folder)).toHaveCount(1)
  await waitSaved(page)
  const folderId = await surfaceRow(list, folder).getAttribute('data-entity-id')
  await timed(rt, '移动画布', async () => {
    await surfaceMenu(page, list, renamed, 'move')
    await press(page, page.getByTestId(`aiws-surface-move-to-${folderId}`))
    await waitSaved(page)
  })
  const folderRow = surfaceRow(list, folder)
  if ((await folderRow.getByRole('menuitem').getAttribute('aria-expanded')) === 'false') await press(page, folderRow.getByRole('menuitem'))
  await expect(surfaceRow(list, renamed)).toHaveAttribute('data-depth', '1')
  await closeList(page)
  await undo(page)
  list = await openCanvasList(page)
  await expect(surfaceRow(list, renamed)).toHaveAttribute('data-depth', '0')
  await closeList(page)
  await redo(page)
  list = await openCanvasList(page)
  if ((await surfaceRow(list, folder).getByRole('menuitem').getAttribute('aria-expanded')) === 'false') await press(page, surfaceRow(list, folder).getByRole('menuitem'))
  await expect(surfaceRow(list, renamed)).toHaveAttribute('data-depth', '1')

  // 再建一张，删掉它
  await press(page, list.getByTestId('aiws-surface-new'))
  await page.getByLabel(L('New canvas title', '新画布标题')).fill(third)
  await press(page, page.getByTestId('aiws-surface-create'))
  await waitSaved(page)
  list = await openCanvasList(page)
  await timed(rt, '删除画布', async () => {
    await surfaceMenu(page, list, third, 'delete')
    await press(page, page.getByTestId('aiws-surface-delete-confirm'))
    await waitSaved(page)
  })
  list = await openCanvasList(page)
  await expect(surfaceRow(list, third)).toHaveCount(0)
  await closeList(page)
  await undo(page)
  list = await openCanvasList(page)
  await expect(surfaceRow(list, third)).toHaveCount(1)
  await closeList(page)
  await redo(page)
  list = await openCanvasList(page)
  await expect(surfaceRow(list, third)).toHaveCount(0)
  await closeList(page)
  await waitSaved(page)

  // 关掉再打开：画布列表一样
  const before = await canvasTree(page)
  await rt.shot(page, '关闭前')
  await toList(page)
  await openWorkspace(page, name, id)
  list = await openCanvasList(page)
  if ((await surfaceRow(list, folder).getByRole('menuitem').getAttribute('aria-expanded')) === 'false') await press(page, surfaceRow(list, folder).getByRole('menuitem'))
  await closeList(page)
  expect(await canvasTree(page), '关掉再打开后的画布列表').toEqual(before)
  await openCanvasList(page)
  await rt.shot(page, '重新打开后的画布列表')
})

// ---------------------------------------------------------------- WS-02 复制粘贴

test('WS-02.1 同一画布内复制粘贴，剪切后粘到另一张画布，一次粘贴一步撤销', async ({ rt }) => {
  chromeOnly(rt, '要读写系统剪贴板')
  test.setTimeout(600_000)
  const { page, context } = await freshWorkspace(rt, 'Copy and paste')
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await createFirstCanvas(page, 'free')
  const lines = [`Text to copy ${rt.tag}`, 'Second line']
  const source = await addText(page, lines, await canvasPoint(page, 0.3, 0.3))
  const sourceId = await idOf(source)
  const rect = await blockRect(source)
  const copies = canvasBlocks(page).filter({ hasText: lines[0] })

  // 同一画布：选中、Ctrl+C，在空白处 Ctrl+V
  await select(page, source)
  await page.keyboard.press('ControlOrMeta+c')
  await expect(notices(page)).toBeVisible()
  expect(await clipboardText(page), '剪贴板里是这段文字').toContain(lines[0])
  await focusCanvas(page)
  const depth = await undoDepth(page)
  const pasted = await timed(rt, '粘贴', () => newBlock(page, () => page.keyboard.press('ControlOrMeta+v')))
  for (const line of lines) await expect(pasted).toContainText(line)
  expect(await undoDepth(page), '一次粘贴是一步撤销').toBe(depth + 1)
  await undo(page)
  await expect(copies).toHaveCount(1)
  expect(await blockRect(source), '撤销粘贴不动原来的对象').toEqual(rect)
  await redo(page)
  await expect(copies).toHaveCount(2)
  const pastedId = (await copies.evaluateAll((els) => els.map((el) => el.getAttribute('data-block-id') ?? ''))).find((x) => x !== sourceId)!

  // 剪切粘贴出来的那份：它从这张画布上消失
  await select(page, page.getByTestId(`aiws-canvas-block-${pastedId}`))
  await page.keyboard.press('ControlOrMeta+x')
  await expect(page.getByTestId(`aiws-canvas-block-${pastedId}`)).toHaveCount(0)
  await expect(copies).toHaveCount(1)
  await waitSaved(page)

  // 另一张画布：新建一张自由画布，粘贴
  const list = await openCanvasList(page)
  await list.getByTestId('aiws-surface-new').click()
  await page.getByLabel(L('New canvas title', '新画布标题')).fill(`Another canvas ${rt.tag}`)
  await page.getByTestId('aiws-new-free').check()
  await page.getByTestId('aiws-surface-create').click()
  await expect(page.getByTestId('aiws-canvas')).toBeVisible()
  await waitSaved(page)
  await focusCanvas(page)
  const depth2 = await undoDepth(page)
  const moved = await newBlock(page, () => page.keyboard.press('ControlOrMeta+v'))
  for (const line of lines) await expect(moved).toContainText(line)
  expect(await undoDepth(page)).toBe(depth2 + 1)
  await rt.shot(page, '剪切后粘到另一张画布')
  await undo(page)
  await expect(canvasBlocks(page).filter({ hasText: lines[0] })).toHaveCount(0)
  await redo(page)
  await expect(canvasBlocks(page).filter({ hasText: lines[0] })).toHaveCount(1)
})

test('WS-02.2 从表格软件、网页、文本编辑器、截图粘贴表格、文字、图片，再复制出去', async ({ rt }) => {
  chromeOnly(rt, '要读写系统剪贴板')
  test.setTimeout(600_000)
  const { page, context } = await freshWorkspace(rt, 'Paste from outside')
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await createFirstCanvas(page, 'free')
  await setZoom(page, 50)

  // 表格软件：Excel、WPS、Numbers 复制几格时放的是 HTML 表格和制表符分隔的文字
  const rows = [['Region', 'Product', 'Sales'], ['East', 'A', '1200'], ['North', 'B', '980'], ['South', 'C', '1530']]
  const html = `<table>${rows.map((r) => `<tr>${r.map((c) => `<td>${c}</td>`).join('')}</tr>`).join('')}</table>`
  await putOnClipboard(page, { 'text/html': html, 'text/plain': rows.map((r) => r.join('\t')).join('\n') })
  await focusCanvas(page, 0.25, 0.3)
  let depth = await undoDepth(page)
  const tableBlock = await newBlock(page, async () => {
    await page.keyboard.press('ControlOrMeta+v')
    const dialog = page.getByTestId('aiws-table-dialog')
    await expect(dialog).toBeVisible({ timeout: 30_000 })
    await rt.shot(page, '粘贴表格-导入对话框')
    await dialog.getByTestId('aiws-table-start').click()
  })
  const table = tableBlock.locator('[data-testid^="aiws-table-"][data-total]').first()
  await expect(table).toHaveAttribute('data-total', String(rows.length - 1), { timeout: 30_000 })
  for (const cell of rows.flat()) await expect(tableBlock).toContainText(cell)
  expect(await undoDepth(page), '粘贴表格是一步撤销').toBe(depth + 1)

  // 网页：带格式的 HTML 和对应的纯文字
  const web = ['Heading from a web page', 'A paragraph with a bold word.', 'First list item']
  await putOnClipboard(page, {
    'text/html': `<h2>${web[0]}</h2><p>${web[1].replace('bold', '<b>bold</b>')}</p><ul><li>${web[2]}</li></ul>`,
    'text/plain': web.join('\n'),
  })
  await focusCanvas(page, 0.7, 0.3)
  depth = await undoDepth(page)
  const webBlock = await newBlock(page, () => page.keyboard.press('ControlOrMeta+v'))
  for (const line of web) await expect(webBlock).toContainText(line)
  expect(await undoDepth(page)).toBe(depth + 1)
  await rt.shot(page, '粘贴网页内容')

  // 文本编辑器：只有纯文字
  const plain = [`Text from a text editor ${rt.tag}`, 'Second line', 'Third line']
  await putOnClipboard(page, { 'text/plain': plain.join('\n') })
  await focusCanvas(page, 0.4, 0.75)
  depth = await undoDepth(page)
  const plainBlock = await newBlock(page, () => page.keyboard.press('ControlOrMeta+v'))
  for (const line of plain) await expect(plainBlock).toContainText(line)
  expect(await undoDepth(page)).toBe(depth + 1)

  // 图片：截图工具、浏览器「复制图片」放的是 PNG
  const png = readFileSync(rt.sample(WS_SAMPLES.png))
  const ratio = png.readUInt32BE(16) / png.readUInt32BE(20)
  await page.evaluate(async (b64) => {
    const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))
    await navigator.clipboard.write([new ClipboardItem({ 'image/png': new Blob([bytes], { type: 'image/png' }) })])
  }, png.toString('base64'))
  await focusCanvas(page, 0.75, 0.75)
  depth = await undoDepth(page)
  const imageBlock = await newBlock(page, () => page.keyboard.press('ControlOrMeta+v'))
  await expect(imageBlock.getByTestId('aiws-asset-image')).toBeVisible({ timeout: 60_000 })
  const box = await blockRect(imageBlock)
  expect(Math.abs(box.w / box.h - ratio) / ratio, '粘进来的图片比例与原图一致').toBeLessThan(0.03)
  expect(await undoDepth(page)).toBe(depth + 1)
  await rt.shot(page, '粘贴图片')

  // 复制出去：文字对象 Ctrl+C，剪贴板里的文字与它显示的一样；表格「复制为表格」得到制表符分隔的行
  await select(page, plainBlock)
  await page.keyboard.press('ControlOrMeta+c')
  await expect.poll(() => clipboardText(page)).toBe(plain.join('\n'))
  await select(page, tableBlock)
  await blockAction(page, 'table-copy')
  await expect(notices(page)).toBeVisible()
  const copied = (await clipboardText(page)).trim().split(/\r?\n/).map((r) => r.split('\t'))
  expect(copied, '复制出去的表格和粘进来的一样').toEqual(rows)
  await rt.note('网页格式', '粘贴网页内容只保留文字（标题、加粗、列表的格式丢失）时，看截图判断是否可以接受')
  rt.review('网页内容粘贴后的格式：看「粘贴网页内容」截图，标题、加粗、列表是否保留；当前实现只取纯文字')
})

test('WS-02.3 剪贴板里是不支持的内容：粘贴时有提示', async ({ rt }) => {
  desktopOnly(rt)
  const { page } = await freshWorkspace(rt, 'Unsupported paste')
  await createFirstCanvas(page, 'free')
  await focusCanvas(page)
  const before = await blockIds(page)
  const depth = await undoDepth(page)
  // 页面放不进系统剪贴板任意格式；这里直接给画布一个粘贴事件，内容只有它读不懂的格式，
  // 等于用户从别的应用复制了画布不接受的东西再按 Ctrl+V
  await page.evaluate(() => {
    const data = new DataTransfer()
    data.setData('application/x-rtp-unknown', 'binary-ish')
    document.body.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
  })
  await expect(notices(page).filter({ hasText: /Nothing on the clipboard can go here|剪贴板里没有能放到这里的内容/ })).toBeVisible({ timeout: 15_000 })
  await rt.shot(page, '不支持的粘贴-提示')
  expect(await blockIds(page), '画布上没有多出东西').toEqual(before)
  expect(await undoDepth(page)).toBe(depth)
})

// ---------------------------------------------------------------- WS-03 表格

test('WS-03.1 表格：新建、增删行列、改名、行高列宽、录入、网格与卡片，撤销，数据视图一致', async ({ rt }) => {
  desktopOnly(rt)
  test.setTimeout(900_000)
  const { page, name, id } = await freshWorkspace(rt, 'Table')
  await createFirstCanvas(page, 'flow')
  await addText(page, [`Table case ${rt.tag}`])
  const before = await flowOrder(page)
  const blockId = await timed(rt, '新建表格', () => flowInsertAbove(page, before[0], 'table'))
  const table = page.getByTestId(`aiws-table-${blockId}`)
  await expect(table).toBeVisible()
  const records = () => table.getByTestId('aiws-row').evaluateAll((els) => els.map((el) => el.getAttribute('data-record-id') ?? '').filter(Boolean))
  const fields = () => table.getByRole('columnheader').evaluateAll((els) => els.map((el) => el.getAttribute('data-field-id') ?? '').filter(Boolean))
  const r0 = await records()
  const f0 = await fields()
  await rt.note('新表格', `${f0.length} 列、${r0.length} 行`)

  // 加一行（表格下边缘的「＋」），加一列（右边缘的「＋」）
  await timed(rt, '加行', async () => {
    const edge = table.getByTestId(`aiws-add-record-${blockId}`)
    await edge.hover()
    await edge.click()
    await expect.poll(async () => (await records()).length).toBe(r0.length + 1)
    await page.keyboard.press('Escape')
    await waitSaved(page)
  })
  await undo(page)
  await expect.poll(async () => (await records()).length).toBe(r0.length)
  await redo(page)
  await expect.poll(async () => (await records()).length).toBe(r0.length + 1)
  await timed(rt, '加列', async () => {
    const edge = table.getByTestId(`aiws-edge-column-${blockId}`)
    await edge.hover()
    await edge.click()
    await expect.poll(async () => (await fields()).length).toBe(f0.length + 1)
    await page.keyboard.press('Escape')
    await waitSaved(page)
  })
  const recs = await records()
  const cols = await fields()

  // 给表格起名：双击表格上方的标题
  const tableName = `Sales${rt.tag.slice(-4)}`
  await timed(rt, '表格改名', async () => {
    await page.getByTestId(`aiws-cell-title-${blockId}`).dblclick()
    const input = page.getByTestId(`aiws-cell-title-input-${blockId}`)
    await input.fill(tableName)
    await input.press('Enter')
    await expect(page.getByTestId(`aiws-cell-title-${blockId}`)).toHaveText(tableName)
    await waitSaved(page)
  })

  // 改列名（列头右键「重命名列」）
  const colName = `Qty${rt.tag.slice(-3)}`
  await timed(rt, '改列名', async () => {
    await table.getByTestId(`aiws-th-${cols[1]}`).click({ button: 'right' })
    await page.getByTestId('aiws-ctl-menu-rename-column').click()
    const input = table.getByTestId(`aiws-th-${cols[1]}`).getByRole('textbox')
    await input.fill(colName)
    await input.press('Enter')
    await expect(table.getByTestId(`aiws-th-${cols[1]}`)).toContainText(colName)
    await waitSaved(page)
  })
  await undo(page)
  await expect(table.getByTestId(`aiws-th-${cols[1]}`)).not.toContainText(colName)
  await redo(page)
  await expect(table.getByTestId(`aiws-th-${cols[1]}`)).toContainText(colName)

  // 录入：每格填上能认出来的值
  const values = recs.map((_, r) => cols.map((_, c) => `r${r + 1}c${c + 1}`))
  await timed(rt, '录入', async () => {
    for (const [r, rec] of recs.entries()) for (const [c, col] of cols.entries()) await editCell(table, rec, col, values[r][c])
    await waitSaved(page)
  })
  await undo(page)
  await expect(table.getByTestId(`aiws-cell-${recs.at(-1)}-${cols.at(-1)}`)).not.toContainText(values.at(-1)!.at(-1)!)
  await redo(page)
  await expect(table.getByTestId(`aiws-cell-${recs.at(-1)}-${cols.at(-1)}`)).toContainText(values.at(-1)!.at(-1)!)
  await waitSaved(page)

  // 列宽：拖列头右边缘；行高：拖行下边缘
  const header = table.getByTestId(`aiws-th-${cols[0]}`)
  const width0 = (await header.boundingBox())!.width
  await header.hover()
  await table.getByTestId(`aiws-col-handle-${cols[0]}`).click()
  const colEdge = (await table.getByTestId(`aiws-col-resize-${cols[0]}`).boundingBox())!
  await page.mouse.move(colEdge.x + colEdge.width / 2, colEdge.y + colEdge.height / 2)
  await page.mouse.down()
  await page.mouse.move(colEdge.x + colEdge.width / 2 + 60, colEdge.y + colEdge.height / 2, { steps: 6 })
  await page.mouse.up()
  await expect.poll(async () => (await header.boundingBox())!.width).toBeGreaterThan(width0 + 40)
  await waitSaved(page)
  const row = table.locator(`[data-testid="aiws-row"][data-record-id="${recs[0]}"]`)
  const height0 = (await row.boundingBox())!.height
  await table.getByTestId(`aiws-cell-${recs[0]}-${cols[0]}`).hover()
  await table.getByTestId(`aiws-row-handle-${recs[0]}`).click()
  const rowEdge = (await table.getByTestId(`aiws-row-resize-${recs[0]}`).boundingBox())!
  await page.mouse.move(rowEdge.x + rowEdge.width / 2, rowEdge.y + rowEdge.height / 2)
  await page.mouse.down()
  await page.mouse.move(rowEdge.x + rowEdge.width / 2, rowEdge.y + rowEdge.height / 2 + 30, { steps: 6 })
  await page.mouse.up()
  await expect.poll(async () => (await row.boundingBox())!.height).toBeGreaterThan(height0 + 20)
  await waitSaved(page)
  await undo(page)
  await expect.poll(async () => (await row.boundingBox())!.height).toBeLessThan(height0 + 5)
  await redo(page)
  await expect.poll(async () => (await row.boundingBox())!.height).toBeGreaterThan(height0 + 20)
  await rt.shot(page, '录入和行高列宽')

  // 删一行、删一列（右键菜单），确认；撤销
  await table.getByTestId(`aiws-cell-${recs.at(-1)}-${cols[0]}`).click({ button: 'right' })
  await page.getByTestId('aiws-ctl-menu-delete-rows').click()
  await page.getByTestId('aiws-table-confirm-ok').click()
  await expect.poll(async () => (await records()).length).toBe(recs.length - 1)
  await waitSaved(page)
  await undo(page)
  await expect.poll(async () => (await records()).length).toBe(recs.length)
  await redo(page)
  await expect.poll(async () => (await records()).length).toBe(recs.length - 1)
  await table.getByTestId(`aiws-th-${cols.at(-1)}`).click({ button: 'right' })
  await page.getByTestId('aiws-ctl-menu-delete-columns').click()
  await page.getByTestId('aiws-table-confirm-ok').click()
  await expect.poll(async () => (await fields()).length).toBe(cols.length - 1)
  await waitSaved(page)
  await undo(page)
  await expect.poll(async () => (await fields()).length).toBe(cols.length)
  await redo(page)
  await expect.poll(async () => (await fields()).length).toBe(cols.length - 1)
  await waitSaved(page)
  const grid = await gridValues(table)

  // 网格 ↔ 卡片
  await table.getByTestId(`aiws-table-menu-${blockId}`).click()
  await page.getByTestId('aiws-ctl-menu-table-layout-cards').click()
  await expect(table).toHaveAttribute('data-layout', 'cards')
  await expect(table.getByTestId('aiws-table-card')).toHaveCount(grid.length)
  for (const v of grid.flat().filter(Boolean)) await expect(table).toContainText(v)
  await rt.shot(page, '卡片布局')
  await undo(page)
  const layoutUndone = (await table.getAttribute('data-layout')) === 'grid'
  if (!layoutUndone) {
    await rt.note('网格与卡片的切换', '撤销没有把卡片切回网格：当前实现里布局切换不进撤销（ui/table/TableEditor.tsx:166-167）')
    await table.getByTestId(`aiws-table-menu-${blockId}`).click()
    await page.getByTestId('aiws-ctl-menu-table-layout-grid').click()
  }
  await expect(table).toHaveAttribute('data-layout', 'grid')

  // 数据视图：「展开」到数据模式，同一份数据
  await flowBlockMenu(page, blockId, 'expand')
  const dataTable = page.locator('[data-testid^="aiws-table-source:"]').filter({ visible: true }).first()
  await expect(dataTable).toBeVisible({ timeout: 30_000 })
  await expect.poll(() => gridValues(dataTable).then((v) => v.map((r) => r.filter(Boolean)))).toEqual(grid.map((r) => r.filter(Boolean)))
  await rt.shot(page, '数据视图')
  // 数据视图里这张表也叫这个名字（当前实现只改了画布上对象的标题，表格数据本身没有名字，见 cases/ws.md WS-03.1）
  await expect.soft(page.locator('[data-testid="aiws-dm-tab"][aria-selected="true"]'), '数据视图里表格的名字').toContainText(tableName)
  await page.getByTestId('aiws-top-canvas').click()
  await expect(page.getByTestId('aiws-flow')).toBeVisible()

  // 关掉再打开
  await toList(page)
  await openWorkspace(page, name, id)
  await expect.poll(() => gridValues(page.getByTestId(`aiws-table-${blockId}`))).toEqual(grid)
  expect(layoutUndone, '网格与卡片的切换可以撤销').toBe(true)
})

// ---------------------------------------------------------------- WS-04 打印

test('WS-04.1 流式页打印成 PDF：分页、文字、图片、表格，中文日文不乱码', async ({ rt }) => {
  desktopOnly(rt)
  test.setTimeout(900_000)
  const photo = rt.sample(WS_SAMPLES.photo)
  const { page } = await freshWorkspace(rt, 'Print flow page')
  await createFirstCanvas(page, 'flow')
  const zh = `中文段落 ${rt.tag}：这是一段用来检查打印的中文，包含标点「」、数字 2026 和 English。`
  const ja = '日本語の段落：ひらがな、カタカナ、漢字（東京・大阪）を含む印刷テストです。'
  const lines = [zh, ja, ...Array.from({ length: 60 }, (_, i) => `Line ${i + 1}: page break check`)]
  const text = await idOf(await addText(page, lines))
  const tableId = await flowInsertAbove(page, text, 'table')
  const table = page.getByTestId(`aiws-table-${tableId}`)
  const recs = await table.getByTestId('aiws-row').evaluateAll((els) => els.map((el) => el.getAttribute('data-record-id') ?? '').filter(Boolean))
  const cols = await table.getByRole('columnheader').evaluateAll((els) => els.map((el) => el.getAttribute('data-field-id') ?? '').filter(Boolean))
  for (const [r, rec] of recs.entries()) for (const [c, col] of cols.entries()) await editCell(table, rec, col, `R${r + 1}C${c + 1}`)
  await flowInsertAbove(page, text, 'asset', { file: photo })
  await waitSaved(page)
  await rt.shot(page, '要打印的流式页')
  const pdf = await printToDevice(rt, page, '流式页')
  expect(pdf.pages, '六十多行文字应当分成多页').toBeGreaterThan(1)
  if (pdf.missingFonts) await rt.note('字体', '打印对话框提示缺字体（截图「流式页-打印对话框」）')
  rt.review('打开「流式页.pdf」：分页合理（不截断文字行和图片）；文字、图片、表格和页面上一样；中文、日文不乱码，日文汉字字形正常')
})

test('WS-04.2 演示文稿打印成 PDF：一步一页', async ({ rt }) => {
  desktopOnly(rt)
  test.setTimeout(900_000)
  const pptx = rt.sample(WS_SAMPLES.pptxCn)
  const { page } = await freshWorkspace(rt, 'Print presentation')
  await createFirstCanvas(page, 'flow')
  // 导入 PPT 得到带演示路径的自由画布（内置模板都没有演示路径）
  await importFromMenu(page, 'office', pptx)
  const dialog = page.getByTestId('aiws-office-dialog')
  await expect(dialog).toBeVisible({ timeout: 60_000 })
  await expect(dialog.getByTestId('aiws-office-path')).toBeChecked()
  await dialog.getByTestId('aiws-office-start').click()
  await expect(dialog).toHaveCount(0, { timeout: 300_000 })
  await expect(page.getByTestId('aiws-canvas')).toBeVisible({ timeout: 60_000 })
  await waitSaved(page, 120_000)
  const pdf = await printToDevice(rt, page, '演示')
  expect(pdf.pages).toBeGreaterThan(1)
  rt.review('打开「演示.pdf」：页数和 PPT（中文的 slides-cn.pptx）一样，每页对应演示的一步；文字、图片、表格与 PPT 一致，中文不乱码')
})

// ---------------------------------------------------------------- WS-05 导入

/** 主菜单「插入 › 从文件导入 › Office 文档」导入一个 Word 或 PPT。返回导入前后的画布列表。 */
async function importOffice(rt: Rt, page: Page, file: string, label: string) {
  await importFromMenu(page, 'office', file)
  const dialog = page.getByTestId('aiws-office-dialog')
  await expect(dialog).toBeVisible({ timeout: 60_000 })
  await expect(dialog.getByTestId('aiws-office-facts')).toBeVisible({ timeout: 60_000 })
  await rt.shot(page, `${label}-导入对话框`)
  const started = Date.now()
  await dialog.getByTestId('aiws-office-start').click()
  await expect(dialog).toHaveCount(0, { timeout: 300_000 })
  rt.timing(`导入${label}`, Date.now() - started)
  await waitSaved(page, 120_000)
}

test('WS-05.1 导入 Word：成为可编辑的流式页', async ({ rt }) => {
  desktopOnly(rt)
  test.setTimeout(900_000)
  const docx = rt.sample(WS_SAMPLES.docx)
  const { page } = await freshWorkspace(rt, 'Import Word')
  await createFirstCanvas(page, 'flow')
  await importOffice(rt, page, docx, 'Word')
  await expect(page.getByTestId('aiws-flow')).toBeVisible()
  await expect.poll(async () => (await flowOrder(page)).length, { timeout: 60_000 }).toBeGreaterThan(1)
  await expect(page.getByTestId('aiws-flow').locator('[data-testid^="aiws-table-"][data-total]').first(), 'Word 里的表格成了表格').toBeVisible()
  await expect(page.getByTestId('aiws-flow').getByTestId('aiws-asset-image').first(), 'Word 里的图片在').toBeVisible({ timeout: 60_000 })
  await rt.shot(page, 'Word 导入后', { fullPage: true })
  rt.review('对照 S-DOC/office/report-en.docx 看「Word 导入后」截图：标题层级、正文、列表、表格、图片都在，顺序一致')
})

test('WS-05.2 导入 PPT：成为可以演示的页面', async ({ rt }) => {
  desktopOnly(rt)
  test.setTimeout(900_000)
  const pptx = rt.sample(WS_SAMPLES.pptx)
  const { page } = await freshWorkspace(rt, 'Import PPT')
  await createFirstCanvas(page, 'flow')
  await importOffice(rt, page, pptx, 'PPT')
  await expect(page.getByTestId('aiws-canvas')).toBeVisible()
  await fitAll(page)
  await rt.shot(page, 'PPT 导入后')
  // 能演示：「播放」打开开始演示的对话框，路径里有步骤
  await page.getByTestId('aiws-collab-play').click()
  const start = page.getByTestId('aiws-start-show')
  await expect(start).toBeVisible()
  await expect(start.getByTestId('aiws-start-show-go')).toBeEnabled()
  await expect(start.getByTestId('aiws-start-step').locator('option')).not.toHaveCount(0)
  const steps = await start.getByTestId('aiws-start-step').locator('option').count()
  await rt.note('演示步数', String(steps))
  await start.getByTestId('aiws-start-show-go').click()
  await expect(page.getByTestId('aiws-show')).toBeVisible({ timeout: 60_000 })
  await rt.shot(page, 'PPT 演示第一页')
  await page.keyboard.press('Escape')
  rt.review('对照 S-DOC/office/slides-en.pptx：演示步数等于幻灯片页数；看「PPT 导入后」「PPT 演示第一页」截图，文字、图片、表格的位置和内容与原件基本一致')
})

test('WS-05.3 导入 PDF 和图片：PDF 可以选择变成可编辑页面，也可以作为文件放进来', async ({ rt }) => {
  desktopOnly(rt)
  test.setTimeout(900_000)
  const pdf = rt.sample(WS_SAMPLES.pdf)
  const photo = rt.sample(WS_SAMPLES.photo)
  const { page } = await freshWorkspace(rt, 'Import PDF')
  await createFirstCanvas(page, 'free')
  // 图片：对象工具栏的「文件」选一张照片
  const image = await newBlock(page, async () => {
    await page.getByTestId('aiws-tool-insert-asset').click()
    await chooseFromDevice(page, photo)
    await placeAt(page, await canvasPoint(page, 0.7, 0.4))
  })
  await expect(image.getByTestId('aiws-asset-image')).toBeVisible({ timeout: 60_000 })
  // 作为文件：对象工具栏的「文件」
  const file = await newBlock(page, async () => {
    await page.getByTestId('aiws-tool-insert-asset').click()
    await chooseFromDevice(page, pdf)
    await placeAt(page, await canvasPoint(page, 0.3, 0.4))
  })
  await expect(file).toContainText(/\.pdf/i)
  // 变成可编辑页面：主菜单「插入 › 从文件导入 › PDF」，选「可编辑」
  await importFromMenu(page, 'pdf', pdf)
  const dialog = page.getByTestId('aiws-pdf-dialog')
  await expect(dialog).toBeVisible({ timeout: 60_000 })
  await dialog.getByTestId('aiws-pdf-mode-editable').check()
  await rt.shot(page, 'PDF 导入对话框')
  const started = Date.now()
  await dialog.getByTestId('aiws-pdf-start').click()
  await expect(dialog).toHaveCount(0, { timeout: 300_000 })
  rt.timing('导入 PDF', Date.now() - started)
  await waitSaved(page, 120_000)
  await fitAll(page)
  await rt.shot(page, 'PDF 导入后')
  rt.review('对照 S-DOC/pdf/text-en.pdf 看「PDF 导入后」截图：每页的文字可以编辑，图片、表格在原来的位置；「作为文件」放进来的 PDF 能打开预览；照片方向、颜色正常')
})

test('WS-05.4 导入 Excel 和 csv：成为结构化表格', async ({ rt }) => {
  desktopOnly(rt)
  test.setTimeout(900_000)
  const xlsx = rt.sample(WS_SAMPLES.xlsx)
  const csv = rt.sample(WS_SAMPLES.csv)
  const csvRows = readFileSync(csv, 'utf-8').replace(/^﻿/, '').trim().split(/\r?\n/)
  const { page } = await freshWorkspace(rt, 'Import spreadsheet')
  await createFirstCanvas(page, 'flow')
  await addText(page, [`Import spreadsheet ${rt.tag}`])
  for (const [label, file] of [['csv', csv], ['Excel', xlsx]] as const) {
    const before = await flowOrder(page)
    await importFromMenu(page, 'table', file)
    const dialog = page.getByTestId('aiws-table-dialog')
    await expect(dialog).toBeVisible({ timeout: 60_000 })
    await expect(dialog.getByTestId('aiws-table-size')).toBeVisible({ timeout: 60_000 })
    await rt.shot(page, `${label}-导入对话框`)
    const started = Date.now()
    await dialog.getByTestId('aiws-table-start').click()
    await expect(dialog).toHaveCount(0, { timeout: 300_000 })
    rt.timing(`导入 ${label}`, Date.now() - started)
    await expect.poll(async () => (await flowOrder(page)).length, { timeout: 60_000 }).toBe(before.length + 1)
    const added = (await flowOrder(page)).find((x) => !before.includes(x))!
    const table = page.getByTestId(`aiws-table-${added}`)
    if (label === 'csv') {
      await expect(table, 'csv 的行数（去掉表头）').toHaveAttribute('data-total', String(csvRows.length - 1))
      for (const cell of csvRows[1].split(',').slice(0, 3)) await expect(table).toContainText(cell.replace(/^"|"$/g, ''))
    } else await expect(table).not.toHaveAttribute('data-total', '0')
    await waitSaved(page, 120_000)
    await rt.shot(page, `${label} 导入后`)
  }
  rt.review('对照 S-DOC/office/sales.xlsx 看「Excel 导入后」：列名、行数、数字和日期与原表一致')
})

test('WS-05.5 导入失败不影响已有内容', async ({ rt }) => {
  desktopOnly(rt)
  test.setTimeout(600_000)
  const broken = rt.sample(WS_SAMPLES.brokenDocx)
  const { page } = await freshWorkspace(rt, 'Failed import')
  await createFirstCanvas(page, 'flow')
  const lines = [`Existing content ${rt.tag}`, 'Second line']
  await addText(page, lines)
  const before = await flowOrder(page)
  const list = await openCanvasList(page)
  const canvases = await list.locator('[data-entity-id][data-depth]').count()
  await closeList(page)

  await importFromMenu(page, 'office', broken)
  const dialog = page.getByTestId('aiws-office-dialog')
  const error = page.getByTestId('aiws-office-error').or(page.getByTestId('aiws-import-error')).or(notices(page))
  // 认不出是 Office 文件时，当前实现直接把它当作文件放进来（见 cases/ws.md WS-05.5）：也等这种结果
  const grew = async () => (await flowOrder(page)).length > before.length
  await expect.poll(async () => (await dialog.isVisible()) || (await error.first().isVisible()) || (await grew()), { timeout: 60_000 }).toBe(true)
  if (await dialog.isVisible()) {
    const start = dialog.getByTestId('aiws-office-start')
    if (await start.isEnabled()) await start.click()
    await expect.poll(async () => (await error.first().isVisible()) || (await grew()), { timeout: 120_000 }).toBe(true)
  }
  await rt.shot(page, '导入失败后')
  const said = (await error.first().isVisible()) ? (await error.first().textContent()) ?? '' : ''
  await rt.note('失败提示', said || '（没有提示）')
  await page.keyboard.press('Escape')
  // 已有内容不受影响，没有多出半张画布
  for (const line of lines) await expect(flowBlocks(page).filter({ hasText: lines[0] })).toContainText(line)
  const after = await openCanvasList(page)
  await expect(after.locator('[data-entity-id][data-depth]'), '没有多出半张画布').toHaveCount(canvases)
  await closeList(page)
  // 导入失败要说明原因，不悄悄放进一个文件
  expect.soft(said, '导入失败时说明了原因').not.toBe('')
  expect.soft(await flowOrder(page), '页面上没有多出东西').toEqual(before)
})

// ---------------------------------------------------------------- WS-06 协作

/** owner 建工作区和一张画布，写一段文字；返回工作区的访问链接。 */
async function sharedWorkspace(rt: Rt, label: string) {
  const owner = await freshWorkspace(rt, label)
  await createFirstCanvas(owner.page, 'free')
  const lines = [`Collaboration ${rt.tag}`]
  const text = await addText(owner.page, lines, await canvasPoint(owner.page, 0.3, 0.3))
  const link = await shareLink(owner.page)
  return { owner, text, lines, link }
}

/** 第二个人：登录 Zone，按链接打开工作区。 */
async function visitor(rt: Rt, role: 'user1' | 'user2', link: string) {
  const session = await rt.signIn(role)
  const seen = await openLinkAs(session.page, link, session.account)
  return { ...session, seen }
}

test('WS-06.1 同 Zone 的用户：只读、评论、编辑三种角色', async ({ rt }) => {
  desktopOnly(rt)
  test.setTimeout(900_000)
  rt.need('user1')
  rt.need('user2')
  const { owner, text, lines, link } = await sharedWorkspace(rt, 'Three roles')
  const reader = accountOf('user1').user
  const editor = accountOf('user2').user
  await grantRole(owner.page, reader, 'reader')
  await grantRole(owner.page, editor, 'editor')

  // 只读：看得到内容，没有插入工具，文字不能改，不能评论
  const r = await visitor(rt, 'user1', link)
  expect(r.seen).toBe('workspace')
  const rText = canvasBlocks(r.page).filter({ hasText: lines[0] })
  await expect(rText).toBeVisible({ timeout: 30_000 })
  await expect(r.page.getByTestId('aiws-tool-insert-richtext')).toHaveCount(0)
  await expect(rText.locator('[contenteditable="true"]')).toHaveCount(0)
  await expect(r.page.getByTestId('aiws-annotate-start')).toBeDisabled()
  await rt.shot(r.page, '只读的人看到的')

  // 评论：改成评论者，能加评论，仍不能改文字
  await grantRole(owner.page, reader, 'commenter')
  await r.page.reload()
  await expect(r.page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 60_000 })
  await expect(r.page.getByTestId('aiws-annotate-start')).toBeEnabled({ timeout: 30_000 })
  await expect(canvasBlocks(r.page).filter({ hasText: lines[0] }).locator('[contenteditable="true"]')).toHaveCount(0)
  // 在文字上右键「添加评论」，在侧栏写评论、保存
  await canvasBlocks(r.page).filter({ hasText: lines[0] }).click({ button: 'right' })
  await r.page.getByTestId('aiws-menu-annotate').click()
  const note = `Comment ${rt.tag}`
  await r.page.getByLabel(L('Comment text', '评论内容')).fill(note)
  await r.page.getByTestId('aiws-annotation-save').click()
  await expect(r.page.getByTestId('aiws-annotation').filter({ hasText: note })).toBeVisible({ timeout: 30_000 })
  await waitSaved(r.page)
  await rt.shot(r.page, '评论者加了评论')

  // 编辑：在文字末尾加一行，所有者那边看得到
  const e = await visitor(rt, 'user2', link)
  expect(e.seen).toBe('workspace')
  const eText = canvasBlocks(e.page).filter({ hasText: lines[0] })
  await eText.dblclick()
  await e.page.keyboard.press('ControlOrMeta+End')
  await e.page.keyboard.press('Enter')
  const added = `Added by the editor ${rt.tag}`
  await e.page.keyboard.insertText(added)
  await e.page.keyboard.press('Escape')
  await waitSaved(e.page)
  await expect(text).toContainText(added, { timeout: 30_000 })
  await rt.shot(owner.page, '所有者看到编辑者的修改')
  rt.review('「评论者加了评论」截图里评论挂在文字上；所有者打开评论面板能看到它')
})

test('WS-06.2 同时编辑：不丢字，被覆盖的一方收到提示', async ({ rt }) => {
  desktopOnly(rt)
  test.setTimeout(900_000)
  rt.need('user2')
  const { owner, lines, link } = await sharedWorkspace(rt, '同时编辑')
  const peer = accountOf('user2').user
  await grantRole(owner.page, peer, 'editor')
  const e = await visitor(rt, 'user2', link)
  expect(e.seen).toBe('workspace')

  // 两人同时在同一段文字里打字：两边最后都看到两人的字
  const mine = `typed-by-owner-${rt.tag}`
  const theirs = `編集者が入力${rt.tag}`
  const ownerText = canvasBlocks(owner.page).filter({ hasText: lines[0] })
  const peerText = canvasBlocks(e.page).filter({ hasText: lines[0] })
  await ownerText.dblclick()
  await owner.page.keyboard.press('ControlOrMeta+End')
  await peerText.dblclick()
  await e.page.keyboard.press('ControlOrMeta+End')
  await Promise.all([owner.page.keyboard.type(` ${mine}`, { delay: 30 }), e.page.keyboard.type(` ${theirs}`, { delay: 30 })])
  await owner.page.keyboard.press('Escape')
  await e.page.keyboard.press('Escape')
  await waitSaved(owner.page)
  await waitSaved(e.page)
  for (const p of [owner.page, e.page]) {
    const t = canvasBlocks(p).filter({ hasText: lines[0] })
    await expect(t).toContainText(mine, { timeout: 30_000 })
    await expect(t).toContainText(theirs, { timeout: 30_000 })
  }
  await rt.shot(owner.page, '两人同时打字后')

  // 两人同时拖同一个对象：后到的生效，先拖的一方收到提示
  const block = canvasBlocks(owner.page).filter({ hasText: lines[0] })
  await select(owner.page, block)
  await dragBy(owner.page, block, 80, 0)
  await select(e.page, canvasBlocks(e.page).filter({ hasText: lines[0] }))
  await dragBy(e.page, canvasBlocks(e.page).filter({ hasText: lines[0] }), 0, 120)
  await expect(notices(owner.page).filter({ hasText: /moved|位置已被/ })).toBeVisible({ timeout: 30_000 })
  await rt.shot(owner.page, '位置被覆盖的提示')

  // 同一个表格格子：后提交的一方看到冲突，两个值都在
  await owner.page.getByTestId('aiws-tool-table').click()
  await owner.page.getByTestId('aiws-tool-table-column').getByTestId('aiws-tool-insert-table').click()
  await placeAt(owner.page, await canvasPoint(owner.page, 0.7, 0.6))
  await waitSaved(owner.page)
  await owner.page.keyboard.press('Escape')
  const tableFrame = canvasBlocks(owner.page).filter({ has: owner.page.locator('[data-testid^="aiws-table-"][data-total]') }).first()
  const tableId = await idOf(tableFrame)
  await tableFrame.dblclick()
  const ownerTable = owner.page.getByTestId(`aiws-table-${tableId}`)
  const rec = (await ownerTable.getByTestId('aiws-row').first().getAttribute('data-record-id'))!
  const field = (await ownerTable.getByRole('columnheader').first().getAttribute('data-field-id'))!
  await canvasBlocks(e.page).and(e.page.locator(`[data-block-id="${tableId}"]`)).dblclick()
  const peerTable = e.page.getByTestId(`aiws-table-${tableId}`)
  const ownerCell = ownerTable.getByTestId(`aiws-cell-${rec}-${field}`)
  const peerCell = peerTable.getByTestId(`aiws-cell-${rec}-${field}`)
  // 两边各写一种语言：冲突面板里英文、日文都要原样显示
  const ownerValue = 'Value from the owner'
  const peerValue = '共同編集者の値'
  await ownerCell.getByRole('button').first().click()
  await peerCell.getByRole('button').first().click()
  await ownerCell.locator('input, textarea').first().fill(ownerValue)
  await peerCell.locator('input, textarea').first().fill(peerValue)
  await ownerCell.locator('input, textarea').first().press('Enter')
  await waitSaved(owner.page)
  await peerCell.locator('input, textarea').first().press('Enter')
  const conflict = e.page.getByTestId('aiws-conflict')
  await expect(conflict).toBeVisible({ timeout: 30_000 })
  await expect(conflict.getByTestId('aiws-conflict-theirs')).toContainText(ownerValue)
  await expect(conflict.getByTestId('aiws-conflict-mine')).toContainText(peerValue)
  await rt.shot(e.page, '格子冲突')
})

test('WS-06.3 看得到谁在、在哪张画布', async ({ rt }) => {
  desktopOnly(rt)
  test.setTimeout(600_000)
  rt.need('user2')
  const { owner, link } = await sharedWorkspace(rt, 'オンラインのメンバー')
  const peer = accountOf('user2').user
  await grantRole(owner.page, peer, 'editor')
  const e = await visitor(rt, 'user2', link)
  expect(e.seen).toBe('workspace')
  const avatars = owner.page.getByTestId('aiws-collab-avatars')
  await expect(avatars.locator(`[data-testid="aiws-avatar-other"][data-principal="${peer}"]`)).toBeVisible({ timeout: 60_000 })
  await avatars.click()
  const row = owner.page.locator(`[data-testid="aiws-member-row"][data-principal="${peer}"]`)
  await expect(row).toBeVisible()
  await expect(row.getByTestId('aiws-member-surface')).toBeVisible({ timeout: 45_000 })
  await rt.shot(owner.page, '在线成员和所在画布')
  await e.context.close()
  await expect(avatars.locator(`[data-testid="aiws-avatar-other"][data-principal="${peer}"]`), '对方走了以后不再显示在线').toHaveCount(0, { timeout: 90_000 })
  await rt.note('在哪里', '当前实现只显示对方在哪张画布，不显示光标和选中的对象')
})

test('WS-06.4 分享链接：没有账号的人只能看；停止公开后打不开', async ({ rt }) => {
  desktopOnly(rt)
  test.setTimeout(600_000)
  const { owner, lines, link } = await sharedWorkspace(rt, 'Public share')
  await owner.page.getByTestId('aiws-share').click()
  await owner.page.getByTestId('aiws-share-publish').click()
  await expect(owner.page.getByTestId('aiws-share-public-state')).toHaveAttribute('data-public', 'true', { timeout: 30_000 })
  await rt.shot(owner.page, '一键公开')
  await owner.page.getByTestId('aiws-share-close').click()

  const guest = await (await rt.newContext()).newPage()
  await guest.goto(link)
  await expect(guest.getByTestId('aiws-workspace')).toBeVisible({ timeout: 60_000 })
  await expect(guest.getByTestId('aiws-principal')).toHaveAttribute('data-guest', 'true')
  await expect(canvasBlocks(guest).filter({ hasText: lines[0] })).toBeVisible({ timeout: 30_000 })
  await expect(guest.getByTestId('aiws-tool-insert-richtext')).toHaveCount(0)
  await expect(canvasBlocks(guest).filter({ hasText: lines[0] }).locator('[contenteditable="true"]')).toHaveCount(0)
  await rt.shot(guest, '没有账号的人看到的')

  await owner.page.getByTestId('aiws-share').click()
  await owner.page.getByTestId('aiws-share-unpublish').click()
  await expect(owner.page.getByTestId('aiws-share-public-state')).toHaveAttribute('data-public', 'false', { timeout: 30_000 })
  await owner.page.getByTestId('aiws-share-close').click()
  const later = await (await rt.newContext()).newPage()
  expect(await openLink(later, link), '停止公开后，没有账号的人被带到登录页').toBe('login')
  await expect(later.getByTestId('aiws-workspace')).toHaveCount(0)
  await rt.shot(later, '停止公开后打开链接')
})

test('WS-06.5 没有权限的人打开链接：说明不能访问', async ({ rt }) => {
  desktopOnly(rt)
  rt.need('user1')
  const { lines, link } = await sharedWorkspace(rt, 'No access')
  const r = await visitor(rt, 'user1', link)
  expect(r.seen, '没有授权的人看到“无法打开”的说明').toBe('denied')
  await expect(r.page.getByTestId('aiws-open-error')).toContainText(/no access|没有访问权限/)
  await expect(r.page.getByText(lines[0])).toHaveCount(0)
  await rt.shot(r.page, '无权限')
})

test('WS-06.6 邀请另一个 Zone 的用户编辑', async ({ rt }) => {
  desktopOnly(rt)
  test.setTimeout(900_000)
  if (peerKey === zoneKey) rt.notRun('没有配置第二个 Zone（RTP_PEER）')
  rt.need('owner', peerKey)
  const peerUser = accountOf('owner', peerKey).user
  const did = `did:bns:${peerUser}`
  const { owner, lines } = await sharedWorkspace(rt, 'Cross-Zone invite')

  // 「分享 › 入口链接」：指定收件人（对方的 DID），加入编辑者，创建
  await owner.page.getByTestId('aiws-share').click()
  await owner.page.getByTestId('aiws-share-tab-entries').click()
  await owner.page.getByTestId('aiws-share-entry-did_login').check()
  await owner.page.getByTestId('aiws-share-audience').selectOption('directed')
  await owner.page.getByTestId('aiws-share-recipient').fill(did)
  const preset = owner.page.getByTestId('aiws-share-entry-preset')
  const editorValue = await preset.locator('option').filter({ hasText: /Editor|编辑者/ }).first().getAttribute('value')
  await preset.selectOption(editorValue!)
  await owner.page.getByTestId('aiws-share-entry-create').click()
  const linkInput = owner.page.getByTestId('aiws-share-entry-link').first()
  await expect(linkInput).toHaveValue(/\/sso\/share\/inv-/, { timeout: 30_000 })
  const invite = await linkInput.inputValue()
  await rt.shot(owner.page, '入口链接')
  await owner.page.getByTestId('aiws-share-close').click()

  // 对方在自己的 Zone 登录，打开邀请，用自己的 DID 接受
  const other = await rt.signIn('owner', { zone: peerKey })
  await other.page.goto(invite)
  await expect(other.page.getByTestId('sso-share-page')).toContainText(did, { timeout: 60_000 })
  const didField = other.page.getByTestId('sso-did-input')
  if (await didField.isEnabled()) await didField.fill(did)
  await other.page.getByTestId('sso-did-submit').click()
  const consent = other.page.getByTestId('sso-federate-consent')
  const username = other.page.getByLabel('Username', { exact: true })
  await expect(consent.or(username).first()).toBeVisible({ timeout: 60_000 })
  if (await username.isVisible()) {
    await username.fill(other.account.user)
    await other.page.getByLabel('Password', { exact: true }).fill(other.account.password)
    await other.page.getByRole('button', { name: 'Sign In', exact: true }).click()
  }
  await expect(consent).toBeVisible({ timeout: 60_000 })
  await other.page.getByTestId('sso-federate-approve').click()
  await expect(other.page.getByTestId('sso-share-identity')).toHaveText(did)
  await other.page.getByTestId('sso-share-accept').click()
  await expect(other.page.getByTestId('aiws-workspace')).toBeVisible({ timeout: 60_000 })
  await expect(other.page.getByTestId('aiws-principal')).toHaveAttribute('data-principal', did)
  await rt.shot(other.page, '另一个 Zone 的用户打开了工作区')

  // 对方改一行字，所有者看得到
  const t = canvasBlocks(other.page).filter({ hasText: lines[0] })
  await t.dblclick()
  await other.page.keyboard.press('ControlOrMeta+End')
  const added = ` added from another Zone ${rt.tag}`
  await other.page.keyboard.insertText(added)
  await other.page.keyboard.press('Escape')
  await waitSaved(other.page)
  await expect(canvasBlocks(owner.page).filter({ hasText: lines[0] })).toContainText(added.trim(), { timeout: 60_000 })
})

// ---------------------------------------------------------------- WS-07 离线

/**
 * 断网：浏览器离线，同时拦下发往 Zone 的所有请求（离线只管页面，Worker 和 Service Worker 的请求另外拦）。
 * 恢复时两样都撤掉。
 */
async function setNetwork(context: import('@playwright/test').BrowserContext, online: boolean) {
  if (online) {
    await context.unroute('**/*')
    await context.setOffline(false)
  } else {
    await context.setOffline(true)
    await context.route('**/*', (route) => route.abort('internetdisconnected'))
  }
}

test('WS-07.1 断网后继续编辑，恢复网络后同步', async ({ rt }) => {
  chromeOnly(rt, '要控制浏览器的网络')
  test.setTimeout(900_000)
  const { page, context, name } = await freshWorkspace(rt, 'Offline')
  await createFirstCanvas(page, 'flow')
  const lines = [`Written while online ${rt.tag}`]
  await addText(page, lines)

  // 准备离线：右下角状态 › 连接与离线 › 准备离线
  await page.getByTestId('aiws-status').click()
  await page.getByTestId('aiws-status-connection-toggle').click()
  await page.getByTestId('aiws-prepare-offline').click()
  const ready = page.getByTestId('aiws-prepare-report')
  const unavailable = page.getByTestId('aiws-offline-unavailable')
  await expect(ready.or(unavailable).first()).toBeVisible({ timeout: 120_000 })
  if (await unavailable.isVisible()) {
    await rt.shot(page, '离线不可用')
    rt.notRun(`这个浏览器上下文里离线不可用：${await unavailable.textContent()}（脚本的浏览器上下文拿不到持久存储，见 cases/ws.md WS-07.1）`)
  }
  await rt.shot(page, '准备离线完成')
  await page.keyboard.press('Escape')

  await setNetwork(context, false)
  await expect(page.getByTestId('aiws-conn')).not.toHaveAttribute('data-status', 'live', { timeout: 60_000 })
  const offline = [`Written while offline ${rt.tag}`, 'Second line']
  await press(page, page.getByTestId('aiws-flow-continue'))
  for (const [i, line] of offline.entries()) {
    if (i > 0) await page.keyboard.press('Enter')
    await page.keyboard.insertText(line)
  }
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('aiws-save-summary')).not.toHaveAttribute('data-local', '0', { timeout: 30_000 })
  await rt.shot(page, '断网时的编辑')

  await setNetwork(context, true)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 120_000 })
  await waitSaved(page, 120_000)

  // 另一台设备上看：断网时写的已经同步上去
  const second = await rt.signIn('owner')
  await openWorkspace(second.page, name)
  for (const line of offline) await expect(flowBlocks(second.page).filter({ hasText: offline[0] })).toContainText(line, { timeout: 60_000 })
  await rt.shot(second.page, '另一台设备看到同步的内容')
})

test('WS-07.2 离线时与别人改了同一处：两份都保留并提示', async ({ rt }) => {
  chromeOnly(rt, '要控制浏览器的网络')
  test.setTimeout(900_000)
  const { page, context, name } = await freshWorkspace(rt, 'Offline conflict')
  await createFirstCanvas(page, 'flow')
  await addText(page, [`Offline conflict ${rt.tag}`])
  const tableId = await flowInsertAbove(page, (await flowOrder(page))[0], 'table')
  const table = page.getByTestId(`aiws-table-${tableId}`)
  const rec = (await table.getByTestId('aiws-row').first().getAttribute('data-record-id'))!
  const field = (await table.getByRole('columnheader').first().getAttribute('data-field-id'))!
  await editCell(table, rec, field, 'Original value')
  await waitSaved(page)

  await page.getByTestId('aiws-status').click()
  await page.getByTestId('aiws-status-connection-toggle').click()
  await page.getByTestId('aiws-prepare-offline').click()
  const ready = page.getByTestId('aiws-prepare-report')
  const unavailable = page.getByTestId('aiws-offline-unavailable')
  await expect(ready.or(unavailable).first()).toBeVisible({ timeout: 120_000 })
  if (await unavailable.isVisible()) rt.notRun(`这个浏览器上下文里离线不可用：${await unavailable.textContent()}`)
  await page.keyboard.press('Escape')

  await setNetwork(context, false)
  await expect(page.getByTestId('aiws-conn')).not.toHaveAttribute('data-status', 'live', { timeout: 60_000 })
  await editCell(table, rec, field, 'Changed while offline')

  // 同一个人在另一台联网的设备上改同一格
  const second = await rt.signIn('owner')
  await openWorkspace(second.page, name)
  await editCell(second.page.getByTestId(`aiws-table-${tableId}`), rec, field, 'Changed on the online device')
  await waitSaved(second.page)

  await setNetwork(context, true)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 120_000 })
  const conflict = page.getByTestId('aiws-conflict')
  await expect(page.getByTestId('aiws-save-summary')).not.toHaveAttribute('data-attention', '0', { timeout: 60_000 })
  await expect(conflict).toBeVisible({ timeout: 30_000 })
  await expect(conflict.getByTestId('aiws-conflict-theirs')).toContainText('Changed on the online device')
  await expect(conflict.getByTestId('aiws-conflict-mine')).toContainText('Changed while offline')
  await rt.shot(page, '恢复网络后的冲突')
})

// ---------------------------------------------------------------- WS-08 模板与许愿格

/** 让许愿格的卡片在屏幕上：自由画布上先「适应全部」，点卡片标题选中，再「适应选中」；流式页上滚到它。 */
async function showWish(page: Page, wishId: string): Promise<Locator> {
  const card = page.getByTestId(`aiws-wish-card-${wishId}`)
  if (await page.getByTestId('aiws-canvas').isVisible()) {
    await fitAll(page)
    await card.getByTestId('aiws-wish-title').click()
    await page.getByTestId('aiws-zoom-menu').click()
    await page.getByTestId('aiws-fit-selection').click()
  } else await card.scrollIntoViewIfNeeded()
  await expect(card.getByTestId('aiws-wish-tab-prompt')).toBeVisible({ timeout: 30_000 })
  return card
}

/** 分析、编码、运行三步，每步截图、计时。 */
async function threeSteps(rt: Rt, page: Page, card: Locator, label: string) {
  await card.getByTestId('aiws-wish-tab-prompt').click()
  for (const [stage, tab] of [['analyze', 'prompt'], ['code', 'analysis'], ['run', 'macro']] as const) {
    await card.getByTestId(`aiws-wish-tab-${tab}`).click()
    const started = Date.now()
    await wishStage(card, stage, 'next')
    rt.timing(`${label}：${stage}`, Date.now() - started)
    await rt.shot(page, `${label}-${stage}-完成`)
  }
  await expect(card).toHaveAttribute('data-tab', 'results')
  await expect(card.getByTestId('aiws-wish-tab-results')).toHaveText(/[(（]1[)）]$/)
}

test('WS-08.1 「示例项目」模板：改数据、许愿、运行、重新运行', async ({ rt }) => {
  desktopOnly(rt)
  test.setTimeout(7_200_000)
  const { page } = await rt.signIn('owner')
  await openWorkspaceApp(page)
  await createFromTemplate(page, 'sample', rt.name('Sample project'))
  const tasks = page.getByTestId('aiws-table-cell-all-tasks')
  await expect(tasks).toBeVisible({ timeout: 30_000 })
  await rt.shot(page, '示例项目')
  const card = await showWish(page, 'wish-task-summary')
  await threeSteps(rt, page, card, '示例项目')
  await rt.shot(page, '示例项目-第一次结果', { fullPage: true })

  // 改一条任务的预算：结果标为过期；再运行，结果更新
  await editCell(tasks, 'task-42', 'budget', '98765')
  await waitSaved(page)
  await expect(card.getByTestId('aiws-wish-tab-results')).toHaveAttribute('data-stale', 'true', { timeout: 60_000 })
  await card.getByTestId('aiws-wish-tab-results').click()
  await expect(card.getByTestId('aiws-wish-results-stale')).toBeVisible()
  await rt.shot(page, '示例项目-结果过期')
  const started = Date.now()
  await wishStage(card, 'run', 'run-button')
  rt.timing('示例项目：重新运行', Date.now() - started)
  await expect(card.getByTestId('aiws-wish-tab-results')).toHaveText(/[(（]2[)）]$/)
  await expect(card.getByTestId('aiws-wish-results-stale')).toHaveCount(0)
  await rt.shot(page, '示例项目-重新运行后', { fullPage: true })
  rt.review('看「示例项目-第一次结果」和「示例项目-重新运行后」：写回的汇总与任务表的数据对得上，第二次用的是改过的预算 98765')
})

test('WS-08.2 「季度经营分析」模板：改数据、许愿、运行、重新运行、回退', async ({ rt }) => {
  desktopOnly(rt)
  test.setTimeout(7_200_000)
  const { page } = await rt.signIn('owner')
  await openWorkspaceApp(page)
  await createFromTemplate(page, 'quarterly', rt.name('Quarterly review'))
  await expect(page.getByTestId('aiws-canvas')).toBeVisible()
  const card = await showWish(page, 'wish-analysis')
  await threeSteps(rt, page, card, '季度经营分析')
  await fitAll(page)
  await rt.shot(page, '季度经营分析-第一次结果')

  // 改第一行的销售额：结果过期；再运行
  await fitAll(page)
  const sales = page.getByTestId('aiws-canvas-block-blk-sales')
  await sales.dblclick()
  await editCell(page.getByTestId('aiws-table-blk-sales'), 's-1', 'revenue', '238000')
  await waitSaved(page)
  await page.keyboard.press('Escape')
  const again = await showWish(page, 'wish-analysis')
  await expect(again.getByTestId('aiws-wish-tab-results')).toHaveAttribute('data-stale', 'true', { timeout: 60_000 })
  await again.getByTestId('aiws-wish-tab-results').click()
  await expect(again.getByTestId('aiws-wish-results-stale')).toBeVisible()
  await wishStage(again, 'run', 'run-button')
  await expect(again.getByTestId('aiws-wish-tab-results')).toHaveText(/[(（]2[)）]$/)
  await fitAll(page)
  await rt.shot(page, '季度经营分析-重新运行后')

  // 回退最近一次运行：结果回到第一次的样子
  const card2 = await showWish(page, 'wish-analysis')
  await card2.getByTestId('aiws-wish-tab-results').click()
  await card2.getByTestId('aiws-wish-rollback').click()
  // 运行以后又有人改过结果时，先问一句（「仍然回滚」）
  const confirm = page.getByTestId('aiws-wish-rollback-confirm-ok')
  if (await confirm.waitFor({ timeout: 5_000 }).then(() => true, () => false)) await confirm.click()
  await waitSaved(page, 120_000)
  await fitAll(page)
  await rt.shot(page, '季度经营分析-回退后')
  rt.review('看三张截图：第一次结果与表格数据对得上；改了 s-1 的销售额后重新运行，结果用了 238000；回退后结果回到第一次的样子')
})

// ---------------------------------------------------------------- WS-09 公开课

test('WS-09.1 公开课：听众用链接进来，跟着翻页；游客只能看；保存后回放有翻页', async ({ rt }) => {
  chromeOnly(rt, '公开课要多个浏览器窗口和自动播放')
  test.setTimeout(1_800_000)
  const pptx = rt.sample(WS_SAMPLES.pptx)
  const { page, context } = await freshWorkspace(rt, 'Open class')
  await createFirstCanvas(page, 'flow')
  await importOffice(rt, page, pptx, 'PPT')
  await expect(page.getByTestId('aiws-canvas')).toBeVisible()

  // 「播放 › 公开课」，建好以后在新窗口打开主讲台
  await page.getByTestId('aiws-collab-play').click()
  await page.getByTestId('aiws-start-show').getByTestId('aiws-start-kind-session').click()
  const create = page.getByTestId('aiws-session-create')
  await expect(create).toBeVisible()
  // 「允许未登录的访客作答和互动」保持不勾：游客只能看
  await expect(create.getByTestId('aiws-session-create-guests')).not.toBeChecked()
  const voice = create.getByTestId('aiws-session-create-voice')
  if (await voice.isChecked()) await voice.uncheck()
  const opened = context.waitForEvent('page')
  await create.getByTestId('aiws-session-create-go').click()
  const presenter = await opened
  const desk = presenter.getByTestId('aiws-session-presenter')
  await expect(desk).toBeVisible({ timeout: 60_000 })
  await presenter.getByTestId('aiws-session-start').click()
  await expect(desk).toHaveAttribute('data-state', 'live', { timeout: 60_000 })
  await presenter.getByTestId('aiws-session-open-links').click()
  await presenter.getByTestId('aiws-session-new-at').click()
  const invite = presenter.getByTestId('aiws-session-invite-at').first()
  await expect(invite).toHaveAttribute('data-link', /session=/, { timeout: 30_000 })
  const link = (await invite.getAttribute('data-link'))!
  await presenter.keyboard.press('Escape')
  await rt.shot(presenter, '主讲台')

  // 游客：没有账号，用链接进来，填名字
  const guest = await (await rt.newContext()).newPage()
  await guest.goto(link)
  await expect(guest.getByTestId('aiws-session-gate')).toBeVisible({ timeout: 60_000 })
  await guest.getByTestId('aiws-session-name').fill(`Guest${rt.tag.slice(-4)}`)
  await guest.getByTestId('aiws-session-join').click()
  const room = guest.getByTestId('aiws-session-audience')
  await expect(room).toBeVisible({ timeout: 60_000 })
  await expect(guest.getByTestId('aiws-session-watch-only')).toBeVisible()
  await expect(guest.getByTestId('aiws-session-voice-request')).toHaveCount(0)
  const stage = guest.getByTestId('aiws-session-stage')
  const counter = presenter.getByTestId('aiws-session-counter')

  // 翻页：主讲人下一页，听众跟着到同一页
  for (let i = 0; i < 2; i += 1) {
    const before = await stage.getAttribute('data-index')
    const started = Date.now()
    await presenter.getByTestId('aiws-session-next').click()
    await expect(stage).not.toHaveAttribute('data-index', before ?? '', { timeout: 15_000 })
    rt.timing('听众跟上翻页', Date.now() - started)
  }
  await rt.note('页码', `${await counter.textContent()} / 听众 ${await stage.getAttribute('data-index')}`)
  await rt.shot(guest, '游客跟着翻页')

  // 结束并保存，回放里有翻页
  presenter.once('dialog', (d) => void d.accept())
  await presenter.getByTestId('aiws-session-end').click()
  // 结束以后主讲台变成回放页，所有者在这里「保存」
  const save = presenter.getByTestId('aiws-session-save')
  await expect(save).toBeVisible({ timeout: 60_000 })
  await save.click()
  await expect(save).toHaveCount(0, { timeout: 120_000 })
  await rt.note('回放状态', (await presenter.getByTestId('aiws-session-replay-state').textContent()) ?? '')
  await rt.shot(presenter, '保存后')
  await expect(presenter.getByTestId('aiws-session-replay-scrub')).toBeVisible({ timeout: 60_000 })
  await expect(presenter.getByTestId('aiws-session-replay-step')).toBeVisible()
  await rt.shot(presenter, '回放')
  rt.review('回放：拖动进度条，画面按当时的顺序翻页（声音见 WS-09.2，人工）')
})
