import { expect, test } from '@playwright/test'
import { openFromAllApps } from '../fixtures/desktop'

// Apart from app-service.spec.ts: its afterEach fails on any console error, and the detail page logs one in the
// prototype (its sign-in state RPC runs without an initialized WebSDK).
for (const colorScheme of ['light', 'dark'] as const) {
  test.describe(`App Service on a phone (${colorScheme})`, () => {
    test.use({ viewport: { width: 375, height: 812 }, colorScheme, hasTouch: true, isMobile: true })

    test('one title row: no heading of its own, Add app leads the menu, an app is titled in the row', async ({ page }, testInfo) => {
      await page.addInitScript((mode) => {
        localStorage.setItem('buckyos.prototype.theme.v1', mode)
        localStorage.setItem('buckyos.prototype.locale.v1', 'en')
      }, colorScheme)
      await page.goto('/?scenario=normal')
      await openFromAllApps(page, 'app-service')

      const header = page.getByTestId('mobile-app-header')
      const title = page.getByTestId('mobile-header-title')
      const root = page.getByTestId('app-service-root')
      await expect(root).toBeVisible()
      await expect(header).toHaveCount(1)
      await expect(header).toHaveAttribute('data-kind', 'standard')
      await expect(page.getByRole('banner')).toHaveCount(1)
      await expect(title).toHaveText('App Service')
      // The page's kicker and h1 are gone; its sections stay.
      await expect(root.getByRole('heading', { name: 'App Service', exact: true })).toHaveCount(0)
      await expect(root.getByText('System control plane')).toHaveCount(0)
      await expect(root.getByRole('button', { name: 'Add app' })).toHaveCount(0)
      await expect(root.getByRole('heading', { name: 'Applications', exact: true })).toBeVisible()
      const headerBox = (await header.boundingBox())!
      expect((await root.boundingBox())!.y).toBeGreaterThanOrEqual(headerBox.y + headerBox.height - 1)
      await page.screenshot({ path: testInfo.outputPath(`app-service-home-${colorScheme}.png`) })

      // Add app is the first item of the "more" menu, ahead of the system's.
      await page.getByTestId('mobile-header-more').click()
      const items = page.getByRole('menuitem')
      await expect(items.first()).toHaveText('Add app')
      await expect(items.first()).toHaveAttribute('data-menu-source', 'app')
      await page.screenshot({ path: testInfo.outputPath(`app-service-menu-${colorScheme}.png`) })
      await items.first().click()
      await expect(title).toHaveText('Add an application')
      await expect(root.getByRole('heading', { name: 'Add an application' })).toHaveCount(0)
      await expect(root.getByRole('button', { name: 'Back to applications' })).toHaveCount(0)
      await page.getByTestId('mobile-header-back').click()
      await expect(title).toHaveText('App Service')

      // An app's detail: its name in the title row, its card header kept.
      await root.locator('[data-testid^="app-service-card-"]').first().click()
      const name = await root.locator('header h1').first().innerText()
      await expect(title).toHaveText(name)
      await expect(page.getByTestId('mobile-header-back')).toBeVisible()
      await expect(root.getByRole('button', { name: 'Back to applications' })).toHaveCount(0)
      await page.screenshot({ path: testInfo.outputPath(`app-service-detail-${colorScheme}.png`) })
      await page.getByTestId('mobile-header-back').click()
      await expect(title).toHaveText('App Service')
    })
  })
}
