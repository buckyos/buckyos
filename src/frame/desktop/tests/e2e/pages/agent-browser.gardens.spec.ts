import { expect, test, type Page } from '@playwright/test'
import { HN, NIKKEI, SPIDER_KEY, YAHOO, asks, gardenId, grant, moment, noHorizontalScroll, openApp, opened, put, recordAsks, seed, setGardens, shot, spiderNow, spiderObjects, type Garden } from '../fixtures/agentBrowserSite'

/**
 * The gardens at home on a phone (Spider–garden split TODO §3.11; Agent browser product upgrade TODO §3.6 block 3), on
 * the mock runtime: the owner's garden Apps (AppDoc `categories` with `garden`, design/pikg/types.md) joined with the
 * grants of `spider.json`, each opened as its App, the sources it reads changed from its ⋯ by the owner directly (K2,
 * with `If-Match`), who can open it shown and changed in its App settings, and a new one asked of the Agent in the
 * fixed format (K17).
 */

test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

const NEWS = gardenId('garden-news')
const TECH = gardenId('garden-tech')
const GARDEN = ['web', 'garden']
const GARDENS: Garden[] = [
  { app_id: 'garden-news', categories: GARDEN, title: '日本新闻', version: '0.1.2' },
  { app_id: 'garden-tech', categories: GARDEN, title: 'Tech weekly', audience: 'selected', users: 2 },
  // Not gardens: another App of the owner, and one named like a garden that does not declare it.
  { app_id: 'notes', categories: ['web'], title: 'Notes' },
  { app_id: 'garden-like', categories: ['web'], title: 'Garden-like' },
]

const objects = () => spiderObjects((spider) => { spider.gardens = { [NEWS]: grant('日本新闻', [YAHOO]) } })
const garden = (page: Page, id: string) => page.locator(`[data-testid="ab-garden"][data-garden="${id}"]`)
/** What a garden reads and who can open it: its ⋯. */
const more = (page: Page, id: string) => page.locator(`[data-testid="ab-garden-more"][data-garden="${id}"]`)
const sourceMore = (page: Page, id: string) => page.locator(`[data-testid="ab-source-more"][data-source="${id}"]`)
const check = (page: Page, source: string) => page.locator(`[data-testid="ab-garden-sources-source"][data-source="${source}"]`)

test('the gardens at home: each with its last update; one opens as its App, its sources are the owner’s to change from ⋯, and who can open it shows', async ({ page }, testInfo) => {
  await seed(page, { spider: objects(), gardens: GARDENS })
  await openApp(page)
  const list = page.getByTestId('ab-garden')
  await expect(list).toHaveCount(2)
  // The newest article published by a source it reads is when it was updated.
  await expect(garden(page, NEWS)).toContainText('日本新闻')
  await expect(garden(page, NEWS)).toContainText(`Secret garden · Updated ${await moment(page, 1764001800000)}`)
  await expect(garden(page, TECH)).toContainText('Nothing published yet')
  await noHorizontalScroll(page)
  await page.getByTestId('ab-home-cards').scrollIntoViewIfNeeded()
  await shot(page, testInfo, 'home-gardens')

  // The row is the garden: its App opens.
  await garden(page, NEWS).tap()
  expect(await opened(page)).toEqual([`garden:${NEWS}`])
  await more(page, NEWS).tap()
  const sheet = page.getByTestId('ab-garden-sheet')
  await expect(sheet).toHaveAccessibleName('日本新闻')
  await expect(page.getByTestId('ab-garden-address')).toContainText('garden-news.mock.buckyos.io')
  await expect(page.getByTestId('ab-garden-address')).toContainText('Version 0.1.2')
  expect(await page.getByTestId('ab-garden-sources-source').evaluateAll((rows) => rows.map((row) => `${row.getAttribute('data-source')}:${row.getAttribute('aria-checked')}`))).toEqual([`${YAHOO}:true`, `${HN}:false`, `${NIKKEI}:false`])
  await expect(page.getByTestId('ab-garden-audience')).toHaveText('Only me')
  await expect(page.getByTestId('ab-garden-save')).toBeDisabled()
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'garden-sheet')

  // Opening the garden and its App settings are the App's and the Desktop's: nothing is asked of the Agent.
  await page.getByTestId('ab-garden-open').tap()
  await page.getByTestId('ab-garden-settings').tap()
  expect(await opened(page)).toEqual([`garden:${NEWS}`, `garden:${NEWS}`, `settings:${NEWS}`])

  // One more source, and one that needs the owner's sign-in: only then the owner says whether visitors read it too.
  await check(page, HN).tap()
  await expect(page.getByTestId('ab-garden-login')).toHaveCount(0)
  await check(page, NIKKEI).tap()
  await expect(page.getByTestId('ab-garden-login')).toHaveAttribute('aria-checked', 'false')
  await page.getByTestId('ab-garden-login').tap()
  await shot(page, testInfo, 'garden-sheet-changed')
  // The Agent wrote the file meanwhile: what it wrote is kept.
  const meanwhile = await spiderNow(page)
  meanwhile.topics = ['国际']
  await put(page, SPIDER_KEY, meanwhile)
  const before = Date.now()
  await page.getByTestId('ab-garden-save').tap()
  await expect.poll(async () => (await spiderNow(page)).gardens[NEWS]).toMatchObject({ title: '日本新闻', sources: [YAHOO, HN, NIKKEI], login: true, granted_by: 'did:bns:alice' })
  await expect(page.getByTestId('ab-garden-save')).toBeDisabled()
  const spider = await spiderNow(page)
  expect(spider.gardens[NEWS].granted_at).toBeGreaterThanOrEqual(before)
  expect(spider.topics).toEqual(['国际'])
  expect(spider.updated_by).toBe('did:bns:alice')
  await page.getByTestId('ab-garden-sheet-close').tap()

  // A garden that was never granted anything gets its grant, with the App's title.
  await more(page, TECH).tap()
  await expect(page.getByTestId('ab-garden-audience')).toHaveText('Specific people or groups')
  await check(page, HN).tap()
  await page.getByTestId('ab-garden-save').tap()
  await expect.poll(async () => (await spiderNow(page)).gardens[TECH]).toMatchObject({ title: 'Tech weekly', sources: [HN], login: false })
  // Taking every source away keeps the garden, reading nothing.
  await check(page, HN).tap()
  await page.getByTestId('ab-garden-save').tap()
  await expect.poll(async () => (await spiderNow(page)).gardens[TECH]?.sources).toEqual([])
  expect(await asks(page)).toEqual([])
})

test('a website for one garden is asked of the Agent with the garden; one the owner reads already is ticked instead', async ({ page }) => {
  await seed(page, { spider: objects(), gardens: GARDENS })
  await openApp(page)
  await more(page, NEWS).tap()
  const url = page.getByTestId('ab-garden-add-url')
  await url.fill('www3.nhk.or.jp/news/')
  await page.getByTestId('ab-garden-add').tap()
  await expect(page.getByTestId('ab-garden-add-said')).toHaveAttribute('data-outcome', 'queued')
  await expect(page.getByTestId('ab-garden-add-said')).toContainText('This garden reads it once it is ready.')
  await expect.poll(() => asks(page)).toEqual([['Please add this website as a reading source.', 'URL: https://www3.nhk.or.jp/news/', `Garden: ${NEWS}`, 'Language: en'].join('\n')])
  // The sheet stays where it was; home shows the website waiting behind it.
  await expect(page.getByTestId('ab-garden-sheet')).toBeVisible()
  await expect(page.getByTestId('ab-site-add')).toHaveAttribute('data-state', 'asked')

  await url.fill('https://news.ycombinator.com/item?id=1')
  await page.getByTestId('ab-garden-add').tap()
  await expect(page.getByTestId('ab-garden-add-said')).toHaveAttribute('data-outcome', 'known')
  await expect(check(page, HN)).toHaveAttribute('aria-checked', 'true')
  await expect(page.getByTestId('ab-garden-save')).toBeEnabled()
  expect(await asks(page)).toHaveLength(1)
})

test('removing a source says which gardens read it', async ({ page }, testInfo) => {
  await seed(page, { spider: spiderObjects((spider) => { spider.gardens = { [NEWS]: grant('日本新闻', [YAHOO, HN]), [TECH]: grant('Tech weekly', [HN]) } }), gardens: GARDENS })
  await openApp(page)
  await sourceMore(page, HN).tap()
  await expect(page.getByTestId('ab-source-gardens')).toHaveText('日本新闻, Tech weekly')
  await page.getByTestId('ab-source-remove').tap()
  const gardens = page.getByTestId('ab-source-remove-gardens')
  await expect(gardens).toContainText('These gardens read it, and will not show it any more:')
  await expect(gardens.locator('li')).toHaveText(['日本新闻', 'Tech weekly'])
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'remove-confirm-gardens')
  await page.getByTestId('ab-source-remove-cancel').tap()
  // A source no garden reads says nothing of gardens.
  await page.getByTestId('ab-source-sheet-close').tap()
  await sourceMore(page, NIKKEI).tap()
  await page.getByTestId('ab-source-remove').tap()
  await expect(page.getByTestId('ab-source-remove-confirm')).toBeVisible()
  await expect(gardens).toHaveCount(0)
})

test('a new secret garden is asked of the Agent in the fixed format, one New line per address, and waits until its App is installed', async ({ page }, testInfo) => {
  await seed(page, { spider: objects(), gardens: GARDENS })
  await openApp(page)
  await page.getByTestId('ab-garden-new').tap()
  const sheet = page.getByTestId('ab-new-garden-sheet')
  await expect(sheet).toHaveAccessibleName('New secret garden')
  const send = page.getByTestId('ab-new-garden-send')
  await expect(send).toHaveText('Ask CodeAssistant to build it')
  await expect(send).toBeDisabled()
  // The App name comes from a title in Latin letters; a title in other scripts leaves it to the owner.
  const name = page.getByTestId('ab-new-garden-name')
  await page.getByTestId('ab-new-garden-title').fill('东京生活')
  await expect(name).toHaveValue('')
  await page.getByTestId('ab-new-garden-title').fill('Tokyo Life')
  await expect(name).toHaveValue('tokyo-life')
  await name.fill('news')
  await expect(page.getByTestId('ab-new-garden-name-hint')).toHaveText('You have a garden with this name already.')
  await name.fill('Tokyo Life!')
  await expect(page.getByTestId('ab-new-garden-name-hint')).toHaveText('Use lower case letters, digits and dashes, at most 32.')
  await name.fill('tokyo')
  // Sources there are, and websites to add for it; a line that is not a website says so.
  await page.locator(`[data-testid="ab-new-garden-sources-source"][data-source="${YAHOO}"]`).tap()
  await page.getByTestId('ab-new-garden-websites').fill('www3.nhk.or.jp/news/\nnot a website\nhttps://www.timeout.com/tokyo')
  await expect(page.getByTestId('ab-new-garden-websites-wrong')).toHaveText('Not a website: not a website')
  await expect(send).toBeDisabled()
  await page.getByTestId('ab-new-garden-websites').fill('www3.nhk.or.jp/news/\n\nhttps://www.timeout.com/tokyo')
  await page.getByTestId('ab-new-garden-note').fill('Food and events first')
  await expect(send).toBeEnabled()
  await noHorizontalScroll(page)
  await shot(page, testInfo, 'new-garden-sheet')
  await send.tap()
  await expect(sheet).toHaveCount(0)
  expect(await asks(page)).toEqual([[
    'Please build a secret garden.',
    'Name: tokyo',
    'Title: Tokyo Life',
    `Sources: ${YAHOO}`,
    'New: https://www3.nhk.or.jp/news/',
    'New: https://www.timeout.com/tokyo',
    'Note: Food and events first',
    'Language: en',
  ].join('\n')])
  const pending = page.getByTestId('ab-garden-pending')
  await expect(pending).toHaveAttribute('data-state', 'asked')
  await expect(pending).toContainText('Asked CodeAssistant to build Tokyo Life')
  await shot(page, testInfo, 'home-garden-asked')
  // It survives closing the App.
  await openApp(page, '', true)
  await expect(pending).toHaveAttribute('data-name', 'garden-tokyo')

  // The Work installed the App: it is a garden like the others, and the request is done.
  // Its AppId is the one a Zone gives (`did:bns:garden-tokyo.alice`), its name the template's.
  await setGardens(page, [...GARDENS, { app_id: 'garden-tokyo.alice.bns.did', name: 'garden-tokyo', categories: GARDEN, title: 'Tokyo Life' }])
  await expect(garden(page, gardenId('garden-tokyo.alice.bns.did'))).toBeVisible({ timeout: 10_000 })
  await expect(pending).toHaveCount(0)
})

test('a garden request that cannot be sent says so, and goes out when the owner tries again', async ({ page }) => {
  await seed(page, { spider: objects(), gardens: GARDENS })
  await openApp(page)
  await recordAsks(page, false)
  await page.getByTestId('ab-garden-new').tap()
  await page.getByTestId('ab-new-garden-title').fill('Morning')
  await page.locator(`[data-testid="ab-new-garden-sources-source"][data-source="${HN}"]`).tap()
  await page.getByTestId('ab-new-garden-send').tap()
  // The sheet stays, with what the owner wrote; the notice says why.
  await expect(page.getByTestId('ab-site-notice')).toHaveAttribute('data-kind', 'garden_unsent')
  await page.getByTestId('ab-new-garden-sheet-close').tap()
  const pending = page.getByTestId('ab-garden-pending')
  await expect(pending).toHaveAttribute('data-state', 'unsent')
  await recordAsks(page)
  await page.getByTestId('ab-garden-pending-retry').tap()
  await expect(pending).toHaveAttribute('data-state', 'asked')
  expect(await asks(page)).toEqual([['Please build a secret garden.', 'Name: morning', 'Title: Morning', `Sources: ${HN}`, 'Language: en'].join('\n')])
  await page.getByTestId('ab-garden-pending-remove').tap()
  await expect(pending).toHaveCount(0)
})

test('the gardens follow the language', async ({ page }) => {
  await page.addInitScript(() => window.localStorage.setItem('buckyos.prototype.locale.v1', 'zh-CN'))
  await seed(page, { spider: objects(), gardens: GARDENS })
  await openApp(page)
  await expect(garden(page, NEWS)).toContainText('秘密花园 · 更新于')
  await more(page, NEWS).tap()
  await expect(page.getByTestId('ab-garden-audience')).toHaveText('只有我')
  await expect(page.getByTestId('ab-garden-settings')).toHaveText('App 设置')
})
