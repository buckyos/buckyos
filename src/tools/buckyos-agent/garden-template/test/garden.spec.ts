import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { expect, test, type Page, type Request } from '@playwright/test'

const PORT = Number(process.env.GARDEN_TEST_PORT)
const ROOT = process.env.GARDEN_TEST_ROOT!
const CASES = { base: 0, states: 1, empty: 2, big: 3 } as const
type Case = keyof typeof CASES | `own${number}`
const shots = resolve(__dirname, 'screenshots')
const sample = (path: string) => JSON.parse(readFileSync(resolve(__dirname, 'data/base', path), 'utf8'))
const gardenOf = (name: string) => JSON.parse(readFileSync(resolve(__dirname, 'gardens', `${name}.json`), 'utf8'))

/** 30 minutes after the shared feed was last checked. */
const NOW = 1764003600000
const YAHOO = 'news-yahoo-co-jp'
const CHIPS = '7eec8758d56a244a'
const SNOW = '81c5e462be246971'
const MARKUP = '8064031d77568dc9'
const STORY = 'e-20261124-chip-export'
const CHIPS_TITLE = '半导体出口新规下月生效，日本设备厂商受影响'
const SNOW_TITLE = '东京都心今冬首次降雪，交通部分延误'
const CHIPS_URL = 'https://news.yahoo.co.jp/articles/0a1b2c3d4e5f60718293a4b5c6d7e8f901234567'
/** The read API of the test garden, under the host of the page or the Zone's. */
const API = '/home/alice/garden/garden-news.alice.bns.did%40alice/'

const portOf = (name: Case) => PORT + (name.startsWith('own') ? 3 + Number(name.slice(3)) : CASES[name as keyof typeof CASES])
const origin = (name: Case = 'base') => `http://127.0.0.1:${portOf(name)}`
const at = (name: Case = 'base', route = '') => `${origin(name)}/${route ? `?${route}` : ''}`
const rowTitles = (page: Page) => page.locator('.row h3')
const scrollY = (page: Page) => page.evaluate(() => window.scrollY)
const setVisibility = (page: Page, state: 'hidden' | 'visible') => page.evaluate((value) => {
  Object.defineProperty(document, 'visibilityState', { value, configurable: true })
  document.dispatchEvent(new Event('visibilitychange'))
}, state)

/** Changes fields of garden.json as the preview serves it (it keeps the user, the App and `home`). */
async function garden(page: Page, patch: Record<string, unknown>) {
  await page.route('**/garden.json', async (route) => {
    const response = await route.fetch()
    await route.fulfill({ response, json: { ...(await response.json()), ...patch } })
  })
}

/** Answers a path of the read API with this value, or 404 for null. */
async function answer(page: Page, path: string, value: unknown) {
  await page.route(`**/garden/*/${path}`, (route) =>
    value === null ? route.fulfill({ status: 404, body: 'not found' }) : route.fulfill({ json: value, headers: { 'cache-control': 'no-cache' } }))
}

const OTHER = { kind: 'account', user_id: 'bob', did: 'did:bns:bob', user_type: 'user', show_name: 'bob', zone_host: 'x', restricted: false, password_set: true }

/** Who opens the garden: its owner (what the preview answers), another account of the Zone, or nobody. */
async function viewer(page: Page, who: 'anonymous' | 'other') {
  await page.route('**/sso_refresh', (route) => who === 'anonymous'
    ? route.fulfill({ status: 401, body: 'no session' })
    : route.fulfill({ json: { session_token: 'token-of-bob', identity: OTHER } }))
}

interface Sent { request: Request; url: string; method: string; auth: string | undefined }
/** Every request the page makes, as it makes it. */
function requests(page: Page) {
  const sent: Sent[] = []
  page.on('request', (request) => sent.push({ request, url: request.url(), method: request.method(), auth: request.headers().authorization }))
  return sent
}
type Record5 = { article: string; source: string; opened_at: number; dwell_ms: number; max_scroll: number }
/** A preview of its own starts with no reports (a test run again finds what its last run left). */
const fresh = (name: Case) => rmSync(resolve(ROOT, name, 'data', '_read'), { recursive: true, force: true })
/** The reading reports a preview of its own took, in the order they came (serve.ts writes them as the Zone would). */
function received(name: Case): Record5[][] {
  const dir = resolve(ROOT, name, 'data', '_read')
  if (!existsSync(dir)) return []
  return readdirSync(dir).sort().flatMap((day) => readdirSync(resolve(dir, day)).sort().map((file) => JSON.parse(readFileSync(resolve(dir, day, file), 'utf8'))))
}
/** What sources.json said about recording this visitor's reading. */
async function readingSaid(sent: Sent[]) {
  const listed = sent.find((one) => one.url.endsWith(`${API}sources.json`))
  return (await (await listed!.request.response())!.json()).reading
}
const reportsIn = (sent: Sent[]) => sent.filter((one) => one.method === 'POST' && one.url.endsWith(`${API}_read`))

function item(id: string, title: string, when: number, extra: Record<string, unknown> = {}) {
  return { id, type: 'article', act: 'added', object_id: `cyfeed:${'0'.repeat(64)}`, url: `https://example.com/${id}`, title, summary: '', image: null, tags: [], published_at: when, fetched_at: when, rev: 1, ...extra }
}

function feed(source: string, items: unknown[]) {
  return { ...sample(`_data/feed/${YAHOO}.json`), source, status: { state: 'ok', checked_at: 1764001800000, published_at: 1764001800000, error: null, pending: null, login_url: null }, items }
}

const events = (articles: unknown[]) => {
  const told = sample('events.json')
  told.events[0].articles.push(...articles)
  return told
}
const SNOW_PART = { id: SNOW, adds: '第二篇报道', title: SNOW_TITLE, source: YAHOO, at: 1763996400000 }

test.describe('home', () => {
  test('shows the columns in order, the latest items, the sync time and a line for every source that is not ok', async ({ page }) => {
    await page.clock.setFixedTime(NOW)
    await page.goto(at())
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('我的阅读')
    await expect(page).toHaveTitle('我的阅读')
    await expect(page.locator('html')).toHaveAttribute('lang', 'zh-CN')
    await expect(page.locator('.sec-h')).toHaveText(['日本', '科技', '日经'])
    // the third item of the feed is tagged with the one topic the garden hides
    await expect(rowTitles(page)).toHaveText([CHIPS_TITLE, SNOW_TITLE])
    await expect(page.locator('.row .meta').first()).toHaveText('雅虎日本 · 1小时前 · 科技 · 经济')
    await expect(page.locator('.mast .meta')).toContainText('30分钟前同步')
    await expect(page.locator('.note')).toHaveText([
      /雅虎日本\s*2 篇待发布 · 今日翻译额度已用完/,
      /Hacker News\s*需要升级/,
      /日经\s*接入没成功/,
    ])
    const thumb = page.locator('img.thumb')
    await expect(thumb).toHaveCount(1)
    await expect(thumb).toHaveAttribute('loading', 'lazy')
    await expect(thumb).toHaveAttribute('src', /^blob:/)
    expect(await thumb.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(480)
    await expect(page.locator('.row.read')).toHaveCount(0)

    // what was opened on this device is told apart
    await rowTitles(page).first().locator('a').tap()
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(CHIPS_TITLE)
    await page.getByRole('button', { name: '返回' }).tap()
    await expect(page.locator('.row.read h3')).toHaveText([CHIPS_TITLE])
  })

  test('follows per_column, hide_topics and collapsed', async ({ page }) => {
    const base = gardenOf('base')
    await garden(page, { params: { home_order: 'time', per_column: 1, hide_topics: [], collapsed: ['tech'] }, columns: [base.columns[0], { ...base.columns[1], sources: [YAHOO] }] })
    await page.goto(at())
    const first = page.locator('.sec').nth(0)
    await expect(first.locator('.row h3')).toHaveText([CHIPS_TITLE])
    const folded = page.locator('.sec').nth(1)
    await expect(folded.getByRole('button', { name: '科技' })).toHaveAttribute('aria-expanded', 'false')
    await expect(folded.locator('.row')).toHaveCount(0)
    await folded.getByRole('button', { name: '科技' }).tap()
    await expect(folded.locator('.row')).toHaveCount(1)

    await page.unroute('**/garden.json')
    await garden(page, { params: { per_column: 100, hide_topics: [], collapsed: [] } })
    await page.reload()
    await expect(page.locator('.sec').nth(0).locator('.row')).toHaveCount(3)
  })

  test('a collapsed column does not fetch its feeds until it is opened', async ({ page }) => {
    const sent = requests(page)
    await garden(page, { params: { ...gardenOf('base').params, collapsed: ['jp'] } })
    await page.goto(at())
    await expect(page.locator('.sec-h')).toHaveText(['日本', '科技', '日经'])
    await expect(page.locator('.note')).toHaveCount(2)
    await page.waitForLoadState('networkidle')
    expect(sent.filter((one) => one.url.endsWith(`/feed/${YAHOO}.json`))).toHaveLength(0)
    await page.getByRole('button', { name: '日本' }).tap()
    await expect(page.locator('.row')).toHaveCount(2)
  })

  test('merges a column by time, by source, and by story', async ({ page }) => {
    const all = { id: 'all', title: '全部', sources: [YAHOO, 'news-ycombinator-com'] }
    const params = { home_order: 'time', per_column: 20, hide_topics: ['体育'], collapsed: [] }
    let patch: Record<string, unknown> = { columns: [all], params }
    await page.route('**/garden.json', async (route) => {
      const response = await route.fetch()
      await route.fulfill({ response, json: { ...(await response.json()), ...patch } })
    })
    await answer(page, 'events.json', events([SNOW_PART]))
    await answer(page, 'feed/news-ycombinator-com.json', feed('news-ycombinator-com', [item('aaaaaaaaaaaaaaa1', 'Between the two', 1763998000000), item('aaaaaaaaaaaaaaa2', 'Oldest', 1763990000000)]))
    await page.goto(at())
    await expect(rowTitles(page)).toHaveText([CHIPS_TITLE, 'Between the two', SNOW_TITLE, 'Oldest'])
    await expect(page.locator('.row .meta').nth(1)).toContainText('Hacker News')

    patch = { columns: [all], params: { ...params, home_order: 'source' } }
    await page.reload()
    await expect(page.locator('.sec .group, .sec .row h3')).toHaveText(['雅虎日本', CHIPS_TITLE, SNOW_TITLE, 'Hacker News', 'Between the two', 'Oldest'])

    patch = { columns: [all], params: { ...params, home_order: 'events' } }
    await page.reload()
    // the two reports of one story stand together, with the story under them
    await expect(page.locator('.sec .row h3, .sec .thread b')).toHaveText([CHIPS_TITLE, SNOW_TITLE, '半导体设备出口新规', 'Between the two', 'Oldest'])
  })

  test('a story that got something new sits under the article read last about it', async ({ page }) => {
    const sent = requests(page)
    await answer(page, 'events.json', events([SNOW_PART]))
    await page.clock.setFixedTime(1764001000000)
    await page.goto(at('base', `a=${CHIPS}`))
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(CHIPS_TITLE)
    await page.clock.setFixedTime(NOW)
    await page.goto(at())
    const block = page.locator('.sec').first()
    await expect(block.locator('.sec-h')).toHaveText('后续')
    await expect(block.locator('.row h3')).toHaveText([CHIPS_TITLE])
    await expect(block.locator('.row + .thread')).toContainText('半导体设备出口新规')
    await expect(block.locator('.thread .adds')).toHaveText('第二篇报道')
    const articles = sent.length
    await block.locator('.thread').tap()
    await expect(page).toHaveURL(at('base', `e=${STORY}`))
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('半导体设备出口新规')
    // the story page is drawn from events.json alone
    expect(sent.slice(articles).filter((one) => one.url.includes('/a/'))).toEqual([])
    await page.getByRole('button', { name: '返回' }).tap()
    // having looked at the story, it is not announced again
    await expect(page.locator('.row')).toHaveCount(2)
    await expect(page.locator('.thread')).toHaveCount(0)
  })

  test('an empty garden is calm: its owner is told where sources come from, a visitor is not', async ({ page }) => {
    await page.goto(at('empty'))
    await expect(page.locator('.empty h2')).toHaveText('这里还没有内容')
    await expect(page.locator('.empty')).toContainText('在 BuckyOS 的 Agent 浏览器里添加来源。')
    await expect(page.getByRole('button')).toHaveCount(0)

    await viewer(page, 'anonymous')
    await page.reload()
    await expect(page.locator('.empty h2')).toHaveText('这里还没有内容')
    await expect(page.locator('.empty p')).toHaveCount(0)
  })

  test('sources without articles yet show what is going on', async ({ page }) => {
    await answer(page, 'sources.json', { schema: 'buckyos.garden.sources/1', title: '', language: 'zh-CN', updated_at: 0, sources: [{ id: YAHOO, title: '雅虎日本', home_url: 'https://news.yahoo.co.jp/', lang: 'ja', kind: 'news', state: 'preparing', checked_at: null }] })
    await answer(page, `feed/${YAHOO}.json`, null)
    await page.goto(at('empty'))
    await expect(page.locator('.empty')).toContainText('来源正在接入，第一批文章很快就到。')
    await expect(page.locator('.note')).toHaveText([/雅虎日本\s*正在接入/])
    await expect(page.locator('.none')).toHaveCount(0)
  })

  test('a garden that has not been given its sources looks empty', async ({ page }) => {
    await answer(page, 'sources.json', null)
    await page.goto(at())
    await expect(page.locator('.empty h2')).toHaveText('这里还没有内容')
  })

  test('a garden.json that cannot be read', async ({ page }) => {
    await page.route('**/garden.json', (route) => route.fulfill({ status: 404, body: 'not found' }))
    await page.goto(at())
    await expect(page.locator('#boot')).toHaveText('This page could not be loaded. Reload to try again.')
  })
})

test.describe('source page', () => {
  test('lists every item with the status of the source', async ({ page }) => {
    await page.clock.setFixedTime(NOW)
    await page.goto(at('base', `s=${YAHOO}`))
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('雅虎日本')
    await expect(page).toHaveTitle('雅虎日本 · 我的阅读')
    await expect(page.locator('.row')).toHaveCount(3)
    await expect(page.locator('.note')).toHaveText(['正常 · 上次同步：30分钟前', '2 篇待发布 · 今日翻译额度已用完'])
    await expect(page.locator('.head a')).toHaveAttribute('href', 'https://news.yahoo.co.jp/')
  })

  test('a source that needs an upgrade and has no feed yet', async ({ page }) => {
    await page.goto(at('base', 's=news-ycombinator-com'))
    await expect(page.locator('.note')).toHaveText(['需要升级 · 还没有同步过'])
    await expect(page.locator('.note .dot')).toHaveClass('dot info')
    await expect(page.locator('.none')).toHaveText('还没有文章。')
  })

  test('an unknown source', async ({ page }) => {
    await page.goto(at('base', 's=nowhere'))
    await expect(page.locator('.empty')).toContainText('没有这个来源。')
    await page.getByRole('link', { name: '我的阅读' }).last().tap()
    await expect(page).toHaveURL(at())
  })
})

test.describe('every display state of a source', () => {
  const HOME: [string, RegExp][] = [
    ['Paused Daily', /Paused$/],
    ['Upgrade Times', /Needs an upgrade$/],
    ['Preparing Post', /Being set up$/],
    ['Setup Failed News', /Could not be set up$/],
    ['No Feed Yet', /Being set up$/],
    ['Login Journal', /Sign-in needed$/],
    ['Broken Herald', /The site changed, waiting for a fix$/],
    ['Budget Weekly', /2 waiting to be published · today’s translation budget is used up$/],
    ['Model Review', /2 waiting to be published · no translation model is available$/],
    ['Retry Courier', /2 waiting to be published · the translation did not work, it is tried again at the next sync$/],
    ['Slow Gazette', /2 waiting to be published · the last sync ran out of time$/],
    ['Images Tribune', /2 waiting to be published · their images are still being fetched$/],
    ['Other Reason', /2 waiting to be published · a reason this template does not know$/],
  ]
  const PAGES: [string, string, RegExp][] = [
    ['fine', 'good', /^Up to date · Last synced /],
    ['paused', '', /^Paused · Last synced /],
    ['upgrade', 'info', /^Needs an upgrade · Last synced /],
    ['preparing', '', /^Being set up · Not synced yet$/],
    ['setup-failed', 'bad', /^Could not be set up · Last synced /],
    ['no-feed', '', /^Being set up · Not synced yet$/],
    ['login', 'warn', /^Sign-in needed · Last synced /],
    ['broken', 'bad', /^The site changed, waiting for a fix · Last synced /],
    ['flaky', 'good', /^Up to date · Last synced /],
  ]

  test('on the home', async ({ page }) => {
    await page.goto(at('states'))
    await expect(page.locator('html')).toHaveAttribute('lang', 'en')
    const notes = page.locator('.note')
    await expect(notes).toHaveCount(HOME.length)
    for (const [title, text] of HOME) await expect(notes.filter({ has: page.getByText(title, { exact: true }) })).toHaveText(text)
    // per_column is 3
    await expect(page.locator('.row')).toHaveCount(3)
  })

  for (const [id, tone, text] of PAGES) {
    test(`on the page of "${id}"`, async ({ page }) => {
      await page.goto(at('states', `s=${id}`))
      const note = page.locator('.note').first()
      await expect(note).toHaveText(text)
      await expect(note.locator('.dot')).toHaveClass(tone ? `dot ${tone}` : /^dot\s*$/)
      if (id === 'flaky') await expect(page.locator('.detail')).toHaveText('connection reset')
    })
  }
})

test.describe('article page', () => {
  test('shows the translation, the pictures, the table, the comments and the links', async ({ page }) => {
    await page.clock.setFixedTime(NOW)
    await page.goto(at('base', `a=${CHIPS}`))
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(CHIPS_TITLE)
    await expect(page).toHaveTitle(`${CHIPS_TITLE} · 我的阅读`)
    await expect(page.locator('.head .meta').first()).toHaveText('科技 · 经济')
    await expect(page.locator('.head h1 + .meta')).toHaveText('共同通信 · 2025年11月25日 01:00 · 31分钟前更正')
    await expect(page.locator('.lead')).toHaveText('政府公布了先进制程设备的出口许可细则，多家设备厂商表示正在评估订单。')
    await expect(page.locator('.body > p').first()).toHaveText('政府25日公布了先进半导体制造设备出口许可的细则。')
    await expect(page.locator('.body h2')).toHaveText('涉及的设备')
    await expect(page.locator('.body h3')).toHaveText('今后的日程')
    await expect(page.locator('.body li')).toHaveText(['光刻设备', '刻蚀设备'])
    await expect(page.locator('.body blockquote')).toContainText('正在仔细评估对订单的影响')
    await expect(page.locator('.body pre')).toHaveText('HS 8486.20')
    await expect(page.locator('.body th')).toHaveText(['年度', '出口额'])
    await expect(page.locator('.body td')).toHaveText(['2025', '4.1 万亿日元', '2026', '4.6 万亿日元'])

    const images = page.locator('.body img')
    await expect(images).toHaveCount(2)
    for (const [i, [w, h]] of [[1280, 720], [960, 540]].entries()) {
      await images.nth(i).scrollIntoViewIfNeeded()
      await expect(images.nth(i)).toHaveAttribute('loading', 'lazy')
      await expect(images.nth(i)).toHaveAttribute('src', /^blob:/)
      await expect(images.nth(i)).toHaveAttribute('width', String(w))
      await expect(images.nth(i)).toHaveAttribute('height', String(h))
      await expect.poll(() => images.nth(i).evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth)).toBe(480)
      const box = (await images.nth(i).boundingBox())!
      expect(box.width / box.height).toBeCloseTo(w / h, 1)
    }
    await expect(images.first()).toHaveAttribute('alt', '工厂里的光刻设备')
    await expect(page.locator('.body figcaption')).toHaveText(['工厂里的光刻设备', '出口额走势图', '记者会现场'])
    await expect(page.locator('.gone')).toHaveText('图片没有取到')

    await expect(page.locator('.cmt')).toHaveCount(2)
    await expect(page.locator('.cmt').first()).toContainText('tak***')
    await expect(page.locator('.cmt').first()).toContainText('比较在意设备厂商的股价。')
    await expect(page.locator('.foot a')).toHaveAttribute('href', CHIPS_URL)
  })

  test('a picture the API does not have becomes a placeholder', async ({ page }) => {
    const sent = requests(page)
    await page.goto(at('base', `a=${SNOW}`))
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(SNOW_TITLE)
    await expect(page.locator('figure .gone')).toHaveText('图片没有取到')
    await expect(page.locator('figcaption')).toHaveText('积雪的车站站台')
    await expect(page.locator('.body img')).toHaveCount(0)
    expect(sent.filter((one) => one.url.includes(`${API}img/`))).toHaveLength(1)

    // a list's picture that is not there leaves the row without one
    const missing = sample(`_data/feed/${YAHOO}.json`)
    missing.items[0].image = `img/${'e'.repeat(64)}.jpg`
    await answer(page, `feed/${YAHOO}.json`, missing)
    await page.goto(at('base', `s=${YAHOO}`))
    await expect(page.locator('.row')).toHaveCount(3)
    await expect(page.locator('img.thumb')).toHaveCount(0)
  })

  test('switches to the original and back, and remembers the choice for the session', async ({ page }) => {
    await page.goto(at('base', `a=${CHIPS}`))
    const title = page.getByRole('heading', { level: 1 })
    await expect(title).toHaveText(CHIPS_TITLE)
    await expect(title).toHaveAttribute('lang', 'zh-CN')
    await expect(page.getByRole('button', { name: '译文' })).toHaveAttribute('aria-pressed', 'true')

    await page.getByRole('button', { name: '原文' }).tap()
    await expect(title).toHaveText('半導体の輸出新ルール、来月施行へ 国内装置メーカーに影響')
    await expect(title).toHaveAttribute('lang', 'ja')
    await expect(page.locator('.body > p').first()).toHaveText('政府は25日、先端半導体製造装置の輸出許可に関する細則を公表した。')
    await expect(page.locator('.cmt').first()).toContainText('装置メーカーの株価が気になる。')
    await expect(page.locator('.body td').nth(1)).toHaveText('4.1兆円')
    // the summary was written with the translation: the original has none
    await expect(page.locator('.lead')).toHaveCount(0)

    await page.getByRole('link', { name: '関連：都心で初雪' }).tap()
    await expect(page).toHaveURL(at('base', `a=${SNOW}`))
    await expect(title).toHaveText('東京都心で今冬初の降雪、交通の一部に遅れ')
    await page.reload()
    await expect(title).toHaveText('東京都心で今冬初の降雪、交通の一部に遅れ')

    await page.getByRole('button', { name: '译文' }).tap()
    await expect(title).toHaveText(SNOW_TITLE)
  })

  test('a table wider than the page scrolls inside itself', async ({ page }) => {
    await page.goto(at('base', `a=${SNOW}`))
    // drawn again once its picture turned out to be missing
    await expect(page.locator('figure .gone')).toBeVisible()
    const table = page.locator('.scroll')
    await expect(table.locator('th')).toHaveCount(6)
    const sizes = await table.evaluate((el) => ({ inner: el.scrollWidth, outer: el.clientWidth, page: document.documentElement.scrollWidth, view: document.documentElement.clientWidth }))
    expect(sizes.inner).toBeGreaterThan(sizes.outer)
    expect(sizes.page).toBeLessThanOrEqual(sizes.view)
  })

  test('a link to a collected article stays in the garden; the original and any other link open a new tab', async ({ page, context }) => {
    await context.route(/^https:/, (route) => route.fulfill({ contentType: 'text/html', body: 'outside' }))
    await page.goto(at('base', `a=${CHIPS}`))
    await page.evaluate(() => { (window as unknown as { kept: boolean }).kept = true })
    const outside = page.getByRole('link', { name: '经济产业省的公告' })
    await expect(outside).toHaveAttribute('target', '_blank')
    await expect(outside).toHaveAttribute('rel', 'noopener noreferrer')
    const [tab] = await Promise.all([context.waitForEvent('page'), outside.tap()])
    await expect(tab).toHaveURL('https://www.meti.go.jp/press/2026/11/20261125001.html')
    await tab.close()
    const [original] = await Promise.all([context.waitForEvent('page'), page.locator('.foot a').tap()])
    await expect(original).toHaveURL(CHIPS_URL)
    await original.close()
    const [again] = await Promise.all([context.waitForEvent('page'), page.locator('.bar .tool').last().tap()])
    await expect(again).toHaveURL(CHIPS_URL)
    await again.close()
    await expect(page).toHaveURL(at('base', `a=${CHIPS}`))

    await page.getByRole('link', { name: '相关：市中心初雪' }).tap()
    await expect(page).toHaveURL(at('base', `a=${SNOW}`))
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(SNOW_TITLE)
    expect(await page.evaluate(() => (window as unknown as { kept?: boolean }).kept)).toBe(true)
    await page.goBack()
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(CHIPS_TITLE)
  })

  test('shows what else belongs to the story', async ({ page }) => {
    await answer(page, 'events.json', events([SNOW_PART]))
    await page.goto(at('base', `a=${CHIPS}`))
    const more = page.locator('.sec', { has: page.getByRole('heading', { name: '后续' }) })
    await expect(more.locator('.thread')).toContainText('半导体设备出口新规')
    await expect(more.locator('.line')).toHaveText(/^东京都心今冬首次降雪，交通部分延误\s*第二篇报道\s*雅虎日本$/)
    await more.locator('.line').tap()
    await expect(page).toHaveURL(at('base', `a=${SNOW}`))
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(SNOW_TITLE)
  })

  test('an article that is gone, and one that cannot be read right now', async ({ page }) => {
    await page.goto(at('base', 'a=0000000000000000'))
    await expect(page.locator('.empty')).toContainText('这篇文章已经不在了。')

    await page.route('**/garden/*/a/**', (route) => route.abort())
    await page.goto(at('base', `a=${CHIPS}`))
    await expect(page.locator('.empty')).toContainText('没能读到内容。')
    await page.unroute('**/garden/*/a/**')
    await page.getByRole('button', { name: '重试' }).tap()
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(CHIPS_TITLE)
  })
})

test('story page: the reports in time order with what each added', async ({ page }) => {
  const sent = requests(page)
  // an entry nobody filled in keeps its place and shows what it adds
  await answer(page, 'events.json', events([{ ...SNOW_PART, adds: '更早的一篇' }, { id: 'cccccccccccccccc', adds: '没有标题的一条' }]))
  await page.clock.setFixedTime(NOW)
  await page.goto(at('base', `e=${STORY}`))
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('半导体设备出口新规')
  await expect(page).toHaveTitle('半导体设备出口新规 · 我的阅读')
  await expect(page.locator('.lead')).toHaveText('政府收紧先进制程设备出口，细则下月生效，厂商评估影响。')
  const reports = page.locator('.steps .step')
  await expect(reports.locator('.step-t')).toHaveText([SNOW_TITLE, CHIPS_TITLE, '没有标题的一条'])
  await expect(reports.locator('.adds')).toHaveText(['更早的一篇', '公布了细则和生效日期'])
  await expect(reports.locator('.meta')).toHaveText(['雅虎日本 · 2025年11月25日 00:00', '雅虎日本 · 2025年11月25日 01:00', ''])
  // all of it comes from events.json: no article is fetched to draw the page
  await page.waitForLoadState('networkidle')
  expect(sent.filter((one) => one.url.includes(`${API}a/`))).toEqual([])
  await reports.locator('.step-t').nth(1).tap()
  await expect(page).toHaveURL(at('base', `a=${CHIPS}`))

  await page.goto(at('base', 'e=e-none'))
  await expect(page.locator('.empty')).toContainText('没有这件事。')
})

test('what comes from a website is text: markup in it never runs', async ({ page }) => {
  const outside: string[] = []
  page.on('dialog', () => { throw new Error('a dialog opened') })
  page.on('request', (request) => { if (!request.url().startsWith(origin()) && !request.url().startsWith('blob:')) outside.push(request.url()) })
  await page.goto(at('base', `s=${YAHOO}`))
  await expect(rowTitles(page).last()).toHaveText('<script>alert(1)</script> 标题里的标记只当文字显示')
  await expect(page.locator('.row-sum').last()).toHaveText('用来核对页面不把内容当 HTML 插入。<img src=x onerror=alert(2)>')
  await rowTitles(page).last().locator('a').tap()
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('<script>window.__xss = 1</script> 标题里的标记只当文字显示')
  await expect(page.locator('.body > p').first()).toHaveText('<img src=x onerror="window.__xss = 4"> 正文里的标记')
  await expect(page.locator('.body pre')).toHaveText('</pre><script>window.__xss = 5</script>')
  await expect(page.locator('.body td')).toHaveText('<td onclick="window.__xss = 8">cell</td>')
  await expect(page.locator('.cmt')).toContainText('<svg onload="window.__xss = 10">')
  // neither picture is one of the API: both are placeholders, and nothing is fetched from outside
  await expect(page.locator('.body img')).toHaveCount(0)
  await expect(page.locator('.gone')).toHaveCount(2)
  // only the http(s) link is a link
  const links = page.locator('.lines a')
  await expect(links).toHaveCount(1)
  await expect(links).toHaveText(/<u>https link<\/u>/)
  expect(new URL((await links.getAttribute('href'))!).protocol).toBe('https:')
  await expect(page.locator('#app').getByText('javascript link')).toHaveCount(0)
  await expect(page.locator('#app :is(script, svg:not(.icon), u, b[onmouseover], [onerror], [onclick], [onload], [onmouseover])')).toHaveCount(0)
  await page.getByRole('button', { name: '原文' }).tap()
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('<script>window.__xss = 1</script> タイトルのマークアップ')
  expect(await page.evaluate(() => (window as unknown as { __xss?: number }).__xss)).toBeUndefined()
  expect(outside).toEqual([])
})

test.describe('who reads', () => {
  const read = async (page: Page, ms: number) => {
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(CHIPS_TITLE)
    await page.waitForTimeout(ms)
  }

  test('the owner reads with the session the App host gives, and only the owner’s reading is reported', async ({ page }) => {
    fresh('own1')
    const sent = requests(page)
    await page.goto(at('own1', `a=${CHIPS}`))
    await read(page, 2100)
    await page.getByRole('button', { name: '返回' }).tap()
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('雅虎日本')
    await expect.poll(() => received('own1').length).toBe(1)
    expect(received('own1')[0]).toMatchObject([{ article: CHIPS, source: YAHOO }])
    const api = sent.filter((one) => one.url.includes(API))
    expect(api.length).toBeGreaterThan(3)
    expect(api.every((one) => /^Bearer preview-/.test(one.auth ?? ''))).toBe(true)
    expect(await readingSaid(sent)).toBe(true)
    const [report] = reportsIn(sent)
    expect(report.request.headers()['content-type']).toBe('application/json')
    expect((await report.request.response())?.status()).toBe(204)
  })

  test('a visitor without a session reads anonymously, and nothing is reported', async ({ page }) => {
    fresh('own2')
    const sent = requests(page)
    await viewer(page, 'anonymous')
    await page.goto(at('own2'))
    await expect(rowTitles(page)).toHaveText([CHIPS_TITLE, SNOW_TITLE])
    expect(await readingSaid(sent)).toBe(false)
    await rowTitles(page).first().locator('a').tap()
    await read(page, 2100)
    await page.getByRole('button', { name: '返回' }).tap()
    await page.goto('about:blank')
    await page.waitForTimeout(500)
    const api = sent.filter((one) => one.url.includes(API))
    expect(api.length).toBeGreaterThan(3)
    expect(api.filter((one) => one.auth)).toEqual([])
    expect(reportsIn(sent)).toEqual([])
    expect(received('own2')).toEqual([])
    // the visitor has no session to keep alive: /sso_refresh is asked once
    expect(sent.filter((one) => one.url.endsWith('/sso_refresh'))).toHaveLength(1)
  })

  test('another account of the Zone reads with its own session, and its reading is not reported', async ({ page }) => {
    fresh('own3')
    const sent = requests(page)
    await viewer(page, 'other')
    await page.goto(at('own3', `a=${CHIPS}`))
    await read(page, 2100)
    expect(await readingSaid(sent)).toBe(false)
    await page.getByRole('button', { name: '返回' }).tap()
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('雅虎日本')
    await page.goto('about:blank')
    await page.waitForTimeout(500)
    const api = sent.filter((one) => one.url.includes(API))
    expect(api.every((one) => one.auth === 'Bearer token-of-bob')).toBe(true)
    expect(reportsIn(sent)).toEqual([])
    expect(received('own3')).toEqual([])
  })

  test('with records off the owner’s reading is not reported', async ({ page }) => {
    const sent = requests(page)
    await page.route('**/garden/*/sources.json', async (route) => {
      const response = await route.fetch()
      await route.fulfill({ response, json: { ...(await response.json()), reading: false } })
    })
    await page.goto(at('base', `a=${CHIPS}`))
    await read(page, 2100)
    await page.getByRole('button', { name: '返回' }).tap()
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('雅虎日本')
    await page.waitForTimeout(500)
    expect(reportsIn(sent)).toEqual([])
  })

  test('on the Zone’s hosts the API is read on the App’s own origin', async ({ page }) => {
    const sent = requests(page)
    await garden(page, { home: null })
    const app = `http://garden-news.localhost:${PORT}`
    await page.goto(`${app}/?a=${CHIPS}`)
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(CHIPS_TITLE)
    const api = sent.filter((one) => one.url.includes(API))
    expect(api.map((one) => one.url)).toEqual(expect.arrayContaining([`${app}${API}sources.json`, `${app}${API}a/${CHIPS}.json`, `${app}${API}events.json`]))
    expect(api.every((one) => one.url.startsWith(`${app}${API}`) && /^Bearer preview-/.test(one.auth ?? ''))).toBe(true)
  })

  test('an API on another origin (`home`) is read across origins, and the reports go there too', async ({ page }) => {
    fresh('own4')
    const sent = requests(page)
    const port = portOf('own4')
    const zone = `http://localhost:${port}${API}`
    await garden(page, { home: zone })
    await page.goto(`http://garden-news.localhost:${port}/?a=${CHIPS}`)
    await read(page, 2100)
    await page.getByRole('button', { name: '返回' }).tap()
    await expect.poll(() => received('own4').length).toBe(1)
    // the one sent as the page goes away: without a route left, since Playwright's interception does not outlive the page
    await rowTitles(page).first().locator('a').tap()
    await page.unroute('**/garden.json')
    await read(page, 2100)
    await page.goto('about:blank')
    await expect.poll(() => received('own4').length).toBe(2)
    expect(received('own4').map(([record]) => record.article)).toEqual([CHIPS, CHIPS])
    const api = sent.filter((one) => one.url.includes(API))
    expect(api.map((one) => one.url)).toEqual(expect.arrayContaining([`${zone}sources.json`, `${zone}a/${CHIPS}.json`, `${zone}events.json`, `${zone}_read`]))
    expect(api.every((one) => one.url.startsWith(zone) && /^Bearer preview-/.test(one.auth ?? ''))).toBe(true)
  })
})

test.describe('reading records', () => {
  const read = async (page: Page, ms: number) => {
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(CHIPS_TITLE)
    await page.waitForTimeout(ms)
  }

  test('leaving an article reports the visible time and how far it was read', async ({ page }) => {
    fresh('own5')
    const started = Date.now()
    await page.goto(at('own5', `a=${CHIPS}`))
    await read(page, 2200)
    await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight))
    await page.waitForTimeout(200)
    await page.getByRole('link', { name: '相关：市中心初雪' }).tap()
    await expect.poll(() => received('own5').length).toBe(1)
    const [records] = received('own5')
    expect(records).toHaveLength(1)
    expect(Object.keys(records[0]).sort()).toEqual(['article', 'dwell_ms', 'max_scroll', 'opened_at', 'source'])
    const [record] = records
    expect(record).toMatchObject({ article: CHIPS, source: YAHOO, max_scroll: 100 })
    expect(record.opened_at).toBeGreaterThanOrEqual(started)
    expect(record.opened_at).toBeLessThanOrEqual(Date.now())
    expect(record.dwell_ms).toBeGreaterThanOrEqual(2200)
    expect(record.dwell_ms).toBeLessThan(6000)
  })

  test('a page that is unloaded reports too, with how far the article was on screen', async ({ page }) => {
    fresh('own6')
    await page.goto(at('own6', `a=${CHIPS}`))
    await read(page, 2100)
    await page.goto('about:blank')
    await expect.poll(() => received('own6').length).toBe(1)
    const [[record]] = received('own6')
    expect(record.max_scroll).toBeGreaterThan(5)
    expect(record.max_scroll).toBeLessThan(60)
  })

  test('time the page was hidden does not count, and a visit that goes on reports only what was added', async ({ page }) => {
    fresh('own7')
    await page.goto(at('own7', `a=${CHIPS}`))
    await read(page, 2100)
    await setVisibility(page, 'hidden')
    await expect.poll(() => received('own7').length).toBe(1)
    await page.waitForTimeout(1500)
    await setVisibility(page, 'visible')
    await page.waitForTimeout(600)
    await page.getByRole('button', { name: '返回' }).tap()
    await expect.poll(() => received('own7').length).toBe(2)
    const [[first], [second]] = received('own7')
    expect(second.opened_at).toBe(first.opened_at)
    expect(first.dwell_ms).toBeGreaterThanOrEqual(2100)
    expect(second.dwell_ms).toBeGreaterThanOrEqual(600)
    expect(second.dwell_ms).toBeLessThan(1400)
  })

  test('nothing is reported for a glance', async ({ page }) => {
    fresh('own8')
    const sent = requests(page)
    await page.goto(at('own8', `a=${CHIPS}`))
    await read(page, 500)
    await page.getByRole('button', { name: '返回' }).tap()
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('雅虎日本')
    await page.goto('about:blank')
    await page.waitForTimeout(500)
    expect(reportsIn(sent)).toEqual([])
    expect(received('own8')).toEqual([])
  })

  test('a record the API refuses does not disturb the page', async ({ page }) => {
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.route('**/_read', (route) => route.abort())
    await page.goto(at('base', `a=${CHIPS}`))
    await read(page, 2100)
    await page.getByRole('button', { name: '返回' }).tap()
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('雅虎日本')
    await expect(page.locator('.row')).toHaveCount(3)
    expect(errors).toEqual([])
  })
})

test.describe('weak network', () => {
  test('the first screen of ten sources with twenty items each is within 100 KB without the pictures', async ({ page }) => {
    const done: { url: string; bytes: number }[] = []
    page.on('requestfinished', async (request) => {
      if (request.url().startsWith('blob:')) return
      const sizes = await request.sizes()
      done.push({ url: request.url(), bytes: sizes.responseBodySize })
    })
    await page.goto(at('big'))
    await expect(rowTitles(page).first()).toBeVisible()
    await page.waitForLoadState('networkidle')
    const counted = done.filter((one) => !one.url.includes('/img/'))
    const total = counted.reduce((sum, one) => sum + one.bytes, 0)
    console.log(`first screen: ${total} bytes\n${counted.map((one) => `  ${String(one.bytes).padStart(6)}  ${new URL(one.url).pathname}`).join('\n')}`)
    expect(total).toBeLessThanOrEqual(100 * 1024)
    // only the first column was fetched, each feed once
    expect(counted.filter((one) => one.url.includes('/feed/')).map((one) => new URL(one.url).pathname.split('/').at(-1)).sort())
      .toEqual(['source-01.json', 'source-02.json', 'source-03.json'])
    expect(counted.some((one) => one.url.endsWith('/article.js'))).toBe(false)
    await expect(page.locator('.sec').first().locator('.row')).toHaveCount(20)
    // pictures are asked for as they come near the screen
    const pictures = done.filter((one) => one.url.includes('/img/')).length
    expect(pictures).toBeGreaterThan(0)
    expect(pictures).toBeLessThan(await page.locator('img.thumb').count())

    // the next columns come as the reader gets near them
    expect(done.some((one) => one.url.endsWith('/feed/source-04.json'))).toBe(false)
    await expect(async () => {
      await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight))
      await expect(page.locator('.row')).toHaveCount(80, { timeout: 500 })
    }).toPass()
  })

  test('with every source in one column the first screen needs every feed', async ({ page }) => {
    const sent = requests(page)
    await garden(page, { columns: [{ id: 'all', title: '全部', sources: Array.from({ length: 10 }, (_, i) => `source-${String(i + 1).padStart(2, '0')}`) }] })
    await page.goto(at('big'))
    await expect(page.locator('.row')).toHaveCount(20)
    await page.waitForLoadState('networkidle')
    expect(sent.filter((one) => one.url.includes('/feed/'))).toHaveLength(10)
  })

  test('what was read last time shows at once from the browser’s cache, and is replaced when the API answers', async ({ page }) => {
    test.setTimeout(60_000)
    const path = resolve(ROOT, 'own9', 'data', '_data', 'feed', `${YAHOO}.json`)
    copyFileSync(resolve(__dirname, 'data', 'base', '_data', 'feed', `${YAHOO}.json`), path)
    await page.goto(at('own9'))
    await expect(rowTitles(page).first()).toHaveText(CHIPS_TITLE)
    await page.waitForLoadState('networkidle')

    const next = JSON.parse(readFileSync(path, 'utf8'))
    next.items[0].title = '改过的标题'
    writeFileSync(path, JSON.stringify(next))
    // every answer from the network now takes 2.5 s; one from the cache does not
    const cdp = await page.context().newCDPSession(page)
    await cdp.send('Network.enable')
    await cdp.send('Network.emulateNetworkConditions', { offline: false, latency: 2500, downloadThroughput: -1, uploadThroughput: -1 })
    await page.reload()
    await expect(rowTitles(page).first()).toHaveText(CHIPS_TITLE, { timeout: 20_000 })
    await expect(page.locator('.mast .meta')).toContainText('正在更新…')
    await expect(rowTitles(page).first()).toHaveText('改过的标题', { timeout: 10_000 })
    await expect(page.locator('.mast .meta')).not.toContainText('正在更新…')
  })

  test('when the API cannot be reached the old list stays, with a way to try again', async ({ page }) => {
    await page.clock.install({ time: new Date(NOW) })
    await page.goto(at())
    await expect(page.locator('.sec[data-done]')).toHaveCount(3)
    await page.route(`**${API}**`, (route) => route.abort())
    // coming back to the page after more than a minute reads everything again
    await setVisibility(page, 'hidden')
    await page.clock.fastForward(61_000)
    await setVisibility(page, 'visible')
    await expect(page.locator('.note', { hasText: '没能更新，这是之前读到的内容。' })).toBeVisible()
    await expect(rowTitles(page)).toHaveCount(2)
    await page.unroute(`**${API}**`)
    await page.getByRole('button', { name: '重试' }).tap()
    await expect(page.locator('.note', { hasText: '没能更新' })).toHaveCount(0)
    await expect(rowTitles(page)).toHaveCount(2)
  })

  test('going back to the list returns to where the reader was', async ({ page }) => {
    await page.goto(at('big'))
    const target = page.locator('.row').nth(12)
    await target.scrollIntoViewIfNeeded()
    const y = await scrollY(page)
    await target.locator('a').tap()
    await expect(page.locator('.bar')).toBeVisible()
    expect(await scrollY(page)).toBe(0)
    await page.getByRole('button', { name: '返回' }).tap()
    await expect(page.locator('.row').nth(12)).toBeVisible()
    await expect.poll(() => scrollY(page)).toBe(y)
  })
})

test.describe('session', () => {
  test('a token the API refuses is renewed and the request asked again', async ({ page }) => {
    const sent = requests(page)
    let refused = 0
    await page.route('**/garden/*/sources.json', async (route) => {
      if (!refused++) return route.fulfill({ status: 401, body: 'expired' })
      await route.fallback()
    })
    await page.goto(at())
    await expect(rowTitles(page)).toHaveCount(2)
    expect(sent.filter((one) => one.url.endsWith('/sso_refresh'))).toHaveLength(2)
    expect(sent.filter((one) => one.url.endsWith('/sources.json')).every((one) => one.auth?.startsWith('Bearer '))).toBe(true)
  })

  test('a session that cannot be renewed leaves the garden to be read anonymously', async ({ page }) => {
    const sent = requests(page)
    await page.route(`**${API}**`, async (route) => {
      if (route.request().headers().authorization) return route.fulfill({ status: 401, body: 'expired' })
      await route.fallback()
    })
    let renewals = 0
    await page.route('**/sso_refresh', async (route) => (renewals++ ? route.fulfill({ status: 401, body: 'no session' }) : route.fallback()))
    await page.goto(at())
    await expect(rowTitles(page)).toHaveCount(2)
    const sources = sent.filter((one) => one.url.endsWith('/sources.json'))
    expect(sources.map((one) => !!one.auth)).toEqual([true, false])
  })

  test('a visitor the API turns away is taken to sign in, once', async ({ page }) => {
    let loads = 0
    page.on('load', () => { loads += 1 })
    await viewer(page, 'anonymous')
    await page.route(`**${API}**`, (route) => route.fulfill({ status: 403, body: 'this App is not for you' }))
    await page.goto(at())
    await expect(page.locator('.empty')).toContainText('没能读到内容。')
    // the reload is what lets the App's host send the visitor to the login page; it is not repeated
    expect(loads).toBe(2)
    await page.waitForTimeout(500)
    expect(loads).toBe(2)
  })

  test('the session is renewed every ten minutes while the page is visible', async ({ page }) => {
    const sent = requests(page)
    const renewals = () => sent.filter((one) => one.url.endsWith('/sso_refresh')).length
    const minutes = (count: number) => page.clock.fastForward(count * 60_000)
    await page.clock.install({ time: new Date(NOW) })
    await page.goto(at())
    await expect(rowTitles(page)).toHaveCount(2)
    expect(renewals()).toBe(1)
    await minutes(9)
    await page.waitForTimeout(200)
    expect(renewals()).toBe(1)
    await minutes(1.1)
    await expect.poll(renewals).toBe(2)
    await minutes(10.1)
    await expect.poll(renewals).toBe(3)

    // hidden, nothing is renewed; coming back after more than ten minutes renews at once
    await setVisibility(page, 'hidden')
    await minutes(25)
    await page.waitForTimeout(200)
    expect(renewals()).toBe(3)
    await setVisibility(page, 'visible')
    await expect.poll(renewals).toBe(4)

    // coming back sooner waits for the rest of the ten minutes
    await setVisibility(page, 'hidden')
    await minutes(4)
    await setVisibility(page, 'visible')
    await minutes(5)
    await page.waitForTimeout(200)
    expect(renewals()).toBe(4)
    await minutes(1.1)
    await expect.poll(renewals).toBe(5)
  })
})

test.describe('languages', () => {
  const LANGUAGES = ['en', 'zh-CN', 'zh-TW', 'ja', 'ko', 'fr', 'de', 'es', 'ru', 'ar']
  // a string, so that the test runner does not rewrite the import
  const words = (page: Page, name: string): Promise<Record<string, string>> =>
    page.evaluate(`import('/${name === 'en' ? 'i18n.js' : `lang/${name}.js`}').then((module) => module.default ?? module.en)`)

  test('every language has every text', async ({ page }) => {
    await page.goto(at())
    const english = Object.keys(await words(page, 'en')).sort()
    for (const name of LANGUAGES) expect(Object.keys(await words(page, name)).sort(), name).toEqual(english)
  })

  for (const language of [...LANGUAGES, 'zh-Hant-HK', 'pt-BR']) {
    test(`the interface follows the garden's language: ${language}`, async ({ page }) => {
      await garden(page, { language })
      await page.clock.setFixedTime(NOW)
      await page.goto(at('states'))
      const file = language === 'zh-Hant-HK' ? 'zh-TW' : language === 'pt-BR' ? 'en' : language
      const text = await words(page, file)
      await expect(page.locator('html')).toHaveAttribute('lang', language)
      await expect(page.locator('html')).toHaveAttribute('dir', language === 'ar' ? 'rtl' : 'ltr')
      await expect(page.locator('.note', { hasText: 'Login Journal' })).toContainText(text['st.needs_login'])
      await expect(page.locator('.note', { hasText: 'Budget Weekly' })).toContainText(text['why.translate_budget'])
      await expect(page.locator('.note', { hasText: 'Retry Courier' })).toContainText(text['why.translate_failed'])
      // the date and the times are written by Intl in that language
      const expected = await page.evaluate((tag) => new Intl.DateTimeFormat(tag, { weekday: 'long', month: 'long', day: 'numeric' }).format(Date.now()), language)
      await expect(page.locator('.mast .meta')).toContainText(expected)
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth)).toBe(true)
    })
  }
})

const PAGES: [name: string, data: Case, route: string][] = [
  ['home', 'base', ''],
  ['source', 'base', `s=${YAHOO}`],
  ['source-upgrade', 'base', 's=news-ycombinator-com'],
  ['article', 'base', `a=${CHIPS}`],
  ['article-table', 'base', `a=${SNOW}`],
  ['article-markup', 'base', `a=${MARKUP}`],
  ['story', 'base', `e=${STORY}`],
  ['empty', 'empty', ''],
  ['states', 'states', ''],
  ['states-login', 'states', 's=login'],
  ['big', 'big', ''],
]

async function settle(page: Page) {
  await page.waitForLoadState('networkidle')
  await expect(page.locator('.wait').first()).not.toBeInViewport()
  await page.evaluate(() => Promise.all([...document.images].filter((image) => image.src && image.getBoundingClientRect().top < 4000).map((image) => image.decode().catch(() => {}))))
}

test.describe('layout', () => {
  for (const [name, data, route] of PAGES) {
    test(`${name}: nothing is wider than a 390 px phone, and everything to tap is at least 44 px`, async ({ page }) => {
      await page.goto(at(data, route))
      await settle(page)
      expect(await page.evaluate(() => document.documentElement.clientWidth)).toBe(390)
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390)
      const small = await page.evaluate(() => [...document.querySelectorAll<HTMLElement>('#app a[href], #app button')].map((el) => {
        const box = (el.classList.contains('row-link') ? el.closest('.row')! : el).getBoundingClientRect()
        return { text: (el.textContent || el.getAttribute('aria-label') || '').trim().slice(0, 30), width: Math.round(box.width), height: Math.round(box.height) }
      }).filter((box) => box.width < 44 || box.height < 44))
      expect(small).toEqual([])
    })
  }

  for (const scheme of ['light', 'dark'] as const) {
    test(`screenshots: ${scheme}`, async ({ page }) => {
      test.setTimeout(90_000)
      mkdirSync(shots, { recursive: true })
      await page.emulateMedia({ colorScheme: scheme })
      await page.clock.setFixedTime(NOW)
      await answer(page, 'events.json', events([SNOW_PART]))
      for (const [name, data, route] of PAGES) {
        await page.goto(at(data, route))
        await settle(page)
        await page.screenshot({ path: resolve(shots, `${name}-${scheme}.png`), fullPage: true })
        if (name === 'article') {
          await page.getByRole('button', { name: '原文' }).tap()
          await page.screenshot({ path: resolve(shots, `article-original-${scheme}.png`) })
          await page.getByRole('button', { name: '译文' }).tap()
        }
      }
      const background = await page.evaluate(() => getComputedStyle(document.documentElement).backgroundColor)
      expect(background).toBe(scheme === 'dark' ? 'rgb(20, 20, 21)' : 'rgb(253, 253, 252)')

      await page.setViewportSize({ width: 1280, height: 800 })
      for (const [name, route] of [['home', ''], ['article', `a=${CHIPS}`]]) {
        await page.goto(at('base', route))
        await settle(page)
        await page.screenshot({ path: resolve(shots, `wide-${name}-${scheme}.png`), fullPage: true })
        const column = (await page.locator('#app').boundingBox())!
        expect(column.width).toBeLessThanOrEqual(712)
        expect(Math.abs(column.x - (1280 - column.width) / 2)).toBeLessThan(10)
      }
    })
  }

  for (const language of ['de', 'ru', 'ar']) {
    test(`an article with the interface in ${language} fits a 390 px phone`, async ({ page }) => {
      await garden(page, { language })
      await page.goto(at('base', `a=${CHIPS}`))
      await settle(page)
      await expect(page.locator('.seg button')).toHaveCount(2)
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390)
      for (const route of ['', `s=${YAHOO}`, `e=${STORY}`]) {
        await page.goto(at('base', route))
        await settle(page)
        expect(await page.evaluate(() => document.documentElement.scrollWidth), route).toBeLessThanOrEqual(390)
      }
    })
  }

  test('right to left', async ({ page }) => {
    mkdirSync(shots, { recursive: true })
    await garden(page, { language: 'ar' })
    await page.clock.setFixedTime(NOW)
    await page.goto(at('states'))
    await settle(page)
    const dot = (await page.locator('.note .dot').first().boundingBox())!
    const text = (await page.locator('.note .note-text').first().boundingBox())!
    expect(dot.x).toBeGreaterThan(text.x)
    await page.screenshot({ path: resolve(shots, 'states-ar-light.png'), fullPage: true })
  })
})
