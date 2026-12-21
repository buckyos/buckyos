import { expect, test, type Page } from '@playwright/test'
import { MOCK_APP_LAUNCH_COUNT_KEY } from '../../../src/api/app_launch_mock'
import { openFromAllApps, routeAppHost, routeAppSdk, seedDefaultDesktopWith } from '../fixtures/desktop'

// The notes App as the desktop frames it: it shows its address and opens other apps when told to.
const FIXTURE = `<!doctype html><title>Notes</title><output id="href"></output><output id="hash"></output><pre id="init"></pre><pre id="reply"></pre><input id="draft"><script type="module">
  import { AppFrameClient } from '/sdk/app-frame.mjs';
  document.querySelector('#href').textContent = location.pathname + location.search;
  document.querySelector('#hash').textContent = location.hash;
  const client = new AppFrameClient({
    shellOrigin: 'http://127.0.0.1:4173',
    onInit: init => { document.querySelector('#init').textContent = JSON.stringify(init) },
    onBack: () => { client.setHeader({ back: false }); return true },
    onBeforeClose: () => {
      const decision = document.querySelector('#draft').value ? 'deny' : 'allow';
      document.body.dataset.decision = decision;
      return decision;
    },
  });
  window.showBack = () => client.setHeader({ back: true });
  window.openApp = request => { void client.openApp(request).then(reply => { document.querySelector('#reply').textContent = JSON.stringify(reply) }) };
</script>`

const frame = (page: Page) => page.frameLocator('[data-testid="web-app-frame"]')
const openFrom = (page: Page, request: object) => page.frames().find((f) => f.url().includes('notes-fixture'))!.evaluate((value) => (window as unknown as { openApp: (request: object) => void }).openApp(value), request)

async function openNotes(page: Page, query = '', window?: object) {
  await page.setViewportSize({ width: 1440, height: 900 })
  await routeAppHost(page, /http:\/\/(notes|reader)-fixture\.localhost:4173\//, FIXTURE)
  await routeAppSdk(page)
  await page.goto(`/?scenario=normal&contentApps=${encodeURIComponent(window ? JSON.stringify({ window }) : '1')}&open-app=notes-fixture${query}`)
  await expect(frame(page).locator('#init')).toContainText('"windowId"')
}

for (const phone of [false, true]) {
  test(`${phone ? 'phone' : 'desktop'}: reopen a static App after its old entry script returned 404`, async ({ page }) => {
    await page.setViewportSize(phone ? { width: 375, height: 812 } : { width: 1440, height: 900 })
    const origin = 'http://notes-fixture.localhost:4173'
    const callbacks = await routeAppHost(page, origin + '/**', FIXTURE)
    await routeAppSdk(page)
    const asset = origin + '/assets/index-YBaQ49Va.js'
    await page.route(asset, route => route.fulfill({ status: 404 }))
    await page.route(origin + '/notes/42', route => route.fulfill({
      contentType: 'text/html', body: `<div id="root"></div><script type="module" src="${asset}"></script>`,
    }), { times: 1 })
    const missing = page.waitForResponse(asset)
    const apps = encodeURIComponent(JSON.stringify({ window: { mobile_browser_open: 'desktop' } }))
    await page.goto(`/?scenario=normal&contentApps=${apps}&open-app=notes-fixture&path=%2Fnotes%2F42`)
    expect((await missing).status()).toBe(404)
    const app = frame(page)
    await expect(app.locator('#root')).toBeEmpty()
    const draft = (write: boolean) => app.locator('body').evaluate((_, save) => new Promise((resolve, reject) => {
      const db = indexedDB.open('offline-notes', 1)
      db.onupgradeneeded = () => db.result.createObjectStore('drafts')
      db.onerror = () => reject(db.error)
      db.onsuccess = () => {
        const tx = db.result.transaction('drafts', 'readwrite')
        const store = tx.objectStore('drafts')
        if (save) store.put('local edit', 42)
        const note = store.get(42)
        tx.oncomplete = () => { db.result.close(); resolve(note.result) }
        tx.onabort = () => reject(tx.error)
      }
    }), write)
    await draft(true)
    const reopen = async () => {
      if (phone) await page.getByTestId('mobile-header-more').click()
      await page.getByRole(phone ? 'menuitem' : 'button', { name: 'Reopen app' }).click()
    }
    expect(callbacks).toHaveLength(1)
    await reopen()
    await expect(app.locator('#init')).toContainText('"windowId"')
    await expect(app.locator('#href')).toHaveText('/notes/42')
    expect(callbacks).toHaveLength(2)
    expect(callbacks[0]).not.toBe(callbacks[1])
    expect(await draft(false)).toBe('local edit')
    await app.locator('#draft').fill('unsaved')
    await reopen()
    await expect(app.locator('body')).toHaveAttribute('data-decision', 'deny')
    await expect(app.locator('#draft')).toHaveValue('unsaved')
    expect(callbacks).toHaveLength(2)
    await app.locator('#draft').fill('')
    await reopen()
    await expect.poll(() => callbacks.length).toBe(3)
  })
}

test('phone: a desktop Web App keeps its page across the taskbar, minimize and relaunch', async ({ page, context }) => {
  await page.setViewportSize({ width: 375, height: 812 })
  const callbacks = await routeAppHost(page, /http:\/\/notes-fixture\.localhost:4173\//, FIXTURE)
  await routeAppSdk(page)
  const declaration = { instance: 'single', mobile_browser_open: 'desktop', mobile_header: 'standard' }
  await page.goto(`/?scenario=normal&contentApps=${encodeURIComponent(JSON.stringify({ window: declaration }))}`)
  await openFromAllApps(page, 'notes-fixture')
  const app = frame(page)
  await expect(app.locator('#init')).toContainText('"formFactor":"mobile"')
  await expect(page.getByTestId('mobile-app-header')).toHaveAttribute('data-kind', 'standard')
  const box = await page.getByTestId('web-app-frame').boundingBox()
  expect(box!.y).toBeGreaterThan(0)
  expect(box!.y + box!.height).toBeLessThanOrEqual(812)
  await app.locator('#draft').fill('move 17')
  await app.locator('#draft').evaluate(() => (window as unknown as { showBack: () => void }).showBack())
  await page.getByTestId('mobile-header-back').click()
  await expect(page.getByTestId('mobile-header-avatar')).toBeVisible()
  await page.getByTestId('mobile-header-minimize').click()
  await expect(page.getByTestId('web-app-frame')).toBeHidden()
  await openFromAllApps(page, 'notes-fixture')
  await expect(app.locator('#draft')).toHaveValue('move 17')
  await page.getByTestId('mobile-header-avatar').click()
  await openFromAllApps(page, 'messagehub')
  await expect(page.getByTestId('web-app-frame')).toBeHidden()
  await expect(page.locator('[data-window-id]:visible')).toHaveAttribute('data-window-id', /\|messagehub\|/)
  await expect(page.getByTestId('message-composer').or(page.getByTestId('entity-list-scroller')).first()).toBeVisible()
  if (await page.getByTestId('mobile-header-back').isVisible()) await page.getByTestId('mobile-header-back').click()
  await page.getByTestId('mobile-header-avatar').click()
  const task = page.getByTestId('mobile-taskbar').getByTestId('taskbar-app-notes-fixture')
  await task.click()
  await expect(page.getByTestId('web-app-frame')).toHaveCount(1)
  await expect(page.getByTestId('web-app-frame')).toBeVisible()
  await expect(app.locator('#draft')).toHaveValue('move 17')
  expect(callbacks).toHaveLength(1)
  expect(context.pages()).toHaveLength(1)
  await app.locator('#draft').fill('')
  await openFrom(page, { app: 'notes-fixture', path: '/play/42' })
  await expect(app.locator('#href')).toHaveText('/play/42')
  await page.getByTestId('mobile-header-avatar').click()
  await task.click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Close window' }).click()
  await expect(page.getByTestId('web-app-frame')).toHaveCount(0)
})

test('phone: the shell can open a non-embeddable site in a tab at the requested path', async ({ page, context }) => {
  await page.setViewportSize({ width: 375, height: 812 })
  const site = /^http:\/\/notes-fixture\.localhost:4173\//
  const callbacks = await routeAppHost(context, site, '<main>Standalone</main>', {
    'Content-Security-Policy': "frame-ancestors 'none'",
  })
  const window = { mobile_browser_open: 'desktop' }
  const path = '/play/42?mode=edit#board'
  await page.goto(`/?scenario=normal&contentApps=${encodeURIComponent(JSON.stringify({ window }))}&open-app=notes-fixture&path=${encodeURIComponent(path)}`)
  await expect(page.getByTestId('web-app-frame')).toBeVisible()
  await expect.poll(() => callbacks.length).toBe(1)
  await expect(frame(page).locator('main')).toHaveCount(0)
  await page.getByTestId('mobile-header-more').click()
  const opened = context.waitForEvent('page')
  await page.getByRole('menuitem', { name: 'Open in new tab' }).click()
  const tab = await opened
  const target = 'http://notes-fixture.localhost:4173' + path
  await expect(tab).toHaveURL(target)
  await expect(tab.locator('main')).toHaveText('Standalone')
  expect(callbacks.map(url => new URL(url).searchParams.get('redirect_url'))).toEqual([target, target])
  expect(callbacks[0]).not.toBe(callbacks[1])
})

test('a tab preference only changes how a phone browser opens the app', async ({ page }) => {
  await openNotes(page, '', { mobile_browser_open: 'tab' })
  await expect(frame(page).locator('#init')).toContainText('"formFactor":"desktop"')
})

test('the frame tells an App how it is shown and lets it open a page of another app', async ({ page }) => {
  const hash = '#/notes/42?tab=a%2Fb&bfp=app-value'
  await openNotes(page, '&path=' + encodeURIComponent('/notes/1?view=all' + hash))
  await expect(frame(page).locator('#href')).toHaveText('/notes/1?view=all')
  await expect(frame(page).locator('#hash')).toHaveText(hash)
  const init = JSON.parse(await frame(page).locator('#init').textContent() ?? '{}') as Record<string, unknown>
  expect(init).toMatchObject({ presentation: 'window', container: 'browser' })
  expect(init.windowId).toMatch(/^[^|]+\|notes-fixture\|$/)
  expect(init.shellCapabilities).toContain('app.open')

  await openFrom(page, { app: 'settings', path: '/privacy' })
  await expect(frame(page).locator('#reply')).toHaveText('{"ok":true}')
  const settings = page.getByTestId('window-settings')
  await expect(settings.getByRole('heading', { name: 'Public Access' })).toBeVisible()
  // Another page of the same single window.
  await openFrom(page, { app: 'settings', path: '/developer' })
  await expect(settings.getByRole('heading', { name: 'Public Access' })).toHaveCount(0)
  await expect(settings).toHaveCount(1)

  await openFrom(page, { app: 'not-installed' })
  await expect(frame(page).locator('#reply')).toHaveText('{"ok":false,"code":"not_found"}')
  await openFrom(page, { app: 'settings', zone: 'did:web:elsewhere.example' })
  await expect(frame(page).locator('#reply')).toHaveText('{"ok":false,"code":"unsupported"}')
  await openFrom(page, { app: 'settings', path: '//elsewhere.example' })
  await expect(frame(page).locator('#reply')).toHaveText('{"ok":false,"code":"denied"}')
})

test('a single-window App is asked before its window goes to another page', async ({ page }) => {
  await openNotes(page, '&path=%2Fa')
  await frame(page).locator('#draft').fill('unsaved')
  await openFrom(page, { app: 'notes-fixture', path: '/b' })
  await expect(frame(page).locator('#reply')).toHaveText('{"ok":true}')
  await page.waitForTimeout(500)
  await expect(frame(page).locator('#href')).toHaveText('/a')
  await frame(page).locator('#draft').fill('')
  await openFrom(page, { app: 'notes-fixture', path: '/b' })
  await expect(frame(page).locator('#href')).toHaveText('/b')
  await expect(page.getByTestId('window-notes-fixture')).toHaveCount(1)
})

test('reopening a hash route returns to it after the App navigated inside its window', async ({ page }) => {
  const path = '/#/notes/42'
  await openNotes(page, '&path=' + encodeURIComponent(path))
  const app = page.frames().find(f => f.url().includes('notes-fixture'))!
  await app.evaluate(() => { location.hash = '/notes/77' })
  await openFrom(page, { app: 'notes-fixture', path })
  await expect.poll(() => page.frames().find(f => f.url().includes('notes-fixture'))?.url())
    .toBe('http://notes-fixture.localhost:4173' + path)
  await expect(frame(page).locator('#init')).toContainText('"windowId"')
  await expect(page.getByTestId('window-notes-fixture')).toHaveCount(1)
})

test('a multi-window App opens windows by path and reuses them', async ({ page }) => {
  await openNotes(page, '', { instance: 'multi' })
  const windows = page.getByTestId('window-notes-fixture')
  await openFrom(page, { app: 'notes-fixture', window: 'note-1', path: '/1' })
  await expect(windows).toHaveCount(2)
  await openFrom(page, { app: 'notes-fixture', window: 'note-1', path: '/1' })
  await openFrom(page, { app: 'notes-fixture' })
  await page.waitForTimeout(300)
  await expect(windows).toHaveCount(2)
  await openFrom(page, { app: 'notes-fixture', mode: 'new' })
  await expect(windows).toHaveCount(3)
})

test('a window keeps to what its App declares: size, buttons and no resizing', async ({ page }) => {
  await openNotes(page, '', { width: 480, height: 360, resizable: false, allow_minimize: false, allow_maximize: false })
  const win = page.getByTestId('window-notes-fixture')
  const box = (await win.boundingBox())!
  expect([Math.round(box.width), Math.round(box.height)]).toEqual([480, 360])
  await expect(win.getByRole('button', { name: 'Minimize' })).toHaveCount(0)
  await expect(win.getByRole('button', { name: 'Maximize' })).toHaveCount(0)
  await expect(win.getByRole('button', { name: 'Close' })).toBeVisible()
  await expect(page.locator('[data-testid^="window-resize-"]')).toHaveCount(0)
  await page.getByTestId('window-drag-notes-fixture').dblclick({ position: { x: 100, y: 10 } })
  const after = (await win.boundingBox())!
  expect([Math.round(after.width), Math.round(after.height)]).toEqual([480, 360])
})

test('an open MessageHub window is brought to the front and switched to the session asked for', async ({ page }) => {
  const coder = 'did:buckyos:agent:codeassistant'
  await openNotes(page)
  const hub = page.getByTestId('window-messagehub')
  const notes = page.getByTestId('window-notes-fixture')
  const zIndex = (win: typeof hub) => win.evaluate((el) => Number(getComputedStyle(el).zIndex))
  const openSession = (session: string) => openFrom(page, { app: 'messagehub', path: `/?entityId=${encodeURIComponent(coder)}&sessionId=${session}` })
  const activeSession = async () => {
    if (!(await hub.getByTestId('session-sidebar').isVisible())) await hub.getByRole('button', { name: 'Sessions', exact: true }).click()
    return hub.locator('[data-testid="session-row"]:has(button[aria-current="true"])')
  }

  await openSession('session-coder-2')
  await expect(await activeSession()).toHaveAttribute('data-session-id', 'session-coder-2')
  await page.getByTestId('window-drag-notes-fixture').click({ position: { x: 100, y: 10 } })
  await expect.poll(async () => (await zIndex(notes)) > (await zIndex(hub))).toBe(true)

  await openSession('session-coder-1')
  await expect.poll(async () => (await zIndex(hub)) > (await zIndex(notes))).toBe(true)
  await expect(await activeSession()).toHaveAttribute('data-session-id', 'session-coder-1')
  await expect(hub).toHaveCount(1)
})

test('a late workspace directory cannot replace another identity or restore access after denial', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('aiworkspace.dev', JSON.stringify({ token: 'tok-alice' })))
  let release!: () => void
  const previous = new Promise<void>(resolve => { release = resolve })
  let waiting = false
  let denied = false
  let info = 0
  await page.route('**/kapi/aiworkspace', async route => {
    const { method, params, sys } = route.request().postDataJSON()
    if (method === 'ws.get_info') info++
    const old = sys[1] === 'tok-alice'
    if (old && !params.joined_zones) {
      waiting = true
      await previous
    }
    const result = params.joined_zones ? { ok: true, joined: [], unavailable_zones: 1 }
      : denied ? { ok: false, error: { code: 'PERMISSION_DENIED' } }
        : { ok: true, workspaces: [{ workspace_id: 'ws_2612a0b3', title: old ? 'Alice only' : 'Bob only' }] }
    await route.fulfill({ json: { result } })
  })
  await page.goto('/?scenario=normal')
  await expect.poll(() => waiting).toBe(true)
  await page.getByTestId('desktop-taskbar-avatar').click()
  await page.getByTestId('taskbar-all-apps').click()
  await expect(page.getByTestId('all-apps-item-files')).toBeVisible()
  const app = page.getByTestId('all-apps-item-aiws-2612a0b3')
  await expect(app).toHaveCount(0)
  const switched = page.waitForResponse(response => response.url().endsWith('/kapi/aiworkspace') && response.request().postDataJSON().sys[1] === 'tok-bob')
  await page.evaluate(() => {
    localStorage.setItem('aiworkspace.dev', JSON.stringify({ token: 'tok-bob' }))
    window.dispatchEvent(new Event('focus'))
  })
  await switched
  await page.getByTestId('desktop-taskbar-avatar').click()
  await page.getByTestId('taskbar-all-apps').click()
  await expect(app).toContainText('Bob only')
  const late = page.waitForResponse(response => response.url().endsWith('/kapi/aiworkspace') && response.request().postDataJSON().sys[1] === 'tok-alice')
  release()
  await late
  await expect(app).toContainText('Bob only')
  denied = true
  await page.evaluate(() => window.dispatchEvent(new Event('focus')))
  await expect(app).toHaveCount(0)
  await expect(page.getByTestId('all-apps-item-files')).toBeVisible()
  expect(info).toBe(0)
})

test('a joined workspace opens at its own Zone without using a same-id local window or forwarding a login', async ({ page, context }) => {
  await page.addInitScript(() => localStorage.setItem('aiworkspace.dev', JSON.stringify({ token: 'tok-alice' })))
  const workspace = { workspace_id: 'ws_2612a0b3', title: 'Travel Plan' }
  const calls: string[] = []
  await page.route('**/kapi/aiworkspace', async route => {
    const { method, params } = route.request().postDataJSON()
    calls.push(method)
    const result = params.joined_zones
      ? { ok: true, joined: [{ ...workspace, zone_host: 'OTHER.example.' }], unavailable_zones: 1 }
      : { ok: true, workspaces: [workspace] }
    await route.fulfill({ json: { result } })
  })
  await context.route('https://aiws-2612a0b3.other.example/**', route => route.fulfill({ body: 'Remote' }))
  await page.goto('/?scenario=normal&open-app=aiws-2612xxxx')
  await expect(page).not.toHaveURL(/open-app=/)
  await expect(page.getByTestId('window-aiworkspace')).toHaveCount(0)
  expect(context.pages()).toHaveLength(1)
  const unavailable = page.getByRole('dialog').filter({ hasText: 'aiws-2612xxxx' })
  await unavailable.getByRole('button', { name: 'Close' }).click()
  const popup = context.waitForEvent('page')
  await openFromAllApps(page, 'aiws-2612a0b3.other.example')
  const remote = await popup
  await expect(remote).toHaveURL(/^https:\/\/aiws-2612a0b3\.other\.example\/travel-plan\?lang=[a-zA-Z-]+$/)
  await expect(page.getByTestId('window-aiws-2612a0b3')).toHaveCount(0)
  expect(new Set(calls)).toEqual(new Set(['ws.list']))
})

const WIDE = { width: 1024, height: 768 }
const NARROW = { width: 768, height: 1024 }
const ALMOST_NARROW = { width: 769, height: 1024 }
type Viewport = typeof WIDE

async function markPage(page: Page) {
  await page.evaluate(() => {
    const marks = window as unknown as { desktopMark?: string; frameMark?: Element | null }
    marks.desktopMark = 'desktop'
    marks.frameMark = document.querySelector('[data-testid="web-app-frame"]')
  })
  await frame(page).locator('body').evaluate(() => { (window as unknown as { appMark?: string }).appMark = 'app' })
}

async function expectSamePage(page: Page, callbacks: string[], launches: string | null) {
  expect(await page.evaluate(() => {
    const marks = window as unknown as { desktopMark?: string; frameMark?: Element | null }
    const frames = document.querySelectorAll('[data-testid="web-app-frame"]')
    return { desktop: marks.desktopMark, frames: frames.length, same: frames[0] === marks.frameMark }
  })).toEqual({ desktop: 'desktop', frames: 1, same: true })
  expect(await frame(page).locator('body').evaluate(() => (window as unknown as { appMark?: string }).appMark)).toBe('app')
  expect(callbacks).toHaveLength(1)
  expect(await page.evaluate((key) => sessionStorage.getItem(key), MOCK_APP_LAUNCH_COUNT_KEY)).toBe(launches)
}

const launchCount = (page: Page) => page.evaluate((key) => sessionStorage.getItem(key), MOCK_APP_LAUNCH_COUNT_KEY)

async function minimizeNotes(page: Page) {
  if (await page.getByTestId('mobile-taskbar').count()) await page.getByTestId('mobile-header-minimize').click()
  else await page.getByTestId('window-notes-fixture').getByRole('button', { name: 'Minimize' }).click()
  await expect(page.getByTestId('web-app-frame')).toBeHidden()
}

async function startNotes(page: Page, viewport: Viewport, declaration: object = {}) {
  await page.setViewportSize(viewport)
  const callbacks = await routeAppHost(page, /http:\/\/notes-fixture\.localhost:4173\//, FIXTURE)
  await routeAppSdk(page)
  await seedDefaultDesktopWith(page, { Notes: 'notes-fixture' })
  const window = { instance: 'single', mobile_browser_open: 'desktop', ...declaration }
  await page.goto(`/?scenario=normal&contentApps=${encodeURIComponent(JSON.stringify({ window }))}`)
  await page.getByTestId('desktop-app-notes-fixture').click()
  await expect(frame(page).locator('#init')).toContainText('"windowId"')
  await frame(page).locator('#draft').fill('move 17')
  await markPage(page)
  return callbacks
}

const viewportRuns: Array<{ name: string; sizes: Viewport[] }> = [
  { name: 'a fixed 768 px screen', sizes: [NARROW] },
  { name: 'a fixed 1024 px screen', sizes: [WIDE] },
  { name: '1024 → 769 → 1024', sizes: [WIDE, ALMOST_NARROW, WIDE] },
  { name: '1024 → 768 → 1024', sizes: [WIDE, NARROW, WIDE] },
  { name: '768 → 1024 → 768', sizes: [NARROW, WIDE, NARROW] },
]

for (const run of viewportRuns) {
  test(`a minimized Web App keeps its page and draft on ${run.name}`, async ({ page, context }) => {
    const callbacks = await startNotes(page, run.sizes[0])
    const launches = await launchCount(page)
    for (const size of run.sizes.slice(1)) {
      await minimizeNotes(page)
      await page.setViewportSize(size)
      await expect(page.getByTestId('desktop-workspace')).toHaveAttribute('data-form-factor', size.width <= 768 ? 'mobile' : 'desktop')
      await expectSamePage(page, callbacks, launches)
      await page.getByTestId('desktop-app-notes-fixture').click()
      await expect(page.getByTestId('web-app-frame')).toBeVisible()
      await expect(frame(page).locator('#draft')).toHaveValue('move 17')
      await expectSamePage(page, callbacks, launches)
    }
    await minimizeNotes(page)
    await page.getByTestId('desktop-app-notes-fixture').click()
    await expect(page.getByTestId('web-app-frame')).toBeVisible()
    await expect(frame(page).locator('#draft')).toHaveValue('move 17')
    await expectSamePage(page, callbacks, launches)
    expect(context.pages()).toHaveLength(1)
  })
}

test('the window in front keeps its page while the screen is turned again and again', async ({ page }) => {
  const callbacks = await startNotes(page, WIDE)
  const launches = await launchCount(page)
  for (const size of [NARROW, WIDE, NARROW, WIDE, { width: 600, height: 960 }, WIDE]) {
    await page.setViewportSize(size)
    await expect(page.getByTestId('desktop-workspace')).toHaveAttribute('data-form-factor', size.width <= 768 ? 'mobile' : 'desktop')
    await expect(page.getByTestId('web-app-frame')).toBeVisible()
    await expect(frame(page).locator('#draft')).toHaveValue('move 17')
    await expectSamePage(page, callbacks, launches)
  }
  const box = (await page.getByTestId('window-notes-fixture').boundingBox())!
  expect(box.x + box.width).toBeLessThanOrEqual(WIDE.width)
  await expect(page.getByTestId('window-drag-notes-fixture')).toBeVisible()
})

test('windows behind and minimized ones stay as they are across the breakpoint, and the taskbar brings them back', async ({ page }) => {
  const callbacks = await startNotes(page, WIDE)
  const launches = await launchCount(page)
  await openFromAllApps(page, 'settings')
  await openFromAllApps(page, 'files')
  await page.getByTestId('window-settings').getByRole('button', { name: 'Minimize' }).click()
  const ids = () => page.locator('[data-window-id]').evaluateAll((nodes) => nodes.map((node) => node.getAttribute('data-window-id')))
  const before = await ids()
  expect(before).toHaveLength(3)

  await page.setViewportSize(NARROW)
  await expect(page.getByTestId('mobile-taskbar')).toBeAttached()
  expect(await ids()).toEqual(before)
  await expect(page.locator('[data-window-id]:visible')).toHaveAttribute('data-window-id', /\|files\|/)
  await expectSamePage(page, callbacks, launches)

  await page.getByTestId('mobile-header-avatar').click()
  await page.getByTestId('mobile-taskbar').getByTestId('taskbar-app-notes-fixture').click()
  await expect(page.getByTestId('web-app-frame')).toBeVisible()
  await expect(frame(page).locator('#draft')).toHaveValue('move 17')
  await expect(page.locator('[data-window-id]:visible')).toHaveCount(1)

  await page.setViewportSize(WIDE)
  await expect(page.getByTestId('desktop-taskbar')).toBeAttached()
  expect(await ids()).toEqual(before)
  await expect(page.getByTestId('window-settings')).toBeHidden()
  await expect(page.getByTestId('window-files')).toBeVisible()
  await expectSamePage(page, callbacks, launches)
})

test('after the screen narrows an App keeps to its close guard, then closes and opens anew', async ({ page }) => {
  const callbacks = await startNotes(page, WIDE)
  await page.setViewportSize(NARROW)
  await page.getByTestId('mobile-header-avatar').click()
  const task = page.getByTestId('mobile-taskbar').getByTestId('taskbar-app-notes-fixture')
  await task.click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Close window' }).click()
  await expect(frame(page).locator('body')).toHaveAttribute('data-decision', 'deny')
  await expect(page.getByTestId('web-app-frame')).toHaveCount(1)
  await frame(page).locator('#draft').fill('')
  await task.click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Close window' }).click()
  await expect(page.getByTestId('web-app-frame')).toHaveCount(0)
  await page.keyboard.press('Escape')
  await openFromAllApps(page, 'notes-fixture')
  await expect(frame(page).locator('#init')).toContainText('"formFactor":"mobile"')
  expect(callbacks).toHaveLength(2)
})

test('an App that opens in a tab of its own on a phone stays in the desktop once it runs there', async ({ page, context }) => {
  const callbacks = await startNotes(page, WIDE, { mobile_browser_open: 'tab' })
  const launches = await launchCount(page)
  await minimizeNotes(page)
  await page.setViewportSize(NARROW)
  await page.getByTestId('desktop-app-notes-fixture').click()
  await expect(page.getByTestId('web-app-frame')).toBeVisible()
  await expect(frame(page).locator('#draft')).toHaveValue('move 17')
  await expectSamePage(page, callbacks, launches)
  expect(context.pages()).toHaveLength(1)
})

test('a multi-window App keeps every window across the breakpoint and an explicit page still navigates', async ({ page }) => {
  const callbacks = await startNotes(page, WIDE, { instance: 'multi' })
  await openFrom(page, { app: 'notes-fixture', window: 'note-1', path: '/1' })
  await expect(page.getByTestId('window-notes-fixture')).toHaveCount(2)
  await expect.poll(() => callbacks.length).toBe(2)
  await page.setViewportSize(NARROW)
  await expect(page.getByTestId('mobile-taskbar')).toBeAttached()
  await expect(page.getByTestId('web-app-frame')).toHaveCount(2)
  await expect(page.locator('[data-window-id]:visible')).toHaveCount(1)
  expect(callbacks).toHaveLength(2)
  const main = page.frames().find((f) => f.url().includes('notes-fixture') && new URL(f.url()).pathname === '/')!
  expect(await main.locator('#draft').inputValue()).toBe('move 17')
  await main.locator('#draft').evaluate((input) => { (input as HTMLInputElement).value = '' })
  await main.evaluate(() => (window as unknown as { openApp: (request: object) => void }).openApp({ app: 'notes-fixture', path: '/play/42' }))
  await expect.poll(() => page.frames().some((f) => f.url().includes('notes-fixture') && new URL(f.url()).pathname === '/play/42')).toBe(true)
  expect(callbacks).toHaveLength(3)
  await expect(page.getByTestId('web-app-frame')).toHaveCount(2)
})
