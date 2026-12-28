import { expect, test } from '@playwright/test'

test.describe('Market: the phone title row', () => {
  test.use({ viewport: { width: 375, height: 812 } })

  test('the title is the row’s; the page has no intro heading and starts below the row', async ({ page }) => {
    await page.goto('/?open-app=market')
    const header = page.getByTestId('mobile-app-header')
    const content = page.locator('[data-window-content]')
    await expect(header).toHaveCount(1)
    await expect(header).toHaveAttribute('data-kind', 'immersive')
    await expect(page.getByTestId('mobile-header-title')).toHaveText('Marketplace')
    await expect(content.locator('header, [role=banner]')).toHaveCount(0)
    await expect(content.getByText('Launcher candidates', { exact: true })).toHaveCount(0)
    const intro = content.getByTestId('market-intro')
    await expect(intro).toBeVisible()
    await expect.poll(async () => {
      const row = (await header.boundingBox())!
      return (await intro.boundingBox())!.y - (row.y + row.height)
    }).toBeGreaterThanOrEqual(0)
  })

  test('a desktop window keeps the intro', async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 860 })
    await page.goto('/?open-app=market')
    const win = page.getByTestId('window-market')
    await expect(win.getByText('Launcher candidates', { exact: true })).toBeVisible()
    await expect(win.getByTestId('market-intro')).toHaveCount(0)
  })
})
