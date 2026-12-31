import { expect, test, type Page } from '@playwright/test'

interface SystemApp { id: string; names: Record<string, string>; icon: string; path: string; show_in_launcher: boolean; audience: string; form_factors: string[]; window: Record<string, unknown> }

async function systemApps(page: Page): Promise<SystemApp[]> {
  const response = await page.request.get('/system-apps.json')
  expect(response.ok()).toBe(true)
  const manifest = await response.json() as { version: number; apps: SystemApp[] }
  expect(manifest.version).toBe(1)
  return manifest.apps
}

async function expectNoShell(page: Page) {
  await expect(page.getByTestId('desktop-workspace')).toHaveCount(0)
  await expect(page.locator('[data-testid^="window-drag-"]')).toHaveCount(0)
}

test('system-apps.json lists every system app with its names, icon image, page and window', async ({ page }) => {
  const apps = await systemApps(page)
  expect(apps.map((app) => app.id)).toEqual(expect.arrayContaining(['files', 'settings', 'task-center', 'ai-center', 'messagehub', 'homestation', 'aiworkspace', 'preview']))
  expect(apps.map((app) => app.id)).not.toContain('diagnostics')
  expect(apps.map((app) => app.id)).not.toContain('demos')
  for (const app of apps) {
    for (const locale of ['en', 'zh-CN', 'zh-TW', 'ja', 'ko', 'fr', 'de', 'es', 'ru']) expect(app.names[locale], `${app.id} ${locale}`).toBeTruthy()
    const icon = await page.request.get(app.icon)
    expect(icon.headers()['content-type']).toContain('svg')
    const svg = await icon.text()
    expect(svg, app.id).toMatch(/^<svg [^>]*viewBox=/)
    expect(svg, app.id).not.toMatch(/var\(|currentColor|oklch|color-mix/)
  }
  const byId = new Map(apps.map((app) => [app.id, app]))
  expect(byId.get('messagehub')).toMatchObject({ path: '/messagehub', show_in_launcher: true, audience: 'all', window: { instance: 'single', default_mode: 'windowed', mobile_header: 'immersive' } })
  expect(byId.get('preview')).toMatchObject({ path: '/app/preview', window: { instance: 'multi', resizable: true } })
  expect(byId.get('task-center')).toMatchObject({ path: '/taskcenter' })
  const sn = byId.get('my-sn-account')!
  expect(sn).toMatchObject({ path: '/app/my-sn-account', names: { en: 'My SN', 'zh-CN': '我的SN' }, show_in_launcher: false, audience: 'sn_owner' })
  expect(await (await page.request.get(sn.icon)).text()).toEqual(await (await page.request.get('/my-sn-account/icon.svg')).text())
  expect(byId.get('agent-setup')).toMatchObject({ show_in_launcher: false, audience: 'agent_user' })
})

for (const viewport of [{ name: 'desktop', width: 1100, height: 720 }, { name: 'phone', width: 390, height: 844 }]) {
  test(`every system app has a page of its own without the desktop (${viewport.name})`, async ({ page }) => {
    test.setTimeout(180_000)
    await page.setViewportSize(viewport)
    for (const app of await systemApps(page)) {
      await page.goto(app.path)
      // The guide goes on to the main Agent's page.
      const shown = app.id === 'agent-guide' ? 'users-agents' : app.id
      await expect(page.getByTestId(`standalone-${shown}`), app.id).toBeVisible({ timeout: 30_000 })
      await expect(page, app.id).not.toHaveTitle(/^(alice|BuckyOS)$/)
      await expectNoShell(page)
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)
      expect(overflow, `${app.id} scrolls sideways`).toBeLessThanOrEqual(0)
    }
  })
}

test('an address opens a page inside the app, and the address follows the app', async ({ page }) => {
  test.setTimeout(90_000)
  await page.goto('/app/settings/privacy')
  await expect(page.getByRole('heading', { name: 'Public Access' })).toBeVisible()
  await expect(page).toHaveTitle(/^Settings · /)
  await page.getByRole('button', { name: 'Zone Config' }).click()
  await expect(page).toHaveURL(/\/app\/settings\/zone$/)
  await page.reload()
  await expect(page.getByTestId('settings-zone-did')).toBeVisible()

  await page.goto('/app/ai-center/usage')
  await expect(page.getByTestId('standalone-ai-center')).toContainText('Usage')
  await page.goto('/app/files?path=%2Fhome%2FDocuments')
  await expect(page.getByRole('cell', { name: /^Kyoto Trip Plan\.md/ }).first()).toBeVisible({ timeout: 20_000 })
  await expect(page).toHaveURL(/\/app\/files\?path=%2Fhome%2FDocuments$/)
  await page.goto(`/app/preview?open=${encodeURIComponent('cyfs:///home/Documents/Kyoto Trip Plan.md')}`)
  await expect(page).toHaveTitle(/^Kyoto Trip Plan\.md · /)
  await page.goto('/app/app-service/install')
  await expect(page).toHaveURL(/\/app\/app-service\/install$/)
  await page.goto('/app/my-network/requests')
  await expect(page).toHaveURL(/\/app\/my-network\/requests$/)
  await page.goto('/homestation?new=post')
  await expect(page.getByTestId('homestation')).toContainText('New post')
  await expect(page).toHaveURL(/\/homestation$/)
  // An app with a route of its own is shown there; what has no page goes to the desktop.
  await page.goto('/app/task-center?taskid=nope')
  await expect(page).toHaveURL(/\/taskcenter\?taskid=nope$/)
  await page.goto('/app/diagnostics')
  await expect(page.getByTestId('desktop-workspace')).toBeVisible()
})

test('the sheet for adding files opens from its address on a phone', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/app/files/upload')
  await expect(page.getByText('Add to this folder')).toBeVisible()
  await expect(page).toHaveURL(/\/app\/files$/)
})

test('a phone page has the one title row: its title, Back inside it, the avatar for the taskbar, minimize home', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/app/settings')
  const bar = page.getByTestId('mobile-app-header')
  await expect(page.getByRole('banner')).toHaveCount(1)
  await expect(bar.getByTestId('mobile-header-title')).toHaveText('Settings')
  await expect(bar.getByTestId('mobile-header-avatar')).toBeVisible()
  await page.getByRole('button', { name: 'Privacy' }).click()
  await expect(page).toHaveURL(/\/app\/settings\/privacy$/)
  await bar.getByTestId('mobile-header-back').click()
  await expect(page).toHaveURL(/\/app\/settings$/)
  await bar.getByTestId('mobile-header-avatar').click()
  await expect(page.getByTestId('mobile-taskbar')).toHaveAttribute('data-open', 'true')
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('mobile-taskbar')).toHaveAttribute('data-open', 'false')
  await bar.getByTestId('mobile-header-minimize').click()
  await expect(page.getByTestId('desktop-workspace')).toBeVisible()
})

test('opening another app from a page opens that app’s own page', async ({ page, context }) => {
  await page.goto('/app/my-content/public')
  const opened = context.waitForEvent('page')
  await page.getByRole('button', { name: /Files/ }).first().click()
  const files = await opened
  await expect(files).toHaveURL(/\/app\/files\?path=%2Fsrv%2Fpublish$/)
  await expect(files.getByTestId('standalone-files')).toBeVisible()
  // The same window is the same tab.
  await page.getByRole('button', { name: /Files/ }).first().click()
  await expect.poll(() => context.pages().length).toBe(2)
})

test('a page of the desktop’s root opens what it is asked for', async ({ page }) => {
  await page.goto('/?open-app=settings&path=%2Fprivacy')
  const settings = page.getByTestId('window-settings')
  await expect(settings.getByRole('heading', { name: 'Public Access' })).toBeVisible()
  await expect(page).toHaveURL(/\/(\?scenario=normal)?$/)
  await page.goto('/?open-app=nothing-here')
  await expect(page.getByText('nothing-here')).toBeVisible()
  // A link that leaves the app's own pages is refused.
  await page.goto('/?open-app=settings&path=%2F%2Fevil.example')
  await expect(page.getByTestId('desktop-workspace')).toBeVisible()
  await expect(settings).toHaveCount(0)
  // On a phone too: over the home, switched from the taskbar like any other.
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/?open-app=task-center&path=%2F%3Ftaskid%3Dnope')
  await expect(page.locator('[data-window-id*="|task-center|"]')).toBeVisible()
  await expect(page.getByTestId('mobile-app-header')).toHaveCount(1)
  await expect(page).not.toHaveURL(/\/taskcenter/)
})

// The bridge of the BuckyOS client, with a host that answers the handshake.
interface Client { env?: Record<string, unknown>; init?: Record<string, unknown> }
async function inClient(page: Page, { env = {}, init = {} }: Client = {}) {
  await page.addInitScript(({ env, init }) => {
    const handlers: Array<(message: unknown) => void> = []
    const sent: Array<{ type: string; id?: string; payload: Record<string, unknown> }> = []
    const post = (message: Record<string, unknown>) => handlers.forEach((handler) => handler({ protocol: 'buckyos.app-frame', version: 1, ...message }))
    Object.assign(window, {
      __frame: {
        sent,
        ask: (type: string, payload: unknown) => new Promise((resolve) => {
          const id = crypto.randomUUID()
          const timer = setInterval(() => {
            const reply = (sent as Array<{ replyTo?: string; payload: unknown }>).find((message) => message.replyTo === id)
            if (reply) { clearInterval(timer); resolve(reply.payload) }
          }, 20)
          post({ type, id, payload })
        }),
        tell: (type: string, payload: unknown) => post({ type, payload }),
      },
      BuckyApi: {
        env: { container: 'mobile-app', formFactor: 'mobile', platform: 'android', clientVersion: '1.0.0', capabilities: ['app.open'], ...env },
        on: (event: string, handler: (message: unknown) => void) => { if (event === 'frame.message') handlers.push(handler); return () => {} },
        call: async (name: string, payload: { type: string; id?: string; payload: Record<string, unknown> }) => {
          if (name !== 'frame.post') throw Object.assign(new Error(name), { code: 'unsupported' })
          sent.push(payload)
          if (payload.type === 'frame.hello') setTimeout(() => post({ type: 'frame.init', payload: { nonce: payload.payload.nonce, windowId: 'zone|app|', formFactor: 'mobile', theme: { mode: 'dark' }, locale: 'en', shellCapabilities: ['app.open', 'content.open', 'beforeClose', 'back'], presentation: 'window', container: 'mobile-app', ...init } }), 0)
          if (payload.type === 'app.open') setTimeout(() => post({ type: 'app.openResult', replyTo: payload.id, payload: { ok: true } }), 0)
          return null
        },
      },
    })
  }, { env, init })
}
const sent = (page: Page, type: string) => page.evaluate((type) => (window as unknown as { __frame: { sent: Array<{ type: string; payload: unknown }> } }).__frame.sent.filter((message) => message.type === type).map((message) => message.payload), type)
const tell = (page: Page, type: string, payload: unknown) => page.evaluate(([type, payload]) => (window as unknown as { __frame: { tell: (t: unknown, p: unknown) => void } }).__frame.tell(type, payload), [type, payload] as const)
const HEADER_V2 = ['app.open', 'content.open', 'beforeClose', 'back', 'header.v2']
const ask = (page: Page, type: string, payload: unknown) => page.evaluate(([type, payload]) => (window as unknown as { __frame: { ask: (type: unknown, payload: unknown) => Promise<unknown> } }).__frame.ask(type, payload), [type, payload] as const)

test('in the client a page follows its theme, reports its title and Back, and opens apps through it', async ({ page, context }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await inClient(page)
  await page.goto('/app/my-content/public')
  await expect(page.getByTestId('standalone-my-content')).toHaveAttribute('data-container', 'mobile-app')
  // Not the page's own bar: the client draws the header.
  await expect(page.getByRole('button', { name: 'Back', exact: true })).toHaveCount(0)
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark')
  // The client's theme is not the account's: nothing keeps it here.
  expect(await page.evaluate(() => localStorage.getItem('buckyos.prototype.theme.v1'))).not.toBe('dark')
  await expect.poll(() => sent(page, 'window.setTitle')).toContainEqual({ title: 'My Content', dirty: false })
  await expect.poll(() => sent(page, 'header.set')).toContainEqual({ title: 'My Content', back: false })
  expect(await ask(page, 'frame.back', {})).toEqual({ handled: false })
  expect(await ask(page, 'frame.beforeClose', { reason: 'user' })).toEqual({ decision: 'allow' })

  await page.getByRole('button', { name: /Files/ }).first().click()
  await expect.poll(() => sent(page, 'app.open')).toEqual([{ app: 'files', path: '/?path=%2Fsrv%2Fpublish' }])
  expect(context.pages()).toHaveLength(1)
})

test('a client that draws the header of this version gets all of it, and the page pads for what it covers', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await inClient(page, { init: { shellCapabilities: ['app.open', 'content.open', 'beforeClose', 'back', 'header.v2'], insets: { top: 100, bottom: 34 } } })
  await page.goto('/app/settings')
  await expect.poll(() => sent(page, 'header.set')).toContainEqual(expect.objectContaining({ title: 'Settings', back: false, subtitle: null, title_panel: null, second_row: null, menu: [] }))
  expect(await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue('--buckyos-inset-top').trim())).toBe('100px')
  expect(await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue('--buckyos-inset-bottom').trim())).toBe('34px')
  // No title row of the page's own.
  await expect(page.getByTestId('mobile-app-header')).toHaveCount(0)
})

test('iOS workspace home refreshes memberships on return and keeps New between the header and keyboard', async ({ page }) => {
  await page.setViewportSize({ width: 402, height: 874 })
  await inClient(page, { env: { platform: 'ios' }, init: { shellCapabilities: HEADER_V2, insets: { top: 166, bottom: 34 } } })
  await page.addInitScript(() => localStorage.setItem('aiworkspace.dev', JSON.stringify({ token: 'tok-alice' })))
  const pixel = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/aZkAAAAASUVORK5CYII='
  const mine = { workspace_id: 'ws_2612abcd', title: 'My notes', owner_principal: 'alice', owner: true, capabilities: ['read', 'manage'] }
  const shared = { workspace_id: mine.workspace_id, zone_host: 'other.example', title: 'Team notes', owner_principal: 'alice', capabilities: ['read'],
    owner_avatar: pixel, cover_preview: pixel, tags: ['Design', 'A very long tag to truncate'], updated_at: '2026-11-05T12:30:00Z' }
  let joined = false
  let prefs = { home: { category: 'all', workspaces: { owner: 'mine' } } }
  let revision = 1
  await page.route('**/kapi/aiworkspace', async (route) => {
    const { method, params } = route.request().postDataJSON()
    if (method === 'user.set_prefs') { prefs = { ...prefs, ...params.merge }; revision += 1 }
    const result = method === 'ws.list' && params.joined_zones ? { ok: true, joined: joined ? [shared] : [] }
      : method === 'ws.list' ? { ok: true, workspaces: [mine] }
      : method === 'ext.list_library' ? { ok: true, packages: [] }
      : method === 'session.list_open' ? { ok: true, sessions: [] } : { ok: true, prefs, revision }
    await route.fulfill({ json: { result } })
  })
  await page.goto('/workspace')
  const cards = page.getByTestId('aiws-workspace-card')
  await expect(cards).toHaveCount(1)
  await tell(page, 'frame.focusChanged', { focused: false })
  joined = true
  await tell(page, 'frame.focusChanged', { focused: true })
  await expect(cards).toHaveCount(2)
  const remote = cards.filter({ hasText: 'Team notes' })
  await expect(remote).toHaveAttribute('data-role', 'viewer')
  await expect(remote.getByTestId('aiws-home-zone')).toHaveText('other.example')
  await remote.getByTestId('aiws-home-card-more').click()
  await expect(page.getByTestId('aiws-home-card-menu').getByRole('menuitem')).toHaveText(['Add to desktop'])
  await page.getByTestId('aiws-home-add-desktop').click()
  await expect(page.getByTestId('aiws-list-message')).toHaveText('On the desktop')
  await expect(cards.filter({ hasText: 'My notes' }).getByTestId('aiws-home-owner')).toHaveCount(0)
  await expect(remote.getByTestId('aiws-home-owner').locator('img')).toHaveAttribute('alt', 'alice')
  await expect(remote.getByTestId('aiws-home-cover-picture')).toBeVisible()
  await expect(remote.getByTestId('aiws-home-modified')).toHaveAttribute('datetime', shared.updated_at)
  const face = (await remote.getByTestId('aiws-home-cover').boundingBox())!
  const title = (await remote.locator('.aiws-home-card-title').boundingBox())!
  const tags = (await remote.locator('.aiws-home-tags').boundingBox())!
  const time = (await remote.getByTestId('aiws-home-modified').boundingBox())!
  expect(face.height).toBeGreaterThanOrEqual((await remote.boundingBox())!.height - 2)
  expect(title.y).toBeGreaterThan(face.y + face.height / 2)
  expect(tags.y).toBeGreaterThan(title.y)
  expect(tags.y).toBeCloseTo(time.y, 0)
  expect(tags.x + tags.width).toBeLessThan(time.x)
  expect(time.y + time.height).toBeLessThan(face.y + face.height)
  await page.evaluate(() => {
    window.open = (url, target, features) => {
      document.body.dataset.opened = JSON.stringify([url, target, features])
      return null
    }
  })
  await remote.getByTestId('aiws-open').click()
  await expect(page.locator('body')).toHaveAttribute('data-opened', JSON.stringify(['https://aiws-2612abcd.other.example/team-notes?lang=en', '_blank', 'noopener,noreferrer']))
  await expect.poll(async () => (await sent(page, 'header.set')).at(-1)).toMatchObject({
    second_row: { items: [{ label: 'Recent' }, { label: 'All', active: true }, { label: 'My' }, { label: 'Shared with me' }, { label: 'Presentation' }] },
  })
  await tell(page, 'header.event', { kind: 'item', id: 'recent' })
  await expect(page.getByTestId('aiws-home-grid-recent')).toBeVisible()
  await expect(cards).toHaveCount(1)
  await expect(remote).toBeVisible()
  await tell(page, 'header.event', { kind: 'item', id: 'mine' })
  await expect(cards).toHaveCount(1)
  await expect(cards).toContainText('My notes')
  await tell(page, 'header.event', { kind: 'item', id: 'shared' })
  await expect(page.getByTestId('aiws-home-grid-shared')).toBeVisible()
  await expect(cards).toHaveCount(1)
  await expect(remote).toBeVisible()
  await tell(page, 'header.event', { kind: 'item', id: 'all' })
  await expect(cards).toHaveCount(2)
  joined = false
  await tell(page, 'frame.focusChanged', { focused: false })
  await tell(page, 'frame.focusChanged', { focused: true })
  await expect(cards).toHaveCount(1)
  await expect(cards).toContainText('My notes')
  await page.getByTestId('aiws-new').click()
  const wizard = page.getByTestId('aiws-new-page')
  await expect(wizard).toBeVisible()
  expect(await wizard.boundingBox()).toEqual({ x: 0, y: 0, width: 402, height: 874 })
  await wizard.getByTestId('aiws-template-sample').click()
  await expect(wizard.getByTestId('aiws-template-detail')).toBeVisible()
  expect(await ask(page, 'frame.back', {})).toEqual({ handled: true })
  await expect(wizard.getByTestId('aiws-template-sample')).toBeVisible()
  await wizard.getByTestId('aiws-new-tab-workspace').click()
  await expect(wizard.getByRole('textbox')).toBeFocused()
  await expect.poll(async () => (await sent(page, 'header.set')).at(-1)).toMatchObject({ title: 'New workspace', back: true, search: null, second_row: null, menu: [] })
  await page.evaluate(() => {
    const view = window.visualViewport!
    Object.defineProperty(view, 'height', { configurable: true, value: 432 })
    view.dispatchEvent(new Event('resize'))
  })
  const tab = wizard.getByTestId('aiws-new-tab-template')
  await expect.poll(async () => (await tab.boundingBox())!.y).toBeGreaterThanOrEqual(166)
  await tell(page, 'frame.insets', { top: 112, bottom: 0 })
  await wizard.getByRole('textbox').fill('Trip')
  const submit = page.getByTestId('aiws-create')
  await expect.poll(async () => { const rect = (await submit.boundingBox())!; return rect.y + rect.height }).toBeLessThanOrEqual(432)
  await expect(tab).toBeInViewport({ ratio: 1 })
  expect(await ask(page, 'frame.back', {})).toEqual({ handled: true })
  await expect(wizard).toHaveCount(0)
  await expect.poll(async () => (await sent(page, 'header.set')).at(-1)).toMatchObject({ back: false, second_row: { kind: 'tabs' } })
})

test('a client that draws the header goes back from a page of Settings to its list', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await inClient(page, { init: { shellCapabilities: HEADER_V2 } })
  await page.goto('/app/settings')
  await page.getByTestId('settings-mobile-list').getByRole('button', { name: 'Privacy' }).click()
  await expect.poll(() => sent(page, 'header.set')).toContainEqual(expect.objectContaining({ title: 'Privacy', back: true }))
  expect(await ask(page, 'frame.back', {})).toEqual({ handled: true })
  await expect(page.getByTestId('settings-mobile-list')).toBeVisible()
  await expect.poll(async () => (await sent(page, 'header.set')).at(-1)).toEqual(expect.objectContaining({ back: false }))
})

test('the client’s Back goes through an app’s own pages first', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await inClient(page)
  await page.goto('/app/users-agents/self')
  await expect.poll(() => sent(page, 'header.set')).toContainEqual({ title: 'Users & Agents', back: true })
  expect(await ask(page, 'frame.back', {})).toEqual({ handled: true })
  await expect(page).toHaveURL(/\/app\/users-agents$/)
  expect(await ask(page, 'frame.back', {})).toEqual({ handled: false })
})

test('in the client a file of the unlocked computer opens in the Files page, which holds the sudo session', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await inClient(page, { init: { shellCapabilities: HEADER_V2 } })
  await page.goto('/app/files?fbHost=1')
  const files = page.getByTestId('standalone-files')
  // The list button is the client's, in its title row.
  await expect.poll(() => sent(page, 'header.set')).toContainEqual(expect.objectContaining({ list: expect.anything() }))
  await tell(page, 'header.event', { kind: 'list' })
  const places = files.getByTestId('files-places')
  await places.getByRole('button', { name: 'Devices' }).click()
  await places.getByTestId('sidebar-unlock-host').click()
  await page.getByRole('textbox', { name: 'Password' }).fill('secret')
  await page.keyboard.press('Enter')
  await files.locator('[data-item-key]').filter({ hasText: 'tmp' }).first().click()
  await files.locator('[data-item-key]').filter({ hasText: 'a b#1.txt' }).first().click()
  const preview = page.getByTestId('standalone-in-page-preview')
  await expect(preview.getByText('mock content of /tmp/a b#1.txt')).toBeVisible()
  expect(await sent(page, 'app.open')).toEqual([])
  await expect(page).toHaveURL(/\/app\/files/)
  expect(await ask(page, 'frame.back', {})).toEqual({ handled: true })
  await expect(preview).toHaveCount(0)
  await expect(files.locator('[data-item-key]').filter({ hasText: 'a b#1.txt' })).toBeVisible()
})

test('Settings keeps the account’s appearance in the client and closing asks the client', async ({ page }) => {
  await inClient(page, { env: { container: 'desktop-app', formFactor: 'desktop', platform: 'linux' }, init: { container: 'desktop-app', formFactor: 'desktop' } })
  await page.goto('/app/settings/appearance')
  await expect(page.getByTestId('standalone-settings')).toHaveAttribute('data-container', 'desktop-app')
  await expect.poll(() => sent(page, 'window.setTitle')).toContainEqual({ title: 'Settings', dirty: false })
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light')
  await page.goto(`/app/preview?open=${encodeURIComponent('cyfs:///home/Documents/Kyoto Trip Plan.md')}`)
  await expect.poll(() => sent(page, 'window.setTitle')).toContainEqual({ title: 'Kyoto Trip Plan.md', dirty: false })
  await page.keyboard.press('Escape')
  await expect.poll(() => sent(page, 'window.requestClose')).toHaveLength(1)
})

test('in the client a chat picture opens in Preview: the client’s one title row names it, its more menu acts on it, Back returns', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await inClient(page, { env: { presentation: 'tab' }, init: { presentation: 'tab', shellCapabilities: HEADER_V2, insets: { top: 100, bottom: 34 } } })
  await page.goto('/messagehub?entityId=did%3Abuckyos%3Aperson%3Aalice')
  await page.getByTestId('attachment-image').filter({ has: page.getByRole('img', { name: 'harbor-sunset.png' }) }).click()
  const preview = page.getByTestId('preview-app').getByTestId('content-preview')
  await expect(preview).toHaveAttribute('data-status', 'ready', { timeout: 15_000 })
  const lastHeader = async () => (await sent(page, 'header.set')).at(-1)
  await expect.poll(lastHeader).toMatchObject({
    title: 'harbor-sunset.png', subtitle: '3 of 5', back: true, list: null, search: null,
    menu: expect.arrayContaining([expect.objectContaining({ id: 'info', icon: 'info' }), expect.objectContaining({ id: 'copy-image' })]),
  })
  // The viewer repeats neither the place in the list nor the menu, and starts below the client's row.
  await preview.hover()
  await expect(preview).toHaveAttribute('data-ui-visible', 'true')
  await expect(page.getByTestId('content-preview-toolbar')).toHaveCount(0)
  expect((await preview.boundingBox())!.y).toBeGreaterThanOrEqual(100)
  await tell(page, 'header.event', { kind: 'menu', id: 'info' })
  await expect(page.getByTestId('content-preview-info-panel')).toBeVisible()
  // It is this page's own Preview: the client is asked for no other window.
  expect(await sent(page, 'app.open')).toEqual([])
  expect(await ask(page, 'frame.back', {})).toEqual({ handled: true })
  await expect(page.getByTestId('preview-app')).toHaveCount(0)
  await expect.poll(lastHeader).toMatchObject({ title: 'Alice Chen' })
})

test('a client that draws only a title keeps the viewer’s own toolbar', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await inClient(page)
  await page.goto('/messagehub?entityId=did%3Abuckyos%3Aperson%3Aalice')
  await page.getByTestId('attachment-image').filter({ has: page.getByRole('img', { name: 'harbor-sunset.png' }) }).click()
  const preview = page.getByTestId('preview-app').getByTestId('content-preview')
  await expect(preview).toHaveAttribute('data-status', 'ready', { timeout: 15_000 })
  await preview.hover()
  await page.getByTestId('content-preview-more').click()
  await expect(page.getByTestId('content-preview-menu-info')).toBeVisible()
})

test('in a tab of the client MessageHub and HomeStation leave out their own navigation and hand the client their header', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await inClient(page, { env: { presentation: 'tab' }, init: { presentation: 'tab', shellCapabilities: HEADER_V2 } })
  await page.goto('/homestation')
  await expect(page.getByTestId('standalone-homestation')).toHaveAttribute('data-presentation', 'tab')
  await expect(page.getByTestId('hs-card').first()).toBeVisible()
  // The client has its own tabs and draws the title row.
  await expect(page.getByTestId('floating-tab-bar')).toHaveCount(0)
  await expect(page.getByTestId('homestation').locator('header')).toHaveCount(0)
  await expect.poll(() => sent(page, 'header.set')).toContainEqual(expect.objectContaining({
    title: 'HomeStation', back: false, second_row: null,
    title_menu: expect.arrayContaining([expect.objectContaining({ id: 'standard', active: true })]),
    list: { active: false }, search: expect.objectContaining({ value: '' }),
    menu: [expect.objectContaining({ id: 'publish' }), expect.objectContaining({ id: 'candidates' }), expect.objectContaining({ id: 'me' })],
  }))
  await tell(page, 'header.event', { kind: 'menu', id: 'me' })
  await expect(page.getByTestId('hs-me')).toBeVisible()
  await expect.poll(() => sent(page, 'header.set')).toContainEqual(expect.objectContaining({ title: 'Me', back: true }))
  expect(await ask(page, 'frame.back', {})).toEqual({ handled: true })
  await tell(page, 'header.event', { kind: 'menu', id: 'publish' })
  await expect(page.getByTestId('hs-publish-text')).toBeVisible()

  await page.goto('/messagehub')
  await expect(page.getByTestId('standalone-messagehub')).toHaveAttribute('data-presentation', 'tab')
  await expect(page.getByTestId('messagehub-home')).toHaveCount(0)
  await expect.poll(() => sent(page, 'header.set')).toContainEqual(expect.objectContaining({ menu: expect.arrayContaining([expect.objectContaining({ id: 'media' })]) }))
  await tell(page, 'header.event', { kind: 'menu', id: 'media' })
  await expect(page.getByTestId('messagehub-media-settings')).toBeVisible()
  await page.goto('/messagehub?entityId=did%3Abuckyos%3Aagent%3Acodeassistant')
  await expect(page.locator('textarea')).toBeVisible()
  await expect.poll(() => sent(page, 'header.set')).toContainEqual(expect.objectContaining({ back: true, list: expect.anything() }))
  expect(await ask(page, 'frame.back', {})).toEqual({ handled: true })
  await expect.poll(() => sent(page, 'header.set')).toContainEqual(expect.objectContaining({ back: false }))
})
