import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from '../fixtures/desktop'
import { opened, seed, spiderObjects } from '../fixtures/agentBrowserSite'

/**
 * The browser conversation's tasks (agent-browser-product-upgrade TODO §3.4, §3.5, §3.7) on the mock Agent Service
 * and the MessageHub mock: the "+" at the end of the address, the queue the Agent Service keeps (one task at a time,
 * stopped after one that failed), the avatar's states and menu, and the status bar. The Agent's side — a task message
 * became a work session, it succeeded, failed — is played through `window.__agentBrowserMock.tasks`; the App reads the
 * tasks every few seconds, so what the Agent does shows within one read.
 */

const AGENT = 'codeassistant'
const SELF = 'did:buckyos:user:self'
const OWN = { viewerDid: SELF, ownerDid: SELF, mode: 'self' as const }
/** The App reads the tasks every 5 seconds. */
const READ = { timeout: 10_000 }

interface MockWork { sid: string; title: string; state: string; paused: string | null }
interface BrowserMock {
  rpc: Array<{ agentId: string; method: string; params: Record<string, unknown> }>
  agentAcquire(agentId: string): boolean
  tasks: Record<'add' | 'succeed' | 'fail' | 'ask' | 'list' | 'posts', (agentId: string, ...args: unknown[]) => unknown>
}
interface HubMock {
  reader(context: typeof OWN, sessionId: string): { timeline?: Array<{ from: string; content: { content?: string } }> }
}
type MockWindow = { __agentBrowserMock: BrowserMock; __messageHubMock: HubMock }

const rpcCalls = (page: Page, method: string) =>
  page.evaluate((m) => (window as unknown as MockWindow).__agentBrowserMock.rpc.filter((call) => call.method === m).map((call) => call.params), method)
/** The methods the service received from `from` on, in order, among those named. */
const calls = (page: Page, methods: string[], from = 0) =>
  page.evaluate(([list, start]) => (window as unknown as MockWindow).__agentBrowserMock.rpc.slice(start).filter((call) => list.includes(call.method)).map((call) => ({ method: call.method, params: call.params })), [methods, from] as const)
const rpcCount = (page: Page) => page.evaluate(() => (window as unknown as MockWindow).__agentBrowserMock.rpc.length)
/** The Agent's side of the tasks. */
const agentTasks = (page: Page, method: 'add' | 'succeed' | 'fail' | 'ask', ...args: unknown[]) =>
  page.evaluate(([m, agent, list]) => (window as unknown as MockWindow).__agentBrowserMock.tasks[m](agent, ...list), [method, AGENT, args] as const)
const works = (page: Page) => page.evaluate((agent) => (window as unknown as MockWindow).__agentBrowserMock.tasks.list(agent) as MockWork[], AGENT)
const browserSession = async (page: Page) => String((await rpcCalls(page, 'browser.bind_default')).at(-1)?.session_id ?? '')
/** What the owner sent in the browser conversation, oldest first. */
const sent = async (page: Page) => {
  const session = await browserSession(page)
  return page.evaluate(([context, s, self]) => ((window as unknown as MockWindow).__messageHubMock.reader(context, s).timeline ?? []).filter((message) => message.from === self).map((message) => message.content.content ?? ''), [OWN, session, SELF] as const)
}

async function browse(page: Page, address: string) {
  const input = page.getByTestId('ab-address-input')
  await input.click()
  await input.fill(address)
  await input.press('Enter')
  await expect(input).toHaveValue(address)
  await expect(page.getByTestId('ab-screen-canvas')).toBeVisible()
}

async function openBrowser(page: Page, address = 'example.com') {
  await page.goto('/?scenario=normal')
  await openFromAllApps(page, 'agent-browser')
  await page.getByTestId(`ab-agent-${AGENT}`).click()
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-view', 'home')
  await page.getByTestId('ab-home-button').click()
  await expect(page.getByTestId('ab-screen')).toHaveAttribute('data-status', 'open')
  await browse(page, address)
}

/** A task from the "+" of the page on the screen; returns the confirmation's text as it was pressed. */
async function giveTask(page: Page, note: string) {
  await page.getByTestId('ab-plus').click()
  await page.getByTestId('ab-plus-task').click()
  await page.getByTestId('ab-task-note').fill(note)
  const confirm = page.getByTestId('ab-task-confirm')
  const label = await confirm.textContent()
  await confirm.click()
  await expect(page.getByTestId('ab-task-sheet')).toHaveCount(0)
  return label
}

async function agentMenu(page: Page, item: 'pause' | 'stop' | 'continue' | 'chat') {
  await page.getByTestId('ab-agent').click()
  await page.getByTestId('ab-agent-menu').getByTestId(`ab-agent-${item}`).click()
}

test.use({ viewport: { width: 1280, height: 900 } })

test('the “+” of a page: its two ways out in the order the page suggests, nothing about who operates', async ({ page }) => {
  await openBrowser(page)
  await page.getByTestId('ab-plus').click()
  const sheet = page.getByTestId('ab-plus-sheet')
  await expect(sheet).toHaveAccessibleName('For this website')
  await expect(sheet.getByTestId('ab-plus-page')).toHaveText('example.comexample.com')
  // A page of no known kind: adding it as a source first.
  await expect(sheet.getByTestId('ab-plus-choices')).toHaveAttribute('data-hint', 'unknown')
  const choices = sheet.getByTestId('ab-plus-choices').getByRole('button')
  await expect(choices).toHaveCount(2)
  await expect(choices.nth(0)).toHaveAttribute('data-testid', 'ab-plus-add')
  await expect(choices.nth(0)).toHaveAttribute('data-first', 'true')
  await expect(choices.nth(0)).toContainText('Add this website to your sources')
  await expect(choices.nth(1)).toContainText('Ask CodeAssistant to do something on this website')
  await expect(sheet).not.toContainText(/take over|hand back/i)
  expect((await rpcCalls(page, 'browser.page_hint')).length).toBeGreaterThan(0)
  await page.keyboard.press('Escape')
  await expect(sheet).toHaveCount(0)

  // A page to get something done on (a sign-in): the task first.
  await browse(page, 'example.com/login')
  await page.getByTestId('ab-plus').click()
  await expect(sheet.getByTestId('ab-plus-choices')).toHaveAttribute('data-hint', 'task')
  await expect(choices.nth(0)).toHaveAttribute('data-testid', 'ab-plus-task')
  await expect(choices.nth(0)).toHaveAttribute('data-first', 'true')
  await page.keyboard.press('Escape')

  // No website to act on — home, a blank tab: the "+" is the task's box at once, without a page.
  await page.getByTestId('ab-home-button').click()
  await page.getByTestId('ab-plus').click()
  await expect(page.getByTestId('ab-task-sheet')).toBeVisible()
  await expect(page.getByTestId('ab-task-page')).toHaveCount(0)
  await expect(page.getByTestId('ab-plus-sheet')).toHaveCount(0)
  await page.getByTestId('ab-task-cancel').click()
  await page.getByTestId('ab-home-button').click()
  await page.getByTestId('ab-tabs-button').click()
  await page.getByTestId('ab-tab-new').click()
  await expect(page.getByTestId('ab-address-input')).toHaveValue('')
  await page.getByTestId('ab-plus').click()
  await expect(page.getByTestId('ab-task-sheet')).toBeVisible()
  await expect(page.getByTestId('ab-task-page')).toHaveCount(0)
})

test('adding the website as a source; then it is being added; a source already is one, and opens its feeds', async ({ page }) => {
  await seed(page, { spider: spiderObjects() })
  await openBrowser(page)
  await page.getByTestId('ab-plus').click()
  await page.getByTestId('ab-plus-add').click()
  const add = page.getByTestId('ab-add-sheet')
  await expect(add).toHaveAccessibleName('Add example.com to your sources')
  await expect(add.getByTestId('ab-add-page')).toHaveText('example.comexample.com')
  await expect(add.getByTestId('ab-add-confirm')).toHaveText('Give it to CodeAssistant')
  await add.getByTestId('ab-add-note').fill('Only the blog')
  await add.getByTestId('ab-add-confirm').click()
  await expect(add).toHaveCount(0)
  await expect.poll(async () => (await sent(page)).at(-1) ?? '').toContain('Please add this website as a reading source.\nURL: https://example.com')

  await page.getByTestId('ab-plus').click()
  const adding = page.getByTestId('ab-plus-add')
  await expect(adding).toContainText('Being added to your sources')
  await expect(adding).toBeDisabled()
  await expect(page.getByTestId('ab-plus-choices')).toHaveAttribute('data-source', 'adding')
  await page.keyboard.press('Escape')

  await browse(page, 'news.ycombinator.com')
  await page.getByTestId('ab-plus').click()
  await expect(page.getByTestId('ab-plus-choices')).toHaveAttribute('data-source', 'source')
  await expect(page.getByTestId('ab-plus-add')).toContainText('Already one of your sources')
  await page.getByTestId('ab-plus-add').click()
  await expect(page.getByTestId('ab-plus-sheet')).toHaveCount(0)
  await expect.poll(() => opened(page)).toContain('source:spider:news-ycombinator-com')
})

test('the queue: a free Agent gets the page with the task; later ones wait, start after a success, stop after a failure until continued', async ({ page }) => {
  test.setTimeout(120_000)
  await openBrowser(page, 'example.com/login')
  const avatar = page.getByTestId('ab-agent')
  const status = page.getByTestId('ab-status-bar-task')

  // Free: the confirmation gives it to the Agent, the page is handed over and the task message sent (K6).
  expect(await giveTask(page, 'Sign me in')).toBe('Give it to CodeAssistant')
  await expect.poll(() => rpcCalls(page, 'browser.hand_to_agent')).toEqual([{ group_id: 'default' }])
  await expect.poll(sent.bind(null, page)).toEqual(['Please do this task in my browser.\nURL: https://example.com/login\nTitle: example.com\nLanguage: en\n\nSign me in'])
  const first = String(await agentTasks(page, 'add', 'Sign in'))
  await expect(avatar).toHaveAttribute('data-state', 'agent', READ)
  await expect(status).toHaveText('CodeAssistant: Sign in · page view only')

  // Busy: the confirmation says how many are ahead, and the page stays where it is.
  await page.getByTestId('ab-plus').click()
  await page.getByTestId('ab-plus-task').click()
  await expect(page.getByTestId('ab-task-confirm')).toHaveText('Add to the queue (1 ahead)')
  await expect(page.getByTestId('ab-queue-note')).toContainText('CodeAssistant is busy')
  await page.getByTestId('ab-task-note').fill('Then download the invoice')
  await page.getByTestId('ab-task-confirm').click()
  await expect.poll(async () => (await sent(page)).length).toBe(2)
  expect(await rpcCalls(page, 'browser.hand_to_agent')).toHaveLength(1)
  const second = String(await agentTasks(page, 'add', 'Download the invoice'))
  await expect(status).toHaveText('CodeAssistant: Sign in · page view only · 1 waiting', READ)
  expect((await works(page)).map((work) => `${work.state}:${work.paused}`)).toEqual(['running:null', 'paused:queue'])

  // The first succeeds: the next starts by itself.
  await agentTasks(page, 'succeed', first)
  await expect(status).toHaveText('CodeAssistant: Download the invoice · page view only', READ)

  // It fails: the queue stops, and what was added after it waits.
  const third = String(await agentTasks(page, 'add', 'Print it'))
  await agentTasks(page, 'fail', second)
  await expect(status).toHaveText('Queue stopped · 1 waiting', READ)
  await expect(avatar).toHaveAttribute('data-state', 'idle')
  await expect(avatar).toHaveAttribute('title', 'The queue is stopped: “Download the invoice” failed. 1 waiting until you continue it in Home.')
  await page.getByTestId('ab-plus').click()
  await page.getByTestId('ab-plus-task').click()
  await expect(page.getByTestId('ab-task-confirm')).toHaveText('Add to the queue (the queue is stopped)')
  await expect(page.getByTestId('ab-queue-note')).toContainText('The queue is stopped')
  await page.getByTestId('ab-task-cancel').click()

  // Home's to-dos continue it (`session.resume` of the first waiting one).
  await page.getByTestId('ab-home-button').click()
  await page.getByTestId('ab-task-continue').click()
  await expect.poll(() => rpcCalls(page, 'session.resume')).toEqual([{ sid: third }])
  await expect(status).toHaveText('CodeAssistant: Print it · page view only', READ)

  // A waiting task is taken off the queue (`session.stop` of its session); one that never started stops nothing.
  const fourth = String(await agentTasks(page, 'add', 'Archive it'))
  const queued = page.getByTestId('ab-task-queued')
  await expect(queued).toHaveAttribute('data-sid', fourth, READ)
  await queued.getByTestId('ab-task-remove').click()
  await expect.poll(() => rpcCalls(page, 'session.stop')).toEqual([{ sid: fourth, scope: 'session' }])
  await expect(queued).toHaveCount(0, READ)
  await agentTasks(page, 'succeed', third)
  await expect(status).toHaveText('Idle', READ)
  expect((await works(page)).map((work) => work.state)).toEqual(['succeeded', 'failed', 'succeeded', 'stopped'])
})

test('the avatar while a task runs: pause and take over, let it continue with a message, stop and take over', async ({ page }) => {
  test.setTimeout(90_000)
  await openBrowser(page)
  await giveTask(page, 'Book two tickets')
  const sid = String(await agentTasks(page, 'add', 'Book tickets'))
  const avatar = page.getByTestId('ab-agent')
  await expect(avatar).toHaveAttribute('data-state', 'agent', READ)
  await expect(avatar).toHaveAttribute('title', 'CodeAssistant is working on “Book tickets”. The page is view only.')

  // Pause and take over: the task is paused first, then the page taken.
  await page.getByTestId('ab-agent').click()
  await expect(page.getByTestId('ab-agent-menu-status')).toHaveText('CodeAssistant is working on “Book tickets”. The page is view only.')
  await expect(page.getByTestId('ab-agent-pause')).toContainText('The task pauses and the page is yours')
  let from = await rpcCount(page)
  await page.getByTestId('ab-agent-pause').click()
  await expect(avatar).toHaveAttribute('data-state', 'held')
  expect(await calls(page, ['session.pause', 'browser.take_over', 'session.resume'], from)).toEqual([
    { method: 'session.pause', params: { sid } },
    { method: 'browser.take_over', params: { group_id: 'default' } },
  ])
  await expect(avatar).toHaveAttribute('title', '“Book tickets” is paused and the page is yours. CodeAssistant goes on when you let it continue.')
  await expect(page.getByTestId('ab-status-bar-task')).toHaveText('Paused: Book tickets')

  // Let it continue: the page goes back, what the owner wrote is posted to the task, and then it resumes.
  await agentMenu(page, 'continue')
  await page.getByTestId('ab-continue-note').fill('I entered the code, go on')
  from = await rpcCount(page)
  await page.getByTestId('ab-continue-confirm').click()
  await expect(avatar).toHaveAttribute('data-state', 'agent')
  expect(await calls(page, ['browser.hand_back', 'session.resume', 'session.post'], from)).toEqual([
    { method: 'browser.hand_back', params: { group_id: 'default' } },
    { method: 'session.post', params: { sid, text: 'I entered the code, go on' } },
    { method: 'session.resume', params: { sid } },
  ])

  // Stop and take over while the Agent holds the page: the task is stopped, the page taken and the hold let go.
  await page.evaluate((agent) => (window as unknown as MockWindow).__agentBrowserMock.agentAcquire(agent), AGENT)
  from = await rpcCount(page)
  await agentMenu(page, 'stop')
  await expect(avatar).toHaveAttribute('data-state', 'idle')
  expect(await calls(page, ['session.stop', 'browser.take_over', 'browser.hand_back'], from)).toEqual([
    { method: 'session.stop', params: { sid, scope: 'session' } },
    { method: 'browser.take_over', params: { group_id: 'default' } },
    { method: 'browser.hand_back', params: { group_id: 'default' } },
  ])
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-operable', 'true')
  expect((await works(page)).map((work) => work.state)).toEqual(['stopped'])

  // A task that waits on its question while the owner has the page: letting it continue answers the question, with
  // what the owner wrote or a fixed line, instead of a message to the task.
  await giveTask(page, 'Sign me in')
  const signing = String(await agentTasks(page, 'add', 'Sign in'))
  await expect(avatar).toHaveAttribute('data-state', 'agent', READ)
  for (const [note, answer] of [['Typed it, go on', 'Typed it, go on'], ['', 'Done. Go on.']]) {
    const asked = String(await agentTasks(page, 'ask', true, signing))
    await agentTasks(page, 'ask', false, signing)
    await agentMenu(page, 'pause')
    await expect(avatar).toHaveAttribute('data-state', 'held')
    await agentMenu(page, 'continue')
    await page.getByTestId('ab-continue-note').fill(note)
    from = await rpcCount(page)
    await page.getByTestId('ab-continue-confirm').click()
    await expect.poll(() => page.evaluate((id) => (window as unknown as { __messageHubMockNotify: { view(id: string): { status: string; result?: { values?: { text?: string } } } } }).__messageHubMockNotify.view(id), asked)).toMatchObject({ status: 'answered', result: { values: { text: answer } } })
    expect(await calls(page, ['browser.hand_back', 'session.post', 'session.resume'], from)).toEqual([
      { method: 'browser.hand_back', params: { group_id: 'default' } },
      { method: 'session.resume', params: { sid: signing } },
    ])
  }
  await agentTasks(page, 'succeed', signing)

  // A question of the task: yellow, and the avatar opens the conversation.
  await giveTask(page, 'Find a cheaper flight')
  await agentTasks(page, 'add', 'Cheaper flight')
  await expect(avatar).toHaveAttribute('data-state', 'agent', READ)
  await agentTasks(page, 'ask', true)
  await expect(avatar).toHaveAttribute('data-state', 'asking', READ)
  await avatar.click()
  await expect(page.getByTestId('ab-chat-sheet')).toBeVisible()
  await avatar.click()
  await expect(page.getByTestId('ab-chat-sheet')).toHaveCount(0)
})

test('the status bar only reports: the task in front, nothing to press; a phone has none', async ({ page }) => {
  await openBrowser(page)
  const bar = page.getByTestId('ab-status-bar')
  await expect(bar).toBeVisible()
  await expect(bar.getByTestId('ab-status-bar-task')).toHaveText('Idle')
  await expect(bar.getByRole('button')).toHaveCount(0)
  await expect(bar.getByRole('link')).toHaveCount(0)
  await expect(bar.locator('input, a, [tabindex]')).toHaveCount(0)
  // It sits under the stage, one line high.
  const stage = await page.getByTestId('ab-stage').boundingBox()
  const line = await bar.boundingBox()
  expect(Math.round(line?.y ?? 0)).toBeGreaterThanOrEqual(Math.round((stage?.y ?? 0) + (stage?.height ?? 0)) - 1)
  expect(line?.height ?? 99).toBeLessThanOrEqual(32)
})
