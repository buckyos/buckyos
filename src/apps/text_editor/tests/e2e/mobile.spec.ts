import { test, expect, type Page } from '@playwright/test'
import type { HeaderState } from 'buckyos/app-frame'
// A phone host (`formFactor: 'mobile'`, `header.v2`) draws the only title row: the editor gives it the file, its folder,
// the open files and its actions, and leaves its own tab strip and menu button out.
const header = (page: Page) => page.evaluate(() => (window as unknown as { host: { header: HeaderState } }).host.header)
const send = (page: Page, event: { kind: string; id?: string }) => page.evaluate(event => (window as unknown as { host: { headerEvent(e: unknown): void } }).host.headerEvent(event), event)
// Opened through the editor rather than a launch request: a launch that arrives while the editor starts can be opened twice.
async function openDemo(page: Page) {
  const frame = page.frames().find(f => f.url().includes('#bfp='))!
  await frame.waitForFunction(() => (window as unknown as { editorWorkspace?: unknown }).editorWorkspace)
  await frame.evaluate(() => (window as unknown as { editorWorkspace: { open(request: unknown): Promise<void> } }).editorWorkspace.open({ requestId: crypto.randomUUID(), source: { kind: 'cyfs-path', path: 'cyfs:///home/test-user/notes/demo.md' } }))
}
test.beforeEach(async ({ request }) => { await request.post('http://127.0.0.1:3260/test/reset') })
test('a phone host draws the title row: file, folder, tabs and actions move there, the status footer stays', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 })
  await page.goto('/tests/harness/mobile-shell.html?launch=none')
  const app = page.frameLocator('#app')
  await expect(app.locator('.welcome-actions')).toBeVisible()
  await openDemo(page)
  await expect(app.locator('.cm-content')).toContainText('Hello')
  await expect(app.locator('.tabbar')).toHaveCount(0)
  await expect(app.getByRole('button', { name: 'Actions', exact: true })).toHaveCount(0)
  await expect(app.locator('footer')).toBeVisible()
  await expect(app.locator('aside')).toHaveCount(0)
  await expect.poll(async () => (await header(page)).title).toBe('demo.md')
  const first = await header(page)
  expect(first.subtitle).toBe('/home/test-user/notes')
  expect(first.list).toEqual({})
  expect(first.menu?.map(item => item.id)).toEqual(expect.arrayContaining(['new', 'open', 'save', 'saveAs', 'close', 'settings', 'discuss']))
  expect(first.second_row).toEqual({ kind: 'tabs', items: [{ id: expect.any(String), label: 'demo.md', active: true }] })
  const demo = first.second_row?.kind === 'tabs' ? first.second_row.items[0].id : ''
  // The page reports its scroller to the host.
  await expect.poll(() => page.evaluate(() => (window as unknown as { scrolls: unknown[] }).scrolls.length)).toBeGreaterThan(0)
  // "New file" in the header's menu opens a tab; the title row follows the active file.
  await send(page, { kind: 'menu', id: 'new' })
  await expect.poll(async () => (await header(page)).title).toBe('untitled.txt')
  const two = await header(page)
  expect(two.subtitle ?? null).toBeNull()
  expect(two.second_row?.kind === 'tabs' && two.second_row.items.map(item => [item.label, item.active === true])).toEqual([['demo.md', false], ['untitled.txt', true]])
  // A tab of the second row switches back.
  await send(page, { kind: 'item', id: demo })
  await expect.poll(async () => (await header(page)).title).toBe('demo.md')
  await expect(app.locator('.cm-content')).toContainText('Hello')
  // An edit marks the tab.
  await app.locator('.cm-content').click()
  await page.keyboard.insertText('x')
  await expect.poll(async () => { const h = await header(page); return h.second_row?.kind === 'tabs' && h.second_row.items[0].label }).toBe('demo.md ●')
  // The list button opens the sidebar as a drawer; Back closes it first.
  await send(page, { kind: 'list' })
  await expect(app.locator('aside.sidebar')).toBeVisible()
  await expect.poll(async () => (await header(page)).list).toEqual({ active: true })
  expect(await page.evaluate(() => (window as unknown as { host: { back(): Promise<boolean> } }).host.back())).toBe(true)
  await expect(app.locator('aside')).toHaveCount(0)
  // A menu item runs the same action as the desktop ☰ menu.
  await send(page, { kind: 'menu', id: 'settings' })
  await expect(app.getByRole('dialog', { name: 'Settings' })).toBeVisible()
})
test('a phone host with nothing open: the App name is the title, no second row', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 })
  await page.goto('/tests/harness/mobile-shell.html?launch=none')
  const app = page.frameLocator('#app')
  await expect(app.locator('.welcome-actions')).toBeVisible()
  await expect(app.locator('.tabbar')).toHaveCount(0)
  await expect.poll(async () => (await header(page)).title).toBe('Text Editor')
  const h = await header(page)
  expect(h.second_row ?? null).toBeNull()
  expect(h.subtitle ?? null).toBeNull()
  // What a host covers of the page (an immersive header, a floating bottom bar) is left free above and below.
  await page.evaluate(() => (window as unknown as { host: { setInsets(i: { top: number; bottom: number }): void } }).host.setInsets({ top: 40, bottom: 30 }))
  const frame = (await page.locator('#app').boundingBox())!
  await expect.poll(async () => (await app.locator('.workspace').boundingBox())!.y - frame.y).toBe(40)
  const footer = (await app.locator('footer').boundingBox())!
  expect(footer.height).toBe(59)
  expect(footer.y + footer.height).toBeCloseTo(frame.y + frame.height, 0)
})
