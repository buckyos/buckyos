/**
 * An installed web App shares pictures of its own on a real Zone (#791 / #991 / #992).
 *
 *   BUCKYOS_TEST_ZONE_HOST=test.buckyos.io npx playwright test --config=playwright.dv.config.ts tests/dv/share-app.spec.ts
 *
 * Signs in as the owner and opens an App that is installed for them (default: the text editor). Only the documents of
 * its window are replaced, by a page that uses the SDK of this checkout: the origin, the App session, the upload and
 * every service are the Zone's. Each run uploads pictures nobody has seen; a picture that was posted before is
 * registered in HomeStation already. The posts are withdrawn at the end; the message to the peer (default `alice`) stays.
 */

import { expect, test, type BrowserContext, type Frame, type Page } from '@playwright/test'
import { randomBytes } from 'node:crypto'
import { basename, join } from 'node:path'
import { crc32, deflateSync } from 'node:zlib'

const zone = process.env.BUCKYOS_TEST_ZONE_HOST || 'test.buckyos.io'
const origin = `https://${zone}`
const user = process.env.BUCKYOS_TEST_ADMIN_USER || 'devtest'
const password = process.env.BUCKYOS_TEST_ADMIN_PASSWORD || 'bucky2025'
const appId = process.env.BUCKYOS_TEST_APP_ID || 'text-editor.buckyos.bns.did'
const peer = process.env.BUCKYOS_TEST_SHARE_PEER || 'alice'
const peerPassword = process.env.BUCKYOS_TEST_USER_PASSWORD || 'buckyos2026'
const run = Date.now().toString(36)

const fixture = `<!doctype html><title>Share DV</title><h1>Share DV</h1>
<script type="module">
  import { buckyos, ndm } from '/__dv/browser.mjs'
  import { AppFrameClient } from '/__dv/app-frame.mjs'
  await buckyos.initBuckyOS('${appId}')
  const account = await buckyos.getAccountInfo()
  const client = window.client = new AppFrameClient({ shellOrigin: '${origin}', systemOrigin: '${origin}' })
  window.upload = async (name, base64) => {
    const file = new File([Uint8Array.from(atob(base64), c => c.charCodeAt(0))], name, { type: 'image/png' })
    const session = await ndm.importFiles([file], { mode: 'single_file', autoStartUpload: false })
    const status = await ndm.ensureUploaded(session.sessionId)
    if (status.objectStatus !== 'ready') throw new Error(JSON.stringify(status))
    return session.items[0].objectId
  }
  window.results = []
  window.share = params => client.shareContent(params).then(r => window.results.push(r), e => window.results.push({ error: e.code ?? String(e) }))
  window.ready = !!account
</script>`

function png(size = 256): Buffer {
  const chunk = (type: string, data: Buffer) => {
    const body = Buffer.concat([Buffer.from(type), data])
    const out = Buffer.alloc(12 + data.length)
    out.writeUInt32BE(data.length, 0); body.copy(out, 4); out.writeUInt32BE(crc32(body), 8 + data.length)
    return out
  }
  const [red, green, blue] = randomBytes(3)
  const rows = Buffer.concat(Array.from({ length: size }, (_, y) => Buffer.from([0, ...Array.from({ length: size }, (_, x) => [(red + x) & 255, (green + y) & 255, (blue + x + y) & 255]).flat()])))
  const header = Buffer.alloc(13); header.writeUInt32BE(size, 0); header.writeUInt32BE(size, 4); header.set([8, 2, 0, 0, 0], 8)
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk('IHDR', header), chunk('IDAT', deflateSync(rows)), chunk('IEND', Buffer.alloc(0))])
}

async function signIn(page: Page, userId: string, secret: string) {
  await page.goto(`${origin}/`)
  await page.getByLabel('Username', { exact: true }).fill(userId)
  await page.getByLabel('Password', { exact: true }).fill(secret)
  await page.getByRole('button', { name: 'Sign In', exact: true }).click()
  await expect(page.getByRole('button', { name: 'BuckyOS', exact: true }).first()).toBeVisible({ timeout: 30_000 })
}

test.describe.serial('an installed App shares its own pictures', () => {
  let context: BrowserContext
  let page: Page
  let app: Frame
  /** The last HomeStation call of the page, to withdraw the posts with. */
  let homestation: { url: string; body: Record<string, unknown>; headers: Record<string, string> } | undefined
  const entries = new Set<string>()

  test.beforeAll(async ({ browser }) => {
    context = await browser.newContext({ ignoreHTTPSErrors: true, viewport: { width: 1440, height: 1000 }, serviceWorkers: 'block' })
    page = await context.newPage()
    page.on('response', async (response) => {
      if (response.request().method() !== 'POST' || !/\/kapi\/homestation\/?$/.test(response.url())) return
      const body = response.request().postDataJSON() as Record<string, unknown> | null
      if (!body?.method) return
      homestation = { url: response.url(), body, headers: { authorization: await response.request().headerValue('authorization') ?? '' } }
      const entry = String(body.method).startsWith('publish.') ? /"entry":"([^"]+)"/.exec(await response.text().catch(() => ''))?.[1] : undefined
      if (entry) entries.add(entry)
    })
    await context.route(url => url.host !== `sys.${zone}` && url.host.endsWith(`.${zone}`), async (route) => {
      const url = new URL(route.request().url())
      if (url.pathname === '/sso_callback') {
        // Its redirect would not be routed: keep the session it sets and go on from a page.
        const response = await route.fetch({ maxRedirects: 0 })
        const { location, ...headers } = response.headers()
        return route.fulfill({ status: 200, headers: { ...headers, 'content-type': 'text/html' }, body: `<script>location.replace(${JSON.stringify(location)})</script>` })
      }
      if (url.pathname.startsWith('/__dv/')) return route.fulfill({ contentType: 'text/javascript', path: join('node_modules/buckyos/dist', basename(url.pathname)) })
      if (route.request().resourceType() !== 'document' || /^\/(sso|kapi)/.test(url.pathname)) return route.continue()
      return route.fulfill({ contentType: 'text/html', body: fixture })
    })
    await signIn(page, user, password)
    await page.locator(`[data-testid^="desktop-app-${appId}"]`).first().click()
    const frame = () => page.frames().find(f => f.parentFrame() && new URL(f.url() || 'about:blank').host.endsWith(`.${zone}`))
    await expect.poll(async () => frame()?.evaluate(() => (window as any).ready === true && !!(window as any).client?.init).catch(() => false), { timeout: 40_000 }).toBe(true)
    app = frame()!
  })

  test.afterAll(async () => {
    for (const entry of entries) {
      const response = await context.request.post(homestation!.url, { headers: homestation!.headers, data: { ...homestation!.body, method: 'entry.withdraw', params: { entry } } })
      expect(await response.text()).toContain('"ok":true')
    }
    await context?.close()
  })

  const source = () => page.locator(`[data-testid^="window-${appId}"]`).first()
  /** The user is in the App's window when they share. */
  const share = async (params: unknown) => {
    await page.locator(`[data-testid^="window-drag-${appId}"]`).first().click({ position: { x: 80, y: 8 } })
    await app.evaluate(p => { void (window as any).share(p) }, params)
  }
  const uploadOne = (name: string, bytes = png()): Promise<string> => app.evaluate(([n, b]) => (window as any).upload(n, b), [name, bytes.toString('base64')])

  /** Takes the share to HomeStation and posts it: the clicks land there only when its window is in front. */
  async function post(caption: string) {
    const dialog = source().getByTestId('share-dialog')
    await dialog.getByTestId('share-dialog-target-continue').click()
    await expect(dialog).toHaveCount(0)
    await expect.poll(() => app.evaluate(() => (window as any).results.at(-1))).toEqual({ action: 'handed_off', shareId: expect.stringMatching(/^sh_/) })
    await page.waitForTimeout(500)
    const home = page.getByTestId('window-homestation')
    await expect(home.getByTestId('hs-publish-text')).toHaveValue(caption)
    const attached = home.getByTestId('hs-publish-attachments').getByRole('listitem')
    return { home, attached, publish: async () => {
      const before = entries.size
      await home.getByTestId('hs-publish-submit').click()
      const card = home.getByTestId('hs-card').filter({ hasText: caption }).first()
      await expect(card).toBeVisible({ timeout: 30_000 })
      // One post per share; the end of the run withdraws what is noted here.
      await expect.poll(() => entries.size).toBe(before + 1)
      return card
    } }
  }

  test('one picture: HomeStation stays in front and posts it', async () => {
    const objectId = await uploadOne('one.png')
    await share({ source: { kind: 'object-id', objectId }, caption: `Share DV one ${run}`, preferred: 'homestation' })
    const { attached, publish } = await post(`Share DV one ${run}`)
    await expect(attached).toHaveCount(1)
    const card = await publish()
    await expect.poll(() => card.locator('img').evaluateAll(images => images.some(image => (image as HTMLImageElement).naturalWidth === 256))).toBe(true)
  })

  test('several pictures: one post, in their order, readable by a visitor', async ({ browser }) => {
    const pictures = [320, 200, 260].map(size => png(size))
    const objectIds: string[] = []
    // Two of them have the same name.
    for (const [i, name] of ['walk.png', 'tea.png', 'walk.png'].entries()) objectIds.push(await uploadOne(name, pictures[i]))
    const caption = `Share DV several ${run}`
    await share({ source: { kind: 'images', objectIds }, caption, preferred: 'homestation' })
    await expect(source().getByTestId('share-dialog-contents').getByRole('listitem')).toContainText(['1-walk.png', '2-tea.png', '3-walk.png'])
    const { attached, publish } = await post(caption)
    await expect(attached).toContainText(['walk.png', 'tea.png', 'walk.png'])
    const card = await publish()
    const loaded = () => card.locator('img').evaluateAll(images => images.map(image => (image as HTMLImageElement).naturalWidth).filter(width => [320, 200, 260].includes(width)))
    await expect.poll(loaded).toEqual([320, 200, 260])
    const anyone = await browser.newContext({ ignoreHTTPSErrors: true })
    for (const [i, objectId] of objectIds.entries()) {
      const content = await anyone.request.get(`${origin}/home/${user}/objects/${objectId}/content`)
      expect((await content.body()).equals(pictures[i])).toBe(true)
    }
    await anyone.close()
  })

  test('one of several is not the App\'s: nothing is shared, and the dialog says which', async () => {
    const mine = await uploadOne('mine.png')
    await share({ source: { kind: 'images', objectIds: [mine, `cyfile:${randomBytes(32).toString('hex')}`] }, preferred: 'homestation' })
    const dialog = source().getByTestId('share-dialog')
    await expect(dialog.getByTestId('share-dialog-error')).toContainText(/^(Image 2: |第 2 张图片：)/)
    await dialog.getByTestId('share-dialog-close').click()
    await expect.poll(() => app.evaluate(() => (window as any).results.at(-1))).toEqual({ action: 'cancelled' })
  })

  test('several pictures to MessageHub: one message, and the peer can open each', async ({ browser }) => {
    const pictures = [png(), png()]
    const objectIds: string[] = []
    for (const bytes of pictures) objectIds.push(await uploadOne('chat.png', bytes))
    await share({ source: { kind: 'images', objectIds }, caption: `Share DV chat ${run}`, preferred: 'messagehub' })
    await source().getByTestId('share-dialog-target-continue').click()
    const picker = page.getByTestId('forward-dialog')
    await expect(picker).toBeVisible({ timeout: 30_000 })
    await picker.getByTestId('forward-targets').getByRole('button', { name: peer }).first().click()
    await expect(picker).toBeHidden({ timeout: 30_000 })

    const context = await browser.newContext({ ignoreHTTPSErrors: true })
    await signIn(await context.newPage(), peer, peerPassword)
    const token = (await context.cookies()).find(cookie => cookie.name === 'buckyos_session_token')!.value
    const headers = { Authorization: `Bearer ${token}` }
    type Last = { record: { msg_id: string }; msg?: { content?: { refs?: Array<{ target: { obj_id?: string } }> } } }
    let carrier: Last | undefined
    await expect.poll(async () => {
      const listed = await context.request.post(`${origin}/kapi/msg-center`, { headers, data: { method: 'msg.list_sessions', params: { owner: `did:web:${peer}.${zone}`, limit: 50, with_object: true, order_by: 'activity' }, sys: [1, token] } })
      const items = (await listed.json() as { result?: { items?: Array<{ last_record?: Last }> } }).result?.items ?? []
      carrier = items.map(item => item.last_record).find(last => last?.msg?.content?.refs?.some(ref => ref.target.obj_id === objectIds[0]))
      return carrier?.msg?.content?.refs?.map(ref => ref.target.obj_id)
    }, { timeout: 20_000 }).toEqual(objectIds)
    for (const [i, objectId] of objectIds.entries()) {
      const content = await context.request.get(`${origin}/kapi/msg-center/objects/${objectId}/content?context_path=${encodeURIComponent(carrier!.record.msg_id)}`, { headers })
      expect((await content.body()).equals(pictures[i])).toBe(true)
    }
    await context.close()
  })
})
