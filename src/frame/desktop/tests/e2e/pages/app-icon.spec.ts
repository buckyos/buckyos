import { resolve } from 'node:path'
import { expect, test, type Page, type Route } from '@playwright/test'

const icon = '/icon.png'
const png = { path: resolve(import.meta.dirname, '../../../public/icon-192.png') }

test.beforeEach(async ({ page }) => {
  await page.route('**/src/main.tsx*', route => route.fulfill({ contentType: 'text/javascript', body: '' }))
  await page.clock.install()
  await page.goto('/')
  await page.clock.pauseAt(Date.now() + 60_000)
})

function draw(page: Page, url: string | null = icon, key = 'third-party', copies = 1) {
  return page.evaluate(async ({ url, key, copies }) => {
    const path = '/tests/e2e/fixtures/app-icon.ts'
    const { renderIcon } = await import(path)
    renderIcon(url, key, copies)
  }, { url, key, copies })
}

async function requests(page: Page, handle: (route: Route, attempt: number) => Promise<void>) {
  let count = 0
  await page.route('**/icon.png', route => handle(route, ++count))
  return () => count
}

async function timeoutOnce(page: Page) {
  const count = await requests(page, (route, n) => n === 1 ? route.abort('timedout') : route.fulfill(png))
  await draw(page)
  await expect(page.locator('#root svg')).toBeVisible()
  return count
}

async function holdRetry(page: Page) {
  let pending!: Route
  const count = await requests(page, async (route, n) => {
    if (n === 1) return route.abort('timedout')
    pending = route
  })
  return { count, complete: () => pending.fulfill(png) }
}

function recover(page: Page) {
  return page.evaluate(() => {
    window.dispatchEvent(new Event('online'))
    window.dispatchEvent(new Event('focus'))
    document.dispatchEvent(new Event('visibilitychange'))
  })
}

async function loaded(page: Page, url = icon) {
  const image = page.locator('#root img:visible')
  await expect(image).toHaveAttribute('src', url)
  await expect(image).toHaveJSProperty('naturalWidth', 192)
}

test('a timed-out app icon recovers in place without a refresh', async ({ page }) => {
  const count = await timeoutOnce(page)
  await draw(page)
  await page.clock.fastForward(1_999)
  expect(count()).toBe(1)
  await page.clock.fastForward(1)
  await loaded(page)
  await page.clock.fastForward(60_000)
  expect(count()).toBe(2)
})

test('a persistent 404 stops after three retries, even across re-renders', async ({ page }) => {
  const count = await requests(page, route => route.fulfill({ status: 404 }))
  await draw(page)
  await expect(page.locator('#root svg')).toBeVisible()
  for (const [index, delay] of [2_000, 8_000, 30_000].entries()) {
    await draw(page)
    await page.clock.fastForward(delay - 1)
    expect(count()).toBe(index + 1)
    await page.clock.fastForward(1)
    await expect.poll(count).toBe(index + 2)
    await expect(page.locator('#root img')).toHaveCount(0)
  }
  await page.clock.fastForward(600_000)
  await expect(page.locator('#root svg')).toBeVisible()
  expect(count()).toBe(4)
  await recover(page)
  await expect.poll(count).toBe(5)
  await expect(page.locator('#root img')).toHaveCount(0)
  await recover(page)
  await page.clock.fastForward(60_000)
  expect(count()).toBe(5)
})

test('two instances of the same URL share a retry even if they failed at different times', async ({ page }) => {
  const count = await requests(page, (route, n) => n <= 2 ? route.abort('timedout') : route.fulfill(png))
  await draw(page)
  await expect(page.locator('#root svg')).toBeVisible()
  await page.clock.fastForward(1_000)
  await draw(page, icon, 'third-party', 2)
  await expect(page.locator('#root svg')).toHaveCount(2)
  expect(count()).toBe(2)
  await page.clock.fastForward(1_000)
  await expect(page.locator('#root img:visible')).toHaveCount(2)
  await page.clock.fastForward(60_000)
  expect(count()).toBe(3)
})

test('recovery events share one retry and keep the secondary icon visible until success', async ({ page }) => {
  const { count, complete } = await holdRetry(page)
  await draw(page, icon, 'aiworkspace')
  const secondary = page.locator('#root img[src="/aiworkspace/icon.svg"]')
  await expect(secondary).toBeVisible()
  await recover(page)
  await expect.poll(count).toBe(2)
  await expect(secondary).toBeVisible()
  await complete()
  await loaded(page)
  await expect(secondary).toBeHidden()
  await page.clock.fastForward(60_000)
  expect(count()).toBe(2)
})

test('retries pause while offline and resume once on reconnect', async ({ page, context }) => {
  const count = await timeoutOnce(page)
  await context.setOffline(true)
  await page.clock.fastForward(60_000)
  await expect(page.locator('#root img')).toHaveCount(0)
  expect(count()).toBe(1)
  await context.setOffline(false)
  await loaded(page)
  expect(count()).toBe(2)
})

test('switching URLs cancels pending retries and returning to the first URL tries it afresh', async ({ page }) => {
  const count = await timeoutOnce(page)
  await draw(page, '/icon-192.png')
  await loaded(page, '/icon-192.png')
  await page.clock.fastForward(60_000)
  expect(count()).toBe(1)
  await draw(page)
  await loaded(page)
  expect(count()).toBe(2)
})

test('unmounting cancels the timer and recovery listeners', async ({ page }) => {
  const count = await timeoutOnce(page)
  await draw(page, null)
  await recover(page)
  await page.clock.fastForward(60_000)
  await expect(page.locator('#root')).toBeEmpty()
  expect(count()).toBe(1)
})

test('a late retry cannot replace the new icon', async ({ page }) => {
  const { count, complete } = await holdRetry(page)
  await draw(page)
  await expect(page.locator('#root svg')).toBeVisible()
  await page.clock.fastForward(2_000)
  await expect.poll(count).toBe(2)
  await draw(page, '/icon-192.png')
  await loaded(page, '/icon-192.png')
  await complete()
  await page.clock.fastForward(60_000)
  await loaded(page, '/icon-192.png')
  expect(count()).toBe(2)
})
