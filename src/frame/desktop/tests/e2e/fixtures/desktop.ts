import { expect, type Browser, type BrowserContext, type Locator, type Page } from '@playwright/test'
import { basename, join } from 'node:path'
import { dictionaries } from '../../../src/i18n/dictionaries'
import { desktopSeed } from '../../../src/models/desktopFolder'

/**
 * Opens an app the way a user reaches one that has no desktop shortcut: the taskbar's All apps panel.
 * Apps are only on the desktop when the Desktop folder holds a shortcut to them (models/desktopFolder.ts).
 */
export async function openFromAllApps(page: Page, appId: string) {
  const rail = page.getByTestId('mobile-taskbar')
  // Wait for the shell: before it is drawn neither taskbar is there.
  await expect(rail.or(page.getByTestId('desktop-taskbar'))).toBeAttached()
  if (await rail.count()) {
    // Phone: the status bar's avatar opens the rail. (Exact: My Agent's tile is named after the Agent, "BuckyOS …".)
    if ((await rail.getAttribute('data-open')) !== 'true') await page.getByRole('button', { name: 'BuckyOS', exact: true }).first().click()
    await rail.getByTestId('taskbar-all-apps').click()
  } else {
    const taskbar = page.getByTestId('desktop-taskbar')
    if ((await taskbar.getAttribute('aria-hidden')) === 'true') {
      await page.getByTestId('desktop-taskbar-avatar').click()
    }
    await page.getByTestId('taskbar-all-apps').click()
  }
  const item = page.getByTestId(`all-apps-item-${appId}`)
  await expect(item).toBeVisible()
  await item.click()
}

/** Longer than a launcher tile's touch hold (launcherGesture.ts). */
export const TILE_HOLD_MS = 600

/**
 * A one-finger touch on a launcher tile, through CDP (Chromium): down at its centre, an optional hold, then each
 * offset from the centre in turn, then up.
 */
export async function touchTile(
  page: Page,
  tile: Locator,
  offsets: Array<{ x: number; y: number }>,
  { holdMs = 0 }: { holdMs?: number } = {},
) {
  await tile.tap({ trial: true })
  const box = await tile.boundingBox()
  expect(box).not.toBeNull()
  const x = box!.x + box!.width / 2
  const y = box!.y + box!.height / 2
  const cdp = await page.context().newCDPSession(page)
  try {
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y, id: 1 }] })
    if (holdMs) await page.waitForTimeout(holdMs)
    for (const offset of offsets) {
      await cdp.send('Input.dispatchTouchEvent', {
        type: 'touchMove',
        touchPoints: [{ x: x + offset.x, y: y + offset.y, id: 1 }],
      })
    }
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
  } finally {
    await cdp.detach()
  }
}

export const MOCK_DESKTOP_FOLDER_KEY = 'buckyos.mock.desktop-folder.v1'

/**
 * Starts the mock account with exactly these shortcuts in its Desktop folder (`{label}.lnk` → app id), set
 * before the first page load. Other desktop items come from `extra` (name → entry as api/desktop_items_mock.ts
 * stores it).
 */
export async function seedDesktopFolder(
  page: Page,
  shortcuts: Record<string, string>,
  extra: Record<string, { kind: 'file' | 'dir'; size: number; mtime: number; text?: string }> = {},
) {
  const entries = {
    ...Object.fromEntries(
      Object.entries(shortcuts).map(([label, app]) => {
        const text = JSON.stringify({ app })
        return [`${label}.lnk`, { kind: 'file', size: text.length, mtime: 1, text }]
      }),
    ),
    ...extra,
  }
  await page.addInitScript(([key, value]) => {
    if (!window.sessionStorage.getItem('desktop-folder-seeded')) {
      window.localStorage.setItem(key, value)
      window.sessionStorage.setItem('desktop-folder-seeded', '1')
    }
  }, [MOCK_DESKTOP_FOLDER_KEY, JSON.stringify({ entries })] as const)
}

/**
 * Starts the mock account with a new account's Desktop folder (models/desktopFolder.ts, in English) plus shortcuts
 * to these apps (`{label}.lnk` → app id), for tests that use the tile of an app a new desktop has only under All apps.
 */
export async function seedDefaultDesktopWith(page: Page, shortcuts: Record<string, string>) {
  const t = (key: string, fallback?: string) => (dictionaries.en as Record<string, string>)[key] ?? fallback ?? key
  const defaults = Object.fromEntries(
    desktopSeed(t).map((item) => [item.name, { kind: 'file' as const, size: item.text.length, mtime: 1, text: item.text }]),
  )
  await seedDesktopFolder(page, shortcuts, defaults)
}

const DEVICE_TYPES = ['phone', 'pad', 'pc'] as const
const MOCK_STATE_PREFIX = 'buckyos.mock.desktop-state.'
export const SESSION_RECORD_PREFIX = 'buckyos.desktop.session.v1.'

/** What the account holds for every kind of device before the first page load: one desktop state, part by part. */
export async function seedDeviceState(page: Page, stateKey: 'layout' | 'taskbar' | 'appearance', parts: Record<string, unknown>) {
  await page.addInitScript(([types, prefix, key, value]) => {
    const mark = `seeded-device-state.${key}.${Object.keys(value).join(',')}`
    if (window.sessionStorage.getItem(mark)) return
    window.sessionStorage.setItem(mark, '1')
    for (const type of types) {
      const name = `${prefix}${type}/${key}`
      const current = JSON.parse(window.localStorage.getItem(name) ?? 'null') as Record<string, unknown> | null
      window.localStorage.setItem(name, JSON.stringify({ v: 1, ...(key === 'layout' ? { reset: 0 } : {}), ...current, ...value }))
    }
  }, [DEVICE_TYPES, MOCK_STATE_PREFIX, stateKey, parts] as const)
}

/** The taskbar's pinned apps before the first page load (instead of the defaults). */
export const pinTaskbarApps = (page: Page, appIds: string[]) => seedDeviceState(page, 'taskbar', { apps: appIds })

/** The desktop state this page shows for its kind of device: what it changed and has not sent yet, else what the account holds. */
export async function deviceState<T = Record<string, unknown>>(page: Page, stateKey: 'layout' | 'taskbar' | 'appearance'): Promise<T | null> {
  return page.evaluate(([prefix, key]) => {
    const type = document.querySelector('[data-device-type]')?.getAttribute('data-device-type')
    const names = Object.keys(window.localStorage).filter((name) => name.startsWith(prefix) && name.endsWith(`.${key}`) && (!type || name.endsWith(`.${type}.${key}`)))
    for (const name of names) {
      const record = JSON.parse(window.localStorage.getItem(name) ?? 'null') as { pending?: unknown; confirmed?: { exists: boolean; value: unknown } } | null
      const value = record?.pending ?? (record?.confirmed?.exists ? record.confirmed.value : null)
      if (value) return value
    }
    return null
  }, [SESSION_RECORD_PREFIX, stateKey] as const) as Promise<T | null>
}

/** Where the user put an item on this kind of device: page index and cells (a widget's size with them). */
export async function savedCells(page: Page, formFactor: 'desktop' | 'mobile', itemId: string) {
  const layout = await deviceState<Record<string, Array<{ id: string; page: number; x?: number; y?: number; w?: number; h?: number }>>>(page, 'layout')
  const item = layout?.[formFactor]?.find((entry) => entry.id === itemId)
  return item ? { page: item.page, x: item.x, y: item.y, ...(item.w === undefined ? {} : { w: item.w, h: item.h }) } : null
}

/** What the mock control panel holds for a kind of device. */
export async function accountDeviceState<T = Record<string, unknown>>(page: Page, type: 'phone' | 'pad' | 'pc', stateKey: string): Promise<T | null> {
  return page.evaluate((name) => JSON.parse(window.localStorage.getItem(name) ?? 'null'), `${MOCK_STATE_PREFIX}${type}/${stateKey}`) as Promise<T | null>
}

const MOCK_ZONE_PREFIX = 'buckyos.mock.'
const MOCK_STATE_REVISIONS_KEY = 'buckyos.mock.desktop-state-revisions'
const MOCK_STATE_MODE_KEY = 'buckyos.mock.desktop-state-mode'

/** What another device of the account saved: parts of one desktop state (null: the state deleted), put into the Zone past this page. */
export async function otherDeviceWrites(
  page: Page,
  type: 'phone' | 'pad' | 'pc',
  stateKey: 'layout' | 'taskbar' | 'appearance',
  parts: Record<string, unknown> | null,
  whole = false,
) {
  await page.evaluate(([name, revisionsKey, value, replace]) => {
    const revisions = JSON.parse(window.localStorage.getItem(revisionsKey) ?? '{}') as Record<string, number>
    const current = JSON.parse(window.localStorage.getItem(name) ?? 'null') as Record<string, unknown> | null
    revisions[name] = Math.max(current ? (revisions[name] ?? 1) : 0, revisions[name] ?? 0) + 1
    window.localStorage.setItem(revisionsKey, JSON.stringify(revisions))
    if (value) window.localStorage.setItem(name, JSON.stringify({ v: 1, ...(replace ? null : current), ...value }))
    else window.localStorage.removeItem(name)
  }, [`${MOCK_STATE_PREFIX}${type}/${stateKey}`, MOCK_STATE_REVISIONS_KEY, parts, whole] as const)
}

/** How often the Zone's copy of a desktop state was written. */
export async function stateWrites(page: Page, type: 'phone' | 'pad' | 'pc', stateKey: string): Promise<number> {
  return page.evaluate(([name, revisionsKey]) => {
    const revisions = JSON.parse(window.localStorage.getItem(revisionsKey) ?? '{}') as Record<string, number>
    return revisions[name] ?? (window.localStorage.getItem(name) === null ? 0 : 1)
  }, [`${MOCK_STATE_PREFIX}${type}/${stateKey}`, MOCK_STATE_REVISIONS_KEY] as const)
}

/** The Zone's desktop states cannot be reached (`offline`), or come from a system without versions (`legacy`); null: as usual. */
export async function setZoneStates(page: Page, mode: 'offline' | 'legacy' | null) {
  await page.evaluate(([key, value]) => {
    if (value) window.localStorage.setItem(key, value)
    else window.localStorage.removeItem(key)
  }, [MOCK_STATE_MODE_KEY, mode] as const)
}

/** The network is back: what the page waits for to read the Zone again. */
export const backOnline = (page: Page) => page.evaluate(() => { window.dispatchEvent(new Event('online')) })

export const DEVICES = {
  phone: {
    userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1',
    viewport: { width: 390, height: 844 },
  },
  car: {
    userAgent: 'Mozilla/5.0 (X11; GNU/Linux) AppleWebKit/537.36 (KHTML, like Gecko) Chromium/109.0.5414.120 Chrome/109.0.5414.120 Safari/537.36 Tesla/2024.44.25',
    viewport: { width: 1180, height: 919 },
    hasTouch: true,
  },
  tabletAsDesktop: {
    userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15',
    viewport: { width: 1024, height: 768 },
    hasTouch: true,
  },
  pc: { viewport: { width: 1440, height: 900 } },
} as const

async function zoneOf(page: Page): Promise<Record<string, string>> {
  return page.evaluate(([prefix, mode]) => Object.fromEntries(Object.entries(window.localStorage).filter(([key]) => key.startsWith(prefix) && key !== mode)), [MOCK_ZONE_PREFIX, MOCK_STATE_MODE_KEY] as const)
}

/** Another device signed in to the Zone `from` shows: a browser of its own, with nothing kept from before. */
export async function anotherDevice(browser: Browser, from: Page, device: (typeof DEVICES)[keyof typeof DEVICES]): Promise<Page> {
  const zone = await zoneOf(from)
  const context = await browser.newContext(device)
  await context.addInitScript(([entries, fingers]) => {
    if (fingers) Object.defineProperty(Navigator.prototype, 'maxTouchPoints', { get: () => fingers })
    if (window.localStorage.getItem('zone-carried')) return
    window.localStorage.setItem('zone-carried', '1')
    for (const [key, value] of Object.entries(entries)) window.localStorage.setItem(key, value)
  }, [zone, 'hasTouch' in device ? 5 : 0] as const)
  return context.newPage()
}

/** What the Zone holds, as `from` sees it, reaches `to` (each test browser has a mock Zone of its own). */
export async function carryZone(from: Page, to: Page) {
  const zone = await zoneOf(from)
  await to.evaluate(([entries, prefix, mode]) => {
    for (const key of Object.keys(window.localStorage)) if (key.startsWith(prefix) && key !== mode && !(key in entries)) window.localStorage.removeItem(key)
    for (const [key, value] of Object.entries(entries)) window.localStorage.setItem(key, value)
    window.dispatchEvent(new Event('online'))
  }, [zone, MOCK_ZONE_PREFIX, MOCK_STATE_MODE_KEY] as const)
}

export const MOCK_APP_LAUNCH_KEY = 'buckyos.mock.app-launch'

/** Serve the installed WebSDK as modules on the fixture App's own origin. */
export async function routeAppSdk(page: Page) {
  await page.route(/-fixture\.localhost:4173\/sdk\//, route => route.fulfill({
    contentType: 'text/javascript', path: join('node_modules/buckyos/dist', basename(new URL(route.request().url()).pathname)),
  }))
}

/**
 * Serves a web App host the way the Gateway does for a desktop launch: `/sso_callback` sends the
 * browser on to the `redirect_url` it was given, every other path gets `body`. Records the callback
 * URLs it saw. The callback redirects from a page, not with a 302: Playwright does not route the
 * request a fulfilled redirect leads to, which would reach the dev server instead of the fixture.
 */
export async function routeAppHost(
  page: Page | BrowserContext, url: string | RegExp, body: string, headers?: Record<string, string>,
): Promise<string[]> {
  const callbacks: string[] = []
  await page.route(url, async (route) => {
    const requested = new URL(route.request().url())
    if (requested.pathname === '/sso_callback') {
      callbacks.push(requested.href)
      const target = JSON.stringify(requested.searchParams.get('redirect_url') ?? '/')
      await route.fulfill({ status: 200, contentType: 'text/html', body: `<script>location.replace(${target})</script>` })
      return
    }
    await route.fulfill({ status: 200, contentType: 'text/html', headers, body })
  })
  return callbacks
}
