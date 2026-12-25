/* The Desktop's service worker across upgrades (#946): the real template over builds of a few files, served as the
 * control panel serves the Desktop. Every test has its own server, hence its own origin, caches and worker. */
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { createServer, type IncomingHttpHeaders, type Server } from 'node:http'
import type { AddressInfo } from 'node:net'
import { expect, test as base, type Page } from '@playwright/test'

const TEMPLATE = readFileSync(new URL('../../../src/service-worker/sw.template.js', import.meta.url), 'utf8')
const SHARED = '/assets/shared.js'

function build(name: string): Map<string, string> {
  const files = new Map([
    ['/index.html', `<!doctype html><title>${name}</title><body data-build="${name}"><script type="module" src="/assets/main-${name}.js"></script>`],
    [`/assets/main-${name}.js`, `navigator.serviceWorker.register('/sw.js'); window.openPanel = () => import('/assets/panel-${name}.js').then((m) => m.panel, () => 'failed')`],
    [`/assets/panel-${name}.js`, `export const panel = 'panel ${name}'`],
    [SHARED, 'export {}'],
  ])
  const list = [...files.keys()].map((path) => path.slice(1))
  return files.set('/sw.js', TEMPLATE.replace('__SW_VERSION__', name).replace('__SW_PRECACHE__', JSON.stringify(list)))
}

class Site {
  files = build('A')
  broken: string | null = null
  readonly requests: { path: string; headers: IncomingHttpHeaders }[] = []
  readonly server: Server = createServer((request, response) => {
    const { pathname } = new URL(request.url!, 'http://site')
    this.requests.push({ path: pathname, headers: request.headers })
    if (pathname === this.broken) { response.writeHead(500).end(); return }
    if (pathname === '/workspace/moved') { response.writeHead(307, { location: '/workspace/here' }).end(); return }
    const file = this.files.get(pathname)
    if (file === undefined && pathname.startsWith('/assets/')) { response.writeHead(404).end(); return }
    const html = file === undefined || pathname.endsWith('.html')
    const body = file ?? this.files.get('/index.html')!
    const etag = `"${createHash('sha256').update(body).digest('hex')}"`
    const headers = { 'content-type': html ? 'text/html' : 'text/javascript', etag, 'cache-control': 'no-cache' }
    if (request.headers['if-none-match'] === etag) response.writeHead(304, headers).end()
    else response.writeHead(200, headers).end(body)
  })
  get origin() { return `http://127.0.0.1:${(this.server.address() as AddressInfo).port}` }
  asked(path: string) { return this.requests.some((request) => request.path === path) }
  close() {
    this.server.closeAllConnections()
    return new Promise<void>((resolve) => { this.server.close(() => resolve()) })
  }
}

const test = base.extend<{ site: Site }>({
  site: async ({}, use) => {
    const site = new Site()
    await new Promise<void>((resolve) => { site.server.listen(0, '127.0.0.1', resolve) })
    await use(site)
    await site.close()
  },
})

const openPanel = (page: Page) => page.evaluate(() => (window as unknown as { openPanel: () => Promise<string> }).openPanel())
const buildOf = (page: Page) => page.locator('body').getAttribute('data-build')
/** Each build's cache with the files in it. */
const cached = (page: Page) => page.evaluate(async () => {
  const out: Record<string, string[]> = {}
  for (const name of await caches.keys()) out[name.replace('buckyos-desktop-', '')] = (await (await caches.open(name)).keys()).map((entry) => new URL(entry.url).pathname).sort()
  return out
})
const builds = async (page: Page) => Object.keys(await cached(page))
const waiting = (page: Page) => page.evaluate(async () => Boolean((await navigator.serviceWorker.getRegistration())?.waiting))
const update = (page: Page) => page.evaluate(async () => { await (await navigator.serviceWorker.getRegistration())!.update().catch(() => undefined) })

async function openControlled(page: Page, site: Site) {
  await page.goto(`${site.origin}/`)
  await page.waitForFunction(() => navigator.serviceWorker.controller !== null)
}

/** Reload past the cache: no worker controls the page, so a new one does not wait for it. */
async function hardReload(page: Page) {
  const cdp = await page.context().newCDPSession(page)
  const loaded = page.waitForEvent('load')
  await cdp.send('Page.reload', { ignoreCache: true })
  await loaded
  expect(await page.evaluate(() => navigator.serviceWorker.controller)).toBeNull()
}

test('a page of the previous build opens its panels after the new worker took it over', async ({ page, site }) => {
  await openControlled(page, site)
  await hardReload(page)
  site.files = build('B')
  await update(page)
  await expect.poll(() => cached(page)).toEqual({
    A: ['/assets/main-A.js', '/assets/panel-A.js'],
    B: ['/assets/main-B.js', '/assets/panel-B.js', SHARED, '/index.html'].sort(),
  })
  await page.waitForFunction(() => navigator.serviceWorker.controller !== null)
  site.requests.length = 0
  expect(await buildOf(page)).toBe('A')
  expect(await openPanel(page)).toBe('panel A')
  expect(site.asked('/assets/panel-A.js')).toBe(false)

  await page.reload()
  expect(await buildOf(page)).toBe('B')
  await hardReload(page)
  site.files = build('C')
  await update(page)
  await expect.poll(() => builds(page)).toEqual(['B', 'C'])
})

test('going back to the Desktop after an upgrade shows the new build', async ({ page, context, site }) => {
  await openControlled(page, site)
  await page.goto('about:blank')
  site.files = build('B')
  const other = await context.newPage()
  await other.goto(`${site.origin}/messagehub`)
  await expect.poll(() => waiting(other)).toBe(true)
  await other.close()
  site.requests.length = 0
  await page.goBack()
  await expect(page.locator('body')).toHaveAttribute('data-build', 'B')
  expect(await openPanel(page)).toBe('panel B')
  expect(site.requests.find((request) => request.path === '/')?.headers.accept).toContain('text/html')
})

test('a build that did not install completely does not displace the previous one', async ({ page, site }) => {
  await openControlled(page, site)
  await hardReload(page)
  site.files = build('B')
  site.broken = '/assets/panel-B.js'
  await update(page)
  await expect.poll(() => site.asked('/assets/panel-B.js')).toBe(true)
  await expect.poll(() => builds(page)).toEqual(['A'])
  site.files = build('C')
  await update(page)
  await expect.poll(() => builds(page)).toEqual(['A', 'C'])
  await page.waitForFunction(() => navigator.serviceWorker.controller !== null)
  expect(await openPanel(page)).toBe('panel A')
})

test('redirects are followed, and the cached entry opens when the server is gone', async ({ page, site }) => {
  await openControlled(page, site)
  await page.goto(`${site.origin}/workspace/moved`)
  await expect(page).toHaveURL(`${site.origin}/workspace/here`)
  const address = `${site.origin}/workspace/ws_1`
  await site.close()
  await page.goto(address)
  expect(await buildOf(page)).toBe('A')
  expect(await openPanel(page)).toBe('panel A')
})

test('a page the worker controls opens the new build at the next visit', async ({ page, site }) => {
  await openControlled(page, site)
  site.files = build('B')
  site.requests.length = 0
  await page.goto(`${site.origin}/workspace/ws_1`)
  expect(await buildOf(page)).toBe('B')
  expect(await openPanel(page)).toBe('panel B')
  expect(site.requests[0].headers.accept).toContain('text/html')
})
