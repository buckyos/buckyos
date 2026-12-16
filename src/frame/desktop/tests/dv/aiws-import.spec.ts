import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { extname, join, resolve } from 'node:path'
import { crc32, deflateSync } from 'node:zlib'
import { expect, test, type BrowserContext, type Locator, type Page } from '@playwright/test'
import { previewPath } from '../../src/app/preview/path'
import { workspaceWindow } from '../aiworkspace/fixtures'
import { attachLocalFiles, createNamedSession } from '../e2e/fixtures/messagehub'
import { openFromAllApps } from '../e2e/fixtures/desktop'

/**
 * "Import to AI Workspace…" on a real Zone (notepads/aiws-import-quick-entry-todo.md T9): files of My Files from Files,
 * a chat attachment and a HomeStation post's file (read where they were received), each chosen into a canvas through
 * the handover panel, arrive in the workspace byte for byte; from a Preview opened alone in a tab the workspace's own
 * page is opened with the references and reads them there (T7: can that page read the Zone's files?).
 *
 *   BUCKYOS_UI_DV_BASE_URL=https://test.buckyos.io BUCKYOS_DV_HOME=/opt/buckyos/data/home/devtest \
 *   [BUCKYOS_DV_LOCAL_DIST=<a `vite build --outDir` of this tree>] \
 *   pnpm exec playwright test --config=playwright.dv.config.ts tests/dv/aiws-import.spec.ts
 *
 * BUCKYOS_DV_LOCAL_DIST serves that build in place of the deployed Desktop on the Zone host and on the workspaces'
 * hosts (the backend stays the Zone's); a redirect a document answers with goes on as a page script, so the page it
 * leads to (after a sign-in, `/sso_callback`) is the local build too.
 */

const adminUser = process.env.BUCKYOS_TEST_ADMIN_USER || 'devtest'
const adminPassword = process.env.BUCKYOS_TEST_ADMIN_PASSWORD || 'bucky2025'
const home = process.env.BUCKYOS_DV_HOME
const localDist = process.env.BUCKYOS_DV_LOCAL_DIST ? resolve(process.env.BUCKYOS_DV_LOCAL_DIST) : undefined
const stamp = Date.now().toString(36)
const folder = `DVaiws-${stamp}`
const title = `DV import ${stamp}`

test.use({ viewport: { width: 1440, height: 900 }, serviceWorkers: 'block' })
test.skip(!home, 'Set BUCKYOS_DV_HOME to the user\'s home on this machine.')
test.describe.configure({ mode: 'serial' })
test.setTimeout(300_000)

function note(finding: { type: string; description: string }) {
  test.info().annotations.push(finding)
  console.log(`[${finding.type}] ${finding.description}`)
}

const sha256 = (bytes: Buffer | Uint8Array) => createHash('sha256').update(bytes).digest('hex')

function gradientPng(width: number, height: number, seed = 0): Buffer {
  const chunk = (type: string, data: Buffer) => {
    const body = Buffer.concat([Buffer.from(type, 'ascii'), data])
    const length = Buffer.alloc(4)
    length.writeUInt32BE(data.length)
    const crc = Buffer.alloc(4)
    crc.writeUInt32BE(crc32(body))
    return Buffer.concat([length, body, crc])
  }
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0)
  header.writeUInt32BE(height, 4)
  header[8] = 8
  header[9] = 2
  const raw = Buffer.alloc(height * (width * 3 + 1))
  for (let y = 0; y < height; y += 1) {
    const row = y * (width * 3 + 1)
    for (let x = 0; x < width; x += 1) {
      raw[row + 1 + x * 3] = (x * 255 / width) & 255
      raw[row + 2 + x * 3] = (y * 255 / height) & 255
      raw[row + 3 + x * 3] = (x + y + seed) & 255
    }
  }
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk('IHDR', header), chunk('IDAT', deflateSync(raw)), chunk('IEND', Buffer.alloc(0))])
}

const TYPES: Record<string, string> = {
  '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.html': 'text/html', '.svg': 'image/svg+xml', '.png': 'image/png',
  '.json': 'application/json', '.wasm': 'application/wasm', '.woff2': 'font/woff2', '.ico': 'image/x-icon', '.webmanifest': 'application/manifest+json',
}

/** Serves BUCKYOS_DV_LOCAL_DIST in place of the deployed Desktop on the Zone's hosts, in every page of the context. */
async function serveLocalBuild(context: BrowserContext, baseURL: string): Promise<string | null> {
  if (!localDist) return null
  const index = readFileSync(join(localDist, 'index.html'))
  // a workspace's own host has its own entry (`aiws.html`, `assets/aiws-*.js`)
  const workspaceEntry = readFileSync(join(localDist, 'aiws.html'))
  const zone = new URL(baseURL).hostname
  await context.route((url) => url.hostname === zone || url.hostname.endsWith(`.${zone}`), async (route) => {
    const request = route.request()
    const url = new URL(request.url())
    if (request.method() !== 'GET' || /^\/(kapi|ndm|sso|1\.0)(\/|$)/.test(url.pathname)) return route.continue()
    const file = join(localDist, decodeURIComponent(url.pathname))
    if (url.pathname !== '/' && file.startsWith(localDist + '/') && existsSync(file) && statSync(file).isFile()) {
      return route.fulfill({ body: readFileSync(file), contentType: TYPES[extname(file)] ?? 'application/octet-stream' })
    }
    if (request.resourceType() === 'document') {
      const response = await route.fetch({ maxRedirects: 0 })
      const location = response.headers()['location']
      if (response.status() >= 300 && response.status() < 400 && location) {
        // the page it leads to must be asked for again (a redirect the browser follows is not routed)
        const cookies = response.headersArray().filter((h) => h.name.toLowerCase() === 'set-cookie').map((h) => h.value)
        return route.fulfill({
          status: 200,
          contentType: 'text/html',
          headers: cookies.length ? { 'set-cookie': cookies.join('\n') } : {},
          body: `<!doctype html><script>location.replace(${JSON.stringify(new URL(location, url).href)})</script>`,
        })
      }
      const html = response.status() === 200 ? await response.text() : ''
      if (/assets\/index-[\w-]+\.js/.test(html)) return route.fulfill({ body: index, contentType: 'text/html' })
      if (/assets\/aiws-[\w-]+\.js/.test(html)) return route.fulfill({ body: workspaceEntry, contentType: 'text/html' })
      return route.fulfill({ response })
    }
    return route.continue()
  })
  return /assets\/(index-[\w-]+\.js)/.exec(index.toString())?.[1] ?? null
}

async function login(page: Page, baseURL: string) {
  const entry = await serveLocalBuild(page.context(), baseURL)
  const loaded: string[] = []
  page.context().on('request', (request) => { if (/\/assets\/(index|aiws)-[\w-]+\.js$/.test(request.url())) loaded.push(request.url()) })
  await page.goto('/')
  await expect(page.getByLabel('Username')).toBeVisible({ timeout: 30_000 })
  await page.getByLabel('Username').fill(adminUser)
  await page.getByLabel('Password').fill(adminPassword)
  await page.getByRole('button', { name: 'Sign In', exact: true }).click()
  await expect(page.getByRole('button', { name: 'BuckyOS', exact: true })).toBeVisible({ timeout: 30_000 })
  await page.goto('/')
  await expect(page.getByRole('button', { name: 'BuckyOS', exact: true })).toBeVisible({ timeout: 30_000 })
  if (entry) expect(loaded.some((url) => url.endsWith(entry)), `the local build ${entry} is what runs`).toBe(true)
  return { entry, loaded }
}

// ─── The workspace, through the service ───

type Entity = { entity_id: string; deleted?: boolean; parent_id?: string; kind?: string; type_id?: string; name?: string | null; title?: string | null }

async function session(page: Page): Promise<string> {
  const origin = new URL(page.url()).origin
  const cookie = (await page.context().cookies(origin)).find((c) => c.name === 'buckyos_session_token')
  if (!cookie) throw new Error('no session cookie')
  return cookie.value
}

let seq = 0
async function rpc<T>(page: Page, method: string, params: Record<string, unknown>): Promise<T> {
  const token = await session(page)
  const reply = await page.evaluate(async (input) => {
    const response = await fetch('/kapi/aiworkspace', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ method: input.method, params: input.params, sys: [input.seq, input.token] }) })
    return await response.json() as { result?: unknown; error?: string }
  }, { method, params, token, seq: ++seq })
  if (reply.error) throw new Error(`${method}: ${reply.error}`)
  const result = reply.result as { ok?: boolean; error?: unknown }
  if (result && typeof result === 'object' && 'ok' in result) {
    if (!result.ok) throw new Error(`${method}: ${JSON.stringify(result.error)}`)
    return result as T
  }
  return result as T
}

async function workspaceTitled(page: Page, name: string): Promise<string | null> {
  const { workspaces } = await rpc<{ workspaces: { workspace_id: string; title: string }[] }>(page, 'ws.list', {})
  return workspaces.find((ws) => ws.title === name)?.workspace_id ?? null
}

async function entities(page: Page, workspaceId: string): Promise<Entity[]> {
  return (await rpc<{ entities: Entity[] }>(page, 'doc.outline', { workspace_id: workspaceId })).entities.filter((e) => !e.deleted)
}

/** The bytes of the workspace's asset named `name` (its file name), once it is there. */
async function assetBytes(page: Page, workspaceId: string, name: string): Promise<Buffer> {
  let found: Entity | undefined
  await expect.poll(async () => {
    found = (await entities(page, workspaceId)).find((e) => e.type_id === 'buckyos.asset-ref' && e.name === name)
    return !!found
  }, { timeout: 90_000, message: `${name} is in the workspace` }).toBe(true)
  const read = await rpc<{ content: { payload: { object_id: string } } }>(page, 'doc.read', { workspace_id: workspaceId, entity_id: found!.entity_id })
  const objectId = read.content.payload.object_id
  const token = await session(page)
  const bytes = await page.evaluate(async (input) => {
    const response = await fetch(`/kapi/aiworkspace/asset/${input.ws}/${input.obj}`, { headers: { Authorization: `Bearer ${input.token}` } })
    if (!response.ok) throw new Error(`asset: HTTP ${response.status}`)
    return [...new Uint8Array(await response.arrayBuffer())]
  }, { ws: workspaceId, obj: objectId, token })
  return Buffer.from(bytes)
}

// ─── The panel ───

const panelOf = (page: Page) => page.getByTestId('aiws-handover')

async function chooseCanvas(page: Page, workspaceId: string) {
  const panel = panelOf(page)
  await expect(panel).toBeVisible({ timeout: 30_000 })
  await expect(panel).toHaveAttribute('data-step', 'workspace')
  await expect(panel.getByTestId('aiws-handover-loading')).toHaveCount(0, { timeout: 30_000 })
  const row = panel.getByTestId(`aiws-handover-ws-${workspaceId}`).first()
  if (!(await row.isVisible())) await panel.getByTestId('aiws-handover-show-all').click()
  await row.click()
  await expect(panel).toHaveAttribute('data-step', 'canvas')
  await expect(panel.locator('[data-selected="true"]')).toHaveCount(1, { timeout: 30_000 })
  await page.screenshot({ path: test.info().outputPath('panel-canvas.png') })
  await panel.getByTestId('aiws-handover-import').click()
  await expect(panel).toHaveCount(0, { timeout: 60_000 })
}

const ownTxt = Buffer.from(`Import to AI Workspace DV ${stamp}\n${'0123456789abcdef'.repeat(512)}\n`)
const ownPng = gradientPng(640, 400, 5)
const txtName = `notes-${stamp}.txt`
const pngName = `photo-${stamp}.png`
let workspaceId: string | null = null

test.beforeAll(() => {
  mkdirSync(join(home!, folder), { recursive: true })
  writeFileSync(join(home!, folder, txtName), ownTxt)
  writeFileSync(join(home!, folder, pngName), ownPng)
})

test.afterAll(async ({ browser, baseURL }) => {
  const context = await browser.newContext({ baseURL, ignoreHTTPSErrors: true, serviceWorkers: 'block' })
  const page = await context.newPage()
  try {
    await login(page, baseURL!)
    const { workspaces } = await rpc<{ workspaces: { workspace_id: string; title: string }[] }>(page, 'ws.list', {})
    // this run's, and any an interrupted run left
    for (const ws of workspaces.filter((w) => /^DV import [a-z0-9]+$/.test(w.title))) await rpc(page, 'ws.delete', { workspace_id: ws.workspace_id })
  } finally {
    await context.close()
    rmSync(join(home!, folder), { recursive: true, force: true })
  }
})

test('Files: two files of My Files into a new workspace, byte for byte', async ({ page, baseURL }) => {
  await login(page, baseURL!)
  await page.getByTestId('desktop-app-files').click()
  const files = page.getByTestId('window-files')
  await files.getByRole('cell', { name: folder, exact: true }).dblclick()
  await files.getByRole('cell', { name: txtName, exact: true }).click()
  await files.getByRole('cell', { name: pngName, exact: true }).click({ modifiers: ['ControlOrMeta'] })
  await files.getByRole('cell', { name: pngName, exact: true }).click({ button: 'right', modifiers: ['ControlOrMeta'] })
  const item = page.getByRole('menuitem', { name: /Import to AI Workspace…|导入到 AI 工作区…/ })
  await expect(item).toBeVisible()
  await page.screenshot({ path: test.info().outputPath('files-menu.png') })
  await item.click()

  const panel = panelOf(page)
  await expect(panel).toBeVisible({ timeout: 30_000 })
  await expect(panel.getByTestId('aiws-handover-loading')).toHaveCount(0, { timeout: 30_000 })
  await page.screenshot({ path: test.info().outputPath('panel-workspaces.png') })
  await panel.getByTestId('aiws-handover-new-workspace').click()
  const name = panel.getByTestId('aiws-handover-new-workspace-title')
  await expect(name).toHaveValue(`notes-${stamp}`)
  await name.fill(title)
  await panel.getByTestId('aiws-handover-create-import').click()
  await expect(panel).toHaveCount(0, { timeout: 60_000 })

  await expect.poll(() => workspaceTitled(page, title), { timeout: 60_000 }).not.toBeNull()
  workspaceId = await workspaceTitled(page, title)
  await expect(workspaceWindow(page, workspaceId!).getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', workspaceId!, { timeout: 60_000 })
  expect(sha256(await assetBytes(page, workspaceId!, txtName)), txtName).toBe(sha256(ownTxt))
  expect(sha256(await assetBytes(page, workspaceId!, pngName)), pngName).toBe(sha256(ownPng))
  await page.screenshot({ path: test.info().outputPath('files-landed.png') })
  const surfaces = (await entities(page, workspaceId!)).filter((e) => e.kind === 'surface')
  note({ type: 'Files → new workspace', description: `${workspaceId}: canvases ${surfaces.map((s) => `${s.entity_id} "${s.title}"`).join(', ')}` })
})

/** A new named session with the Agent, in the Desktop's MessageHub window. */
async function openAgentSession(page: Page, baseURL: string, name: string) {
  const agentDid = process.env.BUCKYOS_TEST_AGENT_DID || `did:web:jarvis.${new URL(baseURL).hostname}`
  await page.getByTestId('desktop-app-messagehub').click()
  const hub = page.getByTestId('window-messagehub')
  await expect(hub).toBeVisible({ timeout: 30_000 })
  await hub.getByTestId('hub-create-menu').click()
  await page.getByRole('menuitem', { name: 'New chat', exact: true }).click()
  const chooser = page.getByRole('dialog', { name: 'New chat' })
  await chooser.getByTestId('new-chat-search').fill(agentDid)
  await expect(chooser.getByRole('option', { selected: true })).toHaveAttribute('data-entity-id', agentDid)
  await chooser.getByRole('button', { name: 'Open', exact: true }).click()
  await expect(chooser).toHaveCount(0)
  await createNamedSession(page, name)
  return hub
}

test('chat: an attachment, read where it was received, into the workspace byte for byte', async ({ page, baseURL }) => {
  expect(workspaceId, 'the Files test made the workspace').not.toBeNull()
  const picture = gradientPng(480, 320, 7)
  const name = `chat-${stamp}.png`
  await login(page, baseURL!)
  const hub = await openAgentSession(page, baseURL!, `DV import ${stamp}`)
  await attachLocalFiles(page, { name, mimeType: 'image/png', buffer: picture })
  await page.locator('textarea').fill('DV import: no reply needed')
  await page.locator('textarea').press('Enter')
  const history = hub.getByTestId('conversation-history')
  await expect(history.getByTestId('delivery-status').first()).not.toHaveAttribute('data-status', 'sending', { timeout: 60_000 })
  const attachment = history.locator('[data-testid="attachment-file"], [data-testid="attachment-image"], [data-testid="attachment-media"]').filter({ hasText: name }).first()
  const shown = (await attachment.count()) ? attachment : history.getByRole('img', { name }).first()
  const row = shown.locator('xpath=ancestor::*[@data-message-id][1]')
  await row.hover()
  await row.getByTestId('message-actions').click()
  await page.screenshot({ path: test.info().outputPath('chat-more.png') })
  await page.getByTestId('message-import-aiws').click()
  await chooseCanvas(page, workspaceId!)
  await expect(workspaceWindow(page, workspaceId!).getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', workspaceId!, { timeout: 60_000 })
  expect(sha256(await assetBytes(page, workspaceId!, name)), name).toBe(sha256(picture))
})

test('HomeStation: a posted file into the workspace byte for byte', async ({ page, baseURL }) => {
  expect(workspaceId, 'the Files test made the workspace').not.toBeNull()
  const picture = gradientPng(520, 360, 9)
  const name = `post-${stamp}.png`
  await login(page, baseURL!)
  await openFromAllApps(page, 'homestation')
  const station = page.getByTestId('window-homestation')
  await expect(station.getByTestId('homestation')).toBeVisible({ timeout: 30_000 })
  await station.getByTestId('hs-publish-open').click()
  const text = `DV import post ${stamp}`
  await page.getByTestId('hs-publish-generic-file').setInputFiles([{ name, mimeType: 'image/png', buffer: picture }])
  await page.getByTestId('hs-publish-text').fill(text)
  await page.getByTestId('hs-publish-submit').click()
  await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible({ timeout: 120_000 })
  await station.getByTestId('hs-nav-more').click()
  await page.getByTestId('hs-nav-published').click()
  const post = station.getByTestId('hs-card').filter({ hasText: text })
  await expect(post.getByTestId('hs-publish-status')).toHaveAttribute('data-stage', 'published', { timeout: 120_000 })
  await post.hover()
  await post.getByTestId('hs-card-more').click()
  await page.screenshot({ path: test.info().outputPath('homestation-menu.png') })
  await page.getByTestId('hs-menu-import-aiws').click()
  await chooseCanvas(page, workspaceId!)
  await expect(workspaceWindow(page, workspaceId!).getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', workspaceId!, { timeout: 60_000 })
  expect(sha256(await assetBytes(page, workspaceId!, name)), name).toBe(sha256(picture))
})

/** More of the Preview shown on this page. */
async function moreOf(page: Page): Promise<Locator> {
  const preview = page.getByTestId('content-preview').last()
  await expect(preview).toHaveAttribute('data-status', 'ready', { timeout: 30_000 })
  await preview.hover()
  await preview.getByTestId('content-preview-more').click()
  return preview
}

test('T7: a Preview alone in a tab opens the workspace page, which reads the Zone file byte for byte', async ({ page, baseURL, context }) => {
  expect(workspaceId, 'the Files test made the workspace').not.toBeNull()
  const name = `tab-${stamp}.txt`
  const bytes = Buffer.from(`Opened alone in a tab ${stamp}\n${'xyz'.repeat(2000)}\n`)
  writeFileSync(join(home!, folder, name), bytes)
  const { loaded } = await login(page, baseURL!)
  const navigations: string[] = []
  context.on('page', (opened) => opened.on('framenavigated', (frame) => { if (frame === opened.mainFrame()) navigations.push(frame.url().slice(0, 120)) }))
  const address = `/app/preview${previewPath({ source: { kind: 'cyfs-path', path: `cyfs:///home/${adminUser}/${folder}/${name}` } } as Parameters<typeof previewPath>[0])!.slice(1)}`
  await page.goto(address)
  await moreOf(page)
  const entries = (await page.getByRole('menuitem').allTextContents()).map((t) => t.trim())
  note({ type: 'standalone Preview: More', description: entries.join(' | ') })
  await page.screenshot({ path: test.info().outputPath('standalone-more.png') })
  const [tab] = await Promise.all([
    context.waitForEvent('page', { timeout: 60_000 }),
    (async () => {
      await page.getByTestId('content-preview-menu-import-aiws').click()
      await chooseCanvas(page, workspaceId!)
    })(),
  ])
  const failures: string[] = []
  tab.on('console', (message) => { if (message.type() === 'error') failures.push(message.text()) })
  await expect(tab.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', workspaceId!, { timeout: 90_000 })
  note({ type: 'workspace page', description: `${tab.url()} · window.name ${await tab.evaluate(() => window.name)}` })
  note({ type: 'workspace page: builds and navigations', description: JSON.stringify({ loaded: loaded.filter((u) => u.includes('aiws-')), navigations }) })
  let landed: Buffer | null = null
  try {
    landed = await assetBytes(page, workspaceId!, name)
  } finally {
    await tab.screenshot({ path: test.info().outputPath('workspace-page.png') })
    const notice = await tab.locator('[role="alert"], [data-testid^="aiws-notice"]').allInnerTexts().catch(() => [])
    note({ type: 'workspace page: notices and errors', description: JSON.stringify({ notice, failures: failures.slice(0, 8) }) })
  }
  expect(sha256(landed!), name).toBe(sha256(bytes))
  expect(new URL(tab.url()).searchParams.get('import'), 'the import leaves the address').toBeNull()
})
