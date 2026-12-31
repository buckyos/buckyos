import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from '../fixtures/desktop'

test.use({
  viewport: { width: 390, height: 844 },
  hasTouch: true,
  isMobile: true,
})

function trackConsoleErrors(page: Page): string[] {
  const errors: string[] = []
  page.on('console', (message) => {
    if (message.type() === 'error') errors.push(message.text())
  })
  page.on('pageerror', (error) => errors.push(error.message))
  return errors
}

test('the phone header shows both count badges without clipping them or covering the icons', async ({ page }) => {
  await page.setViewportSize({ width: 402, height: 691 })
  await page.goto('/?scenario=normal')

  for (const tray of ['messages', 'notifications']) {
    const button = page.getByTestId(`status-tray-${tray}-button`)
    const badge = button.getByTestId(`status-tray-${tray}-badge`)
    await expect(badge).toBeVisible()
    const visible = await badge.evaluate((node) => {
      const { top, bottom, left, right } = node.getBoundingClientRect()
      const x = (left + right) / 2
      const y = (top + bottom) / 2
      return [[x, top + 1], [x, bottom - 1], [left + 1, y], [right - 1, y]]
        .every(([px, py]) => document.elementFromPoint(px, py) === node)
    })
    expect(visible).toBe(true)
    const icon = await button.locator('svg').boundingBox()
    const count = await badge.boundingBox()
    expect(count!.y + count!.height).toBeLessThanOrEqual(icon!.y)
    await badge.tap()
    await expect(page.getByTestId(`status-tray-${tray}-panel`)).toBeVisible()
    await page.keyboard.press('Escape')
  }
})

test('message tray lists unread conversations, hides their content on request and opens the session', async ({ page }) => {
  const errors = trackConsoleErrors(page)
  await page.goto('/?scenario=normal')

  const button = page.getByTestId('status-tray-messages-button')
  const badge = page.getByTestId('status-tray-messages-badge')
  await expect(badge).toBeVisible()
  const unread = Number(await badge.textContent())
  expect(unread).toBeGreaterThan(0)
  // The red count of messages, not the blue one of notifications.
  expect(await badge.evaluate((node) => getComputedStyle(node).backgroundColor)).not.toBe(
    await page.getByTestId('status-tray-notifications-badge').evaluate((node) => getComputedStyle(node).backgroundColor),
  )

  await button.click()
  const panel = page.getByTestId('status-tray-messages-panel')
  await expect(panel).toBeVisible()
  const alice = panel.getByTestId('tray-message-row').filter({ hasText: 'Alice Chen' })
  await expect(alice.getByTestId('tray-row-text')).toHaveText('And the brief for Friday.')
  // System notifications are counted by the bell, not here.
  await expect(panel.getByText('System notifications')).toHaveCount(0)

  // Content hidden: who wrote and how many, nothing more; kept across reloads.
  await panel.getByTestId('tray-preview-toggle').click()
  await expect(alice.getByTestId('tray-row-text')).toHaveText('1 new message')
  await page.reload()
  await page.getByTestId('status-tray-messages-button').click()
  const reloadedAlice = page.getByTestId('status-tray-messages-panel').getByTestId('tray-message-row').filter({ hasText: 'Alice Chen' })
  await expect(reloadedAlice.getByTestId('tray-row-text')).toHaveText('1 new message')

  await reloadedAlice.click()
  // Over the home, as the app opens from its icon: the taskbar switches to and from it.
  const hub = page.locator('[data-window-id*="|messagehub|"]')
  await expect(hub.getByText('And the brief for Friday.').first()).toBeVisible()
  await expect(page).not.toHaveURL(/\/messagehub/)
  expect(errors).toEqual([])
})

test('the message preview setting lives in Settings > Notifications', async ({ page }) => {
  await page.goto('/?scenario=normal')
  await page.evaluate(() => window.localStorage.setItem('buckyos.desktop.messagePreview', 'hidden'))
  await page.reload()
  await page.getByTestId('status-tray-messages-button').click()
  const alice = page.getByTestId('tray-message-row').filter({ hasText: 'Alice Chen' })
  await expect(alice.getByTestId('tray-row-text')).toHaveText('1 new message')
  await page.keyboard.press('Escape')

  await openFromAllApps(page, 'settings')
  await page.getByText('Notifications', { exact: true }).first().click()
  const toggle = page.getByRole('switch', { name: 'Show message content in the status bar' })
  await expect(toggle).not.toBeChecked()
  await toggle.check()
  expect(await page.evaluate(() => window.localStorage.getItem('buckyos.desktop.messagePreview'))).toBe('shown')
})

test('the bell lists open notifications and opens their MessageHub card', async ({ page }) => {
  const errors = trackConsoleErrors(page)
  await page.goto('/?scenario=normal')

  const badge = page.getByTestId('status-tray-notifications-badge')
  await expect(badge).toBeVisible()
  await page.getByTestId('status-tray-notifications-button').click()
  const panel = page.getByTestId('status-tray-notifications-panel')
  const rows = panel.getByTestId('tray-notify-row')
  await expect(rows.first()).toBeVisible()
  await expect(badge).toHaveText(String(await rows.count()))
  // Closed notifications (dismissed, answered, expired) are not listed.
  await expect(panel.getByText('Disk space is low')).toHaveCount(0)
  await expect(panel.getByText('Needs your answer').first()).toBeVisible()

  const backup = rows.filter({ hasText: 'Backup finished' })
  await expect(backup).toHaveAttribute('data-notify-id', 'nt-app-backup')
  await backup.click()
  await expect(page.locator('[data-window-id*="|messagehub|"]').getByText('Backup finished').first()).toBeVisible()
  await expect(page).not.toHaveURL(/\/messagehub/)
  expect(errors.filter((text) => !text.includes('flushSync'))).toEqual([])
})

test('a download started in the Task Center shows its progress in the bell until dismissed', async ({ page }) => {
  test.setTimeout(60_000)
  const errors = trackConsoleErrors(page)
  await page.goto('/?scenario=normal')
  const badge = page.getByTestId('status-tray-notifications-badge')
  await expect(badge).toBeVisible()
  const before = Number(await badge.textContent())

  await page.goto('/taskcenter')
  await page.getByTestId('task-center-new-download').click()
  const submit = page.getByTestId('task-download-submit')
  await page.getByTestId('task-download-url').fill('ftp://example.com/a.iso')
  await expect(submit).toBeDisabled()
  await page.getByTestId('task-download-url').fill('https://example.com/files/release-notes.pdf')
  await submit.click()
  await expect(page.getByTestId('task-download-info')).toContainText('https://example.com/files/release-notes.pdf')

  await page.goto('/?scenario=normal')
  await expect(badge).toHaveText(String(before + 1))
  await page.getByTestId('status-tray-notifications-button').click()
  const row = page.getByTestId('tray-task-row').filter({ hasText: 'Download release-notes.pdf' })
  await expect(row).toHaveAttribute('data-state', 'running')
  await expect(row.getByRole('progressbar')).toBeVisible()

  await expect(row).toHaveAttribute('data-state', 'completed', { timeout: 20_000 })
  await expect(row.getByTestId('tray-row-text')).toHaveText('Completed')
  await expect(badge).toHaveText(String(before + 1))

  await row.getByRole('button', { name: 'Dismiss' }).click()
  await expect(row).toHaveCount(0)
  await expect(badge).toHaveText(String(before))
  expect(errors).toEqual([])
})

test('a running download opens its Task Center page, which can cancel it', async ({ page }) => {
  await page.goto('/taskcenter')
  await page.getByTestId('task-center-new-download').click()
  await page.getByTestId('task-download-url').fill('https://example.com/big/dataset.tar.gz')
  await page.getByTestId('task-download-submit').click()
  await expect(page.getByTestId('task-download-info')).toBeVisible()

  await page.goto('/?scenario=normal')
  await page.getByTestId('status-tray-notifications-button').click()
  const row = page.getByTestId('tray-task-row').filter({ hasText: 'Download dataset.tar.gz' })
  await row.getByRole('button').first().click()
  await expect(page.locator('[data-window-id*="|task-center|"]').getByTestId('task-download-info')).toContainText('dataset.tar.gz')
  await expect(page).not.toHaveURL(/\/taskcenter/)

  await page.getByTestId('task-cancel').click()
  await expect(page.getByText('Cancelled', { exact: true }).first()).toBeVisible()
  await page.goto('/?scenario=normal')
  await page.getByTestId('status-tray-notifications-button').click()
  await expect(page.getByTestId('tray-task-row').filter({ hasText: 'Download dataset.tar.gz' })).toHaveAttribute('data-state', 'canceled')
})
