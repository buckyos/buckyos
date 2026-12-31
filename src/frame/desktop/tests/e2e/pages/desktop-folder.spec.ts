import { expect, test, type Page } from '@playwright/test'
import { layoutStorageKey } from '../../../src/models/layout'
import { DEVICES, MOCK_DESKTOP_FOLDER_KEY, accountDeviceState, anotherDevice, backOnline, carryZone, openFromAllApps, otherDeviceWrites, savedCells, seedDefaultDesktopWith, seedDesktopFolder, seedDeviceState, setZoneStates, stateWrites } from '../fixtures/desktop'
import { pickLocal } from '../fixtures/selectDialog'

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

const LAYOUT_RESTORED = 'The PC desktop is back in the default arrangement.'

async function restoreFromSettings(page: Page) {
  await page.getByTestId('settings-restore-items').click()
  await expect(page.getByTestId('settings-restore-items-dialog')).toContainText('They appear on the desktop of all your devices.')
  await page.getByTestId('settings-restore-items-confirm').click()
  await expect(page.getByTestId('settings-restore-items-note')).toHaveText(/^Added back \d+ default items\.$/)
  await page.getByTestId('settings-restore-desktop').click()
  await page.getByTestId('settings-restore-desktop-confirm').click()
  await expect(page.getByTestId('settings-restore-desktop-note')).toHaveText(LAYOUT_RESTORED)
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
      await expect(settings.getByTestId('settings-restore-desktop-note')).toHaveText(LAYOUT_RESTORED)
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
      'Getting Started.widget', 'HomeStation.lnk', 'MessageHub.lnk', 'My Agent.lnk', 'My Network.lnk', 'My SN.lnk', 'Settings.lnk', 'Users & Agents.lnk',
    ])
    expect(JSON.parse(entries['MessageHub.lnk'].text!)).toEqual({ app: 'messagehub' })
    const shortcut = page.getByTestId('desktop-app-my-sn-account')
    await expect(shortcut).toContainText('My SN')
    await expect(shortcut.locator('img')).toHaveAttribute('src', '/my-sn-account/icon.svg')
    const sn = await center(page, 'desktop-app-my-sn-account')
    expect(sn.x).toBeCloseTo((await center(page, 'desktop-app-my-network')).x, 0)
    expect(sn.y).toBeCloseTo((await center(page, 'desktop-app-users-agents')).y, 0)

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
      'AI 中心.lnk', '我的网络.lnk', '设置.lnk', '应用服务.lnk', '用户与 Agent.lnk', '我的SN.lnk',
    ]))
  })

  test('the language chosen at activation is the first one; the note stays in it when the language changes', async ({ page }) => {
    await page.addInitScript(() => {
      if (window.sessionStorage.getItem('locale-seeded')) return
      window.localStorage.setItem('buckyos.prototype.locale.v1', 'fr')
      window.localStorage.setItem('buckyos.mock.desktop-state.appearance', JSON.stringify({ locale: 'zh-CN' }))
      window.sessionStorage.setItem('locale-seeded', '1')
    })
    await page.goto('/?scenario=normal')
    const note = page.getByTestId('notepad-preview-使用说明.widget')
    await expect(note).toContainText('点击 My Agent，创建你自己的 Agent')
    await expect(page.locator('html')).toHaveAttribute('lang', 'zh-CN')

    await openFromAllApps(page, 'settings')
    const settings = page.getByTestId('window-settings')
    await settings.getByRole('button', { name: '外观', exact: true }).click()
    await settings.getByTestId('settings-language').selectOption('en')
    await expect(page.locator('html')).toHaveAttribute('lang', 'en')
    await expect(note).toContainText('点击 My Agent，创建你自己的 Agent')
    await page.reload()
    await expect(page.locator('html')).toHaveAttribute('lang', 'en')
    await expect(note).toContainText('点击 My Agent，创建你自己的 Agent')
  })

  test.describe('an account without a language', () => {
    test.use({ locale: 'ja-JP' })

    test('starts in the language of the browser', async ({ page }) => {
      await page.goto('/?scenario=normal')
      await expect(page.getByTestId('notepad-preview-始める.widget')).toContainText('MessageHub')
      await expect(page.locator('html')).toHaveAttribute('lang', 'ja')
      await expect.poll(() => page.evaluate(() => JSON.parse(localStorage.getItem('buckyos.mock.desktop-state.appearance') ?? '{}').locale)).toBe('ja')
    })
  })

  test('shortcuts are added from All apps and removed from the desktop; the folder keeps the change', async ({ page }) => {
    await page.goto('/?scenario=normal')

    await page.getByTestId('desktop-app-files').click({ button: 'right' })
    await page.getByTestId('desktop-menu-remove').click()
    await page.getByTestId('desktop-remove-confirm').click()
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
    await page.getByTestId('desktop-remove-confirm').click()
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
    await expect(page.getByTestId('desktop-app-my-sn-account')).toBeInViewport({ ratio: 1 })
    const sn = await center(page, 'desktop-app-my-sn-account')
    expect(sn.y).toBeGreaterThan((await center(page, 'desktop-item-Clock.widget')).y)
    expect(sn.y).toBeLessThan((await center(page, 'desktop-app-homestation')).y)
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
    await restoreFromSettings(page)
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
    await expect(dialog).toContainText('Other kinds of devices, the items on the desktop and open windows stay as they are.')
    await dialog.getByRole('button', { name: 'Cancel' }).click()
    await expect(dialog).toBeHidden()
    expect(await slideOf('desktop-app-agent-browser')).toBe(1)

    await restoreFromSettings(page)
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
    await restoreFromSettings(settings)
    await expect(settings.getByTestId('shell-failure-dialog')).toHaveCount(0)
    await page.bringToFront()
    await expect(page.getByTestId('desktop-app-homestation')).toBeInViewport()
    await expect(() => expectDefaultShortcuts(page, 'mobile')).toPass({ timeout: 5000 })
    const entries = Object.keys(await folderEntries(page))
    expect(entries).toHaveLength(14)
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
    await page.getByTestId('settings-restore-items').click()
    await page.getByTestId('settings-restore-items-confirm').click()
    await expect(page.getByTestId('shell-failure-dialog')).toContainText('The Desktop folder could not be changed.')
    await expect(page.getByTestId('settings-restore-items-note')).not.toHaveText(/Added back|already/)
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
    await page.getByTestId('desktop-remove-confirm').click()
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

test.describe('One desktop for each kind of device', () => {
  test.use({ viewport: { width: 1440, height: 900 } })

  const deviceType = (page: Page) => page.getByTestId('desktop-workspace').getAttribute('data-device-type')
  const syncState = (page: Page) => page.getByTestId('settings-desktop-sync')

  async function drag(page: Page, testId: string, to: { x: number; y: number }) {
    const from = await center(page, testId)
    await page.mouse.move(from.x, from.y)
    await page.mouse.down()
    await page.mouse.move(to.x, to.y, { steps: 10 })
    await page.mouse.up()
  }

  async function openAppearance(page: Page) {
    await openFromAllApps(page, 'settings')
    await page.getByTestId('window-settings').getByRole('button', { name: 'Appearance', exact: true }).click()
    await expect(page.getByTestId('settings-device-type')).toBeVisible()
  }

  test('two phones share how the desktop is arranged, the PC keeps its own, and all three show the same note', async ({ page, browser }) => {
    await page.goto('/?scenario=normal')
    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })
    expect(await deviceType(page)).toBe('pc')
    const pcPlace = await center(page, 'desktop-app-messagehub')

    const phoneA = await anotherDevice(browser, page, DEVICES.phone)
    await phoneA.goto('/?scenario=normal')
    await expect(() => expectDefaultShortcuts(phoneA, 'mobile')).toPass({ timeout: 5000 })
    expect(await deviceType(phoneA)).toBe('phone')

    const lastColumn = await center(phoneA, 'desktop-app-my-network')
    const lastRow = await center(phoneA, 'desktop-app-users-agents')
    await drag(phoneA, 'desktop-app-messagehub', { x: lastColumn.x, y: lastRow.y })
    await expect.poll(async () => (await center(phoneA, 'desktop-app-messagehub')).y).toBeCloseTo(lastRow.y, 0)
    const clock = phoneA.getByTestId('desktop-item-Clock.widget')
    const clockBefore = (await clock.boundingBox())!
    await clock.click({ button: 'right' })
    await phoneA.getByTestId('desktop-menu-resize').click()
    await expect(phoneA.locator('[data-testid^="desktop-menu-"]')).toHaveCount(0)
    const handle = (await phoneA.getByTestId('desktop-resize-handle-s').boundingBox())!
    await phoneA.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2)
    await phoneA.mouse.down()
    await phoneA.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2 + clockBefore.height + 2, { steps: 6 })
    await phoneA.mouse.up()
    await expect.poll(() => savedCells(phoneA, 'mobile', 'Clock.widget')).toMatchObject({ w: 2, h: 2 })
    await phoneA.mouse.click(lastColumn.x, 700)
    await phoneA.getByRole('button', { name: 'BuckyOS', exact: true }).first().click()
    await expect(phoneA.getByTestId('mobile-taskbar')).toHaveAttribute('data-open', 'true')
    await phoneA.getByTestId('taskbar-app-homestation').click({ button: 'right' })
    await phoneA.getByRole('menuitem', { name: 'Unpin from taskbar' }).click()
    await expect(phoneA.getByTestId('taskbar-app-homestation')).toHaveCount(0)
    await phoneA.getByTestId('taskbar-show-desktop').click()
    const note = phoneA.getByTestId('notepad-preview-Getting Started.widget')
    await note.click()
    const editor = phoneA.getByTestId('notepad-editor-Getting Started.widget')
    await editor.fill('Bring the charger')
    await editor.blur()
    await expect.poll(() => accountDeviceState(phoneA, 'phone', 'layout')).toMatchObject({ mobile: expect.arrayContaining([expect.objectContaining({ id: 'MessageHub.lnk' })]) })
    await expect.poll(async () => (await accountDeviceState<{ apps: string[] }>(phoneA, 'phone', 'taskbar'))?.apps).toEqual(['messagehub', 'aiworkspace', 'ai-center'])
    expect(await accountDeviceState(phoneA, 'pc', 'layout')).toBeNull()
    const placeOnA = await center(phoneA, 'desktop-app-messagehub')
    const clockOnA = (await clock.boundingBox())!

    const phoneB = await anotherDevice(browser, phoneA, DEVICES.phone)
    await phoneB.goto('/?scenario=normal')
    await expect.poll(async () => (await center(phoneB, 'desktop-app-messagehub')).y).toBeCloseTo(placeOnA.y, 0)
    expect((await center(phoneB, 'desktop-app-messagehub')).x).toBeCloseTo(placeOnA.x, 0)
    expect((await phoneB.getByTestId('desktop-item-Clock.widget').boundingBox())!.height).toBeCloseTo(clockOnA.height, 0)
    await expect(phoneB.getByTestId('taskbar-app-messagehub')).toBeAttached()
    await expect(phoneB.getByTestId('taskbar-app-homestation')).toHaveCount(0)
    await expect(phoneB.getByTestId('notepad-preview-Getting Started.widget')).toContainText('Bring the charger')

    await carryZone(phoneA, page)
    await expect(page.getByTestId('notepad-preview-Getting Started.widget')).toContainText('Bring the charger')
    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })
    expect(await center(page, 'desktop-app-messagehub')).toEqual(pcPlace)
    await expect(page.getByTestId('taskbar-app-homestation')).toBeAttached()
    expect(await accountDeviceState(page, 'pc', 'taskbar')).toBeNull()
    await phoneA.context().close()
    await phoneB.context().close()
  })

  type Arranged = { id: string; type: string; page: number; x?: number; y?: number; w?: number; h?: number }
  const arranged = async (page: Page, type: 'phone' | 'pad' | 'pc') => (await accountDeviceState<{ desktop?: Arranged[]; reset?: number }>(page, type, 'layout'))
  const slideOf = (page: Page, testId: string) => page.locator('.swiper-slide')
    .filter({ has: page.getByTestId(testId) })
    .evaluate((slide) => [...slide.parentElement!.children].indexOf(slide))

  async function pinTaskbar(page: Page) {
    await page.getByTestId('desktop-taskbar-avatar').click()
    await page.getByTestId('desktop-taskbar').click({ button: 'right', position: { x: 30, y: 600 } })
    await page.getByTestId('taskbar-pin').click()
    await expect(page.getByTestId('desktop-taskbar')).toHaveAttribute('data-pinned', 'true')
  }

  test('a tablet and a car screen share the Pad desktop; a narrow window rearranges nothing and a new arrangement closes no window', async ({ page, browser }) => {
    await page.goto('/?scenario=normal')
    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })

    const tablet = await anotherDevice(browser, page, DEVICES.tabletAsDesktop)
    await tablet.goto('/?scenario=normal')
    await expect(tablet.getByTestId('desktop-app-messagehub')).toBeVisible()
    expect(await deviceType(tablet)).toBe('pad')
    const lastColumn = await center(tablet, 'desktop-app-my-network')
    const lastRow = await center(tablet, 'desktop-app-users-agents')
    await drag(tablet, 'desktop-app-messagehub', { x: lastColumn.x, y: lastRow.y })
    await expect.poll(async () => (await arranged(tablet, 'pad'))?.desktop?.some((item) => item.id === 'MessageHub.lnk')).toBe(true)
    const onTablet = await savedCells(tablet, 'desktop', 'MessageHub.lnk')
    expect(await arranged(tablet, 'pc')).toBeNull()

    const car = await anotherDevice(browser, tablet, DEVICES.car)
    await car.goto('/?scenario=normal')
    await expect(car.getByTestId('desktop-app-messagehub')).toBeVisible()
    expect(await deviceType(car)).toBe('pad')
    await expect.poll(() => savedCells(car, 'desktop', 'MessageHub.lnk')).toEqual(onTablet)
    const shown = await itemIds(car)
    const saved = await arranged(car, 'pad')
    const writes = await stateWrites(car, 'pad', 'layout')

    await openFromAllApps(car, 'settings')
    const settings = car.getByTestId('window-settings')
    await settings.evaluate((element) => element.setAttribute('data-kept', '1'))
    await car.setViewportSize({ width: 700, height: 919 })
    await expect(car.getByTestId('mobile-taskbar')).toBeAttached()
    await car.setViewportSize({ width: 919, height: 560 })
    await expect(car.getByTestId('desktop-taskbar')).toBeAttached()
    await car.setViewportSize(DEVICES.car.viewport)
    await expect(settings).toHaveAttribute('data-kept', '1')
    expect(await deviceType(car)).toBe('pad')
    await settings.getByRole('button', { name: 'Minimize' }).click()
    await expect.poll(() => itemIds(car)).toEqual(shown)
    expect(await arranged(car, 'pad')).toEqual(saved)
    expect(await stateWrites(car, 'pad', 'layout')).toBe(writes)

    const firstColumn = await center(tablet, 'desktop-app-agent-guide')
    await drag(tablet, 'desktop-app-files', { x: firstColumn.x, y: lastRow.y + (lastRow.y - (await center(tablet, 'desktop-app-files')).y) / 2 })
    await expect.poll(() => stateWrites(tablet, 'pad', 'layout')).toBeGreaterThan(writes)
    const filesOnTablet = await savedCells(tablet, 'desktop', 'Files.lnk')
    await carryZone(tablet, car)
    await expect.poll(() => savedCells(car, 'desktop', 'Files.lnk')).toEqual(filesOnTablet)
    await expect(settings).toHaveAttribute('data-kept', '1')
    await tablet.context().close()
    await car.context().close()
  })

  test('a change made without the network survives a reload and joins what another device changed meanwhile', async ({ page }) => {
    await page.goto('/?scenario=normal')
    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })
    await setZoneStates(page, 'offline')
    await pinTaskbar(page)
    await openAppearance(page)
    await expect(syncState(page)).toHaveAttribute('data-state', 'local')
    await expect(syncState(page)).toContainText('Saved on this device only')
    expect(await accountDeviceState(page, 'pc', 'taskbar')).toBeNull()

    await page.reload()
    await expect(page.getByTestId('desktop-taskbar')).toHaveAttribute('data-pinned', 'true')
    await otherDeviceWrites(page, 'pc', 'taskbar', { apps: ['files', 'settings'] })
    await setZoneStates(page, null)
    await backOnline(page)
    await expect.poll(() => accountDeviceState(page, 'pc', 'taskbar')).toEqual({ v: 1, apps: ['files', 'settings'], pinned: true })
    await expect(page.getByTestId('taskbar-app-files')).toBeVisible()
    await expect(page.getByTestId('desktop-taskbar')).toHaveAttribute('data-pinned', 'true')

    const writes = await stateWrites(page, 'pc', 'taskbar')
    await page.reload()
    await expect(page.getByTestId('taskbar-app-files')).toBeVisible()
    await backOnline(page)
    await openAppearance(page)
    await expect(syncState(page)).toHaveAttribute('data-state', 'synced')
    await expect(syncState(page)).toContainText('Synced')
    expect(await stateWrites(page, 'pc', 'taskbar')).toBe(writes)
  })

  test('two tabs of one browser change the desktop at once: each shows what the other did and nothing is sent twice', async ({ page, context }) => {
    await page.goto('/?scenario=normal')
    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })
    const other = await context.newPage()
    await other.goto('/?scenario=normal')
    await expect(() => expectDefaultShortcuts(other)).toPass({ timeout: 5000 })
    const sameIn = async (testId: string) => {
      const [here, there] = [await center(page, testId), await center(other, testId)]
      return Math.abs(here.x - there.x) < 1 && Math.abs(here.y - there.y) < 1
    }

    await setZoneStates(page, 'offline')
    const firstColumn = await center(page, 'desktop-app-settings')
    const lastColumn = await center(page, 'desktop-app-my-network')
    const secondRow = await center(page, 'desktop-app-files')
    const lastRow = await center(page, 'desktop-app-users-agents')
    await drag(page, 'desktop-app-messagehub', { x: lastColumn.x, y: lastRow.y })
    await expect.poll(async () => (await center(other, 'desktop-app-messagehub')).y).toBeCloseTo(lastRow.y, 0)
    await drag(other, 'desktop-app-files', { x: firstColumn.x, y: lastRow.y + (lastRow.y - secondRow.y) })
    await expect.poll(async () => (await center(page, 'desktop-app-files')).y).toBeGreaterThan(lastRow.y)
    await pinTaskbar(other)
    await expect(page.getByTestId('desktop-taskbar')).toHaveAttribute('data-pinned', 'true')
    expect(await arranged(page, 'pc')).toBeNull()

    await setZoneStates(page, null)
    await Promise.all([backOnline(page), backOnline(other)])
    await expect.poll(() => accountDeviceState(page, 'pc', 'taskbar')).toMatchObject({ pinned: true })
    await expect.poll(async () => (await arranged(page, 'pc'))?.desktop?.length).toBeGreaterThan(0)
    const saved = (await arranged(page, 'pc'))!.desktop!
    const files = saved.find((item) => item.id === 'Files.lnk')!
    const messages = saved.find((item) => item.id === 'MessageHub.lnk')!
    expect(messages.y).toBe(files.y! - 1)
    expect(messages.x).toBeGreaterThan(files.x!)
    for (const testId of ['desktop-app-messagehub', 'desktop-app-files', 'desktop-app-settings']) await expect.poll(() => sameIn(testId)).toBe(true)
    for (const tab of [page, other]) await expect(tab.locator('[data-testid^="desktop-session-conflict-"]')).toHaveCount(0)
    await openAppearance(other)
    await expect(syncState(other)).toHaveAttribute('data-state', 'synced')
    expect(await stateWrites(page, 'pc', 'layout')).toBe(1)
    expect(await stateWrites(page, 'pc', 'taskbar')).toBe(1)
  })

  test('the same icon moved on two devices is a choice to make, and either choice holds', async ({ page }) => {
    await page.goto('/?scenario=normal')
    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })
    const first = await center(page, 'desktop-app-messagehub')
    const lastColumn = await center(page, 'desktop-app-my-network')
    const lastRow = await center(page, 'desktop-app-users-agents')
    await drag(page, 'desktop-app-messagehub', { x: lastColumn.x, y: lastRow.y })
    await expect.poll(async () => (await arranged(page, 'pc'))?.desktop?.length).toBeGreaterThan(0)
    const base = (await arranged(page, 'pc'))!.desktop!
    const elsewhere = (id: string, x: number) => base.map((item) => (item.id === id ? { ...item, page: 1, x, y: 0 } : item))

    await setZoneStates(page, 'offline')
    await drag(page, 'desktop-app-messagehub', first)
    await expect.poll(async () => (await center(page, 'desktop-app-messagehub')).x).toBeCloseTo(first.x, 0)
    await otherDeviceWrites(page, 'pc', 'layout', { desktop: elsewhere('MessageHub.lnk', 0) })
    await setZoneStates(page, null)
    await backOnline(page)
    const notice = page.getByTestId('desktop-session-conflict-layout')
    await expect(notice).toContainText('Another device of this kind also rearranged the desktop.')
    expect((await center(page, 'desktop-app-messagehub')).x).toBeCloseTo(first.x, 0)
    expect((await arranged(page, 'pc'))!.desktop!.find((item) => item.id === 'MessageHub.lnk')).toMatchObject({ page: 1, x: 0, y: 0 })
    await openAppearance(page)
    await expect(syncState(page)).toHaveAttribute('data-state', 'conflict')
    await expect(syncState(page)).toContainText('Needs your choice')
    await syncState(page).getByTestId('desktop-session-use-remote').click()
    await expect(page.getByTestId('desktop-session-conflict-layout')).toHaveCount(0)
    await expect(syncState(page)).toHaveAttribute('data-state', 'synced')
    await page.getByTestId('window-settings').getByRole('button', { name: 'Close' }).click()
    await expect.poll(() => slideOf(page, 'desktop-app-messagehub')).toBe(1)
    expect((await arranged(page, 'pc'))!.desktop!.find((item) => item.id === 'MessageHub.lnk')).toMatchObject({ page: 1, x: 0, y: 0 })

    await setZoneStates(page, 'offline')
    await drag(page, 'desktop-app-files', { x: lastColumn.x, y: lastRow.y })
    await expect.poll(async () => (await center(page, 'desktop-app-files')).y).toBeCloseTo(lastRow.y, 0)
    const kept = await savedCells(page, 'desktop', 'Files.lnk')
    await otherDeviceWrites(page, 'pc', 'layout', { desktop: elsewhere('MessageHub.lnk', 0).map((item) => (item.id === 'Files.lnk' ? { ...item, page: 1, x: 1, y: 0 } : item)) })
    await setZoneStates(page, null)
    await backOnline(page)
    await expect(notice).toBeVisible()
    await notice.getByTestId('desktop-session-keep-local').click()
    await expect(notice).toHaveCount(0)
    await expect.poll(async () => (await arranged(page, 'pc'))!.desktop!.find((item) => item.id === 'Files.lnk')).toMatchObject(kept!)
    expect((await center(page, 'desktop-app-files')).y).toBeCloseTo(lastRow.y, 0)
    await page.reload()
    await expect.poll(async () => (await center(page, 'desktop-app-files')).y).toBeCloseTo(lastRow.y, 0)
    await expect(notice).toHaveCount(0)
  })

  async function picture(page: Page, name: string, color: string) {
    const base64 = await page.evaluate((fill) => {
      const canvas = document.createElement('canvas')
      canvas.width = 640
      canvas.height = 400
      const context = canvas.getContext('2d')!
      context.fillStyle = fill
      context.fillRect(0, 0, 640, 400)
      return canvas.toDataURL('image/png').split(',')[1]
    }, color)
    return { name, mimeType: 'image/png', buffer: Buffer.from(base64, 'base64') }
  }

  async function choosePicture(page: Page, name: string, color: string) {
    await page.getByTestId('settings-wallpaper-choose').click()
    await pickLocal(page, await picture(page, name, color))
    await expect(page.getByTestId('settings-wallpaper-status')).toContainText(name)
    await expect(page.getByTestId('desktop-background').locator('.desktop-wallpaper-image')).toHaveCSS('background-image', /^url\("blob:/)
  }

  const ownSwitch = (page: Page, field: 'wallpaper' | 'iconSize') => page.getByTestId(`settings-own-${field}`).locator('input')
  const pictureOf = async (page: Page, type: 'phone' | 'pad' | 'pc') =>
    (await accountDeviceState<{ wallpaper?: { image?: { name?: string } } }>(page, type, 'appearance'))?.wallpaper?.image?.name

  test('each kind of device can have a picture and icon size of its own, and every picture still in use is kept', async ({ page }) => {
    await page.goto('/?scenario=normal')
    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })
    await openAppearance(page)
    const accountPicture = () => page.evaluate(() => JSON.parse(localStorage.getItem('buckyos.mock.desktop-state.appearance') ?? '{}').wallpaper?.image?.name)
    await choosePicture(page, 'everywhere.png', '#224466')
    await expect.poll(accountPicture).toBe('everywhere.png')
    expect(await accountDeviceState(page, 'pc', 'appearance')).toBeNull()

    for (const [type, color] of [['pc', '#662244'], ['pad', '#446622'], ['phone', '#664422']] as const) {
      await page.getByTestId('settings-device-type').selectOption(type)
      await expect(page.getByTestId('desktop-workspace')).toHaveAttribute('data-device-type', type)
      await expect(page.getByTestId('settings-wallpaper-status')).toContainText('everywhere.png')
      await expect(ownSwitch(page, 'wallpaper')).not.toBeChecked()
      await ownSwitch(page, 'wallpaper').check()
      await choosePicture(page, `${type}.png`, color)
      await expect.poll(() => pictureOf(page, type)).toBe(`${type}.png`)
    }
    expect(await accountPicture()).toBe('everywhere.png')

    await choosePicture(page, 'phone-2.png', '#111111')
    await choosePicture(page, 'phone-3.png', '#222222')
    await choosePicture(page, 'phone-4.png', '#333333')
    await expect.poll(() => pictureOf(page, 'phone')).toBe('phone-4.png')

    await page.evaluate(() => {
      for (const key of Object.keys(localStorage)) if (!key.startsWith('buckyos.mock.')) localStorage.removeItem(key)
    })
    await page.reload()
    await expect(page.getByTestId('desktop-background').locator('.desktop-wallpaper-image')).toHaveCSS('background-image', /^url\("blob:/)
    await openAppearance(page)
    await expect(page.getByTestId('settings-wallpaper-status')).toContainText('pc.png')
    for (const type of ['pad', 'phone'] as const) {
      await page.getByTestId('settings-device-type').selectOption(type)
      await expect(page.getByTestId('settings-wallpaper-status')).toContainText(type === 'phone' ? 'phone-4.png' : 'pad.png')
      await expect(page.getByTestId('desktop-background').locator('.desktop-wallpaper-image')).toHaveCSS('background-image', /^url\("blob:/)
      await expect(ownSwitch(page, 'wallpaper')).toBeChecked()
    }

    await ownSwitch(page, 'wallpaper').uncheck()
    await expect(page.getByTestId('settings-wallpaper-status')).toContainText('everywhere.png')
    await expect(page.getByTestId('desktop-background').locator('.desktop-wallpaper-image')).toHaveCSS('background-image', /^url\("blob:/)
    await expect.poll(() => pictureOf(page, 'phone')).toBeUndefined()
    expect(await pictureOf(page, 'pad')).toBe('pad.png')

    await expect(ownSwitch(page, 'iconSize')).not.toBeChecked()
    await ownSwitch(page, 'iconSize').check()
    await page.getByTestId('settings-icon-size').selectOption('large')
    await expect.poll(async () => (await accountDeviceState<{ iconSize?: string }>(page, 'phone', 'appearance'))?.iconSize).toBe('large')
    expect(await page.evaluate(() => JSON.parse(localStorage.getItem('buckyos.mock.desktop-state.appearance') ?? '{}').iconSize)).not.toBe('large')
    await page.getByTestId('settings-device-type').selectOption('auto')
    await expect(page.getByTestId('settings-icon-size')).not.toHaveValue('large')
    await expect(page.getByTestId('settings-wallpaper-status')).toContainText('pc.png')
  })

  test('restoring the layout and adding back default items are two things, and a reset stays when an older device comes back', async ({ page }) => {
    await page.goto('/?scenario=normal')
    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })
    const lastColumn = await center(page, 'desktop-app-my-network')
    const lastRow = await center(page, 'desktop-app-users-agents')
    await page.getByTestId('desktop-app-agent-browser').click({ button: 'right' })
    await page.getByTestId('desktop-menu-remove').click()
    await expect(page.getByTestId('desktop-remove-dialog')).toContainText('It is removed from the desktop of all your devices. The app itself stays.')
    await page.getByTestId('desktop-remove-confirm').click()
    await expect(page.getByTestId('desktop-app-agent-browser')).toHaveCount(0)
    await expect(page.getByTestId('desktop-remove-dialog')).toHaveCount(0)
    await drag(page, 'desktop-app-messagehub', { x: lastColumn.x, y: lastRow.y })
    await expect.poll(async () => (await arranged(page, 'pc'))?.desktop?.length).toBeGreaterThan(0)
    await otherDeviceWrites(page, 'pad', 'layout', { reset: 0, desktop: [{ id: 'Files.lnk', type: 'app', page: 0, x: 3, y: 3 }] })

    await openAppearance(page)
    await page.getByTestId('settings-restore-desktop').click()
    const dialog = page.getByTestId('settings-restore-desktop-dialog')
    await expect(dialog).toContainText('Restore the default PC layout?')
    await expect(dialog).toContainText('on every PC you use')
    await page.getByTestId('settings-restore-desktop-confirm').click()
    await expect(page.getByTestId('settings-restore-desktop-note')).toHaveText(LAYOUT_RESTORED)
    await expect.poll(() => arranged(page, 'pc')).toEqual({ v: 1, reset: 1, why: 'restore' })
    expect((await arranged(page, 'pad'))?.desktop).toEqual([{ id: 'Files.lnk', type: 'app', page: 0, x: 3, y: 3 }])
    await expect(page.getByTestId('desktop-app-agent-browser')).toHaveCount(0)
    expect(Object.keys(await folderEntries(page))).not.toContain('Agent Browser.lnk')
    await expect(page.getByTestId('window-settings')).toBeVisible()

    await page.getByTestId('settings-restore-items').click()
    await expect(page.getByTestId('settings-restore-items-dialog')).toContainText('Nothing you added is removed.')
    await page.getByTestId('settings-restore-items-confirm').click()
    await expect(page.getByTestId('settings-restore-items-note')).toHaveText('Added back 1 default items.')
    await expect(page.getByTestId('desktop-app-agent-browser')).toBeAttached()
    await page.getByTestId('settings-restore-items').click()
    await page.getByTestId('settings-restore-items-confirm').click()
    await expect(page.getByTestId('settings-restore-items-note')).toHaveText('All default items are on the desktop already.')
    await page.getByTestId('window-settings').getByRole('button', { name: 'Close' }).click()
    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })

    await drag(page, 'desktop-app-messagehub', { x: lastColumn.x, y: lastRow.y })
    await expect.poll(async () => (await arranged(page, 'pc'))?.desktop?.length).toBeGreaterThan(0)
    await setZoneStates(page, 'offline')
    const filesBefore = await savedCells(page, 'desktop', 'Files.lnk')
    await drag(page, 'desktop-app-files', { x: lastColumn.x, y: (await center(page, 'desktop-app-agent-guide')).y })
    await expect.poll(() => savedCells(page, 'desktop', 'Files.lnk')).not.toEqual(filesBefore)
    await otherDeviceWrites(page, 'pc', 'layout', { reset: 2, why: 'restore' }, true)
    await setZoneStates(page, null)
    await backOnline(page)
    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })
    expect(await arranged(page, 'pc')).toEqual({ v: 1, reset: 2, why: 'restore' })
    await expect(page.getByTestId('desktop-session-conflict-layout')).toHaveCount(0)
    await page.reload()
    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })
    expect(await arranged(page, 'pc')).toEqual({ v: 1, reset: 2, why: 'restore' })
  })

  test('another kind of device shows its own desktop; a change not sent yet goes to the kind it was made for', async ({ page, context }) => {
    await page.goto('/?scenario=normal')
    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })
    await otherDeviceWrites(page, 'pad', 'taskbar', { apps: ['files', 'diagnostics'] })
    await setZoneStates(page, 'offline')
    await pinTaskbar(page)
    await openAppearance(page)
    const settings = page.getByTestId('window-settings')
    await settings.evaluate((element) => element.setAttribute('data-kept', '1'))
    await expect(page.getByTestId('settings-device-desktop')).toContainText('Detected as a PC.')
    await setZoneStates(page, null)

    await page.getByTestId('settings-device-type').selectOption('pad')
    await expect(page.getByTestId('desktop-workspace')).toHaveAttribute('data-device-type', 'pad')
    await expect(page.getByTestId('settings-device-desktop')).toContainText('You chose Pad. Only this device remembers it.')
    await expect(settings).toHaveAttribute('data-kept', '1')
    await expect(page.getByTestId('taskbar-app-diagnostics')).toBeAttached()
    await expect(page.getByTestId('desktop-taskbar')).toHaveAttribute('data-pinned', 'false')
    await expect.poll(() => accountDeviceState(page, 'pc', 'taskbar')).toEqual({ v: 1, pinned: true })
    expect(await accountDeviceState(page, 'pad', 'taskbar')).toEqual({ v: 1, apps: ['files', 'diagnostics'] })
    await expect(syncState(page)).toHaveAttribute('data-state', 'synced')

    await page.reload()
    await expect(page.getByTestId('desktop-workspace')).toHaveAttribute('data-device-type', 'pad')
    await expect(page.getByTestId('taskbar-app-diagnostics')).toBeAttached()
    expect(await page.evaluate(() => Object.keys(localStorage).filter((key) => key.startsWith('buckyos.mock.') && key.includes('device-type')))).toEqual([])

    const standalone = await context.newPage()
    await standalone.goto('/app/settings/appearance')
    await expect(standalone.getByTestId('settings-device-type')).toHaveValue('pad')
    await standalone.getByTestId('settings-restore-desktop').click()
    await expect(standalone.getByTestId('settings-restore-desktop-dialog')).toContainText('Restore the default Pad layout?')
    await standalone.getByTestId('settings-restore-desktop-confirm').click()
    await expect(standalone.getByTestId('settings-restore-desktop-note')).toHaveText('The Pad desktop is back in the default arrangement.')
    await expect.poll(() => arranged(standalone, 'pad')).toEqual({ v: 1, reset: 1, why: 'restore' })
    expect(await arranged(standalone, 'pc')).toBeNull()

    await standalone.getByTestId('settings-device-type').selectOption('auto')
    await expect(page.getByTestId('desktop-workspace')).toHaveAttribute('data-device-type', 'pc')
    await expect(page.getByTestId('desktop-taskbar')).toHaveAttribute('data-pinned', 'true')
    await expect(page.getByTestId('taskbar-app-diagnostics')).toHaveCount(0)
  })

  const oldLayout = (x: number, y: number) => JSON.stringify({
    version: 1, formFactor: 'desktop',
    pages: [{ id: 'desktop-page-1', items: [{ id: 'MessageHub.lnk', type: 'app', appId: 'messagehub', x, y, w: 1, h: 1 }] }],
  })

  test('an arrangement this browser kept before desktops followed the account starts the desktop of its kind, once', async ({ page, browser }) => {
    await page.addInitScript(([key, layout]) => {
      if (window.localStorage.getItem(key) === null && !window.localStorage.getItem('old-layout-set')) window.localStorage.setItem(key, layout)
      window.localStorage.setItem('old-layout-set', '1')
    }, [layoutStorageKey('desktop', 'alice'), oldLayout(8, 4)] as const)
    await seedDefaultDesktopWith(page, {})
    await page.goto('/?scenario=normal')
    await expect(page.getByTestId('desktop-app-messagehub')).toBeVisible()
    await expect.poll(async () => (await arranged(page, 'pc'))?.desktop?.find((item) => item.id === 'MessageHub.lnk')).toMatchObject({ page: 0, x: 8, y: 4 })
    await expect.poll(() => savedCells(page, 'desktop', 'MessageHub.lnk')).toMatchObject({ x: 8, y: 4 })
    expect(await page.evaluate((key) => window.localStorage.getItem(key), layoutStorageKey('desktop', 'alice'))).not.toBeNull()
    expect(await arranged(page, 'pad')).toBeNull()
    const writes = await stateWrites(page, 'pc', 'layout')

    const second = await anotherDevice(browser, page, DEVICES.pc)
    await second.addInitScript(([key, layout]) => window.localStorage.setItem(key, layout), [layoutStorageKey('desktop', 'alice'), oldLayout(5, 2)] as const)
    await second.goto('/?scenario=normal')
    await expect.poll(() => savedCells(second, 'desktop', 'MessageHub.lnk')).toMatchObject({ x: 8, y: 4 })
    await second.reload()
    await expect.poll(() => savedCells(second, 'desktop', 'MessageHub.lnk')).toMatchObject({ x: 8, y: 4 })
    expect(await stateWrites(second, 'pc', 'layout')).toBe(writes)
    await second.context().close()
  })

  test('a Zone on an older system is read but not written; the change waits on this device', async ({ page }) => {
    await page.addInitScript(() => {
      if (window.sessionStorage.getItem('old-zone-set')) return
      window.sessionStorage.setItem('old-zone-set', '1')
      window.localStorage.setItem('buckyos.mock.desktop-state-mode', 'legacy')
    })
    await page.goto('/?scenario=normal')
    await expect(() => expectDefaultShortcuts(page)).toPass({ timeout: 5000 })
    await pinTaskbar(page)
    await openAppearance(page)
    await expect(syncState(page)).toHaveAttribute('data-state', 'local')
    await expect(syncState(page)).toContainText('This Zone runs an older system that cannot sync the desktop yet.')
    expect(await accountDeviceState(page, 'pc', 'taskbar')).toBeNull()
    await page.reload()
    await expect(page.getByTestId('desktop-taskbar')).toHaveAttribute('data-pinned', 'true')
    expect(await accountDeviceState(page, 'pc', 'taskbar')).toBeNull()

    await setZoneStates(page, null)
    await backOnline(page)
    await expect.poll(() => accountDeviceState(page, 'pc', 'taskbar')).toEqual({ v: 1, pinned: true })
    await openAppearance(page)
    await expect(syncState(page)).toHaveAttribute('data-state', 'synced')
  })

  test('a Desktop folder that cannot be read comes back without a reload, and what stood in for it is not saved', async ({ page }) => {
    await page.route(/\/src\/api\/desktop_items\.ts$/, (route) => route.fulfill({
      contentType: 'text/javascript',
      body: `export * from '/src/api/desktop_items.ts?folder-original'
        import { listDesktopFolder as original } from '/src/api/desktop_items.ts?folder-original'
        export async function listDesktopFolder(seed) {
          if (window.localStorage.getItem('test.desktop-folder-down')) throw new Error('network')
          return original(seed)
        }`,
    }))
    await seedDesktopFolder(page, { Files: 'files', Preferences: 'settings', Gone: 'not-installed-any-more' })
    await seedDeviceState(page, 'layout', { desktop: [{ id: 'Gone.lnk', type: 'app', page: 0, x: 6, y: 3 }, { id: 'Files.lnk', type: 'app', page: 0, x: 2, y: 2 }] })
    await page.addInitScript(() => {
      if (window.sessionStorage.getItem('folder-down-set')) return
      window.sessionStorage.setItem('folder-down-set', '1')
      window.localStorage.setItem('test.desktop-folder-down', '1')
    })
    const personal = ['Files.lnk', 'Gone.lnk', 'Preferences.lnk']
    const savedAtFirst = await (async () => {
      await page.goto('/?scenario=normal')
      return arranged(page, 'pc')
    })()

    const notice = page.getByTestId('desktop-folder-notice')
    await expect(notice).toHaveAttribute('data-state', 'temporary')
    await expect(notice).toContainText('These are the default items, and what you change here is not saved.')
    await expect(page.getByTestId('desktop-app-messagehub')).toBeVisible()
    const lastColumn = await center(page, 'desktop-app-my-network')
    const lastRow = await center(page, 'desktop-app-users-agents')
    await drag(page, 'desktop-app-messagehub', { x: lastColumn.x, y: lastRow.y })
    await page.getByTestId('desktop-app-files').click({ button: 'right' })
    await expect(page.getByTestId('desktop-menu-remove')).toHaveAttribute('aria-disabled', 'true')
    await page.keyboard.press('Escape')
    await page.waitForTimeout(900)
    expect(await arranged(page, 'pc')).toEqual(savedAtFirst)
    expect(Object.keys(await folderEntries(page)).sort()).toEqual(personal)

    await page.evaluate(() => window.localStorage.removeItem('test.desktop-folder-down'))
    await notice.getByTestId('desktop-folder-retry').click()
    await expect(notice).toHaveCount(0)
    await expect.poll(() => itemIds(page)).toEqual(['Files.lnk', 'Preferences.lnk'])
    expect(await savedCells(page, 'desktop', 'Files.lnk')).toMatchObject({ x: 2, y: 2 })
    expect(await arranged(page, 'pc')).toEqual(savedAtFirst)

    const target = await center(page, 'desktop-app-settings')
    await drag(page, 'desktop-app-files', { x: target.x + 300, y: target.y + 200 })
    await expect.poll(() => stateWrites(page, 'pc', 'layout')).toBeGreaterThan(1)
    expect((await arranged(page, 'pc'))!.desktop!.find((item) => item.id === 'Gone.lnk')).toEqual({ id: 'Gone.lnk', type: 'app', page: 0, x: 6, y: 3 })
    const moved = await savedCells(page, 'desktop', 'Files.lnk')

    await page.evaluate(() => window.localStorage.setItem('test.desktop-folder-down', '1'))
    await page.reload()
    await expect(notice).toHaveAttribute('data-state', 'cached')
    await expect(notice).toContainText('This is the desktop as it was last time')
    await expect.poll(() => itemIds(page)).toEqual(['Files.lnk', 'Preferences.lnk'])
    expect(await savedCells(page, 'desktop', 'Files.lnk')).toEqual(moved)
    await page.getByTestId('desktop-app-files').click({ button: 'right' })
    await expect(page.getByTestId('desktop-menu-remove')).toHaveAttribute('aria-disabled', 'true')
    await page.keyboard.press('Escape')
    await expect(page.locator('[data-testid^="desktop-menu-"]')).toHaveCount(0)
    await drag(page, 'desktop-app-settings', { x: target.x + 500, y: target.y + 300 })
    await expect.poll(async () => (await arranged(page, 'pc'))!.desktop!.some((item) => item.id === 'Preferences.lnk' && item.x !== undefined)).toBe(true)
    expect((await arranged(page, 'pc'))!.desktop!.find((item) => item.id === 'Gone.lnk')).toEqual({ id: 'Gone.lnk', type: 'app', page: 0, x: 6, y: 3 })

    await page.evaluate(() => window.localStorage.removeItem('test.desktop-folder-down'))
    await backOnline(page)
    await expect(notice).toHaveCount(0)
    expect(Object.keys(await folderEntries(page)).sort()).toEqual(personal)
  })
})
