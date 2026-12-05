/**
 * AI Workspace 的公共步骤（cases/ws.md），给 ws.spec.ts、冒烟第 6 步和用户旅程用。
 *
 * 每一步都是用户在界面上的操作：从桌面打开 AI Workspace、新建工作区、建第一张画布、加一段文字、关掉再打开。
 * 选择器用 data-testid 和 ARIA。界面语言跟账号的语言设置走，可能是英文也可能是中文，要按文字找的地方用 L() 两种都认。
 *
 * 位置的检查读画布上对象框的 left/top（世界坐标，就是画布上画出来的位置），不读服务端数据。
 */
import { expect, type Locator, type Page } from '@playwright/test'
import { openApp } from './rt.ts'

/** 样本文件（相对样本根目录，见 cases/ws.md 的“样本”一节）。换文件只改这里。 */
export const WS_SAMPLES = {
  /** S-MEDIA：一张横拍的 jpg 照片 */
  photo: 'S-MEDIA/image/landscape.jpg',
  /** S-MEDIA：一张带透明的 png */
  png: 'S-MEDIA/image/screenshot.png',
  /** S-DOC：文字版 PDF，10 页以内，英文，带图片和一张表格 */
  pdf: 'S-DOC/pdf/text-en.pdf',
  /** S-DOC：Word，带标题、正文、列表、一张表格和一张图片，英文 */
  docx: 'S-DOC/office/report-en.docx',
  /** S-DOC：PPT，5 页以上，带标题页、图片页和表格页 */
  pptx: 'S-DOC/office/slides-en.pptx',
  /** S-DOC：中文的同一份 PPT，打印时看中文（WS-04.2） */
  pptxCn: 'S-DOC/office/slides-cn.pptx',
  /** S-DOC：Excel，一个工作表，表头一行、20 行以上，有文本、数字、日期列 */
  xlsx: 'S-DOC/office/sales.xlsx',
  /** S-DOC：csv，UTF-8，表头一行、20 行以上 */
  csv: 'S-DOC/text/sales.csv',
  /** S-DOC：Markdown，带标题、列表、代码块和一张表格 */
  md: 'S-DOC/text/notes-en.md',
  /** S-DOC：一个真实的 .docx 截掉后半截（开头仍是 zip，内容不完整），导入应当失败 */
  brokenDocx: 'S-DOC/office/broken.docx',
} as const

/** 一个界面文字的几种语言写法，整段匹配。例如 L('Rename', '重命名')。 */
export function L(...names: string[]): RegExp {
  return new RegExp(`^\\s*(${names.map((n) => n.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|')})\\s*$`)
}

/** 手机视口（应用按 max-width: 768px 判断手机）。 */
export function isPhoneView(page: Page): boolean {
  return (page.viewportSize()?.width ?? 1440) <= 768
}

const appRoot = (page: Page) => page.getByTestId('aiws-list').or(page.getByTestId('aiws-workspace'))

/** 从桌面打开 AI Workspace：点桌面图标，没有图标时从“所有应用”里打开；桌面浏览器上把窗口最大化。停在工作区列表或上次打开的工作区。 */
export async function openWorkspaceApp(page: Page) {
  if (!(await appRoot(page).first().isVisible())) {
    const icon = page.getByTestId('desktop-app-aiworkspace')
    if (await icon.isVisible()) await icon.click()
    else await openApp(page, 'aiworkspace')
  }
  const win = page.getByTestId('window-aiworkspace')
  if (!isPhoneView(page) && (await win.isVisible())) {
    const maximize = win.getByRole('button', { name: L('Maximize', '最大化'), exact: true })
    if (await maximize.isVisible()) await maximize.click()
  }
  await expect(appRoot(page).first()).toBeVisible({ timeout: 60_000 })
}

/** 主菜单里依次点这些项（data-testid）。桌面上是左上角的主菜单；手机上是标题行的“更多”，第一项在“更多”里，其余在弹出的面板里。 */
export async function mainMenu(page: Page, ...testIds: string[]) {
  if (isPhoneView(page)) {
    const [first, ...rest] = testIds
    await page.getByTestId('mobile-app-header').getByTestId('mobile-header-more').tap()
    await page.locator(`[data-menu-source="app"][data-menu-id="${first.replace(/^aiws-menu-/, '')}"]`).tap()
    await expect(page.locator('[data-menu-source]')).toHaveCount(0)
    const sheet = page.getByTestId('aiws-main-menu-list')
    for (const id of rest) await sheet.getByTestId(id).tap()
    return
  }
  await page.getByTestId('aiws-main-menu').click()
  for (const id of testIds) {
    const item = page.getByTestId(id)
    if ((await item.getAttribute('aria-haspopup')) === 'menu') await item.hover()
    else await item.click()
  }
}

/** 没有未保存、待处理的修改：右下角状态里“未保存”“需要处理”都是 0，也不只是存在本设备上。 */
export async function waitSaved(page: Page, timeout = 30_000) {
  const summary = page.getByTestId('aiws-save-summary')
  await expect(summary).toHaveAttribute('data-unsaved', '0', { timeout })
  await expect(summary).toHaveAttribute('data-attention', '0', { timeout })
  await expect(summary).toHaveAttribute('data-local', '0', { timeout })
}

/** 等工作区打开并连上 Zone。返回它的 ID（页面上的 data-workspace-id，只用来认出是不是同一个工作区）。 */
export async function waitWorkspace(page: Page): Promise<string> {
  const ws = page.getByTestId('aiws-workspace')
  await expect(ws).toBeVisible({ timeout: 60_000 })
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 60_000 })
  return (await ws.getAttribute('data-workspace-id')) ?? ''
}

/** 回到工作区列表：打开着工作区时用主菜单「工作区 › 关闭工作区」关掉它；列表切到「全部」。 */
export async function toList(page: Page) {
  await openWorkspaceApp(page)
  if (await page.getByTestId('aiws-workspace').isVisible()) {
    await mainMenu(page, 'aiws-menu-workspace', 'aiws-back')
    await expect(page.getByTestId('aiws-leave-stay'), '关闭时问了“有修改会丢失”').toHaveCount(0)
  }
  const list = page.getByTestId('aiws-list')
  await expect(list).toBeVisible({ timeout: 30_000 })
  await expect(list).not.toHaveAttribute('data-state', 'loading', { timeout: 30_000 })
  if ((await list.getAttribute('data-state')) === 'ready') await list.getByTestId('aiws-home-tab-all').click()
}

/** 新建一个空白工作区并打开：列表上的「新建…」，填标题，「创建并打开」。返回工作区 ID。 */
export async function createWorkspace(page: Page, name: string): Promise<string> {
  await toList(page)
  await page.getByTestId('aiws-new').filter({ visible: true }).first().click()
  const dialog = page.getByTestId('aiws-new-dialog')
  await expect(dialog).toBeVisible()
  await dialog.getByTestId('aiws-new-tab-workspace').click()
  await dialog.getByLabel(L('Workspace title', '工作区标题')).fill(name)
  await dialog.getByTestId('aiws-create').click()
  return waitWorkspace(page)
}

/** 从模板新建工作区：列表的「全部」页第一张卡片上的「从模板新建」，选模板，填名称，「从模板创建工作区」。 */
export async function createFromTemplate(page: Page, template: 'sample' | 'quarterly' | 'film' | 'longread', name: string): Promise<string> {
  await toList(page)
  await page.getByTestId('aiws-new-template').click()
  const dialog = page.getByTestId('aiws-new-dialog')
  await dialog.getByTestId(`aiws-template-${template}`).click()
  await dialog.getByTestId('aiws-template-workspace-title').fill(name)
  await dialog.getByTestId('aiws-create-template').click()
  const id = await waitWorkspace(page)
  await waitSaved(page, 60_000)
  return id
}

/**
 * 打开一个工作区。刷新后 AI Workspace 会自动回到上次打开的工作区：已经是它（按 ID 认）就不再操作；
 * 否则回到列表，点名字对应的卡片。
 */
export async function openWorkspace(page: Page, name: string, id?: string): Promise<string> {
  await openWorkspaceApp(page)
  const ws = page.getByTestId('aiws-workspace')
  if (id && (await ws.isVisible()) && (await ws.getAttribute('data-workspace-id')) === id) return waitWorkspace(page)
  await toList(page)
  const card = page.getByTestId('aiws-workspace-card').filter({ hasText: name })
  await expect(card).toHaveCount(1, { timeout: 30_000 })
  await card.getByTestId('aiws-open').click()
  return waitWorkspace(page)
}

/**
 * 在没有画布的工作区里建第一张画布。桌面上点空白处的「新建自由画布」或「新建流式页」；
 * 手机上不能新建自由画布（界面这样说明），从标题行的列表按钮打开画布列表，点「新建流式页」。
 */
export async function createFirstCanvas(page: Page, layout: 'free' | 'flow') {
  if (isPhoneView(page)) {
    await page.getByTestId('mobile-app-header').getByTestId('mobile-header-list').tap()
    await page.getByTestId('aiws-surface-list').getByTestId('aiws-surface-new').tap()
    await expect(page.getByTestId('aiws-new-free')).toBeDisabled()
    await expect(page.getByTestId('aiws-new-flow')).toBeChecked()
    await page.getByTestId('aiws-surface-create').tap()
  } else {
    await expect(page.getByTestId('aiws-no-surface')).toBeVisible()
    await page.getByTestId(layout === 'free' ? 'aiws-create-first-surface' : 'aiws-create-first-flow').click()
  }
  if (layout === 'flow' || isPhoneView(page)) await expect(page.getByTestId('aiws-flow')).toBeVisible({ timeout: 30_000 })
  else await expect(page.getByTestId('aiws-canvas')).toBeVisible({ timeout: 30_000 })
  await waitSaved(page)
}

/** 画布上的一个屏幕点：按画布可见区域的比例取，避开四周浮动的工具栏。 */
export async function canvasPoint(page: Page, fx = 0.45, fy = 0.4): Promise<{ x: number; y: number }> {
  const box = await page.getByTestId('aiws-canvas').boundingBox()
  if (!box) throw new Error('画布不在屏幕上')
  return { x: Math.round(box.x + box.width * fx), y: Math.round(box.y + box.height * fy) }
}

/** 自由画布上，先选好要放的对象（工具栏按钮），再在 at 处点一下放下。 */
export async function placeAt(page: Page, at: { x: number; y: number }) {
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-tool', 'place')
  await page.mouse.move(at.x - 10, at.y - 10)
  await page.mouse.move(at.x, at.y)
  await page.mouse.click(at.x, at.y)
}

/** 自由画布上的对象框（不含连接线）。 */
export function canvasBlocks(page: Page): Locator {
  return page.locator('[data-testid^="aiws-canvas-block-"][data-block-id]')
}

/** 流式页上第一层的对象（文字、表格、图片、控件、分组），按页面上从上到下的顺序。 */
export function flowBlocks(page: Page): Locator {
  return page.locator('[data-testid="aiws-flow"] > [data-cell-id]')
}

/** 流式页上各对象的 ID，按页面顺序（只用来比较顺序有没有变）。 */
export async function flowOrder(page: Page): Promise<string[]> {
  return flowBlocks(page).evaluateAll((els) => els.map((el) => el.getAttribute('data-cell-id') ?? ''))
}

/** 桌面上点，手机上用手指点。 */
export async function press(page: Page, target: Locator) {
  if (isPhoneView(page)) await target.tap()
  else await target.click()
}

/**
 * 流式页上在 beforeId 这个对象的上方插入：鼠标移到它上面（手机上先点进它），点左边的「＋」，在菜单里选 type
 * （richtext、table、todo、mindmap、asset……）。asset 还要在系统文件选择框里选 file。返回新对象的 ID。
 */
export async function flowInsertAbove(page: Page, beforeId: string, type: string, options: { file?: string } = {}): Promise<string> {
  const before = await flowOrder(page)
  const frame = flowBlocks(page).and(page.locator(`[data-cell-id="${beforeId}"]`))
  if (isPhoneView(page)) await frame.tap()
  else await frame.hover()
  await press(page, page.getByTestId(`aiws-flow-plus-${beforeId}`))
  await press(page, page.getByTestId('aiws-flow-add-menu').getByTestId(`aiws-flow-add-${type}`))
  if (options.file) await chooseFromDevice(page, options.file)
  await expect.poll(async () => (await flowOrder(page)).length, { timeout: 120_000 }).toBe(before.length + 1)
  const added = (await flowOrder(page)).find((id) => !before.includes(id)) ?? ''
  await page.keyboard.press('Escape')
  await waitSaved(page, 60_000)
  return added
}

/**
 * 流式页上一个对象左边「⋮⋮」打开的对象菜单里的一项：up 上移、down 下移、delete 删除、lock 锁定、unlock 解锁、expand 展开。
 * 菜单项多时“排列”收在子菜单里，先打开它。
 */
export async function flowBlockMenu(page: Page, id: string, item: 'up' | 'down' | 'delete' | 'lock' | 'unlock' | 'expand') {
  const testId = { up: `aiws-up-${id}`, down: `aiws-down-${id}`, delete: `aiws-delete-block-${id}`, lock: 'aiws-menu-lock', unlock: 'aiws-menu-unlock', expand: 'aiws-menu-expand' }[item]
  const frame = flowBlocks(page).and(page.locator(`[data-cell-id="${id}"]`))
  if (!isPhoneView(page)) await frame.hover()
  await press(page, page.getByTestId(`aiws-flow-handle-${id}`))
  const menu = page.getByTestId('aiws-flow-block-menu')
  await expect(menu).toBeVisible()
  const target = menu.getByTestId(testId)
  const arrange = menu.getByTestId('aiws-menu-group-arrange')
  if (!(await target.isVisible()) && (await arrange.isVisible())) await press(page, arrange)
  await press(page, target)
}

/** 打开流式页对象的菜单，看里面有没有这一项（例如锁定以后菜单里是「解锁」）。看完关掉菜单。 */
export async function flowMenuHas(page: Page, id: string, testId: string): Promise<boolean> {
  const frame = flowBlocks(page).and(page.locator(`[data-cell-id="${id}"]`))
  if (!isPhoneView(page)) await frame.hover()
  await press(page, page.getByTestId(`aiws-flow-handle-${id}`))
  const menu = page.getByTestId('aiws-flow-block-menu')
  await expect(menu).toBeVisible()
  const arrange = menu.getByTestId('aiws-menu-group-arrange')
  if (!(await menu.getByTestId(testId).isVisible()) && (await arrange.isVisible())) await press(page, arrange)
  const has = await menu.getByTestId(testId).isVisible()
  await page.keyboard.press('Escape')
  await expect(menu).toHaveCount(0)
  return has
}

/**
 * 加一段文字，写几行。自由画布：对象工具栏的「富文本」，在 at（默认画布中间偏左上）点一下放下，直接输入；
 * 流式页：点页面最下方「继续写」，直接输入。写完退出编辑，等保存。返回这段文字所在的对象框。
 */
export async function addText(page: Page, lines: string[], at?: { x: number; y: number }): Promise<Locator> {
  const flow = page.getByTestId('aiws-flow')
  let block: Locator
  if (await flow.isVisible()) {
    await press(page, page.getByTestId('aiws-flow-continue'))
    await typeLines(page, lines)
    block = flowBlocks(page).filter({ hasText: lines[0] })
  } else {
    await page.getByTestId('aiws-tool-insert-richtext').click()
    await placeAt(page, at ?? (await canvasPoint(page)))
    await expect(page.locator('[data-testid^="aiws-richtext-"][contenteditable="true"]:focus')).toHaveCount(1, { timeout: 15_000 })
    await typeLines(page, lines)
    await page.keyboard.press('Escape')
    block = canvasBlocks(page).filter({ hasText: lines[0] })
  }
  await expect(block).toHaveCount(1)
  for (const line of lines) await expect(block).toContainText(line)
  await waitSaved(page)
  return block
}

async function typeLines(page: Page, lines: string[]) {
  for (const [i, line] of lines.entries()) {
    if (i > 0) await page.keyboard.press('Enter')
    await page.keyboard.insertText(line)
  }
}

/** 自由画布上对象框的位置和大小（世界坐标，画布上画出来的位置，和缩放、平移无关）。 */
export async function blockRect(block: Locator): Promise<{ x: number; y: number; w: number; h: number }> {
  return block.evaluate((el) => {
    const s = (el as HTMLElement).style
    return { x: parseFloat(s.left), y: parseFloat(s.top), w: parseFloat(s.width), h: parseFloat(s.height) }
  })
}

/** 右上角缩放菜单里的「适应全部」：所有对象都进入视野。只改视角，不改文档。 */
export async function fitAll(page: Page) {
  await page.getByTestId('aiws-zoom-menu').click()
  await page.getByTestId('aiws-fit-all').click()
}

/** 撤销一步：桌面上点对象工具栏的「撤销」；手机上在标题行“更多”里点「撤销」。 */
export async function undo(page: Page) {
  if (isPhoneView(page)) await mainMenu(page, 'aiws-menu-undo')
  else await page.getByTestId('aiws-undo').click()
}

/** 重做一步，入口同撤销。 */
export async function redo(page: Page) {
  if (isPhoneView(page)) await mainMenu(page, 'aiws-menu-redo')
  else await page.getByTestId('aiws-redo').click()
}

/** 在画布列表（左上角画布名旁的切换按钮；手机上是标题行的列表按钮）里打开。返回列表。 */
export async function openCanvasList(page: Page): Promise<Locator> {
  if (isPhoneView(page)) await page.getByTestId('mobile-app-header').getByTestId('mobile-header-list').tap()
  else await page.getByTestId('aiws-surface-switch').click()
  const list = page.getByTestId('aiws-surface-list')
  await expect(list).toBeVisible()
  return list
}

/** 系统文件选择框里点「从本设备选择」，再在浏览器的选择框里选这些文件。 */
export async function chooseFromDevice(page: Page, files: string | string[]) {
  // 桌面窗口里选择框在本页；工作区自己的页面上它在一个 iframe 里（框架定位器不能和普通定位器用 or 合并）
  const inPage = page.getByTestId('select-dialog')
  const framed = page.frameLocator('[data-buckyos-sysdlg="select"] iframe').getByTestId('select-dialog')
  await expect.poll(async () => (await inPage.isVisible()) || (await framed.isVisible()), { timeout: 30_000 }).toBe(true)
  const dialog = (await inPage.isVisible()) ? inPage : framed
  const chooser = page.waitForEvent('filechooser')
  await dialog.getByTestId('select-local').click()
  await (await chooser).setFiles(files)
}

/** 最新的一条提示（右下角状态区上方，就地显示）。 */
export function notices(page: Page): Locator {
  return page.getByTestId('aiws-notice')
}

/** 右上角缩放菜单里的缩放档（25、50、75、100、150、200）。 */
export async function setZoom(page: Page, percent: 25 | 50 | 75 | 100 | 150 | 200) {
  await page.getByTestId('aiws-zoom-menu').click()
  await page.getByTestId(`aiws-zoom-${percent}`).click()
  await page.keyboard.press('Escape')
}

/** 对象框的 ID（页面上的 data-block-id / data-cell-id，只用来认出同一个对象）。 */
export async function idOf(block: Locator): Promise<string> {
  return (await block.getAttribute('data-block-id')) ?? (await block.getAttribute('data-cell-id')) ?? ''
}

/** 按住对象中间拖动 (dx, dy) 个屏幕像素。 */
export async function dragBy(page: Page, target: Locator, dx: number, dy: number) {
  const box = await target.boundingBox()
  if (!box) throw new Error('要拖的对象不在屏幕上')
  const x = box.x + box.width / 2
  const y = box.y + box.height / 2
  await page.mouse.move(x, y)
  await page.mouse.down()
  await page.mouse.move(x + dx / 2, y + dy / 2, { steps: 5 })
  await page.mouse.move(x + dx, y + dy, { steps: 5 })
  await page.mouse.up()
}

/** 主菜单「插入 › 从文件导入 › …」，再在系统文件选择框里从本设备选文件。kind：pdf、office、table、drawio。 */
export async function importFromMenu(page: Page, kind: 'pdf' | 'office' | 'table' | 'drawio', file: string) {
  await mainMenu(page, 'aiws-menu-insert', 'aiws-menu-import-file', `aiws-menu-import-${kind}`)
  await chooseFromDevice(page, file)
}

/** 右上角「分享」面板里的访问链接（工作区自己的地址；它本身不授予任何权限）。 */
export async function shareLink(page: Page): Promise<string> {
  await page.getByTestId('aiws-share').click()
  const link = page.getByTestId('aiws-share-link')
  await expect(link).toHaveValue(/^https:\/\/aiws-/)
  const value = await link.inputValue()
  await page.getByTestId('aiws-share-close').click()
  return value
}

/**
 * 给一个人整个工作区的角色：主菜单「协作 › 成员与权限…」，「规则」页「添加规则」，选人（列表里没有时选「其他人」并输入 ID 或 DID），
 * 资源填 /，点快捷选择（reader 阅读者、commenter 评论者、editor 编辑者），「保存」。回到画布。
 */
export async function grantRole(page: Page, subject: string, preset: 'reader' | 'commenter' | 'editor') {
  await mainMenu(page, 'aiws-menu-collab', 'aiws-menu-members')
  const perms = page.getByTestId('aiws-permissions')
  await expect(perms).toBeVisible({ timeout: 30_000 })
  await perms.getByTestId('aiws-perm-tab-rules').click()
  await perms.getByTestId('aiws-perm-rule-add').click()
  const editor = page.getByTestId('aiws-perm-rule-editor')
  const who = editor.getByTestId('aiws-perm-subject')
  if (await who.locator(`option[value="${subject}"]`).count()) await who.selectOption(subject)
  else {
    await who.selectOption('__other')
    await editor.getByTestId('aiws-perm-subject-input').fill(subject)
  }
  await editor.getByTestId('aiws-perm-path').fill('/')
  await expect(editor.getByTestId('aiws-perm-path-check')).toHaveAttribute('data-state', 'ok')
  await editor.getByTestId(`aiws-perm-preset-${preset}`).click()
  await editor.getByTestId('aiws-perm-rule-save').click()
  await expect(page.locator(`[data-testid="aiws-perm-rule"][data-subject="${subject}"][data-resource="/"]`)).toBeVisible({ timeout: 30_000 })
  await page.getByTestId('aiws-top-canvas').click()
  await expect(page.getByTestId('aiws-canvas-view')).toBeVisible()
}

/** 在已登录的浏览器里打开别人发来的工作区链接；等到工作区、无权限的提示或登录页三者之一出现。 */
export async function openLink(page: Page, link: string): Promise<'workspace' | 'denied' | 'login'> {
  await page.goto(link)
  const workspace = page.getByTestId('aiws-workspace')
  const denied = page.getByTestId('aiws-open-error')
  const login = page.getByLabel('Username', { exact: true })
  await expect(workspace.or(denied).or(login).first()).toBeVisible({ timeout: 60_000 })
  if (await workspace.isVisible()) {
    await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 60_000 })
    return 'workspace'
  }
  return (await denied.isVisible()) ? 'denied' : 'login'
}

/** 自由画布上选中对象以后，对象上方工具条里的一项（group 组合、lock 锁定、unlock 解锁……）；放不下的在「⋯」里，排列类的再收在「排列」里。 */
export async function blockAction(page: Page, id: string) {
  const bar = page.getByTestId('aiws-near-toolbar')
  await expect(bar).toBeVisible()
  const direct = bar.getByTestId(`aiws-near-${id}`)
  if (await direct.isVisible()) {
    await direct.click()
    return
  }
  await bar.getByTestId('aiws-near-more').click()
  const item = page.getByTestId(`aiws-near-${id}`).or(page.getByTestId(`aiws-menu-${id}`)).first()
  if (!(await item.isVisible())) await page.getByTestId('aiws-near-group-arrange').or(page.getByTestId('aiws-menu-group-arrange')).first().click()
  await item.click()
}

/** 自由画布上全部对象框的位置、大小、类型和是否锁定（先「适应全部」，按 ID 排序）。用来比较关掉再打开前后是否一样。 */
export async function freeSnapshot(page: Page) {
  await fitAll(page)
  return canvasBlocks(page).evaluateAll((els) => els.map((el) => {
    const e = el as HTMLElement
    return {
      id: e.dataset.blockId ?? '',
      view: e.classList.contains('is-group') ? 'group' : e.dataset.view ?? '',
      locked: e.dataset.locked === 'true',
      x: parseFloat(e.style.left), y: parseFloat(e.style.top), w: parseFloat(e.style.width), h: parseFloat(e.style.height),
    }
  }).sort((a, b) => a.id.localeCompare(b.id)))
}

/** 表格里的一格：点一下进入编辑，填 value，回车提交，等它退出编辑（数字、金额列显示时会带格式，内容由调用方检查）。 */
export async function editCell(table: Locator, recordId: string, fieldId: string, value: string) {
  const cell = table.getByTestId(`aiws-cell-${recordId}-${fieldId}`)
  await cell.getByRole('button').first().click()
  const input = cell.locator('input, textarea').first()
  await input.fill(value)
  await input.press('Enter')
  await expect(cell.locator('input, textarea')).toHaveCount(0)
  return cell
}

/** 表格当前显示的内容：每行一个数组，按列的顺序（网格布局）。 */
export async function gridValues(table: Locator): Promise<string[][]> {
  return table.getByTestId('aiws-row').evaluateAll((rows) => rows.map((row) =>
    Array.from(row.querySelectorAll('[role="gridcell"][data-field-id]')).map((cell) => (cell.textContent ?? '').trim())))
}

/**
 * 用 session 这个已登录 Zone 的浏览器打开一个工作区链接。工作区在自己的地址上，第一次打开会经过 Zone 的登录页：
 * 出现登录页就用这个账号登录。返回看到的是工作区、无权限的提示还是登录页（登录失败时）。
 */
export async function openLinkAs(page: Page, link: string, account: { user: string; password: string }): Promise<'workspace' | 'denied' | 'login'> {
  let seen = await openLink(page, link)
  if (seen === 'login') {
    await page.getByLabel('Username', { exact: true }).fill(account.user)
    await page.getByLabel('Password', { exact: true }).fill(account.password)
    await page.getByRole('button', { name: 'Sign In', exact: true }).click()
    const workspace = page.getByTestId('aiws-workspace')
    const denied = page.getByTestId('aiws-open-error')
    await expect(workspace.or(denied).first()).toBeVisible({ timeout: 60_000 })
    seen = (await workspace.isVisible()) ? 'workspace' : 'denied'
    if (seen === 'workspace') await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 60_000 })
  }
  return seen
}

/**
 * 许愿格的一步：点卡片下方的下一步（或卡片右上角的「运行」），等这一步跑完。
 * 进度看卡片的 data-running（正在跑的阶段）和各阶段之间的箭头；失败时抛出卡片上写的原因。
 */
export async function wishStage(card: Locator, stage: 'analyze' | 'code' | 'run', by: 'next' | 'run-button', timeout = 1_800_000) {
  const results = card.getByTestId('aiws-wish-tab-results')
  const before = { tab: await card.getAttribute('data-tab'), results: await results.textContent() }
  if (by === 'run-button') {
    await expect(card.getByTestId('aiws-wish-run')).toHaveAttribute('data-state', 'ready', { timeout: 60_000 })
    await card.getByTestId('aiws-wish-run').click()
  } else {
    const next = card.getByTestId('aiws-wish-next')
    await expect(next).toHaveAttribute('data-action', stage === 'code' ? /^(code|repair)$/ : stage, { timeout: 60_000 })
    await expect(next).toBeEnabled({ timeout: 60_000 })
    await next.click()
  }
  // 很快跑完的一步（只运行已有的宏）可能看不到“正在运行”：卡片换到下一页或结果数变了也算开始过
  await expect.poll(async () => (await card.getAttribute('data-running')) === stage || (await card.getAttribute('data-tab')) !== before.tab
    || (await results.textContent()) !== before.results, { timeout: 60_000 }).toBe(true)
  await expect(card).toHaveAttribute('data-running', '', { timeout })
  const status = card.getByTestId('aiws-wish-status')
  if ((await status.getAttribute('data-kind')) === 'failed') throw new Error(`许愿格的 ${stage} 步失败：${await status.textContent()}`)
  await expect(card.getByTestId(`aiws-wish-step-${stage}`)).toHaveAttribute('data-state', 'done')
}
