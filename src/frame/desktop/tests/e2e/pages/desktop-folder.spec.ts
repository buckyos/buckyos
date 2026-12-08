import { expect, test, type Page } from '@playwright/test'
import { MOCK_DESKTOP_FOLDER_KEY, openFromAllApps, seedDesktopFolder } from '../fixtures/desktop'

/** The mock Desktop folder (api/desktop_items_mock.ts): file name → entry. */
async function folderEntries(page: Page): Promise<Record<string, { kind: string; text?: string }>> {
  return page.evaluate((key) => JSON.parse(window.localStorage.getItem(key) ?? '{"entries":{}}').entries, MOCK_DESKTOP_FOLDER_KEY)
}

async function itemIds(page: Page) {
  return page
    .locator('[data-testid^="desktop-item-"]')
    .evaluateAll((elements) => elements.map((el) => el.getAttribute('data-testid')!.slice('desktop-item-'.length)).sort())
}

async function center(page: Page, testId: string) {
  const box = await page.getByTestId(testId).boundingBox()
  if (!box) throw new Error(`${testId} is not shown`)
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 }
}

test.describe('Desktop folder', () => {
  test.use({ viewport: { width: 1440, height: 900 } })

  test('a new account starts with the getting-started note, the default shortcuts and taskbar pins', async ({ page }) => {
    const consoleErrors: string[] = []
    page.on('console', (message) => { if (message.type() === 'error') consoleErrors.push(message.text()) })
    await page.goto('/?scenario=normal')

    // The note explains the first steps.
    const note = page.getByTestId('notepad-preview-Getting Started.widget')
    await expect(note).toContainText('Open AI Center and check that a model provider is available.')
    await expect(note).toContainText('Click My Agent to create your own Agent.')
    await expect(note).toContainText('Chat with your Agent in MessageHub.')
    await expect(page.locator('[data-widget-type="clock"]')).toBeVisible()
    // The system info card is added by hand (Add…, Settings → Appearance).
    await expect(page.getByTestId('system-info-widget')).toHaveCount(0)

    // Two rows of shortcuts to the right of the widgets.
    const rows = [
      ['agent-guide', 'messagehub'],
      ['files', 'aiworkspace', 'agent-browser'],
    ]
    const clock = await center(page, 'desktop-item-Clock.widget')
    let previousRowY = -Infinity
    for (const row of rows) {
      const points = await Promise.all(row.map((id) => center(page, `desktop-app-${id}`)))
      for (const point of points) expect(Math.abs(point.y - points[0].y)).toBeLessThan(2)
      for (let i = 1; i < points.length; i++) expect(points[i].x).toBeGreaterThan(points[i - 1].x)
      expect(points[0].x).toBeGreaterThan(clock.x)
      expect(points[0].y).toBeGreaterThan(previousRowY)
      previousRowY = points[0].y
    }

    // Apps without a shortcut are only under All apps, and everything fits on one screen.
    for (const id of ['diagnostics', 'systest', 'settings', 'ai-center', 'preview', 'workflow']) {
      await expect(page.getByTestId(`desktop-app-${id}`)).toHaveCount(0)
    }
    await expect(page.locator('.swiper-slide')).toHaveCount(1)

    // The desktop is the folder: every item is a file there.
    const entries = await folderEntries(page)
    expect(Object.keys(entries).sort()).toEqual([
      'AI Workspace.lnk', 'Agent Browser.lnk', 'Clock.widget', 'Files.lnk', 'Getting Started.widget', 'MessageHub.lnk', 'My Agent.lnk',
    ])
    expect(JSON.parse(entries['MessageHub.lnk'].text!)).toEqual({ app: 'messagehub' })

    // The taskbar pins MessageHub, AI Workspace, HomeStation and AI Center.
    await page.getByTestId('desktop-taskbar-avatar').click()
    const pinned = page.getByTestId('desktop-taskbar').getByRole('navigation').locator('[data-app-id]')
    await expect.poll(() => pinned.evaluateAll((buttons) => buttons.map((b) => b.getAttribute('data-app-id'))))
      .toEqual(['messagehub', 'aiworkspace', 'homestation', 'ai-center'])

    expect(consoleErrors).toEqual([])
  })

  test('the note and the default shortcuts are named in the account language', async ({ page }) => {
    await page.addInitScript(() => {
      if (!window.sessionStorage.getItem('locale-seeded')) {
        window.localStorage.setItem('buckyos.prototype.locale.v1', 'zh-CN')
        window.sessionStorage.setItem('locale-seeded', '1')
      }
    })
    await page.goto('/?scenario=normal')
    await expect(page.getByTestId('notepad-preview-使用说明.widget')).toContainText('点击 My Agent，创建你自己的 Agent')
    const names = Object.keys(await folderEntries(page))
    expect(names).toEqual(expect.arrayContaining(['时钟.widget', '使用说明.widget', '文件.lnk', 'MessageHub.lnk', 'Agent 浏览器.lnk']))
  })

  test('shortcuts are added from All apps and removed from the desktop; the folder keeps the change', async ({ page }) => {
    await page.goto('/?scenario=normal')

    await page.getByTestId('desktop-app-files').click({ button: 'right' })
    await page.getByTestId('desktop-menu-remove').click()
    await expect(page.getByTestId('desktop-app-files')).toHaveCount(0)
    await expect.poll(async () => Object.keys(await folderEntries(page))).not.toContain('Files.lnk')

    await page.getByTestId('desktop-taskbar-avatar').click()
    await page.getByTestId('taskbar-all-apps').click()
    await page.getByTestId('all-apps-item-diagnostics').click({ button: 'right' })
    await expect(page.getByTestId('taskbar-menu-desktop')).toHaveText('Add to desktop')
    await page.getByTestId('taskbar-menu-desktop').click()
    await expect(page.getByTestId('desktop-app-diagnostics')).toBeVisible()
    await expect.poll(async () => (await folderEntries(page))['Diagnostics.lnk']?.text).toContain('"app": "diagnostics"')

    // The same app offers removal once it is there.
    await page.getByTestId('all-apps-item-diagnostics').click({ button: 'right' })
    await expect(page.getByTestId('taskbar-menu-desktop')).toHaveText('Remove from desktop')
    await page.keyboard.press('Escape')

    await page.reload()
    await expect(page.getByTestId('desktop-app-diagnostics')).toBeVisible()
    await expect(page.getByTestId('desktop-app-files')).toHaveCount(0)
  })

  test('the note saves itself into its widget file when it loses the focus', async ({ page }) => {
    await page.goto('/?scenario=normal')
    await page.getByTestId('notepad-preview-Getting Started.widget').click()
    const editor = page.getByTestId('notepad-editor-Getting Started.widget')
    await expect(editor).toBeFocused()
    // No save button and no length counter: the note is just text.
    await expect(page.getByTestId('notepad-save-Getting Started.widget')).toHaveCount(0)
    await expect(page.getByTestId('desktop-item-Getting Started.widget')).not.toContainText('/2000')
    await editor.fill('Line one\nLine two')
    await editor.blur()
    await expect(page.getByTestId('notepad-preview-Getting Started.widget')).toHaveText('Line one\nLine two')
    await expect.poll(async () => JSON.parse((await folderEntries(page))['Getting Started.widget'].text!))
      .toEqual({ widget: 'notepad', text: 'Line one\nLine two' })
    await page.reload()
    await expect(page.getByTestId('notepad-preview-Getting Started.widget')).toHaveText('Line one\nLine two')

    // Escape also ends the edit and keeps what was written; an empty note is allowed.
    await page.getByTestId('notepad-preview-Getting Started.widget').click()
    await editor.fill('')
    await editor.press('Escape')
    await expect(editor).toHaveCount(0)
    await expect.poll(async () => JSON.parse((await folderEntries(page))['Getting Started.widget'].text!))
      .toEqual({ widget: 'notepad', text: '' })
    await expect(page.getByTestId('notepad-preview-Getting Started.widget')).toHaveText('Write a note…')
  })

  test('documents and folders in the Desktop folder show on the desktop and open in Files', async ({ page }) => {
    await seedDesktopFolder(page, { Files: 'files' }, {
      'Trip plan.md': { kind: 'file', size: 120, mtime: 1 },
      Projects: { kind: 'dir', size: 0, mtime: 1 },
      'Broken.lnk': { kind: 'file', size: 7, mtime: 1, text: 'garbage' },
    })
    await page.goto('/?scenario=normal')

    await expect(page.getByTestId('desktop-file-Trip plan.md')).toBeVisible()
    await expect(page.getByTestId('desktop-file-Projects')).toBeVisible()
    // A shortcut file that cannot be read is shown as the plain file it is.
    await expect(page.getByTestId('desktop-file-Broken.lnk')).toBeVisible()
    expect(await itemIds(page)).toEqual(['Broken.lnk', 'Files.lnk', 'Projects', 'Trip plan.md'])

    // A document cannot be removed from the desktop here; Files is where it is changed.
    await page.getByTestId('desktop-file-Trip plan.md').click({ button: 'right' })
    await expect(page.getByTestId('desktop-menu-remove')).toHaveAttribute('aria-disabled', 'true')
    await page.getByTestId('desktop-menu-show-in-files').click()
    const files = page.getByTestId('window-files')
    await expect(files).toBeVisible()
    await expect(files.locator('[data-pane="left"]')).toHaveAttribute('data-location', 'dfs:///home/Desktop')
    await expect(files.getByText('Files.lnk', { exact: true })).toBeVisible()
    await expect(files.getByText('Trip plan.md', { exact: true })).toBeVisible()

    // A folder opens in Files.
    await page.getByTestId('window-drag-files').getByRole('button', { name: 'Close' }).click()
    await page.getByTestId('desktop-file-Projects').click()
    await expect(page.getByTestId('window-files').locator('[data-pane="left"]')).toHaveAttribute('data-location', 'dfs:///home/Desktop/Projects')
  })

  test('a phone shows the same items, in its own arrangement', async ({ page }) => {
    await page.goto('/?scenario=normal')
    await page.getByTestId('desktop-app-agent-browser').click({ button: 'right' })
    await page.getByTestId('desktop-menu-remove').click()
    await expect(page.getByTestId('desktop-app-agent-browser')).toHaveCount(0)
    const desktopItems = await itemIds(page)

    await page.setViewportSize({ width: 390, height: 844 })
    await expect(page.getByTestId('mobile-taskbar')).toBeAttached()
    await expect.poll(() => itemIds(page)).toEqual(desktopItems)
    // The note spans the phone's width above the clock, on the one screen.
    await expect.poll(async () => (await page.getByTestId('desktop-item-Getting Started.widget').boundingBox())?.width ?? 0).toBeGreaterThan(300)
    const note = await page.getByTestId('desktop-item-Getting Started.widget').boundingBox()
    const clock = await page.getByTestId('desktop-item-Clock.widget').boundingBox()
    expect(clock!.y).toBeGreaterThanOrEqual(note!.y + note!.height)
    await expect(page.locator('.swiper-slide')).toHaveCount(1)
  })

  test('restoring defaults brings back the default items the folder lost', async ({ page }) => {
    await seedDesktopFolder(page, {})
    await page.goto('/?scenario=normal')
    await expect(page.getByText('Layout is empty')).toBeVisible()
    await page.getByRole('button', { name: 'Restore defaults' }).click()
    await expect(page.getByTestId('desktop-app-messagehub')).toBeVisible()
    await expect(page.getByTestId('notepad-preview-Getting Started.widget')).toContainText('Getting started')
    expect(Object.keys(await folderEntries(page))).toContain('Agent Browser.lnk')
    // In the default arrangement, measured on the full-height grid (not the empty-state card).
    const files = await center(page, 'desktop-app-files')
    const agentBrowser = await center(page, 'desktop-app-agent-browser')
    const note = await center(page, 'desktop-item-Getting Started.widget')
    expect(Math.abs(files.y - agentBrowser.y)).toBeLessThan(2)
    expect(files.x).toBeGreaterThan(note.x)
  })

  test('Settings restores the default desktop on a phone without removing anything or closing windows', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 })
    // An older desktop: its own icons, Agent Browser saved on the second screen, AI Workspace deleted.
    const notepad = JSON.stringify({ widget: 'notepad', text: 'Welcome to Buckyos' })
    await seedDesktopFolder(page, {
      'My Agent': 'agent-guide', MessageHub: 'messagehub', Files: 'files', HomeStation: 'homestation',
      Settings: 'settings', 'AI Center': 'ai-center', 'Agent Browser': 'agent-browser',
    }, {
      'Getting Started.widget': { kind: 'file', size: notepad.length, mtime: 1, text: notepad },
      'Clock.widget': { kind: 'file', size: 18, mtime: 1, text: JSON.stringify({ widget: 'clock' }) },
    })
    const app = (id: string, appId: string, x: number, y: number) => ({ id, type: 'app', appId, x, y, w: 1, h: 1 })
    const saved = {
      version: 1,
      formFactor: 'mobile',
      pages: [
        {
          id: 'mobile-page-1',
          items: [
            { id: 'Getting Started.widget', type: 'widget', widgetType: 'notepad', x: 0, y: 0, w: 4, h: 2, config: {} },
            { id: 'Clock.widget', type: 'widget', widgetType: 'clock', x: 0, y: 2, w: 2, h: 1, config: {} },
            app('My Agent.lnk', 'agent-guide', 2, 2), app('MessageHub.lnk', 'messagehub', 3, 2),
            app('Files.lnk', 'files', 0, 3), app('HomeStation.lnk', 'homestation', 1, 3),
            app('Settings.lnk', 'settings', 2, 3), app('AI Center.lnk', 'ai-center', 3, 3),
          ],
        },
        { id: 'mobile-page-2', items: [app('Agent Browser.lnk', 'agent-browser', 0, 0)] },
      ],
    }
    await page.addInitScript((layout) => {
      if (!window.sessionStorage.getItem('desktop-layout-seeded')) {
        window.localStorage.setItem('buckyos.layout.mobile.v3', layout)
        window.sessionStorage.setItem('desktop-layout-seeded', '1')
      }
    }, JSON.stringify(saved))
    const slideOf = (testId: string) => page.locator('.swiper-slide')
      .filter({ has: page.getByTestId(testId) })
      .evaluate((slide) => [...slide.parentElement!.children].indexOf(slide))

    await page.goto('/?scenario=normal')
    await expect(page.getByTestId('desktop-app-agent-browser')).toBeAttached()
    expect(await slideOf('desktop-app-agent-browser')).toBe(1)

    await openFromAllApps(page, 'settings')
    await page.getByRole('button', { name: 'Appearance', exact: true }).click()
    const settings = page.getByTestId('settings-appearance-page')
    await settings.getByTestId('settings-restore-desktop').click()
    const dialog = page.getByTestId('settings-restore-desktop-dialog')
    await expect(dialog).toContainText('Other devices keep their arrangement')
    await dialog.getByRole('button', { name: 'Cancel' }).click()
    await expect(dialog).toBeHidden()
    expect(await slideOf('desktop-app-agent-browser')).toBe(1)

    await settings.getByTestId('settings-restore-desktop').click()
    await page.getByTestId('settings-restore-desktop-confirm').click()
    await expect(settings.getByTestId('settings-restore-desktop-note')).toHaveText('The desktop is back in the default arrangement.')
    await expect(settings).toBeVisible()

    // One screen: Agent Browser on it, the deleted default added back, nothing the account had removed.
    await expect(page.locator('.swiper-slide')).toHaveCount(1)
    expect(await slideOf('desktop-app-agent-browser')).toBe(0)
    expect(await slideOf('desktop-app-aiworkspace')).toBe(0)
    const entries = await folderEntries(page)
    expect(Object.keys(entries)).toEqual(expect.arrayContaining(['AI Workspace.lnk', 'HomeStation.lnk', 'Settings.lnk', 'AI Center.lnk']))
    expect(JSON.parse(entries['Getting Started.widget'].text!).text).toBe('Welcome to Buckyos')

    // The arrangement is saved: after a reload Agent Browser is still on the first screen.
    await page.reload()
    await expect(page.getByTestId('desktop-app-agent-browser')).toBeAttached()
    await expect(page.locator('.swiper-slide')).toHaveCount(1)
  })

  test('an app with no shortcut still opens from All apps', async ({ page }) => {
    await page.goto('/?scenario=normal')
    await openFromAllApps(page, 'diagnostics')
    await expect(page.getByTestId('window-diagnostics')).toBeVisible()
  })
})
