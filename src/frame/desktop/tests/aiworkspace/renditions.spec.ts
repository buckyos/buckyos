/* Renditions instead of originals (Preview 用途档 TODO 第二期, notepads/preview-renditions-todo.md §1.2 items 2, 3, 5, 6,
 * 8, 11): apart from the viewer, AI Workspace shows the Preview Pipeline's still for the size shown and plays the inline
 * rendition, and does not download the original. The Pipeline is the mock Desktop's: `window.__mockPreviewPlans` makes
 * it serve a still (a 640 × 360 PNG) or an inline clip (a WebM) for a file name; the original stands in where the
 * Pipeline cannot help (a picture of at most 256 KiB). Whether an original was downloaded is read off the requests: the
 * asset route `/asset/<workspace>/<object>`, a stream address (`asset.stream_url`, `/stream/<token>`). */

import { randomBytes } from 'node:crypto'
import { deflateSync } from 'node:zlib'
import type { Page, Request } from '@playwright/test'
import { openApp, openCanvas, setCanvasMode, openWorkspace, test, expect, type Api } from './fixtures'

const ALICE = 'tok-alice'
// eslint-disable-next-line @typescript-eslint/no-explicit-any
type J = any
type Ws = { workspace_id: string; epoch: string }

const CRC = Array.from({ length: 256 }, (_, n) => { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c >>> 0 })
function crc32(b: Buffer): number { let c = 0xffffffff; for (const x of b) c = CRC[(c ^ x) & 0xff] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0 }
function chunk(type: string, data: Buffer): Buffer {
  const len = Buffer.alloc(4); len.writeUInt32BE(data.length)
  const body = Buffer.concat([Buffer.from(type, 'ascii'), data])
  const crc = Buffer.alloc(4); crc.writeUInt32BE(crc32(body))
  return Buffer.concat([len, body, crc])
}
/** A PNG of `w` × `h` RGB pixels: noise (it does not compress, so 360 × 360 is ~390 KB) or one colour. */
function png(w: number, h: number, noise: boolean): Buffer {
  const ihdr = Buffer.alloc(13); ihdr.writeUInt32BE(w, 0); ihdr.writeUInt32BE(h, 4); ihdr[8] = 8; ihdr[9] = 2
  const rows = noise ? randomBytes((w * 3 + 1) * h) : Buffer.alloc((w * 3 + 1) * h, 0x80)
  for (let y = 0; y < h; y++) rows[y * (w * 3 + 1)] = 0
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk('IHDR', ihdr), chunk('IDAT', deflateSync(rows)), chunk('IEND', Buffer.alloc(0))])
}
const BIG = () => png(360, 360, true)
const SMALL = () => png(24, 16, false)
/** A one-pixel GIF (the mock Pipeline does not look inside). */
const GIF = () => Buffer.from('R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7', 'base64')

/** What the page asks of the service: the asset route, stream addresses (`asset.stream_url` and `/stream/`). */
function watchRequests(page: Page) {
  const seen: { url: string; body: string }[] = []
  page.on('request', (request: Request) => seen.push({ url: request.url(), body: request.postData() ?? '' }))
  return {
    /** The original of `objectId` was downloaded through the asset route. */
    downloaded: (ws: Ws, objectId: string) => seen.some((r) => r.url.includes(`/asset/${ws.workspace_id}/${objectId}`)),
    /** A stream address of `objectId` was asked for, or any stream was read. */
    streamed: (objectId: string) => seen.some((r) => r.body.includes('asset.stream_url') && r.body.includes(objectId)),
    streamRead: () => seen.some((r) => r.url.includes('/stream/st_')),
  }
}

async function plans(page: Page, served: Record<string, string[]>) {
  await page.addInitScript((value) => { (window as unknown as { __mockPreviewPlans: Record<string, string[]> }).__mockPreviewPlans = value }, served)
}

/** A sibling order key from an id (base-36 digits, not ending in 0). */
const key = (lead: string, id: string) => `${lead}${id.toLowerCase().replace(/[^a-z0-9]/g, '')}z`

async function asset(api: Api, ws: Ws, id: string, name: string, bytes: Buffer, extra: J = {}): Promise<string> {
  const up = await api.uploadAsset(ALICE, ws.workspace_id, bytes)
  const made = await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: id, type_id: 'buckyos.asset-ref', parent_id: 'free-content', order_key: key('a', id), payload: { object_id: up.object_id, file_name: name, ...extra } }])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return up.object_id as string
}

async function block(api: Api, ws: Ws, id: string, source: string, at: { x: number; y: number; w: number; h: number }) {
  const made = await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: 'free', order_key: key('b', id), placement: at,
    payload: { view: { type: 'asset', version: 1 }, source_ref: { entity_id: source } } }])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
}

const natural = (page: Page, testId: string, within: string) => page.getByTestId(within).getByTestId(testId).evaluate((img: HTMLImageElement) => (img.complete ? img.naturalWidth : 0))

test('RD-01 a picture Block shows the Pipeline\'s still for its size and never downloads the original; a small picture is its own still', async ({ page, api }) => {
  const ws = await api.freeCanvas(ALICE, `rd-01 ${Date.now()}`)
  const big = await asset(api, ws, 'big', 'big.png', BIG())
  const small = await asset(api, ws, 'small', 'small.png', SMALL())
  await block(api, ws, 'c-big', 'big', { x: 40, y: 40, w: 300, h: 300 })
  await block(api, ws, 'c-small', 'small', { x: 400, y: 40, w: 240, h: 160 })
  await plans(page, { 'big.png': ['thumbnail'], 'small.png': ['thumbnail'] })
  const requests = watchRequests(page)
  await openCanvas(page, ALICE, ws.workspace_id)

  const bigView = page.getByTestId('aiws-canvas-block-c-big')
  await expect(bigView.getByTestId('aiws-asset-image')).toHaveAttribute('data-via', 'pipeline')
  // the mock Pipeline's still (640 × 360), not the 360 × 360 original
  await expect.poll(() => natural(page, 'aiws-asset-image', 'aiws-canvas-block-c-big')).toBe(640)
  expect(await page.evaluate(() => (window as unknown as { __mockPreviewWork?: Record<string, number> }).__mockPreviewWork?.['big.png'] ?? 0)).toBeGreaterThan(0)
  // a picture of at most 256 KiB stands in for its own still (kept sharp and transparent)
  const smallView = page.getByTestId('aiws-canvas-block-c-small')
  await expect(smallView.getByTestId('aiws-asset-image')).toHaveAttribute('data-via', 'direct')
  await expect.poll(() => natural(page, 'aiws-asset-image', 'aiws-canvas-block-c-small')).toBe(24)
  expect(requests.downloaded(ws, small)).toBe(true)
  expect(requests.downloaded(ws, big)).toBe(false)

  // the viewer is where the original is read: the preview of the picture
  await setCanvasMode(page, 'view')
  await bigView.dblclick()
  await expect(page.getByTestId('aiws-media-preview')).toBeVisible()
  await expect.poll(() => requests.downloaded(ws, big)).toBe(true)
})

test('RD-02 an animated GIF shows its first frame and plays its inline rendition over it while on screen, not with reduced motion', async ({ page, api }) => {
  const ws = await api.freeCanvas(ALICE, `rd-02 ${Date.now()}`)
  const gif = await asset(api, ws, 'anim', 'anim.gif', GIF())
  await block(api, ws, 'c-anim', 'anim', { x: 60, y: 60, w: 320, h: 180 })
  await plans(page, { 'anim.gif': ['thumbnail'] })
  const requests = watchRequests(page)
  await openCanvas(page, ALICE, ws.workspace_id)
  const view = page.getByTestId('aiws-canvas-block-c-anim')
  await expect(view.getByTestId('aiws-asset-image')).toHaveAttribute('data-via', 'pipeline')
  await expect(view.locator('.aiws-media')).toHaveAttribute('data-clip', 'ready')
  const clip = view.getByTestId('aiws-media-clip')
  await expect(clip).toBeVisible()
  expect(await clip.evaluate((v: HTMLVideoElement) => v.muted && v.loop)).toBe(true)
  // laid over the still, in the same box
  const still = (await view.getByTestId('aiws-asset-image').boundingBox())!
  const over = (await clip.boundingBox())!
  expect(Math.abs(over.x - still.x) + Math.abs(over.width - still.width)).toBeLessThan(2)
  expect(requests.downloaded(ws, gif)).toBe(false)
  // the person prefers reduced motion: the still only
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await expect(clip).toHaveCount(0)
  await expect(view.getByTestId('aiws-asset-image')).toBeVisible()
})

/** A TV screen (控件机制 examples) broadcasting `name`, playing from 0. */
async function tvWith(api: Api, ws: Ws, def: string, tv: string, at: { x: number; y: number }, name: string, bytes: Buffer, now: number) {
  const up = await api.uploadAsset(ALICE, ws.workspace_id, bytes)
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: tv, type_id: 'buckyos.container', parent_id: 'free', order_key: `t${tv}`, placement: { x: at.x, y: at.y, w: 'auto', h: 'auto' },
      payload: { kind: 'composite', def_ref: { entity_id: def }, config: { broadcast: { pos_ms: 0, at_ms: now, playing: true }, loop: true } } },
    { op: 'entity.create', entity_id: `${tv}-v`, type_id: 'buckyos.asset-ref', parent_id: 'free-content', order_key: `v${tv}`, payload: { object_id: up.object_id, file_name: name } },
    { op: 'entity.create', entity_id: `${tv}-c`, type_id: 'buckyos.cell', parent_id: tv, order_key: 'a', placement: { x: 'auto', y: 'auto', w: 320, h: 180 },
      payload: { view: { type: 'asset' }, source_ref: { entity_id: `${tv}-v` }, slot: 'screen' } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return up.object_id as string
}

test('RD-03 a broadcast video plays the inline rendition, not the original; without one the poster stays until the viewer asks for the original', async ({ page, api }) => {
  const ws = await api.freeCanvas(ALICE, `rd-03 ${Date.now()}`)
  const built = await api.build(ALICE, ws.workspace_id, 'control-examples/controls/tv-screen')
  const now = (await api.rpc(ALICE, 'ws.time', {})).server_ms as number
  // the bytes do not matter to the mock Pipeline: the name says what it serves (`.ogv` has no inline clip there)
  const played = await tvWith(api, ws, built.def_entity_id, 'tv', { x: 40, y: 40 }, 'clip.webm', randomBytes(4096), now)
  const plain = await tvWith(api, ws, built.def_entity_id, 'tv2', { x: 640, y: 40 }, 'clip.ogv', randomBytes(4096), now)
  const requests = watchRequests(page)
  await openCanvas(page, ALICE, ws.workspace_id)

  const inline = page.locator('.aiws-broadcast').filter({ has: page.getByTestId('aiws-broadcast-tv-v') })
  await expect(inline).toHaveAttribute('data-rendition', 'ready')
  await expect.poll(() => page.getByTestId('aiws-broadcast-tv-v').evaluate((v: HTMLVideoElement) => v.currentSrc || v.src)).toMatch(/^blob:/)
  // following the broadcast: it plays (muted) by itself
  await expect.poll(() => page.getByTestId('aiws-broadcast-tv-v').evaluate((v: HTMLVideoElement) => !v.paused && v.muted)).toBe(true)

  // no inline rendition: the poster (a film icon: this one has none), nothing plays, the original is not asked for …
  const fallback = page.locator('.aiws-broadcast[data-rendition="unavailable"]')
  await expect(fallback).toHaveCount(1)
  await expect(page.getByTestId('aiws-broadcast-tv2-v')).toHaveCount(0)
  expect(requests.streamed(played)).toBe(false)
  expect(requests.streamed(plain)).toBe(false)
  expect(requests.downloaded(ws, played) || requests.downloaded(ws, plain)).toBe(false)
  // … until this viewer taps "play the original"
  await fallback.getByTestId('aiws-broadcast-original').click()
  await expect(page.locator('.aiws-broadcast[data-rendition="original"]')).toHaveCount(1)
  await expect(page.getByTestId('aiws-broadcast-tv2-v')).toHaveAttribute('src', /\/stream\/st_/)
  expect(requests.streamed(plain)).toBe(true)
  expect(requests.streamed(played)).toBe(false)
})

test('RD-04 a directory\'s rows show stills of pictures and videos once on screen, a small picture its own, and download no original', async ({ page, api }) => {
  const ws = await api.freeCanvas(ALICE, `rd-04 ${Date.now()}`)
  const up = async (bytes: Buffer) => (await api.uploadAsset(ALICE, ws.workspace_id, bytes)).object_id as string
  const big = await up(BIG())
  const video = await up(randomBytes(4096))
  const small = await up(SMALL())
  const made = await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: 'pics', type_id: 'buckyos.dir', parent_id: 'data', order_key: 'a', name: 'Pictures', payload: { members: {
    'big.png': { kind: 'file', object_id: big }, 'clip.mp4': { kind: 'file', object_id: video }, 'small.png': { kind: 'file', object_id: small },
  } } }])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await plans(page, { 'big.png': ['thumbnail'] })
  const requests = watchRequests(page)
  await openWorkspace(page, ALICE, ws.workspace_id)
  if (await page.getByTestId('aiws-top-sources').isVisible()) await page.getByTestId('aiws-top-sources').click()
  if (!await page.getByTestId('aiws-detail-pics').isVisible()) await page.getByTestId('aiws-tree-pics').click()
  await expect(page.getByTestId('aiws-directory')).toBeVisible()
  const thumb = (name: string) => page.locator(`[data-testid="aiws-directory-member"][data-name="${name}"] .aiws-dir-thumb`)
  for (const name of ['big.png', 'clip.mp4', 'small.png']) await expect(thumb(name)).toHaveAttribute('data-thumb', 'ready')
  const width = (name: string) => thumb(name).locator('img').evaluate((img: HTMLImageElement) => (img.complete ? img.naturalWidth : 0))
  await expect.poll(() => width('big.png')).toBe(640)
  await expect.poll(() => width('clip.mp4')).toBe(640)
  await expect.poll(() => width('small.png')).toBe(24)
  expect(requests.downloaded(ws, big)).toBe(false)
  expect(requests.downloaded(ws, video)).toBe(false)
})

test('RD-05 a home card\'s cover is the Pipeline\'s still for the card, not the original', async ({ page, api }) => {
  const tag = `rd5${Date.now().toString(36)}`
  const ws = await api.freeCanvas(ALICE, `${tag} cover`)
  const up = await api.uploadAsset(ALICE, ws.workspace_id, BIG())
  expect((await api.commit(ALICE, ws, [{ op: 'entity.set_props', entity_id: 'root', key: 'config', props: { cover: { object_id: up.object_id } } }])).status).toBe('accepted')
  // a cover has no file name: its source is named `cover`
  await plans(page, { cover: ['thumbnail'] })
  const requests = watchRequests(page)
  await openApp(page, ALICE)
  await page.getByTestId('aiws-home-search').fill(tag)
  const cover = page.locator(`[data-testid="aiws-workspace-card"][data-workspace-id="${ws.workspace_id}"]`).getByTestId('aiws-home-cover')
  await expect(cover).toHaveAttribute('data-cover', 'shown')
  await expect.poll(() => cover.getByTestId('aiws-home-cover-picture').evaluate((img: HTMLImageElement) => (img.complete ? img.naturalWidth : 0))).toBe(640)
  expect(requests.downloaded(ws, up.object_id)).toBe(false)
})

/** An HTML Block of host API `api` bound to `pic` (a picture) and `anim` (a GIF) that asks for renditions and writes
 * the answers on its page. */
function probe(api: number) {
  return {
    html: '<div id="out">…</div>',
    api_version: api,
    js: `aiws.ready();
(async function(){
  var o = document.getElementById('out');
  var box = { purpose: 'thumbnail', width: 120, height: 120 };
  var thumb = await aiws.mediaUrl('pic', null, box);
  var bytes = await aiws.input('pic').bytes(box);
  var inlineGif = await aiws.mediaUrl('anim', null, { purpose: 'inline' });
  var inlinePic = await aiws.mediaUrl('pic', null, { purpose: 'inline' });
  var original = await aiws.mediaUrl('pic');
  var width = thumb ? await new Promise(function(r){ var i = new Image(); i.onload = function(){ r(i.naturalWidth); }; i.onerror = function(){ r(-1); }; i.src = thumb; }) : null;
  o.dataset.thumb = String(thumb); o.dataset.width = String(width); o.dataset.bytes = String(bytes ? bytes.length : null);
  o.dataset.inlineGif = String(inlineGif); o.dataset.inlinePic = String(inlinePic); o.dataset.original = String(original);
  o.dataset.done = 'true';
})();`,
  }
}

test('RD-06 host API 7: aiws.mediaUrl / bytes give a still for a box and the inline rendition (null without one); a definition of API 6 still gets the original', async ({ page, api }) => {
  const ws = await api.freeCanvas(ALICE, `rd-06 ${Date.now()}`)
  const bigBytes = BIG()
  const big = await asset(api, ws, 'pic', 'big.png', bigBytes)
  await asset(api, ws, 'anim', 'anim.gif', GIF())
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'd7', type_id: 'buckyos.block-def', parent_id: 'data', order_key: 'd7', payload: { def_id: 'probe-7', kind: 'html', title: 'Probe 7', allow_no_source: true, html: probe(7) } },
    { op: 'entity.create', entity_id: 'd6', type_id: 'buckyos.block-def', parent_id: 'data', order_key: 'd6', payload: { def_id: 'probe-6', kind: 'html', title: 'Probe 6', allow_no_source: true, html: probe(6) } },
    { op: 'entity.create', entity_id: 'p7', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'p7', placement: { x: 40, y: 40, w: 300, h: 160 },
      payload: { view: { type: 'html' }, def_ref: { entity_id: 'd7' }, bindings: { pic: { entity_id: 'pic' }, anim: { entity_id: 'anim' } } } },
    { op: 'entity.create', entity_id: 'p6', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'p6', placement: { x: 400, y: 40, w: 300, h: 160 },
      payload: { view: { type: 'html' }, def_ref: { entity_id: 'd6' }, bindings: { pic: { entity_id: 'pic' }, anim: { entity_id: 'anim' } } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await plans(page, { 'big.png': ['thumbnail'] })
  const requests = watchRequests(page)
  await openCanvas(page, ALICE, ws.workspace_id)
  const toggle = page.getByTestId('aiws-run-toggle')
  if ((await toggle.getAttribute('data-interactive')) !== 'true') await toggle.click()
  const run = async (cell: string) => {
    await page.getByTestId(`aiws-html-start-${cell}`).click()
    // a definition written in the document may ask first (not trusted by a manager)
    const untrusted = page.getByTestId(`aiws-html-run-untrusted-${cell}`)
    await expect(page.getByTestId(`aiws-html-active-${cell}`).or(untrusted)).toBeVisible()
    if (await untrusted.isVisible()) await untrusted.click()
    const out = page.getByTestId(`aiws-html-active-${cell}`).frameLocator('.aiws-html-frame').locator('#out')
    await expect(out).toHaveAttribute('data-done', 'true', { timeout: 30_000 })
    return out
  }

  const v7 = await run('p7')
  await expect(v7).toHaveAttribute('data-thumb', /^blob:/)
  await expect(v7).toHaveAttribute('data-width', '640')
  expect(Number(await v7.getAttribute('data-bytes'))).not.toBe(bigBytes.length)
  await expect(v7).toHaveAttribute('data-inline-gif', /^blob:/)
  await expect(v7).toHaveAttribute('data-inline-pic', 'null')
  await expect(v7).toHaveAttribute('data-original', /\/stream\/st_/)
  // the original was asked for only by the call without options
  expect(requests.downloaded(ws, big)).toBe(false)

  // API 6: the options are not part of it — the original, as before
  const v6 = await run('p6')
  await expect(v6).toHaveAttribute('data-thumb', /\/stream\/st_/)
  await expect(v6).toHaveAttribute('data-bytes', String(bigBytes.length))
  await expect(v6).toHaveAttribute('data-inline-gif', /\/stream\/st_/)
})
