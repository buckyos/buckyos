/**
 * Personal Agent 的公共步骤，冒烟集和用户旅程都用：确保有 Agent、打开和它的会话、提问并等回答。
 *
 *   const me = await rt.signIn('owner')
 *   const agent = await ensureAgent(rt, me)                 // 没有就按桌面 My Agent 入口的向导建一个
 *   const chat = await openAgentChat(me.page, agent)        // MessageHub 里和它的会话
 *   const reply = await askAgent(chat, 'What\'s the weather in Tokyo today?', { timeout: 10 * 60_000 })
 *   await rt.note('回答全文', reply.text)
 *
 * 全部走用户看得到的界面，判定也只看界面：气泡、任务区（message-task）、输入框上方的停止按钮（turn-controls）。
 * 选择器取自 Desktop 的 data-testid 和 en-US 文案，与 src/frame/desktop/tests/e2e/real/ 下验证过的真实 Zone 用例一致。
 */
import { expect, type Locator, type Page } from '@playwright/test'
import { zoneKey, zoneOf } from './env.ts'
import { openApp, type Rt, type Session } from './rt.ts'

/** 桌面 My Agent 入口在还没有 Agent 时的名字（中英文界面都是这个） */
export const AGENT_GUIDE_LABEL = 'My Agent'

export interface AgentInfo {
  /** 显示名：桌面 My Agent 入口和 MessageHub 里看到的名字 */
  name: string
  /** 向导里显示的 DID；用已有的 Agent 时为空 */
  did?: string
  /** 这次用例新建的 */
  created: boolean
}

export interface EnsureAgentOptions {
  /** 新建时填的昵称；不填用向导预填的 */
  nickname?: string
  /** 新建时填的公开简介 */
  bio?: string
  /** 新建时上传的头像（本机文件路径） */
  avatar?: string
  /** 向导每一步截图，默认 true */
  shots?: boolean
  /** 等创建完成的上限，默认 10 分钟 */
  createTimeout?: number
}

/** 对话区所在的范围：桌面上是 MessageHub 窗口，手机上是整页 */
export type ChatScope = Page | Locator

/** 桌面上的 My Agent 入口 */
export const agentEntry = (page: Page) => page.getByTestId('desktop-app-agent-guide')

function escapeRegExp(text: string) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

function pageOf(scope: ChatScope): Page {
  return typeof (scope as Locator).page === 'function' ? (scope as Locator).page() : (scope as Page)
}

/** 入口刚加载时显示 My Agent，几秒内刷新成主 Agent 的名字；最多等 waitMs 看它会不会变 */
export async function settledEntryTitle(page: Page, waitMs = 20_000): Promise<string> {
  const entry = agentEntry(page)
  await expect(entry).toBeVisible({ timeout: 60_000 })
  const deadline = Date.now() + waitMs
  let title = (await entry.getAttribute('title')) ?? ''
  while (title === AGENT_GUIDE_LABEL && Date.now() < deadline) {
    await page.waitForTimeout(1_000)
    title = (await entry.getAttribute('title')) ?? ''
  }
  return title
}

/**
 * 确保当前用户有一个可用的 Agent。
 * - 环境配置里写了 agent（ZoneEnv.agent）就用它；
 * - 桌面 My Agent 入口已经显示某个名字，就是已有的主 Agent；
 * - 否则点入口：出现向导就新建，出现创建进度就等它完成。
 */
export async function ensureAgent(rt: Rt, me: Session, options: EnsureAgentOptions = {}): Promise<AgentInfo> {
  const page = me.page
  const configured = zoneOf(zoneKey).agent
  if (configured) return { name: configured, created: false }
  const title = await settledEntryTitle(page)
  if (title && title !== AGENT_GUIDE_LABEL) return { name: title, created: false }
  if (options.shots !== false) await rt.shot(page, 'Agent 入口：还没有 Agent')
  await agentEntry(page).click()
  const wizard = page.getByTestId('window-agent-setup')
  const fresh = wizard.getByTestId('agent-setup-name')
  const status = wizard.getByTestId('agent-setup-status')
  const occupied = wizard.getByTestId('agent-setup-slot-occupied')
  const limited = wizard.getByTestId('agent-setup-limited')
  const opened = await fresh.or(status).or(occupied).or(limited).first().waitFor({ timeout: 60_000 }).then(() => true, () => false)
  if (!opened) {
    // 入口没来得及刷新、实际已经有 Agent：点开的是 Agent 的主页
    const again = await settledEntryTitle(page, 30_000)
    if (again && again !== AGENT_GUIDE_LABEL) return { name: again, created: false }
    throw new Error('点 My Agent 入口后既没有出现向导，也没有出现已有 Agent')
  }
  if (await limited.isVisible()) rt.notRun(`${me.role} 的账号类型不能创建 Agent：${await limited.innerText()}`)
  if (await occupied.isVisible()) throw new Error(`向导说这台 BuckyOS 只运行一个 Agent，已被占用：${await occupied.innerText()}`)
  if (await status.isVisible()) {
    // 之前开始的创建还没完成：等它
    const name = await waitCreation(rt, page, options)
    return { name, created: true }
  }
  return createWithWizard(rt, page, options)
}

/** 在已经打开的向导里一步步走完（向导：身份与权限 → 运行配置 → 消息通道 → 确认） */
export async function createWithWizard(rt: Rt, page: Page, options: EnsureAgentOptions = {}): Promise<AgentInfo> {
  const shots = options.shots !== false
  const wizard = page.getByTestId('window-agent-setup')
  const started = Date.now()
  const name = wizard.getByTestId('agent-setup-name')
  await expect(name).toBeVisible({ timeout: 60_000 })
  // 用户名检查：可用，或者按建议换一个（从桌面入口进来时向导自己会换成建议的名字）
  const available = wizard.getByTestId('agent-setup-name-available')
  const unavailable = wizard.getByTestId('agent-setup-name-unavailable')
  await expect(available.or(unavailable).first()).toBeVisible({ timeout: 60_000 })
  if (await unavailable.isVisible()) {
    const suggestion = unavailable.getByRole('button')
    if (!(await suggestion.count())) throw new Error(`预填的用户名不可用，也没有建议：${await unavailable.innerText()}`)
    await suggestion.first().click()
    await expect(available).toBeVisible({ timeout: 60_000 })
  }
  if (options.nickname) await wizard.getByTestId('agent-setup-nickname').fill(options.nickname)
  if (options.bio) await wizard.getByTestId('agent-setup-bio').fill(options.bio)
  if (options.avatar) {
    await wizard.getByTestId('agent-setup-avatar-choose').click()
    const chooser = page.waitForEvent('filechooser')
    await page.getByTestId('select-dialog').getByTestId('select-local').click()
    await (await chooser).setFiles(options.avatar)
    await expect(page.getByTestId('select-dialog')).toHaveCount(0)
  }
  const did = (await wizard.getByTestId('agent-setup-did').innerText().catch(() => '')).trim()
  if (shots) await rt.shot(page, '向导 1 账号资料')
  const next = wizard.getByTestId('agent-setup-next')
  await next.click()

  await expect(wizard.getByTestId('agent-setup-owner')).toBeVisible()
  await expect(next).toBeEnabled({ timeout: 60_000 })
  if (shots) await rt.shot(page, '向导 2 权限')
  await next.click()

  await expect(wizard.getByRole('combobox', { name: 'Agent template' })).toBeVisible({ timeout: 60_000 })
  await expect(next).toBeEnabled({ timeout: 60_000 })
  if (shots) await rt.shot(page, '向导 3 运行配置')
  await next.click()

  // 消息通道默认“只用 Message Center”，不用填任何东西
  await expect(wizard.getByTestId('agent-setup-channel-none')).toBeVisible()
  if (shots) await rt.shot(page, '向导 4 消息通道')
  await next.click()

  const confirmName = wizard.getByTestId('agent-setup-confirm-name')
  await expect(confirmName).toBeVisible()
  const display = (await confirmName.innerText()).trim()
  if (shots) await rt.shot(page, '向导 5 确认')
  await wizard.getByTestId('agent-setup-create').click()
  rt.timing('向导填写', Date.now() - started)
  await waitCreation(rt, page, options)
  await expect(agentEntry(page)).toHaveAttribute('title', display, { timeout: 60_000 })
  if (shots) await rt.shot(page, 'Agent 入口：已显示新 Agent')
  return { name: display, did: did || undefined, created: true }
}

/** 等创建进度走完，关掉向导；返回向导成功提示里的名字 */
async function waitCreation(rt: Rt, page: Page, options: EnsureAgentOptions): Promise<string> {
  const wizard = page.getByTestId('window-agent-setup')
  const status = wizard.getByTestId('agent-setup-status')
  await expect(status).toBeVisible({ timeout: 60_000 })
  if (options.shots !== false) await rt.shot(page, '向导 6 创建中')
  const started = Date.now()
  const success = wizard.getByTestId('agent-setup-status-success')
  const failure = wizard.getByTestId('agent-setup-status-failure')
  await expect(success.or(failure).first()).toBeVisible({ timeout: options.createTimeout ?? 10 * 60_000 })
  rt.timing('创建 Agent（点“创建”到就绪）', Date.now() - started)
  if (options.shots !== false) await rt.shot(page, '向导 7 创建结果')
  if (await failure.isVisible()) throw new Error(`创建 Agent 失败：${await failure.innerText()}`)
  const text = (await success.innerText()).trim()
  const name = /[“「"](.+?)[”」"]/.exec(text)?.[1] ?? text
  await wizard.getByTestId('agent-setup-close').click()
  await expect(wizard).toHaveCount(0)
  return name
}

/**
 * 打开 MessageHub，进入和这个 Agent 的会话（它的默认会话）。
 * 先在会话列表里按名字找；列表里没有时用“新聊天”按名字搜。
 */
export async function openAgentChat(page: Page, agent: AgentInfo | string): Promise<ChatScope> {
  const name = typeof agent === 'string' ? agent : agent.name
  await openApp(page, 'messagehub')
  const window = page.getByTestId('window-messagehub')
  const scope: ChatScope = (await window.waitFor({ timeout: 30_000 }).then(() => true, () => false)) ? window : page
  const row = scope.getByRole('button', { name: new RegExp(`^${escapeRegExp(name)}`) }).first()
  if (await row.waitFor({ timeout: 20_000 }).then(() => true, () => false)) {
    await row.click()
  } else {
    await scope.getByTestId('hub-create-menu').click()
    await page.getByRole('menuitem', { name: 'New chat', exact: true }).click()
    const dialog = page.getByRole('dialog', { name: 'New chat' })
    await dialog.getByTestId('new-chat-search').fill(name)
    await expect(dialog.getByRole('option', { selected: true })).toContainText(name, { timeout: 30_000 })
    await dialog.getByTestId('new-chat-enter').click()
    await expect(dialog).toHaveCount(0)
  }
  await expect(scope.getByTestId('conversation-history')).toBeVisible({ timeout: 60_000 })
  await expect(scope.getByTestId('message-composer')).toBeVisible()
  return scope
}

/** 在会话列表里新建一个会话并进入（同一个 Agent 的不同话题，互不带上下文） */
export async function newAgentSession(scope: ChatScope, sessionName: string) {
  const page = pageOf(scope)
  const sidebar = scope.getByTestId('session-sidebar')
  if (!(await sidebar.isVisible())) {
    const phoneList = page.getByTestId('mobile-header-list')
    if (await phoneList.count()) await phoneList.click()
    else await scope.getByRole('button', { name: 'Sessions', exact: true }).click()
  }
  await sidebar.getByRole('button', { name: 'New Session', exact: true }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Session name', { exact: true }).fill(sessionName)
  await dialog.getByRole('button', { name: 'Create', exact: true }).click()
  await expect(dialog).toHaveCount(0)
  if (await sidebar.isVisible()) {
    const close = sidebar.getByRole('button', { name: 'Close', exact: true })
    if (await close.count()) await close.click()
  }
  await expect(scope.getByTestId('conversation-history')).toBeVisible({ timeout: 60_000 })
}

/** 任务区（message-task 的 data-state）里表示“还在办”的状态 */
const BUSY_TASK_STATES = new Set(['accepted', 'running', 'waiting', 'waitingChild', 'waitingExternal', 'waitingInput', 'stopping', 'pausing', 'resuming', 'replySyncing'])
/** 停下来等人的状态：主机重启中断、被暂停 */
const HALTED_TASK_STATES = new Set(['interrupted', 'paused'])

interface Row {
  id: string
  side: 'self' | 'peer' | ''
  text: string
  task?: string
  edited: boolean
  workCards: number
  workComplete: boolean
  /** 附件的种类：image、video、audio、file、object、voice */
  kinds: string[]
  hasMedia: boolean
  /** 气泡里链接的地址（Markdown 链接显示的是文字，地址只在 href 里） */
  links: string[]
}

async function readRows(history: Locator): Promise<Row[]> {
  return history.locator('[data-message-id]').evaluateAll(elements =>
    elements.map(element => {
      const cards = element.querySelector('[data-testid="work-cards"]')
      return {
        id: element.getAttribute('data-message-id') ?? '',
        side: (element.querySelector('[data-testid="message-hover-bar"]')?.getAttribute('data-side') ?? (element.querySelector('[data-testid="delivery-status"]') ? 'self' : '')) as 'self' | 'peer' | '',
        text: (element as HTMLElement).innerText ?? '',
        task: element.querySelector('[data-testid="message-task"]')?.getAttribute('data-state') ?? undefined,
        edited: Boolean(element.querySelector('[data-testid="edited-marker"]')),
        workCards: element.querySelectorAll('[data-testid="work-card"],[data-testid="todo-card"]').length,
        workComplete: !cards || cards.getAttribute('data-complete') === 'true',
        // 气泡本身就是 message-media / message-attachments / message-voice；里面每个附件加载好后是 attachment-ready[data-kind]
        kinds: [
          ...Array.from(element.querySelectorAll('[data-testid="attachment-ready"]')).map(item => item.getAttribute('data-kind') ?? 'file'),
          ...(element.matches('[data-testid="message-voice"]') ? ['voice'] : []),
        ],
        hasMedia: element.matches('[data-testid="message-media"],[data-testid="message-attachments"],[data-testid="message-voice"]'),
        links: Array.from(element.querySelectorAll('a[href]')).map(link => (link as HTMLAnchorElement).href).filter(href => /^https?:/i.test(href)),
      }
    }),
  )
}

export interface AskOptions {
  /** 等回答的上限，默认 10 分钟 */
  timeout?: number
  /** 随问题一起发的本机文件 */
  attach?: string[]
  /** Agent 反问时（输入框变成回答状态）自动回答这一句；不给就停下，返回 asked */
  answer?: string
  /** 回答里带了工作卡片（simple / plan work）时，等卡片全部结束；默认 false */
  waitWork?: boolean
  /** 回答完以后再看几秒，确认没有新的消息，默认 5 秒 */
  settleMs?: number
}

export interface AgentReply {
  /** Agent 这一轮发出的全部气泡的文字（按顺序，空行分隔） */
  text: string
  /** 从按下发送到回答结束 */
  ms: number
  /** 回答过程中看到了“在工作”：任务区、输入框上方的停止按钮或进行中的工作卡片 */
  working: boolean
  /** 从按下发送到第一次看到“在工作” */
  workingAfterMs?: number
  /** 这一轮结束时的状态 */
  outcome: 'answered' | 'asked' | 'halted' | 'failed'
  /** 结束时最后一个 Agent 气泡的任务状态（没有任务区时为空） */
  taskState?: string
  /** Agent 这一轮的气泡 */
  bubbles: string[]
  /** Agent 这一轮带回的附件和媒体个数（还没加载出来的也算） */
  media: number
  /** 加载出来的附件的种类，例如 image、video、audio、file；语音消息记为 voice */
  mediaKinds: string[]
  /** 回答里带的工作卡片个数 */
  workCards: number
  /** Agent 这一轮的消息编号，给 replyMediaKinds 用 */
  ids: string[]
  /** 回答里出现的网址：链接的 href 加正文里直接写出的网址，去重 */
  links: string[]
}

/** 等到对话前台没有正在办的事：输入框上方没有“正在处理”和停止按钮、最后一个 Agent 气泡的任务不在进行中 */
export async function waitAgentIdle(scope: ChatScope, options: { timeout?: number } = {}) {
  const history = scope.getByTestId('conversation-history')
  const controls = scope.getByTestId('turn-controls')
  const blocked = scope.getByTestId('composer-blocked')
  await expect
    .poll(
      async () => {
        if ((await controls.isVisible()) || (await blocked.isVisible())) return 'busy'
        const rows = await readRows(history)
        const last = [...rows].reverse().find(row => row.side !== 'self')
        return last?.task && BUSY_TASK_STATES.has(last.task) ? 'busy' : 'idle'
      },
      { timeout: options.timeout ?? 5 * 60_000, intervals: [1_000, 2_000, 5_000] },
    )
    .toBe('idle')
}

/** 把本机文件放进输入框的附件（系统文件选择器的“从这台设备选择”） */
export async function attachLocal(scope: ChatScope, files: string[]) {
  const page = pageOf(scope)
  const composer = scope.getByTestId('message-composer')
  await composer.getByRole('button', { name: 'Add attachment', exact: true }).click()
  const dialog = page.getByTestId('select-dialog')
  const chooser = page.waitForEvent('filechooser')
  await dialog.getByTestId('select-local').click()
  await (await chooser).setFiles(files)
  await expect(dialog).toHaveCount(0)
  for (const file of files) {
    const base = file.split(/[\\/]/).pop()!
    await expect(composer.getByRole('button', { name: `Remove ${base}`, exact: true })).toBeVisible({ timeout: 60_000 })
  }
}

/**
 * 发一句话给 Agent，等它这一轮回答完，返回回答的文字和过程。
 * 回答完：出现了 Agent 的新气泡；输入框上方没有停止按钮；最后一个气泡的任务区（如果有）已结束；
 * 要等工作卡片时卡片全部结束；然后再看 settleMs 没有新变化。
 */
export async function askAgent(scope: ChatScope, text: string, options: AskOptions = {}): Promise<AgentReply> {
  const page = pageOf(scope)
  const history = scope.getByTestId('conversation-history')
  const composer = scope.getByTestId('message-composer')
  const controls = scope.getByTestId('turn-controls')
  const blocked = scope.getByTestId('composer-blocked')
  const answerState = composer.getByTestId('composer-answer')
  await expect(history).toBeVisible({ timeout: 60_000 })
  await waitAgentIdle(scope)
  const before = new Set((await readRows(history)).map(row => row.id))
  if (options.attach?.length) await attachLocal(scope, options.attach)
  const box = composer.locator('textarea')
  await box.fill(text)
  const sent = Date.now()
  await box.press('Enter')
  await expect(history.getByText(text.slice(0, 40)).first()).toBeVisible({ timeout: 120_000 })

  const timeout = options.timeout ?? 10 * 60_000
  const settle = options.settleMs ?? 5_000
  let working = false
  let workingAt: number | undefined
  let answered = false
  let doneSince = 0
  let last: Row[] = []
  const peerRows = (rows: Row[]) => rows.filter(row => !before.has(row.id) && row.side !== 'self' && !row.text.includes(text.slice(0, 40)))
  while (Date.now() - sent < timeout) {
    const rows = await readRows(history)
    const mine = peerRows(rows)
    last = mine
    const tail = mine.at(-1)
    // 输入框上方的“Agent 正在处理你的消息”和停止按钮
    const controlsShown = (await controls.isVisible()) || (await blocked.isVisible())
    const busyTask = mine.some(row => row.task && BUSY_TASK_STATES.has(row.task))
    const busyWork = mine.some(row => row.workCards > 0 && !row.workComplete)
    if (!working && (controlsShown || busyTask || busyWork)) {
      working = true
      workingAt = Date.now() - sent
    }
    if (await answerState.isVisible()) {
      if (options.answer && !answered) {
        answered = true
        await composer.getByRole('textbox').fill(options.answer)
        await composer.getByRole('textbox').press('Enter')
        await expect(answerState).toHaveCount(0, { timeout: 60_000 })
        doneSince = 0
        continue
      }
      return reply('asked', mine, sent, working, workingAt)
    }
    if (tail?.task && HALTED_TASK_STATES.has(tail.task)) return reply('halted', mine, sent, working, workingAt)
    const finished = Boolean(tail) && !controlsShown && !busyTask && (!options.waitWork || !busyWork)
    if (finished) {
      if (!doneSince) doneSince = Date.now()
      else if (Date.now() - doneSince >= settle) return reply(tail?.task === 'failed' ? 'failed' : 'answered', mine, sent, working, workingAt)
    } else doneSince = 0
    await page.waitForTimeout(1_000)
  }
  throw new Error(`等了 ${Math.round(timeout / 1000)} 秒，Agent 还没回答完。最后看到：${JSON.stringify(last.map(row => ({ task: row.task, workCards: row.workCards, workComplete: row.workComplete, text: row.text.slice(0, 200) })))}`)
}

function reply(outcome: AgentReply['outcome'], rows: Row[], sent: number, working: boolean, workingAt?: number): AgentReply {
  return {
    text: rows.map(row => row.text.trim()).join('\n\n'),
    ms: Date.now() - sent,
    working,
    workingAfterMs: workingAt,
    outcome,
    taskState: rows.at(-1)?.task,
    bubbles: rows.map(row => row.text.trim()),
    media: rows.reduce((sum, row) => sum + Math.max(row.kinds.length, row.hasMedia ? 1 : 0), 0),
    mediaKinds: rows.flatMap(row => row.kinds),
    workCards: rows.reduce((sum, row) => sum + row.workCards, 0),
    ids: rows.map(row => row.id),
    links: [...new Set([...rows.flatMap(row => row.links), ...rows.flatMap(row => row.text.match(/https?:\/\/[^\s)）\]」>"'，。]+/g) ?? [])])],
  }
}

/**
 * 等这一轮回答里的附件加载出来，返回加载好的附件种类（image、video、audio、file…）。
 * 生成的图片、音频、视频常在文字回答之后才加载好；等到出现 kind 或超时为止。
 */
export async function replyMediaKinds(scope: ChatScope, answer: AgentReply, kind?: string, timeout = 120_000): Promise<string[]> {
  const history = scope.getByTestId('conversation-history')
  const ids = new Set(answer.ids)
  const read = async () => (await readRows(history)).filter(row => ids.has(row.id)).flatMap(row => row.kinds)
  const deadline = Date.now() + timeout
  let kinds = await read()
  while (Date.now() < deadline && (kind ? !kinds.includes(kind) : kinds.length < answer.media)) {
    await pageOf(scope).waitForTimeout(2_000)
    kinds = await read()
  }
  return kinds
}

/** 把一轮回答写进证据：全文、用时、有没有看到“在工作” */
export async function recordReply(rt: Rt, label: string, question: string, answer: AgentReply) {
  rt.timing(`${label}：提问到回答`, answer.ms, { working: answer.working, workingAfterMs: answer.workingAfterMs ?? null, outcome: answer.outcome })
  await rt.note(`${label}：问答`, `问：${question}\n\n结果：${answer.outcome}${answer.taskState ? `（任务 ${answer.taskState}）` : ''}；用时 ${(answer.ms / 1000).toFixed(1)} 秒；${answer.working ? `第 ${((answer.workingAfterMs ?? 0) / 1000).toFixed(1)} 秒看到在工作` : '没有看到工作中的提示'}；附件 ${answer.media} 个${answer.mediaKinds.length ? `（${answer.mediaKinds.join('、')}）` : ''}；链接 ${answer.links.length} 个；工作卡片 ${answer.workCards} 张\n\n答：\n${answer.text}${answer.links.length ? `\n\n链接：\n${answer.links.join('\n')}` : ''}`)
}
