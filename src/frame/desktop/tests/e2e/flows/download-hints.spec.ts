import { expect, test, type Page } from '@playwright/test'

test.use({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true })

const badge = (page: Page) => page.getByTestId('status-tray-notifications-badge')
const hints = (page: Page) => page.locator('aside[role=status]').filter({ has: page.getByTestId('tray-notify-row') })

async function desktop(page: Page) {
  await page.goto('/?scenario=normal')
  await expect(badge(page)).toBeVisible()
  return Number(await badge(page).textContent())
}

async function visibility(page: Page, state: 'hidden' | 'visible') {
  await page.evaluate(value => {
    Object.defineProperty(document, 'visibilityState', { value, configurable: true })
    document.dispatchEvent(new Event('visibilitychange'))
  }, state)
}

async function failure(page: Page, taskId: string, age = 0, deferred = false) {
  await page.evaluate(({ taskId, age, deferred }) => {
    const key = 'buckyos.messagehub.mock-notify.v1'
    const db = JSON.parse(localStorage.getItem(key)!)
    const id = 'failure-' + taskId
    const notice = structuredClone(db['nt-app-backup'])
    const now = Date.now()
    Object.assign(notice.view, {
      notify_id: id, url: '/messagehub?notify=' + id, level: 'timely', created_at_ms: deferred ? now : now - age,
      prompt: { title: 'Download failed', message: 'Open the task for details.', controls: [] },
      source: { event_type: 'task.failed', app_id: 'system:control-panel', subject_task_id: taskId,
        link: '/taskcenter?taskid=' + taskId, ...(deferred ? { occurred_at_ms: now - age } : {}) },
    })
    db[id] = notice
    localStorage.setItem(key, JSON.stringify(db))
  }, { taskId, age, deferred })
}

test('a resumed tab lists old and live failures from another browser without showing either hint', async ({ page }) => {
  const before = await desktop(page)
  await visibility(page, 'hidden')
  await failure(page, 'pc-old', 14 * 60_000)
  await failure(page, 'pc-live')
  await visibility(page, 'visible')
  await expect(badge(page)).toHaveText(String(before + 2))
  await page.getByTestId('status-tray-notifications-button').click()
  const panel = page.getByTestId('status-tray-notifications-panel')
  await expect(panel.getByText(/Download failed/)).toHaveCount(2)
  await expect(panel).not.toContainText('This browser')
  await expect(hints(page)).toHaveCount(0)
  await desktop(page)
  await expect(hints(page)).toHaveCount(0)
})

test('only a recent local failure pops up, shows safe details and opens its task', async ({ page }) => {
  await page.goto('/taskcenter')
  const link = 'https://example.com/s/private-token/d?password=private-password'
  await page.getByTestId('task-center-new-download').click()
  await page.getByTestId('task-download-url').fill(link)
  await page.getByTestId('task-download-filename').fill('report.pdf')
  await page.getByTestId('task-download-submit').click()
  await expect(page.getByTestId('task-download-info')).toContainText(link)
  const id = await page.evaluate(() => JSON.parse(localStorage.getItem('buckyos.desktop.mock-downloads.v1')!)[0].taskId as string)
  const before = await desktop(page)
  await failure(page, id, 14 * 60_000, true)
  await visibility(page, 'visible')
  await expect(badge(page)).toHaveText(String(before + 1))
  await expect(hints(page)).toHaveCount(0)

  const next = await page.evaluate(async () => {
    const { createDownloadTask } = await import('/src/api/downloads.ts')
    return createDownloadTask({ url: 'https://example.com/fail/second.zip?password=private-password' })
  })
  await failure(page, next)
  await visibility(page, 'visible')
  const hint = hints(page)
  await expect(hint).toContainText('second.zip')
  await expect(hint).toContainText('Task Center')
  await expect(hint).toContainText('This browser')
  await expect(hint.locator('time')).toBeVisible()
  await expect(hint).not.toContainText('private-')
  await hint.getByTestId('tray-notify-row').click()
  await expect(page.locator('[data-window-id*="|task-center|"]').getByTestId('task-download-info')).toContainText('second.zip')
})

test('opening a failure from the bell goes to its task and reads the notice, on the other tab too', async ({ page, context }) => {
  await page.goto('/taskcenter')
  await page.getByTestId('task-center-new-download').click()
  await page.getByTestId('task-download-url').fill('https://example.com/files/archive.zip')
  await page.getByTestId('task-download-filename').fill('archive.zip')
  await page.getByTestId('task-download-submit').click()
  await expect(page.getByTestId('task-download-info')).toContainText('archive.zip')
  const id = await page.evaluate(() => JSON.parse(localStorage.getItem('buckyos.desktop.mock-downloads.v1')!)[0].taskId as string)
  const before = await desktop(page)
  const other = await context.newPage()
  await desktop(other)
  // An old failure: listed by the bell, no hint.
  await failure(page, id, 14 * 60_000, true)
  await visibility(page, 'visible')
  await expect(badge(page)).toHaveText(String(before + 1))
  await expect(hints(page)).toHaveCount(0)
  await page.getByTestId('status-tray-notifications-button').click()
  await page.getByTestId('status-tray-notifications-panel').getByTestId('tray-notify-row').filter({ hasText: 'archive.zip' }).click()
  await expect(page.locator('[data-window-id*="|task-center|"]').getByTestId('task-download-info')).toContainText('archive.zip')
  // Opened is read: the row had shown what the notice says. The bell no longer lists it, here or on the other tab.
  expect(await page.evaluate(id => JSON.parse(localStorage.getItem('buckyos.messagehub.mock-notify.v1')!)['failure-' + id].notice, id)).toBe('read')
  for (const tab of [page, other]) {
    await desktop(tab)
    await tab.getByTestId('status-tray-notifications-button').click()
    const panel = tab.getByTestId('status-tray-notifications-panel')
    await expect(panel.getByTestId('tray-notify-row').first()).toBeVisible()
    await expect(panel.getByTestId('tray-notify-row').filter({ hasText: 'Download failed' })).toHaveCount(0)
  }
})

test('closing a hint keeps it open in the bell until acknowledged, including on another tab', async ({ page, context }) => {
  await desktop(page)
  const other = await context.newPage()
  await desktop(other)
  await visibility(other, 'hidden')
  const id = await page.evaluate(async () => {
    const { createDownloadTask } = await import('/src/api/downloads.ts')
    return createDownloadTask({ url: 'https://example.com/s/private-token/d?pwd=private-password', filename: 'notes.pdf' })
  })
  await failure(page, id)
  await visibility(page, 'visible')
  const hint = hints(page)
  await expect(hint).toContainText('notes.pdf')
  await expect(hint).not.toContainText('private-')
  await hint.getByRole('button', { name: 'Close', exact: true }).click()
  await page.getByTestId('status-tray-notifications-button').click()
  const row = page.getByTestId('status-tray-notifications-panel').getByTestId('tray-notify-row').filter({ hasText: 'notes.pdf' })
  await expect(row).toBeVisible()
  await expect(hint).toHaveCount(0)
  await row.locator('..').getByRole('button', { name: 'Got it' }).click()
  await expect(row).toHaveCount(0)
  await visibility(other, 'visible')
  await other.getByTestId('status-tray-notifications-button').click()
  await expect(other.getByTestId('tray-task-row').filter({ hasText: 'notes.pdf' })).toBeVisible()
  await expect(other.getByTestId('tray-notify-row').filter({ hasText: 'Download failed' })).toHaveCount(0)
  await expect(hints(other)).toHaveCount(0)
})

test('a share link stays private when a hint times out and the open notice remains', async ({ page }) => {
  await desktop(page)
  const id = await page.evaluate(async () => {
    const { createDownloadTask } = await import('/src/api/downloads.ts')
    return createDownloadTask({ url: 'https://example.com/s/private-token.zip?pwd=private-password' })
  })
  await failure(page, id)
  await visibility(page, 'visible')
  const hint = hints(page)
  await expect(hint).toContainText('#' + id.slice(-8))
  await expect(hint).not.toContainText('private-')
  await expect(hint).toHaveCount(0, { timeout: 10_000 })
  await page.getByTestId('status-tray-notifications-button').click()
  const panel = page.getByTestId('status-tray-notifications-panel')
  await expect(panel.getByTestId('tray-notify-row').filter({ hasText: 'Download failed' })).toBeVisible()
  await expect(hint).toHaveCount(0)
})
