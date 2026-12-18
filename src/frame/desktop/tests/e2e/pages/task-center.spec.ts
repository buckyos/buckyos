import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from '../fixtures/desktop'

function trackConsoleErrors(page: Page): string[] {
  const errors: string[] = []
  page.on('console', (message) => {
    if (message.type() === 'error') errors.push(message.text())
  })
  page.on('pageerror', (error) => errors.push(error.message))
  return errors
}

const row = (page: Page, title: string) => page.getByRole('treeitem').filter({ hasText: title })
const panel = (page: Page) => page.getByTestId('task-detail-panel')

async function openTasks(page: Page) {
  await page.goto('/taskcenter')
  // A phone's pages are tabs in the title row's second row.
  const phone = (page.viewportSize()?.width ?? 1280) < 768
  await page.getByRole(phone ? 'tab' : 'button', { name: 'Tasks', exact: true }).click()
  await expect(page.getByTestId('task-tree')).toBeVisible()
}

test.describe('desktop', () => {
  test.use({ viewport: { width: 1440, height: 900 } })

  test('the task list is a tree: collapsed by default, a toggle shows the subtasks', async ({ page }) => {
    const errors = trackConsoleErrors(page)
    await openTasks(page)
    const install = row(page, 'Install BuckyOS System Update')
    await expect(install).toHaveAttribute('aria-expanded', 'false')
    await expect(row(page, 'Apply system patches')).toHaveCount(0)

    await install.getByRole('button', { name: 'Show subtasks' }).click()
    await expect(install).toHaveAttribute('aria-expanded', 'true')
    await expect(row(page, 'Apply system patches')).toHaveAttribute('aria-level', '2')
    // The toggle does not open the task.
    await expect(panel(page)).toHaveCount(0)

    await install.getByRole('button', { name: 'Hide subtasks' }).click()
    await expect(row(page, 'Apply system patches')).toHaveCount(0)
    expect(errors).toEqual([])
  })

  test('a click opens the detail beside the list, and another click switches it without moving the list', async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 640 })
    await openTasks(page)
    await row(page, 'Sync Photos to Cloud Backup').click()
    await expect(panel(page).getByRole('heading', { name: 'Sync Photos to Cloud Backup' })).toBeVisible()
    await expect(row(page, 'Sync Photos to Cloud Backup')).toHaveAttribute('aria-selected', 'true')

    const main = page.locator('main main')
    await main.evaluate((node) => node.scrollTo({ top: 200 }))
    await row(page, 'Download Large Dataset').click()
    await expect(panel(page).getByRole('heading', { name: 'Download Large Dataset' })).toBeVisible()
    expect(await main.evaluate((node) => node.scrollTop)).toBe(200)
    await expect(row(page, 'Sync Photos to Cloud Backup')).toHaveAttribute('aria-selected', 'false')

    await page.getByRole('button', { name: 'Close details' }).click()
    await expect(panel(page)).toHaveCount(0)
  })

  test('subtasks in the detail open in place; the tree follows and "Part of" goes back up', async ({ page }) => {
    await openTasks(page)
    await row(page, 'Install BuckyOS System Update').click()
    await panel(page).getByTestId('task-step').filter({ hasText: 'Apply system patches' }).click()
    await expect(panel(page).getByRole('heading', { name: 'Apply system patches' })).toBeVisible()
    await expect(row(page, 'Install BuckyOS System Update')).toHaveAttribute('aria-expanded', 'true')
    await expect(row(page, 'Apply system patches')).toHaveAttribute('aria-selected', 'true')

    await panel(page).getByTestId('task-parent').click()
    await expect(panel(page).getByRole('heading', { name: 'Install BuckyOS System Update v2.4.1' })).toBeVisible()
  })

  test('arrow keys move through the tree and the open detail follows', async ({ page }) => {
    await openTasks(page)
    await row(page, 'Install BuckyOS System Update').click()
    await page.keyboard.press('ArrowRight')
    await expect(row(page, 'Install BuckyOS System Update')).toHaveAttribute('aria-expanded', 'true')
    await page.keyboard.press('ArrowDown')
    await expect(panel(page).getByRole('heading', { name: 'Download update package' })).toBeVisible()
    await page.keyboard.press('ArrowLeft')
    await expect(panel(page).getByRole('heading', { name: 'Install BuckyOS System Update v2.4.1' })).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(panel(page)).toHaveCount(0)
  })

  test('a search that hits a subtask keeps its parent and opens it', async ({ page }) => {
    await openTasks(page)
    await page.getByRole('searchbox', { name: 'Search tasks' }).fill('epoch')
    await expect(page.getByRole('treeitem')).toHaveCount(2)
    await expect(row(page, 'AI Model Fine-tuning Job')).toHaveAttribute('aria-expanded', 'true')
    await expect(row(page, 'Model training - Epoch 2/15')).toBeVisible()
  })

  test('a deep link to a subtask opens the tree to it', async ({ page }) => {
    await page.goto('/taskcenter?taskid=task-003-2')
    await expect(row(page, 'Model training - Epoch 2/15')).toHaveAttribute('aria-selected', 'true')
    await expect(panel(page).getByTestId('task-parent')).toContainText('AI Model Fine-tuning Job')
  })

  test('home, scheduled tasks and events open the same side panel', async ({ page }) => {
    await page.goto('/taskcenter')
    await page.getByRole('button', { name: /Sync Photos to Cloud Backup/ }).click()
    await expect(panel(page).getByRole('heading', { name: 'Sync Photos to Cloud Backup' })).toBeVisible()

    await page.getByRole('button', { name: 'Scheduled tasks', exact: true }).click()
    await expect(panel(page)).toHaveCount(0)
    await page.getByTestId('schedule-row').filter({ hasText: 'cleanup-temp-files' }).click()
    await expect(panel(page).getByRole('heading', { name: 'workflow/schedule/cleanup-temp-files' })).toBeVisible()

    await page.getByRole('button', { name: 'System events', exact: true }).click()
    await page.getByRole('button', { name: /Package downloaded, verifying next/ }).click()
    await expect(panel(page).getByRole('heading', { name: 'Download update package' })).toBeVisible()
  })

  test('in a narrow window the panel covers the list instead of squeezing it', async ({ page }) => {
    await page.setViewportSize({ width: 860, height: 700 })
    await page.goto('/taskcenter?taskid=task-001')
    await expect(panel(page)).toHaveAttribute('data-overlay', '')
    await page.setViewportSize({ width: 1280, height: 700 })
    await expect(panel(page)).not.toHaveAttribute('data-overlay', '')
  })
})

test.describe('phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

  test('a tap opens the detail page; back returns to the tree as it was', async ({ page }) => {
    await openTasks(page)
    await row(page, 'Install BuckyOS System Update').getByRole('button', { name: 'Show subtasks' }).click()
    await row(page, 'Verify package integrity').click()
    await expect(page.getByRole('heading', { name: 'Verify package integrity' })).toBeVisible()
    await expect(page.getByTestId('task-tree')).toBeHidden()

    await page.getByTestId('mobile-header-back').click()
    await expect(page.getByTestId('task-tree')).toBeVisible()
    await expect(row(page, 'Verify package integrity')).toBeVisible()
  })
})

for (const colorScheme of ['light', 'dark'] as const) {
  test.describe(`phone title row (${colorScheme})`, () => {
    test.use({ viewport: { width: 375, height: 812 }, colorScheme, hasTouch: true, isMobile: true })

    test('Task Center opens over the home with one title row: pages are its tabs, a task its title and Back', async ({ page }, testInfo) => {
      await page.addInitScript((mode) => {
        localStorage.setItem('buckyos.prototype.theme.v1', mode)
        localStorage.setItem('buckyos.prototype.locale.v1', 'en')
      }, colorScheme)
      await page.goto('/?scenario=normal')
      await openFromAllApps(page, 'task-center')

      const standalone = page.locator('[data-window-id*="|task-center|"]')
      await expect(standalone).toBeVisible()
      await expect(page).not.toHaveURL(/\/taskcenter/)
      const header = page.getByTestId('mobile-app-header')
      const title = page.getByTestId('mobile-header-title')
      const tabs = page.getByTestId('mobile-header-tabs')
      await expect(header).toHaveCount(1)
      await expect(header).toHaveAttribute('data-kind', 'standard')
      await expect(page.getByRole('banner')).toHaveCount(1)
      await expect(title).toHaveText('Task Center')
      // The pages are the second row's tabs; the page's own strip is gone.
      await expect(tabs.getByRole('tab')).toHaveText(['Home', 'Tasks', 'Scheduled tasks', 'System events'])
      await expect(tabs.getByRole('tab', { name: 'Home', exact: true })).toHaveAttribute('aria-selected', 'true')
      await expect(standalone.locator('.tc-tabs')).toHaveCount(0)
      await expect(standalone.getByRole('navigation')).toHaveCount(0)
      const headerBox = (await header.boundingBox())!
      expect((await standalone.locator('.tc main').boundingBox())!.y).toBeGreaterThanOrEqual(headerBox.y + headerBox.height - 1)
      await page.screenshot({ path: testInfo.outputPath(`task-center-home-${colorScheme}.png`) })

      await tabs.getByRole('tab', { name: 'Tasks', exact: true }).click()
      await expect(page.getByTestId('task-tree')).toBeVisible()
      await expect(tabs.getByRole('tab', { name: 'Tasks', exact: true })).toHaveAttribute('aria-selected', 'true')

      // A task: titled in the row, no tabs, Back closes it and the tabs come back.
      await row(page, 'Sync Photos to Cloud Backup').click()
      await expect(title).toHaveText('Sync Photos to Cloud Backup')
      await expect(tabs).toHaveCount(0)
      await expect(page.getByTestId('task-detail').getByRole('button', { name: 'Tasks', exact: true })).toHaveCount(0)
      await page.screenshot({ path: testInfo.outputPath(`task-center-detail-${colorScheme}.png`) })
      await page.getByTestId('mobile-header-back').click()
      await expect(title).toHaveText('Task Center')
      await expect(tabs.getByRole('tab', { name: 'Tasks', exact: true })).toHaveAttribute('aria-selected', 'true')
      await expect(page.getByTestId('task-tree')).toBeVisible()
    })
  })
}

test('an old active task updates through Waiting and completion and is removed when access is revoked', async ({ page }) => {
  await page.goto('/taskcenter')
  const result = await page.evaluate(async () => {
    const path = '/tests/e2e/fixtures/task-center-rpc.ts'
    const { pollOlderTask } = await import(path)
    return pollOlderTask()
  })
  expect(result).toEqual({ states: ['Running', 'Running', 'Waiting', 'Terminal', null], shared: true, sharedReads: 1 })
})

test('download details survive refresh, zero progress and temporary failure while current controls win', async ({ page }) => {
  await page.goto('/taskcenter')
  const result = await page.evaluate(async () => {
    const path = '/tests/e2e/fixtures/task-center-rpc.ts'
    const { pollDownloadProgress } = await import(path)
    return pollDownloadProgress()
  })
  const view = (progress: number | null, cancellable = true, pendingControl: string | null = null) =>
    ({ progress, cancellable, pendingControl, url: 'https://example.com/file.zip' })
  expect(result).toEqual({
    initial: { pending: { ...view(null, false), url: null }, settled: view(null) },
    started: { pending: view(null), settled: view(null) },
    zero: { pending: view(null), settled: view(0) },
    stillZero: { pending: view(0), settled: view(0) },
    updated: { pending: view(0), settled: view(35) },
    interrupted: { pending: view(35), settled: view(35) },
    cleared: { pending: view(35), settled: view(null) },
    unknownTotal: { pending: view(null), settled: view(null) },
    canceling: { pending: view(70, false, 'Cancel'), settled: view(70, false, 'Cancel') },
    revoked: { pending: view(70), settled: view(70, false) },
    completed: { status: 'completed', ...view(null, false), url: null },
    removed: true,
  })
})

test('download layout stays steady from its first summary through zero progress and polling', async ({ page }) => {
  await page.goto('/taskcenter')
  const frames = await page.evaluate(async () => {
    const path = '/tests/e2e/fixtures/task-download-layout.ts'
    const { measureDownloadLayout } = await import(path)
    return measureDownloadLayout()
  })
  expect(frames.length).toBe(22)
  for (const frame of frames) {
    expect(frame.cancelVisible, frame.stage).toBe(true)
    expect(frame.runTop, frame.stage).toBe(frames[0].runTop)
    expect(frame.runHeight, frame.stage).toBe(frames[0].runHeight)
    expect(frame.rowHeight, frame.stage).toBe(frames[0].rowHeight)
    expect(frame.downloadVisible, frame.stage).toBe(true)
    expect(frame.downloadTop, frame.stage).toBe(frames[0].downloadTop)
  }
  expect(frames.find((frame: { stage: string }) => frame.stage === 'initial.pending')).toMatchObject({
    progress: null, rowProgress: '—', cancelDisabled: true,
  })
  for (const stage of ['zero.settled', 'stillZero.pending', 'stillZero.settled', 'updated.pending']) {
    expect(frames.find((frame: { stage: string }) => frame.stage === stage)).toMatchObject({
      progress: '0', rowProgress: '0%', cancelDisabled: false,
    })
  }
  expect(frames.find((frame: { stage: string }) => frame.stage === 'canceling.pending')).toMatchObject({ cancelDisabled: true })
  expect(frames.find((frame: { stage: string }) => frame.stage === 'revoked.settled')).toMatchObject({ cancelDisabled: true })
})
