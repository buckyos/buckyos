import { expect, test, type Page } from '@playwright/test'
import { AGENT, AGENT_DID, GOAL, HN, NIKKEI, SPIDER_KEY, YAHOO, addressInput, asks, blockOrder, home, moment, noHorizontalScroll, openApp, opened, preset, put, recommended, recordAsks, rpc, sample, seed, shot, sourceRow, spiderNow, spiderObjects, type MockWindow, type Source } from '../fixtures/agentBrowserSite'
import { pickZone, putZoneFile, selectDialog } from '../fixtures/selectDialog'

/**
 * Home of the Agent browser on a phone (Agent browser product upgrade TODO §3.6) on the mock runtime: its six blocks —
 * news and status, the Agent's to-dos, papers and gardens, websites signed in to, sources, stats. The sources are the
 * shared samples of test/opendan/fixtures/site/, put into the mock Spider library before the App opens
 * (`window.__agentBrowserMockSeed`), with HomeStation's own sources and threads, the Agent browser's notifications and
 * the browser's sign-ins. The specs play the Agent's side by writing the library (`window.__agentBrowserMock.site`),
 * the tasks (`.tasks`) and the sign-ins (`.home`), and replace `askAgent` to see what the Agent is asked. The gardens
 * are agent-browser.gardens.spec.ts, managing the sources agent-browser.manage.spec.ts.
 */

test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

const HOMESTATION = [
  { id: 'src-techcrunch', name: 'TechCrunch', kind: 'rss', url: 'https://techcrunch.com/feed/', basis: ['active'], notify: 'unsupported', lastSuccessAt: 1764001800000, paused: false },
  { id: 'src-hn', name: 'Hacker News', kind: 'website', url: 'https://news.ycombinator.com', basis: ['active'], notify: 'unsupported', lastSuccessAt: 1764000000000, lastError: { at: 1764001800000, reason: 'Rate limited (HTTP 429)' }, paused: false },
  { id: 'src-paused', name: 'Paused Weekly', kind: 'rss', url: 'https://weekly.example.org/rss', basis: ['active'], notify: 'unsupported', paused: true },
  { id: 'src-alice', name: 'Alice', kind: 'person', did: 'did:bns:alice2', basis: ['friend'], notify: 'acknowledged', paused: false },
]
const LINK = `/?agent_browser=${AGENT}`
const block = (page: Page, name: string) => page.getByTestId(`ab-home-${name}`)
const notifyStatus = (page: Page, id: string) => page.evaluate((given) => (window as unknown as { __messageHubMockNotify: { view(id: string): { status: string } } }).__messageHubMockNotify.view(given).status, id)
const mock = <T,>(page: Page, run: (control: MockWindow['__agentBrowserMock'], agent: string) => T) =>
  page.evaluate(([source, agent]) => (new Function('control', 'agent', `return (${source})(control, agent)`))((window as unknown as MockWindow).__agentBrowserMock, agent), [run.toString(), AGENT] as const) as Promise<Awaited<T>>

test('home opens without the browser: six blocks, on a phone one column in their order, with what each has when there is nothing yet', async ({ page }, testInfo) => {
  await seed(page, {})
  await openApp(page)
  const app = page.getByTestId('agent-browser')
  await expect(app).toHaveAttribute('data-view', 'home')
  await expect(home(page)).toHaveAttribute('data-status', 'absent')
  expect(await blockOrder(page)).toEqual(['status', 'tasks', 'cards', 'signins', 'sources', 'stats'])
  await expect(page.locator('.ab-block h2')).toHaveText(['News and status', 'Stats', 'To-dos of CodeAssistant', 'Papers and secret gardens', 'Websites signed in to', 'Sources'])

  // News and status: the browser is stopped and starts when needed; no news.
  await expect(page.getByTestId('ab-browser-state')).toHaveAttribute('data-state', 'stopped')
  await expect(page.getByTestId('ab-browser-state')).toContainText('It starts when you open a page or CodeAssistant needs it.')
  await expect(page.getByTestId('ab-notifies-empty')).toBeVisible()
  // To-dos, cards and sign-ins say what they are for.
  await expect(page.getByTestId('ab-tasks-empty')).toContainText('Press “＋” on a page to hand CodeAssistant a task there')
  await expect(page.getByTestId('ab-cards-empty')).toContainText('A secret garden is a reading website of your own')
  await expect(page.getByTestId('ab-paper-new')).toHaveAccessibleName('Add a paper')
  await expect(page.getByTestId('ab-garden-new')).toHaveAccessibleName('Add a secret garden')
  await expect(page.getByTestId('ab-signins-empty')).toBeVisible()
  await expect(page.getByTestId('ab-signins-intro')).toContainText('one with a QR code or a passkey is noticed only then')
  // The sources: the recommended ones and three other ways.
  const start = block(page, 'sources').getByTestId('ab-site-start')
  await expect(start).toContainText('Their articles go to your HomeStation and into the gardens you make.')
  await expect(start.getByTestId('ab-recommended-source')).toHaveCount(recommended().sources.length)
  await expect(start.locator(`[data-testid="ab-recommended-source"][data-source="${HN}"]`)).toContainText(preset(HN).topic)
  await expect(start.getByTestId('ab-start-points').getByRole('button')).toHaveText([/Import bookmarks/, /Open a website/, /Tell CodeAssistant/])
  await expect(page.getByTestId('ab-homestation-sources')).toHaveCount(0)
  await expect(page.getByTestId('ab-home-maintenance')).toBeVisible()
  await expect(page.getByTestId('ab-home-records')).toBeVisible()
  // The stats: no article, the Agent's tokens, the storage.
  await expect(page.getByTestId('ab-stat-feeds')).toHaveAttribute('data-value', '0/0')
  await expect(page.getByTestId('ab-stat-tokens')).toHaveAttribute('data-value', '12480/86200')
  await expect(page.getByTestId('ab-stat-tokens')).toContainText('12.5K today · 86.2K in 7 days')
  await expect(addressInput(page)).toHaveValue('')
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'home-empty')

  // Nothing started the browser, connected its screen or wrote to the Agent; home read what it shows.
  expect(await rpc(page, 'browser.status')).not.toHaveLength(0)
  expect(await rpc(page, 'browser.sign_ins')).not.toHaveLength(0)
  expect(await rpc(page, 'browser.storage')).not.toHaveLength(0)
  expect(await rpc(page, 'browser.ensure')).toEqual([])
  expect(await page.evaluate(() => (window as unknown as MockWindow).__agentBrowserMock.log.length)).toBe(0)
  expect(await asks(page)).toEqual([])
  await expect(page.getByTestId('ab-screen')).toHaveCount(0)

  // "Open a website" is the browser's: only now is it started.
  await page.getByTestId('ab-start-open').tap()
  await expect(app).toHaveAttribute('data-view', 'page')
  expect(await rpc(page, 'browser.ensure')).toHaveLength(1)
})

test('news: the Agent browser’s own notifications, newest first; one opens what it is about and is read, “Got it” dismisses it', async ({ page }, testInfo) => {
  // Home reads the news again every 30 seconds.
  test.setTimeout(90_000)
  await seed(page, {
    spider: spiderObjects(),
    gardens: [{ app_id: 'garden-news', categories: ['web', 'garden'], title: '日本新闻' }],
    threads: [{ id: 'th-paper', name: 'Morning paper', follow: { mode: 'issue', template: 'paper', kind: 'topic', since: 1764000000000, last: { at: 1764003600000, key: 'k1', canvas_id: 'cv-1', url: '/aiworkspace/cv-1', title: 'Issue 3' } } }],
    notifies: [
      { id: 'n-source', title: 'Hacker News is added', message: 'Its first articles are in HomeStation.', link: `${LINK}&source=${HN}`, minutesAgo: 5 },
      { id: 'n-garden', title: 'Your garden 日本新闻 is built', link: `${LINK}&garden=garden-news`, minutesAgo: 30, status: 'read' },
      { id: 'n-paper', title: 'Morning paper: issue 3', link: `${LINK}&thread=th-paper`, minutesAgo: 60 },
      { id: 'n-upgrade', title: 'Hacker News needs an upgrade', link: `${LINK}&upgrade=hn-comments-layout`, minutesAgo: 90 },
      { id: 'n-failed', title: 'Your garden could not be built', link: LINK, minutesAgo: 120 },
      { id: 'n-other', title: 'Something of another App', link: '/?app=messagehub', minutesAgo: 1 },
    ],
  })
  await openApp(page)
  const rows = page.getByTestId('ab-notify')
  await expect(rows).toHaveCount(5)
  expect(await rows.evaluateAll((items) => items.map((item) => `${item.getAttribute('data-notify')}:${item.getAttribute('data-status')}`))).toEqual(['n-source:open', 'n-garden:read', 'n-paper:open', 'n-upgrade:open', 'n-failed:open'])
  // One whose link names nothing to open is not a button.
  expect(await rows.evaluateAll((items) => items.map((item) => item.tagName))).toEqual(['BUTTON', 'BUTTON', 'BUTTON', 'BUTTON', 'DIV'])
  await expect(rows.first()).toContainText('Its first articles are in HomeStation.')
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'home-news')

  // Each opens where it is: HomeStation with the source's feeds, the garden's App, the paper's latest issue, the request.
  await rows.nth(0).tap()
  await expect(rows.nth(0)).toHaveAttribute('data-status', 'read')
  await rows.nth(1).tap()
  await rows.nth(2).tap()
  await expect.poll(() => opened(page)).toEqual([`source:spider:${HN}`, 'garden:garden-news@alice', 'paper:th-paper'])
  await rows.nth(3).tap()
  await expect(page.getByTestId('ab-upgrade-sheet')).toContainText('Hacker News 的评论页改版了')
  await page.getByTestId('ab-upgrade-sheet-close').tap()
  expect(await rpc(page, 'browser.ensure')).toEqual([])

  // "Got it" dismisses one: it leaves the list, and MessageHub's notification is dismissed too.
  await page.locator('li', { has: page.locator('[data-notify="n-failed"]') }).getByTestId('ab-notify-ack').tap()
  await expect(rows).toHaveCount(4)
  await expect.poll(() => page.evaluate(() => (window as unknown as { __messageHubMockNotify: { view(id: string): { status: string } } }).__messageHubMockNotify.view('n-failed').status)).toBe('dismissed')

  // One that arrives later shows when home reads again; a dismissed one does not come back.
  await mock(page, (control) => control.home.notify({ id: 'n-new', title: 'Nikkei could not be added', link: '/?agent_browser=codeassistant&source=www-nikkei-com' }))
  await expect(rows.first()).toHaveAttribute('data-notify', 'n-new', { timeout: 40_000 })
  await expect(rows).toHaveCount(5)
  await expect(page.locator('[data-notify="n-failed"]')).toHaveCount(0)
})

test('to-dos: the task being done, what it waits for, the queue in turn; a failed one stops the queue until the owner continues', async ({ page }, testInfo) => {
  await seed(page, {})
  await openApp(page)
  // The tasks are the browser conversation's: it is started the first time the owner opens it.
  await expect(page.getByTestId('ab-tasks-empty')).toBeVisible()
  await page.getByTestId('ab-agent-fab').tap()
  await expect(page.getByTestId('ab-chat-sheet')).toBeVisible()
  await expect.poll(async () => (await rpc(page, 'browser.bind_default')).length).toBeGreaterThan(0)
  await page.getByTestId('ab-chat-sheet-close').tap()
  await mock(page, (control, agent) => {
    control.tasks.add(agent, 'Read the morning news')
    control.tasks.add(agent, 'Compare two laptops')
    control.tasks.add(agent, 'Book a table')
  })
  const current = page.getByTestId('ab-task-current')
  await expect(current).toContainText('Read the morning news', { timeout: 10_000 })
  const queued = page.getByTestId('ab-task-queued')
  await expect(queued).toHaveCount(2)
  await expect(queued).toHaveText([/Compare two laptops/, /Book a table/])
  // The Agent asks: the owner answers in the conversation.
  await mock(page, (control, agent) => control.tasks.ask(agent))
  await expect(page.getByTestId('ab-task-answer')).toBeVisible({ timeout: 10_000 })
  await expect(current).toHaveAttribute('data-tone', 'attention')
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'home-tasks')
  await page.getByTestId('ab-task-answer').tap()
  await expect(page.getByTestId('ab-chat-sheet')).toBeVisible()
  await page.getByTestId('ab-chat-sheet-close').tap()
  // A waiting one is taken off the queue.
  await queued.nth(1).getByTestId('ab-task-remove').tap()
  await expect(queued).toHaveCount(1)

  // The task fails: the queue stops, and goes on when the owner says so.
  await mock(page, (control, agent) => control.tasks.fail(agent))
  const halted = page.getByTestId('ab-task-halted')
  await expect(halted).toContainText('The queue stopped: “Read the morning news” failed', { timeout: 10_000 })
  await expect(halted).toContainText('1 waiting. They start only when you continue.')
  await expect(current).toHaveCount(0)
  await shot(page, testInfo, 'home-tasks-halted')
  await page.getByTestId('ab-task-continue').tap()
  await expect(current).toContainText('Compare two laptops', { timeout: 10_000 })
  await expect(halted).toHaveCount(0)
  // Stopping the one being done.
  await page.getByTestId('ab-task-stop').tap()
  await expect(current).toHaveCount(0, { timeout: 10_000 })

  // "Add" gives a task without a page.
  await page.getByTestId('ab-task-add').tap()
  await expect(page.getByTestId('ab-task-sheet')).toBeVisible()
  await expect(page.getByTestId('ab-task-page')).toHaveCount(0)
  await page.getByTestId('ab-task-cancel').tap()
  expect(await rpc(page, 'browser.ensure')).toEqual([])
})

test('a blocked task stops the queue too, in amber, saying it is blocked rather than failed', async ({ page }, testInfo) => {
  await seed(page, {})
  await openApp(page)
  await page.getByTestId('ab-agent-fab').tap()
  await expect.poll(async () => (await rpc(page, 'browser.bind_default')).length).toBeGreaterThan(0)
  await page.getByTestId('ab-chat-sheet-close').tap()
  await mock(page, (control, agent) => {
    control.tasks.add(agent, 'Clean up the old logs')
    control.tasks.add(agent, 'Compare two laptops')
  })
  await expect(page.getByTestId('ab-task-current')).toContainText('Clean up the old logs', { timeout: 10_000 })
  await mock(page, (control, agent) => control.tasks.block(agent, 'The host logs are not visible from this container.'))
  const halted = page.getByTestId('ab-task-halted')
  await expect(halted).toContainText('The queue stopped: “Clean up the old logs” is blocked', { timeout: 10_000 })
  await expect(halted).toHaveAttribute('data-tone', 'attention')
  await expect(halted).toHaveAttribute('data-state', 'blocked')
  await expect(halted.getByTestId('ab-task-halted-line')).toHaveText('The host logs are not visible from this container.')
  await shot(page, testInfo, 'home-tasks-blocked')
  await page.getByTestId('ab-task-continue').tap()
  await expect(page.getByTestId('ab-task-current')).toContainText('Compare two laptops', { timeout: 10_000 })
})

test('papers and gardens are one list, newest update first; a paper opens its latest issue, a garden its App', async ({ page }, testInfo) => {
  const feed = sample('feed') as { status: Record<string, unknown> }
  await seed(page, {
    spider: { ...spiderObjects((spider) => { spider.gardens = { 'garden-news@alice': { title: '日本新闻', sources: [YAHOO], login: false, granted_at: 1764000000000, granted_by: 'did:bns:alice' } } }), [`_data/feed/${YAHOO}.json`]: JSON.stringify({ ...feed, status: { ...feed.status, published_at: 1764002000000 } }) },
    gardens: [{ app_id: 'garden-news', categories: ['web', 'garden'], title: '日本新闻' }, { app_id: 'garden-tech', categories: ['web', 'garden'], title: 'Tech weekly' }],
    threads: [
      { id: 'th-paper', name: 'Morning paper', follow: { mode: 'issue', since: 1764000000000, last: { at: 1764003600000, url: '/aiworkspace/cv-1', title: 'Issue 3' } } },
      { id: 'th-living', name: 'Lakers season', follow: { mode: 'living', since: 1764000000000, last: { at: 1764001000000, url: '/aiworkspace/cv-2' } } },
      { id: 'th-new', name: 'Fresh paper', follow: { mode: 'issue', since: 1764000000000 } },
      { id: 'th-plain', name: 'Just a topic', follow: null },
    ],
  })
  await openApp(page)
  const cards = block(page, 'cards').locator('[data-testid="ab-garden"], [data-testid="ab-paper"]')
  expect(await cards.evaluateAll((items) => items.map((item) => item.getAttribute('data-paper') ?? item.getAttribute('data-garden')))).toEqual(['th-paper', 'garden-news@alice', 'th-living', 'th-new', 'garden-tech@alice'])
  await expect(cards.nth(0)).toContainText(`Paper · Latest issue ${await moment(page, 1764003600000)}`)
  await expect(cards.nth(0)).toContainText('Issue 3')
  await expect(cards.nth(1)).toContainText(`Secret garden · Updated ${await moment(page, 1764002000000)}`)
  await expect(cards.nth(2)).toContainText(`Paper · Updated ${await moment(page, 1764001000000)}`)
  await expect(cards.nth(3)).toContainText('No issue yet')
  await expect(cards.nth(3)).toBeDisabled()
  await expect(cards.nth(4)).toContainText('Nothing published yet')
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'home-cards')
  await cards.nth(0).tap()
  await cards.nth(1).tap()
  await page.getByTestId('ab-paper-new').tap()
  await expect.poll(() => opened(page)).toEqual(['paper:th-paper', 'garden:garden-news@alice', 'new_paper'])
  // What a garden reads is changed from ⋯.
  await page.locator('[data-testid="ab-garden-more"][data-garden="garden-news@alice"]').tap()
  await expect(page.getByTestId('ab-garden-sheet')).toHaveAccessibleName('日本新闻')
  await page.getByTestId('ab-garden-sheet-close').tap()
  await page.getByTestId('ab-garden-new').tap()
  await expect(page.getByTestId('ab-new-garden-sheet')).toBeVisible()
  expect(await asks(page)).toEqual([])
})

test('websites signed in to: what each is, the sources using it; a pending one is checked by the Agent, one is signed out of, all are cleared', async ({ page }, testInfo) => {
  await seed(page, {
    spider: spiderObjects(),
    signIns: {
      [AGENT]: [
        { host: 'login.yahoo.co.jp', state: 'signed_in', account: 'alice@yahoo.co.jp', minutesAgo: 60 * 26 },
        { host: 'www.nikkei.com', state: 'pending', minutesAgo: 5, via: 'handover', url: 'https://www.nikkei.com/mypage' },
        { host: 'github.com', state: 'signed_out', account: 'alice', minutesAgo: 60 * 24 * 9 },
      ],
    },
  })
  await openApp(page)
  const rows = page.getByTestId('ab-signin')
  expect(await rows.evaluateAll((items) => items.map((item) => `${item.getAttribute('data-host')}:${item.getAttribute('data-state')}`))).toEqual(['www.nikkei.com:pending', 'login.yahoo.co.jp:signed_in', 'github.com:signed_out'])
  const yahoo = page.locator('[data-testid="ab-signin"][data-host="login.yahoo.co.jp"]')
  const nikkei = page.locator('[data-testid="ab-signin"][data-host="www.nikkei.com"]')
  await expect(yahoo.getByTestId('ab-signin-state')).toHaveText('Signed in as alice@yahoo.co.jp')
  // A host of the same website (yahoo.co.jp) is the sign-in the source uses.
  await expect(yahoo.getByTestId('ab-signin-sources')).toHaveText('Used by 雅虎日本')
  await expect(nikkei.getByTestId('ab-signin-state')).toHaveText('Not checked yet')
  await expect(nikkei.getByTestId('ab-signin-sources')).toHaveText('Used by 日经')
  await expect(page.locator('[data-testid="ab-signin"][data-host="github.com"]').getByTestId('ab-signin-sources')).toHaveCount(0)
  await expect(page.getByTestId('ab-signin-check')).toHaveCount(1)
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'home-signins')

  // "Check" asks the Agent in the fixed format, on the page the sign-in was noticed on; its report makes the row green.
  await nikkei.getByTestId('ab-signin-check').tap()
  expect(await asks(page)).toEqual(['Please check which account I am signed in with on this website.\nSite: www.nikkei.com\nURL: https://www.nikkei.com/mypage\nLanguage: en'])
  await expect(nikkei.getByTestId('ab-signin-state')).toHaveText('CodeAssistant is asked to check it')
  await mock(page, (control, agent) => control.home.report(agent, 'www.nikkei.com', true, 'alice@nikkei'))
  await expect(nikkei).toHaveAttribute('data-state', 'signed_in', { timeout: 40_000 })
  await expect(nikkei.getByTestId('ab-signin-state')).toHaveText('Signed in as alice@nikkei')

  // Signing out of one says which sources lose it.
  await yahoo.getByTestId('ab-signin-out').tap()
  const confirm = page.getByTestId('ab-signout-confirm')
  await expect(confirm).toHaveAccessibleName('Sign out of login.yahoo.co.jp?')
  await expect(page.getByTestId('ab-signout-sources').locator('li')).toHaveText(['雅虎日本'])
  await shot(page, testInfo, 'home-signout-confirm')
  await page.getByTestId('ab-signout-accept').tap()
  await expect(confirm).toHaveCount(0)
  expect(await rpc(page, 'browser.sign_out_site')).toEqual([{ host: 'login.yahoo.co.jp' }])
  await expect(yahoo).toHaveCount(0)

  // Clearing every sign-in clears the browser's profile.
  await page.getByTestId('ab-signins-clear').tap()
  await page.getByTestId('ab-signins-clear-accept').tap()
  await expect(rows).toHaveCount(0)
  await expect(page.getByTestId('ab-signins-empty')).toBeVisible()
  expect(await rpc(page, 'browser.clear_profile')).toHaveLength(1)

  // The records are opened from here.
  await page.getByTestId('ab-home-records').tap()
  await expect(page.getByTestId('ab-manage')).toBeVisible()
})

test('a recommended source is one press: the Agent is asked at once, and home shows it as being added until it is a source', async ({ page }, testInfo) => {
  await seed(page, {})
  await openApp(page)
  const row = page.locator(`[data-testid="ab-recommended-source"][data-source="${HN}"]`)
  await row.getByTestId('ab-recommended-add').tap()
  const add = page.getByTestId('ab-site-add')
  await expect(add).toHaveAttribute('data-state', 'asked')
  await expect(row).toHaveAttribute('data-taken', 'pending')
  await expect(row.getByTestId('ab-recommended-add')).toBeDisabled()
  // Another is asked at once too: nothing waits in the App.
  await page.locator(`[data-testid="ab-recommended-source"][data-source="${YAHOO}"]`).getByTestId('ab-recommended-add').tap()
  await expect(add).toHaveCount(2)
  await expect(add.nth(1)).toHaveAttribute('data-state', 'asked')
  expect(await asks(page)).toEqual([
    ['Please add this website as a reading source.', `Title: ${preset(HN).title}`, `Preset: ${HN}`, 'Language: en'].join('\n'),
    ['Please add this website as a reading source.', `Title: ${preset(YAHOO).title}`, `Preset: ${YAHOO}`, 'Language: en'].join('\n'),
  ])
  await shot(page, testInfo, 'home-preset-asked')

  // The Work copied the sample package: it is a source, and no longer being added.
  const spider = JSON.parse(spiderObjects((value) => { value.sources = []; value.upgrades = [] })[SPIDER_KEY]) as { sources: Source[] }
  spider.sources.push({ id: HN, title: 'Hacker News', home_url: 'https://news.ycombinator.com/', match: [{ host: 'news.ycombinator.com' }], needs: 'http', job: `src-${HN}`, state: 'preparing', note: null })
  await put(page, SPIDER_KEY, spider)
  await expect(sourceRow(page, HN)).toHaveAttribute('data-state', 'preparing', { timeout: 10_000 })
  await expect(add).toHaveCount(1)
  await expect(page.getByTestId('ab-site-start')).toHaveCount(0)
})

test('a request that cannot be sent says so and goes out when the owner tries again; the owner can stop waiting', async ({ page }) => {
  await seed(page, {})
  await openApp(page)
  await recordAsks(page, false)
  await page.locator(`[data-testid="ab-recommended-source"][data-source="${HN}"]`).getByTestId('ab-recommended-add').tap()
  const add = page.getByTestId('ab-site-add')
  await expect(add).toHaveAttribute('data-state', 'unsent')
  await expect(page.getByTestId('ab-site-notice')).toHaveAttribute('data-kind', 'add_unsent')
  await page.getByTestId('ab-site-notice-dismiss').tap()
  await recordAsks(page)
  await page.getByTestId('ab-site-add-retry').tap()
  await expect(add).toHaveAttribute('data-state', 'asked')
  expect(await asks(page)).toEqual([['Please add this website as a reading source.', `Title: ${preset(HN).title}`, `Preset: ${HN}`, 'Language: en'].join('\n')])
  await page.getByTestId('ab-site-add-remove').tap()
  await expect(add).toHaveCount(0)
})

test('the sources at home: what each is doing; one opens its feeds in HomeStation, ⋯ manages it; HomeStation’s own as they are', async ({ page }, testInfo) => {
  const feed = sample('feed') as { status: Record<string, unknown>; updated_at: number }
  await seed(page, {
    readOnly: [AGENT],
    homestation: HOMESTATION,
    spider: {
      ...spiderObjects((spider) => {
        spider.maintainer = { agent: 'did:bns:assistant.alice', goal_id: 'g-1' }
        Object.assign(spider.sources.find((source) => source.id === HN)!, { added_by: 'goal:g-home', added_for: '湖人赛季' })
        spider.sources.find((source) => source.id === NIKKEI)!.added_by = 'goal:g-home'
      }),
      [`_data/feed/${NIKKEI}.json`]: JSON.stringify({ ...feed, source: NIKKEI, items: [], status: { ...feed.status, state: 'needs_login', pending: null, login_url: 'https://www.nikkei.com/login', error: { kind: 'auth', message: 'the session expired', at: 1764001800000 } } }),
    },
  })
  await openApp(page)
  await expect(home(page)).toHaveAttribute('data-status', 'ready')
  const states = await page.getByTestId('ab-source').evaluateAll((rows) => rows.map((row) => `${row.getAttribute('data-source')}:${row.getAttribute('data-state')}`))
  expect(states).toEqual([`${YAHOO}:ok`, `${HN}:needs_upgrade`, `${NIKKEI}:failed`])
  await expect(sourceRow(page, YAHOO)).toContainText(`Synced ${await moment(page, 1764001800000)}`)
  await expect(sourceRow(page, HN)).toContainText('Not updated until you decide on the upgrade')
  await expect(sourceRow(page, NIKKEI)).toContainText('Could not be added: 正文需要订阅，只能取到列表')
  await expect(sourceRow(page, HN).getByTestId('ab-source-added')).toHaveText('Added by an Agent for 湖人赛季')
  await expect(sourceRow(page, YAHOO).getByTestId('ab-source-added')).toHaveCount(0)
  await expect(page.getByTestId('ab-site-maintainer')).toContainText('Your sources are maintained by BuckyOS Assistant, not by CodeAssistant.')
  await expect(page.getByTestId('ab-site-read-only')).toContainText('CodeAssistant has read-only access')
  // HomeStation's own website and RSS sources: fetched, failing since the last success, paused. People are not listed.
  const fetched = page.getByTestId('ab-homestation-source')
  await expect(page.getByTestId('ab-homestation-sources').getByRole('heading')).toHaveText('Fetched by HomeStation')
  expect(await fetched.evaluateAll((rows) => rows.map((row) => `${row.getAttribute('data-source')}:${row.getAttribute('data-tone')}`))).toEqual(['src-techcrunch:ok', 'src-hn:failed', 'src-paused:idle'])
  await expect(fetched.nth(1)).toContainText('Website · Cannot fetch it: Rate limited (HTTP 429)')
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'home-sources')

  // A row shows what the source brought, in HomeStation; HomeStation's own rows too.
  await sourceRow(page, YAHOO).tap()
  await fetched.nth(0).tap()
  await page.getByTestId('ab-homestation-open').tap()
  await expect.poll(() => opened(page)).toEqual([`source:spider:${YAHOO}`, 'source:homestation:src-techcrunch', 'homestation'])

  // ⋯ is what can be done about it.
  await page.locator(`[data-testid="ab-source-more"][data-source="${YAHOO}"]`).tap()
  const sheet = page.getByTestId('ab-source-sheet')
  await expect(sheet).toHaveAccessibleName('雅虎日本')
  await expect(page.getByTestId('ab-source-pending')).toHaveText('2 new articles wait for translation: today’s budget is used up')
  await page.getByTestId('ab-source-sheet-close').tap()
  await page.locator(`[data-testid="ab-source-more"][data-source="${HN}"]`).tap()
  await expect(sheet.getByTestId('ab-site-upgrade')).toContainText('Hacker News 的评论页改版了')
  await sheet.getByTestId('ab-site-upgrade-open').tap()
  await expect(page.getByTestId('ab-upgrade-accept')).toBeDisabled()
  await page.getByTestId('ab-upgrade-sheet-close').tap()

  // The other Agent's browser is one press away from the note.
  await page.getByTestId('ab-site-maintainer-switch').tap()
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-agent', 'assistant.alice')
  await expect(page.getByTestId('ab-site-maintainer')).toHaveCount(0)
})

test('what needs the owner is over home: a source waiting for the owner’s sign-in opens its sign-in page in the browser', async ({ page }) => {
  const feed = sample('feed') as { status: Record<string, unknown> }
  await seed(page, {
    spider: {
      ...spiderObjects((spider) => { spider.sources.find((source) => source.id === NIKKEI)!.state = 'active' }),
      [`_data/feed/${NIKKEI}.json`]: JSON.stringify({ ...feed, source: NIKKEI, items: [], status: { ...feed.status, state: 'needs_login', pending: null, login_url: 'https://www.nikkei.com/login' } }),
    },
  })
  await openApp(page)
  const login = block(page, 'status').getByTestId('ab-site-login')
  await expect(login).toContainText('日经')
  await expect(block(page, 'status').getByTestId('ab-site-upgrade')).toHaveAttribute('data-upgrade', 'hn-comments-layout')
  await login.getByTestId('ab-site-login-open').tap()
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-view', 'page')
  await expect(addressInput(page)).toHaveValue('www.nikkei.com/login')
})

test('bookmarks are imported from a file of the Zone: one entry per website, none ticked, each asked of the Agent', async ({ page }, testInfo) => {
  const bookmarks = `<!DOCTYPE NETSCAPE-Bookmark-file-1>
<META HTTP-EQUIV="Content-Type" CONTENT="text/html; charset=UTF-8">
<TITLE>Bookmarks</TITLE><H1>Bookmarks</H1>
<DL><p>
  <DT><H3>News</H3>
  <DL><p>
    <DT><A HREF="https://www3.nhk.or.jp/news/" ADD_DATE="1700000000">NHK ニュース</A>
    <DT><A HREF="https://news.yahoo.co.jp/pickup/1">Yahoo! pickup</A>
    <DT><A HREF="https://www.itmedia.co.jp/news/articles/1.html">ITmedia article one</A>
    <DT><A HREF="https://www.itmedia.co.jp/news/articles/2.html#top">ITmedia article two</A>
    <DT><A HREF="https://arstechnica.com/">Ars Technica</A>
  </DL><p>
  <DT><A HREF="javascript:void(0)">A bookmarklet</A>
  <DT><A HREF="file:///home/alice/notes.html">Local notes</A>
</DL><p>`
  await seed(page, { spider: spiderObjects() })
  await openApp(page)
  await putZoneFile(page, '/home/Documents/bookmarks.html', Buffer.from(bookmarks), 'text/html')
  await page.getByTestId('ab-source-add').tap()
  const start = page.getByTestId('ab-start-sheet')
  await expect(start).toBeVisible()
  await expect(start.locator(`[data-testid="ab-recommended-source"][data-source="${YAHOO}"]`)).toHaveAttribute('data-taken', 'added')
  await expect(start).toContainText('Go to a website you read, then press “＋” at the end of its address.')
  await page.getByTestId('ab-start-bookmarks').tap()
  await pickZone(selectDialog(page), '/home/Documents/bookmarks.html')

  const sheet = page.getByTestId('ab-bookmarks-sheet')
  const rows = sheet.getByTestId('ab-bookmark')
  await expect(rows).toHaveCount(4)
  expect(await rows.evaluateAll((items) => items.map((item) => item.getAttribute('data-host')))).toEqual(['www3.nhk.or.jp', 'news.yahoo.co.jp', 'www.itmedia.co.jp', 'arstechnica.com'])
  expect(await rows.evaluateAll((items) => items.map((item) => item.getAttribute('aria-checked')))).toEqual(['false', 'false', 'false', 'false'])
  await expect(rows.nth(1)).toBeDisabled()
  await expect(rows.nth(1)).toContainText('Already in your reading')
  await expect(rows.nth(2)).toContainText('Bookmarks: 2')
  await rows.nth(0).tap()
  await rows.nth(2).tap()
  await expect(page.getByTestId('ab-bookmarks-add')).toHaveText('Add selected: 2')
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'bookmarks')
  await page.getByTestId('ab-bookmarks-add').tap()
  await expect(sheet).toHaveCount(0)
  await expect(start).toHaveCount(0)

  // Each is asked of the Agent, one message after the other; both show as being added.
  const adds = page.getByTestId('ab-site-add')
  await expect(adds).toHaveCount(2)
  await expect(adds.nth(1)).toHaveAttribute('data-state', 'asked')
  await expect.poll(() => asks(page)).toEqual([
    'Please add this website as a reading source.\nURL: https://www3.nhk.or.jp/news/\nTitle: NHK ニュース\nLanguage: en',
    'Please add this website as a reading source.\nURL: https://www.itmedia.co.jp/\nTitle: www.itmedia.co.jp\nLanguage: en',
  ])
  await shot(page, testInfo, 'home-adds')
  // One became a source (here: one that failed): it is a source row, no longer being added.
  const spider = await spiderNow(page)
  spider.sources.push({ ...spider.sources[0], id: 'www3-nhk-or-jp', title: 'NHK', home_url: 'https://www3.nhk.or.jp/news/', match: [{ host: 'www3.nhk.or.jp' }], state: 'failed', note: 'the site refuses automated requests' })
  await put(page, SPIDER_KEY, spider)
  await expect(sourceRow(page, 'www3-nhk-or-jp')).toContainText('Could not be added: the site refuses automated requests', { timeout: 10_000 })
  await expect(adds).toHaveCount(1)
  await expect(adds.nth(0)).toHaveAttribute('data-key', 'www-itmedia-co-jp')
})

test('an upgrade request is answered from its link: "Upgrade" asks the Agent in the fixed format, records it and says where it went; "Not now" only records it; either marks its notification read', async ({ page }, testInfo) => {
  await seed(page, {
    spider: spiderObjects((spider) => {
      spider.upgrades.push({ id: 'translate-model', title: '翻译模型要换', summary: '现在的翻译模型下月停用，建议换成同一家的新版本。', file: 'upgrades/2026-11-25-translate-model.md', goal_id: GOAL, opened_at: 1764003000000, state: 'open' })
    }),
    notifies: [
      { id: 'n-upgrade', title: 'Hacker News needs an upgrade', link: `${LINK}&upgrade=hn-comments-layout`, minutesAgo: 90 },
      { id: 'n-model', title: 'The translation model is retired next month', link: `/?agent_browser=${AGENT_DID}&upgrade=translate-model`, minutesAgo: 30 },
      { id: 'n-source', title: 'Hacker News is added', link: `${LINK}&source=${HN}`, minutesAgo: 5 },
    ],
  })
  await openApp(page, `&agent_browser=${AGENT}&upgrade=hn-comments-layout`)
  expect(new URL(page.url()).search).toBe('?scenario=normal')
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-view', 'home')
  const sheet = page.getByTestId('ab-upgrade-sheet')
  const request = page.getByTestId('ab-upgrade')
  await expect(sheet).toContainText('Hacker News 的评论页改版了')
  await expect(sheet).toContainText('评论改成按需加载，现在只能取到前 3 条。要改成用浏览器取，或者不再收评论。')
  await expect(request).toHaveAttribute('data-stage', 'open')
  await expect(page.getByTestId('ab-upgrade-record')).toHaveCount(0)
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'upgrade-sheet')
  expect(await rpc(page, 'browser.ensure')).toEqual([])
  expect(await notifyStatus(page, 'n-upgrade')).toBe('open')

  // "Upgrade": the request stays on the page, which now says who does it and where the result comes.
  const before = Date.now()
  await page.getByTestId('ab-upgrade-accept').tap()
  await expect(request).toHaveAttribute('data-stage', 'processing')
  await expect(page.getByTestId('ab-upgrade-stage')).toHaveText('Accepted, in progress')
  await expect(page.getByTestId('ab-upgrade-hint')).toHaveText('CodeAssistant is doing this upgrade. Its progress and result come in your “Browser” conversation with CodeAssistant.')
  await expect(page.getByTestId('ab-upgrade-accept')).toHaveCount(0)
  await expect(page.getByTestId('ab-upgrade-dismiss')).toHaveCount(0)
  await expect(page.getByTestId('ab-upgrade-file')).toHaveText('upgrades/2026-11-24-hn-comments-layout.md')
  await expect(page.getByTestId('ab-upgrade-decision')).toContainText('Upgrade, ')
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'upgrade-accepted')
  expect(await asks(page)).toEqual([[
    'Please go ahead with this upgrade of my reading site.',
    'Upgrade: hn-comments-layout',
    'File: upgrades/2026-11-24-hn-comments-layout.md',
    `Goal: ${GOAL}`,
    'Language: en',
  ].join('\n')])
  let spider = await spiderNow(page)
  const accepted = spider.upgrades.find((upgrade) => upgrade.id === 'hn-comments-layout')!
  expect(accepted.state).toBe('accepted')
  expect(accepted.decided_at).toBeGreaterThanOrEqual(before)
  expect(Object.keys(accepted).sort()).toEqual(['decided_at', 'file', 'goal_id', 'id', 'opened_at', 'source', 'state', 'summary', 'title'])
  expect(spider.sources).toHaveLength(3)
  expect(spider.gardens).toEqual({})
  expect(spider.updated_by).toBe('did:bns:alice')
  await expect(sourceRow(page, HN)).not.toHaveAttribute('data-state', 'needs_upgrade')
  // Its notification is read; the others are as they were.
  await expect.poll(() => notifyStatus(page, 'n-upgrade')).toBe('read')
  await expect(page.locator('[data-notify="n-upgrade"]')).toHaveAttribute('data-status', 'read')
  expect([await notifyStatus(page, 'n-model'), await notifyStatus(page, 'n-source')]).toEqual(['open', 'open'])

  // "View progress" is the conversation with the Agent.
  await page.getByTestId('ab-upgrade-progress').tap()
  await expect(sheet).toHaveCount(0)
  await expect(page.getByTestId('ab-chat-sheet')).toBeVisible()
  await page.getByTestId('ab-chat-sheet-close').tap()
  await expect(page.getByTestId('ab-chat-sheet')).toHaveCount(0)

  // A request about no single source shows with what needs the owner; "Not now" writes nothing to the Agent.
  const note = block(page, 'status').getByTestId('ab-site-upgrade')
  await expect(note).toHaveAttribute('data-upgrade', 'translate-model')
  await expect(note).toContainText('翻译模型要换')
  await note.getByTestId('ab-site-upgrade-open').tap()
  await page.getByTestId('ab-upgrade-dismiss').tap()
  await expect(sheet).toHaveCount(0)
  await expect(note).toHaveCount(0)
  spider = await spiderNow(page)
  expect(spider.upgrades.map((upgrade) => upgrade.state)).toEqual(['accepted', 'dismissed'])
  expect(await asks(page)).toHaveLength(1)
  await expect.poll(() => notifyStatus(page, 'n-model')).toBe('read')
  expect(await notifyStatus(page, 'n-source')).toBe('open')

  // The link of a request that was answered shows its record: the write-up, the answer and when.
  await page.locator('[data-notify="n-model"]').tap()
  await expect(request).toHaveAttribute('data-upgrade', 'translate-model')
  await expect(request).toHaveAttribute('data-stage', 'dismissed')
  await expect(page.getByTestId('ab-upgrade-stage')).toHaveText('Not now')
  await expect(page.getByTestId('ab-upgrade-file')).toHaveText('upgrades/2026-11-25-translate-model.md')
  await expect(page.getByTestId('ab-upgrade-decision')).toContainText(`Not now, ${await moment(page, spider.upgrades[1].decided_at!)}`)
  await expect(page.getByTestId('ab-upgrade-dismiss')).toHaveCount(0)
  await expect(page.getByTestId('ab-upgrade-progress')).toHaveCount(0)
})

test('"View progress" opens the conversation at the message that asked for this upgrade', async ({ page }) => {
  await seed(page, {
    spider: spiderObjects((spider) => {
      spider.upgrades.push({ id: 'translate-model', title: '翻译模型要换', summary: '现在的翻译模型下月停用。', file: 'upgrades/2026-11-25-translate-model.md', goal_id: GOAL, opened_at: 1764003000000, state: 'open' })
    }),
  })
  await openApp(page, `&agent_browser=${AGENT}&upgrade=hn-comments-layout`)
  const request = page.getByTestId('ab-upgrade')
  await page.getByTestId('ab-upgrade-accept').tap()
  await expect(request).toHaveAttribute('data-stage', 'processing')
  await page.getByTestId('ab-upgrade-sheet-close').tap()
  await block(page, 'status').getByTestId('ab-site-upgrade-open').tap()
  await expect(request).toHaveAttribute('data-upgrade', 'translate-model')
  await page.getByTestId('ab-upgrade-accept').tap()
  await expect(request).toHaveAttribute('data-stage', 'processing')
  await page.getByTestId('ab-upgrade-sheet-close').tap()
  // What was asked is in the conversation, with other messages after it.
  const [first, second] = await asks(page)
  await page.getByTestId('ab-agent-fab').tap()
  const chat = page.getByTestId('ab-chat-sheet')
  const composer = chat.getByTestId('message-composer').getByRole('textbox')
  for (const text of [first, second, ...Array.from({ length: 12 }, (_, index) => `A later message ${index + 1}\n\n\n\n.`)]) {
    await composer.fill(text)
    await composer.press('Enter')
    await expect(composer).toHaveValue('')
    await expect(chat.getByText(text.split('\n')[1] || text.split('\n')[0]).last()).toBeAttached()
  }
  await page.getByTestId('ab-chat-sheet-close').tap()

  await sourceRow(page, HN).scrollIntoViewIfNeeded()
  await page.locator(`[data-testid="ab-source-more"][data-source="${HN}"]`).tap()
  await page.getByTestId('ab-source-sheet').getByTestId('ab-site-upgrade-open').tap()
  await expect(request).toHaveAttribute('data-upgrade', 'hn-comments-layout')
  await page.getByTestId('ab-upgrade-progress').tap()
  await expect(chat).toBeVisible()
  const asked = chat.locator('[data-highlight]')
  await expect(asked).toHaveCount(1)
  await expect(asked).toContainText('Upgrade: hn-comments-layout')
  await expect(asked).toBeInViewport()
})

test('two upgrades in a row: the result of each work goes back to its own request, which says what it is at', async ({ page }, testInfo) => {
  const diagnosis = 'The shared fetcher drops the session cookie on a redirect, so every page of the site is the sign-in page. Seen with: site try news-yahoo-co-jp.'
  await seed(page, {
    spider: spiderObjects((spider) => {
      spider.upgrades.push({ id: 'yahoo-login-wall', source: YAHOO, title: 'Yahoo!ニュースの記事が取れなくなった', summary: '記事ページがログインを求めるようになりました。取得方法を変える必要があります。', file: 'upgrades/2026-11-25-yahoo-login-wall.md', goal_id: GOAL, opened_at: 1764003000000, state: 'open' })
    }),
    notifies: [
      { id: 'n-hn', title: 'Hacker News needs an upgrade', link: `${LINK}&upgrade=hn-comments-layout`, minutesAgo: 90 },
      { id: 'n-yahoo', title: 'Yahoo!ニュース needs an upgrade', link: `${LINK}&upgrade=yahoo-login-wall`, minutesAgo: 60 },
    ],
  })
  await openApp(page)
  // The works are the browser conversation's: it is started the first time the owner opens it.
  await page.getByTestId('ab-agent-fab').tap()
  await expect(page.getByTestId('ab-chat-sheet')).toBeVisible()
  await expect.poll(async () => (await rpc(page, 'browser.bind_default')).length).toBeGreaterThan(0)
  await page.getByTestId('ab-chat-sheet-close').tap()
  const sheet = page.getByTestId('ab-upgrade-sheet')
  const request = page.getByTestId('ab-upgrade')
  for (const [notify, upgrade] of [['n-hn', 'hn-comments-layout'], ['n-yahoo', 'yahoo-login-wall']]) {
    await page.locator(`[data-notify="${notify}"]`).tap()
    await expect(request).toHaveAttribute('data-upgrade', upgrade)
    await page.getByTestId('ab-upgrade-accept').tap()
    await expect(request).toHaveAttribute('data-stage', 'processing')
    await page.getByTestId('ab-upgrade-sheet-close').tap()
    await expect(sheet).toHaveCount(0)
  }
  expect((await asks(page)).map((text) => text.split('\n')[1])).toEqual(['Upgrade: hn-comments-layout', 'Upgrade: yahoo-login-wall'])
  await expect.poll(async () => [await notifyStatus(page, 'n-hn'), await notifyStatus(page, 'n-yahoo')]).toEqual(['read', 'read'])

  // The Agent's side: a work for each, one after the other. The first is made and its request closed; the second
  // ends blocked on a fix that is not the Agent's to make, and says so in its result.
  const spider = await spiderNow(page)
  const closedAt = Date.now()
  Object.assign(spider.upgrades[0], { state: 'closed', decided_at: closedAt })
  await put(page, SPIDER_KEY, spider)
  await mock(page, (control, agent) => {
    const first = control.tasks.add(agent, 'Reading source upkeep · Hacker News')
    control.tasks.add(agent, 'Reading source upkeep · Yahoo!ニュース')
    control.tasks.add(agent, 'Compare two laptops')
    control.tasks.succeed(agent, first, { goal_id: 'goal-weekly-report', upgrade: 'hn-comments-layout' })
  })
  await mock(page, (control, agent) => control.tasks.block(agent, 'Waits for a fix of the shared fetcher.', undefined, {
    goal_id: 'goal-weekly-report',
    upgrade: 'yahoo-login-wall',
    upstream: 'The shared fetcher drops the session cookie on a redirect, so every page of the site is the sign-in page. Seen with: site try news-yahoo-co-jp.',
  }))

  // The task the queue stopped after leads to its request, which waits for the fix and shows the diagnosis.
  const halted = page.getByTestId('ab-task-halted')
  await expect(halted).toContainText('Reading source upkeep · Yahoo!ニュース', { timeout: 15_000 })
  await expect(halted.getByTestId('ab-task-upgrade')).toBeVisible({ timeout: 15_000 })
  await halted.getByTestId('ab-task-upgrade').tap()
  await expect(request).toHaveAttribute('data-upgrade', 'yahoo-login-wall')
  await expect(request).toHaveAttribute('data-stage', 'waiting_upstream')
  await expect(page.getByTestId('ab-upgrade-stage')).toHaveText('Waiting for an upstream fix')
  await expect(page.getByTestId('ab-upgrade-hint')).toContainText('CodeAssistant cannot fix this from your Zone')
  await expect(page.getByTestId('ab-upgrade-upstream')).toHaveText(diagnosis)
  await expect(page.getByTestId('ab-upgrade-work')).toHaveText('Reading source upkeep · Yahoo!ニュース')
  await expect(page.getByTestId('ab-upgrade-progress')).toBeVisible()
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'upgrade-upstream')
  await page.getByTestId('ab-upgrade-sheet-close').tap()

  // The other request is done, with its own work.
  await page.locator('[data-notify="n-hn"]').tap()
  await expect(request).toHaveAttribute('data-upgrade', 'hn-comments-layout')
  await expect(request).toHaveAttribute('data-stage', 'done')
  await expect(page.getByTestId('ab-upgrade-stage')).toHaveText('Done')
  await expect(page.getByTestId('ab-upgrade-work')).toHaveText('Reading source upkeep · Hacker News')
  await expect(page.getByTestId('ab-upgrade-decision')).toHaveText(await moment(page, closedAt))
  await expect(page.getByTestId('ab-upgrade-upstream')).toHaveCount(0)
  await page.getByTestId('ab-upgrade-sheet-close').tap()

  // The source's own page says what its request waits for.
  await page.locator(`[data-testid="ab-source-more"][data-source="${YAHOO}"]`).tap()
  const note = page.getByTestId('ab-source-sheet').getByTestId('ab-site-upgrade')
  await expect(note).toHaveAttribute('data-stage', 'waiting_upstream')
  await expect(note).toContainText('Waiting for an upstream fix')
})

test('an upgrade that takes more than was agreed asks again: the earlier request waits for that decision, and "Not now" ends both', async ({ page }, testInfo) => {
  await seed(page, {
    spider: spiderObjects((spider) => {
      Object.assign(spider.upgrades[0], { state: 'accepted', decided_at: 1764000000000 })
      spider.upgrades.push({ id: 'hn-comments-browser', source: HN, title: 'Hacker News 的评论要用浏览器取', summary: '原来只同意改解析。实际要让这个来源走浏览器、用你的登录。', file: 'upgrades/2026-11-26-hn-comments-browser.md', goal_id: GOAL, opened_at: 1764100000000, state: 'open' })
    }),
    notifies: [
      { id: 'n-first', title: 'Hacker News needs an upgrade', link: `${LINK}&upgrade=hn-comments-layout`, minutesAgo: 900, status: 'read' },
      { id: 'n-wider', title: 'The Hacker News upgrade needs more than you agreed to', link: `${LINK}&upgrade=hn-comments-browser`, minutesAgo: 3 },
    ],
  })
  await openApp(page, `&agent_browser=${AGENT}&upgrade=hn-comments-layout`)
  const sheet = page.getByTestId('ab-upgrade-sheet')
  const request = page.getByTestId('ab-upgrade')
  // The earlier request: nothing to decide here, it waits for the newer one.
  await expect(request).toHaveAttribute('data-upgrade', 'hn-comments-layout')
  await expect(request).toHaveAttribute('data-stage', 'waiting_decision')
  await expect(page.getByTestId('ab-upgrade-stage')).toHaveText('Waiting for your decision on a newer request')
  await expect(page.getByTestId('ab-upgrade-hint')).toContainText('asks again: “Hacker News 的评论要用浏览器取”. Nothing more is changed until you decide on that request.')
  await expect(page.getByTestId('ab-upgrade-accept')).toHaveCount(0)
  await expect(page.getByTestId('ab-upgrade-progress')).toHaveCount(0)
  await shot(page, testInfo, 'upgrade-waiting-decision')

  // The newer request shows what was agreed before and what is asked now.
  await page.getByTestId('ab-upgrade-newer').tap()
  await expect(request).toHaveAttribute('data-upgrade', 'hn-comments-browser')
  await expect(request).toHaveAttribute('data-stage', 'open')
  await expect(request).toContainText('原来只同意改解析。实际要让这个来源走浏览器、用你的登录。')
  const earlier = page.getByTestId('ab-upgrade-earlier')
  await expect(earlier).toHaveAttribute('data-upgrade', 'hn-comments-layout')
  await expect(earlier).toContainText('This asks for more than you agreed to before:')
  await expect(earlier).toContainText('Hacker News 的评论页改版了')
  await expect(earlier).toContainText('评论改成按需加载，现在只能取到前 3 条。')
  await expect(page.getByTestId('ab-upgrade-hint')).toContainText('“Not now” also ends the earlier request.')
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'upgrade-wider')
  // Until the owner decides nothing was asked of the Agent, and the source still waits for the decision.
  expect(await asks(page)).toEqual([])
  await expect(sourceRow(page, HN)).toHaveAttribute('data-state', 'needs_upgrade')

  const before = Date.now()
  await page.getByTestId('ab-upgrade-dismiss').tap()
  await expect(sheet).toHaveCount(0)
  const spider = await spiderNow(page)
  expect(spider.upgrades.map((upgrade) => `${upgrade.id}:${upgrade.state}`)).toEqual(['hn-comments-layout:dismissed', 'hn-comments-browser:dismissed'])
  expect(spider.upgrades[0].decided_at).toBe(spider.upgrades[1].decided_at)
  expect(spider.upgrades[1].decided_at).toBeGreaterThanOrEqual(before)
  expect(Object.keys(spider.upgrades[0]).sort()).toEqual(['decided_at', 'file', 'goal_id', 'id', 'opened_at', 'source', 'state', 'summary', 'title'])
  expect(await asks(page)).toEqual([])
  await expect.poll(() => notifyStatus(page, 'n-wider')).toBe('read')
  expect(await mock(page, (control, agent) => control.tasks.list(agent).length)).toBe(0)

  // Either link now shows a request that is over: there is nothing to tap a second time.
  for (const notify of ['n-first', 'n-wider']) {
    await page.locator(`[data-notify="${notify}"]`).tap()
    await expect(request).toHaveAttribute('data-stage', 'dismissed')
    await expect(page.getByTestId('ab-upgrade-accept')).toHaveCount(0)
    await expect(page.getByTestId('ab-upgrade-dismiss')).toHaveCount(0)
    await page.getByTestId('ab-upgrade-sheet-close').tap()
  }
  expect(await asks(page)).toEqual([])
})

test('"Upgrade" on the wider request names the request it widens, and is sent once however often it is tapped', async ({ page }) => {
  await seed(page, {
    spider: spiderObjects((spider) => {
      Object.assign(spider.upgrades[0], { state: 'accepted', decided_at: 1764000000000 })
      spider.upgrades.push({ id: 'hn-comments-browser', source: HN, title: 'Hacker News 的评论要用浏览器取', summary: '原来只同意改解析。实际要让这个来源走浏览器、用你的登录。', file: 'upgrades/2026-11-26-hn-comments-browser.md', goal_id: GOAL, opened_at: 1764100000000, state: 'open' })
    }),
  })
  await openApp(page, `&agent_browser=${AGENT}&upgrade=hn-comments-browser`)
  const request = page.getByTestId('ab-upgrade')
  await expect(request).toHaveAttribute('data-stage', 'open')
  await page.getByTestId('ab-upgrade-accept').evaluate((button: HTMLButtonElement) => {
    button.click()
    button.click()
    button.click()
  })
  await expect(request).toHaveAttribute('data-stage', 'processing')
  await expect(page.getByTestId('ab-upgrade-accept')).toHaveCount(0)
  expect(await asks(page)).toEqual([[
    'Please go ahead with this upgrade of my reading site.',
    'Upgrade: hn-comments-browser',
    'Widens: hn-comments-layout',
    'File: upgrades/2026-11-26-hn-comments-browser.md',
    `Goal: ${GOAL}`,
    'Language: en',
  ].join('\n')])
  const spider = await spiderNow(page)
  expect(spider.upgrades.map((upgrade) => upgrade.state)).toEqual(['accepted', 'accepted'])
  // The earlier request is in progress again, with the newer one.
  await page.getByTestId('ab-upgrade-sheet-close').tap()
  await page.locator(`[data-testid="ab-source-more"][data-source="${HN}"]`).tap()
  const notes = page.getByTestId('ab-source-sheet').getByTestId('ab-site-upgrade')
  await expect(notes).toHaveCount(2)
  expect(await notes.evaluateAll((items) => items.map((item) => `${item.getAttribute('data-upgrade')}:${item.getAttribute('data-stage')}`))).toEqual(['hn-comments-layout:processing', 'hn-comments-browser:processing'])
})

test('an answer is written into spider.json as it is now: what the Agent wrote meanwhile is kept', async ({ page }) => {
  await seed(page, { spider: spiderObjects() })
  await openApp(page, `&agent_browser=${AGENT}&upgrade=hn-comments-layout`)
  await expect(page.getByTestId('ab-upgrade-sheet')).toBeVisible()
  const spider = await spiderNow(page)
  spider.topics = ['国际', '科技']
  await put(page, SPIDER_KEY, spider)
  await page.getByTestId('ab-upgrade-dismiss').tap()
  await expect(page.getByTestId('ab-upgrade-sheet')).toHaveCount(0)
  const now = await spiderNow(page)
  expect(now.topics).toEqual(['国际', '科技'])
  expect(now.upgrades[0].state).toBe('dismissed')
})

test('a link opens where it says: a source’s feeds from home, or an address in the browser', async ({ page }) => {
  await seed(page, { spider: spiderObjects() })
  await openApp(page, `&agent_browser=${AGENT}&source=${YAHOO}`)
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-view', 'home')
  await expect.poll(() => opened(page)).toEqual([`source:spider:${YAHOO}`])
  expect(await rpc(page, 'browser.ensure')).toEqual([])

  await openApp(page, `&agent_browser=${AGENT}&url=${encodeURIComponent('https://www.nikkei.com/login')}`)
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-view', 'page')
  await expect(addressInput(page)).toHaveValue('www.nikkei.com/login')
})

test('the stats: what the sources brought today and in 7 days, how their syncs went, the tokens and the storage', async ({ page }, testInfo) => {
  const now = Date.now()
  const feed = sample('feed') as { items: Array<Record<string, unknown>>; status: Record<string, unknown> }
  const items = [now - 60_000, now - 120_000, now - 3 * 86_400_000, now - 20 * 86_400_000].map((at, index) => ({ ...feed.items[0], id: `item-${index}`, fetched_at: at }))
  await seed(page, {
    spider: {
      ...spiderObjects(),
      [`_data/feed/${YAHOO}.json`]: JSON.stringify({ ...feed, items }),
      [`_data/feed/${NIKKEI}.json`]: JSON.stringify({ ...feed, source: NIKKEI, items: [], status: { ...feed.status, state: 'failed', pending: null } }),
    },
  })
  await openApp(page)
  await mock(page, (control, agent) => {
    control.home.setTokens(agent, { today: 1_500, week: 2_250_000 })
    control.home.setStorage(agent, { profile: 1_000_000, downloads: 0 })
  })
  const today = await page.evaluate(() => new Date().setHours(0, 0, 0, 0))
  const todays = [now - 60_000, now - 120_000].filter((at) => at >= today).length
  await expect(page.getByTestId('ab-stat-feeds')).toHaveAttribute('data-value', `${todays}/3`)
  await expect(page.getByTestId('ab-stat-syncs')).toHaveAttribute('data-value', '1/1')
  await expect(page.getByTestId('ab-stat-syncs')).toContainText('1 fine · 1 failed')
  await expect(page.getByTestId('ab-stat-task')).toBeVisible()
  await page.getByTestId('ab-stats-more').locator('summary').tap()
  await expect(page.getByTestId('ab-stats-sources').locator('li')).toHaveCount(3)
  await expect(page.getByTestId('ab-stats-sources').locator(`li[data-source="${YAHOO}"]`)).toContainText(`${todays} · 3`)
  await expect(page.getByTestId('ab-stats-storage')).toContainText('Browser profile')
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'home-stats')
})

test('home follows the language', async ({ page }) => {
  await page.addInitScript(() => window.localStorage.setItem('buckyos.prototype.locale.v1', 'zh-CN'))
  await seed(page, { homestation: HOMESTATION, signIns: { [AGENT]: [{ host: 'www.nikkei.com', state: 'pending' }] } })
  await openApp(page)
  await expect(page.locator('.ab-block h2')).toHaveText(['通知与状态', '统计', 'CodeAssistant 的待办', '画报和秘密花园', '登录过的网站', '来源'])
  await expect(page.getByTestId('ab-browser-state')).toContainText('浏览器停着')
  await expect(page.getByTestId('ab-signin-state')).toHaveText('待定：还没有检查')
  await expect(page.getByTestId('ab-signin-check')).toHaveText('检查')
  await expect(page.getByTestId('ab-site-start')).toContainText('文章进你的 HomeStation')
  await expect(page.locator(`[data-testid="ab-recommended-source"][data-source="${HN}"]`)).toContainText(preset(HN, 'zh-CN').topic)
  await expect(page.getByTestId('ab-start-points').getByRole('button')).toHaveText([/导入书签/, /打开网站/, /告诉 CodeAssistant/])
  await expect(page.getByTestId('ab-homestation-sources').getByRole('heading')).toHaveText('HomeStation 抓取')
  await expect(page.getByTestId('ab-garden-new')).toHaveText('秘密花园')
  await expect(page.getByTestId('ab-garden-new')).toHaveAccessibleName('添加秘密花园')
})

test.describe('in a window', () => {
  test.use({ viewport: { width: 1280, height: 860 }, hasTouch: false, isMobile: false })

  test('home is two columns: the state beside the entries', async ({ page }, testInfo) => {
    await seed(page, { spider: spiderObjects() })
    await page.goto(`/app/agent-browser?agent=${AGENT}`)
    await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-view', 'home')
    await expect(home(page)).toHaveAttribute('data-status', 'ready')
    expect(await blockOrder(page)).toEqual(['status', 'stats', 'tasks', 'cards', 'signins', 'sources'])
    const narrow = await block(page, 'status').boundingBox()
    const wide = await block(page, 'tasks').boundingBox()
    expect(narrow!.width).toBeLessThan(wide!.width)
    expect(Math.abs(narrow!.y - wide!.y)).toBeLessThan(40)
    await shot(page, testInfo, 'home-window')
  })

  test('the App’s own page (a browser tab, the BuckyOS client) opens where its address says', async ({ page }) => {
    await seed(page, { spider: spiderObjects() })
    await page.goto(`/app/agent-browser?agent=${AGENT}&upgrade=hn-comments-layout`)
    await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-agent', AGENT)
    await expect(page.getByTestId('ab-upgrade-sheet')).toContainText('Hacker News 的评论页改版了')
    await page.goto(`/app/agent-browser?agent=${AGENT}&url=${encodeURIComponent('https://www.nikkei.com/login')}`)
    await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-view', 'page')
    await expect(page.getByTestId('ab-address-input')).toHaveValue('www.nikkei.com/login')
  })

  test('a notification’s link to the App opens the App’s page from MessageHub’s own page, not the Desktop in its place', async ({ page }) => {
    const link = `${LINK}&upgrade=hn-comments-layout`
    await page.context().addInitScript((given) => { (window as unknown as MockWindow).__agentBrowserMockSeed = given }, { spider: spiderObjects() })
    const session = `/messagehub?entityId=${encodeURIComponent('did:web:zone.buckyos.mock')}&sessionId=${encodeURIComponent('sysnotify:app')}`
    await page.goto(session)
    await expect(page.getByTestId('conversation-history')).toBeVisible()
    await page.evaluate((given) => {
      type Notify = { view: { source: { link?: string } } }
      const backend = (window as unknown as { __messageHubMockNotify: { record(id: string): [Record<string, Notify>, Notify]; save(state: Record<string, Notify>, id: string): void } }).__messageHubMockNotify
      const [state, notify] = backend.record('nt-app-backup')
      notify.view.source.link = given
      backend.save(state, 'nt-app-backup')
    }, link)
    await page.goto(session)
    const anchor = page.locator('[data-testid="notify-card"][data-notify-id="nt-app-backup"]').getByTestId('notify-link')
    await expect(anchor).toHaveAttribute('href', link)
    const opening = page.waitForEvent('popup')
    await anchor.click()
    const tab = await opening
    await expect(tab.getByTestId('agent-browser')).toHaveAttribute('data-agent', AGENT)
    expect(new URL(tab.url()).pathname).toBe('/app/agent-browser')
    await expect(tab.getByTestId('ab-upgrade-sheet')).toBeVisible()
    expect(new URL(page.url()).pathname).toBe('/messagehub')
  })
})
