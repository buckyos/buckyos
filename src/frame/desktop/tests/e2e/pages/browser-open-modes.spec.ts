import { expect, test, type Page } from '@playwright/test'
import { MOCK_APP_LAUNCH_KEY, openFromAllApps, routeAppHost } from '../fixtures/desktop'

const app = 'notes-fixture'
const site = 'http://notes-fixture.localhost:4173'
const path = '/notes/42?view=edit&name=a%20b#top'
const content = '<main data-testid="site-content">Plain HTML</main>'
const desktop = (window: object, deepLink = false) =>
  '/?scenario=normal&contentApps=' + encodeURIComponent(JSON.stringify({ window })) +
  (deepLink ? '&open-app=' + app + '&path=' + encodeURIComponent(path) : '')

const openTab = (page: Page) => page.getByRole('button', { name: 'Open in new tab', exact: true })
const frame = (page: Page) => page.frameLocator('[data-testid="web-app-frame"]').getByTestId('site-content')

async function checkTab(page: Page, target: string) {
  await expect(page).toHaveURL(site + target)
  await expect(page.getByTestId('site-content')).toBeVisible()
  expect(await page.evaluate(() => window.opener === null)).toBe(true)
}

test('tab-only site bypasses the iframe, reuses its tab and signs in again after closing it', async ({ page, context }) => {
  const callbacks = await routeAppHost(context, site + '/**', content, { 'Content-Security-Policy': "frame-ancestors 'none'" })
  await page.goto(desktop({ browser_open_modes: ['tab'] }))
  const opened = context.waitForEvent('page')
  await openFromAllApps(page, app)
  const tab = await opened
  await checkTab(tab, '/')
  await expect(page.getByTestId('window-' + app)).toHaveCount(0)
  await page.bringToFront()
  await openFromAllApps(page, app)
  expect(context.pages()).toHaveLength(2)
  expect(callbacks).toHaveLength(1)
  await tab.close()
  const reopened = context.waitForEvent('page')
  await openFromAllApps(page, app)
  await checkTab(await reopened, '/')
  expect(callbacks).toHaveLength(2)
  expect(callbacks[0]).not.toBe(callbacks[1])
})

test('a tab-only deep link without a gesture waits for a click and keeps the desktop', async ({ page, context }) => {
  const callbacks = await routeAppHost(context, site + '/**', content, { 'X-Frame-Options': 'DENY' })
  await page.goto(desktop({ browser_open_modes: ['tab'] }, true))
  await page.waitForURL(url => !url.searchParams.has('open-app'))
  const dialog = page.getByRole('dialog')
  await expect(dialog).toContainText('needs to open in a separate tab')
  await expect(page.getByTestId('web-app-frame')).toHaveCount(0)
  expect(callbacks).toHaveLength(0)
  const opened = context.waitForEvent('page')
  await openTab(page).click()
  await checkTab(await opened, path)
  await expect(dialog).toHaveCount(0)
  await expect(page.getByTestId('desktop-workspace')).toBeVisible()
  await page.bringToFront()
  await page.evaluate(async ({ app, path }) => {
    const model = '/src/models/DesktopUIDataModel.ts'
    const { desktopUIStore } = await import(model)
    desktopUIStore.openAppWindow(app, { path })
  }, { app, path })
  expect(context.pages()).toHaveLength(2)
  expect(callbacks).toHaveLength(1)
})

test('a blocked preferred tab offers a manual launch without reporting a service failure', async ({ page, context }) => {
  const callbacks = await routeAppHost(context, site + '/**', content)
  await page.goto(desktop({ desktop_browser_open: 'tab', mobile_browser_open: 'desktop' }))
  await page.evaluate(() => {
    const open = window.open
    let attempts = 0
    window.open = () => { if (++attempts === 2) window.open = open; return null }
  })
  await openFromAllApps(page, app)
  await expect(page.getByRole('dialog')).toContainText('in a new tab or copy its address')
  await openTab(page).click()
  await expect(page.getByRole('dialog')).toContainText('Allow pop-ups')
  await expect(page.getByRole('dialog')).toContainText('/app/notes.fixture.bns.did@owner')
  await expect(page.getByTestId('web-app-frame')).toHaveCount(0)
  expect(callbacks).toHaveLength(0)
  const opened = context.waitForEvent('page')
  await openTab(page).click()
  await checkTab(await opened, '/')
  expect(callbacks).toHaveLength(1)
})

for (const [name, headers] of [
  ['CSP', { 'Content-Security-Policy': "frame-ancestors 'self'" }],
  ['XFO', { 'X-Frame-Options': 'SAMEORIGIN' }],
] as const) {
  test(`undeclared site blocked by ${name} still has a clean address and a fresh launch at the requested path`, async ({ page, context }) => {
    const callbacks = await routeAppHost(context, site + '/**', content, headers)
    await page.addInitScript(() => {
      Object.defineProperty(navigator, 'clipboard', {
        value: { writeText: async (text: string) => sessionStorage.setItem('copied', text) },
      })
    })
    const requested = page.waitForRequest(request => request.url().startsWith(site + '/notes/42'))
    await page.goto(desktop({}, true))
    await requested
    await expect(page.getByTestId('web-app-frame')).toBeVisible()
    await expect(page.getByTestId('app-launch-error')).toHaveCount(0)
    await page.getByRole('button', { name: 'Copy app address' }).click()
    expect(await page.evaluate(() => sessionStorage.getItem('copied'))).toBe('http://127.0.0.1:4173/app/notes.fixture.bns.did@owner')
    const opened = context.waitForEvent('page')
    await openTab(page).click()
    await checkTab(await opened, path)
    expect(callbacks).toHaveLength(2)
    expect(callbacks[0]).not.toBe(callbacks[1])
    expect(callbacks.map(url => new URL(url).searchParams.get('redirect_url'))).toEqual([site + path, site + path])
  })
}

test('an embedded-only site stays in Desktop on both screen sizes without an independent launch action', async ({ page, context }) => {
  await routeAppHost(context, site + '/**', content)
  await page.setViewportSize({ width: 375, height: 812 })
  await page.goto(desktop({ browser_open_modes: ['desktop'] }, true))
  await expect(frame(page)).toBeVisible()
  await page.getByTestId('mobile-header-more').click()
  await expect(page.getByRole('menuitem', { name: 'Reopen app' })).toBeVisible()
  await expect(page.getByRole('menuitem', { name: 'Open in new tab' })).toHaveCount(0)
  await page.keyboard.press('Escape')
  await page.setViewportSize({ width: 1440, height: 900 })
  await expect(page.getByRole('button', { name: 'Reopen app' })).toBeVisible()
  await expect(openTab(page)).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Copy app address' })).toHaveCount(0)
  expect(context.pages()).toHaveLength(1)
})

test('an embedded-only app address goes through Desktop with the original page', async ({ page }) => {
  await page.goto(desktop({ browser_open_modes: ['desktop'] }))
  const address = await page.evaluate(async ({ app, path }) => {
    const host = '/src/app/standalone/host.ts'
    return (await import(host)).forwardedAppAddress(app, path)
  }, { app, path })
  const target = new URL(address)
  expect(target.pathname).toBe('/')
  expect(target.searchParams.get('open-app')).toBe(app)
  expect(target.searchParams.get('path')).toBe(path)
})

test('switching to tab-only takes effect on the next launch without discarding an existing draft', async ({ page, context }) => {
  await routeAppHost(context, site + '/**', content + '<input id="draft">')
  await page.goto(desktop({}, true))
  const draft = page.frameLocator('[data-testid="web-app-frame"]').locator('#draft')
  await draft.fill('unsaved')
  await page.evaluate(async (appId) => {
    const model = '/src/models/DesktopUIDataModel.ts'
    const { desktopUIStore: store } = await import(model)
    const apps = store.getSnapshot().syncData.appItemConfig.apps
    store.publishApps(apps.map((item: { id: string; manifest: object }) => item.id === appId
      ? { ...item, manifest: { ...item.manifest, browserOpenModes: ['tab'] } }
      : item), true)
  }, app)
  const opened = context.waitForEvent('page')
  await openFromAllApps(page, app)
  await checkTab(await opened, '/')
  await expect(draft).toHaveValue('unsaved')
})

test('the same app can prefer an independent desktop tab and a phone window', async ({ page, context }) => {
  await routeAppHost(context, site + '/**', content)
  await page.goto(desktop({ browser_open_modes: ['tab', 'desktop'], desktop_browser_open: 'tab', mobile_browser_open: 'desktop' }))
  const opened = context.waitForEvent('page')
  await openFromAllApps(page, app)
  const tab = await opened
  await checkTab(tab, '/')
  await expect(page.getByTestId('web-app-frame')).toHaveCount(0)
  await tab.close()
  await page.setViewportSize({ width: 375, height: 812 })
  await openFromAllApps(page, app)
  await expect(frame(page)).toBeVisible()
  expect(context.pages()).toHaveLength(1)
})

test('a network error can be retried without assuming an embedding policy or requiring the SDK', async ({ page, context }) => {
  const callbacks = await routeAppHost(context, site + '/**', content)
  await page.route(site + '/notes/**', route => route.abort('connectionfailed'), { times: 1 })
  const failed = page.waitForEvent('requestfailed', request => request.url().startsWith(site + '/notes/'))
  await page.goto(desktop({}, true))
  await failed
  await expect(page.getByRole('dialog')).toHaveCount(0)
  await expect(openTab(page)).toBeVisible()
  await page.getByRole('button', { name: 'Reopen app' }).click()
  await expect(frame(page)).toBeVisible()
  expect(callbacks).toHaveLength(2)
  expect(callbacks[0]).not.toBe(callbacks[1])
})

test('a declared tab still respects launch permissions', async ({ page, context }) => {
  await page.addInitScript(key => localStorage.setItem(key, 'access_denied'), MOCK_APP_LAUNCH_KEY)
  const callbacks = await routeAppHost(context, site + '/**', content)
  await page.goto(desktop({ desktop_browser_open: 'tab' }))
  const opened = context.waitForEvent('page')
  await openFromAllApps(page, app)
  const tab = await opened
  await expect(tab.getByTestId('app-launch-error')).toHaveAttribute('data-launch-status', 'access_denied')
  expect(callbacks).toHaveLength(0)
  await expect(page.getByTestId('web-app-frame')).toHaveCount(0)
})
