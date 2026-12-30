import { expect, test, type Locator, type Page } from '@playwright/test'
import { pickLocal, pickZone, putZoneFile, selectDialog } from '../fixtures/selectDialog'
import { openFromAllApps } from '../fixtures/desktop'

/** A landscape picture drawn in the page, as a file the picker can take. */
async function landscapePicture(page: Page, name = 'sunset.jpg') {
  const base64 = await page.evaluate(() => {
    const canvas = document.createElement('canvas')
    canvas.width = 1200
    canvas.height = 800
    const context = canvas.getContext('2d')!
    context.fillStyle = '#1d3b6e'
    context.fillRect(0, 0, 1200, 400)
    context.fillStyle = '#e8875a'
    context.fillRect(0, 400, 1200, 400)
    return canvas.toDataURL('image/jpeg', 0.9).split(',')[1]
  })
  return { name, mimeType: 'image/jpeg', buffer: Buffer.from(base64, 'base64') }
}

const wallpaperLayer = (page: Page) => page.getByTestId('desktop-background').locator('.desktop-wallpaper-image')

/** The account's appearance state as the mock control panel holds it. */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
const accountAppearance = (page: Page): Promise<any> =>
  page.evaluate(() => JSON.parse(localStorage.getItem('buckyos.mock.desktop-state.appearance') ?? '{}'))

async function openSettings(page: Page, item?: string, windowsStorage?: 'shared' | 'split' | 'legacy') {
  await page.goto(`/?scenario=normal${windowsStorage ? `&windowsStorage=${windowsStorage}` : ''}`)
  await openFromAllApps(page, 'settings')
  const win = page.getByTestId('window-settings')
  await expect(win.getByTestId('settings-general-page')).toBeVisible()
  if (item) await win.getByRole('button', { name: item, exact: true }).click()
  return win
}

test.describe('settings', () => {
  test.beforeEach(async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 860 })
  })

  test('general: software and snapshot from the Zone, no intro block, no device info', async ({ page }) => {
    const win = await openSettings(page)
    await expect(win.getByTestId('settings-software-info')).toContainText('0.7.0')
    await expect(win.getByTestId('settings-system-snapshot')).toContainText('2 of 3 online')
    await expect(win.getByTestId('settings-system-snapshot')).toContainText('Storage Usage')
    await expect(win.getByTestId('settings-system-snapshot')).toContainText('2.4 TB / 6.4 TB (37%)')
    await expect(win.getByText('System information, device details, and support tools.')).toHaveCount(0)
    await expect(win.getByText('Device Info', { exact: true })).toHaveCount(0)

    const download = page.waitForEvent('download')
    await win.getByTestId('settings-export-system-info').click()
    expect((await download).suggestedFilename()).toMatch(/^buckyos-system-info-.*\.json$/)
  })

  test('Windows storage shows one data drive for shared WSLC storage and keeps the node total separate', async ({ page }) => {
    const win = await openSettings(page, undefined, 'shared')
    const disks = win.getByTestId('settings-system-snapshot').getByTestId('settings-disk-usage')
    const drive = disks.getByTestId('settings-data-volume')
    await expect(drive).toHaveCount(1)
    await expect(drive).toContainText('D:')
    await expect(drive).toContainText('WSLC')
    await expect(drive).toContainText('35.3 GiB available')
    await expect(drive).toContainText('115.2 GiB total')
    await expect(drive).not.toContainText('Low space')
    await expect(disks.getByText('2.7 TB / 3.2 TB (85%)').first()).toBeVisible()
    await expect(disks.getByText(/\bC:/)).toBeHidden()
    await disks.getByText('Node disk overview').click()
    await expect(disks.getByText(/\bC:/)).toBeVisible()
    await expect(disks.getByText('79.9 GiB / 115.2 GiB (69%)')).toBeVisible()
    await expect(disks.getByText(/\bH:/)).toBeVisible()

    await win.getByRole('button', { name: 'Storage', exact: true }).click()
    const storage = win.getByTestId('settings-storage-page').getByTestId('settings-disk-usage')
    await expect(storage.getByTestId('settings-data-volume')).toContainText('35.3 GiB available')
    await expect(win.getByTestId('settings-storage-total')).toContainText('kept by 5 apps')
  })

  test('Windows storage warns independently for separate data and WSLC drives in a mixed Zone', async ({ page }) => {
    const win = await openSettings(page, 'Storage', 'split')
    const disks = win.getByTestId('settings-storage-page').getByTestId('settings-disk-usage')
    const drives = disks.getByTestId('settings-data-volume')
    await expect(drives).toHaveCount(2)
    const data = drives.filter({ hasText: /\bD:/ })
    await expect(data).toContainText('Data drive')
    await expect(data).toContainText('Low space')
    const wslc = drives.filter({ hasText: /\bE:/ })
    await expect(wslc).toContainText('WSLC')
    await expect(wslc).toContainText('Almost full')
    await disks.getByText('Node disk overview').click()
    await expect(disks.getByText('ood2')).toBeVisible()
    await win.getByRole('button', { name: 'Developer Mode', exact: true }).click()
    const diagnostics = win.getByTestId('settings-dev-diagnostics')
    await expect(diagnostics).toContainText('Data drive D:')
    await expect(diagnostics).toContainText('WSLC E:')
  })

  test('Windows storage labels an older node’s aggregate without guessing the data drive', async ({ page }) => {
    const win = await openSettings(page, undefined, 'legacy')
    const disks = win.getByTestId('settings-system-snapshot').getByTestId('settings-disk-usage')
    await expect(disks).toContainText('Node disk overview')
    await expect(disks).toContainText('2.7 TB / 3.2 TB (85%)')
    await expect(disks.getByTestId('settings-data-volume')).toHaveCount(0)
  })

  test('search finds inner settings and retains compact icon-only selection', async ({ page }) => {
    const win = await openSettings(page)
    const search = win.getByRole('searchbox', { name: 'Search settings' })
    await search.fill('  ICON SIZE  ')
    const result = win.getByRole('button', { name: 'Appearance Desktop icon size' })
    await expect(result).toBeVisible()
    await result.click()
    await expect(win.getByTestId('settings-icon-size')).toBeVisible()
    await expect(result).toHaveAttribute('aria-current', 'page')
    await expect(result).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)')
    await search.fill('no-such-setting-xyz')
    await expect(win.getByText('No matching settings')).toBeVisible()
    await search.fill('')
    await expect(win.getByRole('button', { name: 'General', exact: true })).toBeVisible()
  })

  test('navigation names the Zone page "Zone Config"', async ({ page }) => {
    const win = await openSettings(page)
    await expect(win.getByRole('button', { name: 'Zone Config', exact: true })).toBeVisible()
    await expect(win.getByRole('button', { name: 'Zone Name & Icon' })).toHaveCount(0)
    await win.getByRole('button', { name: 'Zone Config', exact: true }).click()
    await expect(win.getByTestId('settings-zone-page')).toBeVisible()
  })

  test('appearance: font size changes labels, widgets and controls without resizing the icons', async ({ page }) => {
    const win = await openSettings(page)
    await win.getByRole('searchbox').fill('font size')
    await win.getByRole('button', { name: 'Appearance Font size' }).click()
    const sizes = win.getByRole('radiogroup', { name: 'Font size' })
    await expect(sizes.getByRole('radio')).toHaveCount(3)
    const standard = sizes.getByRole('radio', { name: /Standard/ })
    await expect(standard).toBeChecked()

    const tile = page.getByTestId('desktop-app-files')
    const label = tile.locator('.desktop-icon-label')
    const initial = await label.evaluate(el => parseFloat(getComputedStyle(el).fontSize))
    const icon = tile.locator('span').first()
    const width = await icon.evaluate(el => el.clientWidth)
    const note = page.locator('.cp-notepad').first()
    await expect(note).toHaveCSS('font-size', '13px')
    const weekday = page.locator('.cp-clock__weekday').first()
    const weekdaySize = await weekday.evaluate(el => parseFloat(getComputedStyle(el).fontSize))
    await standard.press('ArrowRight')
    await expect(sizes.getByRole('radio', { name: /^Large/ })).toBeChecked()
    await expect(note).toHaveCSS('font-size', '14.95px')
    await expect(note).toHaveCSS('line-height', '23px')
    await sizes.getByText('Extra large').click()
    await expect(note).toHaveCSS('font-size', '16.9px')
    expect(await weekday.evaluate(el => parseFloat(getComputedStyle(el).fontSize))).toBeCloseTo(weekdaySize * 1.3)
    await expect(win.getByTestId('settings-theme')).toHaveCSS('font-size', '20.8px')
    await expect(win.getByRole('heading', { name: 'Font size' })).toHaveCSS('font-size', '20.8px')
    expect(await label.evaluate(el => parseFloat(getComputedStyle(el).fontSize))).toBeCloseTo(initial * 1.3)
    expect(await icon.evaluate(el => el.clientWidth)).toBe(width)
    await expect(win.getByTestId('settings-icon-size')).toHaveValue('medium')

    await page.reload()
    await expect(note).toHaveCSS('font-size', '16.9px')
    const settings = await page.context().newPage()
    await settings.goto('/app/settings/appearance')
    const other = settings.getByRole('radiogroup', { name: 'Font size' })
    await expect(other.getByRole('radio', { name: /Extra large/ })).toBeChecked()
    await other.getByText('Standard').click()
    await expect(note).toHaveCSS('font-size', '13px')
    await settings.close()
  })

  test('appearance: font size works for this page when the browser cannot save it', async ({ page }) => {
    await page.goto('/app/settings/appearance')
    const section = page.getByTestId('settings-font-size')
    await expect(section).toBeVisible()
    await page.evaluate(() => {
      const save = Storage.prototype.setItem
      Storage.prototype.setItem = function (key, value) {
        if (key === 'buckyos.desktop.fontSize') throw new DOMException('Full', 'QuotaExceededError')
        save.call(this, key, value)
      }
    })
    await section.getByText('Large', { exact: true }).click()
    await expect(section.getByRole('alert')).toBeVisible()
    await expect(section.getByRole('heading')).toHaveCSS('font-size', '18.4px')
    await page.reload()
    await expect(section.getByRole('radio', { name: /Standard/ })).toBeChecked()
  })

  test('appearance: no session management; the icon size persists', async ({ page }) => {
    const win = await openSettings(page, 'Appearance')
    await expect(win.getByTestId('settings-appearance-page')).toBeVisible()
    await expect(win.getByText('Session Management')).toHaveCount(0)
    await expect(win.getByText('Current Session')).toHaveCount(0)

    await win.getByTestId('settings-icon-size').selectOption('large')
    await page.reload()
    await openFromAllApps(page, 'settings')
    await page.getByTestId('window-settings').getByRole('button', { name: 'Appearance', exact: true }).click()
    await expect(page.getByTestId('settings-icon-size')).toHaveValue('large')
  })

  test('appearance: a desktop picture with its fit and position is saved to the account', async ({ page }) => {
    const win = await openSettings(page, 'Appearance')
    const section = win.getByTestId('settings-wallpaper')
    await expect(section).toContainText('saved to your account')
    await expect(section).toContainText('Using the default background')
    await expect(page.getByTestId('desktop-background')).not.toHaveAttribute('data-wallpaper-mode')
    await expect(page.locator('main[data-wallpaper]')).toHaveCount(0)

    // From the Zone, the user's main file system: the picker shows pictures as a grid.
    await putZoneFile(page, '/home/Pictures/sunset.jpg', (await landscapePicture(page)).buffer, 'image/jpeg')
    await win.getByTestId('settings-wallpaper-choose').click()
    await pickZone(selectDialog(page), '/home/Pictures/sunset.jpg')
    await expect(selectDialog(page)).toHaveCount(0)
    await expect(section.getByTestId('settings-wallpaper-status')).toContainText('sunset.jpg · 1200 × 800')
    await expect(page.getByTestId('desktop-background')).toHaveAttribute('data-wallpaper-mode', 'fill')
    await expect(wallpaperLayer(page)).toHaveCSS('background-image', /^url\("blob:/)
    await expect(page.locator('main[data-wallpaper="image"]')).toHaveCount(1)
    await expect(section.getByTestId('settings-wallpaper-preview-phone').locator('.desktop-wallpaper-image')).toHaveCount(1)

    // Dragging the phone preview to the right brings the left of the picture into view.
    const phone = section.getByTestId('settings-wallpaper-preview-phone')
    const box = (await phone.boundingBox())!
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
    await page.mouse.down()
    await page.mouse.move(box.x + box.width / 2 + 30, box.y + box.height / 2, { steps: 5 })
    await page.mouse.up()
    await expect.poll(async () => Number((await wallpaperLayer(page).evaluate((el) => getComputedStyle(el).backgroundPositionX)).replace('%', ''))).toBeLessThan(50)
    await expect(section.getByTestId('settings-wallpaper-recenter')).toBeVisible()

    await section.getByTestId('settings-wallpaper-fit-tile').click()
    await expect(section.getByTestId('settings-wallpaper-fit-tile')).toHaveAttribute('aria-checked', 'true')
    await expect(page.getByTestId('desktop-background')).toHaveAttribute('data-wallpaper-mode', 'tile')
    await expect(wallpaperLayer(page)).toHaveCSS('background-repeat', 'repeat')
    await expect(section.getByTestId('settings-wallpaper-tile-scale')).toBeAttached()

    // The account (the mock control-panel state) now holds the picture and its fit.
    await expect.poll(() => accountAppearance(page)).toMatchObject({
      wallpaper: {
        fit: 'tile',
        image: { ref: expect.stringMatching(/^obj:\/\/bucket\/user\/control-panel\/alice\/wallpapers\/[0-9a-f]{32}\.jpg$/), width: 1200, height: 800, name: 'sunset.jpg' },
      },
    })
    expect((await accountAppearance(page)).wallpaper.focusX).toBeLessThan(50)

    await page.reload()
    await expect(page.getByTestId('desktop-background')).toHaveAttribute('data-wallpaper-mode', 'tile')
    await expect(wallpaperLayer(page)).toHaveCSS('background-image', /^url\("blob:/)

    await openFromAllApps(page, 'settings')
    await page.getByTestId('window-settings').getByRole('button', { name: 'Appearance', exact: true }).click()
    await expect(page.getByTestId('settings-wallpaper-fit-tile')).toHaveAttribute('aria-checked', 'true')
    await page.getByTestId('settings-wallpaper-reset').click()
    await expect(page.getByTestId('settings-wallpaper')).toContainText('Using the default background')
    await expect(page.getByTestId('desktop-background')).not.toHaveAttribute('data-wallpaper-mode')
    await expect(page.locator('main[data-wallpaper]')).toHaveCount(0)
    await expect.poll(async () => (await accountAppearance(page)).wallpaper.image).toBeNull()
  })

  test('appearance follows the account: another device gets the theme, icon size and picture back', async ({ page }) => {
    const win = await openSettings(page, 'Appearance')
    await win.getByTestId('settings-theme').selectOption('dark')
    await win.getByTestId('settings-icon-size').selectOption('large')
    // From this device, through the picker's "This device".
    await win.getByTestId('settings-wallpaper-choose').click()
    await pickLocal(page, await landscapePicture(page))
    await win.getByTestId('settings-wallpaper-fit-fit').click()
    await expect.poll(() => accountAppearance(page)).toMatchObject({ theme: 'dark', iconSize: 'large', wallpaper: { fit: 'fit', image: { name: 'sunset.jpg' } } })

    // A new device: nothing of this page's own is left, only the account (which the mock keeps in the browser).
    await page.evaluate(() => {
      for (const key of Object.keys(localStorage)) {
        if (!key.startsWith('buckyos.mock.')) localStorage.removeItem(key)
      }
    })
    await page.reload()
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark')
    await expect(page.getByTestId('desktop-background')).toHaveAttribute('data-wallpaper-mode', 'fit')
    await expect(wallpaperLayer(page)).toHaveCSS('background-image', /^url\("blob:/)
    await openFromAllApps(page, 'settings')
    await page.getByTestId('window-settings').getByRole('button', { name: 'Appearance', exact: true }).click()
    await expect(page.getByTestId('settings-icon-size')).toHaveValue('large')
    await expect(page.getByTestId('settings-wallpaper-status')).toContainText('sunset.jpg')

    // A change on one device reaches the account; the message preview stays a choice of this device.
    await page.getByTestId('settings-theme').selectOption('light')
    await expect.poll(async () => (await accountAppearance(page)).theme).toBe('light')
    expect(Object.keys(await accountAppearance(page))).not.toContain('messagePreview')
  })

  test('appearance: the Zone color and the mobile feed are saved to the account and come back on another device', async ({ page }) => {
    const win = await openSettings(page, 'Appearance')
    const preview = win.getByTestId('settings-accent-preview')
    await expect(preview).toHaveAttribute('data-accent', '')
    await expect(win.getByTestId('settings-accent-reset')).toHaveCount(0)
    const pageAccent = () => page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue('--cp-accent'))
    const base = await pageAccent()

    await win.getByTestId('settings-accent-b8437f').click()
    await expect(win.getByTestId('settings-accent-b8437f')).toHaveAttribute('aria-pressed', 'true')
    await expect(preview).toHaveAttribute('data-accent', '#b8437f')
    await expect(win.getByTestId('settings-accent-dot')).toHaveCSS('background-color', 'rgb(184, 67, 127)')
    await win.getByTestId('settings-mobile-feed').selectOption('activity')
    await expect.poll(() => accountAppearance(page)).toMatchObject({ accent: '#b8437f', mobileFeed: 'activity' })
    // It marks the Zone; the theme's own colours do not change.
    expect(await pageAccent()).toBe(base)

    const code = win.getByTestId('settings-accent-code')
    await code.fill('#33')
    await expect(win.getByText('Enter a color such as #3366cc.')).toBeVisible()
    expect((await accountAppearance(page)).accent).toBe('#b8437f')
    await code.fill('3366CC')
    await expect(preview).toHaveAttribute('data-accent', '#3366cc')
    await expect.poll(async () => (await accountAppearance(page)).accent).toBe('#3366cc')

    await page.evaluate(() => {
      for (const key of Object.keys(localStorage)) {
        if (!key.startsWith('buckyos.mock.')) localStorage.removeItem(key)
      }
    })
    await page.reload()
    await openFromAllApps(page, 'settings')
    await page.getByTestId('window-settings').getByRole('button', { name: 'Appearance', exact: true }).click()
    await expect(page.getByTestId('settings-accent-preview')).toHaveAttribute('data-accent', '#3366cc')
    await expect(page.getByTestId('settings-mobile-feed')).toHaveValue('activity')

    await page.getByTestId('settings-accent-reset').click()
    await expect(page.getByTestId('settings-accent-preview')).toHaveAttribute('data-accent', '')
    await expect.poll(async () => (await accountAppearance(page)).accent).toBeNull()
  })

  test('notifications: each app that declares them has a switch; a failed or undeclared one says so', async ({ page }) => {
    const win = await openSettings(page, 'Notifications')
    const notes = win.getByTestId('notify-app-notes.example.com@alice')
    await expect(notes).toContainText('Last sent')
    const toggle = notes.getByRole('switch', { name: 'Notifications from Notes' })
    await expect(toggle).toBeChecked()
    await toggle.click()
    await expect(toggle).not.toBeChecked()
    await expect(toggle).toBeEnabled()
    await win.getByRole('button', { name: 'Appearance', exact: true }).click()
    await win.getByRole('button', { name: 'Notifications', exact: true }).click()
    await expect(toggle).not.toBeChecked()

    const legacy = win.getByTestId('notify-app-legacy.example.com@alice')
    await expect(legacy).toContainText('does not declare notifications')
    await expect(legacy.getByRole('switch')).toBeDisabled()
    const gone = win.getByTestId('notify-app-weather.example.com@alice')
    await expect(gone).toContainText('Uninstalled')
    await expect(gone.getByRole('switch')).toHaveCount(0)
    await expect(win.getByRole('switch', { name: 'Show message content in the status bar' })).toBeVisible()
  })

  test('appearance: a file that is not a picture is refused and the background is kept', async ({ page }) => {
    const win = await openSettings(page, 'Appearance')
    // The picker only takes pictures: a text file is refused there and the picker stays open.
    await win.getByTestId('settings-wallpaper-choose').click()
    await pickLocal(page, { name: 'notes.txt', mimeType: 'text/plain', buffer: Buffer.from('hello') })
    await expect(selectDialog(page).getByTestId('select-notice')).toContainText('notes.txt')
    await pickLocal(page, { name: 'broken.png', mimeType: 'image/png', buffer: Buffer.from('not a png') })
    await expect(win.getByTestId('settings-wallpaper').getByRole('alert')).toContainText('could not be read')
    await expect(page.getByTestId('desktop-background')).not.toHaveAttribute('data-wallpaper-mode')
  })

  test('storage: what each app keeps; an uninstalled app leaves its data until it is deleted', async ({ page }) => {
    const win = await openSettings(page, 'Storage')
    const storage = win.getByTestId('settings-storage')
    await expect(storage.getByTestId('settings-storage-total')).toContainText('kept by 5 apps')
    const notes = storage.getByTestId('settings-storage-app-notes.alice.bns.did')
    await expect(notes).toContainText('Uninstalled')
    await expect(notes).toContainText('Documents')
    const collected = storage.getByTestId('settings-storage-app-msg-center')
    await expect(collected).toContainText('Collected')
    await expect(collected.getByRole('button', { name: 'Delete' })).toHaveCount(0)

    await notes.getByTestId('settings-storage-delete-user/notes.alice.bns.did/alice/notes').click()
    await expect(notes).toContainText('This cannot be undone')
    await notes.getByTestId('settings-storage-confirm-user/notes.alice.bns.did/alice/notes').click()
    await expect(storage.getByTestId('settings-storage-bucket-user/notes.alice.bns.did/alice/notes')).toHaveCount(0)
    await expect(storage.getByTestId('settings-storage-bucket-user/notes.alice.bns.did/alice/index')).toBeVisible()
  })

  test('storage: an admin sees what the Zone’s services keep for everyone, apart from any user', async ({ page }) => {
    const win = await openSettings(page, 'Storage')
    const zone = win.getByTestId('settings-storage-zone')
    // Empty buckets say nothing (workflow's scratch); an undeclared one is flagged.
    await expect(zone.getByTestId('settings-storage-zone-total')).toContainText('kept by 4 services')
    const messages = zone.getByTestId('settings-storage-zone-service-msg-center')
    await expect(messages.getByTestId('settings-storage-bucket-zone/msg-center/_/messages')).toContainText('381 items')
    await expect(messages.getByTestId('settings-storage-bucket-zone/msg-center/_/attachments')).toContainText('App data')
    await expect(zone.getByTestId('settings-storage-zone-service-workflow')).toHaveCount(0)
    await expect(zone.getByTestId('settings-storage-zone-service-homestation')).toContainText('No longer used by the app')
    // Nothing here is the viewer's to delete.
    await expect(zone.getByRole('button', { name: 'Delete' })).toHaveCount(0)
    // The user's own section still counts only the user's buckets.
    await expect(win.getByTestId('settings-storage').getByTestId('settings-storage-bucket-zone/msg-center/_/messages')).toHaveCount(0)
  })

  test('storage: an admin runs the content store cleanup by hand', async ({ page }) => {
    const win = await openSettings(page, 'Storage')
    const gc = win.getByTestId('settings-storage-gc')
    // What the background GC did lately, so that it can be seen running.
    await expect(gc).toContainText(/last run 1\d seconds ago/)
    const records = gc.getByTestId('settings-storage-gc-record')
    await expect(records).toHaveCount(2)
    await expect(records.first()).toContainText('Background')
    await expect(records.first()).toContainText('Freed 12 MB (23 items)')
    await expect(records.nth(1)).toContainText('2 expired holds released')

    await gc.getByTestId('settings-storage-gc-run').click()
    await expect(records).toHaveCount(3)
    await expect(records.first()).toContainText('Manual')
    await expect(records.first()).toContainText('Freed 184 MB (89 items)')
    await gc.getByTestId('settings-storage-gc-run').click()
    await expect(records.first()).toContainText('Nothing to clean up')
    await expect(records).toHaveCount(3)
  })

  test('agent runtimes: node policy, device issue and assignment, one Agent per device, revoke', async ({ page }) => {
    const win = await openSettings(page, 'Agent Runtimes')
    const runtimes = win.getByTestId('settings-agent-runtimes')
    const host = runtimes.getByTestId('settings-runtime-host')
    await expect(host).toContainText('Alice’s computer')
    await expect(host).toContainText('Open')
    await expect(host).toContainText('/home/alice · Read and write · ComputerUse: Screenshots and input')
    await expect(host).toContainText('Runs as the OS account chosen when the node was activated')

    // A second Agent of the same owner, to contend for the device.
    await page.evaluate(() => {
      const key = 'buckyos.mock.control-panel.v1'
      const state = JSON.parse(window.localStorage.getItem(key) ?? '{}')
      const coder = JSON.parse(JSON.stringify(state.agents[0]))
      Object.assign(coder, { agent_id: 'coder.alice', agent_did: 'did:bns:coder.alice', name: 'coder', profile: { display_name: 'Coder' }, idempotency_key: 'seed-coder' })
      Object.assign(coder.install, { agent_id: 'coder.alice', agent_did: 'did:bns:coder.alice' })
      state.agents.push(coder)
      window.localStorage.setItem(key, JSON.stringify(state))
    })

    await host.getByRole('button', { name: 'Edit', exact: true }).click()
    const edit = page.getByTestId('settings-runtime-edit')
    await expect(edit).toContainText('It cannot be changed here')
    await edit.getByLabel('Allowed working directories').fill('/home/alice\n/srv/data')
    await edit.getByRole('button', { name: 'Save', exact: true }).click()
    await expect(host).toContainText('/home/alice, /srv/data · Read and write · ComputerUse: Screenshots and input')

    await runtimes.getByTestId('settings-add-device').click()
    const addDevice = page.getByRole('dialog', { name: 'Add device' })
    await expect(addDevice.getByRole('button', { name: 'Generate URL' })).toBeDisabled()
    await expect(addDevice).toContainText('Shell commands retain the current OS user')
    await addDevice.getByLabel('Device name').fill('Agent laptop')
    await addDevice.getByLabel('Allowed working directories').fill('/home/alice/work')
    await addDevice.getByLabel('Permissions').click()
    await page.getByRole('option', { name: 'Read files only' }).click()
    await addDevice.getByLabel('Assign to Agent (optional)').click()
    await page.getByRole('option', { name: 'BuckyOS Assistant' }).click()
    await addDevice.getByRole('button', { name: 'Generate URL' }).click()
    const issued = page.getByRole('dialog', { name: 'Start your device' })
    await expect(issued.getByLabel('Startup command')).toHaveValue(/start-buckyos-agent-daemon.sh/)
    await issued.getByRole('button', { name: 'Close', exact: true }).click()

    const devices = runtimes.getByTestId('settings-runtime-devices')
    const device = devices.locator('[data-testid^="settings-runtime-exec-"]')
    await expect(device).toContainText('Agent laptop')
    await expect(device).toContainText('/home/alice/work · Read only · ComputerUse: Disabled')
    await expect(device.getByTestId('settings-runtime-assignment-assistant.alice')).toContainText('On')
    const stored = await page.evaluate(() => JSON.parse(window.localStorage.getItem('buckyos.mock.control-panel.v1') ?? '{}'))
    expect(stored.executor_devices[0].profiles.default).toEqual({ workdir_roots: ['/home/alice/work'], ops: ['open_stream', 'describe', 'read', 'stat', 'query', 'cancel'] })
    const runtimeId = `exec-${stored.executor_devices[0].executor_id}`
    expect(stored.agents[0].settings.runtimes[runtimeId]).toEqual({ enabled: true, target: { kind: 'executor', executor_id: stored.executor_devices[0].executor_id } })

    // The device is in use by the first Agent: the server refuses, the owner switches it over.
    await device.getByRole('button', { name: 'Assign to Agent', exact: true }).click()
    const assign = page.getByTestId('settings-runtime-assign')
    await assign.getByLabel('Agent', { exact: true }).click()
    await page.getByRole('option', { name: 'Coder' }).click()
    await assign.getByTestId('settings-runtime-assign-ok').click()
    await expect(assign).toContainText('This device is in use by BuckyOS Assistant')
    await assign.getByTestId('settings-runtime-assign-switch').click()
    await expect(assign).toHaveCount(0)
    await expect(device.getByTestId('settings-runtime-assignment-assistant.alice')).toContainText('Off')
    await expect(device.getByTestId('settings-runtime-assignment-coder.alice')).toContainText('On')

    await device.getByRole('button', { name: 'Unassign from BuckyOS Assistant' }).click()
    await page.getByTestId('settings-runtime-unassign-ok').click()
    await expect(device.getByTestId('settings-runtime-assignment-assistant.alice')).toHaveCount(0)

    await device.getByRole('button', { name: 'Revoke', exact: true }).click()
    const remove = page.getByTestId('settings-runtime-remove')
    await expect(remove).toContainText('It will be taken away from these Agents')
    await expect(remove).toContainText('Coder · using it now')
    await remove.getByTestId('settings-runtime-remove-ok').click()
    await expect(device).toContainText('Access revoked')
    await expect(device).toContainText('no Agent')
    await expect(device.getByRole('button', { name: 'Assign to Agent', exact: true })).toHaveCount(0)
    await device.getByRole('button', { name: 'Delete', exact: true }).click()
    await expect(page.getByTestId('settings-runtime-remove')).toContainText('No Agent is assigned to it')
    await page.getByTestId('settings-runtime-remove-ok').click()
    await expect(devices).toContainText('No device has been added yet')

    await host.getByRole('button', { name: 'Edit', exact: true }).click()
    await edit.getByRole('switch').click()
    await edit.getByRole('button', { name: 'Save', exact: true }).click()
    await expect(host).toContainText('Closed')
    await expect(host.getByRole('button', { name: 'Assign to Agent', exact: true })).toHaveCount(0)
  })

  test('cluster: devices with their hardware, certificates', async ({ page }) => {
    const win = await openSettings(page, 'Cluster Manager')
    const devices = win.getByTestId('settings-cluster-devices')
    await expect(devices.getByTestId('settings-device-ood1')).toContainText('This node')
    await expect(devices.getByTestId('settings-device-ood2')).toContainText('Online')
    await expect(devices.getByTestId('settings-device-laptop')).toContainText('Offline')

    await devices.getByTestId('settings-device-ood1').getByRole('button').first().click()
    const detail = devices.getByTestId('settings-device-detail-ood1')
    await expect(detail).toContainText('AMD Ryzen 7 5825U')
    await expect(detail).toContainText('Ubuntu 24.04.1 LTS')
    await expect(detail).toContainText('32 GB')

    await expect(devices.getByTestId('settings-add-device')).toHaveCount(0)

    await expect(win.getByTestId('settings-cluster-certificates')).toContainText('*.alice.web3.buckyos.ai')
    await expect(win.getByTestId('settings-cluster-certificates')).toContainText('ACME')
    await expect(win.getByTestId('settings-cluster-connectivity')).toContainText('sn.buckyos.ai')
  })

  test('privacy: public access, messaging, data and app access; no device permissions', async ({ page }) => {
    const win = await openSettings(page, 'Privacy')
    await expect(win.getByTestId('settings-privacy-public')).toContainText('Photo Gallery')
    await expect(win.getByTestId('settings-privacy-public')).toContainText('2026 家庭旅行计划')
    await expect(win.getByTestId('settings-privacy-messaging')).toContainText('2 blocked')
    await expect(win.getByTestId('settings-privacy-data')).toContainText('/srv/library/')
    await expect(win.getByTestId('settings-privacy-app-code-assistant@alice')).toContainText('/home/alice/projects')
    await expect(win.getByTestId('settings-privacy-agent-jarvis')).toContainText('telegram')
    await expect(win.getByText('Device & Capability Permissions')).toHaveCount(0)
  })

  test('developer: diagnostics, gateway config files and log download', async ({ page }) => {
    const win = await openSettings(page, 'Developer Mode')
    await expect(win.getByTestId('settings-dev-diagnostics')).toContainText('OOD nodes are reporting')
    await expect(win.getByTestId('settings-dev-diagnostics')).toContainText('TLS Certificate')

    const config = win.getByTestId('settings-dev-config')
    await config.getByRole('button', { name: 'node_gateway.json' }).click()
    await expect(config).toContainText('zone_tls')

    const download = page.waitForEvent('download')
    await win.getByTestId('settings-download-logs').click()
    expect((await download).suggestedFilename()).toBe('buckyos-logs-mock.txt')
    await expect(win.getByText('Coming soon')).toHaveCount(0)
  })
})

test.describe('settings on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

  test('appearance: font size falls back to standard and fits a narrow phone at the largest size', async ({ page }, testInfo) => {
    await page.setViewportSize({ width: 375, height: 812 })
    await page.addInitScript(() => {
      localStorage.setItem('buckyos.prototype.locale.v1', 'zh-CN')
      localStorage.setItem('buckyos.desktop.fontSize', 'unknown')
    })
    await page.goto('/app/settings/appearance')
    const sizes = page.getByRole('radiogroup', { name: '字体大小' })
    await expect(sizes.getByRole('radio', { name: /标准/ })).toBeChecked()
    await sizes.getByText('特大').tap()
    await expect(sizes.getByRole('radio', { name: /特大/ })).toBeChecked()
    await expect(page.getByRole('heading', { name: '字体大小' })).toHaveCSS('font-size', '20.8px')
    const appearance = page.getByTestId('settings-appearance-page')
    expect(await appearance.evaluate(el => {
      const scroller = el.closest('main')!
      return scroller.scrollWidth <= scroller.clientWidth
    })).toBe(true)
    await testInfo.attach('font-size', { body: await page.screenshot({ animations: 'disabled' }), contentType: 'image/png' })
    await page.getByTestId('settings-language').selectOption('de')
    await expect(page.getByRole('radiogroup', { name: 'Schriftgröße' })).toBeVisible()
    expect(await appearance.locator('figcaption').last().evaluate(el =>
      el.getBoundingClientRect().right <= el.closest('section')!.getBoundingClientRect().right,
    )).toBe(true)
  })

  test('appearance: extra large font size keeps two-line labels inside a small phone grid', async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 568 })
    await page.addInitScript(() => localStorage.setItem('buckyos.desktop.fontSize', 'extraLarge'))
    await page.goto('/?scenario=normal')
    const label = page.getByTestId('desktop-app-users-agents').locator('.desktop-icon-label')
    await expect(label).toHaveCSS('font-size', '14.3px')
    await expect(label).toBeInViewport({ ratio: 1 })
    expect(await label.evaluate(el => {
      const style = getComputedStyle(el)
      return el.clientHeight >= Math.floor(2 * parseFloat(style.lineHeight) + parseFloat(style.paddingTop))
        && el.getBoundingClientRect().bottom <= el.closest('button')!.getBoundingClientRect().bottom + 1
    })).toBe(true)
  })

  test('Windows storage in Chinese fits a phone when opened directly', async ({ page }, testInfo) => {
    await page.addInitScript(() => localStorage.setItem('buckyos.prototype.locale.v1', 'zh-CN'))
    await page.goto('/?scenario=normal&windowsStorage=shared')
    await openFromAllApps(page, 'settings')
    await page.getByTestId('settings-mobile-list').getByRole('button', { name: '存储空间', exact: true }).tap()
    const disks = page.getByTestId('settings-disk-usage')
    const drive = disks.getByTestId('settings-data-volume')
    await expect(drive).toContainText('数据盘 D:')
    await expect(drive).toContainText('可用 35.3 GiB / 共 115.2 GiB')
    await disks.getByText('节点磁盘总览').tap()
    await expect(disks.getByText(/\bH:/)).toBeVisible()
    expect(await disks.evaluate(el => el.scrollWidth <= el.clientWidth + 1)).toBe(true)
    await testInfo.attach('windows-storage', { body: await page.screenshot({ animations: 'disabled' }), contentType: 'image/png' })
  })

  test('appearance: the picture covers the home screen and its labels turn light', async ({ page }) => {
    await page.goto('/?scenario=normal')
    await openFromAllApps(page, 'settings')
    await page.getByRole('button', { name: 'Appearance' }).first().click()

    await expect(page.getByTestId('settings-wallpaper-preview-phone').locator('xpath=..')).toContainText('Phone · this screen')
    await putZoneFile(page, '/home/Pictures/sunset.jpg', (await landscapePicture(page)).buffer, 'image/jpeg')
    await page.getByTestId('settings-wallpaper-choose').tap()
    await pickZone(selectDialog(page), '/home/Pictures/sunset.jpg', true)
    await expect(page.getByTestId('settings-wallpaper-status')).toContainText('1200 × 800')
    await page.getByTestId('settings-wallpaper-fit-panorama').click()
    await page.getByRole('button', { name: 'Minimize' }).tap()

    await expect(page.getByTestId('desktop-background')).toHaveAttribute('data-wallpaper-mode', 'panorama')
    await expect(wallpaperLayer(page)).toHaveCSS('background-image', /^url\("blob:/)
    await expect(page.locator('.desktop-icon-label').first()).toHaveCSS('color', 'rgb(255, 255, 255)')
  })
})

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

test.describe('settings: the phone title row', () => {
  test.use({ viewport: { width: 375, height: 812 } })

  test('the list’s search and a page’s name are the row’s; the content starts below it', async ({ page }) => {
    await page.goto('/?scenario=normal')
    await openFromAllApps(page, 'settings')
    const content = page.locator('[data-window-content]')
    const title = page.getByTestId('mobile-header-title')
    await expect(title).toHaveText('Settings')
    await expect(page.getByTestId('mobile-header-avatar')).toBeVisible()
    // The list has no search box of its own.
    await expect(content.getByRole('searchbox')).toHaveCount(0)
    await expectOneTitleRow(page, content.getByRole('button', { name: 'General', exact: true }))

    await page.getByTestId('mobile-header-search-button').click()
    const search = page.getByRole('searchbox', { name: 'Search settings' })
    await search.fill('theme')
    const appearance = content.getByRole('button', { name: /^Appearance/ })
    await expect(appearance).toContainText('Theme & Language')
    await expect(content.getByRole('button', { name: 'General', exact: true })).toHaveCount(0)

    // A page: its name and Back are the row's.
    await appearance.click()
    await expect(title).toHaveText('Appearance')
    await expectOneTitleRow(page, content.locator('section').first())
    await page.getByTestId('mobile-header-back').click()
    // The search is still what was typed.
    await expect(search).toHaveValue('theme')
    await expect(appearance).toBeVisible()
    await page.getByRole('button', { name: 'Cancel', exact: true }).click()
    await expect(title).toHaveText('Settings')
    await expect(content.getByRole('button', { name: 'General', exact: true })).toBeVisible()
  })
})
