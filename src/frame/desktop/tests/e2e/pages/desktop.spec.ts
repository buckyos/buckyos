import { expect, test, type Locator, type Page } from '@playwright/test'
import { MOCK_APP_LAUNCH_KEY, openFromAllApps, pinTaskbarApps, routeAppHost, seedDefaultDesktopWith, seedDeviceState } from '../fixtures/desktop'
import { headerMetrics, taskbarBottom, taskbarMetrics, taskbarTop } from '@buckyos/desktop-shared/appframe/metrics'

// The taskbar tests below exercise its mechanics with these pins rather than the defaults.
const systemPins = ['settings', 'diagnostics', 'users-agents', 'my-network']

function boxesOverlap(
  left: { x: number; y: number; width: number; height: number } | null,
  right: { x: number; y: number; width: number; height: number } | null,
) {
  if (!left || !right) {
    return false
  }

  return !(
    left.x + left.width <= right.x ||
    right.x + right.width <= left.x ||
    left.y + left.height <= right.y ||
    right.y + right.height <= left.y
  )
}

function visibleLength(
  start: number,
  size: number,
  viewportExtent: number,
) {
  return Math.max(0, Math.min(start + size, viewportExtent) - Math.max(start, 0))
}

async function getScrollMetrics(locator: Locator) {
  return locator.evaluate((element) => ({
    clientHeight: element.clientHeight,
    scrollHeight: element.scrollHeight,
    scrollTop: element.scrollTop,
    distanceToBottom: element.scrollHeight - element.clientHeight - element.scrollTop,
  }))
}

test('narrow desktop keeps widgets and launcher items fully visible', async ({
  page,
}) => {
  await page.setViewportSize({ width: 960, height: 720 })
  await page.goto('/?scenario=normal')

  const clockTime = page
    .getByTestId('desktop-item-Clock.widget')
    .locator('p')
    .first()
  await expect(clockTime).toBeVisible()
  await expect.poll(async () =>
    clockTime.evaluate((element) => element.scrollWidth <= element.clientWidth),
  ).toBe(true)

  const launcherLabels = page.locator(
    '.swiper-slide-active [data-testid^="desktop-app-"] > span:last-child',
  )
  await expect(launcherLabels.first()).toBeVisible()
  expect(
    await launcherLabels.evaluateAll((elements) =>
      elements.every((element) => element.scrollWidth <= element.clientWidth),
    ),
  ).toBe(true)

  await page.setViewportSize({ width: 780, height: 560 })

  const activePageItems = page.locator(
    '.swiper-slide-active [data-testid^="desktop-item-"]',
  )
  await expect(activePageItems.first()).toBeVisible()
  await expect.poll(async () =>
    activePageItems.evaluateAll((elements) =>
      elements.every((element) => {
        const rect = element.getBoundingClientRect()
        return (
          rect.left >= 0 &&
          rect.top >= 0 &&
          rect.right <= document.documentElement.clientWidth &&
          rect.bottom <= document.documentElement.clientHeight
        )
      }),
    ),
  ).toBe(true)

  const overflow = await page.evaluate(() => ({
    horizontal: document.documentElement.scrollWidth > window.innerWidth,
    vertical: document.documentElement.scrollHeight > window.innerHeight,
  }))
  expect(overflow.horizontal).toBeFalsy()
  expect(overflow.vertical).toBeFalsy()
})

test('desktop flow opens settings window and supports locale switch', async ({
  page,
}) => {
  const consoleErrors: string[] = []
  page.on('console', (message) => {
    if (message.type() === 'error') {
      consoleErrors.push(message.text())
    }
  })

  await page.goto('/?scenario=normal')

  await expect(page.getByRole('button', { name: 'BuckyOS', exact: true })).toBeVisible()
  await expect(page.getByTestId('desktop-item-Clock.widget')).toBeVisible()
  await expect(page.getByTestId('notepad-preview-Getting Started.widget')).toBeVisible()
  await expect(page.getByTestId('notepad-editor-Getting Started.widget')).toHaveCount(0)
  await expect(page.getByTestId('notepad-save-Getting Started.widget')).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Prototype Lab' })).toHaveCount(0)
  await expect(page.getByTestId('drag-settings')).toHaveCount(0)

  const browserIcon = page.getByTestId('desktop-app-agent-browser')
  const beforeDrag = await browserIcon.boundingBox()
  await browserIcon.hover()
  await page.mouse.down()
  await page.mouse.move((beforeDrag?.x ?? 0) + 120, (beforeDrag?.y ?? 0) + 120, {
    steps: 12,
  })
  await page.mouse.up()
  const afterDrag = await browserIcon.boundingBox()
  expect(afterDrag?.x).not.toBe(beforeDrag?.x)

  // A click puts the caret in the note; it saves itself when it loses the focus.
  await page.getByTestId('notepad-preview-Getting Started.widget').click()
  await expect(page.getByTestId('notepad-editor-Getting Started.widget')).toBeFocused()
  await expect(page.getByTestId('notepad-save-Getting Started.widget')).toHaveCount(0)
  await page.getByTestId('notepad-editor-Getting Started.widget').fill('Updated desktop note.')
  await page.getByTestId('notepad-editor-Getting Started.widget').blur()
  await expect(page.getByTestId('notepad-editor-Getting Started.widget')).toHaveCount(0)
  await expect(page.getByTestId('notepad-preview-Getting Started.widget')).toContainText(
    'Updated desktop note.',
  )

  const notepadWidget = page.getByTestId('desktop-item-Getting Started.widget')
  const widgetBeforeDrag = await notepadWidget.boundingBox()
  await notepadWidget.hover()
  await page.mouse.down()
  await page.mouse.move((widgetBeforeDrag?.x ?? 0) + 220, (widgetBeforeDrag?.y ?? 0) - 120, {
    steps: 14,
  })
  await page.mouse.up()
  // Compare the grid tiles (exact cell boxes), not the inner buttons: a
  // two-line label makes the button taller than the cell, so two icons that
  // legitimately sit in vertically adjacent cells would otherwise "overlap".
  const browserAfterWidgetDrag = await page.getByTestId('desktop-item-Agent Browser.lnk').boundingBox()
  const filesAfterWidgetDrag = await page.getByTestId('desktop-item-Files.lnk').boundingBox()
  expect(boxesOverlap(browserAfterWidgetDrag, filesAfterWidgetDrag)).toBeFalsy()

  await openFromAllApps(page, 'settings')
  await expect(page.getByText('Software Info')).toBeVisible()
  const windowBeforeDrag = await page.getByTestId('window-settings').boundingBox()
  await page.getByTestId('window-drag-settings').hover()
  await page.mouse.down()
  await page.mouse.move((windowBeforeDrag?.x ?? 0) + 180, (windowBeforeDrag?.y ?? 0) + 96, {
    steps: 16,
  })
  await page.mouse.up()
  const windowAfterDrag = await page.getByTestId('window-settings').boundingBox()
  expect(windowAfterDrag?.x).not.toBe(windowBeforeDrag?.x)
  const windowBeforeResize = await page.getByTestId('window-settings').boundingBox()
  await page.getByTestId('window-resize-right-settings').hover()
  await page.mouse.down()
  await page.mouse.move(
    (windowBeforeResize?.x ?? 0) + (windowBeforeResize?.width ?? 0) + 120,
    (windowBeforeResize?.y ?? 0) + (windowBeforeResize?.height ?? 0) / 2,
    { steps: 14 },
  )
  await page.mouse.up()
  const windowAfterWidthResize = await page.getByTestId('window-settings').boundingBox()
  expect(windowAfterWidthResize?.width).toBeGreaterThan(windowBeforeResize?.width ?? 0)
  await expect(page.getByTestId('window-resize-bottom-left-settings')).toBeVisible()
  await page.getByTestId('window-resize-bottom-right-settings').hover()
  await page.mouse.down()
  await page.mouse.move(
    (windowAfterWidthResize?.x ?? 0) + (windowAfterWidthResize?.width ?? 0) + 90,
    (windowAfterWidthResize?.y ?? 0) + (windowAfterWidthResize?.height ?? 0) + 90,
    { steps: 14 },
  )
  await page.mouse.up()
  const windowAfterResize = await page.getByTestId('window-settings').boundingBox()
  expect(windowAfterResize?.height ?? 0).toBeGreaterThan(500)

  await page
    .getByTestId('window-settings')
    .getByRole('button', { name: 'Close' })
    .click()
  await expect(page.getByTestId('window-settings')).toHaveCount(0)

  await openFromAllApps(page, 'settings')
  await expect(page.getByTestId('window-settings')).toBeVisible()
  const reopenedWindow = await page.getByTestId('window-settings').boundingBox()
  expect(Math.abs((reopenedWindow?.x ?? 0) - (windowAfterResize?.x ?? 0))).toBeLessThan(2)
  expect(Math.abs((reopenedWindow?.y ?? 0) - (windowAfterResize?.y ?? 0))).toBeLessThan(2)
  expect(Math.abs((reopenedWindow?.width ?? 0) - (windowAfterResize?.width ?? 0))).toBeLessThan(2)
  expect(Math.abs((reopenedWindow?.height ?? 0) - (windowAfterResize?.height ?? 0))).toBeLessThan(2)

  await page.setViewportSize({ width: 960, height: 720 })
  await expect(page.getByTestId('window-settings')).toBeVisible()
  const hasOverflowAtDesktopMinimum = await page.evaluate(() => ({
    horizontal: document.documentElement.scrollWidth > window.innerWidth,
    vertical: document.documentElement.scrollHeight > window.innerHeight,
  }))
  expect(hasOverflowAtDesktopMinimum.horizontal).toBeFalsy()
  expect(hasOverflowAtDesktopMinimum.vertical).toBeFalsy()

  await page.setViewportSize({ width: 780, height: 560 })
  await expect(page.getByTestId('window-settings')).toBeInViewport({ ratio: 1 })
  const constrainedWindow = await page.getByTestId('window-settings').boundingBox()
  const closeButtonBox = await page
    .getByTestId('window-settings')
    .getByRole('button', { name: 'Close' })
    .boundingBox()
  expect((constrainedWindow?.x ?? 0) + (constrainedWindow?.width ?? 0)).toBeLessThanOrEqual(780)
  expect(constrainedWindow?.y ?? 0).toBeGreaterThanOrEqual(0)
  expect((constrainedWindow?.y ?? 0) + (constrainedWindow?.height ?? 0)).toBeLessThanOrEqual(560)
  expect((closeButtonBox?.x ?? 0) + (closeButtonBox?.width ?? 0)).toBeLessThanOrEqual(780)
  expect(closeButtonBox?.y ?? 0).toBeLessThanOrEqual(560)
  const hasPageOverflow = await page.evaluate(() => ({
    horizontal: document.documentElement.scrollWidth > window.innerWidth,
    vertical: document.documentElement.scrollHeight > window.innerHeight,
  }))
  expect(hasPageOverflow.horizontal).toBeFalsy()
  expect(hasPageOverflow.vertical).toBeFalsy()

  await page.setViewportSize({ width: 1280, height: 720 })
  await expect(page.getByTestId('window-settings')).toBeVisible()
  await page
    .getByTestId('window-settings')
    .getByRole('button', { name: 'Appearance' })
    .click()
  await page.getByRole('combobox', { name: 'Language' }).selectOption('zh-CN')
  await page
    .getByTestId('window-settings')
    .getByRole('button', { name: '通用' })
    .click()
  await expect(page.getByText('软件信息')).toBeVisible()
  await page.getByLabel('关闭').click()

  expect(consoleErrors).toEqual([])
})

test('double-clicking a window title bar toggles maximize and restore', async ({
  page,
}) => {
  await page.goto('/?scenario=normal')

  await openFromAllApps(page, 'settings')

  const settingsWindow = page.getByTestId('window-settings')
  const titleBar = page.getByTestId('window-drag-settings')
  const windowedBounds = await settingsWindow.boundingBox()

  await titleBar.dblclick()

  await expect(
    settingsWindow.getByRole('button', { name: 'Restore' }),
  ).toBeVisible()
  await expect(page.getByTestId('window-resize-right-settings')).toHaveCount(0)
  const maximizedBounds = await settingsWindow.boundingBox()
  expect(maximizedBounds?.width).toBeGreaterThan(windowedBounds?.width ?? 0)
  expect(maximizedBounds?.height).toBeGreaterThan(windowedBounds?.height ?? 0)

  await titleBar.dblclick()

  await expect(
    settingsWindow.getByRole('button', { name: 'Maximize' }),
  ).toBeVisible()
  await expect(page.getByTestId('window-resize-right-settings')).toBeVisible()
  const restoredBounds = await settingsWindow.boundingBox()
  expect(restoredBounds?.x).toBeCloseTo(windowedBounds?.x ?? 0, 0)
  expect(restoredBounds?.y).toBeCloseTo(windowedBounds?.y ?? 0, 0)
  expect(restoredBounds?.width).toBeCloseTo(windowedBounds?.width ?? 0, 0)
  expect(restoredBounds?.height).toBeCloseTo(windowedBounds?.height ?? 0, 0)
})

test('AI Center opens its panel content from All apps', async ({
  page,
}) => {
  const consoleErrors: string[] = []
  page.on('console', (message) => {
    if (message.type() === 'error') {
      consoleErrors.push(message.text())
    }
  })

  await page.goto('/?scenario=normal')

  await openFromAllApps(page, 'ai-center')
  await expect(page.getByTestId('window-ai-center')).toBeVisible()
  await expect(page.getByText('AI is not set up yet')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Add a Provider' })).toBeVisible()
  await page.getByRole('button', { name: 'Providers', exact: true }).click()
  await expect(page.getByTestId('aicenter-provider-global-settings')).toBeVisible()
  const feed = page.getByTestId('aicenter-config-feed')
  await expect(feed.getByText('Configuration subscription', { exact: true })).toBeVisible()
  await expect(feed.getByTestId('aicenter-config-feed-state')).toHaveAttribute('data-state', 'ok')
  await expect(feed).toContainText('Config revision 27')
  // A local override that hides a newer official release is named.
  await expect(feed.getByTestId('aicenter-config-feed-shadow')).toHaveText('The local override of openai Model Driver hides the official version released 2026-12-03.')

  await feed.getByTestId('aicenter-config-feed-details').click()
  await expect(feed.getByTestId('aicenter-config-feed-source')).toContainText('https://buckyos.org/config_feed')
  await expect(feed.getByTestId('aicenter-config-feed-stream')).toHaveCount(0)
  await expect(feed.getByTestId('aicenter-config-feed-detail')).toContainText('did:web:buckyos.org')
  await expect(feed.getByTestId('aicenter-config-feed-detail')).toContainText('All Providers use config revision 27.')

  await feed.getByTestId('aicenter-config-feed-check').click()
  await expect(feed.getByTestId('aicenter-config-feed-check-result')).toHaveText('Checked: nothing changed')

  await feed.getByTestId('aicenter-config-feed-settings').click()
  await expect(page.getByTestId('settings-config-feed-page')).toBeVisible()
  await expect(page.getByTestId('config-feed-publisher-did:web:buckyos.org')).toContainText('Trust: all domains 100')

  expect(consoleErrors).toEqual([])
})

test('SN Router is shown as a system-managed provider', async ({ page }) => {
  await page.goto('/?scenario=normal&aiccScenario=populated')

  await openFromAllApps(page, 'ai-center')
  await page.getByRole('button', { name: 'Providers', exact: true }).click()

  await expect(page.getByText('SN Router', { exact: true }).first()).toBeVisible()
  await expect(page.getByText('System managed', { exact: true }).first()).toBeVisible()
  await page.getByRole('button', { name: 'Provider actions' }).click()
  await expect(page.getByText('Refresh models', { exact: true })).toBeVisible()
  await expect(page.getByText('Update Key', { exact: true })).toHaveCount(0)
  await expect(page.getByText('Delete', { exact: true })).toBeVisible()

  // It is already there, so Add Provider does not offer it.
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'Add Provider' }).click()
  await expect(page.getByRole('button', { name: /BuckyOS AICC/ })).toBeVisible()
  await expect(page.getByRole('button', { name: /SN Router/ })).toHaveCount(0)
})

test('systest opens its zone subdomain inside a desktop window', async ({ page }) => {
  const consoleErrors: string[] = []
  page.on('console', (message) => {
    if (message.type() === 'error') {
      consoleErrors.push(message.text())
    }
  })

  const callbacks = await routeAppHost(
    page,
    'http://systest.localhost:4173/**',
    '<main data-testid="systest-fixture">Systest fixture</main>',
  )

  await page.goto('/?scenario=normal')

  await openFromAllApps(page, 'systest')
  await expect(page.getByTestId('window-systest')).toBeVisible()
  await expect(
    page.frameLocator('[data-testid="systest-frame"]').getByTestId('systest-fixture'),
  ).toHaveText('Systest fixture')
  expect(callbacks).toHaveLength(1)
  await expect(page.getByTestId('systest-frame')).toHaveAttribute('src', callbacks[0])
  const callback = new URL(callbacks[0])
  expect(callback.origin + callback.pathname).toBe('http://systest.localhost:4173/sso_callback')
  expect(callback.searchParams.get('nonce')).toMatch(/^\d+$/)
  expect(callback.searchParams.get('redirect_url')).toMatch(/^http:\/\/systest\.localhost:4173\/\?locale=en#bfp=[\da-f-]{36}$/)

  expect(consoleErrors).toEqual([])
})

test('large window can move offscreen while keeping title bar reachable', async ({
  page,
}) => {
  await page.goto('/?scenario=normal')

  await openFromAllApps(page, 'settings')
  await expect(page.getByTestId('window-settings')).toBeVisible()

  const windowBeforeResize = await page.getByTestId('window-settings').boundingBox()
  await page.getByTestId('window-resize-right-settings').hover()
  await page.mouse.down()
  await page.mouse.move(
    (windowBeforeResize?.x ?? 0) + (windowBeforeResize?.width ?? 0) + 180,
    (windowBeforeResize?.y ?? 0) + 80,
    { steps: 16 },
  )
  await page.mouse.up()

  const windowAfterWidthResize = await page.getByTestId('window-settings').boundingBox()
  await page.getByTestId('window-resize-bottom-right-settings').hover()
  await page.mouse.down()
  await page.mouse.move(
    (windowAfterWidthResize?.x ?? 0) + (windowAfterWidthResize?.width ?? 0) + 160,
    (windowAfterWidthResize?.y ?? 0) + (windowAfterWidthResize?.height ?? 0) + 140,
    { steps: 16 },
  )
  await page.mouse.up()

  const desktopViewport = page.viewportSize()
  await page.getByTestId('window-drag-settings').hover()
  await page.mouse.down()
  await page.mouse.move(
    (desktopViewport?.width ?? 1280) + 640,
    (desktopViewport?.height ?? 720) + 420,
    { steps: 20 },
  )
  await page.mouse.up()

  const offscreenWindow = await page.getByTestId('window-settings').boundingBox()
  const offscreenTitleBar = await page.getByTestId('window-drag-settings').boundingBox()
  expect((offscreenWindow?.x ?? 0) + (offscreenWindow?.width ?? 0)).toBeGreaterThan(
    desktopViewport?.width ?? 1280,
  )
  expect((offscreenWindow?.y ?? 0) + (offscreenWindow?.height ?? 0)).toBeGreaterThan(
    desktopViewport?.height ?? 720,
  )
  expect(
    visibleLength(
      offscreenTitleBar?.x ?? 0,
      offscreenTitleBar?.width ?? 0,
      desktopViewport?.width ?? 1280,
    ),
  ).toBeGreaterThan(80)
  expect(offscreenTitleBar?.y ?? 0).toBeGreaterThanOrEqual(0)
  expect((offscreenTitleBar?.y ?? 0) + (offscreenTitleBar?.height ?? 0)).toBeLessThanOrEqual(
    desktopViewport?.height ?? 720,
  )
})

test('empty and error states render', async ({ page }) => {
  await page.goto('/?scenario=empty')
  await expect(page.getByText('Layout is empty')).toBeVisible()

  await page.goto('/?scenario=error')
  await expect(page.getByText('Failed to load the desktop')).toBeVisible()
  await expect(page.getByText('Please try again later.')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Retry' })).toBeVisible()
})

async function routeRealDesktop(page: Page) {
  await page.addInitScript(() => localStorage.setItem('buckyos.prototype.locale.v1', 'zh-CN'))
  await page.route('**/src/runtime.ts*', route => route.fulfill({
    contentType: 'text/javascript',
    body: 'export const DESKTOP_USE_MOCK = false; export const isMockRuntime = () => false; export const waitForMockLatency = async () => {};',
  }))

  const rpc = { available: true, calls: 0, access: {} as { is_zone_owner?: boolean; has_sn?: boolean }, apps: ['reader', 'editor'], pending: undefined as Promise<void> | undefined }
  await page.exposeFunction('listDesktopApps', async (user: string) => {
    rpc.calls++
    await rpc.pending
    if (!rpc.available) throw new Error('apps.list unavailable: session_token=private-fixture-token')
    const apps = rpc.apps.map(name => ({
      name, app_id: name, app_instance_id: name + '@alice', owner_user_id: 'alice', web_hosts: [name], runtime_type: 'service',
    }))
    return { user_id: user, total: apps.length, apps, ...rpc.access }
  })
  await page.route('**/src/main.tsx*', async route => {
    const response = await route.fetch()
    const setup = `
      const account = window.fixtureAccount = { user_id: 'alice', user_name: 'alice', user_type: 'admin', session_token: 'fixture' }
      Object.assign(buckyos, {
        initBuckyOS: async () => {},
        getZoneHostName: () => window.fixtureZone ?? 'localhost',
        getZoneServiceURL: () => '/kapi/control-panel',
        getAppId: () => 'control-panel',
        getTaskManagerClient: () => ({ listTaskSchemas: async () => [] }),
        getCurrentIdentity: async () => {
          if (window.failNextIdentity) {
            window.failNextIdentity = false
            throw new Error('identity lookup unavailable')
          }
          return { kind: 'account', ...account, did: 'did:test:' + account.user_id, zone_host: buckyos.getZoneHostName(), restricted: false }
        },
        getAccountInfo: async () => account,
        getServiceRpcClient: () => ({ getSessionToken: () => account.session_token, call: async (method, params) => {
          if (method === 'apps.list') return window.listDesktopApps(account.user_id)
          if (method.startsWith('sn.account.')) return window.snAccountCall(method, params)
          if (method.startsWith('provider.')) return window.providerCall(method, params)
          if (method === 'system.metrics') return {cpu: {usagePercent: 1}, memory: {usagePercent: 1}, disk: {usagePercent: 1}, network: {}}
          if (method === 'auth.prepare_app_launch') {
            const callback = new URL('/sso_callback', params.redirect_url)
            callback.searchParams.set('redirect_url', params.redirect_url)
            return { status: 'ready', callback_url: callback.href }
          }
          if (method === 'agent.list') return { agents: [] }
          if (method === 'user.main_agent.get') return { agent_id: null, did: null, explicit: false }
          if (method === 'notify.list') return { items: [], next_cursor: null }
          if (method === 'user.get') return account
          return {}
        } }),
      });
    `
    await route.fulfill({ response, body: setup + await response.text() })
  })
  await page.route('**/api/desktop', async route => {
    const data = route.request().postDataJSON().action === 'items.list'
      ? { path: '/home/' + await page.evaluate(() => Reflect.get(window, 'fixtureAccount').user_id) + '/Desktop', created: false, items: [] }
      : { value: null, exists: false }
    return route.fulfill({ json: { ok: true, data } })
  })
  const launches = await routeAppHost(page, /^http:\/\/(reader|editor)\.localhost:/, '<textarea></textarea>')
  return { rpc, launches }
}

test('real desktop ignores mock scenarios and retries a failed app list', async ({ page, context }) => {
  const mockRequests: string[] = []
  page.on('request', request => {
    if (new URL(request.url()).pathname.startsWith('/src/mock/')) mockRequests.push(request.url())
  })
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  const { rpc } = await routeRealDesktop(page)
  rpc.available = false
  await page.goto('/?scenario=error&contentApps=invalid')
  await expect(page.getByText('桌面加载失败', { exact: true })).toBeVisible()
  await expect(page.getByText('暂时无法获取应用列表。', { exact: true })).toBeVisible()
  await expect(page.getByText('请稍后重试。', { exact: true })).toBeVisible()
  const diagnostics = page.getByTestId('desktop-load-diagnostics')
  await expect(diagnostics).toHaveText(/^stage=apps\.list\ncode=[\w.-]+\ntime=\d{4}-\d{2}-\d{2}T[\d:.]+Z$/)
  await expect(page.locator('body')).not.toContainText('private-fixture-token')
  await page.getByTestId('desktop-copy-diagnostics').click()
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(await diagnostics.textContent())
  expect(rpc.calls).toBeGreaterThan(0)
  rpc.available = true
  await page.getByRole('button', { name: '重试', exact: true }).click()
  await expect(page.getByTestId('desktop-taskbar')).toBeAttached()

  for (const width of [375, 1280]) {
    const before = rpc.calls
    await page.setViewportSize({ width, height: 800 })
    await expect.poll(() => rpc.calls).toBeGreaterThan(before)
  }
  expect(mockRequests).toEqual([])
})

test('real desktop opens My SN on demand, refreshes on return and hides it on access loss', async ({ page, context }, testInfo) => {
  const { rpc } = await routeRealDesktop(page)
  rpc.access = { is_zone_owner: true, has_sn: true }
  const account = {
    account_name: 'alice', sn: 'sn.example', relay: 'relay.example',
    balance: { unit: 'cent', balance: '-9007199254740993' },
    provider: { state: 'enabled', settings_revision: 3 },
    upstream: { state: 'switching', base_url: 'https://ai.example/kapi/aicc' },
    can_recharge: true, can_manage: true,
  }
  const calls: string[] = []
  const logs: string[] = []
  page.on('console', message => logs.push(message.text()))
  const url = 'https://sn.example/api/user/sso_callback?nonce=12943701'
  let allowNavigation!: () => void
  const ready = new Promise<void>(resolve => { allowNavigation = resolve })
  await page.exposeFunction('snAccountCall', async (method: string, params: { target: string }) => {
    if (method === 'sn.account.status') return account
    calls.push(params.target)
    await ready
    return { url }
  })
  await context.route('https://sn.example/**', route => route.fulfill({ contentType: 'text/html', body: '<title>SN</title>' }))
  await page.goto('/')
  await openFromAllApps(page, 'my-sn-account')
  const panel = page.getByTestId('my-sn-account')
  await expect(panel).toContainText('alice')
  await expect(panel.getByTestId('sn-provider')).toContainText('已启用')
  await expect(panel.getByTestId('sn-provider').getByRole('button')).toHaveCount(0)
  for (const text of ['sn.example', 'relay.example', 'ai.example', '正在切换服务器']) await expect(panel).toContainText(text)
  await expect(panel.getByTestId('sn-account-balance')).toHaveText('-US$90,071,992,547,409.93')
  expect(calls).toEqual([])
  await panel.screenshot({ path: testInfo.outputPath('desktop.png') })
  const [tab] = await Promise.all([page.waitForEvent('popup'), panel.getByRole('button', { name: '充值' }).click()])
  await expect(tab).toHaveURL('about:blank')
  expect(await tab.evaluate(() => window.opener)).toBeNull()
  allowNavigation()
  await expect(tab).toHaveURL(url)
  expect(calls).toEqual(['recharge'])
  account.balance = { unit: 'credit', balance: '12.123456' }
  await tab.close()
  await page.bringToFront()
  await page.evaluate(() => window.dispatchEvent(new Event('focus')))
  await expect(panel.getByTestId('sn-account-balance')).toHaveText('12.123456 积分')
  const opened: string[] = []
  await page.exposeFunction('openExternally', (value: string) => { opened.push(value) })
  await page.evaluate(() => { Object.assign(window, { BuckyApi: { openExternalUrl: Reflect.get(window, 'openExternally') } }) })
  await panel.getByRole('button', { name: '管理账号' }).click()
  await expect.poll(() => opened).toEqual([url])
  expect(context.pages()).toHaveLength(1)
  expect(calls).toEqual(['recharge', 'manage'])
  await page.evaluate(() => {
    Reflect.deleteProperty(window, 'BuckyApi')
    window.open = () => null
  })
  await panel.getByRole('button', { name: '充值' }).click()
  await expect(page.getByTestId('shell-failure-dialog')).toContainText('允许此 Zone 打开弹窗')
  await page.getByTestId('shell-failure-dialog').getByRole('button').click()
  expect(calls).toEqual(['recharge', 'manage'])
  expect(logs.join('')).not.toContain('12943701')
  expect(await page.evaluate(() => JSON.stringify([localStorage, sessionStorage, document.body.innerHTML]))).not.toContain('12943701')
  rpc.access.has_sn = false
  const before = rpc.calls
  await page.setViewportSize({ width: 390, height: 844 })
  await expect.poll(() => rpc.calls).toBeGreaterThan(before)
  await expect(panel).toHaveCount(0)
  await page.setViewportSize({ width: 1280, height: 800 })
  await expect(page.getByTestId('desktop-taskbar')).toBeAttached()
  await expect(panel).toHaveCount(0)
})

test('My SN validates the current SN before restoring a missing provider and never writes on a failed check', async ({ page }, testInfo) => {
  const { rpc } = await routeRealDesktop(page)
  rpc.access = { is_zone_owner: true, has_sn: true }
  let state = 'missing'
  await page.exposeFunction('snAccountCall', () => ({
    account_name: 'alice', sn: 'sn.example:8443', relay: 'relay.example',
    balance: { unit: 'cent', balance: '1250' }, can_recharge: true, can_manage: true,
    upstream: { state: 'ready', base_url: 'https://ai.example/kapi/aicc' },
    provider: { state, settings_revision: 42 },
  }))
  const calls: { method: string; params: Record<string, unknown> }[] = []
  let release!: () => void
  const pending = new Promise<void>(resolve => { release = resolve })
  await page.exposeFunction('providerCall', async (method: string, params: Record<string, unknown>) => {
    calls.push({ method, params })
    if (calls.length === 1) return { errors: ['SN is on hold'], base_url_reachable: true, auth_valid: false }
    if (method === 'provider.validate') {
      await pending
      return { base_url_reachable: true, auth_valid: true, errors: [] }
    }
    if (method === 'provider.add') state = 'enabled'
    return { ok: true }
  })
  await page.goto('/')
  await openFromAllApps(page, 'my-sn-account')
  const panel = page.getByTestId('my-sn-account')
  const provider = panel.getByTestId('sn-provider')
  const restore = provider.getByRole('button', { name: '恢复并启用' })
  await expect(restore).toBeVisible()
  await panel.screenshot({ path: testInfo.outputPath('restore.png') })
  await restore.click()
  await expect(provider.getByRole('alert')).toContainText('SN is on hold')
  expect(calls.map(call => call.method)).toEqual(['provider.validate'])
  await restore.click()
  await expect(provider.getByRole('button')).toBeDisabled()
  await expect(panel.getByRole('button', { name: '刷新账号信息' })).toBeDisabled()
  release()
  await expect(provider).toContainText('已启用')
  await expect(provider.getByRole('button')).toHaveCount(0)
  await expect(provider.getByRole('alert')).toHaveCount(0)
  expect(calls.map(call => call.method)).toEqual(['provider.validate', 'provider.validate', 'provider.add'])
  expect(calls[2].params).toEqual(calls[1].params)
  expect(calls[2].params).toMatchObject({
    provider_instance_name: 'sn-aicc-provider', provider_profile_id: 'zone-aicc',
    base_url: 'https://sn.example:8443/kapi/aicc', auto_sync_models: true,
    auth: { mode: 'dynamic_login', login_profile: 'zone-aicc', login_endpoint: 'https://sn.example:8443' },
    credentials: { session: { runtime_ref: 'runtime://zone-aicc-login' } },
  })
})

test('My SN on a phone only re-enables the disabled instance at its current revision', async ({ page }, testInfo) => {
  const { rpc } = await routeRealDesktop(page)
  rpc.access = { is_zone_owner: true, has_sn: true }
  await page.setViewportSize({ width: 320, height: 568 })
  let provider: { state: string; settings_revision: number } | null = null
  const calls: unknown[] = []
  await page.exposeFunction('snAccountCall', () => ({
    account_name: 'alice', sn: 'sn.example', provider, upstream: null, balance_error: 'unsupported',
  }))
  await page.exposeFunction('providerCall', (method: string, params: unknown) => {
    calls.push({ method, params })
    if (calls.length === 1) {
      provider = { state: 'disabled', settings_revision: 8 }
      throw new Error('settings_revision_conflict')
    }
    provider = { state: 'enabled', settings_revision: 9 }
    return { ok: true, settings_revision: 9 }
  })
  await page.goto('/app/my-sn-account')
  const row = page.getByTestId('sn-provider')
  await expect(row).toContainText('无法获取 Provider 状态')
  await expect(row.getByRole('button')).toHaveCount(0)
  provider = { state: 'conflict', settings_revision: 6 }
  await page.getByRole('button', { name: '刷新账号信息' }).click()
  await expect(row).toContainText('同名 Provider')
  await expect(row.getByRole('button')).toHaveCount(0)
  provider = { state: 'disabled', settings_revision: 7 }
  await page.getByRole('button', { name: '刷新账号信息' }).click()
  const enable = row.getByRole('button', { name: '启用', exact: true })
  await expect(enable).toBeInViewport()
  await page.screenshot({ path: testInfo.outputPath('enable.png') })
  await enable.click()
  await expect(row.getByRole('alert')).toContainText('无法启用')
  await enable.click()
  await expect(row).toContainText('已启用')
  expect(calls).toEqual([7, 8].map(settings_revision => ({
    method: 'provider.update', params: { provider_instance_name: 'sn-aicc-provider', settings_revision, enabled: true },
  })))
})

test('real desktop on a phone keeps the account and relay when the SN is down and hides unsupported billing', async ({ page }, testInfo) => {
  const { rpc } = await routeRealDesktop(page)
  rpc.access = { is_zone_owner: true, has_sn: true }
  await page.setViewportSize({ width: 320, height: 568 })
  let unsupported = false
  await page.exposeFunction('snAccountCall', () => ({
    account_name: 'alice', sn: 'sn.example', relay: 'relay.example',
    balance: null, balance_error: unsupported ? 'unsupported' : 'unavailable',
    upstream: null, can_recharge: !unsupported, can_manage: !unsupported,
  }))
  await page.goto('/app/my-sn-account')
  const panel = page.getByTestId('my-sn-account')
  await expect(panel).toContainText('暂时无法从 SN 获取余额')
  await expect(panel).toContainText('relay.example')
  await expect(panel.getByRole('button', { name: '管理账号' })).toBeInViewport()
  expect(await panel.evaluate(el => el.scrollWidth - el.clientWidth)).toBe(0)
  await panel.screenshot({ path: testInfo.outputPath('phone.png') })
  unsupported = true
  await panel.getByRole('button', { name: '刷新账号信息' }).click()
  await expect(panel.getByRole('button', { name: '充值' })).toHaveCount(0)
  await expect(panel.getByRole('button', { name: '管理账号' })).toHaveCount(0)
  await expect(panel).not.toContainText('AI 余额')
  await expect(panel).toContainText('relay.example')
})

test('real desktop denies the standalone SN page to a non-owner even when the Zone has an SN', async ({ page }) => {
  const { rpc } = await routeRealDesktop(page)
  rpc.access = { is_zone_owner: false, has_sn: true }
  const calls: string[] = []
  await page.exposeFunction('snAccountCall', (method: string) => { calls.push(method) })
  await page.goto('/app/my-sn-account')
  await expect(page.getByTestId('desktop-taskbar')).toBeAttached()
  await page.getByTestId('desktop-taskbar-avatar').click()
  await page.getByTestId('taskbar-all-apps').click()
  await expect(page.getByTestId('all-apps-item-settings')).toBeVisible()
  await expect(page.getByTestId('all-apps-item-my-sn-account')).toHaveCount(0)
  await expect(page.getByTestId('all-apps-item-terminal')).toHaveCount(0)
  expect(calls).toEqual([])
})

for (const reason of ['denied', 'offline']) {
  test(`native My SN requests close after the handshake when apps.list is ${reason}`, async ({ page }) => {
    const { rpc } = await routeRealDesktop(page)
    rpc.access = { is_zone_owner: false, has_sn: true }
    rpc.available = reason !== 'offline'
    const calls: string[] = []
    await page.exposeFunction('snAccountCall', (method: string) => { calls.push(method) })
    await asClientTab(page)
    await page.goto('/app/my-sn-account')
    const messages = () => page.evaluate(() => Reflect.get(window, '__posted').map((message: { type: string }) => message.type))
    await expect.poll(messages).toContain('window.requestClose')
    const types = await messages()
    expect(types.filter((type: string) => type === 'window.requestClose')).toHaveLength(1)
    expect(types.indexOf('frame.hello')).toBeLessThan(types.indexOf('window.requestClose'))
    await expect(page.getByTestId('my-sn-account')).toHaveCount(0)
    expect(calls).toEqual([])
  })
}

async function realDesktopWithWindows(page: Page) {
  const { rpc, launches } = await routeRealDesktop(page)
  await page.goto('/')
  await expect(page.getByTestId('desktop-taskbar')).toBeAttached()
  const reader = await page.evaluate(async () => {
    const { desktopUIStore } = await import('/src/models/DesktopUIDataModel.ts')
    await desktopUIStore.refreshWorkspaces()
    return desktopUIStore.openAppWindow('reader@alice')
  })
  const readerFrame = page.locator('iframe[src*="reader.localhost"]')
  await expect(readerFrame.contentFrame().locator('textarea')).toBeVisible()
  await page.evaluate(async id => {
    const { desktopUIStore } = await import('/src/models/DesktopUIDataModel.ts')
    desktopUIStore.minimizeWindow(id!)
    const editor = desktopUIStore.openAppWindow('editor@alice')
    desktopUIStore.updateWindowGeometry(editor!, { x: 85, y: 90, width: 760, height: 460 })
  }, reader)
  const draft = page.frameLocator('iframe[src*="editor.localhost"]').locator('textarea')
  await draft.fill('unsaved draft')
  const windows = () => page.evaluate(async () => {
    const { desktopUIStore } = await import('/src/models/DesktopUIDataModel.ts')
    return desktopUIStore.getSnapshot().runtime.windows
  })
  const before = await windows()
  expect(before.map(w => w.state)).toEqual(['minimized', 'windowed'])
  const checkWindows = async () => {
    await expect(readerFrame).toBeAttached()
    await expect(draft).toHaveValue('unsaved draft')
    await expect(draft).toBeFocused()
    expect(await windows()).toEqual(before)
    expect(launches).toHaveLength(2)
  }
  return { rpc, readerFrame, draft, windows, checkWindows }
}

test('real desktop keeps live web windows across a failed reinitialization and retry', async ({ page }) => {
  const { rpc, readerFrame, draft, windows, checkWindows } = await realDesktopWithWindows(page)
  const init = (zone = 'localhost') => page.evaluate(async fixtureZone => {
    Object.assign(window, { fixtureZone })
    const { desktopUIStore } = await import('/src/models/DesktopUIDataModel.ts')
    const { formFactor, scenario } = desktopUIStore.getSnapshot()
    await desktopUIStore.init(formFactor, scenario)
  }, zone)

  rpc.available = false
  await init()
  const retry = page.getByRole('button', { name: '重试', exact: true })
  await expect(retry).toBeVisible()
  await expect(page.getByTestId('desktop-load-diagnostics')).toContainText('apps.list')
  await expect(page.locator('body')).not.toContainText('private-fixture-token')
  await checkWindows()
  rpc.available = true
  const calls = rpc.calls
  await retry.click()
  await expect(page.getByTestId('desktop-load-error')).toHaveCount(0)
  expect(rpc.calls).toBe(calls + 1)
  await checkWindows()

  rpc.apps = ['editor']
  await init()
  await expect(readerFrame).toHaveCount(0)
  await expect(draft).toHaveValue('unsaved draft')
  expect((await windows()).map(w => w.appId)).toEqual(['editor@alice'])
  await init('other.localhost')
  await expect(page.getByTestId('desktop-taskbar')).toBeAttached()
  await expect(page.getByTestId('web-app-frame')).toHaveCount(0)
  expect(await windows()).toEqual([])
})

test('real desktop survives an identity lookup failure on focus and clears windows on sign-out elsewhere', async ({ page }) => {
  const { checkWindows } = await realDesktopWithWindows(page)
  await page.evaluate(() => {
    Object.assign(window, { failNextIdentity: true })
    window.dispatchEvent(new Event('focus'))
  })
  await page.waitForFunction(() => 'failNextIdentity' in window && window.failNextIdentity === false)
  await checkWindows()

  await page.evaluate(() => {
    const key = 'buckyos.identity'
    const oldValue = JSON.stringify({ kind: 'account', user_id: 'alice', user_type: 'admin', did: 'did:test:alice', zone_host: 'localhost', restricted: false })
    localStorage.removeItem(key)
    window.dispatchEvent(new StorageEvent('storage', { key, oldValue, newValue: null, storageArea: localStorage }))
  })
  await expect(page.getByTestId('web-app-frame')).toHaveCount(0)
  await expect(page.getByTestId('desktop-load-diagnostics')).toContainText('stage=session')
})

test('real desktop keeps the editor mounted on a phone when the app list is unavailable', async ({ page }) => {
  const { rpc, draft } = await realDesktopWithWindows(page)
  rpc.available = false
  await page.setViewportSize({ width: 375, height: 780 })
  const notice = page.getByTestId('desktop-load-error')
  await expect(notice).toBeInViewport({ ratio: 1 })
  await expect(notice).toContainText('现有应用窗口已保留')
  await notice.getByRole('button', { name: '关闭' }).click()
  await expect(notice).toHaveCount(0)
  await expect(draft).toHaveValue('unsaved draft')
  await draft.fill('updated while offline')
  rpc.available = true
  await page.setViewportSize({ width: 1280, height: 800 })
  await expect(page.getByTestId('desktop-taskbar')).toBeAttached()
  await expect(draft).toHaveValue('updated while offline')
})

test('real desktop discards a previous account’s pending refresh when the user changes', async ({ page }) => {
  const { rpc, checkWindows, windows } = await realDesktopWithWindows(page)
  const switchTo = (user: string) => page.evaluate(user_id => {
    const key = 'buckyos.identity'
    const oldValue = localStorage.getItem(key)
    Object.assign(Reflect.get(window, 'fixtureAccount'), { user_id, user_name: user_id })
    const newValue = JSON.stringify({ kind: 'account', user_id, user_type: 'admin', did: 'did:test:' + user_id, zone_host: 'localhost', restricted: false })
    localStorage.setItem(key, newValue)
    window.dispatchEvent(new StorageEvent('storage', { key, oldValue, newValue, storageArea: localStorage }))
  }, user)
  await switchTo('alice')
  await checkWindows()
  let release!: () => void
  rpc.pending = new Promise<void>(resolve => { release = resolve })
  const calls = rpc.calls
  const stale = page.evaluate(async () => {
    const { desktopUIStore } = await import('/src/models/DesktopUIDataModel.ts')
    await desktopUIStore.init('desktop')
  })
  await expect.poll(() => rpc.calls).toBe(calls + 1)
  rpc.pending = undefined
  await switchTo('bob')
  await expect(page.getByTestId('web-app-frame')).toHaveCount(0)
  await expect(page.getByTestId('desktop-taskbar')).toBeAttached()
  const afterSwitch = rpc.calls
  release()
  await stale
  expect(rpc.calls).toBe(afterSwitch)
  expect(await windows()).toEqual([])
  await expect(page.getByTestId('desktop-load-error')).toHaveCount(0)
})

test('logout clears persisted desktop auth state before returning to login', async ({
  page,
}) => {
  await page.route('**/sso_logout', async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({ ok: true }),
    })
  })

  await page.goto('/?scenario=normal')
  await page.evaluate(() => {
    window.localStorage.setItem(
      'user_info',
      JSON.stringify({
        user_name: 'Alice',
        user_id: 'did:buckyos:user:alice',
        user_type: 'owner',
      }),
    )
    window.localStorage.setItem(
      'buckyos.account_info.control-panel',
      JSON.stringify({
        user_name: 'Alice',
        user_id: 'did:buckyos:user:alice',
        user_type: 'owner',
        session_token: 'session-token',
      }),
    )
    document.cookie = 'control-panel_token=session-token; Path=/; SameSite=Lax'
  })

  // Log out lives on the profile card that hovering the avatar shows.
  await page.getByRole('button', { name: 'BuckyOS', exact: true }).hover()
  await page.getByTestId('taskbar-profile-card').getByRole('button', { name: 'Log out' }).click()
  await page.waitForURL('**/login?**')

  await expect
    .poll(() =>
      page.evaluate(() => ({
        browserUserInfo: window.localStorage.getItem('user_info'),
        desktopAccountInfo: window.localStorage.getItem(
          'buckyos.account_info.control-panel',
        ),
        appCookie: document.cookie
          .split(';')
          .some((part) => part.trim().startsWith('control-panel_token=')),
      })),
    )
    .toEqual({
      browserUserInfo: null,
      desktopAccountInfo: null,
      appCookie: false,
    })
})

test('demos app renders common controls', async ({ page }) => {
  await page.goto('/?scenario=normal')

  await openFromAllApps(page, 'demos')
  await expect(page.getByTestId('window-demos')).toBeVisible()
  await expect(page.getByText('Control gallery', { exact: true })).toBeVisible()

  await page.getByRole('button', { name: 'Quick menu' }).click()
  await expect(page.getByRole('menuitem', { name: 'Pin to launcher' })).toBeVisible()
  await page.getByRole('menuitem', { name: 'Pin to launcher' }).click()

  await page.getByRole('textbox', { name: 'Search query' }).fill('State matrix')
  await expect(page.getByRole('textbox', { name: 'Search query' })).toHaveValue('State matrix')
  await page.getByRole('button', { name: 'Fullscreen modal' }).click()
  await expect(page.getByText('Fullscreen request: Denied')).toBeVisible()
  await page.getByRole('tab', { name: 'Status' }).click()
  await expect(page.getByText('Control coverage')).toBeVisible()
})

test('desktop taskbar slides out from the avatar, pins, and leaves windows the full screen', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await pinTaskbarApps(page, systemPins)
  await page.goto('/?scenario=normal')

  const avatar = page.getByRole('button', { name: 'BuckyOS', exact: true })
  const menuIcon = avatar.locator('svg')
  const taskbar = page.getByTestId('desktop-taskbar')
  await expect(avatar).toHaveAccessibleDescription('Taskbar')
  await expect(menuIcon).toBeVisible()
  await expect(taskbar).toHaveAttribute('aria-hidden', 'true')
  // The desktop has no status bar: no tray, no connection label.
  await expect(page.getByTestId('status-tray-notifications-button')).toHaveCount(0)
  await expect(page.getByLabel('Status bar')).toHaveCount(0)

  // Auto-hidden taskbar: a maximized window covers the whole viewport and
  // centres its title, clear of the floating avatar.
  await openFromAllApps(page, 'settings')
  const settingsWindow = page.getByTestId('window-settings')
  // A windowed window can also be dragged flush against the top edge.
  const titleBar = await page.getByTestId('window-drag-settings').boundingBox()
  await page.mouse.move((titleBar?.x ?? 0) + 300, (titleBar?.y ?? 0) + 16)
  await page.mouse.down()
  await page.mouse.move((titleBar?.x ?? 0) + 300, 0, { steps: 8 })
  await page.mouse.up()
  expect((await settingsWindow.boundingBox())?.y).toBe(0)
  await page.getByTestId('window-drag-settings').dblclick()
  await expect.poll(async () => settingsWindow.boundingBox()).toEqual({
    x: 0,
    y: 0,
    width: 1280,
    height: 800,
  })
  const title = await page.getByTestId('window-drag-settings').getByText('Settings', { exact: true }).boundingBox()
  expect(Math.abs((title?.x ?? 0) + (title?.width ?? 0) / 2 - 640)).toBeLessThan(16)

  // The taskbar floats over the window without a backdrop and hides on the
  // next outside click.
  await menuIcon.click()
  await expect(taskbar).toHaveAttribute('aria-hidden', 'false')
  await expect(menuIcon).toBeHidden()
  await expect.poll(async () => (await taskbar.boundingBox())?.x).toBe(0)
  expect((await taskbar.boundingBox())?.width).toBe(60)
  // The avatar lands centred in the taskbar's top slot.
  const avatarBox = await avatar.boundingBox()
  expect((avatarBox?.x ?? 0) + (avatarBox?.width ?? 0) / 2).toBeCloseTo(30, 0)
  await page.mouse.click(900, 400)
  await expect(taskbar).toHaveAttribute('aria-hidden', 'true')
  await expect(menuIcon).toBeVisible()

  // Launching from the taskbar also hides it.
  await avatar.click()
  await taskbar.getByRole('button', { name: 'Diagnostics', exact: true }).click()
  await expect(page.getByTestId('window-diagnostics')).toBeVisible()
  await expect(taskbar).toHaveAttribute('aria-hidden', 'true')
  await page.getByTestId('window-diagnostics').getByRole('button', { name: 'Close' }).click()

  // Pinned (from the taskbar's right-click menu): stays after outside
  // clicks, survives a reload, and narrows the maximized window to the
  // space right of it.
  await avatar.click()
  await taskbar.click({ button: 'right', position: { x: 30, y: 600 } })
  const pin = page.getByTestId('taskbar-pin')
  await expect(pin).toHaveAttribute('aria-checked', 'false')
  await pin.click()
  await expect(taskbar).toHaveAttribute('data-pinned', 'true')
  await page.mouse.click(900, 400)
  // A pinned taskbar's avatar holds the profile card instead of hiding it.
  await expect(avatar).toHaveAccessibleDescription('Account')
  await avatar.click()
  await expect(page.getByTestId('taskbar-profile-card')).toBeVisible()
  await expect(taskbar).toHaveAttribute('aria-hidden', 'false')
  await expect.poll(async () => settingsWindow.boundingBox()).toEqual({
    x: 60,
    y: 0,
    width: 1220,
    height: 800,
  })
  await page.reload()
  await expect(taskbar).toHaveAttribute('aria-hidden', 'false')
  await expect(taskbar).toHaveAttribute('data-pinned', 'true')

  // Unpinning leaves it open until the next outside click.
  await taskbar.click({ button: 'right', position: { x: 30, y: 600 } })
  await expect(page.getByTestId('taskbar-pin')).toHaveAttribute('aria-checked', 'true')
  await page.getByTestId('taskbar-pin').click()
  await expect(taskbar).toHaveAttribute('data-pinned', 'false')
  await expect(taskbar).toHaveAttribute('aria-hidden', 'false')
  await page.mouse.click(900, 400)
  await expect(taskbar).toHaveAttribute('aria-hidden', 'true')
})

test('taskbar apps launch from All apps, toggle like Windows 7, and pin from their menu', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await seedDeviceState(page, 'taskbar', { pinned: true })
  await page.goto('/?scenario=normal')

  const taskbar = page.getByTestId('desktop-taskbar')
  await expect(taskbar).toHaveAttribute('aria-hidden', 'false')
  await expect(page.getByTestId('taskbar-app-files')).toHaveCount(0)

  // All apps: a searchable list next to the taskbar; Enter opens the first match.
  await page.getByTestId('taskbar-all-apps').click()
  const allApps = page.getByTestId('all-apps-panel')
  await expect(allApps).toBeVisible()
  await expect(page.getByTestId('all-apps-search')).toBeFocused()
  await page.getByTestId('all-apps-search').fill('file')
  await expect(allApps.getByRole('button', { name: /^Files/ })).toBeVisible()
  await expect(page.getByTestId('all-apps-item-settings')).toHaveCount(0)
  await page.keyboard.press('Enter')
  const files = page.getByTestId('window-files')
  await expect(files).toBeVisible()
  await expect(allApps).toHaveCount(0)

  // A running app joins the taskbar after the pinned ones.
  const filesButton = page.getByTestId('taskbar-app-files')
  await expect(filesButton).toBeVisible()
  await expect(page.getByTestId('taskbar-app-running-files')).toBeVisible()

  // Clicking the front app minimizes it; clicking again restores it.
  await filesButton.click()
  await expect(files).toBeHidden()
  await filesButton.click()
  await expect(files).toBeVisible()

  // Pin it, then close its window: the button stays, without the running mark.
  await filesButton.click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Pin to taskbar' }).click()
  await filesButton.click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Close window' }).click()
  await expect(files).toHaveCount(0)
  await expect(filesButton).toBeVisible()
  await expect(page.getByTestId('taskbar-app-running-files')).toHaveCount(0)

  // The pin survives a reload; unpinning removes the button.
  await page.reload()
  await expect(filesButton).toBeVisible()
  await filesButton.click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Unpin from taskbar' }).click()
  await expect(filesButton).toHaveCount(0)
})

test('taskbar app buttons reorder by dragging', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await pinTaskbarApps(page, systemPins)
  await seedDeviceState(page, 'taskbar', { pinned: true })
  await page.goto('/?scenario=normal')

  const appButtons = page.getByTestId('desktop-taskbar').getByRole('navigation').locator('[data-app-id]')
  const order = () => appButtons.evaluateAll((buttons) => buttons.map((button) => button.getAttribute('data-app-id')))
  const drag = async (appId: string, ontoAppId: string) => {
    const from = await page.getByTestId(`taskbar-app-${appId}`).boundingBox()
    const onto = await page.getByTestId(`taskbar-app-${ontoAppId}`).boundingBox()
    if (!from || !onto) throw new Error('taskbar button missing')
    await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2)
    await page.mouse.down()
    await page.mouse.move(onto.x + onto.width / 2, onto.y + onto.height / 2, { steps: 8 })
    await page.mouse.up()
  }
  await expect.poll(order).toEqual(['settings', 'diagnostics', 'users-agents', 'my-network'])

  // Dropping is not a click: the dragged app does not open.
  await drag('settings', 'users-agents')
  await expect.poll(order).toEqual(['diagnostics', 'users-agents', 'settings', 'my-network'])
  await expect(page.getByTestId('window-settings')).toHaveCount(0)

  // A running app that is not pinned moves too, ahead of pinned ones.
  await page.getByTestId('taskbar-all-apps').click()
  await page.getByTestId('all-apps-search').fill('file')
  await page.keyboard.press('Enter')
  await expect(page.getByTestId('window-files')).toBeVisible()
  await expect.poll(order).toEqual(['diagnostics', 'users-agents', 'settings', 'my-network', 'files'])
  await drag('files', 'diagnostics')
  await expect.poll(order).toEqual(['files', 'diagnostics', 'users-agents', 'settings', 'my-network'])

  // A plain click still works after a drag.
  await page.getByTestId('taskbar-app-diagnostics').click()
  await expect(page.getByTestId('window-diagnostics')).toBeVisible()

  // The pinned order survives a reload.
  await page.reload()
  await expect.poll(order).toEqual(['diagnostics', 'users-agents', 'settings', 'my-network'])
})

test('taskbar show desktop hides every window and brings them back', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await pinTaskbarApps(page, systemPins)
  await seedDeviceState(page, 'taskbar', { pinned: true })
  await page.goto('/?scenario=normal')

  await page.getByTestId('taskbar-app-settings').click()
  const settings = page.getByTestId('window-settings')
  await page.getByTestId('window-drag-settings').dblclick()
  const maximized = await settings.boundingBox()
  await page.getByTestId('taskbar-app-diagnostics').click()
  const diagnostics = page.getByTestId('window-diagnostics')
  await expect(diagnostics).toBeVisible()

  const showDesktop = page.getByTestId('taskbar-show-desktop')
  expect((await showDesktop.boundingBox())?.height).toBeLessThanOrEqual(16)
  await showDesktop.click()
  await expect(settings).toBeHidden()
  await expect(diagnostics).toBeHidden()

  // The second press restores them, maximized state and stacking included.
  await showDesktop.click()
  await expect(settings).toBeVisible()
  await expect(diagnostics).toBeVisible()
  expect(await settings.boundingBox()).toEqual(maximized)
  const z = await page.evaluate(() =>
    ['window-settings', 'window-diagnostics'].map((id) =>
      Number((document.querySelector(`[data-testid="${id}"]`) as HTMLElement).style.zIndex),
    ),
  )
  expect(z[1]).toBeGreaterThan(z[0])
})

test('taskbar profile and system status cards open on hover and hold on click', async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.goto('/?scenario=normal')

  const avatar = page.getByRole('button', { name: 'BuckyOS', exact: true })
  await avatar.hover()
  const profile = page.getByTestId('taskbar-profile-card')
  await expect(profile).toBeVisible()
  await expect(profile.getByRole('button', { name: 'Log out' })).toBeVisible()
  await page.mouse.move(900, 400)
  await expect(profile).toHaveCount(0)

  // Two lines of system status at the bottom of the taskbar.
  await avatar.click()
  const status = page.getByTestId('taskbar-status')
  await expect(status).toContainText(/CPU\s*\d+%/)
  await expect(status).toContainText(/MEM\s*\d+%/)

  await status.hover()
  const details = page.getByTestId('taskbar-status-card')
  await expect(details).toBeVisible()
  await expect(details).toContainText('Memory')
  await expect(details).toContainText('Uptime')
  await expect(details).not.toContainText('Load average')
  await expect(details).not.toContainText('Processes')
  const chart = details.getByTestId('taskbar-token-chart')
  const totals = details.getByTestId('taskbar-token-totals')
  await expect(chart).toBeVisible()
  const buckets = chart.getByTestId('taskbar-token-bucket')
  await expect.poll(() => buckets.count()).toBeGreaterThanOrEqual(12)
  expect(await buckets.count()).toBeLessThanOrEqual(13)
  await expect(buckets.first()).toHaveAccessibleName(/Input: [\d,]+ · Output: [\d,]+/)
  await expect(buckets.first().locator('span').nth(0)).toHaveCSS('background-color', 'oklch(0.72 0.13 62)')
  await expect(buckets.first().locator('span').nth(1)).toHaveCSS('background-color', 'oklch(0.553 0.171 265)')
  await expect(totals).toContainText(/1\s*h/)
  await expect(totals).toContainText(/5\s*h/)
  await expect(totals).toContainText(/24\s*h/)
  await expect(totals).not.toContainText('--')
  const chartBox = await chart.boundingBox()
  const totalsBox = await totals.boundingBox()
  const networkBox = await details.getByText('Network', { exact: true }).boundingBox()
  const storageBox = await details.getByText('Storage', { exact: true }).boundingBox()
  expect(chartBox!.y + chartBox!.height).toBeLessThanOrEqual(totalsBox!.y)
  expect(totalsBox!.y + totalsBox!.height).toBeLessThanOrEqual(networkBox!.y)
  expect(networkBox!.y).toBeLessThan(storageBox!.y)
  await details.screenshot({ path: testInfo.outputPath('system-status-desktop.png') })

  // A click holds the card after the pointer leaves; Escape lets it go.
  await status.click()
  await page.mouse.move(900, 400)
  await page.waitForTimeout(400)
  await expect(details).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(details).toHaveCount(0)
  await expect(page.getByTestId('desktop-taskbar')).toHaveAttribute('aria-hidden', 'false')
})

test('mobile All apps covers the screen and launches the chosen app', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/?scenario=normal')

  await page.getByRole('button', { name: 'BuckyOS', exact: true }).first().click()
  await page.getByTestId('mobile-taskbar').getByTestId('taskbar-all-apps').click()
  const allApps = page.getByTestId('all-apps-panel')
  await expect(allApps).toBeVisible()
  expect(await allApps.boundingBox()).toEqual({ x: 0, y: 0, width: 390, height: 844 })

  await page.getByTestId('all-apps-search').fill('sett')
  await page.getByTestId('all-apps-item-settings').click()
  await expect(allApps).toHaveCount(0)
  await expect(page.getByTestId('mobile-app-header').getByTestId('mobile-header-title')).toHaveText('Settings')
})

test('mobile taskbar mirrors the desktop one: profile card, pinning, status and show desktop', async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 375, height: 844 })
  await pinTaskbarApps(page, systemPins)
  await page.goto('/?scenario=normal')

  const trigger = page.getByTestId('mobile-header-avatar')
  const menuIcon = trigger.locator('svg')
  await expect(trigger).toHaveAccessibleDescription('Taskbar')
  await expect(trigger).toHaveAttribute('aria-expanded', 'false')
  await expect(menuIcon).toBeVisible()
  const dot = await rect(trigger.getByTestId('status-connection-dot'))
  expect(dot.right).toBeLessThanOrEqual((await rect(menuIcon)).left)
  await menuIcon.click()
  const rail = page.getByTestId('mobile-taskbar')
  await expect(rail).toHaveAttribute('data-open', 'true')
  await expect(trigger).toHaveAttribute('aria-expanded', 'true')
  await expect(menuIcon).toBeHidden()
  // A floating panel clear of the screen's top and bottom (level with the footer tabs' bottom).
  await expect.poll(async () => (await rail.boundingBox())?.x).toBe(taskbarMetrics.side)
  const railBox = (await rail.boundingBox())!
  expect(railBox.width).toBe(taskbarMetrics.width)
  expect(railBox.y).toBe(taskbarTop(0))
  expect(844 - (railBox.y + railBox.height)).toBe(taskbarBottom(0))
  // A tap on an app opens it and closes the rail.
  await rail.getByTestId('taskbar-app-settings').click()
  await expect(rail).toHaveAttribute('data-open', 'false')
  await expect(page.getByTestId('mobile-app-header').getByTestId('mobile-header-title')).toHaveText('Settings')
  await expect(menuIcon).toBeVisible()
  await page.getByRole('button', { name: 'BuckyOS', exact: true }).first().click()

  // The rail's avatar sits on its top edge, half out of it, right over the title row's, and holds the profile card.
  const avatar = page.getByTestId('mobile-taskbar-avatar')
  const statusBarAvatar = await page.getByRole('button', { name: 'BuckyOS', exact: true }).first().boundingBox()
  await expect.poll(() => avatar.boundingBox()).toEqual(statusBarAvatar)
  const avatarBox = (await avatar.boundingBox())!
  expect(avatarBox.x + avatarBox.width / 2).toBe(railBox.x + railBox.width / 2)
  expect(avatarBox.y + avatarBox.height / 2).toBe(railBox.y)
  await avatar.click()
  const profile = page.getByTestId('taskbar-profile-card')
  await expect(profile.getByRole('button', { name: 'Log out' })).toBeVisible()
  await rail.getByTestId('taskbar-status').click()
  await expect(profile).toHaveCount(0)
  const details = page.getByTestId('taskbar-status-card')
  await expect(details).toBeVisible()
  await expect(details.getByTestId('taskbar-token-chart')).toBeVisible()
  const totals = details.getByTestId('taskbar-token-totals')
  await expect(totals).toContainText(/1\s*h/)
  await expect(totals).toContainText(/5\s*h/)
  await expect(totals).toContainText(/24\s*h/)
  await expect.poll(() => details.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
  await expect.poll(() => totals.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
  const detailsBox = await details.boundingBox()
  expect(detailsBox!.x).toBeGreaterThanOrEqual(0)
  expect(detailsBox!.y).toBeGreaterThanOrEqual(0)
  expect(detailsBox!.x + detailsBox!.width).toBeLessThanOrEqual(375)
  expect(detailsBox!.y + detailsBox!.height).toBeLessThanOrEqual(844)
  await details.screenshot({ path: testInfo.outputPath('system-status-mobile.png') })
  await expect(rail.getByTestId('taskbar-status')).toContainText(/CPU\s*\d+%/)

  // The running app is marked; a long press opens its menu.
  await expect(rail.getByTestId('taskbar-app-running-settings')).toBeVisible()
  const settingsButton = rail.getByTestId('taskbar-app-settings')
  const box = await settingsButton.boundingBox()
  const point = { clientX: (box?.x ?? 0) + 24, clientY: (box?.y ?? 0) + 24, bubbles: true, pointerId: 7, pointerType: 'touch' }
  await settingsButton.dispatchEvent('pointerdown', point)
  await page.waitForTimeout(600)
  await settingsButton.dispatchEvent('pointerup', point)
  await page.getByRole('menuitem', { name: 'Unpin from taskbar' }).click()
  // Still running, so it stays until its window closes.
  await expect(settingsButton).toBeVisible()
  await settingsButton.click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Close window' }).click()
  await expect(settingsButton).toHaveCount(0)
  await expect(page.getByTestId('mobile-app-header')).toHaveCount(0)

  // Show desktop is a full-size button at the end of the rail.
  await rail.getByTestId('taskbar-app-diagnostics').click()
  await expect(rail).toHaveAttribute('data-open', 'false')
  await expect(page.getByText('Window system telemetry')).toBeVisible()
  await page.getByRole('button', { name: 'BuckyOS', exact: true }).first().click()
  const showDesktop = rail.getByTestId('taskbar-show-desktop')
  expect((await showDesktop.boundingBox())?.height).toBe(taskbarMetrics.button)
  await showDesktop.click()
  await expect(rail).toHaveAttribute('data-open', 'false')
  await expect(page.getByText('Window system telemetry')).toBeHidden()
  await expect(page.getByTestId('desktop-app-files')).toBeVisible()
})

test('window modal only blocks its owner window', async ({ page }) => {
  await page.goto('/?scenario=normal')

  await openFromAllApps(page, 'settings')
  await expect(page.getByTestId('window-settings')).toBeVisible()

  const settingsBeforeDrag = await page.getByTestId('window-settings').boundingBox()
  await page.getByTestId('window-drag-settings').hover()
  await page.mouse.down()
  await page.mouse.move(
    1180,
    (settingsBeforeDrag?.y ?? 0) + 90,
    { steps: 18 },
  )
  await page.mouse.up()

  await openFromAllApps(page, 'demos')
  await expect(page.getByTestId('window-demos')).toBeVisible()
  await page.getByRole('button', { name: 'Window modal' }).first().click()
  await expect(page.getByRole('dialog', { name: 'Scoped window modal' })).toBeVisible()

  // Demos opened on top; bring Settings forward through the part of its
  // title bar that is still uncovered (where the drag released it).
  await page.mouse.click(1180, (settingsBeforeDrag?.y ?? 0) + 90)

  // The Language select lives on the Appearance page of the (unblocked)
  // Settings window.
  await page
    .getByTestId('window-settings')
    .getByRole('button', { name: 'Appearance' })
    .click()
  await page.getByRole('combobox', { name: 'Language' }).selectOption('ja')
  // The whole shell is now in Japanese, including the select's own label.
  await expect(page.getByRole('combobox', { name: '言語' })).toHaveValue('ja')
  // Switch back so the remaining English locators keep working.
  await page.getByRole('combobox', { name: '言語' }).selectOption('en')
  await expect(page.getByRole('combobox', { name: 'Language' })).toHaveValue('en')

  await expect(page.getByRole('dialog', { name: 'Scoped window modal' })).toBeVisible()
  await page
    .getByTestId('window-settings')
    .getByRole('button', { name: 'Close' })
    .click()
  await expect(page.getByTestId('window-settings')).toHaveCount(0)
  await expect(page.getByRole('dialog', { name: 'Scoped window modal' })).toBeVisible()
  await page.getByRole('button', { name: 'Apply change' }).click()
  await expect(page.getByRole('dialog', { name: 'Scoped window modal' })).toHaveCount(0)
  await expect(page.getByRole('textbox', { name: 'Owner' })).toHaveValue('Window modal owner')
})

test('codeassistant history does not jump back to bottom while scrolling older messages', async ({
  page,
}) => {
  await page.goto('/?scenario=normal')

  await openFromAllApps(page, 'codeassistant')
  const historyPane = page.locator('[data-testid="window-codeassistant"] .shell-scrollbar').first()
  await expect(historyPane).toBeVisible()

  await expect.poll(async () => {
    const { scrollHeight, clientHeight, distanceToBottom } = await getScrollMetrics(historyPane)
    return scrollHeight > clientHeight ? distanceToBottom : Number.POSITIVE_INFINITY
  }).toBeLessThanOrEqual(24)

  await historyPane.hover()

  let scrolledMetrics = await getScrollMetrics(historyPane)
  for (let attempt = 0; attempt < 4; attempt += 1) {
    await page.mouse.wheel(0, -1200)
    await page.waitForTimeout(60)
    scrolledMetrics = await getScrollMetrics(historyPane)
    if (scrolledMetrics.distanceToBottom > 600) {
      break
    }
  }

  expect(scrolledMetrics.distanceToBottom).toBeGreaterThan(600)

  await page.waitForTimeout(900)
  const settledMetrics = await getScrollMetrics(historyPane)
  expect(settledMetrics.distanceToBottom).toBeGreaterThan(600)
})

test('dragging a launcher icon keeps items that overflowed to another page', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  // A fuller desktop than a new account's, so the small grid below cannot hold everything on one screen.
  await seedDefaultDesktopWith(page, { 'Task Center': 'task-center' })
  await page.goto('/?scenario=normal')
  await expect(page.getByTestId('desktop-item-MessageHub.lnk')).toBeVisible()

  const noteText = 'Overflow note keeps its content.'
  await page.getByTestId('notepad-preview-Getting Started.widget').click()
  await page.getByTestId('notepad-editor-Getting Started.widget').fill(noteText)
  await page.getByTestId('notepad-editor-Getting Started.widget').blur()
  await expect(page.getByTestId('notepad-preview-Getting Started.widget')).toContainText(noteText)

  const tileIds = () =>
    page
      .locator('[data-testid^="desktop-item-"]')
      .evaluateAll((elements) => elements.map((el) => el.getAttribute('data-testid')).sort())
  const allIds = await tileIds()
  expect(allIds.length).toBeGreaterThan(0)

  // Move the (three rows tall) notepad three rows down so a short viewport can no longer fit it.
  // MessageHub and AI Workspace sit in one column, a row apart.
  const messageHubBox = (await page.getByTestId('desktop-item-MessageHub.lnk').boundingBox())!
  const workspaceBox = (await page.getByTestId('desktop-item-AI Workspace.lnk').boundingBox())!
  const cellHeight = workspaceBox.y - messageHubBox.y
  const notepad = page.getByTestId('desktop-item-Getting Started.widget')
  const notepadBox = (await notepad.boundingBox())!
  await notepad.hover()
  await page.mouse.down()
  await page.mouse.move(
    notepadBox.x + notepadBox.width / 2,
    notepadBox.y + notepadBox.height / 2 + cellHeight * 3,
    { steps: 14 },
  )
  await page.mouse.up()
  await expect
    .poll(async () => (await notepad.boundingBox())?.y ?? 0)
    .toBeGreaterThan(notepadBox.y + cellHeight * 2)

  // A 7×3 grid: the notepad (and the rightmost icons) overflow onto page 2.
  await page.setViewportSize({ width: 780, height: 400 })
  await expect.poll(async () => (await notepad.boundingBox())?.x ?? 0).toBeGreaterThanOrEqual(780)
  expect(await tileIds()).toEqual(allIds)

  // Drag a page-1 icon one cell down.
  const messageHub = page.getByTestId('desktop-item-MessageHub.lnk')
  const before = (await messageHub.boundingBox())!
  const cellHeightSmall =
    (await page.getByTestId('desktop-item-AI Workspace.lnk').boundingBox())!.y - before.y
  await messageHub.hover()
  await page.mouse.down()
  await page.mouse.move(
    before.x + before.width / 2,
    before.y + before.height / 2 + cellHeightSmall,
    { steps: 12 },
  )
  await page.mouse.up()
  await expect
    .poll(async () => (await messageHub.boundingBox())?.y ?? 0)
    .toBeGreaterThan(before.y + cellHeightSmall / 2)

  // Nothing that lived on page 2 may disappear, before or after a reload.
  expect(await tileIds()).toEqual(allIds)
  await expect(page.getByTestId('notepad-preview-Getting Started.widget')).toContainText(noteText)

  await page.reload()
  await expect(page.getByTestId('desktop-item-MessageHub.lnk')).toBeVisible()
  expect(await tileIds()).toEqual(allIds)
  await expect(page.getByTestId('notepad-preview-Getting Started.widget')).toContainText(noteText)
})

// ---------------------------------------------------------------------------
// The phone's one title row and its home (proposals/mobile-app-frame T2, T3, T7)
// ---------------------------------------------------------------------------

const rect = (locator: Locator) => locator.evaluate((el) => el.getBoundingClientRect().toJSON() as DOMRect)

for (const colorScheme of ['light', 'dark'] as const) {
  test.describe(`phone title row (${colorScheme})`, () => {
    test.use({ colorScheme, viewport: { width: 375, height: 812 } })

    test('one row per screen: home, a standard App below it, an immersive App under it, minimize back home', async ({ page }, testInfo) => {
      // The Desktop's own theme (not the system's) decides the colours, the browser's bar included.
      await page.addInitScript((mode) => window.localStorage.setItem('buckyos.prototype.theme.v1', mode), colorScheme)
      await page.goto('/?scenario=normal')
      const home = page.getByTestId('mobile-home-header')
      await expect(home).toBeVisible()
      await expect(page.getByTestId('mobile-home-trays')).toBeVisible()
      await expect(page.locator('[data-testid=mobile-home-header] [data-testid=mobile-header-title]')).toHaveCount(0)
      expect(await page.locator('meta[name="theme-color"]').getAttribute('content')).toBe(colorScheme === 'dark' ? '#141415' : '#f3f3f2')

      // The avatar slides the system taskbar out from the left.
      await page.getByTestId('mobile-header-avatar').click()
      await expect(page.getByTestId('mobile-taskbar')).toHaveAttribute('data-open', 'true')
      // Settings and System info are not on it.
      await expect(page.getByTestId('taskbar-show-desktop')).toBeVisible()
      await expect(page.getByTestId('taskbar-settings')).toHaveCount(0)
      await expect(page.getByTestId('taskbar-system-info')).toHaveCount(0)
      await page.keyboard.press('Escape')
      await expect(page.getByTestId('mobile-taskbar')).toHaveAttribute('data-open', 'false')

      // Files is a standard App: an opaque row, its content starts below it.
      await page.getByTestId('desktop-app-files').click()
      const header = page.getByTestId('mobile-app-header')
      await expect(header).toHaveAttribute('data-kind', 'standard')
      await expect(page.getByRole('banner')).toHaveCount(1)
      const content = page.locator('[data-window-content]:visible')
      const headerBox = await rect(header)
      expect((await rect(content)).top).toBeGreaterThanOrEqual(headerBox.bottom - 1)
      await expect.poll(() => page.locator('meta[name="theme-color"]').getAttribute('content')).toBe(colorScheme === 'dark' ? '#242426' : '#f5f5f4')
      await expect(page.getByTestId('mobile-header-avatar')).toBeVisible()
      await page.screenshot({ path: testInfo.outputPath(`phone-files-${colorScheme}.png`) })
      await page.getByTestId('mobile-header-minimize').click()
      await expect(home).toBeVisible()

      // Settings is immersive: the row floats over its content, which starts at the top edge.
      await openFromAllApps(page, 'settings')
      await expect(header).toHaveAttribute('data-kind', 'immersive')
      expect((await rect(content)).top).toBe(0)
      expect(await content.evaluate((el) => getComputedStyle(el).getPropertyValue('--buckyos-inset-top').trim())).toBe(`${headerMetrics.controlRow}px`)
      await expect(page.getByTestId('mobile-header-title')).toHaveText('Settings')
      await page.screenshot({ path: testInfo.outputPath(`phone-settings-${colorScheme}.png`) })
      await page.getByTestId('mobile-header-minimize').click()
      await expect(home).toBeVisible()
      await expect(page.getByTestId('mobile-app-header')).toHaveCount(0)
    })
  })
}

test('phone home swipes its pages sideways: dots under them, the document stays put', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 })
  await seedDefaultDesktopWith(page, {
    Demos: 'demos', Diagnostics: 'diagnostics', Preview: 'preview', Studio: 'studio', 'Task Center': 'task-center', Workflow: 'workflow',
  })
  await page.goto('/?scenario=normal')
  const pages = page.getByTestId('desktop-pages')
  await expect(pages).toBeVisible()
  await expect(pages.locator('.swiper-slide')).toHaveCount(2)
  const dots = page.getByTestId('mobile-pager').locator('.swiper-pagination-bullet')
  await expect(dots).toHaveCount(2)
  // The pages fit between the title row and the dots: nothing to scroll.
  expect(await page.evaluate(() => document.scrollingElement!.scrollHeight <= window.innerHeight)).toBe(true)
  const pager = await rect(page.getByTestId('mobile-pager'))
  expect(pager.bottom).toBeLessThanOrEqual(812)
  expect((await rect(page.locator('.swiper-slide-active .react-grid-layout'))).bottom).toBeLessThanOrEqual(pager.top)

  // The second page is a swipe (or a dot) away.
  const workflow = page.getByTestId('desktop-app-workflow')
  await dots.nth(1).click()
  await expect(page.locator('.swiper-slide-active').getByTestId('desktop-app-workflow')).toBeVisible()
  const box = await rect(workflow)
  expect(box.top).toBeGreaterThanOrEqual(headerMetrics.controlRow)

  // An App over the home: the dots go with the pages.
  await workflow.click()
  await expect(page.getByTestId('mobile-app-header')).toBeVisible()
  await expect(page.getByTestId('mobile-pager')).toBeHidden()
  await page.getByTestId('mobile-header-minimize').click()
  await expect(page.getByTestId('mobile-pager')).toBeVisible()
  await expect(page.locator('.swiper-slide-active').getByTestId('desktop-app-workflow')).toBeVisible()
})

/** No Agent yet, so My Agent is the setup guide rather than the main Agent. */
async function withoutAgents(page: Page) {
  await page.addInitScript(() => window.localStorage.setItem('buckyos.mock.control-panel.v1', JSON.stringify({ agents: [] })))
}

test('phone: My Agent opens the setup wizard below the title row', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 })
  await withoutAgents(page)
  await page.goto('/?scenario=normal')
  const guide = page.getByTestId('desktop-app-agent-guide')
  await expect(guide).toHaveAttribute('title', 'My Agent')
  await guide.click()
  const steps = page.getByTestId('agent-setup-steps')
  await expect(steps).toBeVisible()
  await expect(page.getByTestId('mobile-app-header')).toHaveAttribute('data-kind', 'immersive')
  expect((await rect(steps)).top).toBeGreaterThanOrEqual(headerMetrics.controlRow)
})

const NOTES_SITE = /^http:\/\/notes-fixture\.localhost:4173\//
const NOTES_PAGE = '<main data-testid="notes-site">Notes</main>'
const NOTES_PATH = '/notes/42?mode=edit&name=a%20b#comments'
const LAUNCH_COUNT = 'buckyos.mock.app-launch.count'
const withNotesApp = `/?scenario=normal&contentApps=${encodeURIComponent(JSON.stringify({ window: {} }))}`

async function phoneLaunch(page: Page, scenario = 'ready') {
  const context = page.context()
  await page.setViewportSize({ width: 375, height: 812 })
  await page.addInitScript(([key, value]) => {
    if (location.pathname === '/') localStorage.setItem(key, value)
  }, [MOCK_APP_LAUNCH_KEY, scenario])
  await context.addInitScript((key) => {
    if (location.pathname !== '/app-launch') return
    window.addEventListener('pagehide', () => localStorage.setItem(key, sessionStorage.getItem(key) ?? '0'))
  }, LAUNCH_COUNT)
  const documents: URL[] = []
  context.on('request', (request) => {
    if (!request.isNavigationRequest()) return
    const url = new URL(request.url())
    if (url.pathname === '/app-launch' || url.pathname === '/login' || NOTES_SITE.test(url.href)) documents.push(url)
  })
  await routeAppHost(context, NOTES_SITE, NOTES_PAGE)
  const paths = () => documents.map(url => url.pathname)
  const landed = async (tab: Page, path = '/', attempts = 1) => {
    const target = new URL(path, 'http://notes-fixture.localhost:4173')
    await expect(tab).toHaveURL(target.href)
    await expect(tab.getByTestId('notes-site')).toBeVisible()
    expect(await tab.evaluate(() => window.opener === null)).toBe(true)
    const launch = documents[0]
    expect(launch.origin).toBe('http://127.0.0.1:4173')
    expect(launch.pathname).toBe('/app-launch')
    expect(launch.searchParams.get('app')).toBe('notes.fixture.bns.did@owner')
    expect(launch.searchParams.get('host')).toBe('notes-fixture')
    expect(launch.searchParams.get('path') ?? '/').toBe(path)
    const site = documents.filter(url => NOTES_SITE.test(url.href))
    expect(site.map(url => url.pathname)).toEqual(['/sso_callback', target.pathname])
    expect([...site[0].searchParams.keys()].sort()).toEqual(['nonce', 'redirect_url'])
    expect(site[0].searchParams.get('nonce')).toBeTruthy()
    expect(site[0].searchParams.get('redirect_url')).toBe(target.href)
    const desktop = (await context.storageState()).origins.find(item => item.origin === launch.origin)
    expect(desktop?.localStorage.find(item => item.name === LAUNCH_COUNT)?.value).toBe(String(attempts))
  }
  return { paths, landed }
}

test('phone: an explicit tab preference opens a site from All apps even with a standard header', async ({ page, context }) => {
  const launch = await phoneLaunch(page)
  const window = { mobile_browser_open: 'tab', mobile_header: 'standard' }
  await page.goto(`/?scenario=normal&contentApps=${encodeURIComponent(JSON.stringify({ window }))}`)
  const opened = context.waitForEvent('page')
  await openFromAllApps(page, 'notes-fixture')
  await launch.landed(await opened)
  expect(launch.paths()).toEqual(['/app-launch', '/sso_callback', '/'])
  await expect(page.getByTestId('web-app-frame')).toHaveCount(0)
})

test('phone: an installed App opens its own site in a new tab when a tap asks for it', async ({ page, context }) => {
  const launch = await phoneLaunch(page)
  await page.goto(withNotesApp)
  await expect(page.getByTestId('desktop-pages')).toBeVisible()
  await page.getByTestId('desktop-app-files').click()
  const front = page.locator('[data-window-id]:visible')
  await expect(front).toHaveAttribute('data-window-id', /\|files\|/)
  const opened = context.waitForEvent('page')
  await page.evaluate(async (path) => {
    const desktop = '/src/models/DesktopUIDataModel.ts'
    const { desktopUIStore } = await import(desktop)
    desktopUIStore.openAppWindow('notes-fixture', { path })
  }, NOTES_PATH)
  await launch.landed(await opened, NOTES_PATH)
  expect(context.pages()).toHaveLength(2)
  // Files is still where it was: no sheet for the App, nothing else moved.
  await expect(page).toHaveURL(/\/\?scenario=normal/)
  await expect(front).toHaveAttribute('data-window-id', /\|files\|/)
  expect(await page.evaluate(async () => {
    const desktop = '/src/models/DesktopUIDataModel.ts'
    const { desktopUIStore } = await import(desktop)
    return desktopUIStore.getSnapshot().runtime.windows.map((w: { appId: string }) => w.appId)
  })).toEqual(['files'])
})

test('phone: a link that asks for an installed App takes this tab to its site', async ({ page, context }) => {
  const launch = await phoneLaunch(page)
  // Nothing was tapped here: a browser would block a new tab. (`waitForURL` watches navigations; an assertion that
  // polls the page would run in it as a user gesture.)
  await page.goto(`${withNotesApp}&open-app=notes-fixture&path=${encodeURIComponent(NOTES_PATH)}`)
  await page.waitForURL(NOTES_SITE)
  await launch.landed(page, NOTES_PATH)
  expect(launch.paths()).toEqual(['/app-launch', '/sso_callback', '/notes/42'])
  expect(context.pages()).toHaveLength(1)
})

for (const status of ['access_denied', 'invalid_target']) {
  test(`phone: an App launch with ${status} stays on the trusted page without sign-in or retry`, async ({ page, context }) => {
    const launch = await phoneLaunch(page, status)
    await page.goto(withNotesApp)
    const opened = context.waitForEvent('page')
    await openFromAllApps(page, 'notes-fixture')
    const tab = await opened
    const error = tab.getByTestId('app-launch-error')
    await expect(error).toHaveAttribute('data-launch-status', status)
    await expect(error.getByRole('button', { name: 'Retry' })).toHaveCount(0)
    await expect(tab.getByRole('link')).toHaveAttribute('href', '/')
    expect(await tab.evaluate(key => sessionStorage.getItem(key), LAUNCH_COUNT)).toBe('1')
    expect(launch.paths()).toEqual(['/app-launch'])
  })
}

test('phone: a launch link cannot override the installed App origin', async ({ page }) => {
  const launch = await phoneLaunch(page)
  for (const [host, path] of [['notes-fixture', '//outside.example/'], ['outside.example/', '/'], ['xn--', '/']]) {
    await page.goto('/app-launch?' + new URLSearchParams({ app: 'notes.fixture.bns.did@owner', host, path }))
    await expect(page.getByTestId('app-launch-error')).toHaveAttribute('data-launch-status', 'invalid_target')
    expect(await page.evaluate(key => sessionStorage.getItem(key), LAUNCH_COUNT)).toBeNull()
  }
  expect(launch.paths()).toEqual(['/app-launch', '/app-launch', '/app-launch'])
})

test('phone: a stopped App links to diagnostics without opening its site', async ({ page }) => {
  const launch = await phoneLaunch(page, 'not_running:stopped')
  await page.goto(`${withNotesApp}&open-app=notes-fixture`)
  await page.waitForURL('**/app-launch?**')
  const error = page.getByTestId('app-launch-error')
  await expect(error).toHaveAttribute('data-launch-status', 'not_running:stopped')
  await error.getByRole('button', { name: 'View diagnostics' }).click()
  await expect(page).toHaveURL('/app/app-service?service=notes.fixture.bns.did%40owner')
  expect(launch.paths()).toEqual(['/app-launch'])
})

test('phone: one desktop session refresh can recover a launch without opening a login page', async ({ page }) => {
  const launch = await phoneLaunch(page, 'inactive_once')
  await page.goto(`${withNotesApp}&open-app=notes-fixture`)
  await page.waitForURL(NOTES_SITE)
  await launch.landed(page, '/', 2)
  expect(launch.paths()).toEqual(['/app-launch', '/sso_callback', '/'])
})

test('phone: a still-inactive desktop session waits for manual retry without a login loop', async ({ page }) => {
  const launch = await phoneLaunch(page, 'inactive')
  await page.goto(`${withNotesApp}&open-app=notes-fixture`)
  await page.waitForURL('**/app-launch?**')
  const error = page.getByTestId('app-launch-error')
  await expect(error).toHaveAttribute('data-launch-status', 'session_inactive')
  expect(await page.evaluate(key => sessionStorage.getItem(key), LAUNCH_COUNT)).toBe('2')
  expect(launch.paths()).toEqual(['/app-launch'])
  await page.evaluate(key => localStorage.setItem(key, 'ready'), MOCK_APP_LAUNCH_KEY)
  await error.getByRole('button', { name: 'Retry' }).click()
  await launch.landed(page, '/', 3)
})

test('phone: signing in after a failed refresh returns to the pending launch only once', async ({ page }) => {
  const launch = await phoneLaunch(page, 'signed_out')
  await page.goto(`${withNotesApp}&open-app=notes-fixture&path=${encodeURIComponent(NOTES_PATH)}`)
  await page.waitForURL('**/login?**')
  const back = new URL(new URL(page.url()).searchParams.get('redirect_url')!)
  expect(back.origin).toBe(new URL(page.url()).origin)
  expect(back.pathname).toBe('/app-launch')
  expect(back.searchParams.get('path')).toBe(NOTES_PATH)
  await page.getByLabel('Username').fill('alice')
  await page.getByLabel('Password').fill('a-password')
  expect(launch.paths()).toEqual(['/app-launch', '/login'])
  await page.evaluate(key => localStorage.setItem(key, 'ready'), MOCK_APP_LAUNCH_KEY)
  await page.getByRole('button', { name: 'Sign In', exact: true }).click()
  await launch.landed(page, NOTES_PATH, 2)
  expect(launch.paths()).toEqual(['/app-launch', '/login', '/app-launch', '/sso_callback', '/notes/42'])
})

test('phone: MessageHub and HomeStation open over the home and the taskbar switches between them', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 })
  await page.goto('/?scenario=normal')
  const front = page.locator('[data-window-id]:visible')
  await page.getByTestId('desktop-app-messagehub').click()
  await expect(front).toHaveAttribute('data-window-id', /\|messagehub\|/)
  await expect(page.getByTestId('mobile-app-header')).toHaveCount(1)
  await expect(page).toHaveURL(/\/\?scenario=normal$/)

  // The avatar opens the taskbar; HomeStation from it opens over the home as well.
  await page.getByTestId('mobile-header-avatar').click()
  await expect(page.getByTestId('mobile-taskbar')).toHaveAttribute('data-open', 'true')
  await openFromAllApps(page, 'homestation')
  await expect(front).toHaveAttribute('data-window-id', /\|homestation\|/)
  await expect(page).toHaveURL(/\/\?scenario=normal$/)

  // Both are running; the taskbar brings MessageHub to the front again.
  await page.getByTestId('mobile-header-avatar').click()
  await page.getByTestId('mobile-taskbar').getByTestId('taskbar-app-messagehub').click()
  await expect(front).toHaveAttribute('data-window-id', /\|messagehub\|/)
  expect(await page.evaluate(async () => {
    const desktop = '/src/models/DesktopUIDataModel.ts'
    const { desktopUIStore } = await import(desktop)
    return desktopUIStore.getSnapshot().runtime.windows.map((w: { appId: string }) => w.appId).sort()
  })).toEqual(['homestation', 'messagehub'])
})

/** The BuckyOS phone client around the page: its bridge, which answers the handshake and records what the page sends. */
async function asClientTab(page: Page) {
  await page.addInitScript(() => {
    const listeners = new Set<(message: unknown) => void>()
    const posted: Array<{ type: string; id?: string; payload: Record<string, unknown> }> = []
    const answer = (message: unknown) => queueMicrotask(() => listeners.forEach((cb) => cb(message)))
    const w = window as unknown as Record<string, unknown>
    w.__posted = posted
    w.__send = (type: string, payload: unknown) => answer({ protocol: 'buckyos.app-frame', version: 1, type, payload })
    w.BuckyApi = {
      env: { container: 'mobile-app', formFactor: 'mobile', platform: 'ios', clientVersion: '1', capabilities: [], presentation: 'tab' },
      call: async (name: string, message: { type: string; id?: string; payload: Record<string, unknown> }) => {
        if (name !== 'frame.post') return undefined
        posted.push(message)
        if (message.type === 'frame.hello') {
          answer({ protocol: 'buckyos.app-frame', version: 1, type: 'frame.init', payload: {
            nonce: message.payload.nonce, windowId: 'home', formFactor: 'mobile', theme: { mode: 'light' }, locale: 'en',
            shellCapabilities: ['app.open', 'header.v2'], presentation: 'tab', container: 'mobile-app', insets: { top: 100, bottom: 96 },
          } })
        }
        if (message.type === 'app.open') answer({ protocol: 'buckyos.app-frame', version: 1, type: 'app.openResult', replyTo: message.id, payload: { ok: true } })
        return undefined
      },
      on: (event: string, cb: (message: unknown) => void) => {
        if (event === 'frame.message') listeners.add(cb)
        return () => listeners.delete(cb)
      },
    }
  })
}

test('phone client Home tab: the client draws the row, the page pads for its bars, opens Apps through it and searches', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 })
  await asClientTab(page)
  await withoutAgents(page)
  await page.goto('/?scenario=normal')
  await expect(page.getByTestId('desktop-pages')).toBeVisible()
  await expect(page.getByTestId('mobile-home-header')).toHaveCount(0)
  await expect(page.getByTestId('mobile-taskbar')).toHaveCount(0)
  const posted = () => page.evaluate(() => (window as unknown as { __posted: Array<{ type: string; payload: Record<string, unknown> }> }).__posted)
  await expect.poll(async () => (await posted()).some((m) => m.type === 'header.set' && (m.payload.search as { placeholder?: string } | undefined)?.placeholder)).toBe(true)
  // Room for the client's row and tabs.
  const workspace = page.getByTestId('desktop-workspace')
  await expect.poll(() => workspace.evaluate((el) => getComputedStyle(el).paddingTop)).toBe('104px')
  // The page dots sit right above the client's tabs.
  expect(await workspace.evaluate((el) => getComputedStyle(el).paddingBottom)).toBe('120px')
  expect(await page.getByTestId('mobile-pager').evaluate((el) => getComputedStyle(el).bottom)).toBe('96px')
  await expect(page.getByTestId('desktop-app-users-agents')).toBeInViewport()

  await page.getByTestId('desktop-app-files').click()
  await expect.poll(async () => (await posted()).filter((m) => m.type === 'app.open').map((m) => m.payload.app)).toEqual(['files'])
  await expect(page.getByTestId('mobile-app-header')).toHaveCount(0)
  // My Agent's setup opens in a view of the client too, not in a sheet of this page under the client's row.
  await page.getByTestId('desktop-app-agent-guide').click()
  await expect.poll(async () => (await posted()).filter((m) => m.type === 'app.open').map((m) => m.payload.app)).toEqual(['files', 'agent-setup'])
  await expect(page.getByTestId('agent-setup')).toHaveCount(0)
  await page.getByTestId('desktop-app-my-sn-account').click()
  await expect.poll(async () => (await posted()).filter((m) => m.type === 'app.open').map((m) => m.payload.app)).toEqual(['files', 'agent-setup', 'my-sn-account'])

  // The client's search filters the apps.
  await page.evaluate(() => (window as unknown as { __send: (type: string, payload: unknown) => void }).__send('header.event', { kind: 'search', value: 'sett' }))
  await expect(page.getByTestId('desktop-search-results')).toBeVisible()
  await expect(page.getByTestId('desktop-search-app-settings')).toBeVisible()
  await expect(page.getByTestId('desktop-search-app-files')).toHaveCount(0)
})

test('phone client Home finds a shared workspace by title and opens its own app id', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 })
  await asClientTab(page)
  await withoutAgents(page)
  await page.addInitScript(() => localStorage.setItem('aiworkspace.dev', JSON.stringify({ token: 'tok-alice' })))
  await page.route('**/kapi/aiworkspace', route => {
    const { params } = route.request().postDataJSON()
    const result = params.joined_zones ? { ok: true, joined: [] } : {
      ok: true, workspaces: [{ workspace_id: 'ws_2612a0b3', owner_principal: 'bob', title: 'Shared trip' }],
    }
    return route.fulfill({ json: { result } })
  })
  await page.goto('/?scenario=normal')
  await expect(page.getByTestId('desktop-pages')).toBeVisible()
  await page.evaluate(() => (window as unknown as { __send: (type: string, payload: unknown) => void }).__send('header.event', { kind: 'search', value: 'trip' }))
  await page.getByTestId('desktop-search-app-aiws-2612a0b3').click()
  const opened = () => page.evaluate(() => (window as unknown as { __posted: Array<{ type: string; payload: { app?: string } }> })
    .__posted.filter(entry => entry.type === 'app.open').map(entry => entry.payload.app))
  await expect.poll(opened).toEqual(['aiws-2612a0b3'])
})
