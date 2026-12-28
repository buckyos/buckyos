/**
 * Files: the navigation area's context menu, and mounts (a folder that is a
 * link to a network share or to a folder of the device).
 *
 * Runs on the mock backend (`src/app/filebrowser/mock/mounts.ts`): the scan
 * finds `NAS` (guest access), `STUDIO-PC` (account `alice`, any password but
 * "wrong") and a nameless server; folders of the device need the mock sudo
 * password (anything but "wrong"). Every scenario runs at desktop and at
 * phone width.
 */

import { expect, test, type Locator, type Page } from '@playwright/test'

const LAYOUTS = [
  { name: 'desktop', viewport: { width: 1440, height: 900 }, mobile: false },
  { name: 'phone', viewport: { width: 390, height: 844 }, mobile: true },
] as const

async function openFiles(page: Page, mobile: boolean, query = ''): Promise<Locator> {
  await page.goto(`/?scenario=normal${query}`)
  await page.getByTestId('desktop-app-files').click()
  const win = mobile ? page.getByTestId('filebrowser') : page.getByTestId('window-files')
  await expect(mobile ? win : win.getByTestId('filebrowser')).toBeVisible()
  return win
}

async function places(win: Locator, mobile: boolean): Promise<Locator> {
  if (mobile) await win.page().getByTestId('mobile-header-list').click()
  return win.getByTestId('files-places')
}

const item = (win: Locator, name: string) => win.locator('[data-item-key]').filter({ hasText: name }).first()

/** Right click with a mouse, long press with a finger. */
async function openMenu(page: Page, target: Locator, mobile: boolean) {
  if (!mobile) return target.click({ button: 'right' })
  const box = (await target.boundingBox())!
  const point = { x: box.x + box.width / 2, y: box.y + box.height / 2 }
  await target.dispatchEvent('pointerdown', { pointerType: 'touch', clientX: point.x, clientY: point.y, bubbles: true })
  await page.waitForTimeout(650)
  await target.dispatchEvent('pointerup', { pointerType: 'touch', clientX: point.x, clientY: point.y, bubbles: true })
}

/** A menu entry: a popup item on the desktop, a sheet row on the phone. */
const menuItem = (page: Page, mobile: boolean, name: string | RegExp) =>
  mobile ? page.getByRole('button', { name, exact: typeof name === 'string' }) : page.getByRole('menuitem', { name, exact: typeof name === 'string' })

/** Opens the wizard for the folder shown: the toolbar's New menu, or the phone's add sheet. */
async function openWizard(page: Page, win: Locator, mobile: boolean): Promise<Locator> {
  if (mobile) {
    await win.getByTestId('files-fab').click()
    await win.getByTestId('files-add-mount').click()
  } else {
    await win.getByRole('button', { name: 'New', exact: true }).click()
    await page.getByTestId('files-add-mount').click()
  }
  const wizard = win.getByTestId('mount-wizard')
  await expect(wizard).toBeVisible()
  return wizard
}

for (const layout of LAYOUTS) {
  test.describe(`Files navigation menu and mounts (${layout.name})`, () => {
    test.use({ viewport: layout.viewport, hasTouch: layout.mobile, isMobile: layout.mobile })

    test('places and folders of the navigation area have a context menu', async ({ page, context }) => {
      await context.grantPermissions(['clipboard-read', 'clipboard-write'])
      const win = await openFiles(page, layout.mobile)
      let panel = await places(win, layout.mobile)

      // A fixed place: open it, and on the desktop also in a tab or the other pane.
      await openMenu(page, panel.getByRole('button', { name: 'Library', exact: true }), layout.mobile)
      await expect(menuItem(page, layout.mobile, 'Open')).toBeVisible()
      await expect(menuItem(page, layout.mobile, 'Copy path')).toBeVisible()
      if (layout.mobile) {
        await expect(menuItem(page, true, 'Open in new tab')).toHaveCount(0)
        await menuItem(page, true, 'Open').click()
      } else {
        await menuItem(page, false, 'Open in new tab').click()
        await expect(win.getByRole('tab')).toHaveCount(2)
        await expect(win.locator('main[data-pane="left"]')).toHaveAttribute('data-location', 'dfs:///srv/library')
      }

      // A folder of the tree: its own set of actions, on the folder that was pressed.
      if (layout.mobile) panel = await places(win, true)
      const home = panel.locator('[data-tree-url="dfs:///home"]')
      await panel.getByRole('button', { name: 'Expand Home' }).click()
      const documents = panel.locator('[data-tree-url="dfs:///home/Documents"]')
      await expect(documents).toBeVisible()
      await openMenu(page, documents, layout.mobile)
      for (const name of ['Open', 'New folder', 'Add mount…', 'Copy path', 'Add to favorites', 'Rename…', 'Permissions…', 'Delete']) {
        await expect(menuItem(page, layout.mobile, name)).toBeVisible()
      }
      await menuItem(page, layout.mobile, 'Add to favorites').click()
      const pin = panel.locator('[data-nav-url="dfs:///home/Documents"]')
      await expect(pin).toBeVisible()

      // New folder inside the pressed folder, without leaving the current one.
      await openMenu(page, documents, layout.mobile)
      await menuItem(page, layout.mobile, 'New folder').click()
      const prompt = win.getByTestId('name-prompt-dialog')
      await prompt.getByRole('textbox').fill('From the tree')
      await prompt.getByRole('button', { name: 'Create' }).click()
      await expect(prompt).toHaveCount(0)
      await panel.getByRole('button', { name: 'Expand Documents' }).click()
      const made = panel.locator('[data-tree-url="dfs:///home/Documents/From the tree"]')
      await expect(made).toBeVisible()

      // Rename keeps the favorite pointing at the folder.
      await openMenu(page, documents, layout.mobile)
      await menuItem(page, layout.mobile, 'Rename…').click()
      await prompt.getByRole('textbox').fill('Papers')
      await prompt.getByRole('button', { name: 'Rename' }).click()
      await expect(prompt).toHaveCount(0)
      await expect(panel.locator('[data-tree-url="dfs:///home/Papers"]')).toBeVisible()
      await expect(panel.locator('[data-nav-url="dfs:///home/Papers"]')).toBeVisible()
      await expect(pin).toHaveCount(0)

      // The favorite's own menu removes it.
      await openMenu(page, panel.locator('[data-nav-url="dfs:///home/Papers"]'), layout.mobile)
      await menuItem(page, layout.mobile, 'Remove from favorites').click()
      await expect(panel.locator('[data-nav-url="dfs:///home/Papers"]')).toHaveCount(0)

      // Delete asks first, then the folder leaves the tree.
      await panel.getByRole('button', { name: 'Expand Papers' }).click()
      const doomed = panel.locator('[data-tree-url="dfs:///home/Papers/From the tree"]')
      await openMenu(page, doomed, layout.mobile)
      await menuItem(page, layout.mobile, 'Delete').click()
      const confirm = page.getByTestId('delete-dialog')
      await expect(confirm).toContainText('From the tree')
      await confirm.getByRole('button', { name: /Permanently delete/ }).click()
      await expect(doomed).toHaveCount(0)

      // An export root is not renamed or deleted from here.
      await openMenu(page, home, layout.mobile)
      await expect(menuItem(page, layout.mobile, 'New folder')).toBeVisible()
      await expect(menuItem(page, layout.mobile, 'Rename…')).toHaveCount(0)
      await expect(menuItem(page, layout.mobile, 'Delete')).toHaveCount(0)
    })

    test('the wizard finds a share on the network and mounts it', async ({ page }) => {
      const win = await openFiles(page, layout.mobile)
      const wizard = await openWizard(page, win, layout.mobile)

      // The scan starts by itself and lists what answered.
      await expect(wizard.getByTestId('mount-host-192.168.1.20')).toContainText('NAS')
      await expect(wizard.getByTestId('mount-host-192.168.1.31')).toContainText('STUDIO-PC')
      await expect(wizard.getByTestId('mount-host-192.168.1.77')).toContainText('192.168.1.77')
      await expect(wizard.getByTestId('mount-submit')).toBeDisabled()

      // Server → share → folder; the address and the name follow.
      await wizard.getByTestId('mount-host-192.168.1.20').click()
      await expect(wizard.getByTestId('mount-entry-photo')).toBeVisible()
      await expect(wizard.getByTestId('mount-submit')).toBeDisabled()
      await wizard.getByTestId('mount-entry-photo').click()
      await expect(wizard.getByTestId('mount-address')).toHaveValue('smb://192.168.1.20/photo')
      await expect(wizard.getByTestId('mount-name')).toHaveValue('photo')
      await wizard.getByTestId('mount-entry-2024').click()
      await expect(wizard.getByTestId('mount-name')).toHaveValue('2024')
      await wizard.getByTestId('mount-up').click()
      await expect(wizard.getByTestId('mount-entry-Family')).toBeVisible()
      await expect(wizard.getByTestId('mount-summary')).toContainText('cyfs:///home/photo')
      await expect(wizard.getByTestId('mount-summary')).toContainText('smb://192.168.1.20/photo')
      await wizard.getByTestId('mount-submit').click()
      await expect(wizard).toHaveCount(0)

      // It is a folder here, marked as a mount, and what the share holds is inside.
      const mounted = item(win, 'photo')
      await expect(mounted).toBeVisible()
      await expect(mounted.locator('[data-file-visual="mount"]')).toHaveAttribute('data-mount-state', 'online')
      if (layout.mobile) await mounted.click()
      else await mounted.dblclick()
      await expect(item(win, 'Family')).toBeVisible()
      if (!layout.mobile) {
        await expect(win.locator('main[data-pane="left"]')).toHaveAttribute('data-location', 'dfs:///home/photo')
        // A mount is not added inside a mount.
        await win.getByRole('button', { name: 'New', exact: true }).click()
        await page.getByTestId('files-add-mount').click()
        const again = win.getByTestId('mount-wizard')
        await again.getByTestId('mount-address').fill('smb://192.168.1.20/video')
        await again.getByTestId('mount-name').fill('video')
        await again.getByTestId('mount-submit').click()
        await expect(again.getByTestId('mount-error')).toHaveText('A mount cannot be placed inside another mount')
        await again.getByRole('button', { name: 'Cancel' }).click()
        await win.getByTestId('files-places').getByRole('button', { name: 'My files', exact: true }).click()
      } else {
        await page.getByTestId('mobile-header-back').click()
      }
      await expect(item(win, 'photo')).toBeVisible()

      // Removing it only takes the folder away; the tree shows it as a mount until then.
      const panel = await places(win, layout.mobile)
      // Having been inside the mount, the desktop tree already shows its ancestors.
      const expand = panel.getByRole('button', { name: 'Expand Home' })
      if (await expand.count()) await expand.click()
      const node = panel.locator('[data-tree-url="dfs:///home/photo"]')
      await expect(node.locator('[data-mount="true"]')).toBeVisible()
      await openMenu(page, node, layout.mobile)
      await expect(menuItem(page, layout.mobile, 'Delete')).toHaveCount(0)
      await expect(menuItem(page, layout.mobile, 'Add mount…')).toHaveCount(0)
      await menuItem(page, layout.mobile, 'Remove mount…').click()
      const confirm = win.getByTestId('files-transfer-choice')
      await expect(confirm).toContainText('smb://192.168.1.20/photo')
      await confirm.getByRole('button', { name: 'Remove mount' }).click()
      await expect(node).toHaveCount(0)
      if (layout.mobile) await page.getByTestId('mobile-header-back').click()
      await expect(item(win, 'photo')).toHaveCount(0)
    })

    test('a server that wants an account, an address typed by hand, and a name that is taken', async ({ page }) => {
      const win = await openFiles(page, layout.mobile)
      const wizard = await openWizard(page, win, layout.mobile)
      await wizard.getByTestId('mount-host-192.168.1.31').click()

      const account = wizard.getByTestId('mount-account')
      await expect(account).toContainText('192.168.1.31')
      await account.getByTestId('mount-username').fill('alice')
      await account.getByTestId('mount-password').fill('wrong')
      await account.getByTestId('mount-connect').click()
      await expect(wizard.getByTestId('mount-error')).toHaveText('The server did not accept this account or password')
      await account.getByTestId('mount-password').fill('secret')
      await account.getByTestId('mount-connect').click()
      await expect(wizard.getByTestId('mount-entry-Projects')).toBeVisible()
      await expect(wizard.getByTestId('mount-error')).toHaveCount(0)
      await wizard.getByTestId('mount-entry-Projects').click()
      await expect(wizard.getByTestId('mount-name')).toHaveValue('Projects')

      // A name already in the folder is refused at the name field.
      await wizard.getByTestId('mount-name').fill('Documents')
      await wizard.getByTestId('mount-submit').click()
      await expect(wizard.getByTestId('mount-name-error')).toHaveText('This name already exists here')
      await wizard.getByTestId('mount-name').fill('Studio projects')
      await wizard.getByTestId('mount-submit').click()
      await expect(wizard).toHaveCount(0)
      await expect(item(win, 'Studio projects')).toBeVisible()

      // An address can be typed and mounted without looking at it first.
      const typed = await openWizard(page, win, layout.mobile)
      await typed.getByTestId('mount-address').fill('\\\\nas\\video')
      await typed.getByTestId('mount-name').fill('Films')
      await expect(typed.getByTestId('mount-summary')).toContainText('smb://nas/video')
      await typed.getByTestId('mount-submit').click()
      await expect(typed).toHaveCount(0)
      await expect(item(win, 'Films')).toBeVisible()

      // An address nobody answers at.
      const lost = await openWizard(page, win, layout.mobile)
      await lost.getByTestId('mount-address').fill('smb://10.9.9.9/x')
      await lost.getByTestId('mount-go').click()
      await expect(lost.getByTestId('mount-error')).toHaveText('No file server answers at this address')
    })

    test('a folder of the device is mounted after the sudo password', async ({ page }) => {
      const win = await openFiles(page, layout.mobile)
      const wizard = await openWizard(page, win, layout.mobile)
      await wizard.getByTestId('mount-tab-file').click()
      const password = page.getByRole('textbox', { name: 'Password' })
      await password.fill('wrong')
      await page.keyboard.press('Enter')
      await expect(page.getByText(/Incorrect password/)).toBeVisible()
      await password.fill('secret')
      await page.keyboard.press('Enter')
      await expect(password).toHaveCount(0)

      await expect(wizard.getByTestId('mount-address')).toHaveValue('file:///')
      await wizard.getByTestId('mount-entry-mnt').click()
      await wizard.getByTestId('mount-entry-disk1').click()
      await expect(wizard.getByTestId('mount-address')).toHaveValue('file:///mnt/disk1')
      await expect(wizard.getByTestId('mount-name')).toHaveValue('disk1')
      await expect(wizard.getByTestId('mount-entry-Photos')).toBeVisible()
      await wizard.getByTestId('mount-submit').click()
      await expect(wizard).toHaveCount(0)
      const mounted = item(win, 'disk1')
      await expect(mounted.locator('[data-file-visual="mount"]')).toBeVisible()

      // Its own menu removes the mount; "Delete" is not offered for it.
      if (layout.mobile) {
        await mounted.getByRole('button', { name: /More/ }).first().click()
      } else {
        await mounted.click({ button: 'right' })
      }
      await expect(menuItem(page, layout.mobile, 'Delete')).toHaveCount(0)
      await menuItem(page, layout.mobile, 'Remove mount…').click()
      await win.getByTestId('files-transfer-choice').getByRole('button', { name: 'Remove mount' }).click()
      await expect(item(win, 'disk1')).toHaveCount(0)
    })

    test('a share that is not connected can be connected again', async ({ page }) => {
      const win = await openFiles(page, layout.mobile, '&fbMount=offline')
      const offline = item(win, 'NAS backup')
      await expect(offline.locator('[data-file-visual="mount"]')).toHaveAttribute('data-mount-state', 'offline')
      // Going into it says so instead of showing an empty folder.
      if (layout.mobile) await offline.click()
      else await offline.dblclick()
      const notice = win.getByTestId('filebrowser-mount-offline')
      await expect(notice).toContainText('The mounted folder is not connected')
      await expect(notice.getByRole('button', { name: 'Retry' })).toBeVisible()
      if (layout.mobile) await page.getByTestId('mobile-header-back').click()
      else await win.getByRole('button', { name: 'back', exact: true }).click()
      if (layout.mobile) await offline.getByRole('button', { name: /More/ }).first().click()
      else await offline.click({ button: 'right' })
      await menuItem(page, layout.mobile, 'Reconnect…').click()
      const dialog = win.getByTestId('mount-reconnect')
      await expect(dialog).toContainText('smb://192.168.1.20/backup')
      await expect(dialog.getByTestId('mount-reconnect-error')).toBeVisible()
      await dialog.getByTestId('mount-change-account').click()
      await dialog.getByTestId('mount-username').fill('alice')
      await dialog.getByTestId('mount-password').fill('wrong')
      await dialog.getByTestId('mount-reconnect-submit').click()
      await expect(dialog.getByTestId('mount-reconnect-error')).toHaveText('The server did not accept this account or password')
      await dialog.getByTestId('mount-password').fill('secret')
      await dialog.getByTestId('mount-reconnect-submit').click()
      await expect(dialog).toHaveCount(0)
      await expect(item(win, 'NAS backup').locator('[data-file-visual="mount"]')).toHaveAttribute('data-mount-state', 'online')
    })

    test('nothing found on the network, and a device that cannot list shares', async ({ page }) => {
      const win = await openFiles(page, layout.mobile, '&fbMount=nolan')
      const wizard = await openWizard(page, win, layout.mobile)
      await expect(wizard.getByTestId('mount-no-servers')).toContainText('192.168.1.0/24')
      await wizard.getByTestId('mount-scan').click()
      await expect(wizard.getByTestId('mount-no-servers')).toBeVisible()

      const other = await openFiles(page, layout.mobile, '&fbMount=noshares')
      const second = await openWizard(page, other, layout.mobile)
      await second.getByTestId('mount-host-192.168.1.20').click()
      await expect(second.getByTestId('mount-error')).toContainText('smb://server/share')
      await second.getByTestId('mount-address').fill('smb://192.168.1.20/photo')
      await second.getByTestId('mount-go').click()
      await expect(second.getByTestId('mount-entry-2024')).toBeVisible()
      await expect(second.getByTestId('mount-submit')).toBeEnabled()
    })
  })
}
