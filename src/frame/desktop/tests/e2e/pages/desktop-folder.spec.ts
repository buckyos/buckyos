import { expect, test, type Page } from '@playwright/test'
import { layoutStorageKey } from '../../../src/models/layout'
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

async function expectPhoneWidgets(page: Page) {
  const note = await page.getByTestId('desktop-item-Getting Started.widget').boundingBox()
  const clock = await page.getByTestId('desktop-item-Clock.widget').boundingBox()
  expect(note!.x + note!.width).toBeLessThanOrEqual(clock!.x)
  expect(Math.abs(note!.width - clock!.width)).toBeLessThan(2)
  expect(Math.abs(note!.y - clock!.y)).toBeLessThan(2)
  expect(note!.height).toBeGreaterThan(clock!.height)
  return note!.y + note!.height
}

async function expectDefaultShortcuts(page: Page, formFactor: 'desktop' | 'mobile' = 'desktop') {
  const rows = [
    ['agent-guide', 'messagehub', 'homestation', 'agent-browser'],
    ['files', 'aiworkspace', 'ai-center', 'my-network'],
    ['settings', 'app-service', 'users-agents'],
  ]
  const columns: number[] = []
  let previousRowY = formFactor === 'mobile' ? await expectPhoneWidgets(page) : -Infinity
  for (const row of rows) {
    const points = await Promise.all(row.map((id) => center(page, `desktop-app-${id}`)))
    expect(points[0].y).toBeGreaterThan(previousRowY)
    previousRowY = points[0].y
    for (const [i, point] of points.entries()) {
      columns[i] ??= point.x
      expect(point.x).toBeGreaterThan(i === 0 ? 0 : points[i - 1].x)
      expect(Math.abs(point.x - columns[i])).toBeLessThan(2)
      expect(Math.abs(point.y - points[0].y)).toBeLessThan(2)
    }
  }
  if (formFactor === 'mobile') {
    expect(columns[3]).toBeLessThan(page.viewportSize()!.width)
  } else {
    const clock = await page.locator('[data-widget-type="clock"]').boundingBox()
    expect(columns[0]).toBeGreaterThan(clock!.x + clock!.width)
  }
}

test.describe('Desktop folder', () => {
  test.use({ viewport: { width: 1440, height: 900 } })

  test('a new local user starts with the Chinese defaults even with stale browser positions', async ({ page }) => {
    await page.setViewportSize({ width: 783, height: 982 })
    await page.addInitScript((key) => {
      if (sessionStorage.getItem('new-local-user')) return
      sessionStorage.setItem('new-local-user', '1')
      localStorage.setItem('buckyos.prototype.locale.v1', 'zh-CN')
      localStorage.setItem('buckyos.mock.control-panel.v1', JSON.stringify({
        account: { user_id: 'bob', user_name: 'Bob', user_type: 'user' }, agents: [],
      }))
      const items = [
        { id: 'MessageHub.lnk', type: 'app', appId: 'messagehub', x: 0, y: 0, w: 1, h: 1 },
        { id: 'HomeStation.lnk', type: 'app', appId: 'homestation', x: 1, y: 1, w: 1, h: 1 },
        { id: 'Files.lnk', type: 'app', appId: 'files', x: 2, y: 0, w: 1, h: 1 },
      ]
      const stale = JSON.stringify({ version: 1, formFactor: 'desktop', pages: [{ id: 'desktop-page-1', items }] })
      localStorage.setItem('buckyos.layout.desktop.v3', stale)
      localStorage.setItem(key, stale)
    }, layoutStorageKey('desktop', 'bob'))
    await page.goto('/?scenario=normal')
    await expect(page.getByTestId('desktop-item-使用说明.widget')).toContainText('开始使用')
    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })
    await page.reload()
    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })
  })

  for (const formFactor of ['desktop', 'mobile'] as const) {
    test(`the ${formFactor} layout and restore notification belong to the signed-in user`, async ({ page, context }) => {
      if (formFactor === 'mobile') {
        await page.setViewportSize({ width: 390, height: 844 })
        await page.addInitScript(() => {
          localStorage.setItem('buckyos.layout.mobile.v3', JSON.stringify({ deadZone: { top: 0, bottom: 8, left: 12, right: 12 } }))
        })
      }
      await page.goto('/?scenario=normal')
      await expect(() => expectDefaultShortcuts(page, formFactor)).toPass({ timeout: 5000 })
      if (formFactor === 'mobile') await expect(page.getByTestId('desktop-workspace')).toHaveCSS('padding-left', '12px')
      const messageHub = page.getByTestId('desktop-app-messagehub')
      const lastColumn = await center(page, 'desktop-app-my-network')
      const lastRow = await center(page, 'desktop-app-users-agents')
      await messageHub.hover()
      await page.mouse.down()
      await page.mouse.move(lastColumn.x, lastRow.y, { steps: 10 })
      await page.mouse.up()
      const moved = () => expect.poll(async () => (await center(page, 'desktop-app-messagehub')).y).toBeCloseTo(lastRow.y, 0)
      await moved()

      const switchAccount = (id: string) => page.evaluate((user_id) => {
        localStorage.setItem('buckyos.mock.control-panel.v1', JSON.stringify({
          account: { user_id, user_name: user_id, user_type: user_id === 'alice' ? 'admin' : 'user' }, agents: [],
        }))
      }, id)
      await switchAccount('bob')
      const settings = await context.newPage()
      await settings.setViewportSize(page.viewportSize()!)
      await settings.goto('/?scenario=normal')
      await expect(() => expectDefaultShortcuts(settings, formFactor)).toPass({ timeout: 5000 })
      await settings.goto('/app/settings/appearance')
      await settings.getByTestId('settings-restore-desktop').click()
      await settings.getByTestId('settings-restore-desktop-confirm').click()
      await expect(settings.getByTestId('settings-restore-desktop-note')).toHaveText('The desktop is back in the default arrangement.')
      await settings.close()
      await moved()
      await page.reload()
      await expect(() => expectDefaultShortcuts(page, formFactor)).toPass({ timeout: 5000 })
      await switchAccount('alice')
      await page.reload()
      await moved()
    })
  }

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

    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })

    // Apps without a shortcut are only under All apps, and everything fits on one screen.
    for (const id of ['diagnostics', 'systest', 'task-center', 'preview', 'workflow']) {
      await expect(page.getByTestId(`desktop-app-${id}`)).toHaveCount(0)
    }
    await expect(page.locator('.swiper-slide')).toHaveCount(1)

    // The desktop is the folder: every item is a file there.
    const entries = await folderEntries(page)
    expect(Object.keys(entries).sort()).toEqual([
      'AI Center.lnk', 'AI Workspace.lnk', 'Agent Browser.lnk', 'App Service.lnk', 'Clock.widget', 'Files.lnk',
      'Getting Started.widget', 'HomeStation.lnk', 'MessageHub.lnk', 'My Agent.lnk', 'My Network.lnk', 'Settings.lnk', 'Users & Agents.lnk',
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
    expect(names).toEqual(expect.arrayContaining([
      '时钟.widget', '使用说明.widget', '文件.lnk', 'MessageHub.lnk', 'Agent 浏览器.lnk', 'HomeStation.lnk',
      'AI 中心.lnk', '我的网络.lnk', '设置.lnk', '应用服务.lnk', '用户与 Agent.lnk',
    ]))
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
    await expect(() => expectPhoneWidgets(page)).toPass({ timeout: 5000 })
    await expect(page.locator('.swiper-slide')).toHaveCount(1)
  })

  test('a short phone fits the note, clock and all three shortcut rows on the first page', async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 568 })
    await page.goto('/?scenario=normal')
    await expect(page.locator('.swiper-slide')).toHaveCount(1)
    await expectDefaultShortcuts(page, 'mobile')
    await expect(page.getByTestId('desktop-app-users-agents')).toBeInViewport({ ratio: 1 })
    await expect(page.getByTestId('desktop-item-Clock.widget')).toBeInViewport()
    await expect(page.getByTestId('desktop-item-Getting Started.widget')).toBeInViewport()
    const text = page.locator('.cp-notepad span, .desktop-icon-label')
    await expect.poll(() => text.evaluateAll((els) => els.filter((el) => el.scrollHeight > el.clientHeight).map((el) => el.textContent))).toEqual([])
  })

  test('restoring defaults brings back the default items the folder lost', async ({ page }) => {
    await seedDesktopFolder(page, {})
    await page.goto('/?scenario=normal')
    await expect(page.getByText('Layout is empty')).toBeVisible()
    await page.getByRole('button', { name: 'Restore defaults' }).click()
    await expect(page.getByTestId('desktop-app-messagehub')).toBeVisible()
    await expect(page.getByTestId('notepad-preview-Getting Started.widget')).toContainText('Getting started')
    expect(Object.keys(await folderEntries(page))).toContain('Agent Browser.lnk')
    await expectDefaultShortcuts(page)
  })

  test('Settings restores the shortcut grid and keeps renamed shortcuts and extra items after reload', async ({ page }) => {
    await seedDesktopFolder(page, { Preferences: 'settings', Diagnostics: 'diagnostics', Browser: 'agent-browser' }, {
      'Plan.md': { kind: 'file', size: 42, mtime: 1 },
    })
    await page.goto('/?scenario=normal')
    await page.getByTestId('desktop-app-settings').click()
    await page.getByTestId('window-settings').getByRole('button', { name: 'Appearance', exact: true }).click()
    await page.getByTestId('settings-restore-desktop').click()
    await page.getByTestId('settings-restore-desktop-confirm').click()
    await expect(page.getByTestId('settings-restore-desktop-note')).toHaveText('The desktop is back in the default arrangement.')
    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })
    await page.reload()
    await expectDefaultShortcuts(page)
    await expect(page.getByTestId('desktop-file-Plan.md')).toBeVisible()
    expect((await center(page, 'desktop-app-diagnostics')).y).toBeGreaterThan((await center(page, 'desktop-app-settings')).y)
    const entries = await folderEntries(page)
    expect(Object.keys(entries)).toEqual(expect.arrayContaining(['Preferences.lnk', 'Browser.lnk', 'Diagnostics.lnk', 'Plan.md']))
    expect(entries['Settings.lnk']).toBeUndefined()
    expect(entries['Agent Browser.lnk']).toBeUndefined()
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
    await page.addInitScript(([key, layout]) => {
      if (!window.sessionStorage.getItem('desktop-layout-seeded')) {
        window.localStorage.setItem(key, layout)
        window.sessionStorage.setItem('desktop-layout-seeded', '1')
      }
    }, [layoutStorageKey('mobile', 'alice'), JSON.stringify(saved)] as const)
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
    await expectDefaultShortcuts(page, 'mobile')
  })

  test('an app with no shortcut still opens from All apps', async ({ page }) => {
    await page.goto('/?scenario=normal')
    await openFromAllApps(page, 'diagnostics')
    await expect(page.getByTestId('window-diagnostics')).toBeVisible()
  })

  test('standalone phone Settings restores the open home without duplicating existing items', async ({ page, context }) => {
    await page.setViewportSize({ width: 390, height: 844 })
    await seedDesktopFolder(page, { Browser: 'agent-browser', Preferences: 'settings' }, {
      'Clock.widget': { kind: 'file', size: 18, mtime: 1, text: JSON.stringify({ widget: 'clock' }) },
    })
    await page.goto('/?scenario=normal')
    await expect(page.getByTestId('desktop-app-agent-browser')).toBeInViewport()
    const settings = await context.newPage()
    await settings.setViewportSize({ width: 390, height: 844 })
    await settings.goto('/app/settings/appearance')
    await settings.getByTestId('settings-restore-desktop').click()
    await settings.getByTestId('settings-restore-desktop-confirm').click()
    await expect(settings.getByTestId('settings-restore-desktop-note')).toHaveText('The desktop is back in the default arrangement.')
    await expect(settings.getByTestId('shell-failure-dialog')).toHaveCount(0)
    await page.bringToFront()
    await expect(page.getByTestId('desktop-app-homestation')).toBeInViewport()
    await expect(() => expectDefaultShortcuts(page, 'mobile')).toPass({ timeout: 5000 })
    const entries = Object.keys(await folderEntries(page))
    expect(entries).toHaveLength(13)
    expect(entries).toEqual(expect.arrayContaining(['Clock.widget', 'Browser.lnk', 'Preferences.lnk']))
    await page.reload()
    await expectDefaultShortcuts(page, 'mobile')
  })

  test('standalone phone Settings reports a failed restore without claiming success', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 })
    await seedDesktopFolder(page, { Preferences: 'settings' })
    await page.route(/\/src\/api\/desktop_items\.ts$/, (route) => route.fulfill({
      contentType: 'text/javascript',
      body: `export * from '/src/api/desktop_items.ts?restore-original'
        export async function writeDesktopItem() { throw new Error('permission denied') }`,
    }))
    await page.goto('/app/settings/appearance')
    await page.getByTestId('settings-restore-desktop').click()
    await page.getByTestId('settings-restore-desktop-confirm').click()
    await expect(page.getByTestId('shell-failure-dialog')).toContainText('The Desktop folder could not be changed.')
    await expect(page.getByTestId('settings-restore-desktop-note')).not.toHaveText('The desktop is back in the default arrangement.')
    expect(Object.keys(await folderEntries(page))).toEqual(['Preferences.lnk'])
  })
})

test.describe('AI workspace shortcuts', () => {
  const local = { workspace_id: 'ws_2612a0b3', title: 'My / notes', owner_principal: 'bob', capabilities: ['read'] }
  const remote = { ...local, zone_host: 'Other.Example.', cover_preview: 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=' }

  async function directory(page: Page, options: { guest?: boolean; beforeList?: () => Promise<void> } = {}) {
    await page.addInitScript((guest) => localStorage.setItem('aiworkspace.dev', JSON.stringify(guest ? { guest } : { token: 'tok-alice' })), !!options.guest)
    const data = { local: [local], joined: [remote], info: 0 }
    await page.route('**/kapi/aiworkspace', async (route) => {
      const { method, params } = route.request().postDataJSON()
      if (method === 'ws.list') await options.beforeList?.()
      if (method === 'ws.get_info') data.info++
      const result = method === 'ws.list' && params.joined_zones ? { ok: true, joined: data.joined }
        : method === 'ws.list' ? { ok: true, workspaces: data.local }
        : method === 'session.list_open' ? { ok: true, sessions: [] } : { ok: true, prefs: {}, revision: 1 }
      await route.fulfill({ json: { result } })
    })
    return data
  }

  for (const standalone of [false, true]) {
    test(`read-only workspace cards add once per Zone from ${standalone ? '/workspace' : 'the desktop'}`, async ({ page }) => {
      const data = await directory(page)
      await page.goto(standalone ? '/workspace' : '/?scenario=normal')
      if (!standalone) await page.getByTestId('desktop-app-aiworkspace').click()
      const cards = page.getByTestId('aiws-workspace-card')
      await expect(cards).toHaveCount(2, { timeout: 30_000 })
      const localCard = cards.filter({ hasNot: page.getByTestId('aiws-home-zone') })
      const remoteCard = cards.filter({ has: page.getByTestId('aiws-home-zone') })
      for (const [card, id, name] of [
        [localCard, 'aiws-2612a0b3', 'My notes.lnk'],
        [remoteCard, 'aiws-2612a0b3.other.example', 'My notes (2).lnk'],
      ] as const) {
        await card.getByTestId('aiws-home-card-more').click()
        await expect(card.getByTestId('aiws-delete')).toHaveCount(0)
        await card.getByTestId('aiws-home-add-desktop').click()
        await expect.poll(async () => (await folderEntries(page))[name]?.text).toContain(id)
        expect(JSON.parse((await folderEntries(page))[name].text!)).toEqual({ app: id })
        await card.getByTestId('aiws-home-card-more').click()
        await expect(card.getByTestId('aiws-home-add-desktop')).toBeDisabled()
        await expect(card.getByTestId('aiws-home-add-desktop')).toContainText('On the desktop')
        await page.keyboard.press('Escape')
      }
      await page.goto('/?scenario=normal')
      await expect(page.getByTestId('desktop-app-aiws-2612a0b3')).toBeVisible()
      await expect(page.getByTestId('desktop-app-aiws-2612a0b3.other.example')).toBeVisible()
      expect(Object.keys(await folderEntries(page)).filter(name => name.startsWith('My notes'))).toHaveLength(2)
      expect(data.info).toBe(0)
    })
  }

  test('Add to desktop searches workspace titles and distinguishes identical ids across Zones', async ({ page }) => {
    const data = await directory(page)
    await seedDesktopFolder(page, { Travel: 'aiws-2612a0b3' })
    await page.goto('/?scenario=normal')
    await expect(page.getByTestId('desktop-app-aiws-2612a0b3')).toBeVisible()
    await page.mouse.click(700, 450, { button: 'right' })
    await page.getByTestId('desktop-menu-add').click()
    await page.getByTestId('desktop-add-tab-apps').click()
    await page.getByTestId('desktop-add-search').fill('notes')
    await expect(page.getByTestId('desktop-add-app-files')).toHaveCount(0)
    await expect(page.getByTestId('desktop-add-app-aiws-2612a0b3')).toBeDisabled()
    await expect(page.getByTestId('desktop-add-app-aiws-2612a0b3').locator('img')).toHaveAttribute('src', '/aiworkspace/icon-white.svg')
    await expect(page.getByTestId('desktop-add-app-aiws-2612a0b3.other.example').locator('img')).toHaveAttribute('src', remote.cover_preview)
    await page.getByTestId('desktop-add-app-aiws-2612a0b3.other.example').click()
    await expect(page.getByTestId('desktop-app-aiws-2612a0b3.other.example')).toBeVisible()
    expect(data.info).toBe(0)
  })

  test('a late workspace listing restores the shortcut in place and a revoked shortcut is removable', async ({ page }) => {
    let release!: () => void
    const wait = new Promise<void>((resolve) => { release = resolve })
    const data = await directory(page, { beforeList: () => wait })
    data.joined = []
    await seedDesktopFolder(page, { 'Old name': 'aiws-2612a0b3', Files: 'files' })
    await page.goto('/?scenario=normal')
    const missing = page.getByTestId('desktop-unavailable-aiws-2612a0b3')
    await expect(missing).toBeVisible()
    await expect(missing).not.toContainText('Old name')
    const position = await center(page, 'desktop-unavailable-aiws-2612a0b3')
    release()
    const tile = page.getByTestId('desktop-app-aiws-2612a0b3')
    await expect(tile).toHaveText(local.title)
    expect(await center(page, 'desktop-app-aiws-2612a0b3')).toEqual(position)
    data.local = [{ ...local, title: 'New title' }]
    await page.evaluate(() => window.dispatchEvent(new Event('focus')))
    await expect(tile).toHaveText('New title')
    expect(Object.keys(await folderEntries(page))).toContain('Old name.lnk')
    data.local = []
    await page.evaluate(() => window.dispatchEvent(new Event('focus')))
    await expect(missing).toBeVisible()
    await expect(missing).not.toContainText('New title')
    await missing.click()
    await expect(page.getByTestId('shell-failure-dialog')).toContainText('Unavailable')
    await expect(page.getByTestId('aiws-list')).toHaveCount(0)
    await page.getByTestId('shell-failure-dialog').getByRole('button').click()
    await missing.click({ button: 'right' })
    await page.getByTestId('desktop-menu-remove').click()
    await expect.poll(async () => Object.keys(await folderEntries(page))).toEqual(['Files.lnk'])
    expect(data.info).toBe(0)
  })

  test('a failed workspace write rolls back and can be retried without overwriting another file', async ({ page }) => {
    const data = await directory(page)
    data.joined = []
    await page.goto('/?scenario=normal')
    await page.getByTestId('desktop-app-aiworkspace').click()
    const more = page.getByTestId('aiws-home-card-more')
    const add = page.getByTestId('aiws-home-add-desktop')
    await more.click()
    await page.evaluate((key) => {
      const folder = JSON.parse(localStorage.getItem(key)!)
      folder.entries['My notes.lnk'] = { kind: 'file', text: JSON.stringify({ app: 'settings' }), size: 18, mtime: 1 }
      localStorage.setItem(key, JSON.stringify(folder))
    }, MOCK_DESKTOP_FOLDER_KEY)
    await add.click()
    const failure = page.getByTestId('shell-failure-dialog')
    await expect(failure).toContainText('The Desktop folder could not be changed')
    await failure.getByRole('button').click()
    await expect(failure).toHaveCount(0)
    await expect(page.getByTestId('desktop-item-My notes.lnk').getByTestId('desktop-app-settings')).toBeAttached()
    await expect(page.getByTestId('desktop-app-aiws-2612a0b3')).toHaveCount(0)
    await more.click()
    await add.click()
    await expect.poll(async () => (await folderEntries(page))['My notes (2).lnk']?.text).toContain('aiws-2612a0b3')
    expect(JSON.parse((await folderEntries(page))['My notes.lnk'].text!)).toEqual({ app: 'settings' })
  })

  test('guest workspace lists cannot add to the desktop', async ({ page }) => {
    const data = await directory(page, { guest: true })
    data.joined = []
    await page.goto('/workspace')
    await page.getByTestId('aiws-home-card-more').click()
    await expect(page.getByTestId('aiws-home-card-menu')).toBeVisible()
    await expect(page.getByTestId('aiws-home-add-desktop')).toHaveCount(0)
    expect(await folderEntries(page)).toEqual({})
  })
})
