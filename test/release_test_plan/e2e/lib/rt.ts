/**
 * 脚本用例的公共部分。每个用例：
 *
 *   import { test, expect } from '../lib/rt.ts'
 *   test('FILE-01.1 上传、下载一个文件', async ({ rt }) => {
 *     const me = await rt.signIn('owner')          // 走真实登录页
 *     ...
 *     await rt.shot(me.page, '下载完成')           // 证据：截图
 *     rt.timing('上传 2 GB', ms)                   // 证据：计时
 *   })
 *
 * 标题以用例编号开头（见 cases/README.md）；用例编号的前缀就是它验证的计划项，另外带到的计划项用 rt.covers()。
 * 结论由 lib/reporter.ts 写进 runs/<run>/auto/，rtp.py report 汇总。
 */
import { createHash } from 'node:crypto'
import { createReadStream, existsSync } from 'node:fs'
import { resolve } from 'node:path'
import { test as base, expect, type Browser, type BrowserContext, type BrowserContextOptions, type Page, type TestInfo } from '@playwright/test'
import { accountOf, hasAccount, hostOf, runEnv, samplesRoot, zoneKey, zoneOf, type Account, type Role } from './env.ts'

export { expect }

export interface Session {
  context: BrowserContext
  page: Page
  account: Account
  role: Role | 'other'
  zone: string
  /** 这个 Zone 的入口，例如 https://alice.web3.buckyos.ai */
  origin: string
}

export interface SignInOptions {
  /** 登录哪个 Zone 的账号，默认当前 Zone（RTP_ZONE） */
  zone?: string
  /** 覆盖这个设备的上下文选项，例如用手机视口再登录一次 */
  context?: BrowserContextOptions
  /** 登录后不等桌面出现（例如受限用户、要验证登录失败的用例） */
  noDesktop?: boolean
}

const CONTEXT_KEYS = ['viewport', 'screen', 'userAgent', 'deviceScaleFactor', 'isMobile', 'hasTouch', 'locale', 'timezoneId', 'colorScheme'] as const

export class Rt {
  private contexts: BrowserContext[] = []
  private shots = 0
  readonly tag: string

  constructor(private browser: Browser, readonly info: TestInfo) {
    this.tag = `rtp${Date.now().toString(36)}`
  }

  /** 当前 Zone 的代号，例如 Z1 */
  get zone(): string {
    return zoneKey
  }

  /** 这次运行用的浏览器或设备（Playwright 的 project 名） */
  get device(): string {
    return this.info.project.name
  }

  get isPhone(): boolean {
    return Boolean(this.info.project.use.isMobile)
  }

  /** 带上本次用例标记的名字，方便在界面里找到、事后清理 */
  name(base: string): string {
    return `${base}-${this.tag}`
  }

  /** 新开一个浏览器上下文，等于一台新设备或一个隐身窗口；带上项目的设备参数 */
  async newContext(zone = zoneKey, extra: BrowserContextOptions = {}): Promise<BrowserContext> {
    const use = this.info.project.use as Record<string, unknown>
    const options: BrowserContextOptions = { acceptDownloads: true, locale: 'en-US' }
    for (const key of CONTEXT_KEYS) if (use[key] !== undefined) (options as Record<string, unknown>)[key] = use[key]
    options.ignoreHTTPSErrors = Boolean(zoneOf(zone).insecure)
    const context = await this.browser.newContext({ ...options, ...extra })
    this.contexts.push(context)
    return context
  }

  /**
   * 带本地存储目录的上下文，关掉再打开时浏览器的数据还在（离线用例要它）。只支持 Chromium；
   * 同一个 dir 第二次打开就是“关掉浏览器再打开”。dir 默认放在这个用例的输出目录里。
   */
  async newPersistentContext(zone = zoneKey, dir = this.info.outputPath('profile'), extra: BrowserContextOptions = {}): Promise<BrowserContext> {
    const type = this.browser.browserType()
    if (type.name() !== 'chromium') this.notApplicable('需要 Chromium 的持久化浏览器数据')
    const use = this.info.project.use as Record<string, unknown>
    const options: Record<string, unknown> = { acceptDownloads: true, locale: 'en-US', ignoreHTTPSErrors: Boolean(zoneOf(zone).insecure) }
    for (const key of CONTEXT_KEYS) if (use[key] !== undefined) options[key] = use[key]
    const args = ((use.launchOptions as { args?: string[] } | undefined)?.args) ?? []
    const context = await type.launchPersistentContext(dir, { ...options, ...extra, args })
    this.contexts.push(context)
    return context
  }

  /** 走 Zone 的真实登录页登录，等到看见桌面。 */
  async signIn(role: Role = 'owner', options: SignInOptions = {}): Promise<Session> {
    const zone = options.zone ?? zoneKey
    this.need(role, zone)
    return this.signInAs(accountOf(role, zone), { ...options, zone }, role)
  }

  /** 用任意账号登录，例如用例自己建的用户。 */
  async signInAs(account: Account, options: SignInOptions = {}, role: Role | 'other' = 'other'): Promise<Session> {
    const zone = options.zone ?? zoneKey
    const origin = zoneOf(zone).url
    const context = await this.newContext(zone, options.context)
    const page = await context.newPage()
    await page.goto(`${origin}/`)
    await page.getByLabel('Username', { exact: true }).fill(account.user)
    await page.getByLabel('Password', { exact: true }).fill(account.password)
    await page.getByRole('button', { name: 'Sign In', exact: true }).click()
    if (!options.noDesktop) {
      await expect(page.getByRole('button', { name: 'BuckyOS' }).first()).toBeVisible({ timeout: 60_000 })
      await this.expectEnglishUi(page, account.user)
    }
    return { context, page, account, role, zone, origin }
  }

  /**
   * 脚本按英文界面写。界面语言是账号的设置，跟着账号走：这个账号在中文、日文的浏览器上第一次登录过，或在「设置」里改过，
   * 脚本看到的界面也跟着变。不是英文时记 NOT_RUN，免得后面一串找不到按钮的失败（environment.md §2.8）。
   */
  private async expectEnglishUi(page: Page, user: string) {
    // 桌面读完账号的外观设置后记下这个键，界面语言也在这时换好；等不到（没有这个同步的版本）就不查
    const synced = await page
      .waitForFunction(() => localStorage.getItem('buckyos.desktop.appearance-owner.v1') !== null, null, { timeout: 15_000 })
      .then(() => true, () => false)
    if (!synced) return
    const locale = await page.evaluate(() => localStorage.getItem('buckyos.prototype.locale.v1') || document.documentElement.lang)
    if (locale && !/^en\b/i.test(locale)) {
      this.notRun(`账号 ${user} 的界面语言是 ${locale}。脚本按英文界面写：先在「设置」里把这个账号的语言改成 English，跑完再改回（environment.md §2.8）`)
    }
  }

  /** 账号不在配置里时，这个用例记为 NOT_RUN。 */
  need(role: Role, zone = zoneKey) {
    if (!hasAccount(role, zone)) this.notRun(`Zone ${zone} 没有配置 ${role} 账号`)
  }

  /** 截图并作为证据附在结果上 */
  async shot(page: Page, label: string, options: { fullPage?: boolean } = {}) {
    this.shots += 1
    const file = this.info.outputPath(`${String(this.shots).padStart(2, '0')}-${label.replace(/[\\/:*?"<>|\s]+/g, '_')}.png`)
    await page.screenshot({ path: file, fullPage: options.fullPage ?? false })
    await this.info.attach(label, { path: file, contentType: 'image/png' })
    return file
  }

  /** 把文件作为证据附上：下载到的文件、导出的 PDF、Agent 的回答文本等 */
  async evidence(label: string, file: string, contentType = 'application/octet-stream') {
    await this.info.attach(label, { path: file, contentType })
  }

  async note(label: string, text: string) {
    await this.info.attach(label, { body: text, contentType: 'text/plain' })
  }

  /** 计时，写进报告（§5.5 的速度基线、旅程用时） */
  timing(label: string, ms: number, detail: Record<string, unknown> = {}) {
    this.info.annotations.push({ type: 'timing', description: JSON.stringify({ label, ms, ...detail }) })
    console.log(`[timing] ${label}: ${(ms / 1000).toFixed(1)} s ${Object.keys(detail).length ? JSON.stringify(detail) : ''}`)
  }

  /** 这个用例另外带到的计划项 */
  covers(...items: string[]) {
    for (const item of items) this.info.annotations.push({ type: 'covers', description: item })
  }

  /** 脚本走完了，但通过标准里有要人看证据才能判的部分；报告里记为待复核 */
  review(what: string) {
    this.info.annotations.push({ type: 'review', description: what })
  }

  /** 没法执行（缺凭据、缺样本、产品在这个形态上不提供），记为 NOT_RUN */
  notRun(reason: string): never {
    this.info.annotations.push({ type: 'verdict', description: `NOT_RUN: ${reason}` })
    base.skip(true, reason)
    throw new Error('unreachable')
  }

  /**
   * 这个用例在当前访问端上不适用（例如只在 Chromium 上能做的剪贴板、离线用例；桌面才有的操作）。
   * 记为 N/A，不参与结论；这个环境的结论由适用的访问端给出。
   */
  notApplicable(reason: string): never {
    this.info.annotations.push({ type: 'verdict', description: `NA: ${reason}` })
    base.skip(true, reason)
    throw new Error('unreachable')
  }

  /** 执行了，但外部原因让结果不可信（外部网站、模型服务抖动），记为 INCONCLUSIVE */
  inconclusive(reason: string): never {
    this.info.annotations.push({ type: 'verdict', description: `INCONCLUSIVE: ${reason}` })
    base.skip(true, reason)
    throw new Error('unreachable')
  }

  /** 样本文件的绝对路径；样本缺失时 NOT_RUN */
  sample(path: string): string {
    const file = resolve(samplesRoot(), path)
    if (!existsSync(file)) this.notRun(`缺样本 ${path}（在 ${samplesRoot()} 下）`)
    return file
  }

  async close() {
    for (const context of this.contexts.reverse()) await context.close().catch(() => {})
  }
}

export const test = base.extend<{ rt: Rt }>({
  rt: async ({ browser }, use, testInfo) => {
    const rt = new Rt(browser, testInfo)
    testInfo.annotations.push({ type: 'env', description: JSON.stringify({ run: runEnv.run, zone: zoneKey, host: hostOf(), platform: zoneOf(zoneKey).platform ?? '', device: testInfo.project.name }) })
    await use(rt)
    await rt.close()
  },
})

export async function sha256File(path: string): Promise<string> {
  const hash = createHash('sha256')
  await new Promise<void>((done, fail) => createReadStream(path).on('data', chunk => hash.update(chunk)).on('end', done).on('error', fail))
  return hash.digest('hex')
}

/** 从桌面打开一个应用：没有桌面快捷方式的应用从任务栏的“所有应用”里打开。 */
export async function openApp(page: Page, appId: string) {
  const rail = page.getByTestId('mobile-taskbar')
  if (await rail.count()) {
    if ((await rail.getAttribute('data-open')) !== 'true') await page.getByRole('button', { name: 'BuckyOS' }).first().click()
    await rail.getByTestId('taskbar-all-apps').click()
  } else {
    const taskbar = page.getByTestId('desktop-taskbar')
    if ((await taskbar.getAttribute('aria-hidden')) === 'true') await page.getByTestId('desktop-taskbar-avatar').click()
    await page.getByTestId('taskbar-all-apps').click()
  }
  const item = page.getByTestId(`all-apps-item-${appId}`)
  await expect(item).toBeVisible()
  await item.click()
}
