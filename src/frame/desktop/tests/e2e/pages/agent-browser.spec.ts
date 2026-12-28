import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from '../fixtures/desktop'
import { closeSelect, pickLocal, pickZone, selectDialog, selectGoto } from '../fixtures/selectDialog'

/**
 * The Agent browser on the mock Agent Service (src/app/agent-browser/mock): the App speaks the wire format of
 * design/opendan/protocol/Agent Browser Protocol.md to it, and the specs read what the service received from
 * `window.__agentBrowserMock`, which also plays the Agent's side (lease, release, handover request).
 */

const AGENT = 'codeassistant'
const MOCK_CONTROL_PANEL = 'buckyos.mock.control-panel.v1'

type MockElement = 'input' | 'select' | 'alert' | 'confirm' | 'prompt' | 'upload' | 'download' | 'location' | 'newTab' | 'signIn'
interface MockRect { x: number; y: number; width: number; height: number }
/** A message the mock service received, as far as the specs look at it. */
interface Message {
  [field: string]: unknown
  type: string
  kind?: string
  action?: string
  phase?: string
  x?: number
  y?: number
  button?: string
  url?: string
  viewport?: { width: number; height: number; mobile: boolean }
}
interface Received { agentId: string; groupId: string; dropped: boolean; message: Message }
interface MockControl {
  log: Received[]
  rpc: Array<{ agentId: string; method: string; params: Record<string, unknown> }>
  uploads: Array<{ requestId: string; name: string; source: 'zone' | 'local'; done: boolean }>
  rects(width: number): Record<MockElement, MockRect>
  page(agentId: string): { text: string; composition: string; selected: number[]; dialog: string; files: string[]; scrollY: number; signedIn: boolean; url: string } | null
  agentAcquire(agentId: string): boolean
  agentOpen(agentId: string, url: string): boolean
  agentRelease(agentId: string, state?: 'done' | 'stuck', note?: string): void
  agentRequestHandover(agentId: string, reason: 'password' | 'captcha' | 'other', note?: string): void
  agentAsk(agentId: string, waiting: boolean): void
  setAvailability(agentId: string, patch: { enabled?: boolean; available?: boolean; unavailable?: string | null }): void
  dropConnections(agentId: string): void
}
type MockWindow = { __agentBrowserMock: MockControl }

test.use({ viewport: { width: 1280, height: 900 } })

const received = (page: Page, type: string) =>
  page.evaluate((t) => (window as unknown as MockWindow).__agentBrowserMock.log.filter((entry) => entry.message.type === t), type)
const inputs = async (page: Page, kind: string) => (await received(page, 'input')).filter((entry) => entry.message.kind === kind)
const rpcCalls = (page: Page, method: string) =>
  page.evaluate((m) => (window as unknown as MockWindow).__agentBrowserMock.rpc.filter((call) => call.method === m), method)
const mockPage = (page: Page) =>
  page.evaluate((a) => (window as unknown as MockWindow).__agentBrowserMock.page(a), AGENT)
/** The Agent's side: `agentAcquire`, `agentRelease(state, note)`, `agentRequestHandover(reason, note)`, `agentAsk(waiting)`. */
const agentSide = (page: Page, method: 'agentAcquire' | 'agentRelease' | 'agentRequestHandover' | 'agentAsk', ...args: unknown[]) =>
  page.evaluate(([m, list]) => ((window as unknown as MockWindow).__agentBrowserMock[m] as (...values: unknown[]) => unknown)(...list), [method, [AGENT, ...args]] as const)

/** Opens the App and, with several Agents, stops at the question whose browser to use. */
async function openApp(page: Page) {
  await page.goto('/?scenario=normal')
  await openFromAllApps(page, 'agent-browser')
  await expect(page.getByTestId('agent-browser')).toBeVisible()
}

/** Picks the Agent and goes to its browser's screen: a browser with no page yet opens at home, which does not connect it. */
async function enterAgent(page: Page, agentId = AGENT) {
  await page.getByTestId(`ab-agent-${agentId}`).click()
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-agent', agentId)
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-view', 'home')
  await page.getByTestId('ab-home-button').click()
  await expect(page.getByTestId('ab-screen')).toHaveAttribute('data-status', 'open')
}

async function browse(page: Page, address: string) {
  const input = page.getByTestId('ab-address-input')
  await input.click()
  await input.fill(address)
  await input.press('Enter')
  await expect(page.getByTestId('ab-screen-canvas')).toHaveAttribute('data-seq', /\d+/)
  await expect(page.getByTestId('ab-screen-canvas')).toBeVisible()
}

async function openBrowser(page: Page, address = 'example.com') {
  await openApp(page)
  await enterAgent(page)
  await browse(page, address)
}

/** Where an element of the mock page is: on the screen (to press) and in the page's own pixels (what the service must receive). */
async function elementAt(page: Page, element: MockElement) {
  const viewport = await page.getByTestId('ab-screen-surface').getAttribute('data-viewport')
  const width = Number(viewport?.split('x')[0])
  const box = await page.getByTestId('ab-screen-canvas').boundingBox()
  if (!box || !width) throw new Error('the screen shows no frame')
  const rect = await page.evaluate(([w, name]) => (window as unknown as MockWindow).__agentBrowserMock.rects(w)[name], [width, element] as const)
  const at = { x: Math.round(rect.x + rect.width / 2), y: Math.round(rect.y + rect.height / 2) }
  const scale = box.width / width
  return { screen: { x: box.x + at.x * scale, y: box.y + at.y * scale }, page: at }
}

async function press(page: Page, element: MockElement) {
  const at = await elementAt(page, element)
  await page.mouse.click(at.screen.x, at.screen.y)
  return at
}

test('opens from All apps, asks whose browser, and shows the page of the address entered', async ({ page }) => {
  const errors: string[] = []
  page.on('console', (message) => { if (message.type() === 'error') errors.push(message.text()) })
  await openApp(page)
  const picker = page.getByTestId('ab-agent-picker')
  await expect(picker.getByRole('button')).toHaveCount(2)
  await expect(picker.getByTestId('ab-agent-assistant.alice')).toContainText('BuckyOS Assistant')
  await page.getByTestId(`ab-agent-${AGENT}`).click()

  // The browser has no page yet, so the App opens at home, which needs no browser: the screen is not connected and the
  // browser is not started.
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-view', 'home')
  await expect(page.getByTestId('ab-home')).toBeVisible()
  await expect(page.getByTestId('ab-agent')).toHaveAttribute('data-state', 'idle')
  expect(await rpcCalls(page, 'browser.status')).not.toHaveLength(0)
  expect(await rpcCalls(page, 'browser.ensure')).toHaveLength(0)
  expect(await received(page, 'hello')).toHaveLength(0)
  await expect(page.getByTestId('ab-screen')).toHaveCount(0)

  // Home again shows the Agent's browser: an empty address, no tab yet.
  await page.getByTestId('ab-home-button').click()
  await expect(page.getByTestId('ab-screen')).toHaveAttribute('data-status', 'open')
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-view', 'page')
  await expect(page.getByTestId('ab-agent-name')).toHaveText('CodeAssistant')
  await expect(page.getByTestId('ab-address-input')).toHaveValue('')
  await expect(page.getByTestId('ab-screen-empty')).toContainText('CodeAssistant')
  await expect(page.getByTestId('ab-agent')).toHaveAttribute('data-state', 'idle')
  // Back, forward and reload are always there, greyed out with nowhere to go.
  await expect(page.getByTestId('ab-back')).toBeDisabled()
  await expect(page.getByTestId('ab-forward')).toBeDisabled()
  const hello = await received(page, 'hello')
  expect(hello).toHaveLength(1)
  expect(hello[0].message).toMatchObject({ token: 'mock-session-token', group_id: 'default', viewport: { mobile: false } })
  expect(await rpcCalls(page, 'browser.ensure')).toHaveLength(1)

  await browse(page, 'example.com')
  await expect.poll(async () => (await received(page, 'tab')).map((entry) => entry.message)).toEqual([{ type: 'tab', action: 'open', url: 'https://example.com' }])
  await expect(page.getByTestId('ab-address-input')).toHaveValue('example.com')
  await expect(page.getByTestId('ab-tabs-count')).toHaveText('1')
  // Frames keep coming and each one is acknowledged: the service only sends the next one after the `ack`.
  const first = Number(await page.getByTestId('ab-screen-canvas').getAttribute('data-seq'))
  await expect.poll(async () => Number(await page.getByTestId('ab-screen-canvas').getAttribute('data-seq'))).toBeGreaterThan(first)

  // An address in the same tab is a navigation; back and forward follow the history.
  await browse(page, 'https://news.example.org/today')
  await expect.poll(async () => (await received(page, 'nav')).at(-1)?.message).toEqual({ type: 'nav', action: 'url', url: 'https://news.example.org/today' })
  await expect(page.getByTestId('ab-address-input')).toHaveValue('news.example.org/today')
  await page.getByTestId('ab-back').click()
  await expect(page.getByTestId('ab-address-input')).toHaveValue('example.com')
  await page.getByTestId('ab-forward').click()
  await expect(page.getByTestId('ab-address-input')).toHaveValue('news.example.org/today')
  await expect(page.getByTestId('ab-reload')).toHaveAccessibleName('Reload')
  await page.getByTestId('ab-reload').click()
  await expect.poll(async () => (await received(page, 'nav')).map((entry) => entry.message.action)).toEqual(['url', 'back', 'forward', 'reload'])
  // Words that are not an address become a search.
  await browse(page, 'weather in kyoto')
  await expect.poll(async () => (await received(page, 'nav')).at(-1)?.message.url).toBe('https://www.bing.com/search?q=weather%20in%20kyoto')
  expect(errors).toEqual([])
})

test('a single Agent opens at once, and the Agent last used is remembered', async ({ page }) => {
  await page.addInitScript(([key]) => {
    if (!window.sessionStorage.getItem('ab-seeded')) {
      window.localStorage.setItem(key, JSON.stringify({ agents: [] }))
      window.sessionStorage.setItem('ab-seeded', '1')
    }
  }, [MOCK_CONTROL_PANEL] as const)
  await openApp(page)
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-agent', AGENT)
  await expect(page.getByTestId('ab-agent-picker')).toHaveCount(0)
  // With one Agent there is nothing to switch to.
  await expect(page.getByTestId('ab-agent-name')).toHaveText('CodeAssistant')
  await page.getByTestId('ab-menu-button').click()
  await expect(page.getByTestId('ab-menu')).toBeVisible()
  await expect(page.getByTestId('ab-menu-switch-agent')).toHaveCount(0)
  await page.getByTestId('ab-menu-close').click()

  // Two Agents again: the one used last opens without asking, and can be switched.
  await page.evaluate((key) => window.localStorage.removeItem(key), MOCK_CONTROL_PANEL)
  await openApp(page)
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-agent', AGENT)
  await page.getByTestId('ab-menu-button').click()
  await page.getByTestId('ab-menu-switch-agent').click()
  await page.getByTestId('ab-agent-assistant.alice').click()
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-agent', 'assistant.alice')
  await expect(page.getByTestId('ab-agent-name')).toHaveText('BuckyOS Assistant')
})

test('pointer, wheel and keyboard reach the page in the page’s own pixels', async ({ page }) => {
  await openBrowser(page)
  const field = await press(page, 'input')
  await expect.poll(async () => (await inputs(page, 'mouse')).filter((entry) => entry.message.action !== 'move').map((entry) => entry.message)).toEqual([
    { type: 'input', kind: 'mouse', action: 'down', ...field.page, button: 'left', click_count: 1, modifiers: 0 },
    { type: 'input', kind: 'mouse', action: 'up', ...field.page, button: 'left', click_count: 1, modifiers: 0 },
  ])
  await expect(page.getByTestId('ab-screen-input')).toBeFocused()

  // Keys of a hardware keyboard go as `key`, a printable one with its text.
  await page.keyboard.type('Hi')
  await page.keyboard.press('Backspace')
  await page.keyboard.press('Shift+Tab')
  await page.keyboard.press('Control+a')
  await expect.poll(async () => (await inputs(page, 'key')).map((entry) => `${entry.message.action}:${entry.message.key}:${entry.message.text}:${entry.message.modifiers}`)).toEqual([
    'down:H:H:0', 'up:H::0', 'down:i:i:0', 'up:i::0', 'down:Backspace::0', 'up:Backspace::0',
    'down:Shift::8', 'down:Tab::8', 'up:Tab::8', 'up:Shift::0',
    'down:Control::2', 'down:a::2', 'up:a::2', 'up:Control::0',
  ])
  expect((await inputs(page, 'key'))[0].message).toEqual({ type: 'input', kind: 'key', action: 'down', key: 'H', code: 'KeyH', modifiers: 0, text: 'H' })
  await expect(page.getByTestId('ab-screen-input')).toBeFocused()
  await expect.poll(async () => (await mockPage(page))?.text).toBe('H')

  // Text that arrives without key events (an on-screen keyboard, a paste) goes as `text`.
  await page.keyboard.insertText('你好')
  await expect.poll(async () => (await inputs(page, 'text')).map((entry) => entry.message.text)).toEqual(['你好'])

  // An input method: what is being composed goes as `composition`, the committed text as `text`.
  const cdp = await page.context().newCDPSession(page)
  await cdp.send('Input.imeSetComposition', { text: 'shi', selectionStart: 3, selectionEnd: 3 })
  await cdp.send('Input.imeSetComposition', { text: 'shijie', selectionStart: 6, selectionEnd: 6 })
  await expect.poll(async () => (await mockPage(page))?.composition).toBe('shijie')
  await cdp.send('Input.insertText', { text: '世界' })
  await expect.poll(async () => (await inputs(page, 'composition')).map((entry) => entry.message.text)).toEqual(['shi', 'shijie', '世界'])
  await expect.poll(async () => (await inputs(page, 'text')).map((entry) => entry.message.text)).toEqual(['你好', '世界'])
  await expect.poll(async () => (await mockPage(page))?.text).toBe('H你好世界')
  expect((await mockPage(page))?.composition).toBe('')

  // The wheel scrolls the page, not the App.
  await page.mouse.move(field.screen.x, field.screen.y)
  await page.mouse.wheel(0, 300)
  await expect.poll(async () => (await mockPage(page))?.scrollY).toBe(300)
  const wheel = (await inputs(page, 'wheel')).at(-1)?.message
  expect(wheel).toMatchObject({ x: field.page.x, y: field.page.y, delta_x: 0 })
})

test('tabs: a page’s new window is a tab of the browser, tabs switch and close', async ({ page }) => {
  await openBrowser(page)
  await press(page, 'newTab')
  await expect(page.getByTestId('ab-tabs-count')).toHaveText('2')
  await expect(page.getByTestId('ab-address-input')).toHaveValue('example.com#popup')

  await page.getByTestId('ab-tabs-button').click()
  const tabs = page.getByTestId('ab-tabs').getByTestId('ab-tab')
  await expect(tabs).toHaveCount(2)
  await expect(tabs.nth(1)).toHaveAttribute('data-active', 'true')
  await tabs.nth(0).getByRole('button').first().click()
  await expect(page.getByTestId('ab-tabs')).toHaveCount(0)
  await expect(page.getByTestId('ab-address-input')).toHaveValue('example.com')
  expect((await received(page, 'tab')).at(-1)?.message).toMatchObject({ action: 'activate' })

  await page.getByTestId('ab-tabs-button').click()
  await page.getByTestId('ab-tab-new').click()
  await expect(page.getByTestId('ab-tabs-count')).toHaveText('3')
  await expect(page.getByTestId('ab-address-input')).toHaveValue('')
  expect((await received(page, 'tab')).at(-1)?.message).toEqual({ type: 'tab', action: 'open' })

  await page.getByTestId('ab-tabs-button').click()
  await expect(tabs).toHaveCount(3)
  await tabs.nth(2).getByRole('button', { name: 'Close tab' }).click()
  await expect(tabs).toHaveCount(2)
  await tabs.nth(1).getByRole('button', { name: 'Close tab' }).click()
  await tabs.nth(0).getByRole('button', { name: 'Close tab' }).click()
  await expect(tabs).toHaveCount(0)
  await expect(page.getByTestId('ab-tab-new')).toBeVisible()
  // On a desktop the Home button is home's way in: the tabs do not list it.
  await expect(page.getByTestId('ab-tab-home')).toHaveCount(0)
  await page.getByTestId('ab-tabs-close').click()
  await expect(page.getByTestId('ab-screen-empty')).toBeVisible()
  await expect(page.getByTestId('ab-tabs-count')).toHaveText('0')
})

test('a select opens the App’s own option panel', async ({ page }) => {
  await openBrowser(page)
  await press(page, 'select')
  const panel = page.getByTestId('ab-select')
  await expect(panel.getByRole('option')).toHaveText(['Apple', 'Banana', 'Cherry', 'Durian'])
  await expect(panel.getByRole('option', { name: 'Apple' })).toHaveAttribute('aria-selected', 'true')
  await expect(panel.getByRole('option', { name: 'Durian' })).toBeDisabled()
  await panel.getByRole('option', { name: 'Cherry' }).click()
  await expect(panel).toHaveCount(0)
  await expect.poll(async () => (await mockPage(page))?.selected).toEqual([2])
  expect((await received(page, 'respond')).at(-1)?.message.result).toEqual({ selected: [2] })

  // Closing the panel cancels: the page keeps its value.
  await press(page, 'select')
  await expect(panel.getByRole('option', { name: 'Cherry' })).toHaveAttribute('aria-selected', 'true')
  await page.keyboard.press('Escape')
  await expect(panel).toHaveCount(0)
  await expect.poll(async () => (await received(page, 'respond')).at(-1)?.message.result).toEqual({ cancel: true })
  expect((await mockPage(page))?.selected).toEqual([2])
})

test('JS dialogs are shown by the App and answered', async ({ page }) => {
  await openBrowser(page)
  const dialog = page.getByTestId('ab-dialog')

  await press(page, 'alert')
  await expect(dialog).toHaveAccessibleName('example.com says')
  await expect(dialog.getByTestId('ab-dialog-message')).toHaveText('This is an alert from the page.')
  await expect(dialog.getByTestId('ab-dialog-cancel')).toHaveCount(0)
  await dialog.getByTestId('ab-dialog-accept').click()
  await expect(dialog).toHaveCount(0)
  await expect.poll(async () => (await mockPage(page))?.dialog).toBe('alert:ok')

  await press(page, 'confirm')
  await dialog.getByTestId('ab-dialog-cancel').click()
  await expect.poll(async () => (await mockPage(page))?.dialog).toBe('confirm:cancel')

  await press(page, 'prompt')
  await expect(dialog.getByTestId('ab-dialog-input')).toHaveValue('Alice')
  await dialog.getByTestId('ab-dialog-input').fill('Bob')
  await dialog.getByTestId('ab-dialog-input').press('Enter')
  await expect.poll(async () => (await mockPage(page))?.dialog).toBe('prompt:ok:Bob')
  expect((await received(page, 'respond')).map((entry) => entry.message.result)).toEqual([{ accept: true }, { accept: false }, { accept: true, prompt_text: 'Bob' }])
})

test('who operates: the avatar’s ring and menu; the page is view only while the Agent operates', async ({ page }) => {
  await openBrowser(page)
  const avatar = page.getByTestId('ab-agent')
  await expect(avatar).toHaveAttribute('data-state', 'idle')
  await expect(avatar).toHaveAccessibleName('CodeAssistant: idle')
  await expect(avatar).toHaveAttribute('title', 'CodeAssistant is idle. The page is yours.')
  await expect(page.getByTestId('ab-status-bar-task')).toHaveText('Idle')

  // The Agent takes the lease: input is refused before it leaves, and the page says so.
  await agentSide(page, 'agentAcquire')
  await expect(avatar).toHaveAttribute('data-state', 'agent')
  await expect(avatar).toHaveAccessibleName('CodeAssistant: operating the browser')
  await expect(page.getByTestId('ab-screen-readonly')).toHaveText('CodeAssistant is operating · view only')
  await expect(page.getByTestId('ab-screen')).toHaveAttribute('data-readonly', 'true')
  await expect(page.getByTestId('ab-status-bar-task')).toHaveText('CodeAssistant is operating · page view only')
  const before = (await received(page, 'input')).length
  await press(page, 'alert')
  await expect(page.getByTestId('ab-toast')).toHaveText('CodeAssistant is operating. Press the avatar to pause or stop it.')
  await page.keyboard.type('x')
  await page.mouse.wheel(0, 200)
  await expect(page.getByTestId('ab-address-input')).toHaveAttribute('readonly', '')
  await expect(page.getByTestId('ab-back')).toBeDisabled()
  await expect(page.getByTestId('ab-reload')).toBeDisabled()
  await page.waitForTimeout(200)
  expect((await received(page, 'input')).length).toBe(before)
  await expect(page.getByTestId('ab-dialog')).toHaveCount(0)

  // Pressed while the Agent operates, the avatar opens the task's menu: what it does, then three ways.
  await avatar.click()
  const menu = page.getByTestId('ab-agent-menu')
  await expect(menu.getByTestId('ab-agent-menu-status')).toHaveText('CodeAssistant is operating. The page is view only.')
  await expect(menu.getByRole('menuitem')).toHaveCount(3)
  await expect(menu.getByTestId('ab-agent-pause')).toContainText('Pause and take over')
  await expect(menu.getByTestId('ab-agent-stop')).toContainText('Stop and take over')
  await expect(menu.getByTestId('ab-agent-chat')).toContainText('Open the conversation')
  await page.keyboard.press('Escape')
  await expect(menu).toHaveCount(0)

  // Without a work session (the conversation's own Turn) pausing takes the page: the Agent cannot come back until it is let continue.
  await avatar.click()
  await menu.getByTestId('ab-agent-pause').click()
  await expect(avatar).toHaveAttribute('data-state', 'held')
  await expect(page.getByTestId('ab-screen-readonly')).toHaveCount(0)
  expect((await rpcCalls(page, 'browser.take_over')).map((call) => call.params)).toEqual([{ group_id: 'default' }])
  expect(await agentSide(page, 'agentAcquire')).toBe(false)
  await press(page, 'alert')
  await page.getByTestId('ab-dialog-accept').click()
  await expect.poll(async () => (await mockPage(page))?.dialog).toBe('alert:ok')
  await expect(page.getByTestId('ab-status-bar-task')).toHaveText('You have taken over')

  // While the owner holds the page: let the Agent continue, stop the task, the conversation.
  await avatar.click()
  await expect(menu.getByTestId('ab-agent-menu-status')).toHaveText('You have taken over the page. CodeAssistant goes on when you let it continue.')
  await expect(menu.getByRole('menuitem')).toHaveText([/Let CodeAssistant continue/, /Stop the task/, /Open the conversation/])
  await menu.getByTestId('ab-agent-continue').click()
  await expect(page.getByTestId('ab-continue-note')).toHaveValue('I am done here, please continue.')
  await page.getByTestId('ab-continue-confirm').click()
  await expect(avatar).toHaveAttribute('data-state', 'idle')
  expect((await rpcCalls(page, 'browser.hand_back')).map((call) => call.params)).toEqual([{ group_id: 'default' }])

  // The Agent asks for the owner (a password): yellow, and the menu says why.
  await agentSide(page, 'agentAcquire')
  await agentSide(page, 'agentRequestHandover', 'password', 'the bank login')
  await expect(avatar).toHaveAttribute('data-state', 'held')
  await avatar.click()
  await expect(menu.getByTestId('ab-agent-menu-status')).toHaveText('CodeAssistant asks you to take over: It needs you to enter a password · the bank login')
  // "Stop the task" with the page held lets the hold go: the page is the owner's, the Agent is idle.
  await menu.getByTestId('ab-agent-stop').click()
  await expect(avatar).toHaveAttribute('data-state', 'idle')
  expect(await rpcCalls(page, 'browser.hand_back')).toHaveLength(2)

  // "Stop and take over" without a work session (the browser conversation's UI session holds the browser): its Turn is
  // stopped (a UI session is never stopped whole), and the page taken from its lease, which outlives the stop.
  const uiSession = `mock-ui-browser-${AGENT}`
  await agentSide(page, 'agentAcquire', uiSession)
  await expect(avatar).toHaveAttribute('data-state', 'agent')
  await avatar.click()
  await menu.getByTestId('ab-agent-stop').click()
  await expect(avatar).toHaveAttribute('data-state', 'idle')
  expect((await rpcCalls(page, 'session.stop')).at(-1)?.params).toEqual({ sid: uiSession, scope: 'turn' })
  expect((await rpcCalls(page, 'browser.take_over')).length).toBe(2)
  expect(await rpcCalls(page, 'browser.hand_back')).toHaveLength(3)

  // Stuck is red; pressed, the avatar opens the conversation, as it does when idle or asking.
  await agentSide(page, 'agentAcquire')
  await agentSide(page, 'agentRelease', 'stuck', 'the form rejects the date')
  await expect(avatar).toHaveAttribute('data-state', 'stuck')
  await expect(avatar).toHaveAttribute('title', 'CodeAssistant is stuck: the form rejects the date')
  await agentSide(page, 'agentAsk', true)
  await expect(avatar).toHaveAttribute('data-state', 'asking')
  await avatar.click()
  await expect(page.getByTestId('ab-chat-sheet')).toBeVisible()
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-view', 'page')
  await avatar.click()
  await expect(page.getByTestId('ab-chat-sheet')).toHaveCount(0)
})

test('home toggles with the page, which stays where it was; an address entered at home opens in the browser', async ({ page }) => {
  await openBrowser(page)
  const home = page.getByTestId('ab-home-button')
  await home.click()
  await expect(page.getByTestId('ab-home')).toBeVisible()
  await expect(home).toHaveAttribute('aria-pressed', 'true')
  await expect(page.getByTestId('ab-screen')).toHaveCount(0)
  // At home the address is empty, forward is greyed out and back returns to the page.
  await expect(page.getByTestId('ab-address-input')).toHaveValue('')
  await expect(page.getByTestId('ab-forward')).toBeDisabled()
  await expect(page.getByTestId('ab-back')).toBeEnabled()
  // Home does not need the screen; who operates still shows, from `browser.status`.
  await agentSide(page, 'agentAcquire')
  await expect(page.getByTestId('ab-agent')).toHaveAttribute('data-state', 'agent', { timeout: 10_000 })
  await agentSide(page, 'agentRelease')
  await expect(page.getByTestId('ab-agent')).toHaveAttribute('data-state', 'idle', { timeout: 10_000 })

  await page.getByTestId('ab-back').click()
  await expect(page.getByTestId('ab-screen-canvas')).toBeVisible()
  await expect(page.getByTestId('ab-address-input')).toHaveValue('example.com')
  await home.click()
  await expect(page.getByTestId('ab-home')).toBeVisible()
  await home.click()
  await expect(page.getByTestId('ab-address-input')).toHaveValue('example.com')

  // An address entered at home is opened in the browser, which leaves home.
  await home.click()
  const navs = (await received(page, 'nav')).length
  const input = page.getByTestId('ab-address-input')
  await input.click()
  await input.fill('news.example.org/today')
  await input.press('Enter')
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-view', 'page')
  await expect(page.getByTestId('ab-home')).toBeHidden()
  await expect.poll(async () => (await received(page, 'nav')).slice(navs).map((entry) => entry.message)).toEqual([{ type: 'nav', action: 'url', url: 'https://news.example.org/today' }])
  await expect(page.getByTestId('ab-address-input')).toHaveValue('news.example.org/today')

  // The tabs from home: a new tab, or another tab, is opened on the page once the screen is there; closing is on the page.
  const tabMessages = (await received(page, 'tab')).length
  await home.click()
  await page.getByTestId('ab-tabs-button').click()
  await expect(page.getByTestId('ab-tabs').getByRole('button', { name: 'Close tab' })).toHaveCount(0)
  await page.getByTestId('ab-tab-new').click()
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-view', 'page')
  await expect(page.getByTestId('ab-tabs-count')).toHaveText('2')
  await expect(page.getByTestId('ab-address-input')).toHaveValue('')
  await home.click()
  await page.getByTestId('ab-tabs-button').click()
  await page.getByTestId('ab-tabs').getByTestId('ab-tab').first().getByRole('button').click()
  await expect(page.getByTestId('ab-address-input')).toHaveValue('news.example.org/today')
  expect((await received(page, 'tab')).slice(tabMessages).map((entry) => entry.message.action)).toEqual(['open', 'activate'])
})

test('the desktop top narrows: the Agent’s name goes first, then the address takes a row of its own', async ({ page }) => {
  await openBrowser(page)
  const top = page.getByTestId('ab-top')
  await expect(top).toHaveAttribute('data-layout', 'row')
  await expect(page.getByTestId('ab-agent-name')).toBeVisible()
  const win = page.getByTestId('window-agent-browser')
  await win.evaluate((el) => { el.style.width = '640px' })
  await expect(top).toHaveAttribute('data-layout', 'compact')
  await expect(page.getByTestId('ab-agent-name')).toHaveCount(0)
  await expect(page.getByTestId('ab-agent')).toBeVisible()
  await win.evaluate((el) => { el.style.width = '500px' })
  await expect(top).toHaveAttribute('data-layout', 'stacked')
  await expect(top.getByTestId('ab-address')).toHaveCount(0)
  await expect(page.getByTestId('ab-address-input')).toHaveValue('example.com')
  await expect(top.getByTestId('ab-tabs-button')).toBeVisible()
})

test('a file for the page comes from the Zone or this device; a download is saved to the Zone', async ({ page }) => {
  await openBrowser(page)
  // The picker opens at once on the page's own upload control, on the Zone.
  await press(page, 'upload')
  const picker = selectDialog(page)
  await expect(picker).toHaveAttribute('data-mode', 'open')
  await pickZone(picker, '/home/Documents/Friend Contract Draft.pdf')
  await expect.poll(async () => (await rpcCalls(page, 'browser.upload')).map((call) => call.params)).toEqual([
    { request_id: expect.any(String), zone_path: '/home/Documents/Friend Contract Draft.pdf', done: true },
  ])
  await expect.poll(async () => (await mockPage(page))?.files).toEqual(['Friend Contract Draft.pdf'])
  await expect(page.getByTestId('ab-file-chooser')).toHaveCount(0)

  // A file of this device is uploaded as bytes.
  await press(page, 'upload')
  await pickLocal(page, { name: 'photo.png', mimeType: 'image/png', buffer: Buffer.from('png') }, picker)
  await expect.poll(async () => (await mockPage(page))?.files).toEqual(['Friend Contract Draft.pdf', 'photo.png'])
  expect(await page.evaluate(() => (window as unknown as MockWindow).__agentBrowserMock.uploads.map((upload) => `${upload.source}:${upload.name}:${upload.done}`))).toEqual(['zone:Friend Contract Draft.pdf:true', 'local:photo.png:true'])

  // Cancelling the picker tells the page nothing was chosen.
  await press(page, 'upload')
  await closeSelect(page)
  await expect(page.getByTestId('ab-file-chooser')).toHaveCount(0)
  await expect.poll(async () => (await received(page, 'respond')).at(-1)?.message.result).toEqual({ cancel: true })

  await press(page, 'download')
  const note = page.getByTestId('ab-download')
  await expect(note).toContainText('Downloaded report.txt (2.0 KB)')
  await note.getByTestId('ab-download-save').click()
  await expect(picker).toHaveAttribute('data-mode', 'save')
  await expect(picker.getByTestId('select-name')).toHaveValue('report.txt')
  await selectGoto(picker, '/home/Downloads')
  await picker.getByTestId('select-confirm').click()
  await expect(note).toHaveAttribute('data-state', 'saved')
  await expect(note).toContainText('Saved to /home/Downloads/report.txt')
  expect((await rpcCalls(page, 'browser.download_export')).map((call) => call.params)).toEqual([{ download_id: expect.any(String) }])
  await note.getByTestId('ab-download-dismiss').click()
  await expect(note).toHaveCount(0)

  // A permission is the browser's to ask for: the App is not asked.
  await press(page, 'location')
  await expect(page.getByTestId('ab-notes')).toHaveCount(0)
})

test('settings: clearing the sign-ins asks first; the desktop layout is scaled to the window', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 900 })
  await openBrowser(page)
  await press(page, 'signIn')
  await expect.poll(async () => (await mockPage(page))?.signedIn).toBe(true)

  await page.getByTestId('ab-menu-button').click()
  await expect(page.getByTestId('ab-version')).toHaveText('Chromium 159.0.8154.6 · Playwright 1.65.1')
  await page.getByTestId('ab-clear-profile').click()
  const confirm = page.getByTestId('ab-clear-confirm')
  await expect(confirm).toContainText('signed out of every website')
  await confirm.getByTestId('ab-clear-cancel').click()
  expect(await rpcCalls(page, 'browser.clear_profile')).toHaveLength(0)
  await page.getByTestId('ab-clear-profile').click()
  await confirm.getByTestId('ab-clear-accept').click()
  await expect(page.getByTestId('ab-toast')).toHaveText('Sign-ins cleared.')
  expect(await rpcCalls(page, 'browser.clear_profile')).toHaveLength(1)
  expect((await mockPage(page))?.signedIn).toBe(false)
  // Clearing stops the browser: the App asks for it again.
  await expect.poll(async () => {
    const methods = await page.evaluate(() => (window as unknown as MockWindow).__agentBrowserMock.rpc.map((call) => call.method))
    return methods.lastIndexOf('browser.ensure') > methods.lastIndexOf('browser.clear_profile')
  }).toBe(true)
  await expect(page.getByTestId('ab-menu')).toHaveCount(0)

  // Desktop site: a 1280 px layout in a narrower window, shown scaled; pointer positions stay in page pixels.
  const surface = page.getByTestId('ab-screen-surface')
  const plain = await surface.getAttribute('data-viewport')
  expect(Number(plain?.split('x')[0])).toBeLessThan(1280)
  await page.getByTestId('ab-menu-button').click()
  await page.getByTestId('ab-desktop-site').click()
  await expect(page.getByTestId('ab-desktop-site')).toHaveAttribute('aria-checked', 'true')
  await page.getByTestId('ab-menu-close').click()
  await expect(surface).toHaveAttribute('data-viewport', /^1280x\d+$/)
  expect((await received(page, 'viewport')).at(-1)?.message).toMatchObject({ width: 1280, mobile: false })
  const canvas = await page.getByTestId('ab-screen-canvas').boundingBox()
  const host = await surface.boundingBox()
  expect(Math.round(canvas?.width ?? 0)).toBe(Math.round(host?.width ?? -1))
  const field = await press(page, 'input')
  expect(field.page.x).toBe(640)
  await expect.poll(async () => (await inputs(page, 'mouse')).filter((entry) => entry.message.action === 'down')).toHaveLength(2)
  const down = (await inputs(page, 'mouse')).filter((entry) => entry.message.action === 'down')[1].message
  expect(Math.abs((down.x ?? 0) - field.page.x)).toBeLessThanOrEqual(2)
  expect(Math.abs((down.y ?? 0) - field.page.y)).toBeLessThanOrEqual(2)
})

test('a browser that is turned off or missing is explained, and comes back without reopening', async ({ page }) => {
  await openApp(page)
  await page.evaluate((agent) => (window as unknown as MockWindow).__agentBrowserMock.setAvailability(agent, { available: false, unavailable: 'chromium was not found in /opt/buckyos/tools' }), AGENT)
  await page.getByTestId(`ab-agent-${AGENT}`).click()
  // Home is there without a browser; the page says why there is none.
  await expect(page.getByTestId('ab-home')).toBeVisible()
  await page.getByTestId('ab-home-button').click()
  const notice = page.getByTestId('ab-unavailable')
  await expect(notice).toHaveAttribute('data-reason', 'no_package')
  await expect(notice).toContainText('The browser is not available on CodeAssistant')
  await expect(notice).toContainText('ext-core')
  await expect(notice.getByTestId('ab-unavailable-detail')).toHaveText('chromium was not found in /opt/buckyos/tools')
  expect(await received(page, 'hello')).toHaveLength(0)

  await page.evaluate((agent) => (window as unknown as MockWindow).__agentBrowserMock.setAvailability(agent, { available: true, enabled: false, unavailable: null }), AGENT)
  await notice.getByTestId('ab-status-retry').click()
  await expect(notice).toHaveAttribute('data-reason', 'disabled')

  await page.evaluate((agent) => (window as unknown as MockWindow).__agentBrowserMock.setAvailability(agent, { enabled: true }), AGENT)
  await notice.getByTestId('ab-status-retry').click()
  await expect(page.getByTestId('ab-screen')).toHaveAttribute('data-status', 'open')
  await browse(page, 'example.com')
})

test('a lost connection reconnects and the screen goes on', async ({ page }) => {
  await openBrowser(page)
  await page.evaluate((agent) => (window as unknown as MockWindow).__agentBrowserMock.dropConnections(agent), AGENT)
  await expect(page.getByTestId('ab-screen')).toHaveAttribute('data-status', 'reconnecting')
  await expect(page.getByTestId('ab-screen-reconnecting')).toBeVisible()
  await expect(page.getByTestId('ab-screen')).toHaveAttribute('data-status', 'open')
  expect(await received(page, 'hello')).toHaveLength(2)
  const seq = Number(await page.getByTestId('ab-screen-canvas').getAttribute('data-seq'))
  await press(page, 'input')
  await page.keyboard.type('ok')
  await expect.poll(async () => (await mockPage(page))?.text).toBe('ok')
  await expect.poll(async () => Number(await page.getByTestId('ab-screen-canvas').getAttribute('data-seq'))).not.toBe(seq)
})

test('the App’s text follows the language', async ({ page }) => {
  await page.addInitScript(() => window.localStorage.setItem('buckyos.prototype.locale.v1', 'zh-CN'))
  await openBrowser(page)
  await expect(page.getByTestId('window-agent-browser')).toContainText('Agent 浏览器')
  await expect(page.getByTestId('ab-home-button')).toHaveAccessibleName('主页')
  await expect(page.getByTestId('ab-plus')).toHaveAccessibleName('给 CodeAssistant 交代任务')
  await expect(page.getByTestId('ab-agent')).toHaveAccessibleName('CodeAssistant：空闲')
  await expect(page.getByTestId('ab-status-bar-task')).toHaveText('空闲')
  await agentSide(page, 'agentAcquire')
  await expect(page.getByTestId('ab-screen-readonly')).toHaveText('CodeAssistant 正在操作 · 只读')
  await page.getByTestId('ab-agent').click()
  await expect(page.getByTestId('ab-agent-menu').getByRole('menuitem')).toHaveText([/暂停交还/, /停止交还/, /打开聊天框/])
})
