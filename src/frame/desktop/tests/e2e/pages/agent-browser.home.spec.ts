import { expect, test } from '@playwright/test'
import { AGENT, GOAL, HN, NIKKEI, SPIDER_KEY, YAHOO, addressInput, asks, browse, chooseMenu, chooseMode, home, moment, noHorizontalScroll, openApp, opened, openMenu, preset, put, recommended, recordAsks, rpc, sample, seed, shot, sourceRow, spiderNow, spiderObjects, type MockWindow, type Source } from '../fixtures/agentBrowserSite'
import { pickZone, putZoneFile, selectDialog } from '../fixtures/selectDialog'

/**
 * Home mode of the Agent browser on a phone: the owner's reading (Spider–garden split TODO §3.11) on the mock runtime.
 * The sources are the shared samples of doc/opendan/protocol/fixtures/site/, put into the mock Spider library before
 * the App opens (`window.__agentBrowserMockSeed`), with HomeStation's own sources and the real recommended list. The
 * specs play the Agent's side by writing the library (`window.__agentBrowserMock.site`) and replace `askAgent` to see
 * what the Agent is asked. The gardens are agent-browser.gardens.spec.ts.
 */

test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

const HOMESTATION = [
  { id: 'src-techcrunch', name: 'TechCrunch', kind: 'rss', url: 'https://techcrunch.com/feed/', basis: ['active'], notify: 'unsupported', lastSuccessAt: 1764001800000, paused: false },
  { id: 'src-hn', name: 'Hacker News', kind: 'website', url: 'https://news.ycombinator.com', basis: ['active'], notify: 'unsupported', lastSuccessAt: 1764000000000, lastError: { at: 1764001800000, reason: 'Rate limited (HTTP 429)' }, paused: false },
  { id: 'src-paused', name: 'Paused Weekly', kind: 'rss', url: 'https://weekly.example.org/rss', basis: ['active'], notify: 'unsupported', paused: true },
  { id: 'src-alice', name: 'Alice', kind: 'person', did: 'did:bns:alice2', basis: ['friend'], notify: 'acknowledged', paused: false },
]

test('home opens without the browser: with no source yet it offers the recommended ones and three other ways, and the gardens', async ({ page }, testInfo) => {
  await seed(page, {})
  await openApp(page)
  const app = page.getByTestId('agent-browser')
  await expect(app).toHaveAttribute('data-mode', 'home')
  // One title row: the Agent with the mode in its menu, and the address; the App draws no top of its own.
  await expect(page.locator('[data-window-content]').getByTestId('ab-top')).toHaveCount(0)
  await expect(page.getByTestId('mobile-header-title')).toHaveText('CodeAssistant')
  await expect(page.getByTestId('mobile-header-subtitle')).toHaveText('Home')
  await page.getByTestId('mobile-header-title-button').tap()
  await expect(page.getByRole('menuitem')).toHaveText(['Home', 'Page', 'Chat'])
  await page.keyboard.press('Escape')
  await expect(page.getByRole('menuitem')).toHaveCount(0)
  await expect(home(page)).toHaveAttribute('data-status', 'absent')
  const sources = page.getByTestId('ab-home-sources')
  await expect(sources.getByRole('heading', { level: 2 })).toHaveText('Sources')
  const start = sources.getByTestId('ab-site-start')
  await expect(start).toContainText('Their articles go to your HomeStation and into the gardens you make.')
  // The recommended sources of recommended.json, each with its topic, one press to add.
  const offered = start.getByTestId('ab-recommended-source')
  await expect(offered).toHaveCount(recommended().sources.length)
  await expect(offered.first()).toHaveAttribute('data-source', recommended().sources[0].id)
  await expect(start.locator(`[data-testid="ab-recommended-source"][data-source="${HN}"]`)).toContainText(preset(HN).topic)
  await expect(start.getByTestId('ab-start-points').getByRole('button')).toHaveText([/Import bookmarks/, /Open a website/, /Tell CodeAssistant/])
  await expect(page.getByTestId('ab-homestation-sources')).toHaveCount(0)
  // The gardens: none yet, what one is, and a new one.
  await expect(page.getByTestId('ab-gardens-empty')).toContainText('A garden is a reading website of your own')
  await expect(page.getByTestId('ab-garden-new')).toHaveText('New secret garden')
  await expect(page.getByTestId('ab-home-maintenance')).toBeVisible()
  await expect(addressInput(page)).toHaveValue('')
  await expect(page.getByTestId('mobile-header-back')).toHaveCount(0)
  await expect(page.getByTestId('ab-status-agent')).toHaveText('CodeAssistant is idle')
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'home-empty')

  // Nothing started the browser, connected its screen or wrote to the Agent.
  expect(await rpc(page, 'browser.status')).not.toHaveLength(0)
  expect(await rpc(page, 'browser.ensure')).toEqual([])
  expect(await page.evaluate(() => (window as unknown as MockWindow).__agentBrowserMock.log.length)).toBe(0)
  expect(await asks(page)).toEqual([])
  await expect(page.getByTestId('ab-screen')).toHaveCount(0)

  // A task is given in the conversation, which comes up over home; so does "tell the Agent what to read".
  await page.getByTestId('ab-give-task').tap()
  await expect(page.getByTestId('ab-chat-sheet')).toBeVisible()
  await page.getByTestId('ab-chat-sheet-close').tap()
  await page.getByTestId('ab-start-chat').tap()
  await expect(page.getByTestId('ab-chat-sheet')).toBeVisible()
  await page.getByTestId('ab-chat-sheet-close').tap()
  expect(await rpc(page, 'browser.ensure')).toEqual([])

  // "Open a website" and an address entered at home are the browser's: only now is it started.
  await page.getByTestId('ab-start-open').tap()
  await expect(app).toHaveAttribute('data-mode', 'page')
  await expect(page.getByTestId('ab-screen')).toHaveAttribute('data-status', 'open')
  expect(await rpc(page, 'browser.ensure')).toHaveLength(1)
  await chooseMode(page, 'home')
  await browse(page, 'example.com')
  await expect.poll(async () => page.evaluate(() => (window as unknown as MockWindow).__agentBrowserMock.log.filter((entry) => entry.message.type === 'tab').map((entry) => entry.message.url))).toEqual(['https://example.com'])
})

test('a recommended source is one press: the Agent is asked to install it as it is, and it waits, is prepared, then is a source', async ({ page }, testInfo) => {
  await seed(page, {})
  await openApp(page)
  const row = page.locator(`[data-testid="ab-recommended-source"][data-source="${HN}"]`)
  await row.getByTestId('ab-recommended-add').tap()
  expect(await asks(page)).toEqual([['Please add this website as a reading source.', `Title: ${preset(HN).title}`, `Preset: ${HN}`].join('\n')])
  const add = page.getByTestId('ab-site-add')
  await expect(add).toHaveAttribute('data-state', 'asked')
  await expect(add).toContainText(`Asked CodeAssistant to add ${preset(HN).title}`)
  await expect(row).toHaveAttribute('data-taken', 'pending')
  await expect(row.getByTestId('ab-recommended-add')).toBeDisabled()
  await shot(page, testInfo, 'home-preset-asked')
  // Another one waits for its turn.
  await page.locator(`[data-testid="ab-recommended-source"][data-source="${YAHOO}"]`).getByTestId('ab-recommended-add').tap()
  await expect(add).toHaveCount(2)
  await expect(add.nth(1)).toHaveAttribute('data-state', 'queued')
  expect(await asks(page)).toHaveLength(1)

  // The Work copied the sample package: the source is prepared, then synced once; the next one goes out.
  const spider = JSON.parse(spiderObjects((value) => { value.sources = []; value.upgrades = [] })[SPIDER_KEY]) as { sources: Source[] }
  const hn: Source = { id: HN, title: 'Hacker News', home_url: 'https://news.ycombinator.com/', match: [{ host: 'news.ycombinator.com' }], needs: 'http', job: `src-${HN}`, state: 'preparing', note: null }
  spider.sources.push(hn)
  await put(page, SPIDER_KEY, spider)
  await expect(add.first()).toHaveAttribute('data-state', 'preparing', { timeout: 10_000 })
  await expect(add.first()).toContainText('CodeAssistant is preparing Hacker News')
  await expect(sourceRow(page, HN)).toHaveAttribute('data-state', 'preparing')
  hn.state = 'active'
  await put(page, SPIDER_KEY, spider)
  await put(page, `_data/feed/${HN}.json`, { ...sample('feed'), source: HN, items: [], status: { ...(sample('feed').status as object), pending: null } })
  await expect(add).toHaveCount(1, { timeout: 10_000 })
  await expect(sourceRow(page, HN)).toHaveAttribute('data-state', 'ok')
  await expect.poll(async () => (await asks(page))[1]).toBe(['Please add this website as a reading source.', `Title: ${preset(YAHOO).title}`, `Preset: ${YAHOO}`].join('\n'))
  await expect(page.getByTestId('ab-site-start')).toHaveCount(0)
})

test('the sources at home: what each is doing, a source opened with its sign-in and its upgrade request, HomeStation’s own as they are', async ({ page }, testInfo) => {
  const feed = sample('feed') as { status: Record<string, unknown>; updated_at: number }
  await seed(page, {
    readOnly: [AGENT],
    homestation: HOMESTATION,
    spider: {
      ...spiderObjects((spider) => {
        spider.maintainer = { agent: 'did:bns:assistant.alice', goal_id: 'g-1' }
        // Two were put in by a goal that follows a topic: one says which, one does not.
        Object.assign(spider.sources.find((source) => source.id === HN)!, { added_by: 'goal:g-home', added_for: '湖人赛季' })
        spider.sources.find((source) => source.id === NIKKEI)!.added_by = 'goal:g-home'
      }),
      // Nikkei was added in the end, and needs the owner to sign in.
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
  await expect(sourceRow(page, NIKKEI).getByTestId('ab-source-added')).toHaveText('Added by an Agent')
  await expect(sourceRow(page, YAHOO).getByTestId('ab-source-added')).toHaveCount(0)
  // At the top: who maintains the sources, and that this Agent cannot.
  await expect(page.getByTestId('ab-site-maintainer')).toContainText('Your sources are maintained by BuckyOS Assistant, not by CodeAssistant.')
  await expect(page.getByTestId('ab-site-read-only')).toContainText('CodeAssistant has read-only access')
  // HomeStation's own website and RSS sources, read-only: fetched, failing since the last success, paused. People are not listed.
  const fetched = page.getByTestId('ab-homestation-source')
  await expect(page.getByTestId('ab-homestation-sources').getByRole('heading')).toHaveText('Fetched by HomeStation')
  expect(await fetched.evaluateAll((rows) => rows.map((row) => `${row.getAttribute('data-source')}:${row.getAttribute('data-tone')}`))).toEqual(['src-techcrunch:ok', 'src-hn:failed', 'src-paused:idle'])
  await expect(fetched.nth(0)).toContainText(`RSS · Fetched ${await moment(page, 1764001800000)}`)
  await expect(fetched.nth(1)).toContainText('Website · Cannot fetch it: Rate limited (HTTP 429)')
  await expect(fetched.nth(2)).toContainText('Paused')
  await expect(fetched.first().locator('button')).toHaveCount(0)
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'home-sources')
  await page.getByTestId('ab-homestation-open').tap()
  expect(await opened(page)).toEqual(['homestation'])

  // One source: what it is doing, which gardens read it, what waits.
  await sourceRow(page, YAHOO).tap()
  const sheet = page.getByTestId('ab-source-sheet')
  await expect(sheet).toHaveAccessibleName('雅虎日本')
  await expect(page.getByTestId('ab-source-gardens')).toHaveText('None reads it yet')
  await expect(page.getByTestId('ab-source-pending')).toHaveText('2 new articles wait for translation: today’s budget is used up')
  await shot(page, testInfo, 'source-sheet')
  await page.getByTestId('ab-source-sheet-close').tap()

  // The Agent got Nikkei working; it now waits for the owner's sign-in, which is done on the original site.
  const spider = await spiderNow(page)
  spider.sources.find((source) => source.id === NIKKEI)!.state = 'active'
  await put(page, SPIDER_KEY, spider)
  await chooseMenu(page, 'Reload')
  await expect(sourceRow(page, NIKKEI)).toHaveAttribute('data-state', 'needs_login')
  await expect(sourceRow(page, NIKKEI)).toContainText('Needs you to sign in on the original site')
  await sourceRow(page, NIKKEI).tap()
  await expect(page.getByTestId('ab-source-state')).toContainText(`Synced ${await moment(page, 1764001800000)}`)
  await page.getByTestId('ab-source-sign-in').tap()
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-mode', 'page')
  await expect(addressInput(page)).toHaveValue('www.nikkei.com/login')

  // A source with an open upgrade request shows it, whatever its feed says; it opens the request.
  await chooseMode(page, 'home')
  await sourceRow(page, HN).tap()
  await expect(sheet.getByTestId('ab-site-upgrade')).toContainText('Hacker News 的评论页改版了')
  await expect(sheet.getByTestId('ab-source-added')).toHaveText('Added by an Agent for 湖人赛季')
  await sheet.getByTestId('ab-site-upgrade-open').tap()
  await expect(page.getByTestId('ab-upgrade-sheet')).toContainText('评论改成按需加载')
  await expect(page.getByTestId('ab-upgrade-accept')).toBeDisabled()
  await page.getByTestId('ab-upgrade-sheet-close').tap()

  // The other Agent's browser is one press away from the note.
  await page.getByTestId('ab-site-maintainer-switch').tap()
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-agent', 'assistant.alice')
  await expect(page.getByTestId('ab-site-maintainer')).toHaveCount(0)
})

test('Reflow on a page the owner has opens it at home; on any other it offers three choices, ordered by what the page looks like', async ({ page }, testInfo) => {
  await seed(page, { spider: spiderObjects(), hints: { 'forms.example.org': 'task' } })
  await openApp(page)
  const app = page.getByTestId('agent-browser')
  const reflow = () => chooseMenu(page, 'Reflow')
  await chooseMode(page, 'page')
  await expect(page.getByTestId('ab-screen')).toHaveAttribute('data-status', 'open')
  // No page, no reflow.
  const menu = await openMenu(page)
  await expect(menu.getByRole('menuitem', { name: 'Tabs: 0' })).toBeVisible()
  await expect(menu.getByRole('menuitem', { name: 'Reflow' })).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(menu).toHaveCount(0)

  // A page of a source's website: home, with that source open.
  await browse(page, 'https://news.yahoo.co.jp/categories/it')
  for (const [name, control] of [['address', addressInput(page)], ['more', page.getByTestId('mobile-header-more')]] as const) {
    const box = await control.boundingBox()
    expect(box && box.x >= 0 && box.x + box.width <= 390, name).toBe(true)
  }
  await openMenu(page)
  await shot(page, testInfo, 'page-reflow-button')
  await menu.getByRole('menuitem', { name: 'Reflow' }).tap()
  await expect(app).toHaveAttribute('data-mode', 'home')
  await expect(page.getByTestId('ab-source-sheet')).toHaveAccessibleName('雅虎日本')
  await expect(page.getByTestId('ab-reflow-sheet')).toHaveCount(0)
  expect(await rpc(page, 'browser.page_hint')).toEqual([])
  expect(await asks(page)).toEqual([])
  await page.getByTestId('ab-source-sheet-close').tap()

  // A page that reads like an article: adding the website comes first.
  await chooseMode(page, 'page')
  await browse(page, 'https://news.example.net/story/7')
  await reflow()
  const choices = page.getByTestId('ab-reflow-choices')
  await expect(choices).toHaveAttribute('data-hint', 'reading')
  await expect(choices.getByRole('button')).toHaveText([/Add to my reading/, /Ask CodeAssistant to do something here/, /Tidy this page only/])
  await expect(page.getByTestId('ab-reflow-choice-add')).toHaveAttribute('data-first', 'true')
  await expect(page.getByTestId('ab-reflow-choice-add')).toContainText('new articles go to your HomeStation and your gardens')
  await expect(page.getByTestId('ab-reflow-page')).toContainText('news.example.net/story/7')
  expect(await rpc(page, 'browser.page_hint')).toEqual([{}])
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'reflow-choices-reading')
  // "Tidy this page only" asks first, with room for a line to the Agent; nothing is sent before the owner confirms.
  await page.getByTestId('ab-reflow-choice-tidy').tap()
  await expect(page.getByTestId('ab-tidy-sheet')).toHaveAccessibleName('Tidy this page only')
  await expect(page.getByTestId('ab-tidy-page')).toContainText('news.example.net/story/7')
  await page.getByTestId('ab-tidy-cancel').tap()
  expect(await asks(page)).toEqual([])

  // A page with a form to fill in: handing it to the Agent comes first, and is the handover of the page.
  await browse(page, 'https://forms.example.org/licence')
  await reflow()
  await expect(choices).toHaveAttribute('data-hint', 'task')
  await expect(choices.getByRole('button')).toHaveText([/Ask CodeAssistant to do something here/, /Add to my reading/, /Tidy this page only/])
  await page.getByTestId('ab-reflow-choice-task').tap()
  await expect(page.getByTestId('ab-hand-to-agent-sheet')).toBeVisible()
  await expect(page.getByTestId('ab-handover-page')).toContainText('forms.example.org/licence')
  await page.getByTestId('ab-handover-note').fill('Renew my licence')
  await page.getByTestId('ab-handover-confirm').tap()
  await expect.poll(() => rpc(page, 'browser.hand_to_agent')).toEqual([{ group_id: 'default' }])
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-mode', 'page')

  // Anything else: adding comes first.
  await browse(page, 'https://shop.example.org/')
  await reflow()
  await expect(choices).toHaveAttribute('data-hint', 'unknown')
  await expect(page.getByTestId('ab-reflow-choice-add')).toHaveAttribute('data-first', 'true')
})

test('adding a website asks the Agent once in the fixed format; home shows it waiting, then being prepared, then as a source', async ({ page }, testInfo) => {
  await seed(page, { spider: spiderObjects() })
  await openApp(page)
  const app = page.getByTestId('agent-browser')
  await browse(page, 'https://www3.nhk.or.jp/news/')
  await chooseMenu(page, 'Reflow')
  await page.getByTestId('ab-reflow-choice-add').tap()
  const sheet = page.getByTestId('ab-add-sheet')
  await expect(sheet).toHaveAccessibleName('Add www3.nhk.or.jp to your reading')
  await expect(sheet).toContainText('its articles go to your HomeStation and to the gardens you choose')
  await expect(page.getByTestId('ab-add-page')).toContainText('www3.nhk.or.jp/news')
  await page.getByTestId('ab-add-note').fill('Only the science and culture sections')
  await shot(page, testInfo, 'add-sheet')
  await page.getByTestId('ab-add-confirm').tap()

  // Home, with the request shown over the sources.
  await expect(app).toHaveAttribute('data-mode', 'home')
  await expect(home(page)).toHaveAttribute('data-place', 'reading')
  const add = page.getByTestId('ab-site-add')
  await expect(add).toHaveAttribute('data-state', 'asked')
  await expect(add).toContainText('Asked CodeAssistant to add www3.nhk.or.jp')
  await expect(add).toContainText('It shows in your sources when the first articles are ready.')
  expect(await asks(page)).toEqual([[
    'Please add this website as a reading source.',
    'URL: https://www3.nhk.or.jp/news/',
    'Title: www3.nhk.or.jp',
    'Note: Only the science and culture sections',
  ].join('\n')])
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'home-add-asked')

  // The same website is not asked for twice while it is pending: Reflow on it goes back to home.
  await chooseMode(page, 'page')
  await browse(page, 'https://www3.nhk.or.jp/news/html/20261125/k1.html')
  await chooseMenu(page, 'Reflow')
  await expect(app).toHaveAttribute('data-mode', 'home')
  await expect(page.getByTestId('ab-reflow-sheet')).toHaveCount(0)
  await expect(add).toHaveCount(1)
  expect(await asks(page)).toHaveLength(1)
  // It survives closing the App, and is not asked for again.
  await openApp(page, '', true)
  await expect(add).toHaveAttribute('data-state', 'asked')

  // The Work wrote the source as `preparing`: the App sees it by itself.
  const spider = await spiderNow(page)
  const nhk: Source = { ...spider.sources[0], id: 'www3-nhk-or-jp', title: 'NHK 新闻', home_url: 'https://www3.nhk.or.jp/news/', match: [{ host: 'www3.nhk.or.jp' }], job: 'src-www3-nhk-or-jp', state: 'preparing', note: null }
  spider.sources.push(nhk)
  await put(page, SPIDER_KEY, spider)
  await expect(add).toHaveAttribute('data-state', 'preparing', { timeout: 10_000 })
  await expect(add).toContainText('CodeAssistant is preparing NHK 新闻')
  await expect(sourceRow(page, 'www3-nhk-or-jp')).toContainText('Being prepared: its first sync is under way.')
  await shot(page, testInfo, 'home-add-preparing')

  // Handed over and synced once: the request is done, and the source is in the list with its state.
  nhk.state = 'active'
  await put(page, SPIDER_KEY, spider)
  const feed = sample('feed') as { status: Record<string, unknown> }
  await put(page, '_data/feed/www3-nhk-or-jp.json', { ...feed, source: 'www3-nhk-or-jp', items: [], status: { ...feed.status, pending: null } })
  await expect(add).toHaveCount(0, { timeout: 10_000 })
  await expect(sourceRow(page, 'www3-nhk-or-jp')).toHaveAttribute('data-state', 'ok')

  // A website the reading has is not asked for at all: Reflow on it opens its source.
  await chooseMode(page, 'page')
  await browse(page, 'https://www3.nhk.or.jp/news/html/20261126/k2.html')
  await chooseMenu(page, 'Reflow')
  await expect(page.getByTestId('ab-source-sheet')).toHaveAccessibleName('NHK 新闻')
  expect(await asks(page)).toEqual([])
})

test('a request that cannot be sent says so and goes out when the owner tries again; the owner can stop waiting', async ({ page }) => {
  await openApp(page)
  await recordAsks(page, false)
  await browse(page, 'https://blog.example.net/')
  await chooseMenu(page, 'Reflow')
  await page.getByTestId('ab-reflow-choice-add').tap()
  await page.getByTestId('ab-add-confirm').tap()
  // With no source yet, what is being added shows with the ways to start.
  await expect(page.getByTestId('ab-site-start')).toBeVisible()
  const add = page.getByTestId('ab-site-add')
  await expect(add).toHaveAttribute('data-state', 'unsent')
  await expect(page.getByTestId('ab-site-notice')).toHaveAttribute('data-kind', 'add_unsent')
  await page.getByTestId('ab-site-notice-dismiss').tap()
  await recordAsks(page)
  await page.getByTestId('ab-site-add-retry').tap()
  await expect(add).toHaveAttribute('data-state', 'asked')
  expect(await asks(page)).toEqual(['Please add this website as a reading source.\nURL: https://blog.example.net/\nTitle: blog.example.net'])
  await page.getByTestId('ab-site-add-remove').tap()
  await expect(add).toHaveCount(0)
})

test('bookmarks are imported from a file of the Zone: one entry per website, none ticked, added one at a time', async ({ page }, testInfo) => {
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
  // There are sources already: "Add a website" offers the recommended ones and the same three ways.
  await page.getByTestId('ab-source-add').tap()
  const start = page.getByTestId('ab-start-sheet')
  await expect(start).toBeVisible()
  await expect(start.locator(`[data-testid="ab-recommended-source"][data-source="${YAHOO}"]`)).toHaveAttribute('data-taken', 'added')
  await page.getByTestId('ab-start-bookmarks').tap()
  await pickZone(selectDialog(page), '/home/Documents/bookmarks.html')

  const sheet = page.getByTestId('ab-bookmarks-sheet')
  const rows = sheet.getByTestId('ab-bookmark')
  await expect(rows).toHaveCount(4)
  expect(await rows.evaluateAll((items) => items.map((item) => item.getAttribute('data-host')))).toEqual(['www3.nhk.or.jp', 'news.yahoo.co.jp', 'www.itmedia.co.jp', 'arstechnica.com'])
  expect(await rows.evaluateAll((items) => items.map((item) => item.getAttribute('aria-checked')))).toEqual(['false', 'false', 'false', 'false'])
  // What the reading has cannot be added again; several bookmarks of one website are one entry.
  await expect(rows.nth(1)).toBeDisabled()
  await expect(rows.nth(1)).toContainText('Already in your reading')
  await expect(rows.nth(2)).toContainText('Bookmarks: 2')
  await expect(rows.nth(0)).toContainText('NHK ニュース')
  await expect(page.getByTestId('ab-bookmarks-add')).toBeDisabled()
  await rows.nth(0).tap()
  await rows.nth(2).tap()
  await expect(page.getByTestId('ab-bookmarks-add')).toHaveText('Add selected: 2')
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'bookmarks')
  await page.getByTestId('ab-bookmarks-add').tap()
  await expect(sheet).toHaveCount(0)
  await expect(start).toHaveCount(0)

  // One request at a time: the first is asked, the second waits for its turn.
  const adds = page.getByTestId('ab-site-add')
  await expect(adds).toHaveCount(2)
  await expect(adds.nth(0)).toHaveAttribute('data-state', 'asked')
  await expect(adds.nth(1)).toHaveAttribute('data-state', 'queued')
  await expect(adds.nth(1)).toContainText('www.itmedia.co.jp waits for its turn')
  expect(await asks(page)).toEqual(['Please add this website as a reading source.\nURL: https://www3.nhk.or.jp/news/\nTitle: NHK ニュース'])
  await shot(page, testInfo, 'home-add-queue')

  // The first one is being prepared: the second still waits. Once the first is past that (here: it failed), the second goes out.
  const spider = await spiderNow(page)
  const nhk: Source = { ...spider.sources[0], id: 'www3-nhk-or-jp', title: 'NHK', home_url: 'https://www3.nhk.or.jp/news/', match: [{ host: 'www3.nhk.or.jp' }], state: 'preparing', note: null }
  spider.sources.push(nhk)
  await put(page, SPIDER_KEY, spider)
  await expect(adds.nth(0)).toHaveAttribute('data-state', 'preparing', { timeout: 10_000 })
  await expect(adds.nth(1)).toHaveAttribute('data-state', 'queued')
  expect(await asks(page)).toHaveLength(1)
  nhk.state = 'failed'
  nhk.note = 'the site refuses automated requests'
  await put(page, SPIDER_KEY, spider)
  await expect(sourceRow(page, 'www3-nhk-or-jp')).toContainText('Could not be added: the site refuses automated requests', { timeout: 10_000 })
  await expect.poll(async () => (await asks(page))[1]).toBe('Please add this website as a reading source.\nURL: https://www.itmedia.co.jp/\nTitle: www.itmedia.co.jp')
  await expect(adds).toHaveCount(1)
  await expect(adds.nth(0)).toHaveAttribute('data-key', 'www-itmedia-co-jp')
  await expect(adds.nth(0)).toHaveAttribute('data-state', 'asked')
})

test('an upgrade request is answered from its link: "Upgrade" asks the Agent in the fixed format and records it, "Not now" only records it', async ({ page }, testInfo) => {
  await seed(page, {
    spider: spiderObjects((spider) => {
      spider.upgrades.push({ id: 'translate-model', title: '翻译模型要换', summary: '现在的翻译模型下月停用，建议换成同一家的新版本。', file: 'upgrades/2026-11-25-translate-model.md', goal_id: GOAL, opened_at: 1764003000000, state: 'open' })
    }),
  })
  // The notification's link: home, with the request open.
  await openApp(page, `&agent_browser=${AGENT}&mode=home&upgrade=hn-comments-layout`)
  expect(new URL(page.url()).search).toBe('?scenario=normal')
  const sheet = page.getByTestId('ab-upgrade-sheet')
  await expect(sheet).toBeVisible()
  await expect(sheet).toContainText('Hacker News')
  await expect(sheet).toContainText('Hacker News 的评论页改版了')
  await expect(sheet).toContainText('评论改成按需加载，现在只能取到前 3 条。要改成用浏览器取，或者不再收评论。')
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'upgrade-sheet')
  expect(await rpc(page, 'browser.ensure')).toEqual([])

  const before = Date.now()
  await page.getByTestId('ab-upgrade-accept').tap()
  await expect(sheet).toHaveCount(0)
  expect(await asks(page)).toEqual([[
    'Please go ahead with this upgrade of my reading site.',
    'Upgrade: hn-comments-layout',
    'File: upgrades/2026-11-24-hn-comments-layout.md',
    `Goal: ${GOAL}`,
  ].join('\n')])
  let spider = await spiderNow(page)
  const accepted = spider.upgrades.find((upgrade) => upgrade.id === 'hn-comments-layout')!
  expect(accepted.state).toBe('accepted')
  expect(accepted.decided_at).toBeGreaterThanOrEqual(before)
  // The rest of the file is as it was.
  expect(spider.sources).toHaveLength(3)
  expect(spider.schema).toBe('buckyos.spider/1')
  expect(spider.gardens).toEqual({})
  expect(spider.updated_by).toBe('did:bns:alice')
  // The source is no longer waiting for the owner.
  await expect(sourceRow(page, HN)).not.toHaveAttribute('data-state', 'needs_upgrade')

  // A request about no single source shows over the sources; "Not now" writes nothing to the Agent.
  const note = page.getByTestId('ab-home-reading').getByTestId('ab-site-upgrade')
  await expect(note).toHaveAttribute('data-upgrade', 'translate-model')
  await expect(note).toContainText('翻译模型要换')
  await shot(page, testInfo, 'home-upgrade-note')
  await note.getByTestId('ab-site-upgrade-open').tap()
  await page.getByTestId('ab-upgrade-dismiss').tap()
  await expect(sheet).toHaveCount(0)
  await expect(note).toHaveCount(0)
  spider = await spiderNow(page)
  expect(spider.upgrades.map((upgrade) => upgrade.state)).toEqual(['accepted', 'dismissed'])
  expect(await asks(page)).toHaveLength(1)
})

test('an answer is written into spider.json as it is now: what the Agent wrote meanwhile is kept', async ({ page }) => {
  await seed(page, { spider: spiderObjects() })
  await openApp(page, `&agent_browser=${AGENT}&upgrade=hn-comments-layout`)
  await expect(page.getByTestId('ab-upgrade-sheet')).toBeVisible()
  // The Goal changed a parameter after the App read the file.
  const spider = await spiderNow(page)
  spider.topics = ['国际', '科技']
  await put(page, SPIDER_KEY, spider)
  await page.getByTestId('ab-upgrade-dismiss').tap()
  await expect(page.getByTestId('ab-upgrade-sheet')).toHaveCount(0)
  const now = await spiderNow(page)
  expect(now.topics).toEqual(['国际', '科技'])
  expect(now.upgrades[0].state).toBe('dismissed')
})

test('a link opens home where it says: the source of an address, or the original page', async ({ page }) => {
  await seed(page, { spider: spiderObjects() })
  await openApp(page, `&agent_browser=${AGENT}&url=${encodeURIComponent('https://news.yahoo.co.jp/articles/0a1b2c3d4e5f')}`)
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-mode', 'home')
  await expect(page.getByTestId('ab-source-sheet')).toHaveAccessibleName('雅虎日本')
  expect(await rpc(page, 'browser.ensure')).toEqual([])

  // A sign-in page a notification links to: original page mode on that address.
  await openApp(page, `&agent_browser=${AGENT}&mode=page&url=${encodeURIComponent('https://www.nikkei.com/login')}`)
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-mode', 'page')
  await expect(addressInput(page)).toHaveValue('www.nikkei.com/login')
})

test('home follows the language', async ({ page }) => {
  await page.addInitScript(() => window.localStorage.setItem('buckyos.prototype.locale.v1', 'zh-CN'))
  await seed(page, { homestation: HOMESTATION })
  await openApp(page)
  await expect(page.getByTestId('mobile-header-subtitle')).toHaveText('首页')
  await page.getByTestId('mobile-header-title-button').tap()
  await expect(page.getByRole('menuitem')).toHaveText(['首页', '原始页面', '对话'])
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('ab-home-sources').getByRole('heading', { level: 2 })).toHaveText('来源')
  await expect(page.getByTestId('ab-site-start')).toContainText('文章进你的 HomeStation')
  await expect(page.getByTestId('ab-recommended').getByRole('heading')).toHaveText('推荐的来源')
  await expect(page.locator(`[data-testid="ab-recommended-source"][data-source="${HN}"]`)).toContainText(preset(HN, 'zh-CN').topic)
  await expect(page.getByTestId('ab-start-points').getByRole('button')).toHaveText([/导入书签/, /打开网站/, /告诉 CodeAssistant/])
  await expect(page.getByTestId('ab-homestation-sources').getByRole('heading')).toHaveText('HomeStation 抓取')
  await expect(page.getByTestId('ab-home-gardens').getByRole('heading', { level: 2 })).toHaveText('花园')
  await expect(page.getByTestId('ab-garden-new')).toHaveText('新建秘密花园')
  await expect(page.getByTestId('ab-give-task')).toHaveText('交代任务')
})

test.describe('in a window', () => {
  test.use({ viewport: { width: 1280, height: 860 }, hasTouch: false, isMobile: false })

  const LINK = `/?agent_browser=${AGENT}&mode=home&upgrade=hn-comments-layout`

  test('the App’s own page (a browser tab, the BuckyOS client) opens where its address says', async ({ page }) => {
    await seed(page, { spider: spiderObjects() })
    await page.goto(`/app/agent-browser?agent=${AGENT}&mode=home&upgrade=hn-comments-layout`)
    await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-agent', AGENT)
    await expect(page.getByTestId('ab-upgrade-sheet')).toContainText('Hacker News 的评论页改版了')
    await page.goto(`/app/agent-browser?agent=${AGENT}&mode=page&url=${encodeURIComponent('https://www.nikkei.com/login')}`)
    await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-mode', 'page')
    await expect(page.getByTestId('ab-address-input')).toHaveValue('www.nikkei.com/login')
  })

  test('a notification’s link to the App opens the App’s page from MessageHub’s own page, not the Desktop in its place', async ({ page }) => {
    await page.context().addInitScript((given) => { (window as unknown as MockWindow).__agentBrowserMockSeed = given }, { spider: spiderObjects() })
    const session = `/messagehub?entityId=${encodeURIComponent('did:web:zone.buckyos.mock')}&sessionId=${encodeURIComponent('sysnotify:app')}`
    await page.goto(session)
    await expect(page.getByTestId('conversation-history')).toBeVisible()
    // The Goal's notification carries the Desktop link of the upgrade request (TODO §4.4).
    await page.evaluate((link) => {
      type Notify = { view: { source: { link?: string } } }
      const backend = (window as unknown as { __messageHubMockNotify: { record(id: string): [Record<string, Notify>, Notify]; save(state: Record<string, Notify>, id: string): void } }).__messageHubMockNotify
      const [state, notify] = backend.record('nt-app-backup')
      notify.view.source.link = link
      backend.save(state, 'nt-app-backup')
    }, LINK)
    await page.goto(session)
    const link = page.locator('[data-testid="notify-card"][data-notify-id="nt-app-backup"]').getByTestId('notify-link')
    await expect(link).toHaveAttribute('href', LINK)
    const opening = page.waitForEvent('popup')
    await link.click()
    const tab = await opening
    await expect(tab.getByTestId('agent-browser')).toHaveAttribute('data-agent', AGENT)
    expect(new URL(tab.url()).pathname).toBe('/app/agent-browser')
    await expect(tab.getByTestId('ab-upgrade-sheet')).toBeVisible()
    // MessageHub's page stayed where it was.
    expect(new URL(page.url()).pathname).toBe('/messagehub')
  })
})
