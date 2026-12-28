import { expect, test, type Locator, type Page } from '@playwright/test'

/** The phone's one title row is the shell's: nothing of the App's own above its content, which starts below the row. */
async function expectOneTitleRow(page: Page, first: Locator) {
  const header = page.getByTestId('mobile-app-header')
  await expect(header).toHaveCount(1)
  await expect(header).toHaveAttribute('data-kind', 'immersive')
  await expect(page.locator('[data-window-content]').locator('header, [role=banner]')).toHaveCount(0)
  await expect(first).toBeVisible()
  await expect.poll(async () => {
    const row = (await header.boundingBox())!
    return (await first.boundingBox())!.y - (row.y + row.height)
  }).toBeGreaterThanOrEqual(0)
}

test.describe('My Content: the phone title row', () => {
  test.use({ viewport: { width: 375, height: 812 } })

  test('the tabs are the row’s second row, Refresh is in its menu, a share is a page of the row', async ({ page }) => {
    await page.goto('/?open-app=my-content')
    const content = page.locator('[data-window-content]')
    const title = page.getByTestId('mobile-header-title')
    await expect(title).toHaveText('My Content')
    // No heading, Refresh or tab list of the App's own.
    await expect(content.getByRole('heading', { name: 'My Content' })).toHaveCount(0)
    await expect(content.getByTestId('mc-refresh')).toHaveCount(0)
    await expect(content.getByRole('tablist')).toHaveCount(0)
    const tabs = page.getByTestId('mobile-header-tabs')
    await expect(tabs.getByRole('tab', { name: 'All', exact: true })).toHaveAttribute('aria-selected', 'true')
    await expect(content.getByTestId('mc-row').first()).toBeVisible()
    expect(await content.getByTestId('my-content-scroller').evaluate((element) => element.scrollTop)).toBe(0)
    await expectOneTitleRow(page, content.getByTestId('mc-overview'))

    await tabs.getByRole('tab', { name: 'Public', exact: true }).click()
    await expect(content.getByTestId('mc-public')).toBeVisible()
    await expect(tabs.getByRole('tab', { name: 'Public', exact: true })).toHaveAttribute('aria-selected', 'true')
    await page.getByTestId('mobile-header-more').click()
    await page.getByRole('menuitem', { name: 'Refresh', exact: true }).click()
    await expect(content.getByTestId('mc-public')).toBeVisible()

    // A share: its name is the row's title, Back closes it; the tabs step aside meanwhile.
    await tabs.getByRole('tab', { name: 'All', exact: true }).click()
    const row = content.getByTestId('mc-row').first()
    const name = (await row.locator('.font-medium').first().innerText()).replace(/ ·$/, '')
    await row.click()
    await expect(content.getByTestId('mc-detail')).toBeVisible()
    await expect(title).toHaveText(name)
    await expect(page.getByTestId('mobile-header-second-row')).toHaveCount(0)
    await expect(content.getByTestId('mc-detail-close')).toHaveCount(0)
    await expectOneTitleRow(page, content.getByTestId('mc-detail-status'))
    await page.getByTestId('mobile-header-back').click()
    await expect(content.getByTestId('mc-detail')).toHaveCount(0)
    await expect(title).toHaveText('My Content')
    await expect(tabs).toBeVisible()
  })
})
