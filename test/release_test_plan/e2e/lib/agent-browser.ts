/**
 * Agent 浏览器的公共步骤（AI-30～AI-32，也给 J-18～J-20 用）：打开它、回主页、加来源、等通知、
 * 在 HomeStation 里看来源的文章、交一个话题给 Agent 跟进、建秘密花园、打开花园的地址。
 *
 *   const { page } = await rt.signIn('owner')
 *   await openAgentBrowser(page)
 *   await showHome(page)
 *   const before = await notifyIds(page)
 *   await addRecommended(page, 'news-yahoo-co-jp')
 *   const notice = await waitNotify(page, before, ['Yahoo'], 45 * 60_000)
 *
 * 全部走界面，判定也只看界面。选择器取自 src/frame/desktop/src/app/agent-browser/ 和 app/homestation/ 的
 * data-testid，与 src/frame/desktop/tests/dv/agent-browser*.spec.ts 验证过的真实 Zone 用例一致。
 * 文案按 en-US 写（脚本的浏览器语言）。
 */
import { expect, type BrowserContext, type Locator, type Page } from '@playwright/test'
import { runEnv, zoneKey, zoneOf, type Account } from './env.ts'
import { openApp } from './rt.ts'

/** release.env.json 的 extra.agentBrowser（都可以不写） */
export interface AgentBrowserExtra {
  /** AI-30.1 一键加入的推荐来源 ID，默认 news-yahoo-co-jp（外语） */
  recommended?: string
  /** AI-30.2 自己输入的网站，默认 https://www.theguardian.com/world */
  site?: string
  /** AI-31.1 每天出一期的话题（一句话） */
  topicDaily?: string
  /** AI-31.1 有进展就更新同一张的话题（一句话） */
  topicSeason?: string
}

export function agentBrowserExtra(): AgentBrowserExtra {
  return (runEnv.extra?.agentBrowser ?? {}) as AgentBrowserExtra
}

/** 用例建的东西名字里带的标记（rt.name / rt.tag 的格式），用来在界面里认出最新的一个 */
const TAG = /rtp[0-9a-z]{6,}/

/** 名字里标记最大（最近建的）那一个；没有带标记的返回 undefined */
export function newestTagged(names: string[]): string | undefined {
  return names.filter(name => TAG.test(name)).sort((a, b) => (TAG.exec(a)![0] < TAG.exec(b)![0] ? -1 : 1)).pop()
}

export const abRoot = (page: Page) => page.getByTestId('agent-browser')

export async function isPhoneLayout(page: Page): Promise<boolean> {
  return (await abRoot(page).getAttribute('data-form-factor')) === 'mobile'
}

/**
 * 打开 Agent 浏览器。出现“用哪个 Agent 的浏览器”时选名字是 agentName 的（默认环境配置里的 agent），
 * 没有配置就选第一个。等它不再是 pending。
 */
export async function openAgentBrowser(page: Page, agentName = zoneOf(zoneKey).agent): Promise<Locator> {
  const root = abRoot(page)
  if (!(await root.isVisible().catch(() => false))) await openApp(page, 'agent-browser')
  const empty = page.getByTestId('agent-browser-empty')
  await expect(root.or(empty).or(page.getByTestId('agent-browser-error')).first()).toBeVisible({ timeout: 60_000 })
  if (await empty.isVisible()) throw new Error(`Agent 浏览器说还没有 Agent：${await empty.innerText()}`)
  const failed = page.getByTestId('agent-browser-error')
  if (await failed.isVisible()) throw new Error(`Agent 浏览器读不到 Agent：${await failed.innerText()}`)
  const picker = page.getByTestId('ab-agent-picker')
  if (await picker.waitFor({ timeout: 5_000 }).then(() => true, () => false)) {
    const items = picker.locator('.ab-picker-item')
    const item = agentName ? items.filter({ has: page.locator('.ab-list-title', { hasText: agentName }) }).first() : items.first()
    await expect(item, `Agent 浏览器里没有 Agent“${agentName ?? ''}”`).toBeVisible({ timeout: 30_000 })
    await item.click()
  }
  await expect(root).toHaveAttribute('data-agent', /.+/, { timeout: 60_000 })
  await expect(root).not.toHaveAttribute('data-view', 'pending', { timeout: 60_000 })
  return root
}

/** 回到 Agent 浏览器的主页（桌面上是左上角的「主页」；手机上点标题拉出标签页，再点主页） */
export async function showHome(page: Page) {
  const root = abRoot(page)
  if ((await root.getAttribute('data-view')) !== 'home') {
    if (await isPhoneLayout(page)) {
      await page.getByTestId('mobile-header-title-button').click()
      await page.getByTestId('ab-tab-home-open').click()
    } else {
      await page.getByTestId('ab-home-button').click()
    }
  }
  await expect(root).toHaveAttribute('data-view', 'home', { timeout: 30_000 })
  await expect(page.getByTestId('ab-home-sources')).toBeVisible({ timeout: 60_000 })
  // 来源要从 Zone 读出来：读完是列表、开始页或失败提示
  await expect(page.getByTestId('ab-source-list').or(page.getByTestId('ab-site-start')).or(page.getByTestId('ab-site-failed')).first()).toBeVisible({ timeout: 60_000 })
}

/** 在 Agent 的浏览器里打开一个网址（地址栏输入、回车），等屏幕上出现页面 */
export async function openSite(page: Page, url: string) {
  const address = (await isPhoneLayout(page)) ? page.getByTestId('mobile-header-address').locator('input') : page.getByTestId('ab-address-input')
  await address.click()
  await address.fill(url)
  await address.press('Enter')
  await expect(abRoot(page)).toHaveAttribute('data-view', 'page', { timeout: 60_000 })
  await expect(page.getByTestId('ab-screen')).toHaveAttribute('data-status', 'open', { timeout: 60_000 })
}

/* ── 来源 ─────────────────────────────────────────────────────── */

/** 主页「来源」里 Agent 管的来源的 ID */
export async function sourceIds(page: Page): Promise<string[]> {
  return page.getByTestId('ab-source').evaluateAll(rows => rows.map(row => row.getAttribute('data-source') ?? ''))
}

export const sourceRow = (page: Page, id: string) => page.locator(`[data-testid="ab-source"][data-source="${id}"]`)

/** 来源一行显示的名字 */
export async function sourceTitle(page: Page, id: string): Promise<string> {
  return (await sourceRow(page, id).locator('.ab-list-title').innerText()).trim()
}

/** 来源的状态：ok、preparing、failed、needs_login、needs_upgrade、paused；还没读到时为空 */
export async function sourceState(page: Page, id: string): Promise<string> {
  return (await sourceRow(page, id).getAttribute('data-state')) ?? ''
}

/** 等来源列表里出现一个之前没有的来源，返回它的 ID */
export async function waitNewSource(page: Page, before: string[], timeout: number): Promise<string> {
  let found = ''
  await expect
    .poll(async () => {
      found = (await sourceIds(page)).find(id => !before.includes(id)) ?? ''
      return found
    }, { timeout, intervals: [5_000, 10_000, 30_000] })
    .not.toBe('')
  return found
}

/** 等来源有了结果（不再是“准备中”），返回状态 */
export async function waitSourceSettled(page: Page, id: string, timeout: number): Promise<string> {
  let state = ''
  await expect
    .poll(async () => {
      state = await sourceState(page, id)
      return state !== '' && state !== 'preparing'
    }, { timeout, intervals: [5_000, 10_000, 30_000] })
    .toBe(true)
  return state
}

/** 主页「来源」：推荐来源的那一行（还没有来源时在开始页上；已有来源时在「网站」打开的面板里） */
async function recommendedList(page: Page): Promise<{ list: Locator; close?: Locator }> {
  await showHome(page)
  const start = page.getByTestId('ab-site-start')
  if (await start.isVisible()) return { list: start.getByTestId('ab-recommended') }
  await page.getByTestId('ab-source-add').click()
  const sheet = page.getByTestId('ab-start-sheet')
  await expect(sheet).toBeVisible()
  return { list: sheet.getByTestId('ab-recommended'), close: page.getByTestId('ab-start-sheet-close') }
}

/** 推荐来源点「加入」。已经加过或正在加时不再点，返回 'taken'。 */
export async function addRecommended(page: Page, id: string): Promise<'asked' | 'taken'> {
  const { list, close } = await recommendedList(page)
  const row = list.locator(`[data-testid="ab-recommended-source"][data-source="${id}"]`)
  await expect(row, `推荐来源里没有 ${id}`).toBeVisible({ timeout: 30_000 })
  if (await row.getAttribute('data-taken')) {
    if (close) await close.click()
    return 'taken'
  }
  await row.getByTestId('ab-recommended-add').click()
  await expect(row).toHaveAttribute('data-taken', /pending|added/, { timeout: 30_000 })
  if (close) await close.click()
  return 'asked'
}

/**
 * 屏幕上正打开着的网站：地址栏末尾的「＋」→「Add this website to your sources」→ 可选说明 → 交给 Agent。
 * 它已经是来源时返回 'already'。
 */
export async function addCurrentSite(page: Page, note = ''): Promise<'asked' | 'already' | 'adding'> {
  if (await isPhoneLayout(page)) await page.getByTestId('mobile-header-address-action').click()
  else await page.getByTestId('ab-plus').click()
  const choices = page.getByTestId('ab-plus-choices')
  await expect(choices).toBeVisible()
  const state = await choices.getAttribute('data-source')
  if (state === 'source' || state === 'adding') {
    await page.getByTestId('ab-plus-sheet-close').click()
    return state === 'source' ? 'already' : 'adding'
  }
  await page.getByTestId('ab-plus-add').click()
  const sheet = page.getByTestId('ab-add-sheet')
  await expect(sheet).toBeVisible()
  if (note) await sheet.getByTestId('ab-add-note').fill(note)
  await sheet.getByTestId('ab-add-confirm').click()
  await expect(sheet).toHaveCount(0)
  return 'asked'
}

/** 从书签文件（浏览器导出的 HTML）里勾几个网站交给 Agent：「来源」→「网站」→「导入书签」→ 系统选择器选本机文件 */
export async function importBookmarks(page: Page, file: string, hosts: string[]) {
  await showHome(page)
  const start = page.getByTestId('ab-site-start')
  if (!(await start.isVisible())) {
    await page.getByTestId('ab-source-add').click()
    await expect(page.getByTestId('ab-start-sheet')).toBeVisible()
  }
  await page.getByTestId('ab-start-bookmarks').click()
  const dialog = page.getByTestId('select-dialog')
  await expect(dialog).toBeVisible({ timeout: 30_000 })
  const chooser = page.waitForEvent('filechooser')
  await dialog.getByTestId('select-local').click()
  await (await chooser).setFiles(file)
  const sheet = page.getByTestId('ab-bookmarks-sheet')
  await expect(sheet).toBeVisible({ timeout: 30_000 })
  for (const host of hosts) await sheet.locator(`[data-testid="ab-bookmark"][data-host="${host}"]`).click()
  await sheet.getByTestId('ab-bookmarks-add').click()
  await expect(sheet).toHaveCount(0)
}

/** 一个网站的书签文件（Netscape 格式，浏览器“导出书签”的样子） */
export function bookmarksHtml(sites: Array<{ url: string; title: string }>): string {
  const rows = sites.map(site => `    <DT><A HREF="${site.url}">${site.title}</A>`).join('\n')
  return `<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV="Content-Type" CONTENT="text/html; charset=UTF-8">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n${rows}\n</DL><p>\n`
}

/* ── 通知 ─────────────────────────────────────────────────────── */

export interface Notice {
  id: string
  text: string
}

/** 主页「通知与状态」里现在列出的通知（最新 5 条） */
export async function notices(page: Page): Promise<Notice[]> {
  return page.getByTestId('ab-notify').evaluateAll(rows => rows.map(row => ({ id: row.getAttribute('data-notify') ?? '', text: (row as HTMLElement).innerText.trim() })))
}

export async function notifyIds(page: Page): Promise<string[]> {
  return (await notices(page)).map(notice => notice.id)
}

/**
 * 等「通知与状态」里出现一条 before 里没有的通知，文字里含 match 中的任意一个（不分大小写）。
 * 通知每 30 秒刷新一次。超时时把看到的新通知写进错误里。
 */
export async function waitNotify(page: Page, before: string[], match: string[], timeout: number): Promise<Notice> {
  const wanted = match.map(word => word.toLowerCase()).filter(Boolean)
  let fresh: Notice[] = []
  let hit: Notice | undefined
  try {
    await expect
      .poll(async () => {
        fresh = (await notices(page)).filter(notice => !before.includes(notice.id))
        hit = fresh.find(notice => wanted.length === 0 || wanted.some(word => notice.text.toLowerCase().includes(word)))
        return Boolean(hit)
      }, { timeout, intervals: [10_000, 30_000] })
      .toBe(true)
  } catch (error) {
    throw new Error(`等了 ${Math.round(timeout / 60_000)} 分钟没有含 ${JSON.stringify(match)} 的新通知。新通知：${JSON.stringify(fresh)}`, { cause: error })
  }
  return hit!
}

/* ── HomeStation 里来源的文章 ─────────────────────────────────── */

/** 点主页上的来源：HomeStation 打开它的文章列表。返回列表里的文章卡片。 */
export async function openSourceArticles(page: Page, id: string): Promise<Locator> {
  await showHome(page)
  await sourceRow(page, id).click()
  const list = page.locator(`[data-testid="hs-source-page"][data-source="${id}"]`)
  await expect(list).toBeVisible({ timeout: 60_000 })
  return list.getByTestId('hs-card')
}

/** 文章卡片「⋯」里「View original」写着的原文地址；没有这一项时为空 */
export async function originalOf(page: Page, card: Locator): Promise<string> {
  await card.getByTestId('hs-card-more').click()
  const menu = page.getByTestId('hs-card-menu')
  await expect(menu).toBeVisible()
  const item = menu.getByRole('menuitem', { name: /View original|查看原文/ })
  const text = (await item.count()) ? (await item.innerText()).replace(/^(View original|查看原文)\s*/, '').trim() : ''
  await page.keyboard.press('Escape')
  await expect(menu).toHaveCount(0)
  return text
}

/* ── 画报：交给 Agent 跟进的话题 ─────────────────────────────── */

export interface FollowRequest {
  /** 一句话的话题 */
  sentence: string
  /** Thread 的名字（画报卡片、出刊通知里都用它） */
  name: string
  template: 'morning' | 'season'
  /** 每天出一期的时间 HH:MM（浏览器的时区） */
  time?: string
  /** 给 Agent 的一句话（可选） */
  prefs?: string
}

/**
 * 主页「画报和秘密花园」的「画报」：HomeStation 打开新建 AI Thread 的向导（带“交给 Agent 持续跟进”）。
 * 填一句话 → 推荐关键词和来源 → 选出刊方式 → 建立 Thread。返回 Thread 页上「持续跟进」的状态文字。
 */
export async function createFollowedThread(page: Page, request: FollowRequest): Promise<string> {
  await showHome(page)
  await page.getByTestId('ab-paper-new').click()
  const wizard = page.getByTestId('hs-thread-wizard')
  await expect(wizard).toBeVisible({ timeout: 60_000 })
  await wizard.getByTestId('hs-wizard-sentence').fill(request.sentence)
  await wizard.getByTestId('hs-wizard-next').click()
  // 推荐关键词和来源要用模型，给几分钟
  await expect(wizard.getByTestId('hs-wizard-confirm')).toBeVisible({ timeout: 5 * 60_000 })
  await wizard.getByTestId('hs-wizard-name').fill(request.name)
  const follow = wizard.getByTestId('hs-wizard-follow')
  await expect(follow).toBeVisible()
  const state = await follow.getAttribute('data-state')
  if (state === 'no-agent') throw new Error(`向导说不能交给 Agent 跟进：${await follow.innerText()}`)
  if (state === 'off') await wizard.getByTestId('hs-wizard-follow-toggle').check()
  await wizard.getByTestId(`hs-follow-template-${request.template}`).click()
  if (request.template === 'morning') await wizard.getByTestId('hs-follow-time').fill(request.time ?? '08:00')
  if (request.prefs) await wizard.getByTestId('hs-follow-prefs-input').fill(request.prefs)
  await expect(wizard.getByTestId('hs-wizard-confirm')).toBeEnabled({ timeout: 60_000 })
  await wizard.getByTestId('hs-wizard-confirm').click()
  const on = page.locator('[data-testid="hs-follow"][data-state="on"]')
  await expect(on).toBeVisible({ timeout: 60_000 })
  await expect(on).toHaveAttribute('data-template', request.template)
  return (await on.getByTestId('hs-follow-status').innerText()).trim()
}

/** 主页上某个话题的画报卡片 */
export const paperCard = (page: Page, name: string) => page.getByTestId('ab-paper').filter({ hasText: name })

/* ── 秘密花园 ─────────────────────────────────────────────────── */

export interface GardenRequest {
  title: string
  /** App 名称（garden-<name> 的 <name>）：小写字母、数字、连字符，最多 32 个 */
  name: string
  sources: string[]
  note?: string
}

/** 主页「画报和秘密花园」的「秘密花园」：填标题和名字，勾来源，「请 Agent 建立」 */
export async function requestGarden(page: Page, request: GardenRequest) {
  await showHome(page)
  await page.getByTestId('ab-garden-new').click()
  const sheet = page.getByTestId('ab-new-garden-sheet')
  await expect(sheet).toBeVisible()
  await sheet.getByTestId('ab-new-garden-title').fill(request.title)
  await sheet.getByTestId('ab-new-garden-name').fill(request.name)
  for (const source of request.sources) {
    const box = sheet.locator(`[data-testid="ab-new-garden-sources-source"][data-source="${source}"]`)
    if ((await box.getAttribute('aria-checked')) !== 'true') await box.click()
  }
  if (request.note) await sheet.getByTestId('ab-new-garden-note').fill(request.note)
  await expect(sheet.getByTestId('ab-new-garden-send')).toBeEnabled()
  await sheet.getByTestId('ab-new-garden-send').click()
  await expect(sheet).toHaveCount(0, { timeout: 60_000 })
}

/** 主页上标题是 title 的花园卡片 */
export const gardenCard = (page: Page, title: string) => page.getByTestId('ab-garden').filter({ hasText: title })

/** 主页上所有花园卡片的标题 */
export async function gardenTitles(page: Page): Promise<string[]> {
  return page.getByTestId('ab-garden').locator('.ab-list-title').allInnerTexts()
}

/** 打开花园的「⋯」面板（它读的来源、地址、谁能打开、App 设置） */
export async function openGardenSheet(page: Page, title: string): Promise<Locator> {
  await showHome(page)
  await page.getByTestId('ab-garden-more').and(page.locator(`[aria-label*="${title}"]`)).click()
  const sheet = page.getByTestId('ab-garden-sheet')
  await expect(sheet).toBeVisible()
  return sheet
}

/** 花园面板上写的地址（补上 https://） */
export async function gardenAddress(sheet: Locator): Promise<string> {
  const shown = (await sheet.getByTestId('ab-garden-address').locator('.ab-page-ref-url').first().innerText()).trim()
  return /^https?:\/\//.test(shown) ? shown : `https://${shown.replace(/^\/+/, '')}`
}

/** 花园页面上的文章行（模板 web/app.js 里每篇文章是一个 article[data-k]） */
export const gardenArticles = (page: Page) => page.locator('article[data-k]')

export interface GardenVisit {
  page: Page
  /** 看到的文章行数 */
  articles: number
  /** 中途出现了登录页 */
  login: boolean
  /** 页面比视口宽（手机上要横着滚） */
  overflow: boolean
}

/**
 * 在一个浏览器上下文里打开花园地址。出现登录页且给了账号时，像用户那样登录。
 * 等文章出现，最多 waitMs；等不到就按 0 篇返回（没有权限的人看到的就是这样）。
 */
export async function visitGarden(context: BrowserContext, url: string, account?: Account, waitMs = 60_000): Promise<GardenVisit> {
  const page = await context.newPage()
  await page.goto(url)
  const user = page.getByLabel('Username', { exact: true })
  const articles = gardenArticles(page)
  let login = false
  const first = await articles.first().or(user).first().waitFor({ timeout: waitMs }).then(() => true, () => false)
  if (first && (await user.isVisible().catch(() => false))) {
    login = true
    if (account) {
      await user.fill(account.user)
      await page.getByLabel('Password', { exact: true }).fill(account.password)
      await page.getByRole('button', { name: 'Sign In', exact: true }).click()
      await articles.first().waitFor({ timeout: waitMs }).catch(() => undefined)
    }
  }
  const count = await articles.count()
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth + 1)
  return { page, articles: count, login, overflow }
}
