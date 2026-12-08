import { createHash } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { extname, join, resolve } from 'node:path'
import { crc32, deflateSync } from 'node:zlib'
import { expect, test, type Locator, type Page } from '@playwright/test'
import { attachLocalFiles, createNamedSession } from '../e2e/fixtures/messagehub'
import { pickZoneFolder, selectDialog, selectGoto } from '../e2e/fixtures/selectDialog'

/**
 * Handing content on (TODO #798, notepads/issue-798-content-delivery-entries-todo.md §7) on a real Zone:
 * "Save to My Files…" of a HomeStation picture, a chat attachment and an archive member lands the same bytes;
 * "Copy image" puts a PNG of the original pixels (long edge 4096 past ~16 MP) on the clipboard, from More and ⌘/Ctrl+C;
 * the picture drags out with a reference and a `DownloadURL` that yields the original; no entry says "Zone" or
 * "reference"; and what Files makes of the `obj://` reference the old "Copy file" wrote is recorded.
 *
 *   BUCKYOS_UI_DV_BASE_URL=https://test.buckyos.io BUCKYOS_DV_HOME=/opt/buckyos/data/home/devtest \
 *   [BUCKYOS_DV_LOCAL_DIST=<a `vite build --outDir` of this tree>] \
 *   pnpm exec playwright test --config=playwright.dv.config.ts tests/dv/content-delivery.spec.ts
 *
 * BUCKYOS_DV_HOME is the user's home on this machine: what was saved is read from there. BUCKYOS_DV_LOCAL_DIST serves
 * that build in place of the deployed Desktop (the backend stays the Zone's), so a change is checked before it is deployed.
 */

const adminUser = process.env.BUCKYOS_TEST_ADMIN_USER || 'devtest'
const adminPassword = process.env.BUCKYOS_TEST_ADMIN_PASSWORD || 'bucky2025'
const home = process.env.BUCKYOS_DV_HOME
const localDist = process.env.BUCKYOS_DV_LOCAL_DIST ? resolve(process.env.BUCKYOS_DV_LOCAL_DIST) : undefined
const stamp = Date.now().toString(36)
const folder = `DV798-${stamp}`

test.use({ viewport: { width: 1440, height: 900 }, serviceWorkers: 'block' })
test.skip(!home, 'Set BUCKYOS_DV_HOME to the user\'s home on this machine.')
test.setTimeout(240_000)

/** A finding for the TODO's acceptance record: kept on the test and printed. */
function note(finding: { type: string; description: string }) {
  test.info().annotations.push(finding)
  console.log(`[${finding.type}] ${finding.description}`)
}

const sha256 = (bytes: Buffer | Uint8Array) => createHash('sha256').update(bytes).digest('hex')

/** A PNG with a gradient (small for its size), `width` × `height`. */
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

/** Serves BUCKYOS_DV_LOCAL_DIST in place of the deployed Desktop; returns the name of its entry script. */
async function serveLocalBuild(page: Page, baseURL: string): Promise<string | null> {
  if (!localDist) return null
  const index = readFileSync(join(localDist, 'index.html'))
  const origin = new URL(baseURL).origin
  await page.route((url) => url.origin === origin, async (route) => {
    const request = route.request()
    const url = new URL(request.url())
    if (request.method() !== 'GET' || /^\/(kapi|ndm|sso|1\.0)(\/|$)/.test(url.pathname)) return route.continue()
    const file = join(localDist, decodeURIComponent(url.pathname))
    if (url.pathname !== '/' && file.startsWith(localDist + '/') && existsSync(file) && statSync(file).isFile()) {
      return route.fulfill({ body: readFileSync(file), contentType: TYPES[extname(file)] ?? 'application/octet-stream' })
    }
    if (request.resourceType() === 'document') {
      const response = await route.fetch({ maxRedirects: 0 })
      if (response.status() === 200 && /assets\/index-[\w-]+\.js/.test(await response.text())) return route.fulfill({ body: index, contentType: 'text/html' })
      return route.fulfill({ response })
    }
    return route.continue()
  })
  return /assets\/(index-[\w-]+\.js)/.exec(index.toString())?.[1] ?? null
}

async function login(page: Page, baseURL: string) {
  const entry = await serveLocalBuild(page, baseURL)
  const loaded: string[] = []
  page.on('request', (request) => { if (/\/assets\/index-[\w-]+\.js$/.test(request.url())) loaded.push(request.url()) })
  await page.goto('/')
  await expect(page.getByLabel('Username')).toBeVisible({ timeout: 30_000 })
  await page.getByLabel('Username').fill(adminUser)
  await page.getByLabel('Password').fill(adminPassword)
  await page.getByRole('button', { name: 'Sign In', exact: true }).click()
  await expect(page.getByRole('button', { name: 'BuckyOS', exact: true })).toBeVisible({ timeout: 30_000 })
  // The SSO callback's redirect is not routed: load the Desktop again so it is the local build.
  await page.goto('/')
  await expect(page.getByRole('button', { name: 'BuckyOS', exact: true })).toBeVisible({ timeout: 30_000 })
  if (entry) expect(loaded.some((url) => url.endsWith(entry)), `the local build ${entry} is what runs`).toBe(true)
}

/** The saved file in BUCKYOS_DV_HOME, once it is there. */
async function savedBytes(path: string): Promise<Buffer> {
  const file = join(home!, path)
  await expect.poll(() => existsSync(file) && statSync(file).size > 0, { timeout: 60_000, message: `${path} is saved` }).toBe(true)
  return readFileSync(file)
}

/** The open Preview: HomeStation and chat name their own (`hs-attachment-preview`, `messagehub-media-preview`). */
const previewOf = (page: Page) => page.locator('[data-testid="content-preview"], [data-testid="hs-attachment-preview"], [data-testid="messagehub-media-preview"]').last()

async function closePreview(page: Page) {
  await previewOf(page).focus()
  await page.keyboard.press('Escape')
  await expect(previewOf(page)).toHaveCount(0)
}

async function openMore(page: Page): Promise<string[]> {
  const preview = previewOf(page)
  await preview.hover()
  await preview.getByTestId('content-preview-more').click()
  const items = page.getByRole('menuitem')
  await expect(items.first()).toBeVisible()
  return (await items.allTextContents()).map((text) => text.trim())
}

/** Every entry that hands the content somewhere names where it goes (TODO §3): no "Zone", no "reference". */
function expectPlainWords(entries: string[]) {
  for (const entry of entries) expect(entry, entry).not.toMatch(/\bZone\b|reference/i)
}

/** The picture on the clipboard: its size, or the types there instead. */
async function clipboardPicture(page: Page): Promise<{ types: string[]; width?: number; height?: number }> {
  return page.evaluate(async () => {
    const [item] = await navigator.clipboard.read()
    if (!item.types.includes('image/png')) return { types: [...item.types] }
    const bitmap = await createImageBitmap(await item.getType('image/png'))
    return { types: [...item.types], width: bitmap.width, height: bitmap.height }
  })
}

async function copyPictureFromMore(page: Page) {
  await page.evaluate(() => navigator.clipboard.writeText('before'))
  await openMore(page)
  await page.getByTestId('content-preview-menu-copy-image').click()
  await expect(page.getByTestId('content-preview-menu-copy-image')).toHaveCount(0, { timeout: 30_000 })
  await expect(page.getByTestId('content-preview-failure')).toHaveCount(0)
}

/** Saves through the picker in save mode, into `folder` under the name given. */
async function saveInPicker(page: Page, name?: string) {
  const dialog = selectDialog(page)
  await expect(dialog).toBeVisible({ timeout: 30_000 })
  if (name) await dialog.getByTestId('select-name').fill(name)
  await selectGoto(dialog, `/home/${folder}`)
  await dialog.getByTestId('select-confirm').click()
  await expect(dialog).toHaveCount(0, { timeout: 60_000 })
}

/** The picture's drag-out data: the reference written and the bytes its `DownloadURL` yields. */
async function dragOut(page: Page, image: Locator) {
  const written = await image.evaluate((element) => {
    const transfer = new DataTransfer()
    element.dispatchEvent(new DragEvent('dragstart', { bubbles: true, cancelable: true, dataTransfer: transfer }))
    return { refs: transfer.getData('application/vnd.buckyos.content-refs+json'), download: transfer.getData('DownloadURL'), html: transfer.getData('text/html'), text: transfer.getData('text/plain'), uris: transfer.getData('text/uri-list') }
  })
  const [, , ...rest] = written.download.split(':')
  const href = rest.join(':')
  const bytes = await page.evaluate(async (href) => [...new Uint8Array(await (await fetch(href, { credentials: 'include' })).arrayBuffer())], href)
  return { ...written, href, bytes: Buffer.from(bytes) }
}

test.beforeAll(() => {
  mkdirSync(join(home!, folder), { recursive: true })
})

test('HomeStation: a posted picture saves byte for byte, copies as PNG, drags out its original; the old obj:// reference in Files', async ({ page, context, baseURL }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: new URL(baseURL!).origin })
  const small = gradientPng(1200, 800, 1)
  const large = gradientPng(4500, 4000, 2)
  const smallName = `dv798-small-${stamp}.png`
  const largeName = `dv798-large-${stamp}.png`
  await login(page, baseURL!)
  await page.goto('/homestation')
  await expect(page.getByTestId('homestation')).toBeVisible({ timeout: 30_000 })
  await page.getByTestId('hs-publish-open').click()
  const text = `DV798 pictures ${stamp}`
  await page.getByTestId('hs-publish-generic-file').setInputFiles([
    { name: smallName, mimeType: 'image/png', buffer: small },
    { name: largeName, mimeType: 'image/png', buffer: large },
  ])
  await page.getByTestId('hs-publish-text').fill(text)
  await page.getByTestId('hs-publish-submit').click()
  await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible({ timeout: 120_000 })
  await page.getByTestId('hs-nav-more').click()
  await page.getByTestId('hs-nav-published').click()
  const post = page.getByTestId('hs-card').filter({ hasText: text })
  await expect(post.getByTestId('hs-publish-status')).toHaveAttribute('data-stage', 'published', { timeout: 120_000 })

  // The card's own "Save to My Files…" (T6).
  const smallTile = post.locator(`[data-testid="hs-object-attachment"][data-name="${smallName}"]`)
  await smallTile.hover()
  await expect(smallTile.getByTestId('hs-attachment-save')).toHaveAccessibleName(`Save ${smallName} to My Files…`)
  await smallTile.getByTestId('hs-attachment-save').click()
  await saveInPicker(page, `card-${smallName}`)
  expect(sha256(await savedBytes(`${folder}/card-${smallName}`))).toBe(sha256(small))
  await expect(smallTile.getByTestId('hs-attachment-save')).toHaveAttribute('data-state', 'saved')

  // The same picture in Preview: save, copy image, its address, drag out.
  await smallTile.locator('img').click()
  const preview = previewOf(page)
  await expect(preview).toHaveAttribute('data-status', 'ready', { timeout: 30_000 })
  const entries = await openMore(page)
  note({ type: 'HomeStation picture: More', description: entries.join(' | ') })
  expectPlainWords(entries)
  await expect(page.getByTestId('content-preview-menu-copy-file')).toHaveCount(0)
  await page.getByTestId('content-preview-menu-save').click()
  await saveInPicker(page, `preview-${smallName}`)
  expect(sha256(await savedBytes(`${folder}/preview-${smallName}`))).toBe(sha256(small))

  await copyPictureFromMore(page)
  expect(await clipboardPicture(page)).toEqual({ types: ['image/png'], width: 1200, height: 800 })
  await page.evaluate(() => navigator.clipboard.writeText('before'))
  await preview.focus()
  await page.keyboard.press('ControlOrMeta+c')
  await expect.poll(async () => (await clipboardPicture(page)).width).toBe(1200)

  await openMore(page)
  const copySource = page.getByTestId('content-preview-menu-copy-source')
  const addressKind = await copySource.getAttribute('data-kind')
  const addressLabel = (await copySource.textContent())?.trim()
  await copySource.click()
  const address = await page.evaluate(() => navigator.clipboard.readText())
  note({ type: 'HomeStation picture: address', description: `${addressLabel} (${addressKind}): ${address}` })

  const image = preview.getByTestId('content-preview-image')
  await expect(image).toHaveAttribute('data-draggable', 'true')
  const dragged = await dragOut(page, image)
  note({ type: 'HomeStation picture: drag-out', description: `refs ${dragged.refs} · uri-list ${dragged.uris} · DownloadURL ${dragged.download.replace(/([?&](token|auth)[^&]*)/g, '$1…').slice(0, 160)}` })
  expect(sha256(dragged.bytes), 'DownloadURL yields the original').toBe(sha256(small))
  expect(JSON.parse(dragged.refs).items).toHaveLength(1)

  // The large one: copied with its long edge at 4096.
  await closePreview(page)
  await post.locator(`[data-testid="hs-object-attachment"][data-name="${largeName}"]`).locator('img').click()
  await expect(previewOf(page)).toHaveAttribute('data-status', 'ready', { timeout: 60_000 })
  await copyPictureFromMore(page)
  const copiedLarge = await clipboardPicture(page)
  expect(copiedLarge.types).toEqual(['image/png'])
  expect(Math.max(copiedLarge.width!, copiedLarge.height!)).toBe(4096)
  expect(copiedLarge.height).toBe(Math.round(4000 * 4096 / 4500))
  await closePreview(page)

  // #798: the reference the old "Copy file" wrote (the same item the drag carries), pasted into Files.
  await page.goto('/')
  await page.getByTestId('desktop-app-files').click()
  const files = page.getByTestId('window-files')
  await files.getByRole('cell', { name: folder, exact: true }).dblclick()
  await expect(files.getByRole('cell', { name: `card-${smallName}`, exact: true })).toBeVisible({ timeout: 30_000 })
  await files.getByRole('cell', { name: `card-${smallName}`, exact: true }).click()
  await files.evaluate((_, data) => {
    const transfer = new DataTransfer()
    for (const [type, value] of Object.entries(data)) if (value) transfer.setData(type, value)
    document.dispatchEvent(new ClipboardEvent('paste', { bubbles: true, cancelable: true, clipboardData: transfer }))
  }, { 'application/vnd.buckyos.content-refs+json': dragged.refs, 'text/html': dragged.html, 'text/plain': dragged.text, 'text/uri-list': dragged.uris })
  const pastedName = JSON.parse(dragged.refs).items[0]?.hints?.name as string | undefined
  const outcome = await Promise.race([
    files.getByRole('cell', { name: new RegExp(`^${(pastedName ?? smallName).replace(/[.*+?^${}()|[\]\\]/g, '\\$&').replace(/\\\.png$/, '')}( \\(\\d+\\)| copy)?\\.png`) }).first().waitFor({ timeout: 45_000 }).then(() => 'a file appeared'),
    page.getByRole('alert').first().waitFor({ timeout: 45_000 }).then(async () => `alert: ${await page.getByRole('alert').first().innerText()}`),
    // a copy task that failed: Files' copy-task panel names the item and why
    page.getByText(/\d+ succeeded · [1-9]\d* failed/).first().waitFor({ timeout: 45_000 }).then(async () => `copy task: ${(await page.getByText(/\d+ succeeded · [1-9]\d* failed/).first().locator('xpath=..').innerText()).replace(/\s+/g, ' ')}`),
    page.getByRole('dialog').first().waitFor({ timeout: 45_000 }).then(async () => `dialog: ${await page.getByRole('dialog').first().innerText()}`),
  ]).catch((error: unknown) => `nothing within 45 s (${error instanceof Error ? error.message.split('\n')[0] : String(error)})`)
  await page.waitForTimeout(3000)
  const listed = existsSync(join(home!, folder)) ? execFileSync('ls', ['-la', join(home!, folder)], { encoding: 'utf8' }) : ''
  note({ type: '#798 obj:// pasted into Files', description: `${outcome}\n${listed}` })
  await page.screenshot({ path: test.info().outputPath('files-after-obj-paste.png') })
})

/** A new named session with the Agent (it may answer; nothing here waits for it). */
async function openAgentSession(page: Page, baseURL: string, title: string) {
  const agentDid = process.env.BUCKYOS_TEST_AGENT_DID || `did:web:jarvis.${new URL(baseURL).hostname}`
  await page.goto('/messagehub')
  await page.getByTestId('hub-create-menu').click()
  await page.getByRole('menuitem', { name: 'New chat', exact: true }).click()
  const chooser = page.getByRole('dialog', { name: 'New chat' })
  await chooser.getByTestId('new-chat-search').fill(agentDid)
  await expect(chooser.getByRole('option', { selected: true })).toHaveAttribute('data-entity-id', agentDid)
  await chooser.getByRole('button', { name: 'Open', exact: true }).click()
  await expect(chooser).toHaveCount(0)
  await createNamedSession(page, title)
}

test('chat: an attachment saves from its bubble and from Preview byte for byte', async ({ page, baseURL }) => {
  const picture = gradientPng(640, 480, 3)
  const name = `dv798-chat-${stamp}.png`
  await login(page, baseURL!)
  await openAgentSession(page, baseURL!, `DV798 ${stamp}`)
  await attachLocalFiles(page, { name, mimeType: 'image/png', buffer: picture })
  await page.locator('textarea').fill('DV798: no reply needed')
  await page.locator('textarea').press('Enter')
  const history = page.getByTestId('conversation-history')
  await expect(history.getByTestId('delivery-status').first()).not.toHaveAttribute('data-status', 'sending', { timeout: 60_000 })

  const media = history.locator(`[data-testid="attachment-file"], [data-testid="attachment-image"], [data-testid="attachment-media"]`).filter({ hasText: name }).first()
  const save = history.getByRole('button', { name: `Save ${name} to My Files`, exact: true }).first()
  await save.scrollIntoViewIfNeeded()
  await save.click()
  await saveInPicker(page, `bubble-${name}`)
  expect(sha256(await savedBytes(`${folder}/bubble-${name}`))).toBe(sha256(picture))

  // Opened large: the same "Save to My Files…" (T5).
  const thumb = (await media.count()) ? media : history.getByRole('img', { name }).first()
  await thumb.click()
  const preview = previewOf(page)
  await expect(preview).toHaveAttribute('data-status', 'ready', { timeout: 30_000 })
  const entries = await openMore(page)
  note({ type: 'chat picture: More', description: entries.join(' | ') })
  expectPlainWords(entries)
  await page.getByTestId('content-preview-menu-save').click()
  await saveInPicker(page, `preview-${name}`)
  expect(sha256(await savedBytes(`${folder}/preview-${name}`))).toBe(sha256(picture))
})

test('archive: a member of a zip received in chat saves into a folder I pick byte for byte', async ({ page, baseURL }) => {
  // In Files a zip is browsed as a folder of my own files ("Copy to…"); a zip opened in Preview, as one received in a
  // chat, saves its members with "Save to My Files…" (T3).
  const picture = gradientPng(800, 600, 4)
  const source = join(test.info().outputPath(), 'photo.png')
  mkdirSync(test.info().outputPath(), { recursive: true })
  writeFileSync(source, picture)
  const zip = `pack-${stamp}.zip`
  const zipPath = join(test.info().outputPath(), zip)
  execFileSync('python3', ['-I', '-c', 'import sys, zipfile\nwith zipfile.ZipFile(sys.argv[1], "w") as z: z.write(sys.argv[2], "pics/photo.png")', zipPath, source])
  mkdirSync(join(home!, folder, 'out'), { recursive: true })
  await login(page, baseURL!)
  await openAgentSession(page, baseURL!, `DV798 zip ${stamp}`)
  await attachLocalFiles(page, { name: zip, mimeType: 'application/zip', buffer: readFileSync(zipPath) })
  await page.locator('textarea').fill('DV798: no reply needed')
  await page.locator('textarea').press('Enter')
  const history = page.getByTestId('conversation-history')
  await expect(history.getByTestId('delivery-status').first()).not.toHaveAttribute('data-status', 'sending', { timeout: 60_000 })
  await history.getByTestId('attachment-file').filter({ hasText: zip }).first().getByRole('button', { name: new RegExp(`^${zip.replace('.', '\\.')} `) }).click()
  const archive = page.getByTestId('archive-preview').last()
  await expect(archive).toBeVisible({ timeout: 30_000 })
  await archive.getByRole('cell', { name: 'pics', exact: true }).dblclick()
  await archive.getByRole('cell', { name: 'photo.png', exact: true }).dblclick()
  const preview = previewOf(page)
  await expect(preview).toHaveAttribute('data-status', 'ready', { timeout: 30_000 })
  const entries = await openMore(page)
  note({ type: 'archive member: More', description: entries.join(' | ') })
  expectPlainWords(entries)
  await page.getByTestId('content-preview-menu-save').click()
  await pickZoneFolder(selectDialog(page), `/home/${folder}/out`)
  expect(sha256(await savedBytes(`${folder}/out/photo.png`))).toBe(sha256(picture))
})
