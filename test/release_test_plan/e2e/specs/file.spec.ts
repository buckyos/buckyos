/**
 * 文件管理和 Preview（计划 §8.5，用例见 cases/file.md）。
 *
 * 每个用例在「我的文件」下建一个带 rtp 标记的文件夹，在里面操作；不动别人的数据。
 * 2 GB 和 5,000 个小文件的上传用样本的副本（lib/files.ts 的 uniqueCopy），避免 Zone 按内容去重后测不到真实传输。
 */
import { readdirSync, statSync } from 'node:fs'
import { basename, join } from 'node:path'
import type { Page } from '@playwright/test'
import { hasAccount } from '../lib/env.ts'
import { expect, sha256File, test, type Rt, type Session } from '../lib/rt.ts'
import {
  SAMPLE_PASSWORD, addGrant, addMount, answerSudo, batchCount, batchPanel, canPlayH264, closeBatch, closeFiles, closePreview, countItems,
  createShareLink, deleteItems, downloadFile, dropCopy, fetchAnonymously, fetchAs, files, filesExtra, filesWindow, firstLine,
  gotoPath, isPhoneView, itemMenu, listError, localTree, menuItemEnabled, myFiles, needDesktop, newFolder, newTestFolder, openFiles,
  openFolder, openInPreview, openMountWizard, openMyContent, openPermissions, openShareDetail, pickFolder, playMedia,
  previewDownloadOriginal, previewPath, previewRoot, previewSettled, previewText, publicUrlOf, readState, removeGrant, removeMount,
  renameItem, row, savePermissions, selectItems, shownImage, stagedBig, sudoDialog, textFile, transferProgressText, transferRow,
  samplesIn, uniqueCopy, uniqueVideoCopy, uploadFiles, uploadFolder, uprightPortrait, userIdOf, visitShare, visitorDownload, waitBatch, waitTransfer, writeState,
  type LocalTree, type MountTarget, type Settled,
} from '../lib/files.ts'

const MIN = 60_000
const mbps = (bytes: number, ms: number) => Number(((bytes * 8) / ms / 1000).toFixed(1))
const parentOf = (path: string) => path.slice(0, path.lastIndexOf('/'))
const tail = (path: string) => path.split('/').pop() ?? path

function filesIn(dir: string): string[] {
  return readdirSync(dir).filter((name) => statSync(join(dir, name)).isFile()).sort()
}

/** 传输面板里的任务都结束了（至少 count 个）；有不成功的就抛出 */
async function waitAllTransfers(page: Page, count: number, timeout = 30 * MIN) {
  const tasks = page.getByTestId('transfers-panel').locator('div[data-testid^="transfer-"]')
  await expect.poll(async () => {
    const states = await tasks.evaluateAll((els) => els.map((el) => el.getAttribute('data-testid') ?? ''))
    return states.length >= count && states.every((s) => /^transfer-(success|error|cancelled|skipped)$/.test(s))
  }, { timeout, intervals: [1000] }).toBe(true)
  const bad = await tasks.evaluateAll((els) => els.filter((el) => el.getAttribute('data-testid') !== 'transfer-success').map((el) => (el as HTMLElement).innerText))
  if (bad.length) throw new Error(`有上传没有成功：${bad.join(' | ').replace(/\s+/g, ' ')}`)
}

/** 传输面板里“已改名，以便在各系统上保存”的记录：原名 → 新名（只取文件名部分） */
async function renamedPairs(page: Page): Promise<Map<string, string>> {
  const titles = await page.getByTestId('transfers-panel').getByTestId('transfer-renamed').evaluateAll((els) => els.map((el) => el.getAttribute('title') ?? ''))
  const pairs = new Map<string, string>()
  for (const line of titles.join('\n').split('\n')) {
    const [from, to] = line.split(' → ')
    if (from && to) pairs.set(tail(from), tail(to))
  }
  return pairs
}

/** 当前用户能不能往这个文件夹写：工具栏的 Upload 有没有、能不能点 */
async function canUpload(page: Page): Promise<boolean> {
  const button = filesWindow(page).getByRole('button', { name: 'Upload', exact: true })
  return (await button.count()) > 0 && (await button.first().isEnabled())
}

/** 列表里看不到某一项时（长列表只渲染看得见的部分），按 End 滚到底再找 */
async function reveal(page: Page, name: string) {
  if (await row(page, name).isVisible().catch(() => false)) return
  await files(page).locator('[role="row"][data-item-key]').first().focus()
  await page.keyboard.press('End')
  await expect(row(page, name)).toBeVisible()
}

/**
 * Zone 上的文件夹和本地的是否一致：每一层的项数（全选计数），以及每个文件夹里抽两个文件下载比对。
 * 返回不一致的地方。
 */
async function compareTree(rt: Rt, page: Page, zoneRoot: string, localRoot: string, tree: LocalTree, perDir = 2): Promise<string[]> {
  const problems: string[] = []
  for (const [rel, count] of tree.dirs) {
    await gotoPath(page, rel ? `${zoneRoot}/${rel}` : zoneRoot)
    const error = await listError(page)
    if (error) { problems.push(`${rel || '.'}：打不开（${error}）`); continue }
    const shown = await countItems(page)
    if (shown !== count) problems.push(`${rel || '.'}：本地 ${count} 项，Files 里 ${shown} 项`)
  }
  const byDir = new Map<string, string[]>()
  for (const file of tree.files) {
    const dir = file.includes('/') ? file.slice(0, file.lastIndexOf('/')) : ''
    byDir.set(dir, [...(byDir.get(dir) ?? []), file])
  }
  for (const [dir, list] of byDir) {
    await gotoPath(page, dir ? `${zoneRoot}/${dir}` : zoneRoot)
    for (const file of list.slice(0, perDir)) {
      await reveal(page, tail(file))
      const got = await downloadFile(rt, page, tail(file))
      const want = await sha256File(join(localRoot, file))
      if (got.sha256 !== want) problems.push(`${file}：下载到的内容和本地不一致`)
    }
  }
  return problems
}

/** 让浏览器允许读写剪贴板（Files 的粘贴读系统剪贴板）；只有 Chromium 支持授权，其它浏览器按快捷键粘贴 */
async function allowClipboard(session: Session) {
  if (session.context.browser()?.browserType().name() !== 'chromium') return
  await session.context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: session.origin })
}

/* ── FILE-01 上传、下载 ─────────────────────────────────────────── */

test('FILE-01.1 上传、下载 2 GB 文件', async ({ rt }) => {
  test.setTimeout(240 * MIN)
  rt.covers('FILE-02')
  const copy = uniqueCopy(rt.sample('S-BIG/big-2g.bin'), rt.tag)
  try {
    const bytes = statSync(copy).size
    const me = await rt.signIn('owner')
    const page = me.page
    await openFiles(page)
    await newTestFolder(rt, page, 'rtp-file01-big')
    const name = basename(copy)
    const started = Date.now()
    await uploadFiles(page, [copy])
    await expect.poll(() => transferProgressText(page, name), { timeout: 10 * MIN, message: '上传时看得到进度' }).not.toBeNull()
    rt.note('上传进度', (await transferProgressText(page, name)) ?? '')
    await rt.shot(page, '上传中的进度')
    await waitTransfer(page, name, 230 * MIN)
    const upMs = Date.now() - started
    rt.timing('上传 2 GB 文件', upMs, { bytes, mbps: mbps(bytes, upMs) })
    await rt.shot(page, '上传完成')

    const got = await downloadFile(rt, page, name, { timeout: 120 * MIN })
    rt.timing('下载 2 GB 文件', got.ms, { bytes, mbps: mbps(bytes, got.ms) })
    expect(got.size, '下载到的大小与原件一致').toBe(bytes)
    expect(got.sha256, '下载到的内容与原件一致').toBe(await sha256File(copy))
  } finally {
    dropCopy(copy)
  }
})

test('FILE-01.2 上传 5,000 个小文件的文件夹', async ({ rt }) => {
  test.setTimeout(240 * MIN)
  rt.covers('FILE-02')
  const sample = rt.sample('S-BIG/small-5000')
  const me = await rt.signIn('owner')
  const page = me.page
  needDesktop(rt, page, '上传文件夹（手机上没有这个入口）')
  const copy = uniqueCopy(sample, rt.tag)
  try {
    const tree = localTree(copy)
    const bytes = tree.files.reduce((sum, f) => sum + statSync(join(copy, f)).size, 0)
    await openFiles(page)
    const folder = await newTestFolder(rt, page, 'rtp-file01-small')
    const started = Date.now()
    await uploadFolder(page, copy)
    await expect.poll(() => transferProgressText(page, basename(copy)), { timeout: 10 * MIN, message: '上传时看得到进度' }).not.toBeNull()
    await rt.shot(page, '上传中的进度')
    await waitTransfer(page, basename(copy), 230 * MIN)
    const ms = Date.now() - started
    rt.timing('上传 5,000 个小文件的文件夹', ms, { files: tree.files.length, bytes, mbps: mbps(bytes, ms) })
    const problems = await compareTree(rt, page, `${folder}/${basename(copy)}`, copy, tree)
    rt.note('目录结构、数量、内容的比对', problems.length ? problems.join('\n') : '一致')
    expect(problems, '目录结构、文件数量、内容与本地一致').toEqual([])
  } finally {
    dropCopy(copy)
  }
})

test('FILE-01.3 上传 10 层深的目录', async ({ rt }) => {
  test.setTimeout(60 * MIN)
  const sample = rt.sample('S-BIG/deep')
  const me = await rt.signIn('owner')
  const page = me.page
  needDesktop(rt, page, '上传文件夹（手机上没有这个入口）')
  await openFiles(page)
  const folder = await newTestFolder(rt, page, 'rtp-file01-deep')
  await uploadFolder(page, sample)
  await waitTransfer(page, basename(sample), 30 * MIN)
  const tree = localTree(sample)
  const problems = await compareTree(rt, page, `${folder}/${basename(sample)}`, sample, tree)
  await rt.shot(page, '最深一层')
  expect(problems, '每一层的结构和最底层的文件与本地一致').toEqual([])
})

test('FILE-01.4 文件名带中文、日文、空格、emoji 和超长名', async ({ rt }) => {
  test.setTimeout(60 * MIN)
  const dir = rt.sample('S-BIG/names')
  const names = filesIn(dir)
  const me = await rt.signIn('owner')
  const page = me.page
  await openFiles(page)
  const folder = await newTestFolder(rt, page, 'rtp-file01-names')

  // 逐个文件上传：不合规的名字在上传前就改好，传输面板里写着原名和新名
  await uploadFiles(page, names.map((name) => join(dir, name)))
  await waitAllTransfers(page, names.length)
  await rt.shot(page, '传输面板')
  const check = async (renamed: Map<string, string>) => {
    const result: { name: string; shownAs: string; same: boolean }[] = []
    for (const name of names) {
      const shownAs = (await row(page, name).count()) ? name : renamed.get(name) ?? ''
      const present = shownAs !== '' && (await row(page, shownAs).count()) > 0
      let same = false
      if (present) same = (await downloadFile(rt, page, shownAs)).sha256 === (await sha256File(join(dir, name)))
      result.push({ name, shownAs: present ? shownAs : '（没有找到）', same })
    }
    return result
  }
  const single = await check(await renamedPairs(page))
  rt.note('逐个上传：本地名 → Files 里的名字', single.map((r) => `${r.name} → ${r.shownAs}${r.same ? '' : '（内容不一致）'}`).join('\n'))
  expect(single.filter((r) => !r.same), '每个文件都在，内容一致；改了名的在传输面板里写明了').toEqual([])

  // 作为文件夹上传（桌面）
  if (!isPhoneView(page)) {
    await gotoPath(page, folder)
    await uploadFolder(page, dir)
    await waitTransfer(page, basename(dir), 30 * MIN)
    await openFolder(page, basename(dir))
    const inFolder = await check(await renamedPairs(page))
    rt.note('文件夹上传：本地名 → Files 里的名字', inFolder.map((r) => `${r.name} → ${r.shownAs}${r.same ? '' : '（内容不一致）'}`).join('\n'))
    await rt.shot(page, '文件夹上传后的列表')
    expect(inFolder.filter((r) => !r.same), '文件夹上传后每个文件都在，内容一致').toEqual([])
  }
  rt.review('传输面板里“已改名，以便在各系统上保存”的说明，用户看得懂原名和新名')
})

test('FILE-01.5 上传中断后继续或重试', async ({ rt }) => {
  test.setTimeout(240 * MIN)
  const copy = uniqueCopy(rt.sample('S-BIG/big-2g.bin'), rt.tag)
  try {
    const me = await rt.signIn('owner')
    const page = me.page
    await openFiles(page)
    await newTestFolder(rt, page, 'rtp-file01-resume')
    const name = basename(copy)
    await uploadFiles(page, [copy])
    const task = transferRow(page, name).last()
    await expect(task).toHaveAttribute('data-testid', 'transfer-uploading', { timeout: 20 * MIN })
    await page.waitForTimeout(8_000)
    rt.note('断网前的进度', (await transferProgressText(page, name)) ?? '')
    await me.context.setOffline(true)
    await page.waitForTimeout(20_000)
    await rt.shot(page, '断网 20 秒')
    const whileOffline = await task.getAttribute('data-testid')
    await me.context.setOffline(false)

    // 网络恢复后：任务自己继续，或者失败了由用户点「Retry」
    await expect.poll(async () => (await task.getAttribute('data-testid')) ?? '', { timeout: 10 * MIN }).toMatch(/^transfer-(uploading|committing|success|error|cancelled)$/)
    let how = '网络恢复后自动继续'
    if (/error|cancelled/.test((await task.getAttribute('data-testid')) ?? '')) {
      how = '任务失败，点 Retry 重试'
      await rt.shot(page, '任务失败')
      await task.getByRole('button', { name: 'Retry', exact: true }).click()
    }
    await page.waitForTimeout(3_000)
    rt.note('恢复方式', `${how}；断网时任务状态 ${whileOffline}；恢复后的进度 ${(await transferProgressText(page, name)) ?? '—'}`)
    await waitTransfer(page, name, 220 * MIN)
    const got = await downloadFile(rt, page, name, { timeout: 120 * MIN })
    expect(got.sha256, '中断后传完的文件与原件一致').toBe(await sha256File(copy))
  } finally {
    dropCopy(copy)
  }
})

/* ── FILE-03 复制、粘贴、移动、删除 ─────────────────────────────── */

test('FILE-03.1 复制、粘贴大文件和小文件文件夹', async ({ rt }) => {
  test.setTimeout(240 * MIN)
  const bigSample = rt.sample('S-BIG/big-2g.bin')
  const smallSample = rt.sample('S-BIG/small-5000')
  const me = await rt.signIn('owner')
  const page = me.page
  needDesktop(rt, page, '复制、粘贴')
  const staged = await stagedBig(rt, me)
  await allowClipboard(me)
  await gotoPath(page, staged.folder)
  const target = rt.name('rtp-copy')
  await newFolder(page, target)
  await selectItems(page, [staged.big, staged.small])
  await itemMenu(page, staged.big, 'Copy files')
  await openFolder(page, target)
  const started = Date.now()
  await files(page).focus()
  await page.keyboard.press('Control+v')
  await expect(batchPanel(page), '复制开始后有进度面板').toBeVisible({ timeout: MIN })
  await rt.shot(page, '复制中的进度')
  rt.note('复制中的进度', (await batchPanel(page).innerText()).replace(/\s+/g, ' '))
  const counts = await waitBatch(page, 220 * MIN)
  rt.timing('复制 2 GB 文件和 5,000 个小文件的文件夹', Date.now() - started)
  expect(batchCount(counts, 'succeeded'), counts).toBe(2)
  await closeBatch(page)

  const problems = await compareTree(rt, page, `${staged.folder}/${target}/${staged.small}`, smallSample, localTree(smallSample))
  await gotoPath(page, `${staged.folder}/${target}`)
  const big = await downloadFile(rt, page, staged.big, { timeout: 120 * MIN })
  if (big.sha256 !== (await sha256File(bigSample))) problems.push(`${staged.big}：复制出来的内容和原件不一致`)
  expect(problems, '复制结果的结构、数量、内容正确').toEqual([])
  rt.review('复制用时不超过这台 Zone 机器上用系统自带方式复制同一份数据用时的 2 倍（§5.5）；系统复制的用时由执行的人在 Zone 机器上测')
})

test('FILE-03.2 复制在后台进行、可以取消', async ({ rt }) => {
  test.setTimeout(240 * MIN)
  const me = await rt.signIn('owner')
  const page = me.page
  needDesktop(rt, page, '复制任务')
  const staged = await stagedBig(rt, me)
  await gotoPath(page, staged.folder)
  const target = rt.name('rtp-copy-bg')
  await newFolder(page, target)
  await selectItems(page, [staged.big, staged.small])
  await itemMenu(page, staged.big, 'Copy to…')
  await pickFolder(page, [tail(staged.folder), target])
  await expect(batchPanel(page)).toBeVisible({ timeout: MIN })
  await rt.shot(page, '复制开始')

  // 关掉 Files 再打开：任务还在，能接着看进度
  await closeFiles(page)
  await openFiles(page)
  await filesWindow(page).getByTestId('copy-tasks').click()
  const tasks = page.getByTestId('copy-tasks-dialog')
  await expect(tasks.getByRole('button', { name: 'View task', exact: true }).first()).toBeVisible({ timeout: MIN })
  rt.note('重新打开 Files 后的复制任务', (await tasks.innerText()).replace(/\s+/g, ' '))
  await rt.shot(page, '复制任务列表')
  await tasks.getByRole('button', { name: 'View task', exact: true }).first().click()
  await expect(batchPanel(page)).toBeVisible({ timeout: MIN })

  const cancel = batchPanel(page).getByRole('button', { name: 'Cancel remaining', exact: true })
  if (await cancel.isVisible().catch(() => false)) {
    await cancel.click()
    const counts = await waitBatch(page, 30 * MIN)
    rt.note('取消后的结果', counts)
    await rt.shot(page, '取消后')
    expect(batchCount(counts, 'cancelled') + batchCount(counts, 'failed'), '取消后有没完成的项').toBeGreaterThan(0)
  } else {
    const counts = await waitBatch(page, 30 * MIN)
    rt.note('取消前复制已经完成', counts)
    rt.review('复制在重新打开任务前已经完成，没能点取消：看用时决定是否换更大的样本重做取消这一步')
  }
})

test('FILE-03.3 移动大文件和小文件文件夹', async ({ rt }) => {
  test.setTimeout(120 * MIN)
  const me = await rt.signIn('owner')
  const page = me.page
  needDesktop(rt, page, '移动')
  const staged = await stagedBig(rt, me)
  await gotoPath(page, staged.folder)
  const sub = rt.name('rtp-move')
  await newFolder(page, sub)

  const move = async (segments: string[]) => {
    await selectItems(page, [staged.big, staged.small])
    await itemMenu(page, staged.big, /^Move to/)
    const started = Date.now()
    await pickFolder(page, segments)
    const counts = await waitBatch(page, 30 * MIN)
    const ms = Date.now() - started
    await closeBatch(page)
    expect(batchCount(counts, 'succeeded'), counts).toBe(2)
    return ms
  }
  const there = await move([tail(staged.folder), sub])
  await expect(row(page, staged.big)).toHaveCount(0)
  await openFolder(page, sub)
  await expect(row(page, staged.big)).toBeVisible()
  await expect(row(page, staged.small)).toBeVisible()
  await rt.shot(page, '移动之后')
  const back = await move([tail(staged.folder)])
  await gotoPath(page, staged.folder)
  await expect(row(page, staged.big)).toBeVisible()
  rt.timing('移动 2 GB 文件和 5,000 个小文件的文件夹', there)
  rt.timing('移回原处', back)
  expect(Math.max(there, back), '移动几秒内完成，不随大小变长（§5.5）').toBeLessThan(10_000)
})

test('FILE-03.4 删除文件夹前有确认', async ({ rt }) => {
  test.setTimeout(120 * MIN)
  const me = await rt.signIn('owner')
  const page = me.page
  needDesktop(rt, page, '删除')
  const staged = await stagedBig(rt, me)
  await gotoPath(page, staged.folder)
  const target = rt.name('rtp-delete')
  await newFolder(page, target)
  await itemMenu(page, staged.small, 'Copy to…')
  await pickFolder(page, [tail(staged.folder), target])
  expect(batchCount(await waitBatch(page, 60 * MIN), 'succeeded')).toBe(1)
  await closeBatch(page)
  await openFolder(page, target)

  // 先取消一次：什么都不删
  await itemMenu(page, staged.small, 'Delete')
  const dialog = page.getByTestId('delete-dialog')
  await expect(dialog).toBeVisible()
  await expect(dialog).toContainText('This cannot be undone')
  await expect(dialog).toContainText('All contents of the selected folders will also be permanently deleted.')
  await rt.shot(page, '删除确认')
  await dialog.getByRole('button', { name: 'Cancel', exact: true }).click()
  await expect(row(page, staged.small)).toBeVisible()

  const { dialogText, responseMs } = await deleteItems(page, [staged.small])
  rt.note('确认框的文字', dialogText)
  rt.timing('删除 5,000 个小文件的文件夹：界面有反应', responseMs)
  expect(responseMs, '删除后界面几秒内有反应（§5.5）').toBeLessThan(5_000)
})

/* ── FILE-05 权限 ───────────────────────────────────────────────── */

/** owner 建一个带两个文件、一个子文件夹的测试文件夹，返回路径 */
async function permissionFolder(rt: Rt, owner: Session) {
  const page = owner.page
  await openFiles(page)
  const folder = await newTestFolder(rt, page, 'rtp-perm')
  const top = textFile('readme.txt', `rtp ${rt.tag} top\n`)
  const inner = textFile('inner.txt', `rtp ${rt.tag} inner\n`)
  await uploadFiles(page, [top])
  await waitTransfer(page, 'readme.txt')
  await newFolder(page, 'sub')
  await openFolder(page, 'sub')
  await uploadFiles(page, [inner])
  await waitTransfer(page, 'inner.txt')
  return { folder, top, inner }
}

test('FILE-05.1 甲只读、乙可写、其他人看不到，子文件夹跟随', async ({ rt }) => {
  test.setTimeout(30 * MIN)
  rt.need('user1')
  rt.need('user2')
  const owner = await rt.signIn('owner')
  needDesktop(rt, owner.page, '权限设置')
  const { folder, top } = await permissionFolder(rt, owner)

  // 设权限之前，甲看不到
  const a = await rt.signIn('user1')
  await openFiles(a.page)
  await gotoPath(a.page, folder)
  expect(await listError(a.page), '授权前甲打不开这个文件夹').toMatch(/do not have access/i)

  await gotoPath(owner.page, parentOf(folder))
  const dialog = await openPermissions(owner.page, tail(folder))
  await addGrant(dialog, userIdOf('user1'), 'Read')
  await addGrant(dialog, userIdOf('user2'), 'Read & write')
  await rt.shot(owner.page, '权限设置')
  await savePermissions(dialog)

  // 甲：能看、能下载，不能写；子文件夹一样
  await gotoPath(a.page, folder)
  expect(await listError(a.page)).toBeNull()
  expect((await downloadFile(rt, a.page, 'readme.txt')).sha256, '甲下载到的内容正确').toBe(await sha256File(top))
  expect(await canUpload(a.page), '甲不能上传').toBe(false)
  expect(await menuItemEnabled(a.page, 'readme.txt', 'Rename…'), '甲不能改名').not.toBe(true)
  expect(await menuItemEnabled(a.page, 'readme.txt', 'Delete'), '甲不能删除').not.toBe(true)
  await openFolder(a.page, 'sub')
  await expect(row(a.page, 'inner.txt'), '子文件夹跟随：甲能看').toBeVisible()
  expect(await canUpload(a.page), '子文件夹跟随：甲不能上传').toBe(false)
  await rt.shot(a.page, '甲看到的子文件夹')

  // 乙：能写，子文件夹也能写
  const b = await rt.signIn('user2')
  await openFiles(b.page)
  await gotoPath(b.page, folder)
  const fromB = textFile(`${rt.name('from-user2')}.txt`, 'user2\n')
  await uploadFiles(b.page, [fromB])
  await waitTransfer(b.page, basename(fromB))
  await openFolder(b.page, 'sub')
  const fromB2 = textFile(`${rt.name('from-user2-sub')}.txt`, 'user2 sub\n')
  await uploadFiles(b.page, [fromB2])
  await waitTransfer(b.page, basename(fromB2))
  await rt.shot(b.page, '乙在子文件夹上传')
  await gotoPath(owner.page, folder)
  await expect(row(owner.page, basename(fromB)), '所有者看得到乙传的文件').toBeVisible()

  // 其他人：受限用户（有配置时）和没登录的人
  const link = (await downloadFile(rt, owner.page, 'readme.txt')).url
  expect((await fetchAnonymously(rt, link)).status, '没登录的人打不开').not.toBe(200)
  if (hasAccount('limited')) {
    const c = await rt.signIn('limited')
    await openFiles(c.page)
    await gotoPath(c.page, folder)
    expect(await listError(c.page), '受限用户看不到').toMatch(/do not have access/i)
  } else rt.note('其他人', '没有配置 limited 账号：“其他人看不到”用授权前的甲和没登录的人检查')
})

test('FILE-05.2 设成公开只读', async ({ rt }) => {
  test.setTimeout(30 * MIN)
  const owner = await rt.signIn('owner')
  needDesktop(rt, owner.page, '权限设置')
  const page = owner.page
  const { folder } = await permissionFolder(rt, owner)
  const innerLink = (await downloadFile(rt, page, 'inner.txt')).url
  await gotoPath(page, folder)
  const topLink = (await downloadFile(rt, page, 'readme.txt')).url
  rt.note('下载链接', `${topLink}\n${innerLink}`)
  expect((await fetchAnonymously(rt, topLink)).status, '设公开之前，没登录的人打不开').not.toBe(200)

  await gotoPath(page, parentOf(folder))
  let dialog = await openPermissions(page, tail(folder))
  await addGrant(dialog, 'public')
  await expect(dialog.getByTestId('acl-public-warning')).toBeVisible()
  await rt.shot(page, '设为公开')
  await savePermissions(dialog)

  // 没登录的人：能读文件夹里和子文件夹里的文件（Files 不给出公开地址，用 Files 的下载链接）
  const anonTop = await fetchAnonymously(rt, topLink)
  expect(anonTop.status, '公开后没登录的人能打开').toBe(200)
  expect(anonTop.body.equals(Buffer.from(`rtp ${rt.tag} top\n`))).toBe(true)
  expect((await fetchAnonymously(rt, innerLink)).status, '子文件夹跟随公开').toBe(200)

  dialog = await openPermissions(page, tail(folder))
  await removeGrant(dialog, 'public')
  await savePermissions(dialog)
  await expect.poll(async () => (await fetchAnonymously(rt, topLink)).status, { timeout: 30_000, message: '取消公开后马上打不开' }).not.toBe(200)
})

test('FILE-05.3 取消授权马上生效', async ({ rt }) => {
  test.setTimeout(30 * MIN)
  rt.need('user1')
  const owner = await rt.signIn('owner')
  needDesktop(rt, owner.page, '权限设置')
  const { folder } = await permissionFolder(rt, owner)
  await gotoPath(owner.page, parentOf(folder))
  let dialog = await openPermissions(owner.page, tail(folder))
  await addGrant(dialog, userIdOf('user1'), 'Read')
  await savePermissions(dialog)

  const a = await rt.signIn('user1')
  await openFiles(a.page)
  await gotoPath(a.page, folder)
  const link = (await downloadFile(rt, a.page, 'readme.txt')).url
  expect(await fetchAs(a, link)).toBe(200)

  dialog = await openPermissions(owner.page, tail(folder))
  await removeGrant(dialog, userIdOf('user1'))
  await savePermissions(dialog)
  const revoked = Date.now()
  await expect.poll(() => fetchAs(a, link), { timeout: 10_000, intervals: [500], message: '取消授权后甲马上打不开' }).not.toBe(200)
  rt.timing('取消授权到甲打不开', Date.now() - revoked)
  await gotoPath(a.page, folder)
  expect(await listError(a.page), '甲刷新后看不到这个文件夹').toMatch(/do not have access/i)
  await rt.shot(a.page, '取消授权后甲看到的')
})

/* ── FILE-06 挂载、FILE-07 sudo ─────────────────────────────────── */

async function mountRoundTrip(rt: Rt, target: MountTarget, probe: string) {
  test.setTimeout(30 * MIN)
  const me = await rt.signIn('owner')
  const page = me.page
  needDesktop(rt, page, '挂载')
  await openFiles(page)
  const folder = await newTestFolder(rt, page, 'rtp-mount')
  await addMount(page, target, 'mount-a', me.account.password)
  await rt.shot(page, '挂载以后')
  await openFolder(page, 'mount-a')
  await expect(row(page, probe), '挂上以后能浏览').toBeVisible()
  await downloadFile(rt, page, probe)
  const written = textFile(`${rt.name('written')}.txt`, `rtp ${rt.tag}\n`)
  await uploadFiles(page, [written])
  await waitTransfer(page, basename(written))
  await expect(row(page, basename(written)), '挂上以后能写').toBeVisible()

  await gotoPath(page, folder)
  await removeMount(page, 'mount-a')
  // 再挂一次：原来的文件和刚写进去的文件都还在
  await addMount(page, target, 'mount-b', me.account.password)
  await openFolder(page, 'mount-b')
  await expect(row(page, probe), '移除挂载没有删除原来的文件').toBeVisible()
  await expect(row(page, basename(written)), '写进去的文件还在目标里').toBeVisible()
  await rt.shot(page, '重新挂上以后')
  await gotoPath(page, folder)
  await removeMount(page, 'mount-b')
  rt.note('留在挂载目标里的文件', `${target.url} 下的 ${basename(written)}（本用例写入，可以删除）`)
}

test('FILE-06.1 挂载这台电脑上 home 以外的文件夹', async ({ rt }) => {
  rt.covers('FILE-07')
  const target = filesExtra(rt.zone).deviceFolder
  if (!target) return rt.notRun(`release.env.json 没有配置 extra.files.${rt.zone}.deviceFolder（Zone 机器上 home 以外、放好探针文件的文件夹）`)
  await mountRoundTrip(rt, { kind: 'file', url: target.url }, target.probe)
})

test('FILE-06.2 挂载局域网里的共享文件夹', async ({ rt }) => {
  const target = filesExtra(rt.zone).smb
  if (!target) return rt.notRun(`release.env.json 没有配置 extra.files.${rt.zone}.smb（局域网共享的地址、账号和探针文件）`)
  await mountRoundTrip(rt, { kind: 'smb', url: target.url, user: target.user, password: target.password }, target.probe)
})

/** 所有者在挂载向导里点「Folder on this device」，返回向导；不能挂本机文件夹的 Zone 记为 NOT_RUN */
async function deviceMountTab(rt: Rt, me: Session) {
  const page = me.page
  needDesktop(rt, page, '挂载本机文件夹')
  await openFiles(page)
  await myFiles(page)
  const wizard = await openMountWizard(page)
  const tab = wizard.getByTestId('mount-tab-file')
  if (!(await tab.isEnabled())) rt.notRun('这个 Zone 不能挂载本机文件夹：挂载向导里「Folder on this device」不可用')
  await tab.click()
  await expect(sudoDialog(page, 'Continue'), '挂载本机文件夹前要求输入密码').toBeVisible({ timeout: MIN })
  return wizard
}

test('FILE-07.1 所有者输对密码才能通过 sudo', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const wizard = await deviceMountTab(rt, me)
  const wrong = await answerSudo(me.page, `${me.account.password}-wrong`, 'Continue')
  await rt.shot(me.page, '密码错')
  expect(wrong, '密码错时不通过，有提示').not.toBeNull()
  expect(await answerSudo(me.page, me.account.password, 'Continue'), '密码对时通过').toBeNull()
  await expect(wizard.getByTestId('mount-browser'), '通过后能看本机的文件夹').toBeVisible({ timeout: MIN })
  await rt.shot(me.page, '通过后')
  await wizard.getByRole('button', { name: 'Close', exact: true }).first().click()
})

test('FILE-07.2 sudo 授权过一段时间后失效', async ({ rt }) => {
  test.setTimeout(30 * MIN)
  const me = await rt.signIn('owner')
  const wizard = await deviceMountTab(rt, me)
  expect(await answerSudo(me.page, me.account.password, 'Continue')).toBeNull()
  await expect(wizard.getByTestId('mount-browser')).toBeVisible({ timeout: MIN })
  const granted = Date.now()
  // 挂载用的授权是 10 分钟
  await me.page.waitForTimeout(11 * MIN)
  await wizard.getByTestId('mount-address').fill('file:///')
  await wizard.getByTestId('mount-go').click()
  await expect(sudoDialog(me.page, 'Continue'), '授权过期后再操作，重新要求密码').toBeVisible({ timeout: MIN })
  rt.timing('授权到重新要求密码', Date.now() - granted)
  await rt.shot(me.page, '过期后重新要求密码')
  expect(await answerSudo(me.page, me.account.password, 'Continue')).toBeNull()
  await expect(wizard.getByTestId('mount-browser')).toBeVisible({ timeout: MIN })
  await wizard.getByRole('button', { name: 'Close', exact: true }).first().click()
})

test('FILE-07.3 普通用户做不了 sudo 操作', async ({ rt }) => {
  rt.need('user1')
  const a = await rt.signIn('user1')
  const page = a.page
  needDesktop(rt, page, '挂载本机文件夹')
  await openFiles(page)
  await myFiles(page)
  const seen: string[] = []

  // 本机的文件夹：没有入口，或者输了自己的密码也打不开
  const unlock = filesWindow(page).getByTestId('sidebar-unlock-host')
  if (await unlock.isVisible().catch(() => false)) {
    await unlock.click()
    if (await sudoDialog(page, 'Unlock').isVisible({ timeout: 10_000 }).catch(() => false)) {
      const error = await answerSudo(page, a.account.password, 'Unlock')
      seen.push(`解锁本机：${error ?? '通过了'}`)
      expect(error, '普通用户解锁本机不通过').not.toBeNull()
    } else seen.push('解锁本机：没有出现密码框')
  } else seen.push('侧栏没有本机文件夹的解锁入口')

  // 挂载本机文件夹：入口不可用
  await filesWindow(page).getByRole('button', { name: 'New', exact: true }).click()
  const addMountItem = page.getByTestId('files-add-mount')
  if (await addMountItem.isVisible().catch(() => false)) {
    await addMountItem.click()
    const wizard = page.getByTestId('mount-wizard')
    const tab = wizard.getByTestId('mount-tab-file')
    if (await tab.isEnabled()) {
      await tab.click()
      const asked = await sudoDialog(page, 'Continue').isVisible({ timeout: 10_000 }).catch(() => false)
      const error = asked ? await answerSudo(page, a.account.password, 'Continue') : null
      seen.push(`挂载本机文件夹：${asked ? `要了密码，结果 ${error ?? '通过了'}` : '没有要密码'}`)
      expect(asked ? error : 'blocked', '普通用户挂载本机文件夹不通过').not.toBeNull()
      await expect(wizard.getByTestId('mount-browser'), '普通用户看不到本机的文件夹').toHaveCount(0)
    } else seen.push(`挂载本机文件夹：入口不可用（${(await tab.getAttribute('title')) ?? ''}）`)
    await rt.shot(page, '普通用户的挂载向导')
  } else {
    await page.keyboard.press('Escape')
    seen.push('没有「Add mount…」入口')
  }
  rt.note('普通用户看到的', seen.join('\n'))
})

/* ── FILE-08 分享、FILE-09 发布 ─────────────────────────────────── */

async function shareFixture(rt: Rt, base: string) {
  const me = await rt.signIn('owner')
  await openFiles(me.page)
  const folder = await newTestFolder(rt, me.page, base)
  const content = `rtp share ${rt.tag}\n`
  const file = textFile(`${rt.name('note')}.txt`, content)
  await uploadFiles(me.page, [file])
  await waitTransfer(me.page, basename(file))
  return { me, folder, file, name: basename(file), content }
}

test('FILE-08.1 带密码和有效期的分享，不登录能打开', async ({ rt }) => {
  const { me, file, name, content } = await shareFixture(rt, 'rtp-share')
  const password = `rtp-${rt.tag}`
  const url = await createShareLink(me.page, name, { password, expiry: '7d' })
  rt.note('分享链接', url)
  expect(url).toMatch(/^https:\/\/share\.[^/]+\/s\//)
  const { page: visitor, status } = await visitShare(rt, url, password)
  expect(status).toBe(200)
  await expect(visitor.locator('pre'), '输对密码后看到内容').toHaveText(content)
  rt.note('访客页上的文字', (await visitor.locator('body').innerText()).replace(/\s+/g, ' ').slice(0, 500))
  await rt.shot(visitor, '访客页')
  const got = await visitorDownload(rt, visitor)
  expect(got.sha256, '访客下载到的与原件一致').toBe(await sha256File(file))
})

test('FILE-08.2 改动、删除源文件不影响已发出的分享', async ({ rt }) => {
  const { me, file, name, content } = await shareFixture(rt, 'rtp-share-src')
  const url = await createShareLink(me.page, name)
  const { page: visitor } = await visitShare(rt, url)
  await expect(visitor.locator('pre')).toHaveText(content)

  const renamed = `${rt.name('renamed')}.txt`
  await renameItem(me.page, name, renamed)
  await visitor.reload()
  await expect(visitor.locator('pre'), '源文件改名后分享不变').toHaveText(content)

  await deleteItems(me.page, [renamed])
  await visitor.reload()
  await expect(visitor.locator('pre'), '源文件删除后分享不变').toHaveText(content)
  const got = await visitorDownload(rt, visitor)
  expect(got.sha256).toBe(await sha256File(file))
  await rt.shot(visitor, '源文件删除后的访客页')
})

test('FILE-08.3 在“我的内容”里看到所有分享并停止', async ({ rt }) => {
  const { me, folder, name } = await shareFixture(rt, 'rtp-share-mc')
  const url = await createShareLink(me.page, name, { password: `rtp-${rt.tag}` })
  let folderShared = false
  if (!isPhoneView(me.page)) {
    await gotoPath(me.page, parentOf(folder))
    await createShareLink(me.page, tail(folder))
    folderShared = true
  }

  const mc = await openMyContent(me.page, 'links')
  await mc.getByTestId('mc-search').fill(rt.tag)
  await expect(mc.getByTestId('mc-row').filter({ hasText: name }), '文件的分享在列表里').toBeVisible({ timeout: MIN })
  if (folderShared) await expect(mc.getByTestId('mc-row').filter({ hasText: tail(folder) }).first(), '文件夹的分享在列表里').toBeVisible()
  await rt.shot(me.page, '我的内容')

  const detail = await openShareDetail(mc, name)
  await expect(detail.getByTestId('mc-status')).not.toHaveText('Stopped')
  await detail.getByTestId('mc-stop').click()
  await detail.getByTestId('mc-stop-confirm-button').click()
  await expect(detail.getByTestId('mc-status'), '停止后状态是 Stopped').toHaveText('Stopped')
  await rt.shot(me.page, '停止之后')
  const { status } = await visitShare(rt, url)
  expect(status, '停止后链接打不开').toBe(404)
})

test('FILE-08.4 过期以后打不开', async ({ rt }) => {
  const key = `file-08-expiry-${rt.zone}.json`
  const saved = readState<{ url: string; expiresAt: number }>(key)
  if (!saved) {
    const { me, name } = await shareFixture(rt, 'rtp-share-expiry')
    const url = await createShareLink(me.page, name, { expiry: '1d' })
    expect((await visitShare(rt, url)).status).toBe(200)
    const expiresAt = Date.now() + 24 * 60 * MIN + 10 * MIN
    writeState(key, { url, expiresAt })
    return rt.notRun(`已创建 1 天后到期的分享 ${url}，${new Date(expiresAt).toISOString()} 以后再跑本用例检查到期`)
  }
  if (Date.now() < saved.expiresAt) rt.notRun(`分享还没到期，${new Date(saved.expiresAt).toISOString()} 以后再跑`)
  const { page, status } = await visitShare(rt, saved.url)
  await rt.shot(page, '到期以后')
  expect(status, '到期以后链接打不开').toBe(404)
})

test('FILE-09.1 复制到 publish 后有公网地址，删除后失效', async ({ rt }) => {
  const { me, name, content } = await shareFixture(rt, 'rtp-publish')
  const page = me.page
  needDesktop(rt, page, '发布')
  await itemMenu(page, name, 'Copy to…')
  await pickFolder(page, ['publish'], 'Srv')
  expect(batchCount(await waitBatch(page, 10 * MIN), 'succeeded')).toBe(1)
  await closeBatch(page)

  await filesWindow(page).getByRole('button', { name: 'Published', exact: true }).first().click()
  await expect(row(page, name)).toBeVisible({ timeout: MIN })
  const url = await publicUrlOf(page, name)
  await rt.shot(page, '已发布和公网地址')
  rt.note('公网地址', url ?? '（界面上没有）')
  expect(url, '界面上显示公网地址').toMatch(/^https:\/\/public\./)
  const anon = await fetchAnonymously(rt, url!)
  expect(anon.status, '没登录的人能打开').toBe(200)
  expect(anon.body.toString('utf8')).toBe(content)

  await deleteItems(page, [name])
  await expect.poll(async () => (await fetchAnonymously(rt, url!)).status, { timeout: 2 * MIN, message: '删除后地址失效' }).not.toBe(200)
})

/* ── FILE-10 S-DOC、FILE-11 S-MEDIA ─────────────────────────────── */

const ARCHIVE = /\.(zip|7z|tar\.gz|tgz|tar)$/i
const TEXTLIKE = /\.(txt|md|csv)$/i

/** owner 建文件夹，把一组样本（本地路径）逐个上传进去；样本集的子目录不保留，同名的只取一个 */
async function uploadSamples(rt: Rt, base: string, paths: string[]) {
  const me = await rt.signIn('owner')
  await openFiles(me.page)
  const folder = await newTestFolder(rt, me.page, base)
  await uploadFiles(me.page, paths)
  await waitAllTransfers(me.page, paths.length, 60 * MIN)
  for (const path of paths) await expect(row(me.page, basename(path)), `${basename(path)} 上传后名字不变`).toBeVisible()
  return { me, folder }
}

type Outcome = Settled & { name: string; check: string }

test('FILE-10.1 用 Preview 打开 S-DOC 的每个文件', async ({ rt }) => {
  test.setTimeout(120 * MIN)
  const paths = samplesIn(rt.sample('S-DOC'))
  const { me } = await uploadSamples(rt, 'rtp-sdoc', paths)
  const page = me.page
  const results: Outcome[] = []
  for (const path of paths) {
    const name = basename(path)
    const preview = await openInPreview(page, name)
    const settled = await previewSettled(page)
    let check = 'fail'
    if (settled.status === 'archive') check = (await preview.getByTestId('archive-folder').isVisible().catch(() => false)) ? 'ok' : 'archive-error'
    else if (await preview.getByTestId('content-preview-pdf-locked').isVisible().catch(() => false)) check = 'locked'
    else if (settled.status === 'ready') {
      check = 'ok'
      const title = (await preview.getByTestId('content-preview-title').first().innerText().catch(() => name)).trim()
      if (title !== name) check = `标题是 ${title}`
      if (TEXTLIKE.test(name)) {
        const want = firstLine(path)
        if (want && !(await previewText(preview)).includes(want)) check = `内容里没有“${want}”`
      }
    } else if (settled.status === 'error' && ['unsupported', 'corrupted'].includes(settled.errorKind)) {
      const got = await previewDownloadOriginal(rt, page, preview)
      check = got.sha256 === (await sha256File(path)) ? `${settled.errorKind}+download` : `${settled.errorKind}, 下载不一致`
    }
    await rt.shot(page, `预览-${name}`)
    await closePreview(page)
    results.push({ name, ...settled, check })
  }
  rt.note('每个文件的结果', results.map((r) => `${r.name}\t${r.check}\t${r.status}/${r.renderer}/${r.via}\t${(r.ms / 1000).toFixed(1)} s`).join('\n'))
  // unknown.* 是产品不支持的格式，broken.* 是损坏的文件：说明原因并能下载即可
  const bad = results.filter((r) => !['ok', 'locked'].includes(r.check) && !(/\+download$/.test(r.check) && /^(unknown|broken)\./i.test(r.name)))
  expect(bad.map((r) => `${r.name}: ${r.check}（${r.status} ${r.errorKind}）`), '每个文件都能显示；不支持的说明不支持并可下载').toEqual([])
  rt.review('逐张截图对照原件：文字、版式、图片基本一致；中文、日文的文件名和内容不乱码')
})

test('FILE-10.2 压缩包不解压就能浏览和预览里面的文件', async ({ rt }) => {
  test.setTimeout(60 * MIN)
  const paths = samplesIn(rt.sample('S-DOC')).filter((p) => ARCHIVE.test(p) && !/password/i.test(basename(p)))
  if (!paths.length) rt.notRun('S-DOC 里没有压缩包')
  const { me } = await uploadSamples(rt, 'rtp-archive', paths)
  const page = me.page
  const seen: string[] = []
  for (const name of paths.map((p) => basename(p))) {
    await openInPreview(page, name)
    const settled = await previewSettled(page)
    expect(settled.status, `${name} 打开后是压缩包的目录`).toBe('archive')
    const archive = page.getByTestId('archive-preview').last()
    const folder = archive.getByTestId('archive-folder')
    await expect(folder).toBeVisible()
    const members = isPhoneView(page) ? folder.locator('[data-item-key]') : folder.locator('[role="cell"][aria-label]')
    await expect(members.first()).toBeVisible()
    const shown = isPhoneView(page) ? await members.allInnerTexts() : await members.evaluateAll((els) => els.map((el) => el.getAttribute('aria-label') ?? ''))
    seen.push(`${name}: ${shown.join(', ')}`)
    expect(shown.join(''), `${name} 里的文件名没有乱码`).not.toContain('�')
    await rt.shot(page, `压缩包-${name}`)

    // 打开里面的第一个文件（有扩展名的那一项）
    const index = shown.findIndex((n) => /\.[a-z0-9]{1,5}$/i.test(n.split('\n')[0]))
    if (index >= 0) {
      const member = members.nth(index)
      if (isPhoneView(page)) await member.click()
      else await member.dblclick()
      const inner = archive.getByTestId('content-preview')
      await expect(inner).toBeVisible({ timeout: MIN })
      await expect(inner, `${name} 里的文件能预览`).toHaveAttribute('data-status', /^(ready|error)$/, { timeout: 5 * MIN })
      expect(await inner.getAttribute('data-status')).toBe('ready')
      await rt.shot(page, `压缩包里的文件-${name}`)
    }
    await closePreview(page)
  }
  rt.note('压缩包里看到的文件', seen.join('\n'))
})

test('FILE-10.3 带密码的 PDF 和压缩包', async ({ rt }) => {
  test.setTimeout(30 * MIN)
  const paths = samplesIn(rt.sample('S-DOC')).filter((p) => /password/i.test(basename(p)))
  if (!paths.length) rt.notRun('S-DOC 里没有带密码的文件')
  const { me } = await uploadSamples(rt, 'rtp-locked', paths)
  const page = me.page
  for (const path of paths) {
    const name = basename(path)
    const preview = await openInPreview(page, name)
    const settled = await previewSettled(page)
    if (settled.status === 'archive') {
      // 压缩包：输入密码后能看到并预览里面的文件
      const archive = page.getByTestId('archive-preview').last()
      const ask = archive.getByTestId('archive-enter-password')
      if (await ask.isVisible().catch(() => false)) await ask.click()
      else {
        const members = isPhoneView(page) ? archive.locator('[data-item-key]') : archive.locator('[role="cell"][aria-label]')
        await expect(members.first()).toBeVisible()
        if (isPhoneView(page)) await members.first().click()
        else await members.first().dblclick()
      }
      const dialog = page.getByTestId('archive-password')
      await expect(dialog, `${name} 要求输入密码`).toBeVisible({ timeout: MIN })
      await dialog.getByTestId('archive-password-input').fill(SAMPLE_PASSWORD)
      await dialog.getByTestId('archive-password-submit').click()
      await expect(dialog).toBeHidden({ timeout: MIN })
      await expect(archive.getByTestId('archive-folder').or(archive.getByTestId('content-preview')).first(), `${name} 输入密码后能看到里面的文件`).toBeVisible({ timeout: MIN })
      await expect(archive.getByTestId('archive-error')).toHaveCount(0)
      await rt.shot(page, `输入密码后-${name}`)
    } else {
      // PDF：说明有密码，可以下载
      await expect(preview.getByTestId('content-preview-pdf-locked'), `${name} 说明有密码`).toBeVisible()
      await rt.shot(page, `带密码的 PDF-${name}`)
      const got = await previewDownloadOriginal(rt, page, preview)
      expect(got.sha256, `${name} 能下载原文件`).toBe(await sha256File(path))
    }
    await closePreview(page)
  }
})

const IMAGE = /\.(jpe?g|png|gif|webp|svg|avif|tiff?|heic|heif|dng|cr2|cr3|nef|arw|raf|orf|rw2)$/i
const MEDIA = /\.(mp3|wav|flac|m4a|aac|ogg|opus|mp4|m4v|mkv|avi|webm|mov)$/i

test('FILE-11.1 用 Preview 打开 S-MEDIA 的每个文件', async ({ rt }) => {
  test.setTimeout(120 * MIN)
  const paths = samplesIn(rt.sample('S-MEDIA'))
  const { me } = await uploadSamples(rt, 'rtp-smedia', paths)
  const page = me.page
  const h264 = await canPlayH264(page)
  const results: Outcome[] = []
  for (const path of paths) {
    const name = basename(path)
    const preview = await openInPreview(page, name)
    const settled = await previewSettled(page, 10 * MIN)
    let check = settled.status === 'ready' ? 'ok' : `${settled.status} ${settled.errorKind}`
    try {
      if (settled.status === 'ready' && IMAGE.test(name)) {
        const image = settled.renderer === 'svg' ? null : await shownImage(preview)
        const portrait = uprightPortrait(path)
        if (image) check = portrait !== null && image.height > image.width !== portrait ? '方向不对' : `ok ${image.width.toFixed(0)}×${image.height.toFixed(0)}`
      } else if (settled.status === 'ready' && MEDIA.test(name)) {
        const played = await playMedia(page, preview)
        check = `ok 播放到 ${played.playedTo.toFixed(1)} s，快进到 ${played.seekedTo.toFixed(1)} s`
      }
    } catch (error) {
      check = `显示或播放失败：${String(error).split('\n')[0]}`
    }
    await rt.shot(page, `预览-${name}`)
    await closePreview(page)
    results.push({ name, ...settled, check })
  }
  rt.note('每个文件的结果', results.map((r) => `${r.name}\t${r.check}\t${r.renderer}/${r.via}\t${(r.ms / 1000).toFixed(1)} s`).join('\n'))
  const bad = results.filter((r) => !r.check.startsWith('ok'))
  if (bad.length && !h264) rt.note('浏览器', '这个浏览器没有 H.264 解码，视频的失败可能来自测试浏览器，换装了 Google Chrome 的环境复核')
  expect(bad.map((r) => `${r.name}: ${r.check}`), '每个文件都能显示或播放').toEqual([])
  rt.review('逐张截图看图片的方向和颜色（含 HDR）与原件一致；在手机上用手指拖动进度条能跳到对应位置')
})

test('FILE-11.2 iPhone 的 HEIC 和 HEVC 转换后显示，下载到的是原文件', async ({ rt }) => {
  test.setTimeout(60 * MIN)
  const paths = samplesIn(rt.sample('S-MEDIA')).filter((p) => /\.(heic|heif|mov)$/i.test(p))
  if (!paths.length) rt.notRun('S-MEDIA 里没有 iPhone 的 HEIC 或 MOV 样本')
  const { me } = await uploadSamples(rt, 'rtp-iphone', paths)
  const page = me.page
  for (const path of paths) {
    const name = basename(path)
    const preview = await openInPreview(page, name)
    const settled = await previewSettled(page, 10 * MIN)
    rt.note(`${name} 的预览`, JSON.stringify(settled))
    expect(settled.status, `${name} 能显示：${JSON.stringify(settled)}`).toBe('ready')
    if (/\.mov$/i.test(name)) await playMedia(page, preview)
    else {
      const image = await shownImage(preview)
      if (/portrait|竖/i.test(name)) expect(image.height, `${name} 竖拍的方向正确`).toBeGreaterThan(image.width)
    }
    await rt.shot(page, `预览-${name}`)
    const got = await previewDownloadOriginal(rt, page, preview)
    expect(got.sha256, `${name} 下载到的是原文件`).toBe(await sha256File(path))
    await closePreview(page)
  }
  rt.review('HDR 照片的亮度和颜色与在 iPhone 上看到的基本一致')
})

/* ── FILE-12 Preview 缓存 ───────────────────────────────────────── */

test('FILE-12.1 第二次打开和复制到别处后打开都不用再等转换', async ({ rt }) => {
  test.setTimeout(120 * MIN)
  const copy = uniqueVideoCopy(rt.sample('S-BIG/convert-hevc.mov'), rt.tag)
  try {
    const me = await rt.signIn('owner')
    const page = me.page
    needDesktop(rt, page, 'Preview 缓存')
    await openFiles(page)
    const folder = await newTestFolder(rt, page, 'rtp-cache')
    const name = basename(copy)
    await uploadFiles(page, [copy])
    await waitTransfer(page, name, 60 * MIN)

    const open = async (label: string) => {
      await openInPreview(page, name)
      const settled = await previewSettled(page, 60 * MIN)
      expect(settled.status, `${label}：${JSON.stringify(settled)}`).toBe('ready')
      rt.timing(label, settled.ms, { phases: settled.phases.join('>'), via: settled.via })
      await rt.shot(page, label)
      await closePreview(page)
      return settled
    }
    const first = await open('第一次打开（要转换）')
    if (first.via !== 'pipeline') rt.notApplicable(`这个浏览器能直接播放 ${name}，不需要转换：换一个要转换的浏览器或样本`)
    const second = await open('第二次打开')

    const other = rt.name('rtp-cache-copy')
    await gotoPath(page, parentOf(folder))
    await newFolder(page, other)
    await gotoPath(page, folder)
    await itemMenu(page, name, 'Copy to…')
    await pickFolder(page, [other])
    expect(batchCount(await waitBatch(page, 30 * MIN), 'succeeded')).toBe(1)
    await closeBatch(page)
    await gotoPath(page, `${parentOf(folder)}/${other}`)
    const copied = await open('复制到别处后打开')

    if (first.ms < 5_000) rt.review(`第一次转换只用了 ${(first.ms / 1000).toFixed(1)} 秒，快慢差别不明显：人看计时，必要时换更大的样本`)
    else {
      expect(second.ms, '第二次明显更快').toBeLessThan(first.ms / 2)
      expect(copied.ms, '复制到别处后打开也不用再等转换').toBeLessThan(first.ms / 2)
    }
  } finally {
    dropCopy(copy)
  }
})

test('FILE-12.3 没有权限的人不能借缓存看到内容', async ({ rt }) => {
  test.setTimeout(30 * MIN)
  rt.need('user1')
  const sample = rt.sample('S-MEDIA/video/iphone-hevc.mov')
  const owner = await rt.signIn('owner')
  needDesktop(rt, owner.page, 'Preview 缓存')
  await openFiles(owner.page)
  const folder = await newTestFolder(rt, owner.page, 'rtp-cache-acl')
  await uploadFiles(owner.page, [sample])
  await waitTransfer(owner.page, basename(sample))
  await openInPreview(owner.page, basename(sample))
  expect((await previewSettled(owner.page, 30 * MIN)).status, '所有者先打开一次，生成缓存').toBe('ready')
  await closePreview(owner.page)

  const a = await rt.signIn('user1')
  await previewPath(a.page, `${folder}/${basename(sample)}`)
  const settled = await previewSettled(a.page, 5 * MIN)
  rt.note('没有权限的用户打开同一路径', JSON.stringify(settled))
  await rt.shot(a.page, '没有权限的用户')
  expect(settled.status, '没有权限的用户看不到内容').toBe('error')
  await expect(previewRoot(a.page).getByTestId('content-preview-video')).toHaveCount(0)
})
