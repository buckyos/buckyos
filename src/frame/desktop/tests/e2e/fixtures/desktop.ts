import { expect, type BrowserContext, type Locator, type Page } from '@playwright/test'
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

/** The taskbar's pinned apps before the first page load (instead of the defaults). */
export async function pinTaskbarApps(page: Page, appIds: string[]) {
  await page.addInitScript((ids) => {
    if (window.localStorage.getItem('buckyos.desktop.taskbar-apps.v2') === null) {
      window.localStorage.setItem('buckyos.desktop.taskbar-apps.v2', JSON.stringify(ids))
    }
  }, appIds)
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
