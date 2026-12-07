/**
 * Files on a phone (proposals/mobile-app-frame/TODO.md T4.2): one title row, drawn by the shell. Files hands it the
 * title, the Places button, search, the path and its menu; the content has no bar of its own above the list.
 */

import { expect, test, type Page } from '@playwright/test'

test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true })

async function openFiles(page: Page) {
  await page.goto('/?scenario=normal')
  await page.getByTestId('desktop-app-files').click()
  const files = page.getByTestId('filebrowser')
  await expect(files.locator('[data-item-key]').first()).toBeVisible()
  return files
}

const header = (page: Page) => page.getByTestId('mobile-app-header')

async function longPress(page: Page, name: string) {
  const row = page.getByTestId('filebrowser').getByRole('button', { name: new RegExp(name) }).first()
  const box = (await row.boundingBox())!
  const at = { pointerId: 1, pointerType: 'touch', clientX: box.x + 40, clientY: box.y + box.height / 2 }
  await row.dispatchEvent('pointerdown', at)
  await page.waitForTimeout(500)
  await row.dispatchEvent('pointerup', at)
}

test('one title row: no bar of Files above the list; title, path, Places, search and menu are the shell\'s', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', (err) => errors.push(err.message))
  const files = await openFiles(page)
  const content = page.locator('[data-window-content]')

  await expect(header(page)).toHaveAttribute('data-kind', 'standard')
  await expect(page.getByTestId('mobile-header-title')).toHaveText('My files')
  // Nothing of the old action bar, selection bar or breadcrumb row is left inside the App.
  await expect(content.getByRole('banner')).toHaveCount(0)
  await expect(content.getByPlaceholder('Search files')).toHaveCount(0)
  await expect(content.getByRole('button', { name: 'Places', exact: true })).toHaveCount(0)
  await expect(content.getByRole('button', { name: 'Refresh', exact: true })).toHaveCount(0)
  await expect(content.getByTestId('copy-tasks')).toHaveCount(0)
  // A standard row: the list starts below it.
  const row = (await header(page).boundingBox())!
  expect((await files.boundingBox())!.y).toBeGreaterThanOrEqual(row.y + row.height - 1)

  // The path is the second row, root first and the folder shown last.
  const path = page.getByTestId('mobile-header-path')
  await expect(path.getByRole('button')).toHaveText(['root', 'home'])
  await expect(path.getByRole('button', { name: 'home', exact: true })).toHaveAttribute('aria-current', 'page')
  await files.locator('[data-item-key]').filter({ hasText: 'Documents' }).first().click()
  await expect(path.getByRole('button')).toHaveText(['root', 'home', 'Documents'])
  await expect(page.getByTestId('mobile-header-title')).toHaveText('Documents')
  await path.getByRole('button', { name: 'home', exact: true }).click()
  await expect(path.getByRole('button')).toHaveText(['root', 'home'])

  // The list button opens and closes the Places drawer.
  const list = page.getByTestId('mobile-header-list')
  await list.click()
  await expect(files.getByTestId('files-places')).toBeVisible()
  await expect(list).toHaveAttribute('aria-pressed', 'true')
  await list.click()
  await expect(files.getByTestId('files-places')).toHaveCount(0)
  await expect(list).toHaveAttribute('aria-pressed', 'false')

  // Search: every change searches; Cancel leaves the search.
  await page.getByTestId('mobile-header-search-button').click()
  await page.getByTestId('mobile-header-search').getByRole('searchbox').fill('trip')
  await expect(files.getByTestId('search-hit').first()).toBeVisible()
  await expect(files.getByRole('button', { name: 'Exit search' })).toHaveCount(0)
  await page.getByTestId('mobile-header-search').getByRole('button', { name: 'Cancel' }).click()
  await expect(files.getByTestId('search-hit')).toHaveCount(0)
  await expect(files.locator('[data-item-key]').first()).toBeVisible()

  // The menu: the folder's file menu, then the copy tasks.
  await page.getByTestId('mobile-header-more').click()
  const menu = page.getByRole('menu', { name: 'App menu' })
  await expect(menu.getByRole('menuitem', { name: 'New folder', exact: true })).toBeVisible()
  await expect(menu.getByRole('menuitem', { name: 'Refresh', exact: true })).toBeVisible()
  await expect(menu.getByRole('menuitem', { name: 'View as list', exact: true })).toBeVisible()
  await expect(menu.getByRole('menuitem').last()).toHaveText('Copy tasks')
  await menu.getByRole('menuitem', { name: 'Copy tasks', exact: true }).click()
  await expect(page.getByTestId('copy-tasks-dialog')).toBeVisible()
  await page.getByTestId('copy-tasks-dialog').getByRole('button', { name: 'Close', exact: true }).click()
  await page.getByTestId('mobile-header-more').click()
  await page.getByRole('menuitem', { name: 'View as icons', exact: true }).click()
  await expect(files.getByTestId('icon-grid')).toBeVisible()
  await page.getByTestId('mobile-header-more').click()
  await page.getByRole('menuitem', { name: 'View as list', exact: true }).click()
  await expect(files.getByTestId('icon-grid')).toHaveCount(0)

  // The upload button stays clear of the window's bottom edge.
  const fab = (await files.getByTestId('files-fab').boundingBox())!
  const content812 = (await content.boundingBox())!
  expect(content812.y + content812.height - (fab.y + fab.height)).toBeGreaterThanOrEqual(19)
  expect(errors).toEqual([])
})

test('selection mode: the title counts the selection, its actions are in the menu, Back leaves it', async ({ page }) => {
  const files = await openFiles(page)
  await files.locator('[data-item-key]').filter({ hasText: 'Documents' }).first().click()
  await expect(files.getByText('Kyoto Trip Plan.md', { exact: true })).toBeVisible()
  await longPress(page, 'Kyoto Trip Plan.md')

  await expect(page.getByTestId('mobile-header-title')).toHaveText('1 selected')
  await expect(page.getByTestId('mobile-header-list')).toHaveCount(0)
  await expect(page.getByTestId('mobile-header-search-button')).toHaveCount(0)
  await expect(page.getByTestId('mobile-header-back')).toBeVisible()
  await expect(page.locator('[data-window-content]').getByRole('button', { name: 'Exit selection' })).toHaveCount(0)

  await page.getByTestId('mobile-header-more').click()
  const menu = page.getByRole('menu', { name: 'App menu' })
  await expect(menu.getByRole('menuitem').first()).toHaveText('Select all')
  for (const name of ['Download to this device', 'Copy', 'Move to', 'Delete']) await expect(menu.getByRole('menuitem', { name, exact: true })).toBeVisible()
  await menu.getByRole('menuitem', { name: 'Select all', exact: true }).click()
  await expect(page.getByTestId('mobile-header-title')).toHaveText('4 selected')

  // A submenu opens in the sheet.
  await page.getByTestId('mobile-header-more').click()
  await page.getByRole('menuitem', { name: 'Add to Collection', exact: true }).click()
  await expect(page.getByRole('button', { name: 'New collection…' })).toBeVisible()
  await page.getByTestId('mobile-header-back').click()
  await expect(page.getByRole('button', { name: 'New collection…' })).toHaveCount(0)

  await page.getByTestId('mobile-header-back').click()
  await expect(page.getByTestId('mobile-header-title')).toHaveText('Documents')
  await expect(page.getByTestId('mobile-header-list')).toBeVisible()
})
