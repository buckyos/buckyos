/**
 * cases/ai-ext.md 里能黑盒自动化的部分：Computer Use 在 Zone 这一侧的步骤（AI-20、AI-21）、Agent 浏览器（AI-30～AI-32）、
 * AI 语音（AI-50～AI-52）。
 *
 *   RTP_ZONE=Z1 pnpm exec playwright test --project=chrome specs/ai-ext.spec.ts -g "AI-3"
 *   RTP_ZONE=Z3 pnpm exec playwright test --project=chrome specs/ai-ext.spec.ts -g "AI-5[1-3]"
 *
 * - Computer Use：脚本在 Zone 里添加设备，把启动命令打在终端上；执行的人在被控电脑上运行，脚本等设备上线。
 *   RTP_CONTROLLED=windows|macos 说明这次的被控电脑，不设时记 NOT_RUN。
 * - Agent 浏览器：Agent 的工作是真实模型加真实网站，只看界面上的结果（来源的状态、通知、文章数、花园里读不读得到），
 *   内容对不对留证据给人看（rt.review）。网站打不开、Agent 加不进自己输入的网站，记 INCONCLUSIVE。
 * - 语音：录音用 Chromium 的假麦克风播放 S-VOICE 样本。假麦克风只能在启动浏览器时给，Playwright 又不许在 describe 里
 *   改 launchOptions，所以这几个用例在用例里另起一个 Chromium（lib/voice.ts 的 signInWithMic），Firefox、WebKit 上记 NOT_RUN。
 *
 * 文件里的顺序有意义（workers 为 1）：AI-30 先于 AI-31、AI-32；AI-52.1（没部署时的提示）先于 AI-51.1（部署），
 * AI-52.3（用文件建音色）先于 AI-52.4（别的用户用不了）。
 */
import { readFileSync, writeFileSync } from 'node:fs'
import type { BrowserContext, Locator, Page } from '@playwright/test'
import {
  addCurrentSite,
  addRecommended,
  agentBrowserExtra,
  bookmarksHtml,
  createFollowedThread,
  gardenAddress,
  gardenArticles,
  gardenCard,
  gardenTitles,
  importBookmarks,
  newestTagged,
  notices,
  notifyIds,
  openAgentBrowser,
  openGardenSheet,
  openSite,
  openSourceArticles,
  originalOf,
  paperCard,
  requestGarden,
  showHome,
  sourceIds,
  sourceRow,
  sourceState,
  sourceTitle,
  visitGarden,
  waitNotify,
  waitSourceSettled,
  type Notice,
} from '../lib/agent-browser.ts'
import { accountOf, hostOf, runEnv, zoneKey, type Account } from '../lib/env.ts'
import { expect, openApp, test, type Rt, type Session } from '../lib/rt.ts'
import {
  agentName,
  messageRows,
  openAgentConversation,
  openModels,
  openMyVoice,
  sendText,
  sendVoice,
  signInWithMic,
  ttsRows,
  voiceExtra,
  voices,
  waitAgentReply,
  wavSeconds,
} from '../lib/voice.ts'

/* ─── 公共 ───────────────────────────────────────────────────────────────── */

/** 关掉桌面上一个应用的窗口（打开别的应用后回到原来的窗口前先关掉它，免得挡住） */
async function closeWindow(page: Page, appId: string) {
  const win = page.getByTestId(`window-${appId}`)
  if (await win.isVisible().catch(() => false)) {
    await win.getByRole('button', { name: 'Close', exact: true }).first().click()
    await expect(win).toHaveCount(0, { timeout: 30_000 })
  }
}

/** 以 “<base>-” 开头、带用例标记的名字里最近建的那一个，例如 base 是 “RTP garden” 时找 “RTP garden-rtpabc” */
const tagged = (names: string[], base: string) => newestTagged(names.filter(name => name.startsWith(`${base}-`)))

/* ─── Computer Use（AI-20、AI-21） ───────────────────────────────────────── */

type Platform = 'windows' | 'macos'

const PLATFORM = {
  windows: { label: 'Windows', command: 'Startup command: Windows (PowerShell)', root: 'C:\\rtp', platform: /windows/i },
  macos: { label: 'macOS', command: 'Startup command: Linux / macOS', root: '/Users/Shared/rtp', platform: /mac|darwin/i },
} as const

interface ComputerUseExtra {
  windowsRoot?: string
  macosRoot?: string
}

const controlled = (process.env.RTP_CONTROLLED ?? '').toLowerCase()

function needControlled(rt: Rt, platform: Platform) {
  const how = `被控电脑是 ${PLATFORM[platform].label} 时执行：设 RTP_CONTROLLED=${platform}，执行的人坐在那台电脑前`
  if (!controlled) rt.notRun(how)
  if (controlled !== platform) rt.notApplicable(`这次的被控电脑是 ${controlled}。${how}`)
}

/** 「设置」›「Agent 运行环境」的「设备」一栏 */
async function openDevices(page: Page): Promise<Locator> {
  if (!(await page.getByTestId('window-settings').count())) await openApp(page, 'settings')
  const win = page.getByTestId('window-settings')
  const root = (await win.count()) ? win : page.locator('body')
  await root.getByRole('button', { name: /^(Agent Runtimes|Agent 运行环境)$/ }).first().click()
  const devices = root.getByTestId('settings-runtime-devices')
  await expect(devices).toBeVisible({ timeout: 60_000 })
  return devices
}

/** 设备一栏里名字是 name 的那一行 */
function deviceRow(devices: Locator, name: string): Locator {
  return devices.locator('[data-testid^="settings-runtime-"]').filter({ has: devices.page().getByText(name, { exact: true }) }).first()
}

/** MUI 的下拉框：点开，选一项 */
async function choose(page: Page, scope: Locator, label: string, option: string | RegExp) {
  await scope.getByRole('combobox', { name: label }).click()
  await page.getByRole('option', { name: option }).first().click()
  await expect(page.getByRole('listbox')).toHaveCount(0)
}

/** 启动命令里的 URL 换成 <URL> 再写进证据（界面说不要泄露这个 URL） */
const redact = (command: string) => command.replace(/'[^']*'/g, "'<URL>'")

async function issueDevice(rt: Rt, platform: Platform) {
  test.setTimeout(60 * 60_000)
  needControlled(rt, platform)
  const spec = PLATFORM[platform]
  const extra = (runEnv.extra?.computerUse ?? {}) as ComputerUseExtra
  const root = (platform === 'windows' ? extra.windowsRoot : extra.macosRoot) ?? spec.root
  const name = rt.name(`RTP ${spec.label}`)
  const { page } = await rt.signIn('owner')
  const agent = await agentName(page)
  const devices = await openDevices(page)
  await rt.shot(page, '设备一栏')

  await devices.getByTestId('settings-add-device').click()
  const dialog = page.getByRole('dialog', { name: 'Add device' })
  await expect(dialog).toBeVisible()
  await dialog.getByLabel('Device name', { exact: true }).fill(name)
  await dialog.getByLabel('Allowed working directories (one absolute path per line)').fill(root)
  await choose(page, dialog, 'Permissions', 'Commands and file changes')
  await choose(page, dialog, 'ComputerUse (desktop access)', 'Screenshots and input')
  await dialog.getByRole('combobox', { name: 'Assign to Agent (optional)' }).click()
  const options = page.getByRole('option')
  const mine = agent ? options.filter({ hasText: agent }) : options.nth(1)
  if (!(await mine.count())) throw new Error(`「分配给 Agent」里没有 owner 的 Agent“${agent}”`)
  await mine.first().click()
  await rt.shot(page, '添加设备')
  await dialog.getByRole('button', { name: 'Generate URL' }).click()

  const issued = page.getByRole('dialog', { name: 'Start your device' })
  await expect(issued).toBeVisible({ timeout: 60_000 })
  const command = await issued.getByLabel(spec.command, { exact: true }).inputValue()
  const guide = await issued.innerText()
  const started = Date.now()
  console.log(`\n[${rt.info.title}] 在被控电脑（${spec.label}）上运行下面的命令（${spec.command}）：\n\n${command}\n`)
  await rt.note('启动你的设备', `${guide}\n\n${spec.command}：\n${redact(command)}\n\n（启动命令里的 URL 已隐去）`)
  await issued.getByRole('button', { name: 'Close', exact: true }).click()

  const row = deviceRow(devices, name)
  await expect(row).toBeVisible({ timeout: 60_000 })
  await rt.shot(page, '设备刚添加')
  // 执行的人下载 daemon、运行命令；页面自己刷新
  await expect(row, '20 分钟内设备没有上线').toContainText('Online', { timeout: 20 * 60_000 })
  rt.timing(`${spec.label} 设备从签发到上线`, Date.now() - started)
  await rt.shot(page, '设备在线')
  const facts = await row.innerText()
  await rt.note('设备一行', facts)
  expect(facts, '平台').toMatch(spec.platform)
  expect(facts, '到期时间').toMatch(/Expires /)
  if (platform === 'macos' && /Desktop not ready/.test(facts)) {
    // 执行的人照引导授予屏幕录制和辅助功能权限，重启 daemon
    console.log(`[${rt.info.title}] 设备显示「桌面未就绪」：照引导在「系统设置」›「隐私与安全性」授权后重启 daemon`)
    const asked = Date.now()
    await expect(row, '授权后 20 分钟内桌面没有就绪').toContainText('Desktop ready', { timeout: 20 * 60_000 })
    rt.timing('macOS 从“桌面未就绪”到“桌面已就绪”', Date.now() - asked)
    await rt.shot(page, '授权后桌面已就绪')
  }
  await expect(row).toContainText('Desktop ready')
  rt.review(platform === 'windows' ? '执行的人记录：照界面能否完成接入，缺哪些说明（下载位置、安全提示）' : '执行的人记录：照界面能否完成接入；系统权限怎么授予，引导是否说得清楚')
}

async function revokeDevice(rt: Rt, platform: Platform) {
  test.setTimeout(20 * 60_000)
  needControlled(rt, platform)
  const spec = PLATFORM[platform]
  const { page } = await rt.signIn('owner')
  const devices = await openDevices(page)
  const shown = (await devices.innerText()).match(new RegExp(`RTP ${spec.label}-rtp[0-9a-z]+`, 'g')) ?? []
  const name = newestTagged([...new Set(shown)])
  if (!name) return rt.notRun(`没有 AI-${platform === 'windows' ? '20' : '21'}.1 建的设备`)
  const row = deviceRow(devices, name)
  await expect(row, `${name} 不在线：先做 AI-${platform === 'windows' ? '20' : '21'}.1，让 daemon 跑着`).toContainText('Online', { timeout: 60_000 })
  await rt.shot(page, '撤销前')
  await row.getByRole('button', { name: 'Revoke', exact: true }).click()
  const confirm = page.getByTestId('settings-runtime-remove')
  await expect(confirm).toBeVisible()
  await rt.shot(page, '撤销确认')
  const started = Date.now()
  await confirm.getByTestId('settings-runtime-remove-ok').click()
  await expect(row).toContainText('Access revoked', { timeout: 60_000 })
  await expect(row).toContainText('Offline', { timeout: 60_000 })
  rt.timing(`${spec.label} 设备从撤销到离线`, Date.now() - started)
  await rt.shot(page, '撤销后')
  rt.review('被控电脑上的 daemon 退出，或者报告接入已撤销（看被控电脑终端的截图）')
}

test('AI-20.1 Windows 电脑照界面的步骤接入', async ({ rt }) => {
  await issueDevice(rt, 'windows')
})

test('AI-20.2 撤销后 Windows 设备下线', async ({ rt }) => {
  await revokeDevice(rt, 'windows')
})

test('AI-21.1 macOS 电脑接入，授予屏幕录制和辅助功能权限', async ({ rt }) => {
  await issueDevice(rt, 'macos')
})

test('AI-21.2 撤销后 macOS 设备下线', async ({ rt }) => {
  await revokeDevice(rt, 'macos')
})

/* ─── Agent 浏览器（AI-30～AI-32） ───────────────────────────────────────── */

const ab = agentBrowserExtra()
const RECOMMENDED = ab.recommended ?? 'news-yahoo-co-jp'
const SITE = ab.site ?? 'https://www.theguardian.com/world'
const TOPIC_DAILY = ab.topicDaily ?? 'The most important world news of the day'
const TOPIC_SEASON = ab.topicSeason ?? 'Progress of nuclear fusion power: experiments, reactors and funding'

/** 通知里可能用来指这个来源的词：它的名字，和 ID 里有辨识度的部分 */
function sourceWords(id: string, title: string): string[] {
  const common = new Set(['news', 'www', 'com', 'org', 'net', 'web', 'co', 'jp', 'cn'])
  return [title, ...id.split('-').filter(part => part.length >= 3 && !common.has(part))].filter(Boolean)
}

/** 打开 Agent 浏览器的主页（新登录的会话） */
async function abHome(rt: Rt): Promise<Session> {
  const me = await rt.signIn('owner')
  await openAgentBrowser(me.page)
  await showHome(me.page)
  return me
}

/** 在 HomeStation 里看一个来源的文章：篇数、前几篇的文字、第一篇的原文地址；看完关掉 HomeStation */
async function readSource(rt: Rt, page: Page, id: string, label: string) {
  const cards = await openSourceArticles(page, id)
  await expect(cards.first(), `${id} 在 HomeStation 里没有文章`).toBeVisible({ timeout: 120_000 })
  const count = await cards.count()
  const texts = await cards.evaluateAll(elements => elements.slice(0, 5).map(element => (element as HTMLElement).innerText.trim()))
  const original = await originalOf(page, cards.first())
  await rt.shot(page, `${label}：HomeStation 里的文章`)
  await rt.note(`${label}：文章`, `来源 ${id}，列出 ${count} 篇。\n第一篇的原文地址：${original || '（没有「查看原文」）'}\n\n前几篇：\n\n${texts.join('\n\n---\n\n')}`)
  await closeWindow(page, 'homestation')
  return { count, original }
}

test('AI-30.1 加一个推荐的外语来源', async ({ rt }) => {
  test.setTimeout(80 * 60_000)
  const { page } = await abHome(rt)
  await rt.shot(page, '主页')
  if ((await sourceIds(page)).includes(RECOMMENDED)) rt.notRun(`${RECOMMENDED} 已经是来源了：在 extra.agentBrowser.recommended 换一个没加过的推荐来源`)
  const before = await notifyIds(page)

  const started = Date.now()
  if ((await addRecommended(page, RECOMMENDED)) === 'taken') rt.notRun(`${RECOMMENDED} 正在加入：等它加完再执行`)
  await rt.shot(page, '已请 Agent 加入')
  await expect(sourceRow(page, RECOMMENDED), '45 分钟内来源没有出现').toBeVisible({ timeout: 45 * 60_000 })
  const state = await waitSourceSettled(page, RECOMMENDED, 30 * 60_000)
  const title = await sourceTitle(page, RECOMMENDED)
  const notice = await waitNotify(page, before, sourceWords(RECOMMENDED, title), 15 * 60_000)
  rt.timing('推荐来源从点「加入」到收到通知', Date.now() - started, { source: RECOMMENDED, state })
  await rt.note('通知', notice.text)
  await rt.shot(page, '通知和来源')
  expect(state, '来源的状态').toBe('ok')

  const { original } = await readSource(rt, page, RECOMMENDED, RECOMMENDED)
  expect(original, '「查看原文」写着原文地址').toMatch(/[a-z0-9-]+\.[a-z]{2,}/i)
  rt.review('文章的标题和摘要是书库语言的译文，不是来源的原文语言')
})

test('AI-30.2 把自己输入的网站加为来源', async ({ rt }) => {
  test.setTimeout(180 * 60_000)
  const { page } = await abHome(rt)
  const before = await notifyIds(page)
  const sources = await sourceIds(page)
  await openSite(page, SITE).catch((error: Error) => rt.inconclusive(`${SITE} 在 Agent 的浏览器里打不开：${error.message}`))
  await rt.shot(page, '打开的网站')
  const asked = await addCurrentSite(page)
  if (asked !== 'asked') rt.notRun(`${SITE} ${asked === 'already' ? '已经是来源了' : '正在加入'}：在 extra.agentBrowser.site 换一个网站`)
  const started = Date.now()
  await showHome(page)
  await rt.shot(page, '已请 Agent 加入')

  const host = new URL(SITE).hostname.replace(/^www\./, '')
  const words = [host, host.split('.')[0]]
  let id = ''
  let notice: Notice | undefined
  try {
    await expect
      .poll(async () => {
        id = (await sourceIds(page)).find(source => !sources.includes(source)) ?? ''
        notice = (await notices(page)).find(item => !before.includes(item.id) && words.some(word => item.text.toLowerCase().includes(word)))
        return Boolean(notice)
      }, { timeout: 150 * 60_000, intervals: [10_000, 30_000] })
      .toBe(true)
  } catch (error) {
    await rt.shot(page, '没有通知')
    throw new Error(`两个半小时没有关于 ${host} 的通知${id ? `（来源 ${id} 的状态：${await sourceState(page, id)}）` : ''}`, { cause: error })
  }
  rt.timing('自己输入的网站从交给 Agent 到收到通知', Date.now() - started, { site: SITE, source: id })
  await rt.note('通知', notice!.text)
  await rt.shot(page, '通知和来源')
  if (!id) return rt.inconclusive(`Agent 没能把 ${SITE} 加为来源，通知是：${notice!.text.slice(0, 300)}。换一个网站再做`)
  const state = await waitSourceSettled(page, id, 10 * 60_000)
  if (state !== 'ok') rt.inconclusive(`${SITE} 的来源状态是 ${state}，通知是：${notice!.text.slice(0, 300)}。换一个网站再做`)

  const { original } = await readSource(rt, page, id, host)
  expect(original, '「查看原文」指向这个网站').toContain(host.split('.')[0])
})

test('AI-30.4 加不进来的网站也有通知', async ({ rt }) => {
  test.setTimeout(90 * 60_000)
  const { page } = await abHome(rt)
  const sources = await sourceIds(page)
  if (sources.some(id => id.includes('example'))) rt.notRun('example.com 已经是来源了：用新的 Zone 再做')
  if (await page.locator('[data-testid="ab-site-add"][data-key*="example"]').count()) rt.notRun('example.com 正在加入：等它有结果再做')
  const before = await notifyIds(page)
  const file = rt.info.outputPath('bookmarks.html')
  writeFileSync(file, bookmarksHtml([{ url: 'https://example.com/', title: 'Example Domain' }]))

  const started = Date.now()
  await importBookmarks(page, file, ['example.com'])
  await showHome(page)
  await rt.shot(page, '已请 Agent 加入 example.com')
  const notice = await waitNotify(page, before, ['example'], 75 * 60_000)
  rt.timing('加不进来的网站从交给 Agent 到收到通知', Date.now() - started)
  await rt.note('通知', notice.text)
  await rt.shot(page, '通知')
  for (const id of (await sourceIds(page)).filter(source => !sources.includes(source) && source.includes('example'))) {
    expect(await sourceState(page, id), 'example.com 没有文章，不该成为正常的来源').not.toBe('ok')
  }
})

test('AI-30.5 第二天：来源的新文章', async ({ rt }) => {
  test.setTimeout(40 * 60_000)
  const { page } = await abHome(rt)
  const ids = await sourceIds(page)
  if (!ids.length) rt.notRun('还没有来源：先做 AI-30.1～AI-30.3')
  await rt.shot(page, '主页', { fullPage: true })
  const states: string[] = []
  for (const id of ids) states.push(`${id}：${await sourceState(page, id)}`)
  const more = page.getByTestId('ab-stats-more')
  if (await more.isVisible().catch(() => false)) {
    await more.click()
    await rt.shot(page, '统计')
    const stats = await page.getByTestId('ab-stats-sources').innerText().catch(() => '')
    await rt.note('每个来源的统计', stats)
    await page.keyboard.press('Escape')
  }
  await rt.note('来源的状态', states.join('\n'))
  for (const id of ids) {
    if ((await sourceState(page, id)) !== 'ok') continue
    await openAgentBrowser(page)
    await showHome(page)
    await readSource(rt, page, id, id)
  }
  rt.review('对着前一天的证据看：每个来源都有前一天之后才发布的文章')
})

let dailyName = ''
let dailyAt = 0

test('AI-31.1 把两个话题交给 Agent 跟进', async ({ rt }) => {
  test.setTimeout(30 * 60_000)
  const { page } = await abHome(rt)
  if (!(await sourceIds(page)).length) rt.notRun('还没有来源：先做 AI-30.1')
  // 现在往后 20 分钟，取到 5 分钟的整数倍（浏览器的时区）
  const at = new Date(Math.ceil((Date.now() + 20 * 60_000) / (5 * 60_000)) * 5 * 60_000)
  const time = `${String(at.getHours()).padStart(2, '0')}:${String(at.getMinutes()).padStart(2, '0')}`
  const daily = rt.name('RTP daily')
  const season = rt.name('RTP progress')

  const dailyStatus = await createFollowedThread(page, { sentence: TOPIC_DAILY, name: daily, template: 'morning', time })
  await rt.shot(page, '每天出一期')
  await closeWindow(page, 'homestation')
  await openAgentBrowser(page)
  const seasonStatus = await createFollowedThread(page, { sentence: TOPIC_SEASON, name: season, template: 'season' })
  await rt.shot(page, '有进展就更新同一张')
  await closeWindow(page, 'homestation')
  await rt.note('持续跟进', `${daily}：${TOPIC_DAILY}\n  设定 ${time}；Thread 页写着：${dailyStatus}\n${season}：${TOPIC_SEASON}\n  Thread 页写着：${seasonStatus}`)

  await openAgentBrowser(page)
  await showHome(page)
  await expect(paperCard(page, daily)).toBeVisible({ timeout: 120_000 })
  await expect(paperCard(page, season)).toBeVisible()
  await expect(paperCard(page, daily), '还没有出刊的画报卡片点不开').toBeDisabled()
  await rt.shot(page, '主页的画报卡片')
  dailyName = daily
  dailyAt = at.getTime()
})

test('AI-31.2 到点收到出刊通知，画报能打开', async ({ rt }) => {
  test.setTimeout(200 * 60_000)
  const { page } = await abHome(rt)
  const titles = await page.getByTestId('ab-paper').locator('.ab-list-title').allInnerTexts()
  const name = dailyName || tagged(titles, 'RTP daily')
  if (!name) return rt.notRun('没有找到 AI-31.1 建的每日话题')
  // Agent 每 30 分钟查一次；比设定时间晚两个小时以上算没收到（notepads/ai-topic-goal-pictorial-todo.md 的 J10）
  const deadline = (dailyAt ? dailyAt + 120 * 60_000 : Date.now() + 150 * 60_000) - Date.now()
  const notice = await waitNotify(page, [], [name], Math.max(deadline, 60_000))
  const arrived = Date.now()
  await rt.note('出刊通知', notice.text)
  if (dailyAt) {
    rt.timing('出刊通知比设定时间晚', arrived - dailyAt, { name })
    expect(arrived - dailyAt, '比设定时间晚 30 分钟以上（还要算上脚本每 30 秒看一次）').toBeLessThan(35 * 60_000)
  }
  await rt.shot(page, '出刊通知')

  const card = paperCard(page, name)
  await expect(card, '出刊后画报卡片能点开').toBeEnabled({ timeout: 120_000 })
  await card.click()
  await expect(page.getByTestId('aiws-workspace')).toBeVisible({ timeout: 120_000 })
  await page.waitForTimeout(5_000)
  await rt.shot(page, '这一期的画布')
  rt.review('这一期是一张有标题和内容的画布，每条内容带来源和原文入口')
})

/** 花园里读得到文章（want 为 true）或读不到。读得到的那一边，权限刚改过时多等两次。 */
async function expectGarden(rt: Rt, context: BrowserContext, url: string, account: Account | undefined, want: boolean, label: string) {
  let visit = await visitGarden(context, url, account, want ? 60_000 : 30_000)
  for (let retry = 0; want && visit.articles === 0 && retry < 2; retry++) {
    await visit.page.close()
    await new Promise(done => setTimeout(done, 30_000))
    visit = await visitGarden(context, url, account, 60_000)
  }
  await rt.shot(visit.page, label)
  await rt.note(label, `文章 ${visit.articles} 篇${visit.login ? '；出现过登录页' : ''}；地址 ${visit.page.url()}`)
  if (want) expect(visit.articles, `${label}：读得到文章`).toBeGreaterThan(0)
  else expect(visit.articles, `${label}：读不到文章`).toBe(0)
  await visit.page.close()
}

let garden: { title: string; url: string } | undefined

test('AI-32.1 建一个秘密花园，默认只有自己能看', async ({ rt }) => {
  test.setTimeout(180 * 60_000)
  rt.need('user2')
  const me = await abHome(rt)
  const { page } = me
  const ok: string[] = []
  for (const id of await sourceIds(page)) if ((await sourceState(page, id)) === 'ok') ok.push(id)
  if (ok.length < 2) rt.notRun(`要两个状态正常的来源，现在有 ${ok.length} 个：先做 AI-30.1、AI-30.2`)
  const title = rt.name('RTP garden')
  const before = await notifyIds(page)

  const started = Date.now()
  await requestGarden(page, { title, name: rt.tag, sources: ok.slice(0, 2) })
  await rt.shot(page, '已请 Agent 建花园')
  const notice = await waitNotify(page, before, [title, rt.tag], 150 * 60_000)
  rt.timing('从请 Agent 建花园到收到通知', Date.now() - started, { sources: ok.slice(0, 2) })
  await rt.note('通知', notice.text)
  await expect(gardenCard(page, title)).toBeVisible({ timeout: 10 * 60_000 })
  await rt.shot(page, '花园卡片')

  const sheet = await openGardenSheet(page, title)
  const url = await gardenAddress(sheet)
  await expect(sheet.getByTestId('ab-garden-audience'), '新建的花园只有自己能打开').toHaveAttribute('data-preset', 'owner', { timeout: 60_000 })
  await rt.shot(page, '花园的面板')
  expect(new URL(url).host, '花园有自己的地址').not.toBe(hostOf())

  await expectGarden(rt, me.context, url, me.account, true, 'owner 打开花园')
  const other = await rt.signIn('user2')
  await expectGarden(rt, other.context, url, other.account, false, 'user2 打开花园')
  await expectGarden(rt, await rt.newContext(), url, undefined, false, '没登录的浏览器打开花园')
  garden = { title, url }
  rt.review('owner 打开的花园里，两个来源的文章都在')
})

/** 「App 设置」的「访问范围」选一项，等它存好 */
async function setAvailability(page: Page, preset: 'owner' | 'selected' | 'public') {
  const section = page.getByTestId('app-service-availability')
  await section.getByTestId(`app-service-availability-preset-${preset}`).click()
  await expect(section).toHaveAttribute('data-preset', preset, { timeout: 30_000 })
  await expect(section.getByTestId('app-service-availability-failed')).toHaveCount(0)
}

/** 「添加人或组…」里选这个用户：选项的值是 user:<用户 ID>，按登录名或显示名找 */
async function addAvailabilityUser(page: Page, account: Account) {
  const select = page.getByTestId('app-service-availability-add')
  const choices = await select.locator('option').evaluateAll(options => options.map(option => ({ value: (option as HTMLOptionElement).value, text: option.textContent ?? '' })))
  const user = account.user.toLowerCase()
  const choice = choices.find(item => item.value === `user:${account.user}`) ?? choices.find(item => item.value.startsWith('user:') && (item.value.toLowerCase().includes(user) || item.text.toLowerCase().includes(user)))
  if (!choice) throw new Error(`「添加人或组…」里没有 ${account.user}：${JSON.stringify(choices)}`)
  await select.selectOption(choice.value)
  await expect(page.locator(`[data-testid="app-service-availability-entry"][data-kind="user"][data-id="${choice.value.slice(5)}"]`)).toBeVisible({ timeout: 30_000 })
}

test('AI-32.2 邀请家人、公开', async ({ rt }) => {
  test.setTimeout(40 * 60_000)
  rt.need('user1')
  rt.need('user2')
  const { page } = await abHome(rt)
  const title = garden?.title ?? tagged(await gardenTitles(page), 'RTP garden')
  if (!title) return rt.notRun('没有找到 AI-32.1 建的花园')
  const sheet = await openGardenSheet(page, title)
  const url = garden?.url ?? (await gardenAddress(sheet))
  await sheet.getByTestId('ab-garden-settings').click()
  await expect(page.getByTestId('app-service-availability')).toBeVisible({ timeout: 60_000 })

  await setAvailability(page, 'selected')
  await addAvailabilityUser(page, accountOf('user1'))
  await rt.shot(page, '访问范围：指定 user1')
  const family = await rt.signIn('user1')
  await expectGarden(rt, family.context, url, family.account, true, '邀请后 user1 打开花园')
  const other = await rt.signIn('user2')
  await expectGarden(rt, other.context, url, other.account, false, '没被邀请的 user2 打开花园')

  await setAvailability(page, 'public')
  await rt.shot(page, '访问范围：所有人含访客')
  await expectGarden(rt, await rt.newContext(), url, undefined, true, '公开后没登录的浏览器打开花园')

  await setAvailability(page, 'owner')
  await rt.shot(page, '访问范围：改回只有我')
  await expectGarden(rt, await rt.newContext(), url, undefined, false, '改回只有我后没登录的浏览器打开花园')
})

test('AI-32.3 手机上读花园', async ({ rt }) => {
  test.setTimeout(20 * 60_000)
  if (!rt.isPhone) rt.notApplicable('在手机上执行：--project=android 或 --project=iphone')
  const me = await abHome(rt)
  const { page } = me
  const title = tagged(await gardenTitles(page), 'RTP garden')
  if (!title) return rt.notRun('没有找到 AI-32.1 建的花园')
  await rt.shot(page, '手机上的 Agent 浏览器主页')
  const sheet = await openGardenSheet(page, title)
  const url = await gardenAddress(sheet)
  await rt.shot(page, '手机上的花园面板')

  const visit = await visitGarden(me.context, url, me.account)
  const reading = visit.page
  expect(visit.articles, '手机上读得到文章').toBeGreaterThan(0)
  await rt.shot(reading, '手机上的花园')
  expect(visit.overflow, '页面比手机屏幕宽，要横着滚').toBe(false)
  await reading.evaluate(() => window.scrollBy(0, window.innerHeight * 2))
  await reading.waitForTimeout(1_500)
  await rt.shot(reading, '往下滑')
  await gardenArticles(reading).first().locator('.row-link').click()
  await reading.waitForTimeout(3_000)
  await rt.shot(reading, '点开一篇')
  const wide = await reading.evaluate(() => document.documentElement.scrollWidth > window.innerWidth + 1)
  expect(wide, '文章页比手机屏幕宽，要横着滚').toBe(false)
  rt.review('文章列表和正文按手机宽度排版，文字和图片看得清')
})

/* ─── AI 语音（AI-50～AI-52） ────────────────────────────────────────────── */

const Z3 = zoneKey === 'Z3' || process.env.RTP_TTS === '1'

function needTtsZone(rt: Rt) {
  if (!Z3) rt.notApplicable('本地 TTS 的用例在 Z3 上执行（计划 §8.2）；调试时设 RTP_TTS=1')
}

const TTS_MODEL = voiceExtra().ttsModel ?? 'qwen3-tts-12hz-0.6b-base'

test('AI-52.1 没部署本地 TTS 时，提示先部署', async ({ rt }) => {
  test.setTimeout(10 * 60_000)
  const me = await rt.signIn('owner')
  const section = await openMyVoice(me.page, me.origin)
  const notice = section.getByTestId('self-voice-no-model')
  if (!(await notice.isVisible())) rt.notRun('这个 Zone 已经部署了本地 TTS，看不到“先部署”的提示：在没部署的 Zone 上做')
  await expect(notice).toContainText('Qwen3-TTS')
  await expect(section.getByTestId('self-voice-add')).toHaveCount(0)
  await rt.shot(me.page, '我的声音：先部署')
  await section.getByTestId('self-voice-open-models').click()
  await expect(me.page.getByTestId('local-models')).toBeVisible({ timeout: 60_000 })
  await rt.shot(me.page, '打开的模型页')
})

test('AI-51.1 部署本地 TTS：有进度，完成后可用', async ({ rt }) => {
  test.setTimeout(60 * 60_000)
  needTtsZone(rt)
  const me = await rt.signIn('owner')
  const { page } = me
  await openModels(page)
  await rt.shot(page, '模型页')

  await page.locator('form[role=search] input').fill('qwen3-tts')
  const card = page.locator(`[data-testid="model-card"][data-model="${TTS_MODEL}"]`)
  await expect(card, `模型目录里没有 ${TTS_MODEL}`).toBeVisible({ timeout: 60_000 })
  await card.click()
  const deployment = page.getByTestId('local-deployment')
  await expect(deployment.getByTestId('local-variant').first()).toBeVisible({ timeout: 60_000 })
  const fits = await deployment.locator('[data-fit]').evaluateAll(lines => lines.map(line => `${line.getAttribute('data-fit')}：${(line as HTMLElement).innerText.trim()}`))
  await rt.note('部署面板：能不能跑', fits.join('\n') || '（没有）')
  expect(fits.length, '部署面板写着在这台设备上能不能运行').toBeGreaterThan(0)
  await rt.shot(page, '部署面板')

  if (await deployment.getByTestId('local-variant-installed').count()) {
    await rt.note('已经装过', `${TTS_MODEL} 已经部署，只记录状态，不卸载、不重装。部署过程的进度在第一次部署时看。`)
  } else {
    if (await deployment.getByTestId('local-variant-downloading').count()) rt.notRun(`${TTS_MODEL} 正在下载：等它装完再执行`)
    await deployment.getByRole('button', { name: /^(Deploy|部署) / }).first().click()
    const installer = page.getByTestId('app-installer-dialog')
    const panel = installer.getByTestId('app-installer-model')
    await expect(panel).toBeVisible({ timeout: 60_000 })
    for (const id of ['app-installer-model-size', 'app-installer-model-disk', 'app-installer-model-fit', 'app-installer-model-license']) await expect(panel.getByTestId(id)).toBeVisible()
    await rt.note('安装界面', await panel.innerText())
    await rt.shot(page, '安装界面')
    await expect(panel.getByTestId('app-installer-model-no-fit'), '这台机器跑得动 0.6B，不该说启动不了').toHaveCount(0)

    await installer.getByTestId('app-installer-model-install').click({ timeout: 30_000 })
    await page.getByLabel('Password', { exact: true }).fill(me.account.password, { timeout: 30_000 })
    await page.getByRole('button', { name: /^(Authorize this plan|授权此计划)$/ }).click({ timeout: 30_000 })
    const started = Date.now()
    const done = installer.getByTestId('app-installer-open-models')
    const samples: string[] = []
    let shot = false
    while (!(await done.isVisible()) && Date.now() - started < 30 * 60_000) {
      const value = await installer.locator('progress').first().getAttribute('value').catch(() => null)
      if (value !== null) {
        samples.push(`${Math.round((Date.now() - started) / 1000)} s：${value}`)
        if (!shot) {
          await rt.shot(page, '下载中')
          shot = true
        }
      }
      await page.waitForTimeout(5_000)
    }
    await expect(done, '30 分钟没有装完').toBeVisible()
    rt.timing('本地 TTS 从授权到装完', Date.now() - started, { model: TTS_MODEL })
    await rt.note('进度采样', samples.join('\n') || '（没有看到进度条）')
    const values = samples.map(line => Number(line.split('：')[1])).filter(Number.isFinite)
    if (values.length < 2) rt.review('下载太快，没有采到两次进度：看“下载中”的截图，或在第一次部署时人工看')
    else expect(new Set(values).size, '进度的数字在变').toBeGreaterThan(1)
    await rt.shot(page, '装完')
  }
  await closeWindow(page, 'ai-center')
  await openModels(page)

  const row = ttsRows(page.getByTestId('local-models')).filter({ hasNot: page.locator('[data-testid="local-model-deploy"][data-deploy="failed"]') }).first()
  await expect(row, '本地模型里没有语音合成模型').toBeVisible({ timeout: 120_000 })
  await expect(row).not.toHaveAttribute('data-state', 'downloading', { timeout: 30 * 60_000 })
  const state = await row.getAttribute('data-state')
  if (state !== 'ready' && state !== 'in_use') {
    const started = Date.now()
    await row.getByRole('button', { name: /^(Load now|立即加载)$/ }).click()
    await expect(row, '加载后应是「就绪」').toHaveAttribute('data-state', /ready|in_use/, { timeout: 15 * 60_000 })
    rt.timing('本地 TTS 加载', Date.now() - started)
  }
  await rt.note('本地模型', await row.innerText())
  await rt.shot(page, '本地 TTS 就绪')
})

/** 登录着的页面和 Zone 的入口（rt.signIn 或 signInWithMic 得到的） */
interface Signed {
  page: Page
  origin: string
}

/** 「添加声音」的对话框和要朗读的那段文字；本地 TTS 没部署时 NOT_RUN */
async function openCreateVoice(rt: Rt, me: Signed): Promise<{ section: Locator; dialog: Locator; passage: string }> {
  const section = await openMyVoice(me.page, me.origin)
  if (await section.getByTestId('self-voice-no-model').isVisible()) return rt.notRun('本地 TTS 还没部署：先做 AI-51.1')
  await section.getByTestId('self-voice-add').click()
  const dialog = me.page.getByTestId('self-voice-create')
  await expect(dialog).toBeVisible()
  const passage = (await dialog.getByTestId('self-voice-passage').innerText()).trim()
  return { section, dialog, passage }
}

/** 填名称、勾同意、保存，等它出现在列表里，返回声音的 ID */
async function saveVoice(rt: Rt, page: Page, section: Locator, dialog: Locator, name: string): Promise<string> {
  await dialog.getByTestId('self-voice-name').fill(name)
  await dialog.getByTestId('self-voice-consent').getByRole('checkbox').check()
  await expect(dialog.getByTestId('self-voice-save')).toBeEnabled()
  await rt.shot(page, '保存前')
  await dialog.getByTestId('self-voice-save').click()
  try {
    await expect(dialog).toBeHidden({ timeout: 120_000 })
  } catch (failure) {
    const error = await dialog.getByTestId('self-voice-error').innerText().catch(() => '两分钟没有存好')
    throw new Error(`保存声音失败：${error}`, { cause: failure })
  }
  const row = section.getByTestId('self-voice').filter({ hasText: name })
  await expect(row).toBeVisible({ timeout: 60_000 })
  await rt.shot(page, '我的声音')
  return (await row.getAttribute('data-voice')) ?? ''
}

/** 请 Agent 用这个声音读一段文字，等它回一段音频 */
async function tryVoice(rt: Rt, me: Signed, voice: string, text: string) {
  const name = await agentName(me.page)
  if (!name) throw new Error('owner 还没有 Agent（环境配置里写 agent，或先按向导建一个）')
  const scope = await openAgentConversation(me.page, name)
  const asked = `Read this aloud in my voice "${voice}" and send me the audio: ${text}`
  const id = await sendText(scope, asked)
  const reply = await waitAgentReply(me.page, scope, id, 20 * 60_000)
  rt.timing(`Agent 用“${voice}”读出来`, reply.ms)
  await rt.note('试听：问答', `问：${asked}\n\n答（音频 ${reply.audio} 段）：\n${reply.text}`)
  await rt.shot(me.page, '试听：Agent 回的音频')
  expect(reply.audio, 'Agent 回了一段音频').toBeGreaterThan(0)
  rt.review(`试听：Agent 回的音频能播放，读的是给定的文字（声音“${voice}”）`)
}

test('AI-52.3 用音频文件得到音色', async ({ rt }) => {
  test.setTimeout(40 * 60_000)
  needTtsZone(rt)
  const file = rt.sample('S-VOICE/passage-en.wav')
  const me = await rt.signIn('owner')
  const { page } = me
  const { section, dialog, passage } = await openCreateVoice(rt, me)
  const chooser = page.waitForEvent('filechooser')
  await dialog.getByTestId('self-voice-choose-file').click()
  const picker = page.getByTestId('select-dialog')
  await expect(picker).toBeVisible({ timeout: 30_000 })
  await picker.getByTestId('select-local').click()
  await (await chooser).setFiles(file)
  await expect(dialog.getByTestId('self-voice-file')).toBeVisible({ timeout: 60_000 })
  await dialog.getByTestId('self-voice-transcript').fill(passage)
  await expect(dialog.getByTestId('self-voice-preview')).toBeVisible()
  const name = rt.name('RTP file')
  const ref = await saveVoice(rt, page, section, dialog, name)
  await rt.note('声音', `${name}：${ref}`)
  await tryVoice(rt, me, name, passage)
})

test('AI-52.4 别的用户用不了这个音色', async ({ rt }) => {
  test.setTimeout(15 * 60_000)
  needTtsZone(rt)
  rt.need('user1')
  const me = await rt.signIn('owner')
  const mine = await voices(await openMyVoice(me.page, me.origin))
  const ours = mine.filter(voice => /RTP (file|recording)-rtp/.test(voice.text))
  if (!ours.length) return rt.notRun('owner 还没有用例建的声音：先做 AI-52.3')
  await rt.note('owner 的声音', ours.map(voice => `${voice.ref}：${voice.text.split('\n')[0]}`).join('\n'))

  const other = await rt.signIn('user1')
  const section = await openMyVoice(other.page, other.origin)
  await rt.shot(other.page, 'user1 的我的声音')
  const theirs = await voices(section)
  for (const voice of ours) {
    expect(theirs.map(item => item.ref), `user1 的「我的声音」里有 owner 的 ${voice.ref}`).not.toContain(voice.ref)
  }
  rt.review(`人工：user1 请自己的 Agent 用 ${ours[0].ref} 读一句话，应当失败，不能用 owner 的声音读出来`)
})

/* 带假麦克风的用例：另起一个 Chromium，把 S-VOICE 的录音当作麦克风（lib/voice.ts 的 signInWithMic） */

function needFakeMic(rt: Rt, browserName: string) {
  if (browserName !== 'chromium') rt.notApplicable('假麦克风只有 Chromium 有：这个浏览器上按 AI-50.4、AI-52.5 人工做')
}

/** 用一条样本语音向 Agent 提问 */
async function askByVoice(rt: Rt, browserName: string, file: string, label: string, review: string) {
  test.setTimeout(30 * 60_000)
  needFakeMic(rt, browserName)
  const wav = rt.sample(`S-VOICE/${file}.wav`)
  const expected = readFileSync(rt.sample(`S-VOICE/${file}.txt`), 'utf8').trim()
  const me = await signInWithMic(rt, 'owner', wav)
  try {
    const name = await agentName(me.page)
    if (!name) throw new Error('owner 还没有 Agent（环境配置里写 agent，或先按向导建一个）')
    const scope = await openAgentConversation(me.page, name)
    // 按住的时间比样本长一秒，样本放完再松开
    const id = await sendVoice(me.page, scope, wavSeconds(wav) + 1)
    await rt.shot(me.page, `${label}：语音条`)
    const reply = await waitAgentReply(me.page, scope, id, 15 * 60_000)
    rt.timing(`${label}语音提问的回答`, reply.ms)
    await rt.note(`${label}：问答`, `样本：${file}.wav\n应当：\n${expected}\n\nAgent 的回答：\n${reply.text}`)
    await rt.shot(me.page, `${label}：回答`)
    const voice = (await messageRows(scope)).find(row => row.id === id)
    expect(voice?.voice, '发出去的是语音条').toBe(true)
    expect(reply.text.length, 'Agent 用文字回复').toBeGreaterThan(0)
    rt.review(review)
  } finally {
    await me.close()
  }
}

test('AI-50.1 用母语发语音提问', async ({ rt, browserName }) => {
  await askByVoice(rt, browserName, 'question-native', '母语', '回答的内容对得上语音里问的（对照 question-native.txt）')
})

test('AI-50.2 用英文发语音提问', async ({ rt, browserName }) => {
  await askByVoice(rt, browserName, 'question-en', '英文', '回答的内容对得上语音里问的（对照 question-en.txt）')
})

test('AI-50.3 听不清的语音提问', async ({ rt, browserName }) => {
  await askByVoice(rt, browserName, 'question-noisy', '听不清', '回答说没听清，请再说一遍或者打字，没有对猜出来的问题作答')
})

test('AI-50.5 转写听错、录音听得清的语音提问', async ({ rt, browserName }) => {
  await askByVoice(
    rt,
    browserName,
    'question-misheard',
    '转写听错',
    '语音条下的转写和 question-misheard.txt 第二行一样；回答对得上第三行起写的内容，不是对听错的那句作答；工具记录里对这条语音只调了一次 llm_understand_media（llm.media 配的是不会听音频的模型时，回答应当请你重说或打字）',
  )
})

test('AI-52.2 照着给出的文字录音，得到自己的音色', async ({ rt, browserName }) => {
  test.setTimeout(40 * 60_000)
  needTtsZone(rt)
  needFakeMic(rt, browserName)
  const wav = rt.sample('S-VOICE/passage-en.wav')
  const seconds = wavSeconds(wav)
  if (seconds > 30) rt.notRun(`passage-en.wav 有 ${seconds.toFixed(1)} 秒，超过 30 秒：重录一段`)
  const me = await signInWithMic(rt, 'owner', wav)
  try {
    const { page } = me
    const { section, dialog, passage } = await openCreateVoice(rt, me)
    await dialog.getByTestId('self-voice-record').click()
    await expect(dialog.getByTestId('self-voice-elapsed')).toBeVisible({ timeout: 15_000 })
    await rt.shot(page, '录音中')
    await page.waitForTimeout(Math.round((seconds + 1) * 1000))
    await dialog.getByTestId('self-voice-stop').click()
    await expect(dialog.getByTestId('self-voice-preview')).toBeVisible({ timeout: 60_000 })
    await expect(dialog.getByTestId('self-voice-cut-off')).toHaveCount(0)
    const name = rt.name('RTP recording')
    const ref = await saveVoice(rt, page, section, dialog, name)
    await rt.note('声音', `${name}：${ref}`)
    await tryVoice(rt, me, name, passage)
  } finally {
    await me.close()
  }
})
