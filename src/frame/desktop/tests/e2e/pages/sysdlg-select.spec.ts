import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test, expect, type Frame, type Page } from '@playwright/test'
import { openFromAllApps, routeAppHost, routeAppSdk } from '../fixtures/desktop'
import { closeSelect, putZoneFile, selectGoto, selectRow } from '../fixtures/selectDialog'

// The fixture App is fulfilled by Playwright (no address) and reaches the dev server on 127.0.0.1; see preview-embed.spec.ts.
test.use({ launchOptions: { args: ['--disable-features=LocalNetworkAccessChecks,PrivateNetworkAccessForNavigations,PrivateNetworkAccessRespectPreflightResults'] } })

/**
 * The system file picker (`sysdlg/select`) as a third-party App reaches it: over the App Frame inside a Desktop
 * window (the shell draws the dialog), and framed over the App's own page in a standalone tab. The fixture App
 * uses the SDK's `AppFrameClient.selectContent`, as any App would.
 */
const SHELL = 'http://127.0.0.1:4173'
const fixture = `<!doctype html><meta name="viewport" content="width=device-width, initial-scale=1"><title>Picker fixture</title><textarea id="draft" style="width:300px;height:80px"></textarea><div style="height:3000px"></div>
<script type="module">
  import { AppFrameClient } from '/sdk/app-frame.mjs'
  const client = window.client = new AppFrameClient({ shellOrigin: '${SHELL}', systemOrigin: '${SHELL}' })
  const describe = async item => item.origin !== 'local' ? item
    : item.kind === 'file' ? { ...item, file: { name: item.file.name, size: item.file.size, text: await item.file.text() } }
    : { ...item, files: await Promise.all(item.files.map(async f => ({ relativePath: f.relativePath, text: await f.file.text() }))) }
  window.results = []; window.replies = []
  window.pick = async params => {
    try { const r = await client.selectContent(params); if (r.action === 'selected') r.items = await Promise.all(r.items.map(describe)); window.results.push(r) }
    catch (e) { window.results.push({ error: e.code ?? String(e) }) }
  }
  window.raw = (path, params) => parent.postMessage({ protocol: 'buckyos.app-frame', version: 1, type: 'sysdlg.open', id: crypto.randomUUID(), payload: { path, params } }, '${SHELL}')
  addEventListener('message', e => { if (e.data?.type === 'sysdlg.openResult') window.replies.push(e.data.payload) })
  window.ready = true
</script>`
const ref = (path: string) => ({ kind: 'cyfs-path', path: `cyfs://${path}` })
const pick = (app: Frame, params: unknown) => app.evaluate((p) => { void (window as any).pick(p) }, params)
const results = (app: Frame) => app.evaluate(() => (window as any).results)

async function routeFixture(page: Page) {
  await routeAppHost(page, /http:\/\/(notes|reader)-fixture\.localhost:4173\//, fixture)
  await routeAppSdk(page)
}

async function openInWindow(page: Page, query = '') {
  await page.setViewportSize({ width: 1440, height: 900 })
  await routeFixture(page)
  await page.goto(`/?scenario=normal&contentApps=1${query}`)
  await page.getByTestId('desktop-app-files').click()
  await page.getByTestId('window-files').getByRole('cell', { name: 'Documents', exact: true }).dblclick()
  await page.getByRole('cell', { name: /^Kyoto Trip Plan\.md/ }).first().dblclick()
  const win = page.getByTestId('window-notes-fixture')
  await expect(win).toBeVisible()
  await expect.poll(() => page.frames().some(f => f.url().includes('notes-fixture'))).toBe(true)
  const app = page.frames().find(f => f.url().includes('notes-fixture'))!
  await app.waitForFunction(() => (window as any).ready === true)
  // the handshake has completed once the shell's capabilities are known to the App
  await app.waitForFunction(() => !!(window as any).client.init)
  return { win, app, dialog: win.getByTestId('select-dialog') }
}

test('open: the shell draws the picker over the App window; accept, limit and selection across folders', async ({ page }) => {
  const { win, app, dialog } = await openInWindow(page)
  await pick(app, { mode: 'open', multiple: true, limit: 2, accept: [{ mime: ['text/markdown', 'application/pdf'] }], start: ref('/home/Documents'), title: 'Attach' })
  await expect(dialog).toBeVisible()
  // only this window is covered, and the requester's name is the system's, next to the title the App chose
  await expect(win.getByTestId('window-dialog')).toContainText('Attach')
  await expect(win.getByTestId('window-dialog')).toContainText('Requested by Notebook Fixture')
  await expect(page.getByTestId('window-files').getByTestId('window-dialog')).toHaveCount(0)
  await expect(dialog.getByTestId('select-local')).toHaveCount(0)
  await expect(selectRow(dialog, '2026 Q1 Review.docx')).toHaveAttribute('aria-disabled', 'true')
  await selectRow(dialog, 'Kyoto Trip Plan.md').click()
  // a second request while this one is open is refused, and so is a dialog that is not on the shell's list
  await pick(app, { mode: 'open' })
  await expect.poll(async () => (await results(app)).at(-1)).toEqual({ error: 'busy' })
  await selectGoto(dialog, '/home/Pictures')
  await selectGoto(dialog, '/home/Documents')
  await expect(selectRow(dialog, 'Kyoto Trip Plan.md')).toHaveAttribute('aria-selected', 'true')
  await selectRow(dialog, 'Friend Contract Draft.pdf').click()
  await expect(dialog.getByTestId('select-count')).toContainText('up to 2')
  await dialog.getByTestId('select-confirm').click()
  await expect(dialog).toHaveCount(0)
  await expect.poll(async () => (await results(app)).length).toBe(2)
  const result = (await results(app)).at(-1)
  expect(result.action).toBe('selected')
  expect(result.items.map((i: any) => [i.origin, i.kind, i.source.path, i.hints.name])).toEqual([
    ['zone', 'file', 'cyfs:///home/Documents/Kyoto Trip Plan.md', 'Kyoto Trip Plan.md'],
    ['zone', 'file', 'cyfs:///home/Documents/Friend Contract Draft.pdf', 'Friend Contract Draft.pdf'],
  ])
  expect(result.items[1].hints.mime).toBe('application/pdf')
  expect(JSON.stringify(result)).not.toMatch(/token|https?:/)
})

test('refusals: unknown dialog, invalid parameters, and cancelling is a result', async ({ page }) => {
  const { app, dialog } = await openInWindow(page)
  await app.evaluate(() => (window as any).raw('sysdlg/entity_info', {}))
  // the installer is on the list (PIKG §3.6), but only for a Zone file by its DFS path and the kinds it knows
  await app.evaluate(() => (window as any).raw('sysdlg/app_installer', { zone_path: '/home/../etc/x.pikg' }))
  await app.evaluate(() => (window as any).raw('sysdlg/select', { mode: 'open', limit: 9999 }))
  await app.evaluate(() => (window as any).raw('sysdlg/select', { mode: 'open', surprise: true }))
  await expect.poll(() => app.evaluate(() => (window as any).replies)).toEqual([{ ok: false, code: 'unsupported' }, { ok: false, code: 'invalid_params' }, { ok: false, code: 'invalid_params' }, { ok: false, code: 'invalid_params' }])
  await pick(app, {})
  await expect(dialog).toBeVisible()
  await dialog.press('Escape')
  await expect.poll(async () => (await results(app)).at(-1)).toEqual({ action: 'cancelled' })
  await pick(app, { mode: 'folder' })
  await expect(dialog).toHaveAttribute('data-mode', 'folder')
  await closeSelect(page)
  await expect.poll(async () => (await results(app)).length).toBe(2)
  expect((await results(app)).at(-1)).toEqual({ action: 'cancelled' })
})

test('save: an existing name is asked about and reported as overwrite; folder: only a writable folder', async ({ page }) => {
  const { app, dialog } = await openInWindow(page)
  await pick(app, { mode: 'save', start: ref('/home/Documents'), suggestedName: 'Kyoto Trip Plan.md', multiple: true })
  await expect(dialog.getByTestId('select-name')).toHaveValue('Kyoto Trip Plan.md')
  await dialog.getByTestId('select-confirm').click()
  await expect(dialog.getByTestId('select-conflict')).toContainText('Kyoto Trip Plan.md')
  await dialog.getByTestId('select-replace').click()
  await expect.poll(async () => (await results(app)).at(-1)).toEqual({ action: 'save', parent: ref('/home/Documents'), name: 'Kyoto Trip Plan.md', overwrite: true })
  await pick(app, { mode: 'save', start: ref('/home/Documents/Kyoto Trip Plan.md') })
  // a file as the start opens its folder and offers its name
  await expect(dialog.getByTestId('select-name')).toHaveValue('Kyoto Trip Plan.md')
  await dialog.getByTestId('select-name').fill('bad/name')
  await expect(dialog.getByTestId('select-confirm')).toBeDisabled()
  await dialog.getByTestId('select-name').fill('brand new.md')
  await expect(dialog.getByTestId('select-confirm')).toBeEnabled()
  await dialog.getByTestId('select-name').press('Enter')
  await expect.poll(async () => (await results(app)).at(-1)).toEqual({ action: 'save', parent: ref('/home/Documents'), name: 'brand new.md', overwrite: false })

  await pick(app, { mode: 'folder', writable: true, exclude: [ref('/home/Pictures')] })
  await selectGoto(dialog, '/home')
  await expect(selectRow(dialog, 'Pictures')).toHaveAttribute('aria-disabled', 'true')
  // folders only
  await selectRow(dialog, 'Documents').click()
  await expect(dialog.locator('[data-testid="select-row"][data-kind="file"]')).toHaveCount(0)
  await dialog.getByTestId('select-confirm').click()
  await expect.poll(async () => (await results(app)).length).toBe(3)
  const picked = (await results(app)).at(-1)
  expect(picked).toEqual({ action: 'selected', items: [{ origin: 'zone', kind: 'folder', source: ref('/home/Documents'), hints: { name: 'Documents' } }] })
})

test('folder with a grant: the user is told what the App may read and until when, and can take it back in Settings', async ({ page }) => {
  const { app, dialog } = await openInWindow(page)
  // a grant is for one folder of the Zone
  for (const params of [{ mode: 'open', grant: {} }, { mode: 'folder', allowLocal: true, grant: {} }, { mode: 'folder', grant: { ops: ['write'] } }, { mode: 'folder', grant: { ttl: 400 * 86400 } }]) {
    await pick(app, params)
    await expect.poll(async () => (await results(app)).at(-1)).toEqual({ error: 'invalid_params' })
    await app.evaluate(() => { (window as any).results = [] })
  }
  await pick(app, { mode: 'folder', start: ref('/home/Documents'), confirmLabel: 'Next', grant: { ttl: 7 * 86400 } })
  await expect(dialog.getByTestId('select-grant')).toContainText('Notebook Fixture will be able to read everything in “Documents”, even when you are away, until')
  await expect(dialog.getByTestId('select-confirm')).toHaveText('Allow access')
  await selectGoto(dialog, '/home/Pictures')
  await expect(dialog.getByTestId('select-grant')).toContainText('“Pictures”')
  await dialog.getByTestId('select-confirm').click()
  await expect.poll(async () => (await results(app)).length).toBe(1)
  const { grant, ...picked } = (await results(app))[0]
  expect(picked).toEqual({ action: 'selected', items: [{ origin: 'zone', kind: 'folder', source: ref('/home/Pictures'), hints: { name: 'Pictures' } }] })
  expect(grant).toEqual({ capId: expect.any(String), ops: ['list', 'read'], expiresAt: expect.any(Number) })
  expect(Math.abs(grant.expiresAt - (Date.now() / 1000 + 7 * 86400))).toBeLessThan(120)

  await pick(app, { mode: 'folder', start: ref('/home/Documents'), grant: { ops: ['list'] } })
  await expect(dialog.getByTestId('select-grant')).toContainText('but not open it')
  await closeSelect(page)
  await expect.poll(async () => (await results(app)).at(-1)).toEqual({ action: 'cancelled' })

  await openFromAllApps(page, 'settings')
  const settings = page.getByTestId('window-settings')
  await settings.getByText('File Permissions', { exact: true }).click()
  const given = settings.getByTestId('app-folder-access-notes.fixture.bns.did@owner')
  await expect(given).toContainText('Notebook Fixture')
  await expect(given).toContainText('/home/Pictures')
  await given.getByRole('button', { name: 'End access' }).click()
  await expect(given).toHaveCount(0)
  await expect(settings.getByTestId('settings-app-folder-access')).toContainText('/home/Projects')
})

test('standalone tab: a grant is for the App the page belongs to', async ({ page }) => {
  await routeFixture(page)
  await page.goto('http://notes-fixture.localhost:4173/')
  await page.waitForFunction(() => (window as any).ready === true)
  const app = page.mainFrame()
  // a page of no installed App has nobody to give access to
  await pick(app, { mode: 'folder', grant: {} })
  await expect.poll(async () => (await results(app)).at(-1), { timeout: 20_000 }).toEqual({ error: 'unsupported' })
  await page.route(`${SHELL}/embed/sysdlg/select`, route => route.fulfill({ status: 302, headers: { location: '/embed/sysdlg/select?contentApps=1' } }))
  await pick(app, { mode: 'folder', start: ref('/home/Documents'), grant: {} })
  const picker = page.frameLocator('[data-buckyos-sysdlg] iframe')
  await expect(picker.getByTestId('select-grant')).toContainText('Notebook Fixture will be able to read', { timeout: 20_000 })
  await picker.getByTestId('select-confirm').click()
  await expect.poll(async () => (await results(app)).at(-1)).toMatchObject({ action: 'selected', grant: { ops: ['list', 'read'] } })
})

test('folder and save need a writable folder only when it will be written to', async ({ page }) => {
  const { app, dialog } = await openInWindow(page, '&fbCapabilities=readonly')
  await pick(app, { mode: 'folder', writable: true, start: ref('/home/Documents') })
  await expect(dialog.getByTestId('select-readonly')).toBeVisible()
  await expect(dialog.getByTestId('select-confirm')).toBeDisabled()
  await expect(dialog.getByTestId('select-new-folder')).toHaveCount(0)
  await closeSelect(page)
  await expect.poll(async () => (await results(app)).length).toBe(1)
  await pick(app, { mode: 'save', start: ref('/home/Documents'), suggestedName: 'a.txt' })
  await expect(dialog.getByTestId('select-readonly')).toBeVisible()
  await expect(dialog.getByTestId('select-confirm')).toBeDisabled()
  await closeSelect(page)
  await expect.poll(async () => (await results(app)).length).toBe(2)
  await pick(app, { mode: 'folder', start: ref('/home/Documents') })
  await expect(dialog.getByTestId('select-confirm')).toBeEnabled()
  await dialog.getByTestId('select-confirm').click()
  await expect.poll(async () => (await results(app)).at(-1)?.action).toBe('selected')
})

test('a folder larger than one page keeps loading, and a start that does not exist falls back to Recent (open) or home', async ({ page }) => {
  const { app, dialog } = await openInWindow(page)
  await pick(app, { mode: 'open', start: ref('/home/stress-10k') })
  const rows = dialog.getByTestId('select-row')
  await expect(rows).toHaveCount(200)
  await dialog.getByTestId('select-list').evaluate((el) => el.scrollTo(0, el.scrollHeight))
  await expect.poll(() => rows.count()).toBeGreaterThan(200)
  await closeSelect(page)
  await expect.poll(async () => (await results(app)).length).toBe(1)
  await pick(app, { mode: 'open', start: ref('/home/no/such/place') })
  await expect(dialog.getByTestId('select-crumbs')).toHaveText('Recent')
  await closeSelect(page)
  await expect.poll(async () => (await results(app)).length).toBe(2)
  await pick(app, { mode: 'folder', start: ref('/home/no/such/place') })
  await expect(dialog.getByTestId('select-crumbs').locator('[aria-current="page"]')).toHaveText('home')
})

test('open starts in Recent the first time; images show as thumbnails in a grid; search finds files in any folder', async ({ page }) => {
  const { app, dialog } = await openInWindow(page)
  await pick(app, { mode: 'open', accept: [{ mime: 'image/*' }] })
  await expect(dialog.getByTestId('select-crumbs')).toHaveText('Recent')
  await expect(dialog.getByTestId('select-list')).toHaveAttribute('data-layout', 'grid')
  await selectGoto(dialog, '/home/Pictures/Trips/Kyoto')
  const photo = selectRow(dialog, 'kyoto-temple-0412.jpg')
  await expect(photo.locator('img')).toHaveAttribute('src', /^data:image\/svg\+xml/)
  await expect.poll(() => photo.locator('img').evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth > 0)).toBe(true)
  await photo.click()
  await dialog.getByTestId('select-confirm').click()
  await expect.poll(async () => (await results(app)).at(-1)?.items?.[0]?.source?.path).toBe('cyfs:///home/Pictures/Trips/Kyoto/kyoto-temple-0412.jpg')

  // the folder is remembered: the next pick starts there, as a list for other types
  await pick(app, { mode: 'open', multiple: true })
  await expect(dialog.getByTestId('select-crumbs')).toHaveText(/Kyoto$/)
  await expect(dialog.getByTestId('select-list')).toHaveAttribute('data-layout', 'list')
  await dialog.getByTestId('select-search').fill('contract')
  await expect(dialog.getByTestId('select-search-scope')).toBeVisible()
  await expect(selectRow(dialog, 'Friend Contract Draft.pdf')).toContainText('/home/Documents')
  await selectRow(dialog, 'Friend Contract Draft.pdf').click()
  await dialog.getByTestId('select-search').fill('no such thing at all')
  await expect(dialog.getByTestId('select-empty')).toHaveText('No matching files')
  // Esc in the search box clears the search, not the dialog; the selection made from the results is kept
  await dialog.getByTestId('select-search').press('Escape')
  await expect(dialog.getByTestId('select-search')).toHaveValue('')
  await expect(dialog.getByTestId('select-crumbs')).toHaveText(/Kyoto$/)
  await expect(dialog.getByTestId('select-count')).toContainText('1 selected')
  await dialog.getByTestId('select-confirm').click()
  await expect.poll(async () => (await results(app)).at(-1)?.items?.map((i: any) => i.source.path)).toEqual(['cyfs:///home/Documents/Friend Contract Draft.pdf'])

  // folder mode searches folders only, and a found folder is entered
  await pick(app, { mode: 'folder' })
  await dialog.getByTestId('select-search').fill('trips')
  await expect(dialog.getByTestId('select-row')).toHaveCount(1)
  await selectRow(dialog, 'Trips').click()
  await expect(dialog.getByTestId('select-search')).toHaveValue('')
  await expect(dialog.getByTestId('select-crumbs').locator('[aria-current="page"]')).toHaveText('Trips')
})

test('Recent keeps its own order: the file saved last comes first', async ({ page }) => {
  const { app, dialog } = await openInWindow(page)
  await putZoneFile(page, '/home/Downloads/zz-just-saved.txt', Buffer.from('new'), 'text/plain')
  await pick(app, { mode: 'open' })
  await expect(dialog.getByTestId('select-crumbs')).toHaveText('Recent')
  await expect(dialog.getByTestId('select-row').first()).toHaveAttribute('data-name', 'zz-just-saved.txt')
})

test('this device: files and a folder reach the App as File objects; refused picks stay in the dialog', async ({ page }) => {
  const { app, dialog } = await openInWindow(page)
  const dir = mkdtempSync(join(tmpdir(), 'sysdlg-'))
  const folder = join(dir, 'album')
  mkdirSync(join(folder, 'inner'), { recursive: true })
  for (const [name, text] of [['a.txt', 'alpha'], ['b.txt', 'beta'], ['c.md', 'gamma']]) writeFileSync(join(dir, name), text)
  writeFileSync(join(folder, 'one.txt'), 'one'); writeFileSync(join(folder, 'inner', 'two.txt'), 'two')

  await pick(app, { mode: 'open', multiple: true, limit: 2, accept: [{ ext: ['.txt'] }], allowLocal: true, start: ref('/home/Documents') })
  await expect(dialog.getByTestId('select-local')).toBeVisible()
  await selectRow(dialog, 'Kyoto Trip Plan.md').click({ force: true })
  const input = page.getByTestId('select-local-input')
  await expect(input).toHaveAttribute('accept', '.txt')
  await input.setInputFiles([join(dir, 'a.txt'), join(dir, 'c.md')])
  await expect(dialog.getByTestId('select-notice')).toContainText('c.md')
  await input.setInputFiles([join(dir, 'a.txt'), join(dir, 'b.txt'), join(dir, 'c.md')])
  await expect(dialog.getByTestId('select-notice')).toContainText('up to 2')
  expect(await results(app)).toEqual([])
  await input.setInputFiles([join(dir, 'a.txt'), join(dir, 'b.txt')])
  await expect(dialog).toHaveCount(0)
  await expect.poll(async () => (await results(app)).length).toBe(1)
  const files = (await results(app)).at(-1)
  expect(files.items.map((i: any) => [i.origin, i.kind, i.file.name, i.file.size, i.file.text, i.hints.name])).toEqual([
    ['local', 'file', 'a.txt', 5, 'alpha', 'a.txt'], ['local', 'file', 'b.txt', 4, 'beta', 'b.txt'],
  ])

  await pick(app, { mode: 'folder', allowLocal: true })
  await page.getByTestId('select-local-input').setInputFiles(folder)
  await expect(dialog).toHaveCount(0)
  await expect.poll(async () => (await results(app)).length).toBe(2)
  const picked = (await results(app)).at(-1)
  expect(picked.items).toHaveLength(1)
  expect(picked.items[0]).toMatchObject({ origin: 'local', kind: 'folder', name: 'album' })
  expect(picked.items[0].files.map((f: any) => [f.relativePath, f.text]).sort()).toEqual([['album/inner/two.txt', 'two'], ['album/one.txt', 'one']])
  // a folder that must be written to cannot come from this device
  await pick(app, { mode: 'folder', writable: true, allowLocal: true })
  await expect(dialog).toBeVisible()
  await expect(dialog.getByTestId('select-local')).toHaveCount(0)
})

test('standalone tab: the picker page is framed over the App and the page is restored afterwards', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await routeFixture(page)
  await page.goto('http://notes-fixture.localhost:4173/')
  await page.waitForFunction(() => (window as any).ready === true)
  const app = page.mainFrame()
  const draft = page.locator('#draft')
  await draft.fill('unsent draft')
  await page.evaluate(() => window.scrollTo(0, 400))
  const before = await page.evaluate(() => ({ style: document.body.style.cssText, html: document.documentElement.style.cssText, inert: [...document.body.children].some(el => (el as HTMLElement).inert) }))
  await draft.focus()

  await pick(app, { mode: 'open', start: ref('/home/Documents') })
  const layer = page.locator('[data-buckyos-sysdlg]')
  const picker = page.frameLocator('[data-buckyos-sysdlg] iframe')
  await expect(picker.getByTestId('select-dialog')).toBeVisible({ timeout: 20_000 })
  await expect(picker.getByTestId('select-embed')).toContainText('Requested by notes-fixture.localhost:4173')
  await pick(app, { mode: 'open' })
  await expect.poll(async () => (await results(app)).at(-1)).toEqual({ error: 'busy' })
  await picker.locator('[data-testid="select-row"][data-name="Kyoto Trip Plan.md"]').dblclick()
  await expect(layer).toHaveCount(0)
  await expect.poll(async () => (await results(app)).length).toBe(2)
  expect((await results(app)).at(-1)).toMatchObject({ action: 'selected', items: [{ origin: 'zone', kind: 'file', source: ref('/home/Documents/Kyoto Trip Plan.md') }] })
  await expect(draft).toHaveValue('unsent draft')
  await expect(draft).toBeFocused()
  expect(await page.evaluate(() => window.scrollY)).toBe(400)
  expect(await page.evaluate(() => ({ style: document.body.style.cssText, html: document.documentElement.style.cssText, inert: [...document.body.children].some(el => (el as HTMLElement).inert) }))).toEqual(before)
  expect(await page.evaluate(() => document.querySelectorAll('iframe').length)).toBe(0)

  // cancelling, and a local file through the system page's own input
  await pick(app, { mode: 'save', suggestedName: 'x.txt' })
  await picker.getByTestId('select-close').click()
  await expect.poll(async () => (await results(app)).at(-1)).toEqual({ action: 'cancelled' })
  const dir = mkdtempSync(join(tmpdir(), 'sysdlg-'))
  writeFileSync(join(dir, 'local.txt'), 'from this device')
  await pick(app, { mode: 'open', allowLocal: true })
  await picker.getByTestId('select-local-input').setInputFiles(join(dir, 'local.txt'))
  await expect(layer).toHaveCount(0)
  await expect.poll(async () => (await results(app)).length).toBe(4)
  expect((await results(app)).at(-1).items[0]).toMatchObject({ origin: 'local', kind: 'file', file: { name: 'local.txt', text: 'from this device' } })
  // parameters outside the contract are refused by the system page
  await pick(app, { mode: 'open', limit: 100000 })
  await expect.poll(async () => (await results(app)).at(-1)).toEqual({ error: 'invalid_params' })
  await expect(layer).toHaveCount(0)
})

test('standalone tab: a picker page that never answers offers Retry and Cancel', async ({ page }) => {
  await routeFixture(page)
  await page.route(`${SHELL}/embed/sysdlg/select`, route => route.fulfill({ contentType: 'text/html', body: '<!doctype html><title>silent</title>' }))
  await page.goto('http://notes-fixture.localhost:4173/')
  await page.waitForFunction(() => (window as any).ready === true)
  await pick(page.mainFrame(), { mode: 'open' })
  const layer = page.locator('[data-buckyos-sysdlg]')
  await expect(layer.getByRole('alert')).toContainText('Unable to load the file picker', { timeout: 15_000 })
  await expect(layer.getByRole('button', { name: 'Retry' })).toBeVisible()
  await layer.getByRole('button', { name: 'Cancel' }).click()
  await expect(layer).toHaveCount(0)
  await expect.poll(async () => (await results(page.mainFrame())).at(-1)).toEqual({ error: 'load_failed' })
})

test('the picker page refuses to work for a page outside the Zone', async ({ page }) => {
  await page.route('http://outside.example/', route => route.fulfill({ contentType: 'text/html', body: `<iframe id="embed" src="${SHELL}/embed/sysdlg/select#bse=x&po=${encodeURIComponent('http://outside.example')}"></iframe>` }))
  await page.goto('http://outside.example/')
  await expect(page.frameLocator('#embed').getByRole('alert')).toBeVisible({ timeout: 15_000 })
  await expect(page.frameLocator('#embed').getByTestId('select-dialog')).toHaveCount(0)
})

test.describe('phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

  test('the picker is a compact sheet: photos as a thumbnail grid, search, and the confirm button in view', async ({ page }) => {
    await routeFixture(page)
    await page.goto('http://notes-fixture.localhost:4173/')
    await page.waitForFunction(() => (window as any).ready === true)
    const app = page.mainFrame()
    await pick(app, { mode: 'open', multiple: true, accept: [{ mime: ['image/*', 'video/*'] }], allowLocal: true })
    const picker = page.frameLocator('[data-buckyos-sysdlg] iframe')
    const dialog = picker.getByTestId('select-dialog')
    await expect(dialog).toBeVisible({ timeout: 20_000 })
    await expect(dialog.getByTestId('select-crumbs')).toHaveText('Recent')
    expect(await dialog.getByTestId('select-locations').evaluate((el) => el.tagName)).toBe('SELECT')
    await selectGoto(dialog, '/home/Pictures/Trips/Kyoto', true)
    await expect(dialog.getByTestId('select-list')).toHaveAttribute('data-layout', 'grid')
    await selectRow(dialog, 'kyoto-temple-0412.jpg').tap()
    await dialog.getByTestId('select-search').fill('group')
    await selectRow(dialog, 'team-offsite-group.jpg').tap()
    await expect(dialog.getByTestId('select-count')).toContainText('2 selected')
    await page.screenshot({ path: test.info().outputPath('phone-picker.png') })
    await expect(dialog.getByTestId('select-confirm')).toBeInViewport()
    await dialog.getByTestId('select-confirm').tap()
    await expect.poll(async () => (await results(app)).at(-1)?.items?.map((i: any) => i.source.path)).toEqual([
      'cyfs:///home/Pictures/Trips/Kyoto/kyoto-temple-0412.jpg', 'cyfs:///home/Pictures/Work/team-offsite-group.jpg',
    ])
  })
})
