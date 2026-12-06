/**
 * Files、Preview、分享、发布和挂载的用户动作，给 FILE 用例和冒烟第 3 步共用。
 *
 * 全部通过界面操作：从“所有应用”打开 Files，用工具栏、右键菜单（手机上是每行的「更多操作」）和系统对话框。
 * 选择器跟随已经在真实 Zone 上验证过的 DV（src/frame/desktop/tests/dv/share.spec.ts、preview-*.spec.ts）
 * 和 Files 的界面测试（tests/e2e/pages/filebrowser.*.spec.ts）。界面语言是 en-US（rt.newContext 固定了 locale）。
 *
 * 手机视口上能用的：openFiles、newFolder、openFolder、uploadFiles、waitTransfer、downloadFile、itemMenu、
 * openInPreview 和预览相关的检查。其余（路径框、上传文件夹、全选计数、复制移动、权限、挂载）只在桌面浏览器上用。
 */
import { randomBytes } from 'node:crypto'
import { closeSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync, writeSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, dirname, join, relative } from 'node:path'
import { expect, type Locator, type Page } from '@playwright/test'
import { accountOf, runDir, runEnv, zoneKey, type Role } from './env.ts'
import { openApp, sha256File, type Rt, type Session } from './rt.ts'

/** S-DOC 里带密码的 PDF、压缩包的密码（样本清单里写的同一个） */
export const SAMPLE_PASSWORD = 'buckyos'

/** 挂载用例的被测目标，按 Zone 写在 release.env.json 的 extra.files.<Zone> 里（格式见 cases/file.md） */
export interface FilesExtra {
  deviceFolder?: { url: string; probe: string }
  smb?: { url: string; user?: string; password?: string; probe: string }
}

export function filesExtra(zone: string): FilesExtra {
  return ((runEnv.extra ?? {}) as { files?: Record<string, FilesExtra> }).files?.[zone] ?? {}
}

const re = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')

/* ── 视口和窗口 ─────────────────────────────────────────────────── */

export function isPhoneView(page: Page): boolean {
  return (page.viewportSize()?.width ?? 1440) <= 768
}

/** 只在桌面浏览器上执行的用例，在手机视口上记为 NOT_RUN */
export function needDesktop(rt: Rt, page: Page, what: string) {
  if (isPhoneView(page)) rt.notRun(`${what}只在桌面浏览器上执行`)
}

/** Files 的内容区（列表、键盘焦点） */
export function files(page: Page): Locator {
  return page.getByTestId('filebrowser').first()
}

/** Files 的窗口：桌面上是窗口，手机上应用占满屏幕 */
export function filesWindow(page: Page): Locator {
  return isPhoneView(page) ? page.locator('body') : page.getByTestId('window-files')
}

/** 从“所有应用”打开 Files，等列表出来。新开的 Files 停在「我的文件」。 */
export async function openFiles(page: Page): Promise<Locator> {
  if (!(await files(page).isVisible().catch(() => false))) await openApp(page, 'files')
  await expect(files(page)).toBeVisible({ timeout: 60_000 })
  await waitList(page)
  return files(page)
}

/** 关掉 Files 窗口（桌面）。 */
export async function closeFiles(page: Page) {
  await page.getByTestId('window-drag-files').getByRole('button', { name: 'Close', exact: true }).click()
  await expect(page.getByTestId('window-files')).toHaveCount(0)
}

/** 等当前文件夹列出来（或者出错，例如没有权限）。 */
export async function waitList(page: Page, timeout = 60_000) {
  if (isPhoneView(page)) {
    await expect(files(page).locator('[data-item-key]').or(page.getByTestId('files-fab')).or(files(page).getByRole('alert')).first()).toBeVisible({ timeout })
    return
  }
  await expect(files(page).locator('[data-pane="left"]')).toHaveAttribute('data-list-status', /^(ready|error)$/, { timeout })
}

/** 当前位置，例如 /home/alice/rtp-x（桌面） */
export async function currentPath(page: Page): Promise<string> {
  const url = (await files(page).locator('[data-pane="left"]').getAttribute('data-location')) ?? ''
  return url.replace(/^dfs:\/\//, '')
}

/** 回到「我的文件」，返回它在 Zone 里的路径（例如 /home/alice）。桌面。 */
export async function myFiles(page: Page): Promise<string> {
  const win = filesWindow(page)
  const place = win.getByRole('button', { name: 'My files', exact: true }).first()
  if (!(await place.isVisible().catch(() => false))) await win.getByRole('button', { name: 'Places', exact: true }).first().click()
  await place.click()
  await waitList(page)
  return currentPath(page)
}

/** 在路径框里输入一个 Zone 路径并打开（Ctrl+L，和用户一样）。桌面。 */
export async function gotoPath(page: Page, path: string) {
  await files(page).focus()
  await page.keyboard.press('Control+l')
  const input = filesWindow(page).getByRole('textbox', { name: 'Path', exact: true })
  await input.fill(path)
  await input.press('Enter')
  await expect(files(page).locator('[data-pane="left"]')).toHaveAttribute('data-location', `dfs://${path}`)
  await waitList(page)
}

/** 当前文件夹列出时的错误提示（例如 You do not have access to this item），没有错误时是 null。 */
export async function listError(page: Page): Promise<string | null> {
  if ((await files(page).locator('[data-pane="left"]').getAttribute('data-list-status')) !== 'error') return null
  return ((await files(page).locator('[data-pane="left"]').innerText()) || 'error').trim()
}

/* ── 列表里的一项 ───────────────────────────────────────────────── */

/** 列表里名为 name 的一项：桌面上是名称列（aria-label 就是文件名），手机上是整行。 */
export function row(page: Page, name: string): Locator {
  if (isPhoneView(page)) return files(page).locator('[data-item-key]').filter({ has: page.getByText(name, { exact: true }) })
  return files(page).getByRole('cell', { name, exact: true })
}

/**
 * 对一项打开菜单（桌面右键，手机点「更多操作」），再依次点菜单项；子菜单写成 ('Open with', 'Preview')。
 */
export async function itemMenu(page: Page, name: string, ...labels: (string | RegExp)[]) {
  const target = row(page, name)
  await expect(target).toBeVisible({ timeout: 60_000 })
  if (isPhoneView(page)) {
    await target.getByRole('button', { name: 'More actions', exact: true }).click()
    for (const label of labels) await page.getByRole('button', typeof label === 'string' ? { name: label, exact: true } : { name: label }).last().click()
    return
  }
  await target.click({ button: 'right' })
  for (const label of labels) await page.getByRole('menuitem', typeof label === 'string' ? { name: label, exact: true } : { name: label }).last().click()
}

/** 右键菜单里某一项的状态（桌面），看完按 Esc 关掉菜单。 */
export async function menuItemEnabled(page: Page, name: string, label: string | RegExp): Promise<boolean | null> {
  await row(page, name).click({ button: 'right' })
  const item = page.getByRole('menuitem', typeof label === 'string' ? { name: label, exact: true } : { name: label }).last()
  const state = (await item.count()) ? await item.isEnabled() : null
  await page.keyboard.press('Escape')
  return state
}

/** 勾选几项（桌面列表的复选框） */
export async function selectItems(page: Page, names: string[]) {
  for (const name of names) await files(page).getByRole('checkbox', { name: `Select ${name}`, exact: true }).check()
}

/** 打开文件夹（桌面双击，手机点一下） */
export async function openFolder(page: Page, name: string) {
  const target = row(page, name)
  await expect(target).toBeVisible({ timeout: 60_000 })
  if (isPhoneView(page)) await target.click()
  else {
    await target.dblclick()
    await expect(files(page).locator('[data-pane="left"]')).toHaveAttribute('data-location', new RegExp(`/${re(name)}$`))
  }
  await waitList(page)
}

/** 在当前文件夹里新建文件夹 */
export async function newFolder(page: Page, name: string) {
  if (isPhoneView(page)) {
    await page.getByTestId('files-fab').click()
    await page.getByTestId('files-add-folder').click()
  } else {
    await filesWindow(page).getByRole('button', { name: 'New', exact: true }).click()
    await page.getByRole('menuitem', { name: 'New folder', exact: true }).click()
  }
  const dialog = page.getByTestId('name-prompt-dialog')
  await dialog.getByRole('textbox').fill(name)
  await dialog.getByRole('button', { name: 'Create', exact: true }).click()
  await expect(row(page, name)).toBeVisible({ timeout: 60_000 })
}

/** 改名（右键「Rename…」） */
export async function renameItem(page: Page, name: string, to: string) {
  await itemMenu(page, name, 'Rename…')
  const dialog = page.getByTestId('name-prompt-dialog')
  await dialog.getByRole('textbox').fill(to)
  await dialog.getByRole('button', { name: 'Rename', exact: true }).click()
  await expect(row(page, to)).toBeVisible({ timeout: 60_000 })
}

/** 在「我的文件」下新建一个带用例标记的文件夹并进入，返回它的 Zone 路径（手机上不知道路径，返回名字）。 */
export async function newTestFolder(rt: Rt, page: Page, base: string): Promise<string> {
  const name = rt.name(base)
  const home = isPhoneView(page) ? '' : await myFiles(page)
  await newFolder(page, name)
  await openFolder(page, name)
  return isPhoneView(page) ? name : `${home}/${name}`
}

/* ── 上传 ───────────────────────────────────────────────────────── */

/** 工具栏的「Upload」。空文件夹中间还有一个同名按钮，所以限定在工具栏里找 */
export function uploadButton(page: Page): Locator {
  return filesWindow(page).getByTestId('files-toolbar').getByRole('button', { name: 'Upload', exact: true })
}

/** 上传本地文件到当前文件夹（桌面「Upload → Upload files」，手机「+ → Files」） */
export async function uploadFiles(page: Page, paths: string[]) {
  const chooser = page.waitForEvent('filechooser')
  if (isPhoneView(page)) {
    await page.getByTestId('files-fab').click()
    await page.getByTestId('files-add-files').click()
  } else {
    await uploadButton(page).click()
    await page.getByRole('menuitem', { name: 'Upload files', exact: true }).click()
  }
  await (await chooser).setFiles(paths)
}

/** 上传本地文件夹到当前文件夹（桌面「Upload → Upload folder」） */
export async function uploadFolder(page: Page, dir: string) {
  const chooser = page.waitForEvent('filechooser')
  await uploadButton(page).click()
  await page.getByRole('menuitem', { name: 'Upload folder', exact: true }).click()
  await (await chooser).setFiles(dir)
}

/** 传输面板里名为 name 的任务（文件夹上传是一个任务，名字是文件夹名） */
export function transferRow(page: Page, name: string): Locator {
  return page.getByTestId('transfers-panel').locator('div[data-testid^="transfer-"]').filter({ has: page.getByText(name, { exact: true }) })
}

/** 等一个上传任务结束；不是成功就抛出，带上任务行的文字。 */
export async function waitTransfer(page: Page, name: string, timeout = 30 * 60_000): Promise<number> {
  const started = Date.now()
  const task = transferRow(page, name).last()
  await expect(task).toBeVisible({ timeout: 60_000 })
  await expect.poll(async () => (await task.getAttribute('data-testid')) ?? '', { timeout, intervals: [1000] }).toMatch(/^transfer-(success|error|cancelled|skipped)$/)
  const state = await task.getAttribute('data-testid')
  if (state !== 'transfer-success') throw new Error(`上传 ${name} 没有成功（${state}）：${(await task.innerText()).replace(/\s+/g, ' ')}`)
  return Date.now() - started
}

/** 上传中能看到的进度：任务行的“已传 / 总量”，或状态栏的“Transferring … %” */
export async function transferProgressText(page: Page, name: string): Promise<string | null> {
  const task = transferRow(page, name).last()
  const text = (await task.innerText().catch(() => '')).replace(/\s+/g, ' ')
  const status = isPhoneView(page) ? '' : (await page.getByTestId('copy-tasks').innerText().catch(() => '')).trim()
  return /\d.*\/.*\d/.test(text) || /%/.test(status) ? `${text} | ${status}` : null
}

/* ── 下载 ───────────────────────────────────────────────────────── */

export interface Downloaded {
  /** 浏览器拿到的文件名 */
  name: string
  sha256: string
  size: number
  /** 浏览器下载用的地址（Files 的下载链接），检查权限时在别的上下文里再打开 */
  url: string
  /** 从点「Download」到文件下完 */
  ms: number
  /** keep 时留作证据的路径 */
  file?: string
}

/** 从菜单下载一项（桌面右键、手机「更多操作」里的 Download），算出 sha256；keep 时把文件留作证据。 */
export async function downloadFile(rt: Rt, page: Page, name: string, options: { keep?: boolean; timeout?: number } = {}): Promise<Downloaded> {
  const pending = page.waitForEvent('download', { timeout: options.timeout ?? 30 * 60_000 })
  const started = Date.now()
  await itemMenu(page, name, 'Download')
  return finishDownload(rt, await pending, started, options.keep)
}

async function finishDownload(rt: Rt, download: import('@playwright/test').Download, started: number, keep?: boolean): Promise<Downloaded> {
  const path = await download.path()
  const ms = Date.now() - started
  const failure = await download.failure()
  if (failure) throw new Error(`下载 ${download.suggestedFilename()} 失败：${failure}`)
  const result: Downloaded = { name: download.suggestedFilename(), sha256: await sha256File(path), size: statSync(path).size, url: download.url(), ms }
  if (keep) {
    result.file = rt.info.outputPath(`download-${result.name}`)
    await download.saveAs(result.file)
    await rt.evidence(`下载到的 ${result.name}`, result.file)
  }
  await download.delete()
  return result
}

/** 在没有登录的浏览器上下文里打开一个地址，返回状态码和内容（等于把链接发给一个没登录的人）。 */
export async function fetchAnonymously(rt: Rt, url: string): Promise<{ status: number; body: Buffer }> {
  const context = await rt.newContext()
  const response = await context.request.get(url, { maxRedirects: 5 })
  return { status: response.status(), body: await response.body() }
}

/** 已登录的用户在自己的浏览器里再打开一次某个下载地址（检查授权是否还有效） */
export async function fetchAs(session: Session, url: string): Promise<number> {
  return (await session.context.request.get(url, { maxRedirects: 5 })).status()
}

/* ── 本地样本的副本 ─────────────────────────────────────────────── */

/**
 * 样本的一份内容不同的副本：每个文件的开头、中间、结尾各改 32 字节。
 * Zone 会按内容去重（已有的内容不再传），测上传和速度要用副本，否则测到的不是真实传输。
 */
export function uniqueCopy(src: string, tag: string): string {
  const dst = join(mkdtempSync(join(tmpdir(), 'rtp-file-')), basename(src))
  const mark = (file: string) => {
    const size = statSync(file).size
    if (size === 0) return
    const bytes = Buffer.from(`${tag}-${randomBytes(16).toString('hex')}`.padEnd(32, '-').slice(0, 32))
    const fd = openSync(file, 'r+')
    try {
      for (const at of new Set([0, Math.floor(size / 2), Math.max(0, size - bytes.length)])) writeSync(fd, bytes, 0, Math.min(bytes.length, size - at), at)
    } finally {
      closeSync(fd)
    }
  }
  const copy = (from: string, to: string) => {
    if (statSync(from).isDirectory()) {
      mkdirSync(to, { recursive: true })
      for (const child of readdirSync(from)) copy(join(from, child), join(to, child))
    } else {
      copyFileSync(from, to)
      mark(to)
    }
  }
  copy(src, dst)
  return dst
}

/** MP4 / MOV 的副本：末尾加一个 free 盒子，内容不同但仍是合法的视频。 */
export function uniqueVideoCopy(src: string, tag: string): string {
  const dst = join(mkdtempSync(join(tmpdir(), 'rtp-file-')), basename(src))
  copyFileSync(src, dst)
  const payload = Buffer.from(`${tag}-${randomBytes(16).toString('hex')}`)
  const box = Buffer.alloc(8 + payload.length)
  box.writeUInt32BE(box.length, 0)
  box.write('free', 4, 'latin1')
  payload.copy(box, 8)
  const fd = openSync(dst, 'a')
  try { writeSync(fd, box) } finally { closeSync(fd) }
  return dst
}

/** 一个内容带标记的小文本文件 */
export function textFile(name: string, content: string): string {
  const file = join(mkdtempSync(join(tmpdir(), 'rtp-file-')), name)
  writeFileSync(file, content)
  return file
}

/** 删掉 uniqueCopy / textFile 建的临时副本 */
export function dropCopy(path: string) {
  if (path.startsWith(tmpdir())) rmSync(dirname(path), { recursive: true, force: true })
}

/** 一个样本集目录下的全部文件（含子目录），同名的只取第一个 */
export function samplesIn(dir: string): string[] {
  const out: string[] = []
  const seen = new Set<string>()
  const walk = (d: string) => {
    for (const name of readdirSync(d).sort()) {
      const full = join(d, name)
      if (statSync(full).isDirectory()) walk(full)
      else if (!seen.has(name)) { seen.add(name); out.push(full) }
    }
  }
  walk(dir)
  return out
}

/** JPEG 的像素尺寸和 EXIF 方向（1～8）；不是 JPEG 或读不出时为 null */
export function jpegShape(file: string): { width: number; height: number; orientation: number } | null {
  try {
    const b = readFileSync(file)
    if (b[0] !== 0xff || b[1] !== 0xd8) return null
    let orientation = 1
    let i = 2
    while (i + 9 < b.length) {
      if (b[i] !== 0xff) { i++; continue }
      const marker = b[i + 1]
      if (marker === 0xff || marker === 0x01 || (marker >= 0xd0 && marker <= 0xd8)) { i += marker === 0xff ? 1 : 2; continue }
      const len = b.readUInt16BE(i + 2)
      if (marker === 0xe1 && b.toString('latin1', i + 4, i + 10) === 'Exif\0\0') {
        const tiff = i + 10
        const le = b.toString('latin1', tiff, tiff + 2) === 'II'
        const u16 = (o: number) => (le ? b.readUInt16LE(o) : b.readUInt16BE(o))
        const ifd = tiff + (le ? b.readUInt32LE(tiff + 4) : b.readUInt32BE(tiff + 4))
        for (let k = 0; k < u16(ifd); k++) if (u16(ifd + 2 + k * 12) === 0x0112) orientation = u16(ifd + 2 + k * 12 + 8)
      }
      if (marker >= 0xc0 && marker <= 0xcf && ![0xc4, 0xc8, 0xcc].includes(marker)) return { height: b.readUInt16BE(i + 5), width: b.readUInt16BE(i + 7), orientation }
      i += 2 + len
    }
  } catch {
    return null
  }
  return null
}

/** 按 EXIF 方向摆正以后是不是竖的；正方形或读不出时为 null */
export function uprightPortrait(file: string): boolean | null {
  const shape = jpegShape(file)
  if (!shape) return null
  const [w, h] = shape.orientation >= 5 ? [shape.height, shape.width] : [shape.width, shape.height]
  return w === h ? null : h > w
}

export interface LocalTree {
  /** 相对路径（用 / 分隔）→ 直接子项的个数，含根（''） */
  dirs: Map<string, number>
  /** 相对路径的文件列表 */
  files: string[]
}

export function localTree(root: string): LocalTree {
  const tree: LocalTree = { dirs: new Map(), files: [] }
  const walk = (dir: string) => {
    const children = readdirSync(dir)
    tree.dirs.set(relative(root, dir).split('\\').join('/'), children.length)
    for (const child of children) {
      const full = join(dir, child)
      if (statSync(full).isDirectory()) walk(full)
      else tree.files.push(relative(root, full).split('\\').join('/'))
    }
  }
  walk(root)
  tree.files.sort()
  return tree
}

/* ── 全选计数、复制、移动、删除（桌面） ───────────────────────────── */

/** 当前文件夹的项数：Ctrl+A 全选后状态栏的“N selected”（全选会列出整个文件夹，不只是已加载的部分）。 */
export async function countItems(page: Page): Promise<number> {
  const win = filesWindow(page)
  if (await win.getByText('This folder is empty', { exact: true }).first().isVisible().catch(() => false)) return 0
  await files(page).focus()
  await page.keyboard.press('Control+a')
  const many = win.getByText(/^[\d,]+ selected$/).first()
  const one = win.getByText(/^Selected: /).first()
  await expect(many.or(one).first()).toBeVisible({ timeout: 120_000 })
  await expect(win.getByText('Loading the full selection', { exact: false })).toHaveCount(0, { timeout: 300_000 })
  const count = (await many.isVisible().catch(() => false)) ? Number((await many.innerText()).replace(/[^\d]/g, '')) : 1
  await page.keyboard.press('Escape')
  return count
}

/** 系统的选择文件夹对话框里，从某个位置（默认「My files」）一层层点进去，然后确认（按钮是 Copy here / Move here）。 */
export async function pickFolder(page: Page, segments: string[], location = 'My files') {
  const dialog = page.getByTestId('select-dialog')
  await expect(dialog).toBeVisible({ timeout: 60_000 })
  const locations = dialog.getByTestId('select-locations')
  if (await locations.evaluate((el) => el.tagName === 'SELECT')) await locations.selectOption({ label: location })
  else await locations.getByRole('button', { name: location, exact: true }).click()
  for (const segment of segments) await dialog.locator(`[data-testid="select-row"][data-name="${segment.replace(/"/g, '\\"')}"]`).click()
  await dialog.getByTestId('select-confirm').click()
  await expect(dialog).toBeHidden({ timeout: 60_000 })
}

/** 底部的操作结果面板（复制、移动、删除共用） */
export function batchPanel(page: Page): Locator {
  return filesWindow(page).getByTestId('batch-results')
}

/** 等操作结果面板结束（按钮从 Cancel remaining 变成 Close），返回计数那一行，例如 “2 succeeded · 0 failed · …” */
export async function waitBatch(page: Page, timeout = 30 * 60_000): Promise<string> {
  const panel = batchPanel(page)
  await expect(panel).toBeVisible({ timeout: 60_000 })
  await expect(panel.getByRole('button', { name: 'Close', exact: true })).toBeVisible({ timeout })
  return (await panel.locator('p').first().innerText()).trim()
}

export async function closeBatch(page: Page) {
  const close = batchPanel(page).getByRole('button', { name: 'Close', exact: true })
  if (await close.isVisible().catch(() => false)) await close.click()
}

/** 计数行里某一项的数字（succeeded / failed / skipped / cancelled） */
export function batchCount(counts: string, what: 'succeeded' | 'failed' | 'skipped' | 'cancelled'): number {
  return Number(new RegExp(`(\\d+) ${what}`).exec(counts)?.[1] ?? 'NaN')
}

/** 删除一项或几项：先看到确认框，再点「Permanently delete」。返回从点确认到界面有反应的毫秒数。 */
export async function deleteItems(page: Page, names: string[]): Promise<{ dialogText: string; responseMs: number }> {
  if (names.length > 1) await selectItems(page, names)
  await itemMenu(page, names[0], names.length > 1 ? `Delete ${names.length} items` : 'Delete')
  const dialog = page.getByTestId('delete-dialog')
  await expect(dialog).toBeVisible()
  const dialogText = (await dialog.innerText()).replace(/\s+/g, ' ')
  const started = Date.now()
  await dialog.getByRole('button', { name: 'Permanently delete', exact: true }).click()
  await expect(dialog).toBeHidden()
  // 界面的反应：结果面板出来，或者这一项从列表里消失
  await expect.poll(async () => (await batchPanel(page).isVisible()) || (await row(page, names[0]).count()) === 0, { timeout: 10 * 60_000, intervals: [100] }).toBe(true)
  const responseMs = Date.now() - started
  for (const name of names) await expect(row(page, name)).toHaveCount(0, { timeout: 10 * 60_000 })
  return { dialogText, responseMs }
}

/* ── 权限（桌面） ───────────────────────────────────────────────── */

export type Level = 'Read' | 'Read & write' | 'Full control'

/** 打开一项的「Permissions…」对话框，等权限列表出来 */
export async function openPermissions(page: Page, name: string): Promise<Locator> {
  await itemMenu(page, name, 'Permissions…')
  const dialog = page.getByTestId('permissions-dialog')
  await expect(dialog.getByTestId('acl-table')).toBeVisible({ timeout: 60_000 })
  return dialog
}

/** 在权限对话框里加一个人（用户 ID）或「public」，选好权限后点 Add；保存要另外点 */
export async function addGrant(dialog: Locator, who: string, level: Level = 'Read') {
  await dialog.getByTestId('acl-add-principal').fill(who)
  const select = dialog.getByTestId('acl-add-level')
  if (await select.isEnabled()) await select.selectOption({ label: level })
  await dialog.getByTestId('acl-add').click()
}

/** 去掉一个人的授权：按用户 ID 找到那一行，点删除 */
export async function removeGrant(dialog: Locator, who: string) {
  const exact = dialog.getByTestId(`acl-remove-${who === 'public' ? 'public' : `user:${who}`}`)
  if (await exact.count()) { await exact.click(); return }
  await dialog.locator('tr[data-testid^="acl-row-"]').filter({ hasText: new RegExp(re(who), 'i') }).locator('[data-testid^="acl-remove-"]').click()
}

export async function savePermissions(dialog: Locator) {
  await dialog.getByTestId('acl-save').click()
  await expect(dialog).toBeHidden({ timeout: 60_000 })
}

/** 一个角色的用户 ID：登录名（权限对话框接受用户 ID 或用户目录里的名字） */
export function userIdOf(role: Role, zone = zoneKey): string {
  return accountOf(role, zone).user
}

/* ── Preview ────────────────────────────────────────────────────── */

/** 当前的预览：普通文件是 content-preview，压缩包是 archive-preview */
export function previewRoot(page: Page): Locator {
  return page.locator('[data-testid="content-preview"], [data-testid="archive-preview"]').last()
}

/** 用 Preview 打开一项：菜单「Open with → Preview」（双击会交给默认应用，不一定是 Preview） */
export async function openInPreview(page: Page, name: string): Promise<Locator> {
  await itemMenu(page, name, 'Open with', 'Preview')
  const preview = previewRoot(page)
  await expect(preview).toBeVisible({ timeout: 60_000 })
  return preview
}

export interface Settled {
  /** ready / error；压缩包是 archive */
  status: string
  renderer: string
  /** direct：浏览器直接显示；pipeline：Zone 转换后显示 */
  via: string
  errorKind: string
  /** 等待中出现过的阶段，例如 resolving、converting、rendering */
  phases: string[]
  ms: number
}

/** 等预览准备好或出错，记下用时和经过的阶段 */
export async function previewSettled(page: Page, timeout = 5 * 60_000): Promise<Settled> {
  const started = Date.now()
  const phases: string[] = []
  for (;;) {
    const root = previewRoot(page)
    const testId = await root.getAttribute('data-testid').catch(() => null)
    if (testId === 'archive-preview') {
      const folder = root.getByTestId('archive-folder').or(root.getByTestId('archive-error')).or(page.getByTestId('archive-password')).first()
      if (await folder.isVisible().catch(() => false)) return { status: 'archive', renderer: 'archive', via: '', errorKind: (await root.getByTestId('archive-error').getAttribute('data-code').catch(() => null)) ?? '', phases, ms: Date.now() - started }
    } else if (testId) {
      const status = (await root.getAttribute('data-status').catch(() => null)) ?? ''
      if (status && phases[phases.length - 1] !== status) phases.push(status)
      if (status === 'ready' || status === 'error') {
        return {
          status,
          renderer: (await root.getAttribute('data-renderer')) ?? '',
          via: (await root.getAttribute('data-via')) ?? '',
          errorKind: status === 'error' ? ((await root.getByTestId('content-preview-error').getAttribute('data-error-kind').catch(() => null)) ?? '') : '',
          phases,
          ms: Date.now() - started,
        }
      }
    }
    if (Date.now() - started > timeout) return { status: 'timeout', renderer: '', via: '', errorKind: '', phases, ms: Date.now() - started }
    await page.waitForTimeout(250)
  }
}

/** 关掉预览（Esc），回到 Files */
export async function closePreview(page: Page) {
  const root = previewRoot(page)
  if (!(await root.isVisible().catch(() => false))) return
  const all = page.locator('[data-testid="content-preview"], [data-testid="archive-preview"]')
  const gone = () => expect(all).toHaveCount(0, { timeout: 5_000 }).then(() => true, () => false)
  await root.focus().catch(() => {})
  await page.keyboard.press('Escape')
  if (await gone()) return
  // 压缩包里打开的文件，第一次 Esc 回到压缩包的目录
  await page.keyboard.press('Escape')
  if (await gone()) return
  const close = page.getByTestId('window-drag-preview').getByRole('button', { name: 'Close', exact: true })
  if (await close.count()) await close.first().click()
  await expect(all).toHaveCount(0)
}

/** 预览里的图片：等它解码出来，返回显示的宽高（竖拍的照片应当高大于宽） */
export async function shownImage(preview: Locator): Promise<{ width: number; height: number; naturalWidth: number; naturalHeight: number }> {
  const image = preview.getByTestId('content-preview-image')
  await expect(image).toBeVisible()
  await expect.poll(() => image.evaluate((el) => (el instanceof HTMLImageElement ? el.complete && el.naturalWidth > 0 : true))).toBe(true)
  const box = (await image.boundingBox()) ?? { width: 0, height: 0 }
  const natural = await image.evaluate((el) => (el instanceof HTMLImageElement ? { naturalWidth: el.naturalWidth, naturalHeight: el.naturalHeight } : { naturalWidth: el.clientWidth, naturalHeight: el.clientHeight }))
  return { width: box.width, height: box.height, ...natural }
}

/** PDF 第一页画出来了：pdf.js 的页面里非白色的像素占比；用浏览器自带的 PDF 查看器时只看 iframe 加载了 */
export async function pdfPainted(preview: Locator): Promise<number> {
  const viewer = preview.getByTestId('content-preview-pdf')
  if (await viewer.isVisible().catch(() => false)) return 1
  const canvas = preview.getByTestId('content-preview-pdf-canvas').first().locator('canvas').first()
  await expect(canvas).toBeVisible({ timeout: 60_000 })
  let ink = 0
  await expect.poll(async () => {
    ink = await canvas.evaluate((el) => {
      const c = el as HTMLCanvasElement
      const data = c.getContext('2d')?.getImageData(0, 0, c.width, c.height).data
      if (!data) return 0
      let dark = 0
      for (let i = 0; i < data.length; i += 16) if (data[i] < 200 || data[i + 1] < 200 || data[i + 2] < 200) dark++
      return dark / (data.length / 16)
    })
    return ink
  }, { timeout: 60_000 }).toBeGreaterThan(0.002)
  return ink
}

export interface Played {
  duration: number
  /** 按空格播放后走到的位置 */
  playedTo: number
  /** 按 → 快进 5 秒后的位置 */
  seekedTo: number
  width: number
  height: number
}

/** 播放预览里的音频或视频：空格播放，等进度走起来；再按 → 快进，看位置跳过去。 */
export async function playMedia(page: Page, preview: Locator): Promise<Played> {
  const media = preview.getByTestId('content-preview-video').or(preview.getByTestId('content-preview-audio')).first()
  await expect(media).toBeAttached({ timeout: 60_000 })
  await expect.poll(() => media.evaluate((el) => (el as HTMLMediaElement).readyState), { timeout: 120_000 }).toBeGreaterThanOrEqual(2)
  const time = () => media.evaluate((el) => (el as HTMLMediaElement).currentTime)
  await preview.focus()
  await page.keyboard.press('Space')
  await expect.poll(time, { timeout: 60_000 }).toBeGreaterThan(0.3)
  const playedTo = await time()
  await page.keyboard.press('ArrowRight')
  await expect.poll(time, { timeout: 30_000 }).toBeGreaterThan(playedTo + 2)
  await page.keyboard.press('Space')
  const info = await media.evaluate((el) => {
    const video = el as HTMLVideoElement
    return { duration: video.duration, seekedTo: video.currentTime, width: video.videoWidth ?? 0, height: video.videoHeight ?? 0 }
  })
  return { ...info, playedTo }
}

/** 这个浏览器自己能不能解 H.264（Playwright 自带的 Chromium 可能不能） */
export async function canPlayH264(page: Page): Promise<boolean> {
  return page.evaluate(() => document.createElement('video').canPlayType('video/mp4; codecs="avc1.42E01E"') !== '')
}

/** 预览工具栏「More → Download original」，返回下载结果 */
export async function previewDownloadOriginal(rt: Rt, page: Page, preview: Locator): Promise<Downloaded> {
  await preview.hover()
  const pending = page.waitForEvent('download', { timeout: 30 * 60_000 })
  const started = Date.now()
  const errorButton = preview.getByTestId('content-preview-error').getByRole('button', { name: /Download original/ })
  if (await errorButton.isVisible().catch(() => false)) await errorButton.click()
  else {
    await preview.getByTestId('content-preview-more').click()
    await page.getByRole('menuitem', { name: /Download original/ }).click()
  }
  return finishDownload(rt, await pending, started)
}

/** 预览里的文字（文本、Markdown、CSV 这类用文字或表格显示的） */
export async function previewText(preview: Locator): Promise<string> {
  const text = preview.getByTestId('content-preview-text').or(preview.getByTestId('content-preview-sheet')).first()
  if (!(await text.isVisible().catch(() => false))) return ''
  return text.innerText()
}

/** 本地文本文件的第一行有内容的文字，用来对照预览里有没有乱码 */
export function firstLine(file: string): string {
  const line = readFileSync(file, 'utf8').replace(/^\uFEFF/, '').split(/\r?\n/).map((l) => l.trim()).find((l) => l.length > 0) ?? ''
  return line.split(/[,;\t]/)[0].replace(/^#+\s*/, '').slice(0, 30).trim()
}

/** 用 Preview 应用的地址框打开一个 Zone 路径（cyfs:///…），和用户粘贴一个路径一样 */
export async function previewPath(page: Page, path: string): Promise<Locator> {
  await openApp(page, 'preview')
  const input = page.getByTestId('preview-landing-input')
  await expect(input).toBeVisible({ timeout: 60_000 })
  await input.fill(`cyfs://${path}`)
  await page.getByTestId('preview-landing-open').click()
  const preview = previewRoot(page)
  await expect(preview).toBeVisible({ timeout: 60_000 })
  return preview
}

/* ── 分享和“我的内容” ───────────────────────────────────────────── */

export interface ShareOptions {
  password?: string
  expiry?: '1d' | '7d' | '30d' | 'never'
}

/** 右键「Share…」创建分享链接，返回链接 */
export async function createShareLink(page: Page, name: string, options: ShareOptions = {}): Promise<string> {
  await itemMenu(page, name, 'Share…')
  const dialog = page.getByTestId('share-dialog')
  const form = dialog.getByTestId('share-dialog-link-form')
  await expect(form).toBeVisible({ timeout: 60_000 })
  if (options.password) {
    await form.getByTestId('share-access-password').check()
    await form.getByTestId('share-password').fill(options.password)
  }
  if (options.expiry) await form.getByTestId('share-expiry').selectOption(options.expiry)
  await dialog.getByTestId('share-dialog-create').click()
  await expect(dialog.getByTestId('share-dialog-created')).toBeVisible({ timeout: 120_000 })
  const url = await dialog.getByTestId('share-dialog-copy-url').inputValue()
  await dialog.getByTestId('share-dialog-done').click()
  await expect(dialog).toBeHidden()
  return url
}

/** 没登录的人打开分享链接；有密码时先输错再输对。返回访客页面和 HTTP 状态。 */
export async function visitShare(rt: Rt, url: string, password?: string): Promise<{ page: Page; status: number }> {
  const context = await rt.newContext()
  const visitor = await context.newPage()
  const response = await visitor.goto(url)
  const status = response?.status() ?? 0
  if (status === 200 && password) {
    await visitor.getByPlaceholder('Password').fill(`${password}-wrong`)
    await visitor.getByRole('button', { name: 'Open', exact: true }).click()
    await expect(visitor.getByRole('alert')).toHaveText('Wrong password')
    await visitor.getByPlaceholder('Password').fill(password)
    await visitor.getByRole('button', { name: 'Open', exact: true }).click()
  }
  return { page: visitor, status }
}

/** 访客页上点「Download」 */
export async function visitorDownload(rt: Rt, visitor: Page): Promise<Downloaded> {
  const pending = visitor.waitForEvent('download')
  const started = Date.now()
  await visitor.getByRole('link', { name: 'Download', exact: true }).first().click()
  return finishDownload(rt, await pending, started)
}

/** 打开“我的内容”，切到某个标签（all / links / apps / public / sites） */
export async function openMyContent(page: Page, tab: 'all' | 'links' | 'public' = 'all'): Promise<Locator> {
  if (!(await page.getByTestId('window-my-content').count())) await openApp(page, 'my-content')
  const root = isPhoneView(page) ? page.locator('body') : page.getByTestId('window-my-content')
  await root.getByTestId(`mc-tab-${tab}`).click()
  return root
}

/** 在“我的内容”里按名字找到一条分享并打开详情 */
export async function openShareDetail(root: Locator, name: string): Promise<Locator> {
  await root.getByTestId('mc-search').fill(name)
  const item = root.getByTestId('mc-row').filter({ hasText: name }).first()
  await expect(item).toBeVisible({ timeout: 60_000 })
  await item.click()
  const detail = root.getByTestId('mc-detail')
  await expect(detail).toBeVisible()
  return detail
}

/* ── 发布 ───────────────────────────────────────────────────────── */

/** 选中一项，打开右侧「Details」，读出「Public URL」 */
export async function publicUrlOf(page: Page, name: string): Promise<string | null> {
  await row(page, name).click()
  const link = filesWindow(page).locator('a[target="_blank"][href*="://public."]').first()
  if (!(await link.isVisible().catch(() => false))) await filesWindow(page).getByRole('button', { name: 'Details', exact: true }).first().click()
  const shown = await expect(link).toBeVisible({ timeout: 30_000 }).then(() => true, () => false)
  return shown ? link.getAttribute('href') : null
}

/* ── sudo 和挂载 ────────────────────────────────────────────────── */

/** sudo 的密码框（窗口里的对话框，确认按钮是 Unlock / Continue 等）。返回错误提示（密码对时为 null）。 */
export async function answerSudo(page: Page, password: string, confirm: string): Promise<string | null> {
  const dialog = page.getByRole('dialog').filter({ has: page.getByRole('button', { name: confirm, exact: true }) }).last()
  await expect(dialog).toBeVisible({ timeout: 60_000 })
  await dialog.getByLabel('Password', { exact: true }).fill(password)
  await dialog.getByRole('button', { name: confirm, exact: true }).click()
  const error = dialog.getByRole('alert')
  const outcome = await Promise.race([
    expect(dialog).toBeHidden({ timeout: 60_000 }).then(() => 'closed'),
    expect(error).toBeVisible({ timeout: 60_000 }).then(() => 'error'),
  ]).catch(() => 'timeout')
  if (outcome === 'closed') return null
  return outcome === 'error' ? (await error.innerText()).trim() : '没有反应'
}

/** sudo 的密码框是否出现了 */
export function sudoDialog(page: Page, confirm: string): Locator {
  return page.getByRole('dialog').filter({ has: page.getByRole('button', { name: confirm, exact: true }) }).last()
}

/** 在当前文件夹打开「New → Add mount…」 */
export async function openMountWizard(page: Page): Promise<Locator> {
  await filesWindow(page).getByRole('button', { name: 'New', exact: true }).click()
  await page.getByTestId('files-add-mount').click()
  const wizard = page.getByTestId('mount-wizard')
  await expect(wizard).toBeVisible()
  return wizard
}

export interface MountTarget {
  kind: 'file' | 'smb'
  url: string
  user?: string
  password?: string
}

/** 用挂载向导挂一个目标，名字是 name；本机文件夹要 sudo（所有者的登录密码）。 */
export async function addMount(page: Page, target: MountTarget, name: string, sudoPassword: string) {
  const wizard = await openMountWizard(page)
  if (target.kind === 'file') {
    await wizard.getByTestId('mount-tab-file').click()
    if (await sudoDialog(page, 'Continue').isVisible({ timeout: 10_000 }).catch(() => false)) {
      const error = await answerSudo(page, sudoPassword, 'Continue')
      if (error) throw new Error(`sudo 没通过：${error}`)
    }
  } else await wizard.getByTestId('mount-tab-smb').click()
  await wizard.getByTestId('mount-address').fill(target.url)
  await wizard.getByTestId('mount-go').click()
  const account = wizard.getByTestId('mount-account')
  await expect(wizard.getByTestId('mount-browser').or(account).or(wizard.getByTestId('mount-error')).first()).toBeVisible({ timeout: 60_000 })
  if (await account.isVisible().catch(() => false)) {
    await account.getByTestId('mount-username').fill(target.user ?? '')
    await account.getByTestId('mount-password').fill(target.password ?? '')
    await account.getByTestId('mount-connect').click()
  }
  const error = wizard.getByTestId('mount-error')
  if (await error.isVisible({ timeout: 5_000 }).catch(() => false)) throw new Error(`挂载目标打不开：${await error.innerText()}`)
  await wizard.getByTestId('mount-name').fill(name)
  await wizard.getByTestId('mount-submit').click()
  await expect(wizard).toBeHidden({ timeout: 120_000 })
  await expect(row(page, name)).toBeVisible({ timeout: 60_000 })
}

/** 右键「Remove mount…」并确认 */
export async function removeMount(page: Page, name: string) {
  await itemMenu(page, name, 'Remove mount…')
  const confirm = page.getByTestId('files-transfer-choice')
  await expect(confirm).toBeVisible()
  await confirm.getByRole('button', { name: 'Remove mount', exact: true }).click()
  await expect(row(page, name)).toHaveCount(0, { timeout: 60_000 })
}

/* ── 一次执行里跨用例的记录 ──────────────────────────────────────── */

/** runs/<run>/state/ 下的一个记录文件（例如等到期再检查的分享、已经传到 Zone 上的大样本） */
export function stateFile(name: string): string {
  const dir = join(runDir, 'state')
  mkdirSync(dir, { recursive: true })
  return join(dir, name)
}

export function readState<T>(name: string): T | null {
  const file = stateFile(name)
  return existsSync(file) ? (JSON.parse(readFileSync(file, 'utf8')) as T) : null
}

export function writeState(name: string, value: unknown) {
  writeFileSync(stateFile(name), JSON.stringify(value, null, 2))
}

/**
 * S-BIG 的 2 GB 文件和 5,000 个小文件的文件夹在 Zone 上的一份，给复制、移动、删除用。
 * 同一次执行里第一次用到时从界面上传（内容已在 Zone 上时很快），记在 runs/<run>/state/ 里，后面的用例接着用。
 */
export async function stagedBig(rt: Rt, me: Session): Promise<{ folder: string; big: string; small: string }> {
  const big = rt.sample('S-BIG/big-2g.bin')
  const small = rt.sample('S-BIG/small-5000')
  const key = `file-sbig-${zoneKey}-${me.role}.json`
  const saved = readState<{ folder: string }>(key)
  const page = me.page
  await openFiles(page)
  if (saved) {
    await gotoPath(page, saved.folder)
    if (!(await listError(page)) && (await row(page, basename(big)).count()) && (await row(page, basename(small)).count())) return { folder: saved.folder, big: basename(big), small: basename(small) }
  }
  const folder = await newTestFolder(rt, page, 'rtp-sbig')
  await uploadFiles(page, [big])
  await waitTransfer(page, basename(big), 90 * 60_000)
  await uploadFolder(page, small)
  await waitTransfer(page, basename(small), 90 * 60_000)
  writeState(key, { folder })
  return { folder, big: basename(big), small: basename(small) }
}
