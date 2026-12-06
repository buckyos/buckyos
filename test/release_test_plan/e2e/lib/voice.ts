/**
 * AI 语音的公共步骤（AI-50～AI-53）：带假麦克风的浏览器、在 MessageHub 里按住麦克风给 Agent 发语音并等回答、
 * 打开「我的声音」、打开 AI Center 的模型页。
 *
 * 假麦克风：Chromium 只在启动时读 --use-file-for-fake-audio-capture。playwright.config.ts 给整次运行一块麦克风
 * （RTP_FAKE_AUDIO），Playwright 也不许在 describe 里改 launchOptions；而 AI-50 的三条提问、AI-52 的朗读各要一个文件。
 * 所以 signInWithMic() 在用例里另起一个 Chromium，参数同 playwright.config.ts，麦克风换成给定的 WAV（只播一遍），
 * 再走真实登录页登录。只在 Chromium 的 project（chrome、chromium、android）上用；别的浏览器上这些用例记 NOT_RUN。
 *
 *   const me = await signInWithMic(rt, 'owner', rt.sample('S-VOICE/question-en.wav'))
 *   try { … } finally { await me.close() }
 *
 * 选择器取自 Desktop 的 data-testid，与 src/frame/desktop/tests/dv/messagehub-voice.spec.ts（真实 Zone）
 * 和 tests/dv/local-models*.spec.ts、tests/e2e/pages/self-my-voice.spec.ts 一致。
 */
import { readFileSync } from 'node:fs'
import { chromium, expect, type Browser, type BrowserContext, type BrowserContextOptions, type Locator, type Page } from '@playwright/test'
import { accountOf, runEnv, zone, zoneKey, zoneOf, type Account, type Role } from './env.ts'
import { openApp, type Rt } from './rt.ts'

/** release.env.json 的 extra.voice（都可以不写） */
export interface VoiceExtra {
  /** AI-51.1 部署的本地 TTS 模型（AI Center 模型目录里的 ID 前缀），默认 qwen3-tts-12hz-0.6b */
  ttsModel?: string
}

export function voiceExtra(): VoiceExtra {
  return (runEnv.extra?.voice ?? {}) as VoiceExtra
}

/** 与 playwright.config.ts 的 chromiumArgs 相同，麦克风换成 file，只播一遍（%noloop） */
export function fakeMicArgs(file: string): string[] {
  return [
    '--autoplay-policy=no-user-gesture-required',
    '--use-fake-ui-for-media-stream',
    '--use-fake-device-for-media-stream',
    `--use-file-for-fake-audio-capture=${file}%noloop`,
    ...(zone.resolve ? [`--host-resolver-rules=${zone.resolve}`] : []),
    ...(zone.insecure ? ['--ignore-certificate-errors'] : []),
  ]
}

const CONTEXT_KEYS = ['viewport', 'screen', 'userAgent', 'deviceScaleFactor', 'isMobile', 'hasTouch', 'timezoneId', 'colorScheme'] as const

export interface MicSession {
  browser: Browser
  context: BrowserContext
  page: Page
  account: Account
  origin: string
  close(): Promise<void>
}

/**
 * 另起一个麦克风是 file 的 Chromium（同 project 的 channel 和设备参数），用 role 的账号走真实登录页登录，等到看见桌面。
 * 用完调用 close()。
 */
export async function signInWithMic(rt: Rt, role: Role, file: string): Promise<MicSession> {
  rt.need(role)
  const use = rt.info.project.use as Record<string, unknown>
  const browser = await chromium.launch({
    args: fakeMicArgs(file),
    channel: typeof use.channel === 'string' ? use.channel : undefined,
    headless: typeof use.headless === 'boolean' ? use.headless : true,
  })
  const options: BrowserContextOptions = { acceptDownloads: true, locale: 'en-US', ignoreHTTPSErrors: Boolean(zone.insecure), permissions: ['microphone'] }
  for (const key of CONTEXT_KEYS) if (use[key] !== undefined) (options as Record<string, unknown>)[key] = use[key]
  const context = await browser.newContext(options)
  const account = accountOf(role)
  const origin = zone.url
  const page = await context.newPage()
  await page.goto(`${origin}/`)
  await page.getByLabel('Username', { exact: true }).fill(account.user)
  await page.getByLabel('Password', { exact: true }).fill(account.password)
  await page.getByRole('button', { name: 'Sign In', exact: true }).click()
  await expect(page.getByRole('button', { name: 'BuckyOS' }).first()).toBeVisible({ timeout: 60_000 })
  return { browser, context, page, account, origin, close: () => browser.close().catch(() => undefined) }
}

/** WAV 文件的时长（秒），读 RIFF 头的 fmt 和 data 块 */
export function wavSeconds(file: string): number {
  const data = readFileSync(file)
  if (data.toString('ascii', 0, 4) !== 'RIFF' || data.toString('ascii', 8, 12) !== 'WAVE') throw new Error(`${file} 不是 WAV`)
  let byteRate = 0
  for (let at = 12; at + 8 <= data.length;) {
    const id = data.toString('ascii', at, at + 4)
    const size = data.readUInt32LE(at + 4)
    if (id === 'fmt ') byteRate = data.readUInt32LE(at + 16)
    if (id === 'data' && byteRate) return size / byteRate
    at += 8 + size + (size % 2)
  }
  throw new Error(`${file} 的 WAV 头里没有 fmt 或 data`)
}

/* ── 和 Agent 的会话 ──────────────────────────────────────────── */

const AGENT_GUIDE_LABEL = 'My Agent'

/** 当前用户的主 Agent 的名字：环境配置里的 agent，或者桌面 Agent 入口上显示的名字；都没有时为空 */
export async function agentName(page: Page): Promise<string> {
  const configured = zoneOf(zoneKey).agent
  if (configured) return configured
  const entry = page.getByTestId('desktop-app-agent-guide')
  if (!(await entry.waitFor({ timeout: 30_000 }).then(() => true, () => false))) return ''
  const deadline = Date.now() + 20_000
  let title = (await entry.getAttribute('title')) ?? ''
  while ((!title || title === AGENT_GUIDE_LABEL) && Date.now() < deadline) {
    await page.waitForTimeout(1_000)
    title = (await entry.getAttribute('title')) ?? ''
  }
  return title === AGENT_GUIDE_LABEL ? '' : title
}

function escapeRegExp(text: string) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

/** 打开 MessageHub 里和这个 Agent 的会话：先在会话列表里按名字找，找不到用「发起聊天」搜。返回会话所在的范围。 */
export async function openAgentConversation(page: Page, name: string): Promise<Locator> {
  const window = page.getByTestId('window-messagehub')
  if (!(await window.isVisible().catch(() => false))) await openApp(page, 'messagehub')
  const scope = (await window.waitFor({ timeout: 30_000 }).then(() => true, () => false)) ? window : page.locator('body')
  const row = scope.getByRole('button', { name: new RegExp(`^${escapeRegExp(name)}`) }).first()
  if (await row.waitFor({ timeout: 20_000 }).then(() => true, () => false)) {
    await row.click()
  } else {
    const create = scope.getByTestId('hub-create-menu')
    if (await create.isVisible().catch(() => false)) {
      await create.click()
      await page.getByTestId('new-chat').click()
    } else {
      await page.getByTestId('mobile-header-more').click()
      await page.getByRole('menuitem', { name: 'New chat', exact: true }).click()
    }
    const dialog = page.getByRole('dialog', { name: 'New chat' })
    await dialog.getByTestId('new-chat-search').fill(name)
    await expect(dialog.getByRole('option').first()).toContainText(name, { timeout: 30_000 })
    await dialog.getByRole('option').first().click()
    await dialog.getByTestId('new-chat-enter').click()
    await expect(dialog).toHaveCount(0)
  }
  await expect(scope.getByTestId('conversation-history').filter({ visible: true }).first()).toBeVisible({ timeout: 60_000 })
  await expect(scope.getByTestId('message-composer').filter({ visible: true }).first()).toBeVisible()
  return scope
}

export interface Row {
  id: string
  side: 'self' | 'peer' | ''
  text: string
  task?: string
  voice: boolean
  /** 消息里加载好的音频附件个数 */
  audio: number
}

/** 会话里的消息，按页面顺序 */
export async function messageRows(scope: Locator): Promise<Row[]> {
  const history = scope.getByTestId('conversation-history').filter({ visible: true }).first()
  return history.locator('[data-message-id]').evaluateAll(elements =>
    elements.map(element => ({
      id: element.getAttribute('data-message-id') ?? '',
      side: (element.querySelector('[data-testid="message-hover-bar"]')?.getAttribute('data-side') ?? (element.querySelector('[data-testid="delivery-status"]') ? 'self' : '')) as 'self' | 'peer' | '',
      text: ((element as HTMLElement).innerText ?? '').trim(),
      task: element.querySelector('[data-testid="message-task"]')?.getAttribute('data-state') ?? undefined,
      voice: element.getAttribute('data-testid') === 'message-voice' || Boolean(element.querySelector('[data-testid="message-voice"]')),
      audio: element.querySelectorAll('[data-testid="attachment-ready"][data-kind="audio"]').length,
    })),
  )
}

const BUSY = new Set(['accepted', 'running', 'waiting', 'waitingChild', 'waitingExternal', 'waitingInput', 'stopping', 'pausing', 'resuming', 'replySyncing'])

/**
 * 按住输入框旁的麦克风 seconds 秒再松开（假麦克风这时在放样本）。等语音条发出去，返回它的消息 ID。
 */
export async function sendVoice(page: Page, scope: Locator, seconds: number): Promise<string> {
  const before = new Set((await messageRows(scope)).filter(row => row.voice).map(row => row.id))
  const mic = scope.getByTestId('voice-record').filter({ visible: true }).first()
  await expect(mic).toBeVisible()
  const box = (await mic.boundingBox())!
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
  await page.mouse.down()
  await expect(page.getByTestId('voice-recording')).toHaveAttribute('data-phase', 'recording', { timeout: 15_000 })
  await page.waitForTimeout(Math.round(seconds * 1000))
  await page.mouse.up()
  const failed = page.getByTestId('voice-error')
  let id = ''
  await expect
    .poll(async () => {
      if (await failed.isVisible().catch(() => false)) throw new Error(`语音没有发出去：${await failed.innerText()}`)
      id = (await messageRows(scope)).find(row => row.voice && !before.has(row.id))?.id ?? ''
      return id
    }, { timeout: 60_000 })
    .not.toBe('')
  const bubble = scope.locator(`[data-testid="message-voice"][data-message-id="${id}"]`)
  await expect(bubble.getByTestId('delivery-status')).not.toHaveAttribute('data-status', 'sending', { timeout: 60_000 })
  return id
}

/** 在输入框里打一句话发出去，返回这条消息的 ID */
export async function sendText(scope: Locator, text: string): Promise<string> {
  const before = new Set((await messageRows(scope)).map(row => row.id))
  const box = scope.getByTestId('message-composer').filter({ visible: true }).first().locator('textarea')
  await box.fill(text)
  await box.press('Enter')
  const head = text.slice(0, 40)
  let id = ''
  await expect
    .poll(async () => {
      id = (await messageRows(scope)).find(row => !before.has(row.id) && row.text.includes(head))?.id ?? ''
      return id
    }, { timeout: 120_000 })
    .not.toBe('')
  return id
}

export interface Reply {
  text: string
  ms: number
  /** 回答里加载好的音频附件个数 */
  audio: number
}

/**
 * 等 Agent 在 after 这条消息之后的回答：有新的对方消息，输入框上方没有停止按钮，最后一条不在办，再稳定 settleMs。
 * 返回这一轮对方消息的文字（空行分隔）、音频附件个数和用时。
 */
export async function waitAgentReply(page: Page, scope: Locator, after: string, timeout = 10 * 60_000, settleMs = 8_000): Promise<Reply> {
  const started = Date.now()
  const controls = scope.getByTestId('turn-controls').filter({ visible: true })
  let since = 0
  let replies: Row[] = []
  while (Date.now() - started < timeout) {
    const rows = await messageRows(scope)
    const at = rows.findIndex(row => row.id === after)
    replies = (at >= 0 ? rows.slice(at + 1) : []).filter(row => row.side !== 'self' && (row.text || row.audio))
    const busy = (await controls.count()) > 0 || replies.some(row => row.task && BUSY.has(row.task))
    if (replies.length && !busy) {
      if (!since) since = Date.now()
      else if (Date.now() - since >= settleMs) {
        return { text: replies.map(row => row.text).join('\n\n'), ms: Date.now() - started, audio: replies.reduce((sum, row) => sum + row.audio, 0) }
      }
    } else since = 0
    await page.waitForTimeout(1_000)
  }
  throw new Error(`等了 ${Math.round(timeout / 1000)} 秒，Agent 没有回答完。看到的：${JSON.stringify(replies.map(row => row.text.slice(0, 200)))}`)
}

/* ── 我的声音 ─────────────────────────────────────────────────── */

/**
 * 打开个人资料里的「AI 素材 › 我的声音」：桌面上鼠标移到任务栏头像，点「Manage account」；
 * 手机上（或桌面上找不到时）打开「用户与 Agent」的“我”页面。
 */
export async function openMyVoice(page: Page, origin: string): Promise<Locator> {
  const avatar = page.getByTestId('desktop-taskbar-avatar')
  let opened = false
  if (await avatar.isVisible().catch(() => false)) {
    await avatar.hover()
    const manage = page.getByTestId('taskbar-profile-card').getByRole('button', { name: 'Manage account' })
    opened = await manage.waitFor({ timeout: 10_000 }).then(() => true, () => false)
    if (opened) await manage.click()
  }
  if (!opened) await page.goto(`${origin}/app/users-agents/self`)
  const section = page.getByTestId('self-my-voice')
  await expect(section).toBeVisible({ timeout: 60_000 })
  await section.scrollIntoViewIfNeeded()
  // 读完模型和声音：出现「添加声音」、没部署模型的提示，或读取失败的提示
  await expect(section.getByTestId('self-voice-add').or(section.getByTestId('self-voice-no-model')).or(section.getByTestId('self-voice-models-error')).first()).toBeVisible({ timeout: 60_000 })
  return section
}

/** 「我的声音」列表里各个声音的名字和 ID */
export async function voices(section: Locator): Promise<Array<{ ref: string; text: string }>> {
  const list = section.getByTestId('self-voice')
  return list.evaluateAll(rows => rows.map(row => ({ ref: row.getAttribute('data-voice') ?? '', text: (row as HTMLElement).innerText.trim() })))
}

/* ── AI Center 的模型页 ───────────────────────────────────────── */

/** 打开 AI Center 的「模型」页，等「本地模型」一栏出来 */
export async function openModels(page: Page): Promise<Locator> {
  const icon = page.getByTestId('desktop-app-ai-center')
  if (await icon.isVisible().catch(() => false)) await icon.click()
  else await openApp(page, 'ai-center')
  await page.getByRole('button', { name: /^(Models|模型)$/ }).first().click()
  const local = page.getByTestId('local-models')
  await expect(local).toBeVisible({ timeout: 60_000 })
  return local
}

/** 本地模型里的语音合成模型（行上写着「语音合成 · 用于个人音色」） */
export const ttsRows = (local: Locator) => local.getByTestId('local-model-row').filter({ has: local.page().getByTestId('local-model-tts') })
