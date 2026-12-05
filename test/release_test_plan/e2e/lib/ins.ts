/**
 * 安装、激活和账号（INS）的公共部分：
 * - S-OLD 数据集（计划 §5.4）的清单：在旧版本上准备数据的人照 cases/ins.md 的“S-OLD 数据集”写，
 *   升级或迁移以后 specs/s-old.spec.ts 照它逐类核对。
 * - 版本号、Files、MessageHub 里几个反复用到的用户动作。
 *
 * 清单在 runs/<run>/s-old.json，一个文件里放这次执行的全部数据集，按 release.env.json 里的 Zone 键分开：
 * 升级机 U1…U5、更早版本的升级机 U1-<版本>、迁移的 L1。格式见 cases/ins.md。
 *
 * 选择器取自 Desktop 的 data-testid 和 en-US 文案（脚本的界面语言是 en-US），与 src/frame/desktop/tests/dv/ 下
 * 在真实 Zone 上跑过的用例一致。
 */
import { existsSync, readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { expect, type Locator, type Page } from '@playwright/test'
import { runDir, type Role } from './env.ts'
import { appRoot, history, messageWith, openChat, openMessageHub } from './msg.ts'
import { openApp, sha256File } from './rt.ts'

/* ── S-OLD 清单 ────────────────────────────────────────────────── */

/** 这一份数据给哪条计划项用：覆盖安装上一个版本、从更早的版本覆盖安装、系统迁移 */
export type SoldItem = 'INS-10' | 'INS-11' | 'INS-22'

/** Files 里 home 下的一个文件 */
export interface SoldFile {
  /** 谁的 home；默认 owner */
  user?: Role
  /** home 下的文件夹，一层一个名字，例如 ["rtp-sold", "项目资料"]；放在 home 根上时写 [] */
  folder: string[]
  name: string
  bytes: number
  sha256: string
}

/** 会话里的一个附件 */
export interface SoldAttachment {
  name: string
  /** 文件附件的 sha256：核对时点「下载」，比对内容 */
  sha256?: string
  /** 图片：消息里直接显示，核对它显示出来了 */
  image?: boolean
  /** 同一条消息里的文字；会话很长时用它在会话里搜到这条消息 */
  near?: string
}

/** 一个会话（单聊、群或和 Agent 的会话）里应当还在的内容 */
export interface SoldConversation {
  user?: Role
  /** 对方：联系人的显示名、群名或 Agent 的显示名（会话列表里看到的名字） */
  name: string
  /** 对方的 DID；列表里找不到时用它在「发起聊天」里精确找到对方 */
  did?: string
  /** 会话里应当还在的文字，每条取消息里的一段（不跨行） */
  texts: string[]
  attachments?: SoldAttachment[]
  /** 群：成员的显示名 */
  members?: string[]
}

export interface SoldWorkspace {
  user?: Role
  name: string
  /** 打开工作区时显示的那张画布上应当还在的文字 */
  texts: string[]
}

export interface SoldApp {
  /** 「所有应用」里显示的名字 */
  name: string
  /** 应用 ID（「所有应用」里那一项的 data-app-id，第三方应用是它的实例 ID）；不写时按名字在「所有应用」里找 */
  id?: string
  /** 准备数据时它是运行着还是被停止了 */
  state?: 'running' | 'stopped'
}

export interface SoldUser {
  /** 「用户与 Agent」里显示的名字 */
  name: string
  /** 用户类型 */
  kind?: 'admin' | 'user' | 'limited'
}

export interface SoldUserGroup {
  name: string
  /** 成员在用户组卡片上显示的名字 */
  members: string[]
}

export interface SoldAi {
  /** 加过的 Provider 在 AI 中心「提供商」里显示的名字 */
  providers: string[]
  /** 改过的路由：用途 ID（例如 llm.chat）→ 指定的模型（「路由管理」卡片上「模型」一栏的文字） */
  routes: Array<{ usecase: string; model: string; profile?: 'zone' | 'self' }>
}

/** 发出去的地址：分享链接、Public 文件、HomeStation 主页、已发布的工作区 */
export interface SoldLink {
  kind: 'share' | 'public' | 'homestation' | 'aiws'
  url: string
  /** 打开后页面上应当看到的文字（文件里的一句、帖子里的一句） */
  text: string
  /** 分享设了密码时的密码（测试数据，不是账号密码） */
  password?: string
  /** 链接指向一个文件时它的 sha256：页面上有「Download」的话核对内容 */
  sha256?: string
}

export interface SoldPost {
  user?: Role
  text: string
}

export interface SoldSet {
  /** 这一份数据给哪条计划项用 */
  item: SoldItem
  /** 准备数据时的版本：设置里显示的「BuckyOS 版本」和「构建版本」，写成 0.7.0+build261027 */
  from: string
  /** 平台和形态，例如 “Windows amd64 Desktop Lite” */
  platform: string
  /** 结果记在计划的哪个环境上：U1 记作 Z1，L1 记作 迁移目标机 */
  env: string
  seededAt: string
  seededBy: string
  files: SoldFile[]
  chats: SoldConversation[]
  groups: SoldConversation[]
  agents: SoldConversation[]
  workspaces: SoldWorkspace[]
  apps: SoldApp[]
  users: SoldUser[]
  userGroups: SoldUserGroup[]
  ai: SoldAi
  links: SoldLink[]
  posts: SoldPost[]
  /** 迁移：恢复前「这份备份」里列出的“在这里运行不了”的应用（名字或 ID）；核对时只看它们还在、不要求能运行 */
  notRunnable?: string[]
  /** 旧版本上没有、做不了的类别，以及原因；核对时这些类别记为跳过 */
  missing?: Partial<Record<SoldCategory, string>>
}

export interface SoldManifest {
  schema: 'rtp-s-old/1'
  sets: Record<string, SoldSet>
}

export const soldFile = resolve(runDir, 's-old.json')

export const SOLD_CATEGORIES = ['files', 'chats', 'groups', 'agents', 'workspaces', 'apps', 'users', 'userGroups', 'ai', 'links', 'posts'] as const
export type SoldCategory = (typeof SOLD_CATEGORIES)[number]

/** 读清单；没有文件时返回 null。格式不对直接报错，不悄悄跳过。 */
export function loadSold(): SoldManifest | null {
  if (!existsSync(soldFile)) return null
  const manifest = JSON.parse(readFileSync(soldFile, 'utf8')) as SoldManifest
  if (manifest.schema !== 'rtp-s-old/1') throw new Error(`${soldFile} 的 schema 不是 rtp-s-old/1`)
  for (const [key, set] of Object.entries(manifest.sets ?? {})) {
    if (!['INS-10', 'INS-11', 'INS-22'].includes(set.item)) throw new Error(`${soldFile} 里 ${key} 的 item 不是 INS-10、INS-11、INS-22 之一`)
    for (const category of SOLD_CATEGORIES) {
      if (category === 'ai') {
        if (!set.ai || !Array.isArray(set.ai.providers) || !Array.isArray(set.ai.routes)) throw new Error(`${soldFile} 里 ${key} 的 ai 要有 providers 和 routes 两个数组`)
      } else if (!Array.isArray(set[category])) throw new Error(`${soldFile} 里 ${key} 缺 ${category}（没有就写 []，并在 missing 里写原因）`)
    }
  }
  return manifest
}

/** 一份空的数据集，给脚本新建（INS-22.2 在演练环境上） */
export function emptySet(item: SoldItem, from: string, platform: string, env: string, seededBy: string): SoldSet {
  return {
    item, from, platform, env, seededAt: new Date().toISOString(), seededBy,
    files: [], chats: [], groups: [], agents: [], workspaces: [], apps: [], users: [], userGroups: [],
    ai: { providers: [], routes: [] }, links: [], posts: [],
  }
}

/* ── 版本号 ────────────────────────────────────────────────────── */

export interface ShownVersion {
  /** 「BuckyOS 版本」，例如 0.7.0 */
  version: string
  /** 「构建版本」，例如 build261202.main.abcdef123456；没有时是 — */
  build: string
  /** 「发布通道」 */
  channel: string
}

/**
 * 被测版本，写成 0.7.0+build261202：环境变量 RTP_VERSION，没有就用 runs/<run>/freeze.json 的 version（rtp.py freeze --version）。
 * 都没有时返回 null，用例改由人看截图核对。
 */
export function expectedVersion(): string | null {
  if (process.env.RTP_VERSION) return process.env.RTP_VERSION.trim()
  const freeze = resolve(runDir, 'freeze.json')
  if (!existsSync(freeze)) return null
  const version = (JSON.parse(readFileSync(freeze, 'utf8')) as { version?: string }).version?.trim()
  return version || null
}

/**
 * 打开「设置」，读「通用」页「软件信息」里的版本。
 * 设置把运行时的版本串在 “+” 处拆开：0.7.0+build261202.main.abc (nightly) 显示成
 * 「BuckyOS 版本」0.7.0、「构建版本」build261202.main.abc、「发布通道」nightly（src/kernel/buckyos-api/src/system_config.rs）。
 */
export async function readVersion(page: Page): Promise<ShownVersion> {
  await openApp(page, 'settings')
  const root = await appRoot(page, 'settings')
  const info = root.getByTestId('settings-software-info')
  if (!(await info.isVisible().catch(() => false))) {
    // 设置记住了上次的页面：回到「通用」
    await root.getByRole('button', { name: 'General', exact: true }).first().click()
  }
  await expect(info.getByText('BuckyOS Version', { exact: true })).toBeVisible({ timeout: 60_000 })
  const value = async (label: string) => (await info.getByText(label, { exact: true }).locator('xpath=following-sibling::span[1]').innerText()).trim()
  return { version: await value('BuckyOS Version'), build: await value('Build Version'), channel: await value('Release Channel') }
}

/** 显示的版本和期望的是否一致；一致返回 null，不一致返回说明。期望写成 0.7.0 或 0.7.0+build261202。 */
export function versionProblem(shown: ShownVersion, expected: string): string | null {
  const [base, build] = expected.split('+')
  if (shown.version !== base) return `「BuckyOS 版本」显示 ${shown.version}，被测版本是 ${base}`
  if (build && !shown.build.startsWith(build)) return `「构建版本」显示 ${shown.build}，被测版本是 ${build}`
  return null
}

export function versionText(shown: ShownVersion): string {
  return `${shown.version}+${shown.build}（${shown.channel}）`
}

/* ── 桌面 ──────────────────────────────────────────────────────── */

/** 打开任务栏的「所有应用」面板（不点任何一项），返回面板。 */
export async function openAllApps(page: Page): Promise<Locator> {
  const rail = page.getByTestId('mobile-taskbar')
  if (await rail.count()) {
    if ((await rail.getAttribute('data-open')) !== 'true') await page.getByRole('button', { name: 'BuckyOS' }).first().click()
    await rail.getByTestId('taskbar-all-apps').click()
  } else {
    const taskbar = page.getByTestId('desktop-taskbar')
    if ((await taskbar.getAttribute('aria-hidden')) === 'true') await page.getByTestId('desktop-taskbar-avatar').click()
    await page.getByTestId('taskbar-all-apps').click()
  }
  const panel = page.getByTestId('all-apps-panel')
  await expect(panel).toBeVisible({ timeout: 30_000 })
  return panel
}

/** 「所有应用」里名字是 name 的那一项的应用 ID；没有时返回 null。面板留着开着。 */
export async function appIdByName(page: Page, name: string): Promise<string | null> {
  const panel = await openAllApps(page)
  const item = panel.locator('[data-testid^="all-apps-item-"]').filter({ hasText: name }).first()
  if (!(await item.waitFor({ timeout: 15_000 }).then(() => true, () => false))) return null
  return item.getAttribute('data-app-id')
}

/* ── Files ─────────────────────────────────────────────────────── */

/**
 * 打开「文件」，在地址栏（Ctrl+L）输入 /home/<用户名>/<文件夹…>，等列表加载完。返回 Files 的窗口。
 * 用地址栏而不是一层层双击：列表是虚拟滚动的，文件多时双击找不到。
 */
export async function openFolder(page: Page, user: string, folder: string[]): Promise<Locator> {
  if (!(await page.getByTestId('window-files').count())) await openApp(page, 'files')
  const win = await appRoot(page, 'files')
  const browser = win.getByTestId('filebrowser')
  await expect(browser).toBeVisible({ timeout: 60_000 })
  await browser.focus()
  await page.keyboard.press('Control+l')
  const input = win.getByRole('textbox', { name: 'Path', exact: true })
  await input.fill(['', 'home', user, ...folder].join('/'))
  await input.press('Enter')
  await expect(win.locator('[data-pane="left"]')).toHaveAttribute('data-list-status', 'ready', { timeout: 60_000 })
  return win
}

/** 列表里名字是 name 的那一格 */
export function fileCell(win: Locator, name: string): Locator {
  return win.getByRole('cell', { name, exact: true }).first()
}

/** 右键文件 →「Download」，等浏览器下载完，存到 saveTo，返回 sha256。 */
export async function downloadFile(page: Page, win: Locator, name: string, saveTo: string, timeout = 900_000): Promise<string> {
  const cell = fileCell(win, name)
  await expect(cell).toBeVisible({ timeout: 60_000 })
  await cell.click({ button: 'right' })
  const download = page.waitForEvent('download', { timeout })
  await page.getByRole('menuitem', { name: 'Download', exact: true }).click()
  await (await download).saveAs(saveTo)
  return sha256File(saveTo)
}

/* ── MessageHub ────────────────────────────────────────────────── */

function escapeRegExp(text: string) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

/**
 * 在 MessageHub 的会话列表里按名字打开一个会话（单聊、群、Agent 都可以）。
 * 列表里一眼看不到时用列表上方的搜索；还找不到、又给了 DID 时用「发起聊天」。
 */
export async function openConversation(page: Page, name: string, did?: string): Promise<Locator> {
  const hub = await openMessageHub(page)
  const row = hub.getByRole('button', { name: new RegExp(`^${escapeRegExp(name)}`) }).first()
  if (!(await row.waitFor({ timeout: 10_000 }).then(() => true, () => false))) {
    const toggle = hub.getByTestId('entity-search-toggle')
    if (await toggle.isVisible().catch(() => false)) await toggle.click()
    const input = hub.getByTestId('entity-search-input')
    if (await input.isVisible().catch(() => false)) await input.fill(name)
  }
  if (await row.waitFor({ timeout: 20_000 }).then(() => true, () => false)) await row.click()
  else if (did) await openChat(page, did, { did })
  else throw new Error(`MessageHub 的会话列表里找不到「${name}」`)
  await expect(history(page)).toBeVisible({ timeout: 60_000 })
  return hub
}

/**
 * 在当前会话里找到带这段文字的消息。不在眼前时用会话里的搜索（会往前读更早的历史，并把找到的消息滚到眼前）。
 * 找不到就失败。搜索栏留着，核对完调用 closeSearch。
 */
export async function findMessage(page: Page, text: string, timeout = 90_000): Promise<Locator> {
  const target = messageWith(page, text).first()
  if (await target.waitFor({ timeout: 10_000 }).then(() => true, () => false)) return target
  const input = page.getByTestId('conversation-search-input').filter({ visible: true }).first()
  if (!(await input.isVisible().catch(() => false))) await page.getByTestId('conversation-search-open').filter({ visible: true }).first().click()
  await input.fill(text)
  await expect(target, `会话里搜不到“${text}”`).toBeVisible({ timeout })
  return target
}

/** 关掉会话里的搜索栏（开着的话） */
export async function closeSearch(page: Page) {
  const close = page.getByTestId('conversation-search-close').filter({ visible: true }).first()
  if (await close.isVisible().catch(() => false)) await close.click()
}
