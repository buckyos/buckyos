import { readFile } from 'node:fs/promises'
import { resolve } from 'node:path'
import { expect, test, type Locator, type Page, type Route } from '@playwright/test'
import type { HomeStationFileSourceValue } from '../../../src/app/homestation/media'
import { fid } from '../../../src/app/homestation/mock/data'

const videoFixture = resolve(import.meta.dirname, '../../../../../../test/jarvis_media_dv/assets/video_fresh.mp4')
const videoIds = [fid('bob-assistant-tutorial.mp4'), fid('alice-setup-demo.mp4'), fid('sarah-studio-timelapse.mp4')]

function trackErrors(page: Page) {
  const errors: string[] = []
  page.on('console', message => {
    if (message.type() === 'error') errors.push(message.text())
  })
  page.on('pageerror', error => errors.push(error.message))
  return errors
}

const card = (page: Page, text: string) => page.getByTestId('hs-card').filter({ hasText: text })
const othersCard = (page: Page, text: string) => card(page, text).filter({ hasNot: page.locator('[data-reason="own"]') })

async function openHomeStation(page: Page) {
  await page.goto('/homestation')
  await expect(page.getByTestId('hs-card').first()).toBeVisible()
}

async function scrollToCard(page: Page, target: Locator) {
  const scroll = page.getByTestId('hs-feed-scroll')
  await expect.poll(async () => {
    if ((await target.count()) > 0) return true
    await scroll.evaluate(element => element.scrollTo(0, element.scrollHeight))
    return false
  }, { timeout: 15_000, intervals: [250] }).toBe(true)
  await target.first().scrollIntoViewIfNeeded()
  return target.first()
}

type Clip = 'ready' | 'slow' | 'none'

const clipPath = (id: string) => `/home/fixture/clips/${encodeURIComponent(id)}.mp4`

/**
 * The seeded videos get real MP4 bytes with single-range answers like the content route, read the way
 * Preview reads them (as homestation.video.spec.ts does). Their inline clips (`purpose: 'inline'`) are
 * the same bytes at another address: `ready` at once, `slow` while `window.__clipsReady` is not set,
 * `none` where the node has no Pipeline. Returns the original reads.
 */
async function serveVideos(page: Page, clip: Clip = 'ready') {
  const bytes = await readFile(videoFixture)
  const originals: string[] = []
  const serve = (route: Route) => {
    const range = route.request().headers().range?.match(/bytes=(\d+)-(\d*)/)
    if (!range) return route.fulfill({ body: bytes, contentType: 'video/mp4', headers: { 'Accept-Ranges': 'bytes' } })
    const start = Number(range[1])
    const end = range[2] ? Math.min(Number(range[2]), bytes.length - 1) : bytes.length - 1
    return route.fulfill({ status: 206, body: bytes.subarray(start, end + 1), contentType: 'video/mp4', headers: { 'Accept-Ranges': 'bytes', 'Content-Range': `bytes ${start}-${end}/${bytes.length}` } })
  }
  await page.route(url => videoIds.some(id => decodeURIComponent(url.pathname).endsWith(`/objects/${id}/content`)), route => {
    originals.push(decodeURIComponent(new URL(route.request().url()).pathname))
    return serve(route)
  })
  await page.route(url => url.pathname.startsWith('/home/fixture/clips/'), serve)
  await page.evaluate(async ({ ids, clip, clips }) => {
    const sources = '/src/components/preview/hostSources.ts'
    const { previewSourceResolverFor, registerPreviewSourceResolver } = await import(sources) as typeof import('../../../src/components/preview/hostSources')
    const resolver = previewSourceResolverFor('homestation-file')!
    registerPreviewSourceResolver('homestation-file', {
      resolvePreviewSource(source, options) {
        const value = (source as { value: HomeStationFileSourceValue }).value
        return resolver.resolvePreviewSource(ids.includes(value.objId) ? {
          ...source,
          value: { ...value, name: value.file!.name, url: `/home/fixture/objects/${encodeURIComponent(value.objId)}/content` },
        } : source, options)
      },
    })
    const providers = '/src/components/preview/provider.ts'
    const { ensurePreviewProvider, registerPreviewProvider } = await import(providers) as typeof import('../../../src/components/preview/provider')
    const base = await ensurePreviewProvider()
    const done = (objId: string) => ({ workKey: `clip:${objId}`, state: 'completed' as const, result: { resultType: 'video' as const, mediaType: 'video/mp4', readRef: { kind: 'url' as const, url: clips[ids.indexOf(objId)] } } })
    const ready = () => clip === 'ready' || (window as { __clipsReady?: boolean }).__clipsReady === true
    registerPreviewProvider({
      ...base,
      async ensurePreviewWork(request) {
        const objId = (request.source.originalSource as { value?: { objId?: string } }).value?.objId
        if (request.targetProfile.purpose !== 'inline' || !objId || !ids.includes(objId)) return base.ensurePreviewWork(request)
        if (clip === 'none') return { kind: 'unsupported', reason: 'no-pipeline' }
        return ready() ? done(objId) : { workKey: `clip:${objId}`, state: 'processing', retryAfterMs: 300 }
      },
      async getPreviewWork(workKey, options) {
        if (!workKey.startsWith('clip:')) return base.getPreviewWork(workKey, options)
        const objId = workKey.slice('clip:'.length)
        return ready() ? done(objId) : { workKey, state: 'processing', retryAfterMs: 300 }
      },
    })
  }, { ids: videoIds, clip, clips: videoIds.map(clipPath) })
  return originals
}

const videoState = (block: Locator) => block.getByTestId('hs-feed-video').evaluate(element => {
  const video = element as HTMLVideoElement
  return { paused: video.paused, muted: video.muted, time: video.currentTime }
})

test.describe('HomeStation feed on desktop', () => {
  test.use({ viewport: { width: 1440, height: 900 } })

  test('F1 a new post is on top of my feed, marked as mine', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const text = 'Fresh from the composer, straight to the top'
    await page.getByTestId('hs-compose-open').click()
    await page.getByTestId('hs-publish-text').fill(text)
    await page.getByTestId('hs-publish-submit').click()
    await expect(page.getByTestId('hs-toast').first()).toBeVisible()
    await page.getByTestId('hs-nav-feed').click()
    const first = page.getByTestId('hs-card').first()
    await expect(first).toContainText(text)
    await expect(first).toBeInViewport()
    const reason = first.getByTestId('hs-reason')
    await expect(reason).toHaveAttribute('data-reason', 'own')
    await expect(reason).toHaveText('You posted this')
    await reason.click()
    await expect(page.getByTestId('hs-reason-detail')).toHaveCount(0)
    expect(errors).toEqual([])
  })

  test('F2 one video plays at a time: hover plays muted, leaving pauses and keeps the place, the detail goes on', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const originals = await serveVideos(page)
    await page.getByTestId('hs-filter-videos').click()
    await page.getByTestId('hs-topic-topic-tech').click()
    await expect(page.getByTestId('hs-card')).toHaveCount(2)
    const first = card(page, 'Building a personal AI assistant').getByTestId('hs-video-block')
    const second = card(page, 'BuckyOS Demo').getByTestId('hs-video-block')

    await first.hover()
    await expect(first).toHaveAttribute('data-playing', 'true')
    // The card plays the inline clip; the original is the detail's.
    await expect(first.getByTestId('hs-feed-video')).toHaveAttribute('src', clipPath(videoIds[0]))
    expect((await videoState(first)).muted).toBe(true)
    await expect.poll(async () => (await videoState(first)).time).toBeGreaterThan(0.3)

    await second.hover()
    await expect(second).toHaveAttribute('data-playing', 'true')
    await expect(first).toHaveAttribute('data-playing', 'false')
    const kept = (await videoState(first)).time
    expect((await videoState(first)).paused).toBe(true)

    await second.getByTestId('hs-video-mute').click()
    await expect(second.getByTestId('hs-video-mute')).toHaveAttribute('aria-pressed', 'true')
    expect((await videoState(second)).muted).toBe(false)
    await page.mouse.move(4, 4)
    await expect(second).toHaveAttribute('data-playing', 'false')

    await first.hover()
    await expect(first).toHaveAttribute('data-playing', 'true')
    const resumed = await videoState(first)
    expect(resumed.muted).toBe(false)
    expect(resumed.time).toBeGreaterThanOrEqual(kept)
    expect(originals).toEqual([])

    await first.getByTestId('hs-play').click()
    const player = page.getByTestId('hs-video-player').getByTestId('content-preview-video')
    await expect(player).toBeVisible()
    await expect.poll(() => player.evaluate(element => !(element as HTMLVideoElement).paused)).toBe(true)
    expect(await player.evaluate(element => (element as HTMLVideoElement).currentTime)).toBeGreaterThanOrEqual(kept)
    expect(originals.some(path => path.endsWith(`/objects/${videoIds[0]}/content`))).toBe(true)
    expect(errors).toEqual([])
  })

  test('F2 while its clip is prepared a video shows its cover and plays nothing, then plays the clip', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const originals = await serveVideos(page, 'slow')
    await page.getByTestId('hs-filter-videos').click()
    await page.getByTestId('hs-topic-topic-tech').click()
    const block = card(page, 'Building a personal AI assistant').getByTestId('hs-video-block')
    await block.hover()
    await expect(block).toHaveAttribute('data-clip', 'processing')
    await page.waitForTimeout(800)
    await expect(block).toHaveAttribute('data-playing', 'false')
    await expect(block.getByTestId('hs-feed-video')).toHaveCount(0)
    await expect(block.getByTestId('hs-play')).toBeVisible()

    await page.evaluate(() => Object.assign(window, { __clipsReady: true }))
    await expect(block).toHaveAttribute('data-clip', 'ready', { timeout: 15_000 })
    await expect(block).toHaveAttribute('data-playing', 'true')
    await expect(block.getByTestId('hs-feed-video')).toHaveAttribute('src', clipPath(videoIds[0]))
    expect(originals).toEqual([])
    expect(errors).toEqual([])
  })

  test('F2 without an inline clip a video never plays its original in the feed; opening it does', async ({ page }) => {
    await openHomeStation(page)
    const originals = await serveVideos(page, 'none')
    await page.getByTestId('hs-filter-videos').click()
    await page.getByTestId('hs-topic-topic-tech').click()
    const block = card(page, 'Building a personal AI assistant').getByTestId('hs-video-block')
    await block.hover()
    await expect(block).toHaveAttribute('data-clip', 'unavailable')
    await page.waitForTimeout(600)
    await expect(block).toHaveAttribute('data-playing', 'false')
    await expect(block.getByTestId('hs-feed-video')).toHaveCount(0)
    expect(originals).toEqual([])

    await block.getByTestId('hs-play').click()
    const player = page.getByTestId('hs-video-player').getByTestId('content-preview-video')
    await expect(player).toBeVisible()
    await expect.poll(() => originals.length).toBeGreaterThan(0)
  })

  test('F2 nothing plays by itself when motion is reduced', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' })
    await openHomeStation(page)
    await serveVideos(page)
    await page.getByTestId('hs-filter-videos').click()
    const block = card(page, 'Building a personal AI assistant').getByTestId('hs-video-block')
    await block.hover()
    await page.waitForTimeout(600)
    await expect(block).toHaveAttribute('data-playing', 'false')
    await expect(block.getByTestId('hs-feed-video')).toHaveCount(0)
  })

  test('F2 a GIF shows a still until its turn, then its inline clip, and the still again after', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-compose-open').click()
    const gif = Buffer.from('R0lGODlhAQABAIAAAP8AAAAA/yH/C05FVFNDQVBFMi4wAwEAAAAh+QQACgAAACwAAAAAAQABAAACAkQBACH5BAAKAAAALAAAAAABAAEAAAICTAEAOw==', 'base64')
    await page.getByTestId('hs-publish-file').setInputFiles({ name: 'blink.gif', mimeType: 'image/gif', buffer: gif })
    await page.getByTestId('hs-publish-text').fill('A blinking GIF')
    await expect(page.getByTestId('hs-publish-submit')).toBeEnabled()
    await page.getByTestId('hs-publish-submit').click()
    await expect(page.getByTestId('hs-toast').first()).toBeVisible()
    await page.getByTestId('hs-nav-feed').click()
    const animated = card(page, 'A blinking GIF').getByTestId('hs-animated')
    await expect(animated).toHaveAttribute('data-playing', 'false')
    await expect(animated.locator('video[data-thumb="inline"]')).toHaveCount(0)
    await animated.hover()
    // The mock Pipeline makes the clip (a WebM) in a few seconds.
    await expect(animated).toHaveAttribute('data-playing', 'true', { timeout: 15_000 })
    const clip = animated.locator('video[data-thumb="inline"]')
    await expect(clip).toHaveAttribute('src', /^blob:/)
    await expect.poll(() => clip.evaluate(element => (element as HTMLVideoElement).muted && (element as HTMLVideoElement).loop)).toBe(true)
    await expect(animated.locator('img[data-thumb="original"]')).toHaveCount(0)
    await page.mouse.move(4, 4)
    await expect(animated).toHaveAttribute('data-playing', 'false')
    await expect(animated.locator('video[data-thumb="inline"]')).toHaveCount(0)
    expect(errors).toEqual([])
  })

  test('F3 the picture strip bleeds to the card edges, drags without opening, and opens the tapped picture', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const post = othersCard(page, 'New design explorations')
    const strip = post.getByTestId('hs-media-grid')
    await expect(strip.getByTestId('hs-strip-item')).toHaveCount(3)
    const [stripBox, cardBox, textBox] = await Promise.all([strip.boundingBox(), post.boundingBox(), post.locator('.hs-post-text').boundingBox()])
    expect(Math.abs(stripBox!.x - cardBox!.x)).toBeLessThanOrEqual(1)
    expect(Math.abs(stripBox!.x + stripBox!.width - (cardBox!.x + cardBox!.width))).toBeLessThanOrEqual(1)
    const firstImage = await strip.getByTestId('hs-strip-item').first().boundingBox()
    expect(Math.abs(firstImage!.x - textBox!.x)).toBeLessThanOrEqual(1)
    const heights = await strip.getByTestId('hs-strip-item').evaluateAll(items => items.map(item => Math.round(item.getBoundingClientRect().height)))
    expect(new Set(heights).size).toBe(1)

    await strip.evaluate(element => element.scrollIntoView({ block: 'center' }))
    const item = (await strip.getByTestId('hs-strip-item').first().boundingBox())!
    const start = { x: item.x + item.width / 2, y: item.y + item.height / 2 }
    await page.mouse.move(start.x, start.y)
    await page.mouse.down()
    for (let step = 1; step <= 8; step += 1) await page.mouse.move(start.x - step * 15, start.y)
    await page.mouse.up()
    await expect.poll(() => strip.evaluate(element => element.scrollLeft)).toBeGreaterThan(40)
    await page.waitForTimeout(300)
    await expect(page.getByTestId('hs-image-preview')).toHaveCount(0)
    await expect(page.getByTestId('hs-detail')).toHaveCount(0)

    await strip.getByTestId('hs-strip-item').nth(1).click()
    await expect(page.getByTestId('hs-image-preview')).toBeVisible()
    await expect(page.getByRole('dialog', { name: 'Image 2 of 3' })).toBeVisible()
    expect(errors).toEqual([])
  })

  test('F5 F4 P10 the head says who, status, when, where and with whom; covers and mentions', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const sunrise = await scrollToCard(page, card(page, 'Sunrise from the East Peak'))
    await expect(sunrise.getByTestId('hs-card-status')).toHaveText('Hiking')
    const line = sunrise.getByTestId('hs-card-head-line')
    await expect(line.getByTestId('hs-card-place')).toHaveText('Mount Tamalpais')
    await expect(line.getByTestId('hs-card-people')).toHaveText('Sarah Kim')
    await expect(line.getByTestId('hs-card-time')).toHaveText(/^\dd$/)
    expect(await line.getByTestId('hs-card-time').getAttribute('title')).toMatch(/\d{4}/)
    await expect(sunrise.locator('[data-testid="hs-tag"][data-tag="place:Mount Tamalpais"]')).toHaveText('Mount Tamalpais')
    await expect(sunrise.locator('[data-testid="hs-tag"][data-tag="person:Sarah Kim"]')).toHaveText('Sarah Kim')
    await expect(sunrise.locator('[data-testid="hs-tag"][data-tag="hiking"]')).toHaveText('#hiking')

    const timelapse = await scrollToCard(page, card(page, 'Studio timelapse'))
    const block = timelapse.getByTestId('hs-video-block')
    await expect(block.getByTestId('hs-cover-placeholder')).toHaveAttribute('data-kind', 'video')
    await expect(block.getByTestId('hs-play')).toBeVisible()
    const box = (await block.boundingBox())!
    expect(box.height).toBeGreaterThan(box.width)

    const mention = await scrollToCard(page, card(page, 'Just shipped the new decentralized identity'))
    const note = mention.getByTestId('hs-mentions-note')
    await expect(note).toHaveText('Mentions you')
    await expect(note.getByTestId('hs-mention')).toHaveAttribute('href', '/homestation/leo')
    expect(errors).toEqual([])
  })

  test('F6 picture mode is a masonry of 3–5 columns that fills the window', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-mode-image').click()
    const masonry = page.getByTestId('hs-masonry')
    await expect(masonry).toBeVisible()
    const lanes = Number(await masonry.getAttribute('data-lanes'))
    expect(lanes).toBeGreaterThanOrEqual(3)
    expect(lanes).toBeLessThanOrEqual(5)
    expect((await masonry.boundingBox())!.width).toBeGreaterThan(900)
    const tiles = page.getByTestId('hs-tile')
    await expect.poll(() => tiles.count()).toBeGreaterThan(lanes * 2)
    const lefts = await tiles.evaluateAll(items => [...new Set(items.map(item => Math.round(item.getBoundingClientRect().left)))])
    expect(lefts.length).toBe(lanes)
    const ratios = await page.locator('[data-testid="hs-tile"] .hs-tile-cover').evaluateAll(items => items.map(item => item.getBoundingClientRect().width / item.getBoundingClientRect().height))
    for (const ratio of ratios) {
      expect(ratio).toBeGreaterThanOrEqual(0.74)
      expect(ratio).toBeLessThanOrEqual(1.34)
    }
    await expect(page.locator('[data-testid="hs-tile"][data-cover="text"]').first()).toBeVisible()

    const tile = tiles.filter({ hasText: 'New design explorations' }).first()
    await tile.click({ button: 'right' })
    await expect(page.getByTestId('hs-card-menu')).toBeVisible()
    await page.keyboard.press('Escape')
    await tile.click()
    await expect(page.getByTestId('hs-detail')).toBeVisible()
    await page.getByRole('button', { name: 'Back' }).click()
    await expect(masonry).toBeVisible()
    expect(errors).toEqual([])
  })
})

test.describe('HomeStation feed on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

  test('F2 a video plays when it reaches the middle of the screen and pauses when it leaves', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await serveVideos(page)
    // The kind of item is in the drawer of the title row's list button.
    await page.getByTestId('mobile-header-list').tap()
    await page.getByTestId('hs-filter-videos').tap()
    const target = card(page, 'Building a personal AI assistant')
    const block = target.getByTestId('hs-video-block')
    await block.evaluate(element => element.scrollIntoView({ block: 'center' }))
    await expect(block).toHaveAttribute('data-playing', 'true')
    await expect(block.getByTestId('hs-feed-video')).toHaveAttribute('src', clipPath(videoIds[0]))
    expect((await videoState(block)).muted).toBe(true)
    await page.getByTestId('hs-feed-scroll').evaluate(element => element.scrollBy(0, 700))
    await expect(block).toHaveAttribute('data-playing', 'false')
    await block.evaluate(element => element.scrollIntoView({ block: 'center' }))
    await expect(block).toHaveAttribute('data-playing', 'true')

    // Immersive mode takes the one player: the card stops, its own video starts muted.
    await page.getByTestId('mobile-header-title-button').tap()
    await page.getByRole('menuitem', { name: 'Immersive' }).tap()
    await expect(block).toHaveAttribute('data-playing', 'false')
    const immersive = page.getByTestId('hs-immersive-video').getByTestId('content-preview-video')
    await expect.poll(() => immersive.evaluate(element => !(element as HTMLVideoElement).paused && (element as HTMLVideoElement).muted)).toBe(true)
    await page.getByTestId('mobile-header-back').tap()
    await expect(block).toHaveAttribute('data-playing', 'true')
    expect(errors).toEqual([])
  })

  test('F5 a long press on the time shows the absolute time, not the card menu', async ({ page }) => {
    await openHomeStation(page)
    const time = page.getByTestId('hs-card').first().getByTestId('hs-card-time')
    const box = (await time.boundingBox())!
    const client = await page.context().newCDPSession(page)
    const point = [{ x: box.x + box.width / 2, y: box.y + box.height / 2 }]
    await client.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: point })
    await page.waitForTimeout(700)
    await client.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
    await expect(page.getByTestId('hs-time-absolute')).toBeVisible()
    await expect(page.getByTestId('hs-card-menu')).toHaveCount(0)
  })

  test('F6 picture mode is two columns', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('mobile-header-title-button').tap()
    await page.getByRole('menuitem', { name: 'Images first' }).tap()
    const masonry = page.getByTestId('hs-masonry')
    await expect(masonry).toHaveAttribute('data-lanes', '2')
    const tiles = page.getByTestId('hs-tile')
    await expect.poll(() => tiles.count()).toBeGreaterThan(4)
    const lefts = await tiles.evaluateAll(items => [...new Set(items.map(item => Math.round(item.getBoundingClientRect().left)))])
    expect(lefts.length).toBe(2)
    const width = await page.evaluate(() => Math.max(document.documentElement.scrollWidth, document.body.scrollWidth))
    expect(width).toBeLessThanOrEqual(390)
    expect(errors).toEqual([])
  })
})
