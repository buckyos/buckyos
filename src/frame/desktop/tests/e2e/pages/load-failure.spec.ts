/* A panel whose code does not load, as after an upgrade (#946): the failure stays in its window, the page never falls
 * to the router's developer error, and there is a way on. */
import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from '../fixtures/desktop'

const PANEL = '**/src/app/app-service/AppServiceAppPanel.tsx*'
const failureIn = (page: Page, window: string) => page.getByTestId(`window-${window}`).getByTestId('load-failure')
const noDeveloperPage = (page: Page) => expect(page.getByText('Unexpected Application Error')).toHaveCount(0)

/** What a server that no longer has the chunk answered: its page, or 404. */
const missing = (page: Page, url: string) => page.route(url, (route) => route.fulfill({ status: 404, contentType: 'text/plain', body: 'Not found' }))

/** The server has another build: the page it serves starts from another entry script. */
const deployAnotherBuild = (page: Page) => page.route((url) => url.pathname === '/', (route) => route.request().resourceType() === 'document'
  ? route.fallback()
  : route.fulfill({ contentType: 'text/html', body: '<!doctype html><script type="module" src="/assets/index-next.js"></script>' }))

for (const phone of [false, true]) {
  test(`${phone ? 'phone' : 'desktop'}: a panel that did not load leaves the other windows alone and opens on retry`, async ({ page }) => {
    await page.setViewportSize(phone ? { width: 375, height: 812 } : { width: 1440, height: 900 })
    await missing(page, PANEL)
    await page.goto('/?scenario=normal')
    await openFromAllApps(page, 'settings')
    const settings = page.getByTestId('window-settings')
    await expect(settings.getByText('Appearance').first()).toBeAttached()
    await openFromAllApps(page, 'app-service')
    const failure = failureIn(page, 'app-service')
    await expect(failure).toHaveAttribute('data-reason', 'failed')
    await expect(failure.getByRole('button', { name: 'Reload page' })).toBeVisible()
    await noDeveloperPage(page)
    await expect(settings.getByText('Appearance').first()).toBeAttached()

    await failure.getByRole('button', { name: 'Retry' }).click()
    await expect(failure).toHaveAttribute('data-reason', 'failed')
    await page.unroute(PANEL)
    await failure.getByRole('button', { name: 'Retry' }).click()
    await expect(page.getByTestId('window-app-service').getByRole('heading').first()).toBeVisible()
    await expect(failure).toHaveCount(0)
  })
}

test('after an upgrade the window says so, and reloading asks the other windows first', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await missing(page, PANEL)
  await deployAnotherBuild(page)
  await page.goto('/?scenario=normal')
  await openFromAllApps(page, 'app-service')
  const failure = failureIn(page, 'app-service')
  await expect(failure).toHaveAttribute('data-reason', 'updated')
  await expect(failure.getByRole('button', { name: 'Retry' })).toHaveCount(0)
  await page.evaluate(async () => {
    const { desktopUIStore } = await import('/src/models/DesktopUIDataModel.ts')
    const state = Object.assign(window, { asked: [] as (string | undefined)[], mayLeave: false })
    desktopUIStore.registerCloseGuard('unsaved', async (reason) => { state.asked.push(reason); return state.mayLeave })
  })
  const reload = failure.getByRole('button', { name: 'Reload page' })
  await reload.click()
  await expect.poll(() => page.evaluate(() => (window as unknown as { asked: string[] }).asked)).toEqual(['shell'])
  await expect(failure).toBeVisible()
  await page.unroute(PANEL)
  const loaded = page.waitForEvent('load')
  await page.evaluate(() => { (window as unknown as { mayLeave: boolean }).mayLeave = true })
  await reload.click()
  await loaded
  await openFromAllApps(page, 'app-service')
  await expect(page.getByTestId('window-app-service').getByRole('heading').first()).toBeVisible()
})

test('a panel that throws stays in its window too', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.route(PANEL, (route) => route.fulfill({ contentType: 'text/javascript', body: 'export function AppServiceAppPanel() { throw new Error("broken panel") }' }))
  await page.goto('/?scenario=normal')
  await openFromAllApps(page, 'app-service')
  await expect(failureIn(page, 'app-service')).toHaveAttribute('data-reason', 'failed')
  await expect(page.getByTestId('desktop-taskbar')).toBeAttached()
  await noDeveloperPage(page)
})

test('a page of its own whose code did not load offers to reload instead of the developer error', async ({ page }) => {
  const route = '**/src/app/task-center/TaskCenterRoute.tsx*'
  await missing(page, route)
  await page.goto('/taskcenter')
  const failure = page.getByTestId('load-failure')
  await expect(failure).toHaveAttribute('data-reason', 'failed')
  await expect(failure.getByRole('button', { name: 'Retry' })).toHaveCount(0)
  await noDeveloperPage(page)
  await page.unroute(route)
  await failure.getByRole('button', { name: 'Reload page' }).click()
  await expect(page.getByTestId('standalone-task-center')).toBeVisible()
  await expect(failure).toHaveCount(0)
})

test('the import panel, which is in no window, fails in a dialog of its own', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await missing(page, '**/src/app/aiworkspace/ui/handover/SourceHandover.tsx*')
  await page.addInitScript(() => localStorage.setItem('aiworkspace.dev', JSON.stringify({ token: 'tok-alice' })))
  await page.goto('/?scenario=normal')
  await expect(page.getByTestId('desktop-taskbar')).toBeAttached()
  // offered once the identity has been checked
  await expect.poll(() => page.evaluate(async () => {
    const { importToAiws } = await import('/src/components/aiwsImport.ts')
    return importToAiws([{ name: 'notes.md', read: async () => new Blob(['x']) }])
  })).toBe(true)
  const failure = page.getByRole('dialog').getByTestId('load-failure')
  await expect(failure).toBeVisible()
  await failure.getByRole('button', { name: 'Close' }).click()
  await expect(failure).toHaveCount(0)
  await openFromAllApps(page, 'settings')
  await expect(page.getByTestId('window-settings')).toBeVisible()
})
