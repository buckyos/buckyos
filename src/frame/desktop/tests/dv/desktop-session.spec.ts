import { createHash, randomBytes } from 'node:crypto'
import { existsSync, readFileSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { expect, request as playwrightRequest, test, type APIRequestContext, type Browser, type BrowserContext, type Page } from '@playwright/test'
import { DEVICES, deviceState, openFromAllApps, savedCells } from '../e2e/fixtures/desktop'
import { pickLocal } from '../e2e/fixtures/selectDialog'

type Json = Record<string, unknown>
type DeviceType = 'phone' | 'pad' | 'pc'
type StateKey = 'layout' | 'taskbar' | 'appearance'
type Held = { exists: boolean; value: Json | null; revision: string }
type Reply = { status: number; ok?: boolean; data?: Json; error?: string }
type Arranged = { id: string; type: string; page: number; x?: number; y?: number; w?: number; h?: number }

const zone = process.env.BUCKYOS_TEST_ZONE_HOST || 'test.buckyos.io'
const origin = `https://${zone}`
const admin = process.env.BUCKYOS_TEST_ADMIN_USER || 'devtest'
const adminPassword = process.env.BUCKYOS_TEST_ADMIN_PASSWORD || 'bucky2025'
const oldWeb = process.env.BUCKYOS_DV_OLD_WEB_DIR || ''
const ownerApp = process.env.BUCKYOS_TEST_LAUNCH_HOST || 'text-editor'

const userId = `dvdesk${randomBytes(6).toString('hex')}`
const userPassword = `Dv-${randomBytes(12).toString('hex')}!`

let api: APIRequestContext
let userToken = { value: '', at: 0 }
const opened: BrowserContext[] = []

function hashPassword(user: string, password: string, nonce?: number) {
  const stored = createHash('sha256').update(`${password}${user}.buckyos`, 'utf8').digest('base64')
  return nonce === undefined ? stored : createHash('sha256').update(`${stored}${nonce}`, 'utf8').digest('base64')
}

async function rpc(service: string, method: string, params: Json, token?: string): Promise<Json> {
  const seq = Date.now()
  const response = await api.post(`${origin}/kapi/${service}`, { data: { method, params, sys: token ? [seq, token] : [seq] } })
  const body = await response.json() as { result?: Json; error?: string }
  if (!response.ok() || body.error || !body.result) throw new Error(`${method}: HTTP ${response.status()} ${body.error ?? ''}`)
  return body.result
}

async function apiLogin(user: string, password: string): Promise<string> {
  const nonce = Date.now()
  const result = await rpc('control-panel', 'auth.login', {
    username: user, password: hashPassword(user, password, nonce), appid: 'control-panel', target: { kind: 'system', service_id: 'control-panel' }, login_nonce: nonce,
  })
  return String(result.session_token)
}

async function sudo(): Promise<string> {
  const nonce = Date.now() + 1
  const result = await rpc('verify-hub', 'sudo_by_password', {
    username: admin, password: hashPassword(admin, adminPassword, nonce), target: { kind: 'system', service_id: 'control-panel' }, aud: 'system-config', login_nonce: nonce,
  })
  return String(result.session_token)
}

async function token(): Promise<string> {
  if (!userToken.value || Date.now() - userToken.at > 240_000) userToken = { value: await apiLogin(userId, userPassword), at: Date.now() }
  return userToken.value
}

async function desktopApi(body: Json, as?: string): Promise<Reply> {
  const response = await api.post(`${origin}/api/desktop`, { headers: { 'X-Auth': as ?? await token() }, data: body })
  const payload = await response.json().catch(() => ({})) as Omit<Reply, 'status'>
  return { status: response.status(), ...payload }
}

async function held(type: DeviceType | 'default', key: StateKey, as?: string): Promise<Held> {
  const reply = await desktopApi({ action: 'state.get', session_id: type, state_key: key }, as)
  expect(reply.status, `state.get ${type}/${key}`).toBe(200)
  return reply.data as unknown as Held
}

const heldValue = async <T = Json>(type: DeviceType | 'default', key: StateKey) => (await held(type, key)).value as T | null

async function anotherDeviceSaves(type: DeviceType, key: StateKey, value: Json) {
  const reply = await desktopApi({ action: 'state.set', session_id: type, state_key: key, value })
  expect(reply.status, `state.set ${type}/${key}`).toBe(200)
}

async function forgetDesktops() {
  for (const type of ['phone', 'pad', 'pc'] as const) {
    const reply = await desktopApi({ action: 'session.delete', session_id: type })
    expect(reply.status, `session.delete ${type}`).toBe(200)
  }
}

async function folderNames(as?: string): Promise<Record<string, string>> {
  const reply = await desktopApi({ action: 'items.list' }, as)
  expect(reply.status).toBe(200)
  const items = (reply.data?.items ?? []) as Array<{ name: string; text?: string }>
  return Object.fromEntries(items.flatMap((item) => {
    if (!item.name.endsWith('.lnk')) return []
    try { return [[String((JSON.parse(item.text ?? '{}') as { app?: string }).app), item.name]] } catch { return [] }
  }))
}

async function signIn(page: Page, user = userId, password = userPassword) {
  await page.goto(`${origin}/`)
  await page.getByLabel('Username', { exact: true }).fill(user)
  await page.getByLabel('Password', { exact: true }).fill(password)
  await page.getByRole('button', { name: 'Sign In', exact: true }).click()
  await expect(page.getByTestId('desktop-taskbar').or(page.getByTestId('mobile-taskbar'))).toBeAttached({ timeout: 30_000 })
  await expect(page.locator('[data-testid^="desktop-app-"]').first()).toBeVisible({ timeout: 30_000 })
}

type Device = keyof typeof DEVICES
const writesOf = new WeakMap<Page, string[]>()

async function device(browser: Browser, kind: Device, options: { serviceWorkers?: 'allow' | 'block'; user?: [string, string]; signedOut?: boolean } = {}): Promise<Page> {
  const spec = DEVICES[kind]
  const context = await browser.newContext({ ...spec, ignoreHTTPSErrors: true, locale: 'en-US', serviceWorkers: options.serviceWorkers ?? 'allow' })
  opened.push(context)
  await context.addInitScript((fingers) => {
    if (fingers) Object.defineProperty(Navigator.prototype, 'maxTouchPoints', { get: () => fingers })
  }, 'hasTouch' in spec ? 5 : 0)
  const page = await context.newPage()
  watch(page)
  if (!options.signedOut) await signIn(page, ...(options.user ?? []))
  return page
}

function watch(page: Page) {
  const seen: string[] = []
  writesOf.set(page, seen)
  page.on('request', (request) => {
    if (request.method() !== 'POST' || !request.url().endsWith('/api/desktop')) return
    try {
      const body = JSON.parse(request.postData() ?? '{}') as { action?: string; session_id?: string; state_key?: string }
      if (body.action === 'state.set' || body.action === 'state.delete') seen.push(`${body.session_id}/${body.state_key}`)
    } catch { /* not JSON */ }
  })
}

const writes = (page: Page, type: DeviceType, key: StateKey) => (writesOf.get(page) ?? []).filter((entry) => entry === `${type}/${key}`).length
const deviceType = (page: Page) => page.getByTestId('desktop-workspace').getAttribute('data-device-type')
const syncState = (page: Page) => page.getByTestId('settings-desktop-sync')
const tile = (app: string) => `desktop-app-${app}`

async function center(page: Page, testId: string) {
  const box = await page.getByTestId(testId).boundingBox()
  if (!box) throw new Error(`${testId} is not shown`)
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 }
}

async function places(page: Page): Promise<Record<string, { x: number; y: number }>> {
  return page.locator('[data-testid^="desktop-app-"]').evaluateAll((tiles) => Object.fromEntries(tiles.map((el) => {
    const box = el.getBoundingClientRect()
    return [el.getAttribute('data-testid')!.slice('desktop-app-'.length), { x: Math.round(box.x + box.width / 2), y: Math.round(box.y + box.height / 2) }]
  })))
}

async function freeCell(page: Page, skip = 0): Promise<{ x: number; y: number }> {
  const all = Object.values(await places(page))
  const near = (values: number[]) => values.sort((a, b) => a - b).filter((value, i, list) => i === 0 || value - list[i - 1] > 8)
  const columns = near(all.map((point) => point.x))
  const rows = near(all.map((point) => point.y))
  const free: Array<{ x: number; y: number }> = []
  for (const y of rows.slice().reverse()) for (const x of columns.slice().reverse()) {
    if (!all.some((point) => Math.abs(point.x - x) < 8 && Math.abs(point.y - y) < 8)) free.push({ x, y })
  }
  if (free.length <= skip) throw new Error('no free cell between the shortcuts')
  return free[skip]
}

async function drag(page: Page, testId: string, to: { x: number; y: number }) {
  const from = await center(page, testId)
  await page.mouse.move(from.x, from.y)
  await page.mouse.down()
  await page.mouse.move(to.x, to.y, { steps: 12 })
  await page.mouse.up()
}

async function settled(page: Page) {
  let last = ''
  await expect.poll(async () => {
    const now = JSON.stringify(await places(page))
    const same = now === last
    last = now
    return same
  }, { intervals: [300] }).toBe(true)
}

async function move(page: Page, app: string, skip = 0) {
  await settled(page)
  const to = await freeCell(page, skip)
  await drag(page, tile(app), to)
  await expect.poll(async () => { const at = await center(page, tile(app)); return Math.abs(at.x - to.x) + Math.abs(at.y - to.y) }).toBeLessThan(6)
  return to
}

async function openAppearance(page: Page) {
  await openFromAllApps(page, 'settings')
  await page.getByTestId('window-settings').getByRole('button', { name: 'Appearance', exact: true }).click()
  await expect(page.getByTestId('settings-device-type')).toBeVisible()
}

async function pinTaskbar(page: Page) {
  await page.getByTestId('desktop-taskbar-avatar').click()
  await page.getByTestId('desktop-taskbar').click({ button: 'right', position: { x: 30, y: 600 } })
  await page.getByTestId('taskbar-pin').click()
  await expect(page.getByTestId('desktop-taskbar')).toHaveAttribute('data-pinned', 'true')
}

const arranged = async (type: DeviceType) => heldValue<{ v: number; reset?: number; why?: string; desktop?: Arranged[]; mobile?: Arranged[] }>(type, 'layout')
const cellOf = (list: Arranged[] | undefined, id: string) => {
  const item = list?.find((entry) => entry.id === id)
  return item ? { page: item.page, x: item.x, y: item.y } : null
}

test.describe.configure({ mode: 'serial' })
test.setTimeout(240_000)

test.beforeAll(async () => {
  api = await playwrightRequest.newContext({ ignoreHTTPSErrors: true })
  const created = await rpc('control-panel', 'user.create', { user_id: userId, show_name: `Desktop DV ${userId}`, password_hash: hashPassword(userId, userPassword) }, await sudo())
  expect(created).toMatchObject({ ok: true, created: true })
})

test.afterAll(async () => {
  const deleted = await rpc('control-panel', 'user.delete', { user_id: userId }, await sudo()).catch((error: unknown) => ({ error: String(error) }))
  expect(deleted).toMatchObject({ ok: true, user_id: userId })
  await api.dispose()
})

test.afterEach(async ({}, info) => {
  for (const [i, context] of opened.entries()) {
    for (const [j, page] of context.pages().entries()) {
      if (info.status !== info.expectedStatus) await page.screenshot({ path: info.outputPath(`device-${i}-${j}.png`) }).catch(() => {})
    }
    await context.close().catch(() => {})
  }
  opened.length = 0
})

test('the Zone keeps a version of every desktop state and refuses a write made from an older one', async () => {
  const absent = await held('pc', 'layout')
  expect(absent).toMatchObject({ exists: false, value: null, revision: '0' })

  const first = await desktopApi({ action: 'state.set', session_id: 'pc', state_key: 'layout', value: { v: 1, reset: 0, desktop: [] }, if_revision: '0' })
  expect(first.status).toBe(200)
  const r1 = String(first.data?.revision)
  expect(r1).not.toBe('0')
  expect(await held('pc', 'layout')).toMatchObject({ exists: true, value: { v: 1, reset: 0, desktop: [] }, revision: r1 })

  const stale = await desktopApi({ action: 'state.set', session_id: 'pc', state_key: 'layout', value: { v: 1, reset: 9 }, if_revision: '0' })
  expect(stale.status).toBe(409)
  expect(stale).toMatchObject({ ok: false, error: 'conflict', data: { exists: true, value: { v: 1, reset: 0, desktop: [] }, revision: r1 } })

  const second = await desktopApi({ action: 'state.set', session_id: 'pc', state_key: 'layout', value: { v: 1, reset: 1 }, if_revision: r1 })
  expect(second.status).toBe(200)
  const r2 = String(second.data?.revision)
  expect(r2).not.toBe(r1)

  const racers = await Promise.all(Array.from({ length: 8 }, (_, i) => desktopApi({ action: 'state.set', session_id: 'pc', state_key: 'layout', value: { v: 1, reset: 10 + i }, if_revision: r2 })))
  expect(racers.filter((reply) => reply.status === 200)).toHaveLength(1)
  expect(racers.filter((reply) => reply.status === 409)).toHaveLength(7)
  const winner = racers.find((reply) => reply.status === 200)!
  const after = await held('pc', 'layout')
  expect(after.revision).toBe(String(winner.data?.revision))
  expect(racers.filter((reply) => reply.status === 409).every((reply) => typeof reply.data?.revision === 'string' && reply.data.revision !== r2)).toBe(true)

  const olderClient = await desktopApi({ action: 'state.set', session_id: 'pc', state_key: 'taskbar', value: { v: 1, apps: ['files'] } })
  expect(olderClient.status).toBe(200)
  const fields = await Promise.all(['a', 'b', 'c', 'd', 'e', 'f'].map((name, i) => desktopApi({ action: 'state.set', session_id: 'pc', state_key: 'taskbar', json_path: name, value: i })))
  expect(fields.map((reply) => reply.status)).toEqual([200, 200, 200, 200, 200, 200])
  expect((await held('pc', 'taskbar')).value).toEqual({ v: 1, apps: ['files'], a: 0, b: 1, c: 2, d: 3, e: 4, f: 5 })

  const big = await desktopApi({ action: 'state.set', session_id: 'pc', state_key: 'appearance', value: { v: 1, text: 'x'.repeat(256 * 1024) } })
  expect(big.status).toBe(400)
  expect((await held('pc', 'appearance')).exists).toBe(false)

  const wrongDelete = await desktopApi({ action: 'state.delete', session_id: 'pc', state_key: 'layout', if_revision: r1 })
  expect(wrongDelete.status).toBe(409)
  const rightDelete = await desktopApi({ action: 'state.delete', session_id: 'pc', state_key: 'layout', if_revision: after.revision })
  expect(rightDelete.status).toBe(200)
  expect(await held('pc', 'layout')).toMatchObject({ exists: false, revision: '0' })

  await anotherDeviceSaves('pad', 'layout', { v: 1, reset: 0 })
  await anotherDeviceSaves('pc', 'layout', { v: 1, reset: 0 })
  expect((await desktopApi({ action: 'session.delete', session_id: 'pc' })).status).toBe(200)
  for (const key of ['layout', 'taskbar', 'appearance'] as const) expect((await held('pc', key)).exists).toBe(false)
  expect((await held('pad', 'layout')).exists).toBe(true)

  const other = await apiLogin(admin, adminPassword)
  expect((await held('pad', 'layout', other)).value).not.toEqual({ v: 1, reset: 0 })
  await forgetDesktops()
})

test('two PCs share how the desktop is arranged, a phone keeps its own, and both show the same items', async ({ browser }) => {
  await forgetDesktops()
  const pcA = await device(browser, 'pc')
  expect(await deviceType(pcA)).toBe('pc')
  const names = await folderNames()
  expect(Object.keys(names)).toEqual(expect.arrayContaining(['messagehub', 'files', 'settings']))
  const defaults = await places(pcA)
  expect((await held('pc', 'layout')).exists).toBe(false)

  const to = await move(pcA, 'messagehub')
  await expect.poll(async () => cellOf((await arranged('pc'))?.desktop, names.messagehub)).not.toBeNull()
  const saved = cellOf((await arranged('pc'))!.desktop, names.messagehub)
  expect(await savedCells(pcA, 'desktop', names.messagehub)).toEqual(saved)
  await pinTaskbar(pcA)
  await expect.poll(async () => (await heldValue('pc', 'taskbar'))?.pinned).toBe(true)
  await expect.poll(async () => (await center(pcA, tile('messagehub'))).x).not.toBe(to.x)
  const onA = await places(pcA)

  const pcB = await device(browser, 'pc')
  await expect.poll(() => places(pcB)).toEqual(onA)
  await expect(pcB.getByTestId('desktop-taskbar')).toHaveAttribute('data-pinned', 'true')
  expect(writes(pcB, 'pc', 'layout')).toBe(0)
  expect(writes(pcB, 'pc', 'taskbar')).toBe(0)

  const phone = await device(browser, 'phone')
  expect(await deviceType(phone)).toBe('phone')
  await expect(phone.getByTestId('mobile-taskbar')).toBeAttached()
  expect(Object.keys(await places(phone)).sort()).toEqual(Object.keys(defaults).sort())
  expect((await held('phone', 'layout')).exists).toBe(false)
  const phoneDefaults = await places(phone)
  const pcBefore = await held('pc', 'layout')
  const onPhone = await move(phone, 'files')
  await expect.poll(async () => cellOf((await arranged('phone'))?.mobile, names.files)).not.toBeNull()
  expect((await arranged('phone'))!.desktop).toBeUndefined()
  expect(await held('pc', 'layout')).toEqual(pcBefore)

  const phoneB = await device(browser, 'phone')
  await expect.poll(async () => { const at = await center(phoneB, tile('files')); return Math.abs(at.x - onPhone.x) + Math.abs(at.y - onPhone.y) }).toBeLessThan(6)
  expect((await places(phoneB)).messagehub).toEqual(phoneDefaults.messagehub)

  await pcB.reload()
  await expect(pcB.locator('[data-testid^="desktop-app-"]').first()).toBeVisible()
  await expect.poll(() => places(pcB)).toEqual(onA)
  expect(Object.keys(onA).sort()).toEqual(Object.keys(defaults).sort())
})

test('a tablet and a car screen share the Pad desktop; crossing the narrow layout rearranges nothing and closes no window', async ({ browser }) => {
  await forgetDesktops()
  const names = await folderNames()
  const tablet = await device(browser, 'tabletAsDesktop')
  expect(await deviceType(tablet)).toBe('pad')
  await move(tablet, 'messagehub')
  await expect.poll(async () => cellOf((await arranged('pad'))?.desktop, names.messagehub)).not.toBeNull()
  expect((await held('pc', 'layout')).exists).toBe(false)
  const onTablet = await savedCells(tablet, 'desktop', names.messagehub)

  const car = await device(browser, 'car')
  expect(await deviceType(car)).toBe('pad')
  await expect.poll(() => savedCells(car, 'desktop', names.messagehub)).toEqual(onTablet)
  const shown = await places(car)
  const before = await held('pad', 'layout')

  await openFromAllApps(car, 'settings')
  const settings = car.getByTestId('window-settings')
  await settings.getByRole('button', { name: 'Appearance', exact: true }).click()
  await expect(car.getByTestId('settings-device-type')).toBeVisible()
  await settings.evaluate((element) => element.setAttribute('data-kept', '1'))
  await openFromAllApps(car, 'files')
  const files = car.getByTestId('window-files')
  await expect(files).toBeVisible()
  await files.evaluate((element) => element.setAttribute('data-kept', '1'))

  await car.setViewportSize({ width: 700, height: 919 })
  await expect(car.getByTestId('mobile-taskbar')).toBeAttached()
  await expect(files).toHaveAttribute('data-kept', '1')
  await expect(settings).toHaveAttribute('data-kept', '1')
  expect(await deviceType(car)).toBe('pad')
  await car.setViewportSize({ width: 919, height: 560 })
  await expect(car.getByTestId('desktop-taskbar')).toBeAttached()
  await car.setViewportSize(DEVICES.car.viewport)
  await expect(settings).toHaveAttribute('data-kept', '1')
  await expect(files).toHaveAttribute('data-kept', '1')
  await expect(car.getByTestId('settings-device-type')).toBeAttached()
  expect(await deviceType(car)).toBe('pad')
  for (const win of [files, settings]) await win.getByRole('button', { name: 'Minimize' }).click()
  await expect.poll(() => places(car)).toEqual(shown)
  expect(await held('pad', 'layout')).toEqual(before)
  expect(writes(car, 'pad', 'layout')).toBe(0)

  const filesBefore = await savedCells(car, 'desktop', names.files)
  await move(tablet, 'files')
  const filesOnTablet = await savedCells(tablet, 'desktop', names.files)
  expect(filesOnTablet).not.toEqual(filesBefore)
  await expect.poll(async () => cellOf((await arranged('pad'))?.desktop, names.files)).toEqual(filesOnTablet)
  const carFiles = await center(car, tile('files'))
  await expect.poll(async () => {
    await car.evaluate(() => window.dispatchEvent(new Event('focus')))
    return savedCells(car, 'desktop', names.files)
  }, { timeout: 30_000 }).toEqual(filesOnTablet)
  await expect.poll(async () => (await center(car, tile('files'))).x).not.toBe(carFiles.x)
  await expect(settings).toHaveAttribute('data-kept', '1')
})

test('a change made without the network stays on the device, survives a reload and joins what another device changed', async ({ browser }) => {
  await forgetDesktops()
  const names = await folderNames()
  const pc = await device(browser, 'pc')
  const context = pc.context()
  const controlled = await pc.evaluate(async () => {
    if (!('serviceWorker' in navigator)) return false
    await Promise.race([navigator.serviceWorker.ready, new Promise((resolve) => setTimeout(resolve, 15_000))])
    return true
  })
  if (controlled) {
    await pc.reload()
    await expect(pc.locator('[data-testid^="desktop-app-"]').first()).toBeVisible()
  }
  const shell = await pc.evaluate(() => !!navigator.serviceWorker?.controller)
  test.info().annotations.push({ type: 'service worker controls the page', description: String(shell) })

  await move(pc, 'settings')
  await expect.poll(async () => (await arranged('pc'))?.desktop?.length ?? 0).toBeGreaterThan(0)
  const base = await held('pc', 'layout')
  const baseItems = (base.value as { desktop: Arranged[] }).desktop

  await context.setOffline(true)
  await move(pc, 'messagehub')
  await pinTaskbar(pc)
  await openAppearance(pc)
  await expect(syncState(pc)).toHaveAttribute('data-state', 'local')
  await expect(syncState(pc)).toContainText('Saved on this device only')
  expect(await held('pc', 'layout')).toEqual(base)
  expect((await held('pc', 'taskbar')).exists).toBe(false)
  const local = await savedCells(pc, 'desktop', names.messagehub)
  expect(local).not.toEqual(cellOf(baseItems, names.messagehub))

  await pc.reload({ waitUntil: 'commit', timeout: 15_000 }).catch(() => {})
  const offlineDesktop = await pc.getByTestId(tile('messagehub')).waitFor({ state: 'visible', timeout: 8000 }).then(() => true, () => false)
  test.info().annotations.push({ type: 'desktop shown after a reload without the network', description: `${offlineDesktop} (${pc.url()})` })
  expect(await held('pc', 'layout')).toEqual(base)

  await anotherDeviceSaves('pc', 'taskbar', { v: 1, apps: ['files', 'settings'] })
  const narrow = [{ id: names.files, type: 'app', page: 0, x: 1, y: 3 }]
  await anotherDeviceSaves('pc', 'layout', { v: 1, reset: 0, desktop: baseItems, mobile: narrow })
  await context.setOffline(false)
  if (!offlineDesktop) {
    await pc.goto(`${origin}/`)
    const form = pc.getByLabel('Username', { exact: true })
    await expect(form.or(pc.getByTestId(tile('messagehub')))).toBeVisible({ timeout: 30_000 })
    test.info().annotations.push({ type: 'signed in again after the reload without the network', description: String(await form.isVisible()) })
    if (await form.isVisible()) await signIn(pc)
  }
  await expect(pc.getByTestId('desktop-taskbar')).toHaveAttribute('data-pinned', 'true')
  await expect.poll(() => savedCells(pc, 'desktop', names.messagehub)).toEqual(local)
  await expect.poll(() => heldValue('pc', 'taskbar'), { timeout: 30_000 }).toEqual({ v: 1, apps: ['files', 'settings'], pinned: true })
  await expect.poll(async () => cellOf((await arranged('pc'))?.desktop, names.messagehub), { timeout: 30_000 }).toEqual(local)
  expect((await arranged('pc'))!.mobile).toEqual(narrow)
  await expect(pc.getByTestId('desktop-session-conflict-layout')).toHaveCount(0)
  await expect(pc.getByTestId('taskbar-app-files')).toBeVisible()
  await pc.waitForTimeout(1000)
  const settled = await places(pc)

  await openAppearance(pc)
  await expect(syncState(pc)).toHaveAttribute('data-state', 'synced')
  await expect(syncState(pc)).toContainText('Synced')
  const sent = writes(pc, 'pc', 'layout')
  await pc.reload()
  await expect(pc.getByTestId(tile('messagehub'))).toBeVisible()
  await expect.poll(() => places(pc)).toEqual(settled)
  await pc.waitForTimeout(3000)
  expect(writes(pc, 'pc', 'layout')).toBe(sent)
})

test('the same icon moved on two devices is a choice to make, and either choice holds', async ({ browser }) => {
  await forgetDesktops()
  const names = await folderNames()
  const pc = await device(browser, 'pc')
  const context = pc.context()
  const first = await center(pc, tile('messagehub'))
  await move(pc, 'messagehub')
  await expect.poll(async () => (await arranged('pc'))?.desktop?.length ?? 0).toBeGreaterThan(0)
  const base = (await arranged('pc'))!.desktop!
  const elsewhere = (id: string, x: number, list = base) => list.map((item) => (item.id === id ? { ...item, page: 1, x, y: 0 } : item))

  await context.setOffline(true)
  await drag(pc, tile('messagehub'), first)
  await expect.poll(async () => { const at = await center(pc, tile('messagehub')); return Math.abs(at.x - first.x) + Math.abs(at.y - first.y) }).toBeLessThan(6)
  await anotherDeviceSaves('pc', 'layout', { v: 1, reset: 0, desktop: elsewhere(names.messagehub, 0) })
  await context.setOffline(false)
  const notice = pc.getByTestId('desktop-session-conflict-layout')
  await expect(notice).toContainText('Another device of this kind also rearranged the desktop.', { timeout: 30_000 })
  expect(cellOf((await arranged('pc'))!.desktop, names.messagehub)).toEqual({ page: 1, x: 0, y: 0 })
  await openAppearance(pc)
  await expect(syncState(pc)).toHaveAttribute('data-state', 'conflict')
  await syncState(pc).getByTestId('desktop-session-use-remote').click()
  await expect(pc.getByTestId('desktop-session-conflict-layout')).toHaveCount(0)
  await expect(syncState(pc)).toHaveAttribute('data-state', 'synced')
  await pc.getByTestId('window-settings').getByRole('button', { name: 'Close' }).click()
  expect(await savedCells(pc, 'desktop', names.messagehub)).toEqual({ page: 1, x: 0, y: 0 })
  expect(cellOf((await arranged('pc'))!.desktop, names.messagehub)).toEqual({ page: 1, x: 0, y: 0 })

  await context.setOffline(true)
  await move(pc, 'files')
  const kept = await savedCells(pc, 'desktop', names.files)
  const now = (await arranged('pc'))!.desktop!
  const theirs = now.some((item) => item.id === names.files) ? elsewhere(names.files, 1, now) : [...now, { id: names.files, type: 'app', page: 1, x: 1, y: 0 }]
  await anotherDeviceSaves('pc', 'layout', { v: 1, reset: 0, desktop: theirs })
  await context.setOffline(false)
  await expect(notice).toBeVisible({ timeout: 30_000 })
  await notice.getByTestId('desktop-session-keep-local').click()
  await expect(notice).toHaveCount(0)
  await expect.poll(async () => cellOf((await arranged('pc'))!.desktop, names.files)).toEqual(kept)
  await pc.reload()
  await expect(pc.getByTestId(tile('files'))).toBeVisible()
  await expect.poll(() => savedCells(pc, 'desktop', names.files)).toEqual(kept)
  await expect(notice).toHaveCount(0)
})

test('two tabs of one browser change the desktop at once: each shows what the other did', async ({ browser }) => {
  await forgetDesktops()
  const names = await folderNames()
  const tabA = await device(browser, 'pc')
  const tabB = await tabA.context().newPage()
  watch(tabB)
  await tabB.goto(`${origin}/`)
  await expect(tabB.getByTestId(tile('messagehub'))).toBeVisible({ timeout: 30_000 })

  const to = await move(tabA, 'messagehub')
  await expect.poll(async () => { const at = await center(tabB, tile('messagehub')); return Math.abs(at.x - to.x) + Math.abs(at.y - to.y) }).toBeLessThan(6)
  await move(tabB, 'files')
  const filesOnB = await savedCells(tabB, 'desktop', names.files)
  await pinTaskbar(tabB)
  await expect(tabA.getByTestId('desktop-taskbar')).toHaveAttribute('data-pinned', 'true')
  await expect.poll(() => savedCells(tabA, 'desktop', names.files)).toEqual(filesOnB)
  await expect.poll(async () => JSON.stringify(await places(tabA)) === JSON.stringify(await places(tabB))).toBe(true)
  await expect.poll(async () => cellOf((await arranged('pc'))?.desktop, names.files)).not.toBeNull()
  expect(cellOf((await arranged('pc'))!.desktop, names.messagehub)).not.toBeNull()
  await expect.poll(async () => (await heldValue('pc', 'taskbar'))?.pinned).toBe(true)
  for (const tab of [tabA, tabB]) await expect(tab.getByTestId('desktop-session-conflict-layout')).toHaveCount(0)
  expect(writes(tabA, 'pc', 'layout') + writes(tabB, 'pc', 'layout')).toBeLessThanOrEqual(3)
})

test('the kind of device is this browser\'s choice; restoring the layout and adding back default items are two things', async ({ browser }) => {
  await forgetDesktops()
  const names = await folderNames()
  await anotherDeviceSaves('pad', 'layout', { v: 1, reset: 0, desktop: [{ id: names.files, type: 'app', page: 1, x: 0, y: 0 }] })
  const pc = await device(browser, 'pc')
  const defaults = await places(pc)

  await pc.getByTestId(tile('agent-guide')).click({ button: 'right' })
  await pc.getByTestId('desktop-menu-remove').click()
  await expect(pc.getByTestId('desktop-remove-dialog')).toContainText('It is removed from the desktop of all your devices. The app itself stays.')
  await pc.getByTestId('desktop-remove-confirm').click()
  await expect(pc.getByTestId(tile('agent-guide'))).toHaveCount(0)
  await expect(pc.getByTestId('desktop-remove-dialog')).toHaveCount(0)
  await expect.poll(async () => Object.keys(await folderNames())).not.toContain('agent-guide')

  await move(pc, 'messagehub')
  await expect.poll(async () => (await arranged('pc'))?.desktop?.length ?? 0).toBeGreaterThan(0)

  await openAppearance(pc)
  await pc.getByTestId('settings-device-type').selectOption('pad')
  await expect(pc.getByTestId('desktop-workspace')).toHaveAttribute('data-device-type', 'pad')
  await expect.poll(() => deviceState<{ desktop?: Arranged[] }>(pc, 'layout')).toMatchObject({ desktop: [{ id: names.files, page: 1, x: 0, y: 0 }] })
  expect(await pc.evaluate(() => window.localStorage.getItem('buckyos.desktop.device-type.v1'))).toContain('pad')
  for (const session of ['default', 'pc', 'pad', 'phone'] as const) {
    expect(JSON.stringify((await held(session, 'appearance')).value ?? {})).not.toContain('"pad"')
  }
  await pc.getByTestId('settings-device-type').selectOption('auto')
  await expect(pc.getByTestId('desktop-workspace')).toHaveAttribute('data-device-type', 'pc')

  await pc.getByTestId('settings-restore-desktop').click()
  const dialog = pc.getByTestId('settings-restore-desktop-dialog')
  await expect(dialog).toContainText('Restore the default PC layout?')
  await expect(dialog).toContainText('on every PC you use')
  await pc.getByTestId('settings-restore-desktop-confirm').click()
  await expect(pc.getByTestId('settings-restore-desktop-note')).toHaveText('The PC desktop is back in the default arrangement.')
  await expect.poll(() => arranged('pc')).toEqual({ v: 1, reset: 1, why: 'restore' })
  expect((await arranged('pad'))?.desktop).toEqual([{ id: names.files, type: 'app', page: 1, x: 0, y: 0 }])
  await expect(pc.getByTestId(tile('agent-guide'))).toHaveCount(0)
  expect(Object.keys(await folderNames())).not.toContain('agent-guide')
  await expect(pc.getByTestId('window-settings')).toBeVisible()

  await pc.getByTestId('settings-restore-items').click()
  await expect(pc.getByTestId('settings-restore-items-dialog')).toContainText('Nothing you added is removed.')
  await pc.getByTestId('settings-restore-items-confirm').click()
  await expect(pc.getByTestId('settings-restore-items-note')).toHaveText('Added back 1 default items.')
  await expect(pc.getByTestId(tile('agent-guide'))).toBeAttached()
  await expect.poll(async () => Object.keys(await folderNames())).toContain('agent-guide')
  await pc.getByTestId('window-settings').getByRole('button', { name: 'Close' }).click()
  await expect.poll(() => places(pc)).toEqual(defaults)

  const other = await device(browser, 'pc')
  await expect.poll(() => places(other)).toEqual(defaults)
  expect(await deviceType(other)).toBe('pc')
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
  await expect(page.getByTestId('settings-wallpaper-status')).toContainText(name, { timeout: 30_000 })
  await expect(page.getByTestId('desktop-background').locator('.desktop-wallpaper-image')).toHaveCSS('background-image', /^url\("blob:/)
}

const ownSwitch = (page: Page, field: 'wallpaper' | 'iconSize') => page.getByTestId(`settings-own-${field}`).locator('input')
const pictureOf = async (type: DeviceType | 'default') => ((await heldValue<{ wallpaper?: { image?: { name?: string } } }>(type, 'appearance'))?.wallpaper?.image?.name)

test('each kind of device can have a picture and icon size of its own, and every picture still in use is kept', async ({ browser }) => {
  await forgetDesktops()
  const pc = await device(browser, 'pc')
  await openAppearance(pc)
  await choosePicture(pc, 'everywhere.png', '#224466')
  await expect.poll(() => pictureOf('default')).toBe('everywhere.png')
  expect((await held('pc', 'appearance')).exists).toBe(false)

  for (const [type, color] of [['pc', '#662244'], ['pad', '#446622'], ['phone', '#664422']] as const) {
    await pc.getByTestId('settings-device-type').selectOption(type)
    await expect(pc.getByTestId('desktop-workspace')).toHaveAttribute('data-device-type', type)
    await expect(pc.getByTestId('settings-wallpaper-status')).toContainText('everywhere.png')
    await expect(ownSwitch(pc, 'wallpaper')).not.toBeChecked()
    await ownSwitch(pc, 'wallpaper').check()
    await choosePicture(pc, `${type}.png`, color)
    await expect.poll(() => pictureOf(type)).toBe(`${type}.png`)
  }
  expect(await pictureOf('default')).toBe('everywhere.png')

  await choosePicture(pc, 'phone-2.png', '#111111')
  await choosePicture(pc, 'phone-3.png', '#222222')
  await choosePicture(pc, 'phone-4.png', '#333333')
  await expect.poll(() => pictureOf('phone')).toBe('phone-4.png')
  await pc.getByTestId('settings-device-type').selectOption('auto')

  const fresh = await device(browser, 'pc')
  await expect(fresh.getByTestId('desktop-background').locator('.desktop-wallpaper-image')).toHaveCSS('background-image', /^url\("blob:/, { timeout: 30_000 })
  await openAppearance(fresh)
  await expect(fresh.getByTestId('settings-wallpaper-status')).toContainText('pc.png')
  for (const type of ['pad', 'phone'] as const) {
    await fresh.getByTestId('settings-device-type').selectOption(type)
    await expect(fresh.getByTestId('settings-wallpaper-status')).toContainText(type === 'phone' ? 'phone-4.png' : 'pad.png')
    await expect(fresh.getByTestId('desktop-background').locator('.desktop-wallpaper-image')).toHaveCSS('background-image', /^url\("blob:/, { timeout: 30_000 })
    await expect(ownSwitch(fresh, 'wallpaper')).toBeChecked()
  }

  await ownSwitch(fresh, 'wallpaper').uncheck()
  await expect(fresh.getByTestId('settings-wallpaper-status')).toContainText('everywhere.png')
  await expect(fresh.getByTestId('desktop-background').locator('.desktop-wallpaper-image')).toHaveCSS('background-image', /^url\("blob:/, { timeout: 30_000 })
  await expect.poll(() => pictureOf('phone')).toBeUndefined()
  expect(await pictureOf('pad')).toBe('pad.png')

  await expect(ownSwitch(fresh, 'iconSize')).not.toBeChecked()
  await ownSwitch(fresh, 'iconSize').check()
  await fresh.getByTestId('settings-icon-size').selectOption('large')
  await expect.poll(async () => (await heldValue<{ iconSize?: string }>('phone', 'appearance'))?.iconSize).toBe('large')
  expect((await heldValue<{ iconSize?: string }>('default', 'appearance'))?.iconSize).not.toBe('large')
  await fresh.getByTestId('settings-device-type').selectOption('auto')
  await expect(fresh.getByTestId('settings-icon-size')).not.toHaveValue('large')
  await expect(fresh.getByTestId('settings-wallpaper-status')).toContainText('pc.png')

  const phone = await device(browser, 'phone')
  await expect(phone.getByTestId('desktop-background').locator('.desktop-wallpaper-image')).toHaveCSS('background-image', /^url\("blob:/, { timeout: 30_000 })
  await expect(phone.getByTestId('desktop-workspace')).toHaveAttribute('data-device-type', 'phone')
})

test('a Zone that stops answering keeps the change waiting and takes it when it is back; an unreadable Desktop folder recovers without a reload', async ({ browser }) => {
  await forgetDesktops()
  const names = await folderNames()
  const pc = await device(browser, 'pc', { serviceWorkers: 'block' })
  const context = pc.context()
  let down = true
  await context.route('**/api/desktop', async (route) => {
    if (!down) return route.fallback()
    const body = JSON.parse(route.request().postData() ?? '{}') as { action?: string }
    if (body.action?.startsWith('state.')) return route.fulfill({ status: 503, contentType: 'application/json', body: '{"ok":false,"error":"unavailable"}' })
    return route.fallback()
  })
  await move(pc, 'messagehub')
  const local = await savedCells(pc, 'desktop', names.messagehub)
  await openAppearance(pc)
  await expect(syncState(pc)).toHaveAttribute('data-state', 'local')
  await expect.poll(() => writes(pc, 'pc', 'layout'), { timeout: 30_000 }).toBeGreaterThan(1)
  expect((await held('pc', 'layout')).exists).toBe(false)
  down = false
  await expect.poll(async () => cellOf((await arranged('pc'))?.desktop, names.messagehub), { timeout: 90_000 }).toEqual(local)
  await expect(syncState(pc)).toHaveAttribute('data-state', 'synced')
  await context.unroute('**/api/desktop')

  const shown = Object.keys(await places(pc)).sort()
  let folderDown = true
  await context.route('**/api/desktop', async (route) => {
    const body = JSON.parse(route.request().postData() ?? '{}') as { action?: string }
    if (folderDown && body.action === 'items.list') return route.fulfill({ status: 503, contentType: 'application/json', body: '{"ok":false,"error":"unavailable"}' })
    return route.fallback()
  })
  await pc.reload()
  await expect(pc.getByTestId('desktop-folder-notice')).toBeVisible({ timeout: 30_000 })
  await expect.poll(async () => Object.keys(await places(pc)).sort()).toEqual(shown)
  const before = await held('pc', 'layout')
  folderDown = false
  await pc.getByTestId('desktop-folder-retry').click()
  await expect(pc.getByTestId('desktop-folder-notice')).toHaveCount(0)
  expect(Object.keys(await places(pc)).sort()).toEqual(shown)
  expect(await held('pc', 'layout')).toEqual(before)
  expect(await savedCells(pc, 'desktop', names.messagehub)).toEqual(local)
})

test('a browser that used the previous Desktop starts the desktop of its kind from what it kept, once, and the previous Desktop still works', async ({ browser }) => {
  test.skip(!oldWeb || !existsSync(join(oldWeb, 'index.html')), 'BUCKYOS_DV_OLD_WEB_DIR is not a built Desktop')
  await forgetDesktops()
  const names = await folderNames()
  const context = await browser.newContext({ ...DEVICES.pc, ignoreHTTPSErrors: true, locale: 'en-US', serviceWorkers: 'block' })
  opened.push(context)
  let previous = true
  const types: Record<string, string> = { html: 'text/html', js: 'text/javascript', css: 'text/css', json: 'application/json', svg: 'image/svg+xml', png: 'image/png', ico: 'image/x-icon', wasm: 'application/wasm', woff2: 'font/woff2' }
  await context.route(new RegExp(`^https://${zone.replace(/\./g, '\\.')}/`), async (route) => {
    const request = route.request()
    const path = new URL(request.url()).pathname
    if (!previous || request.method() !== 'GET' || /^\/(kapi|api|ndm|sso|1\.0|nfs)/.test(path)) return route.fallback()
    const file = join(oldWeb, path)
    if (path !== '/' && existsSync(file) && statSync(file).isFile()) {
      return route.fulfill({ status: 200, contentType: types[path.slice(path.lastIndexOf('.') + 1)] ?? 'application/octet-stream', body: readFileSync(file) })
    }
    if (request.resourceType() !== 'document') return route.fallback()
    const response = await route.fetch({ maxRedirects: 0 })
    if (response.status() !== 200 || !(await response.text()).includes('assets/index-')) return route.fulfill({ response })
    return route.fulfill({ status: 200, contentType: 'text/html', body: readFileSync(join(oldWeb, 'index.html')) })
  })
  const page = await context.newPage()
  watch(page)
  const scripts: string[] = []
  page.on('request', (request) => { if (/\/assets\/index-[^/]+\.js$/.test(request.url())) scripts.push(request.url().split('/').pop()!) })
  await signIn(page)
  await page.goto(`${origin}/`)
  await expect(page.locator('[data-testid^="desktop-app-"]').first()).toBeVisible({ timeout: 30_000 })
  const oldScript = readFileSync(join(oldWeb, 'index.html'), 'utf8').match(/assets\/(index-[^"']+\.js)/)![1]
  expect(scripts).toContain(oldScript)
  expect(await page.getByTestId('desktop-workspace').getAttribute('data-device-type')).toBeNull()

  const to = await move(page, 'messagehub')
  await expect.poll(() => page.evaluate(() => Object.keys(window.localStorage).some((key) => key.includes('layout')))).toBe(true)
  await page.waitForTimeout(1500)
  expect((await held('pc', 'layout')).exists).toBe(false)
  await openFromAllApps(page, 'settings')
  await page.getByTestId('window-settings').getByRole('button', { name: 'Appearance', exact: true }).click()
  await page.getByTestId('settings-icon-size').selectOption('large')
  await expect.poll(async () => (await heldValue<{ iconSize?: string }>('default', 'appearance'))?.iconSize).toBe('large')
  await page.getByTestId('settings-icon-size').selectOption('medium')
  await expect.poll(async () => (await heldValue<{ iconSize?: string }>('default', 'appearance'))?.iconSize).toBe('medium')

  previous = false
  scripts.length = 0
  await page.goto(`${origin}/`)
  await expect(page.getByTestId('desktop-workspace')).toHaveAttribute('data-device-type', 'pc', { timeout: 30_000 })
  expect(scripts).not.toContain(oldScript)
  await expect.poll(async () => cellOf((await arranged('pc'))?.desktop, names.messagehub), { timeout: 30_000 }).not.toBeNull()
  await expect.poll(async () => { const at = await center(page, tile('messagehub')); return Math.abs(at.x - to.x) + Math.abs(at.y - to.y) }).toBeLessThan(40)
  const seeded = await held('pc', 'layout')

  await desktopApi({ action: 'session.delete', session_id: 'pc' })
  await page.reload()
  await expect(page.getByTestId(tile('messagehub'))).toBeVisible({ timeout: 30_000 })
  await page.waitForTimeout(3000)
  expect(seeded.exists).toBe(true)
  expect((await held('pc', 'layout')).exists).toBe(false)
})

test('the owner\'s desktop is as it was, a running app keeps running across the narrow layout, and looking writes nothing', async ({ browser }) => {
  const ownerToken = await apiLogin(admin, adminPassword)
  const before = Object.fromEntries(await Promise.all((['default', 'pc', 'pad', 'phone'] as const).flatMap((session) => (['layout', 'taskbar', 'appearance'] as const).map(async (key) => [`${session}/${key}`, await held(session, key, ownerToken)] as const))))
  const items = await folderNames(ownerToken)

  const pad = await device(browser, 'tabletAsDesktop', { user: [admin, adminPassword] })
  expect(await deviceType(pad)).toBe('pad')
  expect(Object.keys(await places(pad)).sort()).toEqual(Object.keys(items).sort())
  await pad.screenshot({ path: test.info().outputPath('owner-pad.png') })

  await openFromAllApps(pad, `${ownerApp}.buckyos.bns.did`).catch(async () => { await openFromAllApps(pad, ownerApp) })
  const frame = pad.getByTestId('web-app-frame').first()
  await expect(frame).toBeVisible({ timeout: 60_000 })
  const inner = pad.frames().find((candidate) => candidate.url().includes(`${ownerApp}.${zone}`))
  expect(inner, 'the app runs in a frame of its own site').toBeTruthy()
  await inner!.waitForLoadState('load')
  const mark = `kept-${Date.now()}`
  await inner!.evaluate((value) => { (window as unknown as { dvKept?: string }).dvKept = value }, mark)
  const frames = () => pad.frames().filter((candidate) => candidate.url().includes(`${ownerApp}.${zone}`)).length

  await pad.setViewportSize({ width: 700, height: 1024 })
  await expect(pad.getByTestId('mobile-taskbar')).toBeAttached()
  await expect(frame).toBeVisible()
  expect(await inner!.evaluate(() => (window as unknown as { dvKept?: string }).dvKept)).toBe(mark)
  await pad.setViewportSize({ width: 1024, height: 768 })
  await expect(pad.getByTestId('desktop-taskbar')).toBeAttached()
  await pad.setViewportSize({ width: 600, height: 900 })
  await pad.setViewportSize({ width: 1024, height: 768 })
  await expect(frame).toBeVisible()
  expect(inner!.isDetached()).toBe(false)
  expect(await inner!.evaluate(() => (window as unknown as { dvKept?: string }).dvKept)).toBe(mark)
  expect(frames()).toBe(1)
  expect(await deviceType(pad)).toBe('pad')

  const phone = await device(browser, 'phone', { user: [admin, adminPassword] })
  expect(await deviceType(phone)).toBe('phone')
  await phone.screenshot({ path: test.info().outputPath('owner-phone.png') })
  const pc = await device(browser, 'pc', { user: [admin, adminPassword] })
  expect(await deviceType(pc)).toBe('pc')
  await pc.screenshot({ path: test.info().outputPath('owner-pc.png') })
  await pc.waitForTimeout(3000)

  for (const page of [pad, phone, pc]) for (const type of ['phone', 'pad', 'pc'] as const) for (const key of ['layout', 'taskbar', 'appearance'] as const) expect(writes(page, type, key)).toBe(0)
  const after = Object.fromEntries(await Promise.all((['default', 'pc', 'pad', 'phone'] as const).flatMap((session) => (['layout', 'taskbar', 'appearance'] as const).map(async (key) => [`${session}/${key}`, await held(session, key, ownerToken)] as const))))
  expect(after).toEqual(before)
  expect(await folderNames(ownerToken)).toEqual(items)
})
