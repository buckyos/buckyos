import { expect, test, type BrowserContext, type Page } from '@playwright/test'
import { routeAppHost } from '../fixtures/desktop'

/**
 * "Open related page" of a notification that names a page of an installed App (mock). Whichever way the sender wrote
 * the address — the App's own site, or the desktop's address of the App — the App opens the way the desktop opens
 * Apps: signed in there first, on the page the notification names.
 */

const SITE = 'http://notes-fixture.localhost:4173'
const SITE_URL = /^http:\/\/notes-fixture\.localhost:4173\//
const PAGE = '/daily/42?view=day&name=a%20b#poem'
const SESSION = `entityId=${encodeURIComponent('did:web:zone.buckyos.mock')}&sessionId=${encodeURIComponent('sysnotify:app')}`
const FIXTURE = `contentApps=${encodeURIComponent(JSON.stringify({ window: {} }))}`
const HUB_PAGE = `/messagehub?${SESSION}&${FIXTURE}`
const DESKTOP = `/?scenario=normal&${FIXTURE}&open-app=messagehub&path=${encodeURIComponent(`/?${SESSION}`)}`
const LINKS = [
  ['the address of the App’s own site', SITE + PAGE],
  ['the desktop’s address of the App', '/app/notes-fixture' + PAGE],
] as const

const anchor = (page: Page) => page.locator('[data-testid="notify-card"][data-notify-id="nt-app-backup"]').getByTestId('notify-link')

/** The fixture App is installed once the page lists it (the mock lists it a moment after the catalog). */
const installed = (page: Page) => expect.poll(() => page.evaluate(async () => {
  const model = '/src/models/DesktopUIDataModel.ts'
  const { desktopUIStore } = await import(model)
  return desktopUIStore.getSnapshot().apps.some((app: { id: string }) => app.id === 'notes-fixture')
})).toBe(true)

/** The App notification of the mock gets `link` as its related page. */
async function seedLink(page: Page, link: string) {
  await page.goto(HUB_PAGE)
  await expect(anchor(page)).toBeVisible()
  await page.evaluate((given) => {
    type Notify = { view: { source: { link?: string; app_id?: string; event_type?: string } } }
    const backend = (window as unknown as { __messageHubMockNotify: { record(id: string): [Record<string, Notify>, Notify]; save(state: Record<string, Notify>, id: string): void } }).__messageHubMockNotify
    const [state, notify] = backend.record('nt-app-backup')
    notify.view.source.link = given
    if (given === '/app/my-sn-account') {
      notify.view.source.app_id = 'system:aicc'
      notify.view.source.event_type = 'ai.provider_balance'
    }
    backend.save(state, 'nt-app-backup')
  }, link)
}

/** The documents the browser asked for on the way to the App: the desktop's launch page, then the App's site. */
async function watchLaunch(context: BrowserContext) {
  const documents: string[] = []
  context.on('request', (request) => {
    if (!request.isNavigationRequest()) return
    const url = new URL(request.url())
    if (url.pathname === '/app-launch' || SITE_URL.test(url.href)) documents.push(url.pathname)
  })
  await routeAppHost(context, SITE_URL, '<main data-testid="notes-site">Notes</main>')
  return documents
}

/** A tab that went through the launch page: the App's callback signed it in, then it is on the page. */
async function landed(tab: Page, documents: string[]) {
  await expect(tab).toHaveURL(SITE + PAGE)
  await expect(tab.getByTestId('notes-site')).toBeVisible()
  expect(documents).toEqual(['/app-launch', '/sso_callback', '/daily/42'])
}

for (const [name, link] of LINKS) {
  test(`desktop: ${name} opens the App in a window, signed in, on that page`, async ({ page, context }) => {
    const documents = await watchLaunch(context)
    await seedLink(page, link)
    await page.goto(DESKTOP)
    await expect(anchor(page)).toHaveAttribute('href', link)
    await anchor(page).click()
    const frame = page.getByTestId('window-notes-fixture').getByTestId('web-app-frame')
    await expect(frame).toHaveAttribute('src', /^http:\/\/notes-fixture\.localhost:4173\/sso_callback\?nonce=\d+&redirect_url=/)
    expect(new URL((await frame.getAttribute('src'))!).searchParams.get('redirect_url')).toBe(SITE + PAGE)
    await expect(page.getByTestId('window-notes-fixture').frameLocator('[data-testid="web-app-frame"]').getByTestId('notes-site')).toBeVisible()
    // No tab of its own, and nothing went to the site before the callback.
    expect(context.pages()).toHaveLength(1)
    expect(documents).toEqual(['/sso_callback', '/daily/42'])
  })

  test(`phone: ${name} opens the App’s site in a new tab, signed in, on that page`, async ({ page, context }) => {
    await page.setViewportSize({ width: 375, height: 812 })
    const documents = await watchLaunch(context)
    await seedLink(page, link)
    await page.goto(DESKTOP)
    const opened = context.waitForEvent('page')
    await anchor(page).click()
    await landed(await opened, documents)
    expect(context.pages()).toHaveLength(2)
    expect(new URL(page.url()).pathname).toBe('/')
  })

  test(`MessageHub’s own page: ${name} opens the App’s site in a new tab, signed in, on that page`, async ({ page, context }) => {
    const documents = await watchLaunch(context)
    await seedLink(page, link)
    await page.goto(HUB_PAGE)
    await installed(page)
    const opened = context.waitForEvent('page')
    await anchor(page).click()
    await landed(await opened, documents)
    expect(new URL(page.url()).pathname).toBe('/messagehub')
  })
}

test('the SN balance notification opens My SN Account in the desktop', async ({ page, context }) => {
  await seedLink(page, '/app/my-sn-account')
  await page.goto(DESKTOP)
  await expect(anchor(page)).toHaveAttribute('href', '/app/my-sn-account')
  await anchor(page).click()
  await expect(page.getByTestId('my-sn-account')).toBeVisible()
  expect(context.pages()).toHaveLength(1)
})

test('the SN balance notice in the phone tray opens My SN Account directly', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await seedLink(page, '/app/my-sn-account')
  await page.goto('/?scenario=normal')
  await page.getByTestId('status-tray-notifications-button').click()
  await page.locator('[data-testid="tray-notify-row"][data-notify-id="nt-app-backup"]').click()
  await expect(page.getByTestId('my-sn-account')).toBeVisible()
  await expect(page.locator('[data-window-id*="|messagehub|"]')).toHaveCount(0)
})

test('only an address on an installed App’s own origin is taken for a page of that App', async ({ page }) => {
  await page.goto(`/?scenario=normal&${FIXTURE}`)
  await expect(page.getByTestId('desktop-workspace')).toBeVisible()
  const read = (addresses: string[]) => page.evaluate(async (given) => {
    const [host, model] = ['/src/app/standalone/host.ts', '/src/models/DesktopUIDataModel.ts']
    const { siteAppOfAddress } = await import(host)
    const { desktopUIStore } = await import(model)
    return given.map(address => siteAppOfAddress(desktopUIStore.getSnapshot().apps, address))
  }, addresses)
  expect(await read([SITE, SITE + PAGE])).toEqual([{ app: 'notes-fixture', path: '/' }, { app: 'notes-fixture', path: PAGE }])
  expect(await read([
    'https://www.buckyos.ai/',
    'http://notes-fixture.localhost:4173.outside.example/',
    'http://notes-fixture.localhost.outside.example:4173/',
    'http://notes-fixture.localhost:4174/',
    'https://notes-fixture.localhost:4173/',
    'http://someone@notes-fixture.localhost:4173/',
    SITE + '//outside.example/',
    'http://unknown.localhost:4173/',
    '/daily/42',
    'javascript:alert(1)',
  ])).toEqual(Array(10).fill(null))
})
