/**
 * The Agent browser's tasks and sign-ins on a real Zone, with the real model and real websites
 * (notepads/agent-browser-product-upgrade-todo.md §6 items 4, 5 and 11; Agent Browser Protocol §5.2, §5.3, §7.4):
 *
 *   BUCKYOS_TEST_MODEL_DV=1 BUCKYOS_TEST_BROWSER_AGENT=jarvis.test.buckyos.io \
 *     pnpm exec playwright test --config=playwright.dv.config.ts tests/dv/agent-browser.tasks.spec.ts
 *
 * Every task is a work session of the Agent and costs tokens, so nothing runs without `BUCKYOS_TEST_MODEL_DV=1`.
 * Needs what `agent-browser.spec.ts` needs (a ready Agent of the admin user whose browser is available) and the
 * Internet: the-internet.herokuapp.com, www.saucedemo.com and example.com, public test sites with published test
 * accounts. The owner's hands on the page go through the App's screen (a click, Tab, typing), never through the
 * Agent's Playwright. Left behind: the tasks in the browser conversation; the sign-ins are cleared at the end.
 */
import { createHash } from 'node:crypto'
import { expect, test, type APIRequestContext, type Browser, type BrowserContext, type Page } from '@playwright/test'
import { openFromAllApps } from '../e2e/fixtures/desktop'

type Json = Record<string, any> // eslint-disable-line @typescript-eslint/no-explicit-any

const zone = process.env.BUCKYOS_TEST_ZONE_HOST || 'test.buckyos.io'
const origin = `https://${zone}`
const base = process.env.BUCKYOS_UI_DV_BASE_URL || origin
const owner = process.env.BUCKYOS_TEST_ADMIN_USER || 'devtest'
const ownerPassword = process.env.BUCKYOS_TEST_ADMIN_PASSWORD || 'bucky2025'
const AGENT = process.env.BUCKYOS_TEST_BROWSER_AGENT || `webby.${zone}`
const ownerDid = `did:bns:${owner}`
/** A task starts after intent analysis made a work session of it; the model takes its time. */
const START = { timeout: 300_000 }
const DONE = 900_000
/** The App reads the tasks every 5 seconds. */
const READ = { timeout: 15_000 }

test.describe.configure({ mode: 'serial' })
test.skip(process.env.BUCKYOS_TEST_MODEL_DV !== '1', 'sends tasks to the model: set BUCKYOS_TEST_MODEL_DV=1')

// ── The Zone ──

function hashPassword(username: string, password: string, nonce: number): string {
  const original = createHash('sha256').update(`${password}${username}.buckyos`, 'utf8').digest('base64')
  return createHash('sha256').update(`${original}${nonce}`, 'utf8').digest('base64')
}

async function rpc(request: APIRequestContext, service: string, method: string, params: Json, token?: string): Promise<Json> {
  const seq = Date.now()
  const response = await request.post(`${origin}/kapi/${service}`, { data: { method, params, sys: token ? [seq, token] : [seq] } })
  const body = await response.json().catch(() => ({ error: `HTTP ${response.status()}` })) as { result?: Json; error?: string }
  if (body.error) throw new Error(String(body.error))
  return body.result ?? {}
}

async function apiLogin(request: APIRequestContext): Promise<Json> {
  const nonce = Date.now()
  return rpc(request, 'control-panel', 'auth.login', {
    username: owner, password: hashPassword(owner, ownerPassword, nonce), appid: 'control-panel',
    target: { kind: 'system', service_id: 'control-panel' }, login_nonce: nonce, remember_me: true,
  })
}

async function signIn(browser: Browser): Promise<{ context: BrowserContext; page: Page }> {
  const context = await browser.newContext({ ignoreHTTPSErrors: true, viewport: { width: 1440, height: 1000 } })
  const page = await context.newPage()
  await page.goto(`${base}/`)
  await page.getByLabel('Username', { exact: true }).fill(owner)
  await page.getByLabel('Password', { exact: true }).fill(ownerPassword)
  await page.getByRole('button', { name: 'Sign In', exact: true }).click()
  await expect(page.getByRole('button', { name: 'BuckyOS', exact: true }).first()).toBeVisible({ timeout: 40_000 })
  return { context, page }
}

/** The test's own session lasts about 15 minutes; a task takes longer, so it signs in again every 10. */
let token = ''
let tokenAt = 0
async function agent(request: APIRequestContext, method: string, params: Json = {}): Promise<Json> {
  if (Date.now() - tokenAt > 600_000) { token = String((await apiLogin(request)).session_token); tokenAt = Date.now() }
  return rpc(request, AGENT, method, params, token)
}

interface Card { session_id: string; title: string; state: string; paused?: string; turns?: number; finished_at_ms: number | null }
/** The tasks of the browser conversation: the work sessions of its current UI Session, oldest first. */
async function tasks(request: APIRequestContext): Promise<Card[]> {
  const status = await agent(request, 'browser.status')
  if (!status.default_session_id) return []
  const conversation = await agent(request, 'ui.conversation', { peer_did: ownerDid, session_id: status.default_session_id })
  const sid = conversation.current?.session_id
  if (!sid) return []
  const tree = await agent(request, 'session.work_tree', { sid })
  return ((tree.sessions ?? []) as Card[]).sort((a, b) => Number((a as Json).created_at_ms) - Number((b as Json).created_at_ms))
}
const card = async (request: APIRequestContext, sid: string) => (await tasks(request)).find((item) => item.session_id === sid)
const group = async (request: APIRequestContext) => (await agent(request, 'browser.status')).groups[0] as Json
const signIns = async (request: APIRequestContext) => ((await agent(request, 'browser.sign_ins')).sign_ins ?? []) as Json[]

// ── The App ──

async function openBrowser(page: Page) {
  await openFromAllApps(page, 'agent-browser')
  const root = page.getByTestId('agent-browser')
  await expect(root).toBeVisible()
  if ((await root.getAttribute('data-agent')) !== AGENT) await page.getByTestId(`ab-agent-${AGENT}`).click()
  await expect(root).toHaveAttribute('data-agent', AGENT)
  await expect(root).not.toHaveAttribute('data-view', 'pending', { timeout: 40_000 })
}

async function showPage(page: Page) {
  const root = page.getByTestId('agent-browser')
  if ((await root.getAttribute('data-view')) === 'home') await page.getByTestId('ab-home-button').click()
  await expect(root).toHaveAttribute('data-view', 'page')
  await expect(page.getByTestId('ab-screen')).toHaveAttribute('data-status', 'open', { timeout: 40_000 })
}

async function showHome(page: Page) {
  const root = page.getByTestId('agent-browser')
  if ((await root.getAttribute('data-view')) !== 'home') await page.getByTestId('ab-home-button').click()
  await expect(root).toHaveAttribute('data-view', 'home')
}

/** `lands`: where the site sends it, when not to `address` itself. */
async function browse(page: Page, address: string, lands = address) {
  await showPage(page)
  const input = page.getByTestId('ab-address-input')
  await input.click()
  await input.fill(address)
  await input.press('Enter')
  await expect(input).toHaveValue(new RegExp(lands.replace(/^https?:\/\//, '').replace(/\/$/, '').replace(/[.?]/g, '\\$&')), { timeout: 30_000 })
  await page.waitForTimeout(2500)
}

/** A task from the "+" of the page on the screen. */
async function giveTask(page: Page, note: string) {
  await showPage(page)
  await page.getByTestId('ab-plus').click()
  await page.getByTestId('ab-plus-task').click()
  await page.getByTestId('ab-task-note').fill(note)
  await page.getByTestId('ab-task-confirm').click()
  await expect(page.getByTestId('ab-task-sheet')).toHaveCount(0)
}

async function agentMenu(page: Page, item: 'pause' | 'stop' | 'continue' | 'chat') {
  await page.getByTestId('ab-agent').click()
  await page.getByTestId('ab-agent-menu').getByTestId(`ab-agent-${item}`).click()
}

/** The owner types into the page: a click on an empty spot of it, then Tab to the field. */
async function typeIntoPage(page: Page, tabs: number, ...steps: Array<{ text?: string; key?: string }>) {
  const box = (await page.getByTestId('ab-screen-canvas').boundingBox())!
  await page.mouse.click(box.x + box.width * 0.93, box.y + box.height * 0.9)
  for (let i = 0; i < tabs; i++) { await page.keyboard.press('Tab'); await page.waitForTimeout(150) }
  for (const step of steps) {
    if (step.text) await page.keyboard.type(step.text, { delay: 40 })
    if (step.key) await page.keyboard.press(step.key)
    await page.waitForTimeout(200)
  }
}

/** Chromium's tab strip and toolbar: a browser with a display (`display: virtual`) shows its whole window on the screen. */
const TOOLBAR = 87
/** A click on the page at `x(width)`, `y` in CSS pixels of the page. */
async function clickPage(page: Page, x: (width: number) => number, y: number) {
  const [width, height] = ((await page.getByTestId('ab-screen-surface').getAttribute('data-viewport')) ?? '1x1').split('x').map(Number)
  const top = display === 'virtual' ? TOOLBAR : 0
  const box = (await page.getByTestId('ab-screen-canvas').boundingBox())!
  await page.mouse.click(box.x + (x(width) / width) * box.width, box.y + ((y + top) / height) * box.height)
}

/** Records the avatar's state twice a second, from now on. */
const watchAvatar = (page: Page) => page.evaluate(() => {
  const w = window as unknown as { __abStates: Array<[number, string]>; __abWatch: number }
  w.__abStates = []
  window.clearInterval(w.__abWatch)
  w.__abWatch = window.setInterval(() => w.__abStates.push([Date.now(), document.querySelector('[data-testid="ab-agent"]')?.getAttribute('data-state') ?? '']), 500)
})
const avatarStates = (page: Page, from: number, to: number) =>
  page.evaluate(([a, b]) => (window as unknown as { __abStates: Array<[number, string]> }).__abStates.filter(([at]) => at >= a && at <= b).map(([, state]) => state), [from, to] as const)

let context: BrowserContext
let page: Page
let display = 'headless'

test.beforeAll(async ({ browser, request }) => {
  ({ context, page } = await signIn(browser))
  test.setTimeout(180_000)
  const status = await agent(request, 'browser.status')
  display = String(status.display ?? 'headless')
  test.skip(!status.available || !status.enabled, `the browser of ${AGENT} is not available`)
  await agent(request, 'browser.hand_back', { group_id: 'default' })
  // An empty queue: what an earlier run left open (a failed run can leave the queue halted) is taken out.
  const ended = ['succeeded', 'failed', 'stopped']
  for (const left of (await tasks(request)).filter((item) => !ended.includes(item.state))) {
    await agent(request, 'session.stop', { sid: left.session_id, scope: 'session' })
  }
  await expect.poll(async () => (await tasks(request)).filter((item) => !ended.includes(item.state)).length, { timeout: 60_000 }).toBe(0)
  await openBrowser(page)
})
test.afterAll(async () => { await context?.close() })

test('tasks one at a time: the second waits and starts after a success; pause, continue and the chat while one runs', async ({ request }) => {
  test.setTimeout(3_600_000)
  const avatar = page.getByTestId('ab-agent')
  await browse(page, 'https://the-internet.herokuapp.com/')
  const before = new Set((await tasks(request)).map((item) => item.session_id))
  const fresh = async () => (await tasks(request)).filter((item) => !before.has(item.session_id))

  // The Agent is free: the page and the task go to it.
  await watchAvatar(page)
  await giveTask(page, 'On this website, open these example pages one after another by clicking their links on the start page: A/B Testing, Checkboxes, Dropdown, Inputs. For each page tell me its main heading.')
  await expect(avatar).toHaveAttribute('data-state', 'agent', START)
  await expect.poll(async () => (await fresh()).length, START).toBe(1)
  const first = (await fresh())[0]
  const startedAt = Date.now()

  // Busy: the next one waits in the queue, paused by it, without a Turn.
  await giveTask(page, 'Tell me the main heading of https://example.com/ .')
  await expect.poll(async () => (await fresh()).length, START).toBe(2)
  const second = (await fresh())[1]
  await expect.poll(async () => { const c = await card(request, second.session_id); return `${c?.state}:${c?.paused}:${c?.turns}` }, READ).toBe('paused:queue:0')
  await showHome(page)
  await expect(page.getByTestId('ab-task-queued')).toHaveAttribute('data-sid', second.session_id, READ)
  await expect(page.getByTestId('ab-status-bar-task')).toContainText('1', READ)

  // The chat while it runs: the task goes on.
  await agentMenu(page, 'chat')
  await expect(page.getByTestId('ab-chat-sheet')).toBeVisible()
  await expect(avatar).toHaveAttribute('data-state', 'agent')
  await page.getByTestId('ab-chat-sheet-close').click()

  // Pause and take over: the task is paused, the page is the owner's, the queue does not move.
  await page.waitForTimeout(10_000)
  await agentMenu(page, 'pause')
  const pausedAt = Date.now()
  await expect(avatar).toHaveAttribute('data-state', 'held')
  expect((await group(request)).user_hold).toBe(true)
  await expect.poll(async () => { const c = await card(request, first.session_id); return `${c?.state}:${c?.paused}` }, { timeout: 120_000 }).toBe('paused:user')
  expect((await card(request, second.session_id))?.state).toBe('paused')
  await page.waitForTimeout(8_000)
  expect((await card(request, second.session_id))?.turns ?? 0).toBe(0)

  // Let it continue: the page goes back, the owner's words reach the task, it resumes.
  await agentMenu(page, 'continue')
  await page.getByTestId('ab-continue-note').fill('Go on from the page as it is now.')
  await page.getByTestId('ab-continue-confirm').click()
  const resumedAt = Date.now()
  await expect(avatar).toHaveAttribute('data-state', 'agent', START)
  expect((await group(request)).user_hold).toBe(false)

  // It finishes; the one waiting starts by itself.
  await expect.poll(async () => (await card(request, first.session_id))?.state, { timeout: DONE, intervals: [5_000] }).toMatch(/succeeded|failed/)
  const firstDone = await card(request, first.session_id)
  console.log(`DV first task: ${JSON.stringify(firstDone)}`)
  expect(firstDone?.state).toBe('succeeded')
  // From the start to the pause and from the continue to the end the ring is blue: it never falls back to idle.
  const running = [...await avatarStates(page, startedAt, pausedAt - 1_000), ...await avatarStates(page, resumedAt + 15_000, Number(firstDone?.finished_at_ms ?? Date.now()) - 1_000)]
  console.log(`DV avatar while the first task ran: ${JSON.stringify(Object.fromEntries([...new Set(running)].map((s) => [s, running.filter((x) => x === s).length])))}`)
  expect(running.filter((state) => state === 'idle')).toEqual([])
  await expect.poll(async () => (await card(request, second.session_id))?.turns ?? 0, { timeout: START.timeout, intervals: [3_000] }).toBeGreaterThan(0)
  await expect.poll(async () => (await card(request, second.session_id))?.state, { timeout: DONE, intervals: [5_000] }).toMatch(/succeeded|failed/)
  console.log(`DV second task: ${JSON.stringify(await card(request, second.session_id))}`)
  await expect(avatar).toHaveAttribute('data-state', 'idle', READ)
})

test('a stopped task stops the queue until the owner continues it; a waiting one is taken off without stopping it', async ({ request }) => {
  test.setTimeout(3_600_000)
  const avatar = page.getByTestId('ab-agent')
  await browse(page, 'https://the-internet.herokuapp.com/')
  const before = new Set((await tasks(request)).map((item) => item.session_id))
  const fresh = async () => (await tasks(request)).filter((item) => !before.has(item.session_id))

  await giveTask(page, 'On this website, open the first eight example pages one after another by clicking their links on the start page, and for each tell me its main heading.')
  await expect(avatar).toHaveAttribute('data-state', 'agent', START)
  await expect.poll(async () => (await fresh()).length, START).toBe(1)
  const running = (await fresh())[0]
  await giveTask(page, 'Tell me the main heading of https://example.com/ .')
  await giveTask(page, 'Tell me the title of https://www.iana.org/help/example-domains .')
  await expect.poll(async () => (await fresh()).length, START).toBe(3)
  const [, next, extra] = await fresh()

  // A waiting one is taken off: stopped before its first Turn.
  await showHome(page)
  await page.locator(`[data-testid="ab-task-queued"][data-sid="${extra.session_id}"]`).getByTestId('ab-task-remove').click()
  await expect.poll(async () => { const c = await card(request, extra.session_id); return `${c?.state}:${c?.turns}` }, READ).toBe('stopped:0')

  // Stop and take over while it operates: it ends at once, the page is the owner's at once.
  await page.waitForTimeout(15_000)
  await agentMenu(page, 'stop')
  await expect.poll(async () => (await card(request, running.session_id))?.state, READ).toBe('stopped')
  await expect.poll(async () => { const g = await group(request); return `${g.controller}:${g.user_hold}:${g.lease ? 'lease' : '-'}` }, { timeout: 5_000 }).toBe('user:false:-')
  await expect(avatar).not.toHaveAttribute('data-state', 'agent', READ)

  // The queue stops: the next one does not start by itself.
  await showHome(page)
  await expect(page.getByTestId('ab-task-halted')).toHaveAttribute('data-sid', running.session_id, READ)
  await page.waitForTimeout(20_000)
  expect(await card(request, next.session_id)).toMatchObject({ state: 'paused', paused: 'queue', turns: 0 })

  // "Continue" in home's to-dos: the next one starts.
  await page.getByTestId('ab-task-continue').click()
  await expect.poll(async () => (await card(request, next.session_id))?.turns ?? 0, { timeout: START.timeout, intervals: [3_000] }).toBeGreaterThan(0)
  await expect.poll(async () => (await card(request, next.session_id))?.state, { timeout: DONE, intervals: [5_000] }).toMatch(/succeeded|failed/)
  console.log(`DV after continue: ${JSON.stringify(await card(request, next.session_id))}`)
  await expect(page.getByTestId('ab-task-halted')).toHaveCount(0, READ)
})

test('sign-ins: the owner signs in, a wrong password is not one, the Agent asks for one and checks one; sign out of one site, clear them all', async ({ request }) => {
  test.setTimeout(3_600_000)
  const avatar = page.getByTestId('ab-agent')
  const record = async (host: string) => (await signIns(request)).find((item) => item.host === host)
  // From no sign-in at all: a record of an earlier run, under the site's other name, would take the Agent's report.
  if ((await signIns(request)).length) await agent(request, 'browser.clear_profile')
  const turnsBefore = (await tasks(request)).length

  // The owner, wrong password: nothing is recorded.
  await browse(page, 'https://the-internet.herokuapp.com/login')
  await typeIntoPage(page, 1, { text: 'tomsmith' }, { key: 'Tab' }, { text: 'not-the-password' }, { key: 'Enter' })
  await page.waitForTimeout(12_000)
  expect((await record('the-internet.herokuapp.com'))?.state ?? 'none').not.toBe('pending')

  // The owner signs in: pending, by the rule alone (no task, no model). A fresh page: the error's close link would take the first Tab.
  await browse(page, 'https://the-internet.herokuapp.com/login')
  await typeIntoPage(page, 1, { text: 'tomsmith' }, { key: 'Tab' }, { text: 'SuperSecretPassword!' }, { key: 'Enter' })
  await expect.poll(async () => (await record('the-internet.herokuapp.com'))?.state, { timeout: 30_000 }).toBe('pending')
  expect((await tasks(request)).length).toBe(turnsBefore)
  await showHome(page)
  await expect(page.locator('[data-testid="ab-signin"][data-host="the-internet.herokuapp.com"]')).toHaveAttribute('data-state', 'pending', READ)

  // The Agent asks the owner to sign in; the owner types the password and lets it continue; it reports who.
  await browse(page, 'https://www.saucedemo.com/')
  await giveTask(page, 'Sign me in on this website with the user name standard_user. I type the password myself: ask me to take over when the password is needed. Then tell me how many products the page lists.')
  await expect(avatar).toHaveAttribute('data-state', 'held', { timeout: 600_000 })
  const handover = await group(request)
  console.log(`DV handover: ${JSON.stringify(handover.handover)}`)
  await showPage(page)
  // Into the password field itself (centred, 228 px down the page): Tab could run past the page into Chromium's toolbar.
  await clickPage(page, (width) => width / 2, 228)
  for (const step of [{ key: 'Control+a' }, { text: 'secret_sauce' }, { key: 'Enter' }]) {
    if (step.text) await page.keyboard.type(step.text, { delay: 40 })
    if (step.key) await page.keyboard.press(step.key)
    await page.waitForTimeout(200)
  }
  await page.waitForTimeout(5_000)
  await agentMenu(page, 'continue')
  await page.getByTestId('ab-continue-note').fill('I typed the password and pressed Enter. Go on.')
  await page.getByTestId('ab-continue-confirm').click()
  await expect.poll(async () => (await record('www.saucedemo.com'))?.state, { timeout: DONE, intervals: [5_000] }).toBe('signed_in')
  console.log(`DV saucedemo: ${JSON.stringify(await record('www.saucedemo.com'))}`)
  await expect(avatar).toHaveAttribute('data-state', 'idle', { timeout: DONE })

  // "Check" on a pending one: the Agent looks at the page the sign-in was noticed on (/secure, which shows no account
  // name) and reports it signed in, or reports nothing; the owner is signed in, so the row never goes.
  expect((await record('the-internet.herokuapp.com'))?.url).toBe('https://the-internet.herokuapp.com/secure')
  await showHome(page)
  const asked = new Set((await tasks(request)).map((item) => item.session_id))
  await page.locator('[data-testid="ab-signin"][data-host="the-internet.herokuapp.com"]').getByTestId('ab-signin-check').click()
  await expect.poll(async () => (await tasks(request)).find((item) => !asked.has(item.session_id))?.state ?? 'none', { timeout: DONE, intervals: [5_000] }).toMatch(/succeeded|failed/)
  const checked = await record('the-internet.herokuapp.com')
  console.log(`DV the-internet checked: ${JSON.stringify(checked)}`)
  expect(checked?.state).toMatch(/signed_in|pending/)
  const row = page.locator('[data-testid="ab-signin"][data-host="the-internet.herokuapp.com"]')
  await expect(row).toHaveAttribute('data-state', checked!.state, READ)

  // Sign out of one website: its cookies and data go, and its row (ABP §7.4); the other one stays signed in.
  await row.getByTestId('ab-signin-out').click()
  await page.getByTestId('ab-signout-accept').click()
  await expect.poll(async () => (await record('the-internet.herokuapp.com'))?.state ?? 'gone', READ).toBe('gone')
  await expect(row).toHaveCount(0, READ)
  expect((await record('www.saucedemo.com'))?.state).toBe('signed_in')
  await browse(page, 'https://the-internet.herokuapp.com/secure', 'https://the-internet.herokuapp.com/login')
  expect((await group(request)).tabs.find((tab: Json) => tab.active)?.url).toBe('https://the-internet.herokuapp.com/login')

  // Clear every sign-in: the list is empty.
  await showHome(page)
  await page.getByTestId('ab-signins-clear').click()
  await page.getByTestId('ab-signins-clear-accept').click()
  await expect.poll(async () => (await signIns(request)).length, { timeout: 60_000 }).toBe(0)
  await expect(page.getByTestId('ab-signins-empty')).toBeVisible({ timeout: 60_000 })
})
