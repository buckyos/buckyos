/**
 * 系统配置（cases/sys.md、cases/sso.md）的公共步骤：用户与 Agent、系统用户组、设置、应用服务、安装 pikg、我的网络的联系人。
 * 用户旅程也从这里取：createUser(rt, me, { type })、signInWith(rt, user)、openSettings(page, 'Sign-in & Sharing') 等。
 *
 * 全部是用户在界面上的操作。选择器跟随在真实 Zone 上验证过的 DV（src/frame/desktop/tests/dv/local-user、
 * users-agents-role、my-network、hybrid-sso-federation），其余按当前源码的 data-testid 和 ARIA。
 * 界面语言跟账号的语言设置走，按文字找的地方用 T() 同时认英文和中文。
 *
 * 脚本建的用户、组、联系人分组，名字都带 rt.tag；只删自己建的。
 */
import { mkdirSync, writeFileSync } from 'node:fs'
import { dirname } from 'node:path'
import { deflateSync } from 'node:zlib'
import { expect, type BrowserContext, type Locator, type Page } from '@playwright/test'
import { hostOf, zoneKey, zoneOf, type Account } from './env.ts'
import { appRoot } from './msg.ts'
import { openApp, type Rt, type Session } from './rt.ts'
import { chooseFromDevice } from './ws.ts'

/** 一个界面文字的几种语言写法，整段匹配。例如 T('Next', '下一步')。 */
export function T(...names: string[]): RegExp {
  return new RegExp(`^\\s*(${names.map((n) => n.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|')})\\s*$`)
}

/* ── 名字 ─────────────────────────────────────────────────────── */

let counter = 0

/** 本次用例的用户名：小写，带 rt.tag。用户名规则是 1～64 个字母、数字、_、-、.，存成小写。 */
export function userName(rt: Rt, base = 'rtpu'): string {
  counter += 1
  return `${base}${counter}-${rt.tag}`.toLowerCase()
}

/** 系统用户组的组 ID：小写字母开头，只有 a-z、0-9、_、-，最多 32 个字符（rt.name() 的结果不一定满足）。 */
export function groupIdOf(rt: Rt, base = 'g'): string {
  counter += 1
  return `${base}${counter}-${rt.tag}`.toLowerCase().replace(/[^a-z0-9_-]/g, '').slice(0, 32)
}

/** 脚本建的账号用的密码：每次不同，不少于 8 位。 */
export function newPassword(rt: Rt): string {
  return `Rtp-${rt.tag}-${Math.random().toString(36).slice(2, 8)}`
}

/* ── 登录和退出 ───────────────────────────────────────────────── */

export type CreatableType = 'user' | 'limited'

/** 脚本建的账号 */
export interface ZoneUser extends Account {
  displayName: string
  type: CreatableType | 'admin'
  zone: string
}

/** 用一个账号（不一定是配置里的角色）登录后的会话 */
export interface UserSession {
  context: BrowserContext
  page: Page
  account: Account
  zone: string
  origin: string
}

/** 登录页上填用户名、密码，点「登录」。 */
async function fillLogin(page: Page, account: Account) {
  await page.getByLabel(T('Username', '用户名')).fill(account.user)
  await page.getByLabel(T('Password', '密码')).fill(account.password)
  await page.getByRole('button', { name: T('Sign In', '登录') }).click()
}

/**
 * 用任意账号走真实登录页登录（rt.signIn 只认配置里的角色）。在新的浏览器上下文里，等于一台新设备。
 * 等到桌面出现；受限账号如果被带到受限首页，也算登录成功。
 */
export async function signInWith(rt: Rt, account: Account, zone = zoneKey): Promise<UserSession> {
  const origin = zoneOf(zone).url
  const context = await rt.newContext(zone)
  const page = await context.newPage()
  await page.goto(`${origin}/`)
  await fillLogin(page, account)
  await expect(page.getByRole('button', { name: 'BuckyOS' }).first().or(page.getByTestId('restricted-home'))).toBeVisible({ timeout: 60_000 })
  return { context, page, account, zone, origin }
}

export interface SignInAttempt {
  ok: boolean
  /** 登录页上的错误提示；成功时为空 */
  error: string
  page: Page
}

/** 在新的浏览器上下文里试着登录，返回成没成功和界面上的错误提示。用来验证“旧密码失效”“删掉的人进不来”。 */
export async function trySignIn(rt: Rt, account: Account, zone = zoneKey): Promise<SignInAttempt> {
  const context = await rt.newContext(zone)
  const page = await context.newPage()
  await page.goto(`${zoneOf(zone).url}/`)
  await fillLogin(page, account)
  const desktop = page.getByRole('button', { name: 'BuckyOS' }).first().or(page.getByTestId('restricted-home'))
  const error = page.getByTestId('login-error')
  await expect(desktop.or(error).first()).toBeVisible({ timeout: 60_000 })
  if (await error.isVisible()) return { ok: false, error: (await error.innerText()).trim(), page }
  return { ok: true, error: '', page }
}

/** 任务栏头像卡片上的「退出登录」。 */
export async function signOut(page: Page) {
  await page.getByRole('button', { name: 'BuckyOS' }).first().hover()
  await page.getByTestId('taskbar-profile-card').getByRole('button', { name: T('Log out', '退出登录') }).click()
  await expect(page.getByLabel(T('Username', '用户名'))).toBeVisible({ timeout: 60_000 })
}

/** 管理员密码确认框：出现带密码框的对话框时填上密码，回车提交。 */
export async function confirmSudo(page: Page, password: string, timeout = 30_000) {
  const dialog = page.getByRole('dialog').filter({ has: page.locator('input[type="password"]') }).last()
  await expect(dialog).toBeVisible({ timeout })
  await dialog.locator('input[type="password"]').first().fill(password)
  await dialog.locator('input[type="password"]').first().press('Enter')
  await expect(dialog).toHaveCount(0, { timeout: 60_000 })
}

/** 下一个浏览器原生对话框（confirm/prompt）的处理：返回它的文字。prompt 时填 answer。 */
export function nextNativeDialog(page: Page, answer?: string): Promise<string> {
  return new Promise((done) => {
    page.once('dialog', (dialog) => {
      const message = dialog.message()
      void (answer === undefined ? dialog.accept() : dialog.accept(answer)).finally(() => done(message))
    })
  })
}

/* ── 用户与 Agent ─────────────────────────────────────────────── */

/** 打开「用户与 Agent」，等列表出来。 */
export async function openUsersAgents(page: Page): Promise<Locator> {
  if (!(await page.getByTestId('window-users-agents').count())) await openApp(page, 'users-agents')
  const root = await appRoot(page, 'users-agents')
  await expect(root.locator('[data-entity-id]').first()).toBeVisible({ timeout: 60_000 })
  return root
}

/** 列表里点一个用户（脚本建的用户 ID 就是 data-entity-id），等详情页的标题出来。 */
export async function openUser(root: Locator, userId: string, displayName?: string) {
  await root.locator(`[data-entity-id="${userId}"]`).first().click()
  if (displayName) await expect(root.getByRole('heading', { name: displayName })).toBeVisible({ timeout: 30_000 })
}

/** 自己的资料页：列表里自己那张卡片（data-entity-id 是自己的用户 ID）。 */
export async function openSelf(root: Locator, userId: string) {
  await root.locator(`[data-entity-id="${userId}"]`).first().click()
  await expect(root.getByRole('button', { name: T('Copy DID', '复制 DID') }).first()).toBeVisible({ timeout: 30_000 })
}

export interface CreateUserOptions {
  type?: CreatableType
  /** 用户名的前缀，默认 rtpu */
  base?: string
  /** 勾上的系统用户组（显示名） */
  groups?: string[]
}

export interface CreatedUser extends ZoneUser {
  /** 向导最后一步列出的这个账号能用的应用（原文） */
  review: string
}

/**
 * 管理员在「用户与 Agent」里直接添加一个本地用户：「添加用户」，填用户名、显示名称、初始密码，选用户类型，
 * 「下一步」，「创建用户」，输入管理员密码确认。停在新用户的详情页。
 */
export async function createUser(rt: Rt, admin: Session | UserSession, options: CreateUserOptions = {}): Promise<CreatedUser> {
  const page = admin.page
  const type = options.type ?? 'user'
  const user = userName(rt, options.base)
  const password = newPassword(rt)
  const displayName = `RTP ${user}`
  const root = await openUsersAgents(page)
  await root.getByLabel(T('Add User', '添加用户')).click()
  await root.getByLabel(T('Local username', '本地用户名')).fill(user)
  await root.getByLabel(T('Display name', '显示名称')).fill(displayName)
  await root.getByLabel(T('Initial password', '初始密码')).fill(password)
  await root.getByLabel(T('Confirm password', '确认密码')).fill(password)
  await root.getByLabel(T('User type', '用户类型')).selectOption(type)
  for (const group of options.groups ?? []) await root.getByTestId('new-user-groups').getByLabel(group, { exact: true }).check()
  await root.getByRole('button', { name: T('Next', '下一步') }).click()
  const create = root.getByRole('button', { name: T('Create User', '创建用户') })
  await expect(create).toBeVisible()
  const review = (await create.locator('xpath=ancestor::form[1]').innerText().catch(() => '')).trim()
  await create.click()
  await confirmSudo(page, admin.account.password)
  await expect(root.getByRole('heading', { name: displayName })).toBeVisible({ timeout: 60_000 })
  return { user, password, displayName, type, zone: admin.zone, review }
}

/** 详情页的「账号类型」改成 admin/user/limited；界面会先问一句，确认。 */
export async function setAccountType(page: Page, root: Locator, userId: string, displayName: string, type: 'admin' | 'user' | 'limited') {
  await openUser(root, userId, displayName)
  const select = root.getByTestId('user-account-admin').getByLabel(T('Account type', '账号类型'))
  const asked = nextNativeDialog(page)
  await select.selectOption(type)
  await asked
  await expect(select).toHaveValue(type, { timeout: 30_000 })
}

/**
 * 详情页的「移除用户」：浏览器先问一句（返回这句话，里面说明数据怎么处理），再输入管理员密码。
 * 只用在脚本自己建的用户上。
 */
export async function removeUser(page: Page, root: Locator, user: ZoneUser, adminPassword: string): Promise<string> {
  await openUser(root, user.user, user.displayName)
  const asked = nextNativeDialog(page)
  await root.getByTestId('local-user-delete').click()
  const explanation = await asked
  await confirmSudo(page, adminPassword)
  await expect(root.locator(`[data-entity-id="${user.user}"]`)).toHaveCount(0, { timeout: 60_000 })
  return explanation
}

/** 「已删除用户」里把它恢复成原账号。 */
export async function restoreUser(page: Page, root: Locator, userId: string, adminPassword: string) {
  await root.getByTestId('users-agents-deleted-users').click()
  const row = root.getByTestId('deleted-users-page').locator(`[data-user-id="${userId}"]`)
  await expect(row).toBeVisible({ timeout: 30_000 })
  const asked = nextNativeDialog(page)
  await row.getByRole('button', { name: T('Restore original account', '恢复原账号') }).click()
  await asked
  await confirmSudo(page, adminPassword)
  await expect(row).toHaveCount(0, { timeout: 60_000 })
}

/** 自己资料页上的 DID：用户在「用户与 Agent」的“我”页面上看到、复制给别人的那一个。另开一页读取。 */
export async function didOf(session: { context: BrowserContext; origin: string }): Promise<string> {
  const page = await session.context.newPage()
  try {
    await page.goto(`${session.origin}/app/users-agents/self`)
    const copy = page.getByRole('button', { name: T('Copy DID', '复制 DID') }).first()
    await expect(copy).toBeVisible({ timeout: 60_000 })
    const did = (await copy.locator('xpath=preceding-sibling::code[1]').innerText()).trim()
    expect(did).toMatch(/^did:/)
    return did
  } finally {
    await page.close()
  }
}

/* ── DID 联合登录 ─────────────────────────────────────────────── */

export interface Consent {
  did: string
  target: string
  name: string
  /** 确认页上整块的文字：对方会得到哪些信息 */
  text: string
}

/**
 * 在别的 Zone 的页面上用 DID 登录：「继续」（DID 已经填好时不改），跳到自己的 Zone；那里没登录就先登录，
 * 停在确认页（「登录到其它 Zone」），返回确认页上的内容。默认取消“记住此选择”，让下一轮执行还能看到确认页。
 * 由调用方截图后点「同意并继续」（sso-federate-approve）。
 */
export async function reachConsent(page: Page, home: Account, homeHost: string, options: { did?: string; remember?: boolean } = {}): Promise<Consent> {
  const didField = page.getByTestId('sso-did-input')
  await expect(didField).toBeVisible({ timeout: 60_000 })
  if (options.did && (await didField.isEnabled())) await didField.fill(options.did)
  await page.getByTestId('sso-did-submit').click()
  await page.waitForURL((url) => url.host === homeHost, { timeout: 60_000 })
  const username = page.getByLabel(T('Username', '用户名'))
  const consent = page.getByTestId('sso-federate-consent')
  await expect(username.or(consent).first()).toBeVisible({ timeout: 60_000 })
  if (await username.isVisible()) await fillLogin(page, home)
  await expect(consent).toBeVisible({ timeout: 60_000 })
  if (!options.remember) await page.getByTestId('sso-federate-remember').getByRole('checkbox').uncheck()
  const text = async (id: string) => ((await page.getByTestId(id).innerText().catch(() => '')) || '').trim()
  return { did: await text('sso-federate-did'), target: await text('sso-federate-target'), name: await text('sso-federate-name'), text: await text('sso-federate-consent') }
}

/* ── 系统用户组 ───────────────────────────────────────────────── */

export interface UserGroup {
  id: string
  name: string
}

/** 「用户与 Agent」→「系统用户组」 */
export async function openUserGroups(page: Page): Promise<Locator> {
  const root = await openUsersAgents(page)
  await root.getByTestId('users-agents-user-groups').click()
  const groups = root.getByTestId('user-groups-page')
  await expect(groups).toBeVisible({ timeout: 30_000 })
  return groups
}

export function groupCard(groups: Locator, id: string): Locator {
  return groups.locator(`[data-testid="user-group"][data-group-id="${id}"]`)
}

/** 新建用户组：填「组 ID」「名称」，点「新建用户组」。 */
export async function createUserGroup(rt: Rt, page: Page, name = `RTP group ${rt.tag}`): Promise<UserGroup> {
  const groups = await openUserGroups(page)
  const id = groupIdOf(rt)
  const form = groups.getByTestId('user-group-create')
  await form.getByLabel(T('Group ID', '组 ID')).fill(id)
  await form.getByLabel(T('Name', '名称')).fill(name)
  await form.getByRole('button', { name: T('Create group', '新建用户组') }).click()
  await expect(groupCard(groups, id)).toBeVisible({ timeout: 30_000 })
  return { id, name }
}

/** 组卡片上的「添加成员…」里选一个账号（按用户 ID），等他的名片出现在成员里。 */
export async function addGroupMember(page: Page, group: UserGroup, user: Pick<ZoneUser, 'user' | 'displayName'>) {
  const card = groupCard(await openUserGroups(page), group.id)
  await card.getByLabel(T(`Add a member to ${group.name}`, `向 ${group.name} 添加成员`)).selectOption(user.user)
  await expect(card.getByLabel(T(`Remove ${user.displayName}`, `移出 ${user.displayName}`))).toBeVisible({ timeout: 30_000 })
}

/** 成员名片上的 ×（「移出 {成员}」） */
export async function removeGroupMember(page: Page, group: UserGroup, memberName: string) {
  const card = groupCard(await openUserGroups(page), group.id)
  const remove = card.getByLabel(T(`Remove ${memberName}`, `移出 ${memberName}`))
  await remove.click()
  await expect(remove).toHaveCount(0, { timeout: 30_000 })
}

export async function renameUserGroup(page: Page, group: UserGroup, name: string): Promise<UserGroup> {
  const card = groupCard(await openUserGroups(page), group.id)
  const asked = nextNativeDialog(page, name)
  await card.getByLabel(T(`Rename ${group.name}`, `重命名 ${group.name}`)).click()
  await asked
  await expect(card).toContainText(name, { timeout: 30_000 })
  return { id: group.id, name }
}

export async function deleteUserGroup(page: Page, group: UserGroup) {
  const groups = await openUserGroups(page)
  const asked = nextNativeDialog(page)
  await groupCard(groups, group.id).getByLabel(T(`Delete ${group.name}`, `删除 ${group.name}`)).click()
  await asked
  await expect(groupCard(groups, group.id)).toHaveCount(0, { timeout: 30_000 })
}

/* ── 设置 ─────────────────────────────────────────────────────── */

/** 设置里各页在导航上的名字（英文、中文） */
export const SETTINGS_SECTIONS = {
  general: ['General', '通用'],
  storage: ['Storage', '存储空间'],
  zone: ['Zone Config', 'Zone 配置'],
  privacy: ['Privacy', '隐私'],
  filePermissions: ['File Permissions', '文件权限'],
  sso: ['Sign-in & Sharing', '登录与分享'],
  extTools: ['Extension Tools', '扩展工具'],
  developer: ['Developer Mode', '开发者模式'],
} as const

/** 打开设置并切到一页。section 是 SETTINGS_SECTIONS 的键，或界面上的名字。 */
export async function openSettings(page: Page, section: keyof typeof SETTINGS_SECTIONS | string): Promise<Locator> {
  if (!(await page.getByTestId('window-settings').count())) await openApp(page, 'settings')
  const root = await appRoot(page, 'settings')
  const names: readonly string[] = section in SETTINGS_SECTIONS ? SETTINGS_SECTIONS[section as keyof typeof SETTINGS_SECTIONS] : [section]
  await root.getByRole('button', { name: T(...names) }).first().click()
  return root
}

/* ── 所有应用 ─────────────────────────────────────────────────── */

/** 任务栏「所有应用」里列出的应用名字。 */
export async function allAppNames(page: Page): Promise<string[]> {
  const rail = page.getByTestId('mobile-taskbar')
  if (await rail.count()) {
    if ((await rail.getAttribute('data-open')) !== 'true') await page.getByRole('button', { name: 'BuckyOS' }).first().click()
    await rail.getByTestId('taskbar-all-apps').click()
  } else {
    const taskbar = page.getByTestId('desktop-taskbar')
    if ((await taskbar.getAttribute('aria-hidden')) === 'true') await page.getByTestId('desktop-taskbar-avatar').click()
    await page.getByTestId('taskbar-all-apps').click()
  }
  const items = page.locator('[data-testid^="all-apps-item-"]')
  await expect(items.first()).toBeVisible({ timeout: 30_000 })
  const names = (await items.allInnerTexts()).map((text) => text.trim()).filter(Boolean)
  await page.keyboard.press('Escape')
  return names
}

/* ── 打开一个应用的地址 ───────────────────────────────────────── */

export interface UrlVisit {
  /** 打开了应用本身：HTTP 状态正常，没有被带到登录页，页面上有 marker（给了的话） */
  opened: boolean
  /** 被带到了 Zone 的登录页 */
  login: boolean
  status: number | null
  finalUrl: string
  text: string
}

/** 在一个浏览器上下文里打开应用的地址，看用户看到的是应用、登录页还是错误页。 */
export async function visit(context: BrowserContext, url: string, marker?: RegExp | string): Promise<UrlVisit> {
  const page = await context.newPage()
  try {
    const response = await page.goto(url, { waitUntil: 'domcontentloaded', timeout: 60_000 }).catch(() => null)
    await page.waitForLoadState('networkidle', { timeout: 15_000 }).catch(() => {})
    const login = await page.getByLabel(T('Username', '用户名')).isVisible().catch(() => false)
    const status = response?.status() ?? null
    const text = (await page.locator('body').innerText().catch(() => '')).slice(0, 2000)
    const markerSeen = marker === undefined ? true : typeof marker === 'string' ? text.includes(marker) : marker.test(text)
    return { opened: status !== null && status < 400 && !login && markerSeen, login, status, finalUrl: page.url(), text }
  } finally {
    await page.close()
  }
}

/** 没有登录的浏览器（隐身窗口）里打开地址 */
export async function visitLoggedOut(rt: Rt, url: string, marker?: RegExp | string): Promise<UrlVisit> {
  return visit(await rt.newContext(), url, marker)
}

/* ── 应用服务 ─────────────────────────────────────────────────── */

/** 打开「应用服务」，等首页出来。 */
export async function openAppService(page: Page): Promise<Locator> {
  if (!(await page.getByTestId('window-app-service').count())) await openApp(page, 'app-service')
  const root = await appRoot(page, 'app-service')
  await expect(root.getByRole('button', { name: T('Add app', '添加应用') }).first()).toBeVisible({ timeout: 60_000 })
  return root
}

/** 应用服务首页上这个应用的卡片（按显示名找） */
export function appCard(root: Locator, showName: string): Locator {
  return root.getByTestId(/^app-service-card-/).filter({ hasText: showName })
}

/** 有没有装着这个应用 */
export async function hasInstalledApp(page: Page, showName: string): Promise<boolean> {
  const root = await openAppService(page)
  await root.getByTestId(/^app-service-card-/).first().waitFor({ timeout: 15_000 }).catch(() => {})
  return (await appCard(root, showName).count()) > 0
}

/** 打开应用的详情页（从首页的卡片进去）。 */
export async function openAppDetail(page: Page, showName: string): Promise<Locator> {
  const root = await openAppService(page)
  const back = root.getByRole('button', { name: T('Back to applications', '返回应用列表') })
  if (await back.isVisible()) await back.click()
  const card = appCard(root, showName)
  await expect(card.first()).toBeVisible({ timeout: 60_000 })
  await card.first().click()
  await expect(root.getByTestId('app-service-runtime-status')).toBeVisible({ timeout: 60_000 })
  return root
}

/** 详情页「运行信息」里的 endpoint：用户打开这个应用的地址。 */
export async function appAddress(detail: Locator): Promise<string> {
  const value = detail.locator('dt', { hasText: /^endpoint$/ }).locator('xpath=following-sibling::dd[1]')
  await expect(value).toBeVisible({ timeout: 30_000 })
  return (await value.innerText()).trim()
}

/** 详情页上的运行状态文字，例如 Running normally、Not started */
export async function appStatus(detail: Locator): Promise<string> {
  return (await detail.getByTestId('app-service-runtime-status').innerText()).trim()
}

export const RUNNING = T('Running normally', '运行正常')
export const STOPPED = T('Not started', '未启动')

/** 详情页顶部的「启动」或「停止」，等运行状态变过去。 */
export async function setAppRunning(detail: Locator, run: boolean, timeout = 300_000) {
  const button = detail.getByRole('button', { name: run ? T('Start', '启动') : T('Stop', '停止') })
  await expect(button).toBeEnabled({ timeout: 60_000 })
  await button.click()
  await expect(detail.getByTestId('app-service-runtime-status')).toHaveText(run ? RUNNING : STOPPED, { timeout })
}

export type AvailabilityPreset = 'owner' | 'selected' | 'public'

/** 详情页「访问范围」选一个预设：只有我 / 指定的人或组 / 所有人含访客。 */
export async function setAvailability(detail: Locator, preset: AvailabilityPreset) {
  const section = detail.getByTestId('app-service-availability')
  await expect(section).toBeVisible({ timeout: 30_000 })
  await section.getByTestId(`app-service-availability-preset-${preset}`).click()
  await expect(section).toHaveAttribute('data-preset', preset, { timeout: 30_000 })
  await expect(section.getByTestId('app-service-availability-failed')).toHaveCount(0)
}

/** 「指定的人或组」下面「添加人或组…」：who 是 `user:<用户 ID>` 或 `group:<组 ID>`。 */
export async function addAvailability(detail: Locator, who: `user:${string}` | `group:${string}`) {
  const section = detail.getByTestId('app-service-availability')
  await section.getByTestId('app-service-availability-add').selectOption(who)
  const id = who.startsWith('user:') ? who.slice(5) : who
  await expect(section.locator(`[data-testid="app-service-availability-entry"][data-id="${id}"]`)).toBeVisible({ timeout: 30_000 })
}

/** 删掉「指定的人或组」里的一项（data-id：用户 ID 或 group:<组 ID>） */
export async function removeAvailability(detail: Locator, id: string) {
  const entry = detail.getByTestId('app-service-availability').locator(`[data-testid="app-service-availability-entry"][data-id="${id}"]`)
  await entry.getByTestId('app-service-availability-remove').click()
  await expect(entry).toHaveCount(0, { timeout: 30_000 })
}

/** 当前的访问范围预设，用来在用例结束时改回去 */
export async function availabilityPreset(detail: Locator): Promise<AvailabilityPreset> {
  return ((await detail.getByTestId('app-service-availability').getAttribute('data-preset')) ?? 'owner') as AvailabilityPreset
}

/** 卸载：「卸载…」，选保留或删除数据，「卸载」，输入管理员密码。等界面说“这个应用已卸载”。 */
export async function uninstallApp(page: Page, showName: string, keepData: boolean, adminPassword: string) {
  const detail = await openAppDetail(page, showName)
  await detail.getByTestId('app-service-uninstall').click()
  const dialog = page.getByTestId('app-service-uninstall-dialog')
  await expect(dialog).toBeVisible()
  await dialog.getByTestId(keepData ? 'app-service-uninstall-retain' : 'app-service-uninstall-delete').click()
  await dialog.getByTestId('app-service-uninstall-confirm').click()
  await confirmSudo(page, adminPassword)
  await expect(detail.getByTestId('app-service-uninstalled')).toBeVisible({ timeout: 600_000 })
}

/* ── 安装 pikg ────────────────────────────────────────────────── */

export interface InstallerTrust {
  source: string
  signer: string
  security: string
  risk: string
  /** 风险等级（data-risk）：low / medium / high */
  riskLevel: string
  permissions: string
}

/**
 * 应用服务「添加应用」→「选择安装包」→ 系统选择框「从当前设备选择文件」选 pikg。
 * 停在安装对话框的第一屏（包是什么、从哪来、谁签的、风险、要哪些权限），返回这些行的文字。
 */
export async function openInstaller(page: Page, pikg: string): Promise<InstallerTrust> {
  const root = await openAppService(page)
  await root.getByRole('button', { name: T('Add app', '添加应用') }).first().click()
  await root.getByTestId('app-service-pick-package').click()
  await chooseFromDevice(page, pikg)
  const dialog = page.getByTestId('app-installer-dialog')
  const trust = dialog.getByTestId('app-installer-trust')
  await expect(trust).toBeVisible({ timeout: 300_000 })
  const row = async (id: string) => ((await dialog.getByTestId(id).innerText().catch(() => '')) || '').trim()
  return {
    source: await row('app-installer-source'),
    signer: await row('app-installer-signer'),
    security: await row('app-installer-security-level'),
    risk: await row('app-installer-risk-level'),
    riskLevel: (await trust.getAttribute('data-risk')) ?? '',
    permissions: await row('app-installer-permissions'),
  }
}

export interface InstallOptions {
  /** 安装计划里不勾的可选权限（按界面上这一项的文字找，例如 Send you notifications） */
  withoutPermissions?: (string | RegExp)[]
  timeout?: number
}

/**
 * 接着 openInstaller：「查看安装计划」，按需去掉可选权限，「确认并安装」，管理员授权，等安装完成（出现「打开应用」）。
 * 中途要求再批准一次时点「批准并继续」，再输一次密码。
 */
export async function finishInstall(page: Page, adminPassword: string, options: InstallOptions = {}) {
  const dialog = page.getByTestId('app-installer-dialog')
  await dialog.getByTestId('app-installer-configure').click()
  const plan = dialog.getByTestId('app-installer-plan')
  await expect(plan).toBeVisible({ timeout: 60_000 })
  for (const name of options.withoutPermissions ?? []) {
    const box = plan.getByRole('checkbox', { name })
    await expect(box).toBeEnabled()
    await box.uncheck()
  }
  await dialog.getByTestId('app-installer-submit').click()
  await confirmSudo(page, adminPassword)
  const open = page.getByRole('button', { name: T('Open app', '打开应用') })
  const approve = page.getByTestId('app-installer-approve')
  const deadline = Date.now() + (options.timeout ?? 900_000)
  while (Date.now() < deadline) {
    await expect(open.or(approve).first()).toBeVisible({ timeout: deadline - Date.now() })
    if (await open.isVisible()) return
    await approve.click()
    await confirmSudo(page, adminPassword)
  }
  throw new Error('安装没有在时限内完成')
}

/* ── 我的网络 ─────────────────────────────────────────────────── */

/** 「我的网络」→「好友」里点开一个人的详情 */
export async function openContact(root: Locator, name: string): Promise<Locator> {
  await root.getByTestId('nav-friends').click()
  const person = root.getByTestId('my-network-person').filter({ hasText: name }).first()
  await expect(person).toBeVisible({ timeout: 60_000 })
  await person.getByRole('button').first().click()
  const detail = root.getByTestId('contact-detail')
  await expect(detail).toBeVisible({ timeout: 30_000 })
  return detail
}

/** 「新建分组」：起名，「选择成员」，点这些人，「创建分组」。停在这个分组的列表。 */
export async function createCollection(root: Locator, name: string, members: string[]) {
  await root.getByTestId('my-network-create-collection').click()
  const nameDialog = root.getByRole('dialog', { name: T('New collection', '新建分组') })
  await nameDialog.getByLabel(T('Collection name', '分组名称')).fill(name)
  await nameDialog.getByRole('button', { name: T('Choose members', '选择成员') }).click()
  const picker = root.getByRole('dialog').filter({ hasText: name })
  for (const member of members) await picker.getByRole('button', { name: member, exact: true }).click()
  await picker.getByRole('button', { name: T('Create collection', '创建分组') }).click()
  await expect(root.getByTestId('my-network-list-title')).toHaveText(name, { timeout: 30_000 })
}

/** 联系人详情上的关系操作（data-action：unfriend、remove_contact、remove_from_collection、block）。有确认框时勾上“我明白”再确认。 */
export async function relationAction(page: Page, detail: Locator, action: 'unfriend' | 'remove_contact' | 'remove_from_collection' | 'block') {
  await detail.getByTestId('relation-actions').locator(`[data-action="${action}"]`).click()
  const confirm = page.getByTestId('network-confirm')
  if (await confirm.isVisible({ timeout: 5_000 }).catch(() => false)) {
    if ((await confirm.getAttribute('data-strength')) === 'strong') await confirm.getByRole('checkbox').last().check()
    await page.getByTestId('network-confirm-submit').click()
  }
  await expect(detail.getByTestId('relation-actions-error')).toHaveCount(0)
}

/* ── 小工具 ───────────────────────────────────────────────────── */

/** 当前 Zone 的主机名，例如 alice.web3.buckyos.ai（应用地址、公开主页按它拼） */
export function zoneHost(zone = zoneKey): string {
  return hostOf(zone)
}

/** 一张 64×64 的纯色 PNG，做头像用，写到这个用例的输出目录。颜色每次不同，换头像后看得出变了。 */
export function avatarPng(rt: Rt, rgb: [number, number, number] = [40 + Math.floor(Math.random() * 180), 90, 200]): string {
  const size = 64
  const row = Buffer.concat([Buffer.from([0]), Buffer.from(Array.from({ length: size }, () => rgb).flat())])
  const ihdr = Buffer.alloc(13)
  ihdr.writeUInt32BE(size, 0)
  ihdr.writeUInt32BE(size, 4)
  ihdr.set([8, 2, 0, 0, 0], 8)
  const png = Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    pngChunk('IHDR', ihdr),
    pngChunk('IDAT', deflateSync(Buffer.concat(Array.from({ length: size }, () => row)))),
    pngChunk('IEND', Buffer.alloc(0)),
  ])
  const file = rt.info.outputPath('avatar.png')
  mkdirSync(dirname(file), { recursive: true })
  writeFileSync(file, png)
  return file
}

function pngChunk(type: string, data: Buffer): Buffer {
  const head = Buffer.alloc(8)
  head.writeUInt32BE(data.length, 0)
  head.write(type, 4, 'ascii')
  const crc = Buffer.alloc(4)
  crc.writeUInt32BE(crc32(Buffer.concat([head.subarray(4), data])), 0)
  return Buffer.concat([head, data, crc])
}

function crc32(bytes: Buffer): number {
  let crc = 0xffffffff
  for (const byte of bytes) {
    crc ^= byte
    for (let k = 0; k < 8; k += 1) crc = crc & 1 ? (crc >>> 1) ^ 0xedb88320 : crc >>> 1
  }
  return (crc ^ 0xffffffff) >>> 0
}
