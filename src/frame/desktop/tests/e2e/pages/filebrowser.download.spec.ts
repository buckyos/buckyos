/**
 * Downloads of folders and of several items (UI_DATAMODEL.md §4.11): one ZIP in a browser (mock server, `?fbZip=`),
 * a folder of this device in the BuckyOS App (a stand-in for its bridge).
 */

import { expect, test, type Locator, type Page } from '@playwright/test'
import { putZoneFile } from '../fixtures/selectDialog'

const LAYOUTS = [
  { name: 'desktop', viewport: { width: 1440, height: 900 }, mobile: false },
  { name: 'phone', viewport: { width: 390, height: 844 }, mobile: true },
] as const

async function openFiles(page: Page, mobile = false, query = ''): Promise<Locator> {
  await page.goto(`/?scenario=normal${query}`)
  await page.getByTestId('desktop-app-files').click()
  const win = mobile ? page.getByTestId('filebrowser') : page.getByTestId('window-files')
  await expect(win.locator('[data-item-key]').filter({ hasText: 'Documents' }).first()).toBeVisible()
  return win
}
const cell = (win: Locator, name: string) => win.getByRole('cell', { name, exact: true })
const downloadItem = (page: Page) => page.getByRole('menuitem', { name: /^Download to this device/ })
async function select(win: Locator, ...names: string[]) {
  await cell(win, names[0]).click()
  for (const name of names.slice(1)) await cell(win, name).click({ modifiers: ['Control'] })
}
async function downloadSelected(page: Page, win: Locator, ...names: string[]) {
  await select(win, ...names)
  await cell(win, names[names.length - 1]).click({ button: 'right' })
  await downloadItem(page).click()
}

for (const layout of LAYOUTS) {
  test.describe(`one folder (${layout.name})`, () => {
    test.use({ viewport: layout.viewport, hasTouch: layout.mobile, isMobile: layout.mobile })

    test('is packed, downloaded and can be downloaded again', async ({ page }) => {
      const win = await openFiles(page, layout.mobile)
      const row = win.locator('[data-item-key]').filter({ hasText: 'Documents' }).first()
      if (layout.mobile) await row.getByRole('button', { name: 'More actions' }).click()
      else await row.click({ button: 'right' })
      const saved = page.waitForEvent('download')
      await (layout.mobile ? page.getByRole('button', { name: 'Download to this device' }) : downloadItem(page)).click()
      const panel = page.getByTestId('transfers-panel')
      await expect(panel).toContainText('Documents.zip')
      await expect(panel.getByTestId('download-packing')).toContainText('Packing')
      expect((await saved).suggestedFilename()).toBe('Documents.zip')
      const done = panel.getByTestId('download-done')
      await expect(done).toContainText('Done')
      const again = page.waitForEvent('download')
      await done.getByTestId('download-save').click()
      expect((await again).suggestedFilename()).toBe('Documents.zip')
      await done.getByRole('button', { name: 'Close' }).click()
      await expect(panel).toBeHidden()
    })
  })
}

test.describe('in a browser', () => {
  test.use({ viewport: { width: 1440, height: 900 } })

  test('several items become one ZIP named after the folder they are in', async ({ page }) => {
    const win = await openFiles(page)
    const saved = page.waitForEvent('download')
    await downloadSelected(page, win, 'Documents', 'Pictures')
    expect((await saved).suggestedFilename()).toBe('My files.zip')
  })

  test('what is not included is listed, and nothing is downloaded before the user agrees', async ({ page }) => {
    const win = await openFiles(page)
    await putZoneFile(page, '/home/Documents/denied-secret.txt', Buffer.from('x'))
    let downloads = 0
    page.on('download', () => { downloads += 1 })
    await downloadSelected(page, win, 'Documents')
    const review = page.getByTestId('download-review')
    await expect(review).toContainText('Not included: 1')
    await expect(review.getByTestId('download-issues')).toContainText('Documents/denied-secret.txt · You do not have access to this item')
    expect(downloads).toBe(0)
    const saved = page.waitForEvent('download')
    await review.getByRole('button', { name: 'Download without them' }).click()
    await saved
    await expect(page.getByTestId('download-done')).toContainText('Not included: 1')
  })

  test('a selection over the limit stops before it is packed', async ({ page }) => {
    const win = await openFiles(page, false, '&fbZip=large')
    await downloadSelected(page, win, 'Documents', 'Pictures')
    const failed = page.getByTestId('download-failed')
    await expect(failed.getByTestId('download-too-large')).toContainText(/This selection has \d+ items, .+ One ZIP holds up to 1 items and 1\.0 KB/)
    await expect(failed.getByTestId('download-save')).toHaveCount(0)
  })

  test('files over the limit are downloaded one by one', async ({ page }) => {
    const win = await openFiles(page, false, '&fbZip=large')
    await cell(win, 'Documents').dblclick()
    const files = win.locator('main[data-pane="left"] [data-item-key]').filter({ hasText: '.' })
    await expect(files.nth(1)).toBeVisible()
    await files.nth(0).click()
    await files.nth(1).click({ modifiers: ['Control'] })
    await files.nth(1).click({ button: 'right' })
    await downloadItem(page).click()
    await expect(win.getByTestId('batch-results')).toContainText('Downloads handed to the browser')
    await expect(page.getByTestId('transfers-panel')).toBeHidden()
  })

  test('packing can be cancelled', async ({ page }) => {
    const win = await openFiles(page)
    let downloads = 0
    page.on('download', () => { downloads += 1 })
    await downloadSelected(page, win, 'Documents')
    await page.getByTestId('download-packing').getByRole('button', { name: 'Cancel' }).click()
    await expect(page.getByTestId('download-cancelled')).toContainText('Cancelled')
    await page.waitForTimeout(3500)
    expect(downloads).toBe(0)
    await expect(page.getByTestId('download-cancelled')).toBeVisible()
  })

  test('without ZIPs on the server, selected folders say why they cannot be downloaded', async ({ page }) => {
    const win = await openFiles(page, false, '&fbZip=none')
    await select(win, 'Documents', 'Pictures')
    await cell(win, 'Pictures').click({ button: 'right' })
    await expect(downloadItem(page)).toBeDisabled()
    await expect(downloadItem(page)).toContainText('Browsers cannot download a folder. Open it and select its files')
  })
})

type AppState = Record<string, unknown> & { id: string }
type Bridge = { calls: { name: string; payload: unknown }[]; state: AppState | null; earlier: AppState[]; emit(change: Record<string, unknown>): void }

async function installApp(page: Page, capabilities: string[], earlier: AppState[] = []) {
  await page.addInitScript(([list, running]) => {
    const handlers = new Set<(payload: unknown) => void>()
    const bridge: Bridge = {
      calls: [], state: null, earlier: running as AppState[],
      emit(change) { bridge.state = { ...bridge.state!, ...change }; handlers.forEach((handler) => handler(bridge.state)) },
    }
    const counting = { id: 'd1', state: 'counting', items: 0, bytes: 0, doneItems: 0, doneBytes: 0, folder: 'Saved here' }
    Object.assign(window, {
      __bridge: bridge,
      BuckyApi: {
        env: { container: 'desktop-app', formFactor: 'desktop', platform: 'linux', clientVersion: '0.0.0', capabilities: list },
        on: (event: string, handler: (payload: unknown) => void) => { if (event === 'files.download') handlers.add(handler); return () => handlers.delete(handler) },
        call: async (name: string, payload: unknown) => {
          if (!name.startsWith('files.')) throw Object.assign(new Error('unsupported'), { code: 'unsupported' })
          bridge.calls.push({ name, payload })
          if (name === 'files.download.list') return bridge.earlier
          if (name === 'files.download.cancel') { bridge.emit({ state: 'cancelled' }); return null }
          if (name === 'files.download.dismiss') return null
          if (name !== 'files.download.state') bridge.state = { ...counting }
          return bridge.state
        },
      },
    })
  }, [capabilities, earlier] as const)
}
const emit = (page: Page, change: Record<string, unknown>) => page.evaluate((next) => (window as unknown as { __bridge: Bridge }).__bridge.emit(next), change)
const calls = (page: Page) => page.evaluate(() => (window as unknown as { __bridge: Bridge }).__bridge.calls)

test.describe('in the BuckyOS App', () => {
  test.use({ viewport: { width: 1440, height: 900 } })

  test('the App writes the selection into a folder and reports to the panel', async ({ page }) => {
    await installApp(page, ['files.download'])
    const win = await openFiles(page)
    await downloadSelected(page, win, 'Documents', 'Pictures')
    await expect(page.getByTestId('download-counting')).toContainText('Saved here')
    expect((await calls(page)).find((call) => call.name === 'files.download.start')?.payload).toEqual({ items: [{ path: '/home/Documents', name: 'Documents' }, { path: '/home/Pictures', name: 'Pictures' }] })
    await emit(page, { state: 'writing', items: 4, bytes: 4096, doneItems: 1, doneBytes: 1024 })
    await expect(page.getByTestId('download-writing')).toContainText('1.0 KB / 4.0 KB')
    await emit(page, { state: 'waiting' })
    await expect(page.getByTestId('download-waiting')).toContainText('Waiting for the connection')
    await emit(page, { state: 'failed', error: { code: 'incomplete' }, failed: [{ path: 'Documents/a.txt', reason: 'changing' }], canRetry: true })
    const failed = page.getByTestId('download-failed')
    await expect(failed).toContainText('Documents/a.txt · It keeps changing while it is read')
    await failed.getByRole('button', { name: 'Retry' }).click()
    await expect(page.getByTestId('download-counting')).toBeVisible()
    await emit(page, { state: 'done', items: 4, bytes: 4096, renamed: [{ from: 'Documents/CON', to: 'CON_' }], omitted: [{ path: 'Pictures/up', reason: 'directory_link' }] })
    const done = page.getByTestId('download-done')
    await expect(done).toContainText('Renamed for this device: 1')
    await expect(done).toContainText('Not included: 1')
    await expect(done.getByTestId('download-save')).toHaveCount(0)
    await done.getByRole('button', { name: 'Close' }).click()
    await expect(done).toHaveCount(0)
    expect((await calls(page)).at(-1)).toEqual({ name: 'files.download.dismiss', payload: { id: 'd1' } })
  })

  test('a download can be cancelled, and one started before Files was opened is shown', async ({ page }) => {
    await installApp(page, ['files.download'], [{ id: 'd0', state: 'writing', items: 2, bytes: 2048, doneItems: 0, doneBytes: 1024, folder: 'Earlier' }])
    const win = await openFiles(page)
    await expect(page.getByTestId('download-writing')).toContainText('Earlier')
    await downloadSelected(page, win, 'Documents')
    await page.getByTestId('download-counting').getByRole('button', { name: 'Cancel' }).click()
    await expect(page.getByTestId('download-cancelled')).toBeVisible()
    expect((await calls(page)).filter((call) => call.name === 'files.download.cancel')).toEqual([{ name: 'files.download.cancel', payload: { id: 'd1' } }])
  })

  test('an App that cannot write folders gets a ZIP', async ({ page }) => {
    await installApp(page, [])
    const win = await openFiles(page)
    const saved = page.waitForEvent('download')
    await downloadSelected(page, win, 'Documents')
    expect((await saved).suggestedFilename()).toBe('Documents.zip')
  })
})
