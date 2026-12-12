/**
 * Ratings in Files (notepads/aiws-directory-control-todo.md C13): the signed-in user's own 0–5 of a file, set in
 * Details and shown next to photos in the list, the grid and the phone list. The mock starts with
 * kyoto-temple-0412.jpg rated 4; `?fbFail=rating` makes the first change fail.
 */

import { expect, test, type Locator, type Page } from '@playwright/test'

const PHOTO = 'kyoto-temple-0412.jpg'

async function openKyoto(page: Page, query = '') {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto(`/?scenario=normal${query}`)
  await page.getByTestId('desktop-app-files').click()
  const win = page.getByTestId('window-files')
  for (const name of ['Pictures', 'Trips', 'Kyoto']) await win.getByRole('cell', { name, exact: true }).dblclick()
  await expect(win.getByRole('cell', { name: PHOTO, exact: true })).toBeVisible()
  return win
}

const row = (win: Locator, name: string) => win.getByRole('row').filter({ has: win.page().getByRole('cell', { name, exact: true }) })

async function openDetails(win: Locator, name: string) {
  await win.getByRole('cell', { name, exact: true }).click()
  await win.getByRole('button', { name: 'Details', exact: true }).click()
  return win.getByRole('group', { name: 'Your rating', exact: true })
}

test('desktop: set, change, zero and clear your rating in Details; the list follows', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', (err) => errors.push(err.message))
  const win = await openKyoto(page)
  const badge = row(win, PHOTO).getByTestId('file-rating-badge')
  await expect(badge).toHaveAttribute('aria-label', 'Your rating: 4 of 5')

  const rating = await openDetails(win, PHOTO)
  await expect(rating.getByRole('button', { name: '4 of 5', exact: true })).toHaveAttribute('aria-pressed', 'true')
  await expect(rating.getByRole('button', { name: 'Clear', exact: true })).toBeVisible()

  await rating.getByRole('button', { name: '2 of 5', exact: true }).click()
  await expect(rating.getByRole('button', { name: '2 of 5', exact: true })).toHaveAttribute('aria-pressed', 'true')
  await expect(rating.getByRole('button', { name: '4 of 5', exact: true })).toHaveAttribute('aria-pressed', 'false')
  await expect(badge).toHaveAttribute('aria-label', 'Your rating: 2 of 5')

  // 0 is a rating of its own, not "not rated".
  await rating.getByRole('button', { name: '0 of 5', exact: true }).click()
  await expect(rating.getByRole('button', { name: '0 of 5', exact: true })).toHaveAttribute('aria-pressed', 'true')
  await expect(badge).toHaveAttribute('aria-label', 'Your rating: 0 of 5')
  await expect(rating.getByText('Not rated', { exact: true })).toHaveCount(0)

  await rating.getByRole('button', { name: 'Clear', exact: true }).click()
  await expect(rating.getByText('Not rated', { exact: true })).toBeVisible()
  await expect(rating.getByRole('button', { name: 'Clear', exact: true })).toHaveCount(0)
  await expect(badge).toHaveCount(0)

  // Kept when leaving the folder and coming back.
  await rating.getByRole('button', { name: '5 of 5', exact: true }).click()
  await expect(badge).toHaveAttribute('aria-label', 'Your rating: 5 of 5')
  await win.getByRole('button', { name: 'back', exact: true }).click()
  await win.getByRole('cell', { name: 'Kyoto', exact: true }).dblclick()
  await expect(row(win, PHOTO).getByTestId('file-rating-badge')).toHaveAttribute('aria-label', 'Your rating: 5 of 5')

  // Folders have no rating.
  await win.getByRole('button', { name: 'back', exact: true }).click()
  await win.getByRole('cell', { name: 'Kyoto', exact: true }).click()
  await expect(win.getByTestId('file-rating')).toHaveCount(0)

  // The icon view shows it under the photo.
  await win.getByRole('button', { name: 'View mode' }).click()
  await page.getByRole('menuitem', { name: 'Icon view' }).click()
  await win.locator('[data-item-key]').filter({ hasText: 'Kyoto' }).first().dblclick()
  await expect(win.locator('[data-item-key]').filter({ hasText: PHOTO }).getByTestId('file-rating-badge')).toHaveAttribute('aria-label', 'Your rating: 5 of 5')
  expect(errors).toEqual([])
})

test('desktop: a rating that cannot be saved goes back and says so where it was set', async ({ page }) => {
  const win = await openKyoto(page, '&fbFail=rating')
  const rating = await openDetails(win, PHOTO)
  await rating.getByRole('button', { name: '3 of 5', exact: true }).click()
  await expect(win.getByRole('alert').filter({ hasText: 'Could not save your rating. Try again.' })).toBeVisible()
  await expect(rating.getByRole('button', { name: '4 of 5', exact: true })).toHaveAttribute('aria-pressed', 'true')
  await expect(row(win, PHOTO).getByTestId('file-rating-badge')).toHaveAttribute('aria-label', 'Your rating: 4 of 5')

  await rating.getByRole('button', { name: '3 of 5', exact: true }).click()
  await expect(rating.getByRole('button', { name: '3 of 5', exact: true })).toHaveAttribute('aria-pressed', 'true')
  await expect(win.getByText('Could not save your rating. Try again.')).toHaveCount(0)
  await expect(row(win, PHOTO).getByTestId('file-rating-badge')).toHaveAttribute('aria-label', 'Your rating: 3 of 5')
})

test.describe('phone', () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true })

  test('rate a photo from its Details sheet; the row shows it', async ({ page }) => {
    await page.goto('/?scenario=normal')
    await page.getByTestId('desktop-app-files').click()
    const files = page.getByTestId('filebrowser')
    for (const name of ['Pictures', 'Trips', 'Kyoto']) await files.locator('[data-item-key]').filter({ hasText: name }).first().click()
    const photo = files.locator('[data-item-key]').filter({ hasText: PHOTO })
    await expect(photo.getByTestId('file-rating-badge')).toHaveAttribute('aria-label', 'Your rating: 4 of 5')

    await photo.getByRole('button', { name: 'More actions', exact: true }).click()
    await page.getByRole('button', { name: 'Details', exact: true }).click()
    const rating = files.getByRole('group', { name: 'Your rating', exact: true })
    await expect(rating).toBeVisible()
    const five = rating.getByRole('button', { name: '5 of 5', exact: true })
    const box = (await five.boundingBox())!
    expect(box.width).toBeGreaterThanOrEqual(36)
    expect(box.height).toBeGreaterThanOrEqual(36)
    await five.tap()
    await expect(five).toHaveAttribute('aria-pressed', 'true')
    await files.getByRole('button', { name: 'Close', exact: true }).click()
    await expect(photo.getByTestId('file-rating-badge')).toHaveAttribute('aria-label', 'Your rating: 5 of 5')
  })
})
