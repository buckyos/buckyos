import { expect, test, type Locator, type Page } from '@playwright/test'

// Dropping onto a folder: a folder row of the list and a folder of the navigation tree take the drop, not the folder the
// pane shows. Anywhere else in a pane still lands in the pane's own folder.

async function openFiles(page: Page) {
  await page.setViewportSize({ width: 1440, height: 1000 })
  await page.goto('/?scenario=normal&fbData=mock')
  await page.getByTestId('desktop-app-files').click()
  const win = page.getByTestId('window-files')
  await expect(win.getByRole('cell', { name: 'Documents', exact: true })).toBeVisible()
  const expandHome = win.locator('aside').first().getByRole('button', { name: 'Expand Home' })
  if (await expandHome.count()) await expandHome.click()
  return win
}
async function fixture(page: Page, entries: { id: string; name: string; path: string; kind?: string; sizeBytes?: number }[]) {
  await page.evaluate(async (entries) => {
    const data = await import('/src/app/filebrowser/mock/' + 'data.ts')
    const reader = await import('/src/app/filebrowser/data/' + 'mockReader.ts')
    for (const entry of entries) data.mockAddEntry({ kind: 'document', modifiedAt: '2026-09-07T00:00:00Z', ...entry })
    new Set(entries.map((entry) => entry.path.slice(0, entry.path.lastIndexOf('/')))).forEach((path) => reader.invalidateMockPath(path))
  }, entries)
}
const row = (win: Locator, name: string) => win.locator('[data-pane="left"]').getByRole('row').filter({ has: win.page().getByRole('cell', { name, exact: true }) })
const tree = (win: Locator, name: string) => win.locator('aside').first().getByRole('button', { name, exact: true })
const closeResults = (win: Locator) => win.getByTestId('batch-results').getByRole('button', { name: 'Close', exact: true }).click()

test('a file dropped on a folder row moves into that folder', async ({ page }) => {
  const win = await openFiles(page)
  await fixture(page, [{ id: 'drop-row-file', name: 'into-row.txt', path: '/home/into-row.txt', sizeBytes: 3 }])
  await win.locator('aside').first().getByRole('button', { name: 'Documents', exact: true }).click()
  await tree(win, 'Home').click()
  await expect(row(win, 'into-row.txt')).toBeVisible()
  // While dragging, the folder under the pointer is the highlighted target and the list stays visible.
  await row(win, 'into-row.txt').hover()
  await page.mouse.down()
  await row(win, 'Downloads').hover({ position: { x: 200, y: 8 } })
  await row(win, 'Downloads').hover({ position: { x: 220, y: 10 } })
  await expect(row(win, 'Downloads')).toHaveAttribute('data-drop-over', '')
  await expect(win.getByTestId('files-drop-label')).toHaveText('Drop into Downloads')
  await expect(row(win, 'Projects')).toBeVisible()
  await page.mouse.up()
  await expect(row(win, 'Downloads')).not.toHaveAttribute('data-drop-over')
  await expect(win.getByTestId('files-drop-label')).toHaveCount(0)
  await expect(win.getByTestId('batch-results')).toContainText('1 succeeded')
  await closeResults(win)
  await expect(row(win, 'into-row.txt')).toHaveCount(0)
  await row(win, 'Downloads').dblclick()
  await expect(row(win, 'into-row.txt')).toBeVisible()
})

test('a folder dropped on a folder of the tree moves into it; a folder dropped on itself stays', async ({ page }) => {
  const win = await openFiles(page)
  await fixture(page, [{ id: 'drop-tree-dir', name: 'into-tree', path: '/home/into-tree', kind: 'folder' }])
  await tree(win, 'Documents').click()
  await tree(win, 'Home').click()
  await expect(row(win, 'into-tree')).toBeVisible()

  // Onto itself: nothing to do.
  await row(win, 'into-tree').dragTo(row(win, 'into-tree'), { targetPosition: { x: 200, y: 10 } })
  await expect(win.getByTestId('batch-results')).toHaveCount(0)
  await expect(row(win, 'into-tree')).toBeVisible()

  await row(win, 'into-tree').dragTo(tree(win, 'Pictures'))
  await expect(win.getByTestId('batch-results')).toContainText('1 succeeded')
  await closeResults(win)
  await expect(row(win, 'into-tree')).toHaveCount(0)
  await tree(win, 'Pictures').click()
  await expect(row(win, 'into-tree')).toBeVisible()
})

test('local files dropped on a folder row upload into that folder', async ({ page }) => {
  const win = await openFiles(page)
  const transfer = await page.evaluateHandle(() => { const data = new DataTransfer(); data.items.add(new File(['content'], 'uploaded-into-row.txt', { type: 'text/plain' })); return data })
  const target = row(win, 'Projects')
  await target.dispatchEvent('drop', { dataTransfer: transfer })
  await expect(row(win, 'uploaded-into-row.txt')).toHaveCount(0)
  await target.dblclick()
  await expect(row(win, 'uploaded-into-row.txt')).toBeVisible()
})
