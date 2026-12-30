import { expect, test, type Locator, type Page } from '@playwright/test'

/**
 * MessageHub × Preview integration (PRD §11.5, §14.2) on the mock runtime.
 *
 * The seeded Alice conversation carries a GIF, a PNG, a WebM screen recording,
 * a QuickTime clip the Runtime cannot play and a PDF (served by the mock
 * `ObjectAccess`), plus a trusted external image.
 */

const ALICE = 'did:buckyos:person:alice'

async function openAlice(page: Page) {
  await page.route('https://upload.wikimedia.org/**', route => route.fulfill({
    contentType: 'image/svg+xml',
    body: '<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600"><rect width="800" height="600" fill="lightblue"/></svg>',
  }))
  await page.goto(`/messagehub?entityId=${encodeURIComponent(ALICE)}`)
  const history = page.getByTestId('conversation-history')
  await expect(history.getByTestId('attachment-image').filter({ has: page.getByRole('img', { name: 'orbit-loader.gif' }) })).toBeVisible({ timeout: 15_000 })
  return history
}

test('stream shows GIFs animated, videos as Preview thumbnails and files as cards', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', error => errors.push(error.message))
  const history = await openAlice(page)

  const gif = history.getByTestId('attachment-image').filter({ has: page.getByRole('img', { name: 'orbit-loader.gif' }) })
  await expect(gif).toHaveAttribute('data-gif', 'animated')
  await expect.poll(() => gif.locator('img').evaluate(img => (img as HTMLImageElement).naturalWidth)).toBe(160)
  await expect.poll(() => gif.evaluate(element => Math.round(element.getBoundingClientRect().width))).toBe(160)
  await expect(gif).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)')
  await expect(history.getByRole('img', { name: 'harbor-sunset.png', exact: true })).toBeVisible()

  // WebM: no Pipeline plan in the mock catalog → Runtime frame capture.
  const clip = history.getByTestId('attachment-video').filter({ has: page.getByRole('img', { name: 'screen-recording.webm' }) })
  await expect(clip).toHaveAttribute('data-thumbnail', 'ready', { timeout: 20_000 })
  await expect(clip).toHaveAttribute('data-thumbnail-via', 'runtime-capture')
  // QuickTime: the Runtime cannot decode it → Pipeline with purpose `thumbnail`.
  const mov = history.getByTestId('attachment-video').filter({ has: page.getByRole('img', { name: 'interview-cut.mov' }) })
  await expect(mov).toHaveAttribute('data-thumbnail', 'ready', { timeout: 20_000 })
  await expect(mov).toHaveAttribute('data-thumbnail-via', 'pipeline')

  await expect(history.getByTestId('attachment-file')).toContainText('design-brief.pdf')
  await page.screenshot({ path: 'test-results/messagehub-media-stream.png' })
  expect(errors).toEqual([])
})

/** The mock Pipeline also makes stills (640 × 360 PNGs) and inline clips for these; content reads are counted. */
async function withPipeline(page: Page, settings?: { autoplayGif: boolean }) {
  await page.addInitScript((autoplayGif) => {
    Object.assign(window, {
      __mockPreviewPlans: { 'orbit-loader.gif': ['thumbnail', 'inline'], 'harbor-sunset.png': ['thumbnail'] },
      __mockContentReads: [],
    })
    if (autoplayGif !== undefined) window.localStorage.setItem('buckyos.messagehub.media.v1', JSON.stringify({ autoplayGif }))
  }, settings?.autoplayGif)
}

const contentReads = (page: Page) => page.evaluate(() => [...(window as never as { __mockContentReads: string[] }).__mockContentReads])

test('a picture in this Zone shows a Pipeline still at the bubble size; its original is read only when it is opened', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', error => errors.push(error.message))
  await withPipeline(page)
  const history = await openAlice(page)
  const photo = history.getByTestId('attachment-image').filter({ has: page.getByRole('img', { name: 'harbor-sunset.png', exact: true }) })
  await expect(photo).toHaveAttribute('data-picture', 'still')
  const still = photo.getByTestId('attachment-still')
  await expect.poll(() => still.evaluate(img => (img as HTMLImageElement).naturalWidth)).toBe(640)
  // The described 1200 × 800 keeps the bubble's size.
  await expect.poll(() => photo.evaluate(element => Math.round(element.getBoundingClientRect().width))).toBe(420)
  const work = await page.evaluate(() => (window as never as { __mockPreviewWork: Record<string, number> }).__mockPreviewWork)
  expect(work['harbor-sunset.png']).toBeGreaterThan(0)
  expect(await contentReads(page)).not.toContain('harbor-sunset.png')

  await photo.click()
  const preview = page.getByTestId('messagehub-media-preview')
  await expect(preview).toHaveAttribute('data-status', 'ready', { timeout: 15_000 })
  await expect(preview).toHaveAttribute('data-renderer', 'image')
  expect(await contentReads(page)).toContain('harbor-sunset.png')
  expect(errors).toEqual([])
})

test('a GIF in this Zone plays its inline clip over its still, muted and looping; with autoplay off it is the still', async ({ page }) => {
  await withPipeline(page)
  const history = await openAlice(page)
  const gif = history.getByTestId('attachment-image').filter({ has: page.getByRole('img', { name: 'orbit-loader.gif' }) })
  await expect(gif).toHaveAttribute('data-picture', 'still')
  await expect(gif).toHaveAttribute('data-gif', 'animated')
  await expect(gif).toHaveAttribute('data-clip', 'ready', { timeout: 15_000 })
  const clip = gif.getByTestId('attachment-gif-clip')
  // Chromium holds muted autoplay back while the video is out of view.
  await gif.scrollIntoViewIfNeeded()
  await expect.poll(() => clip.evaluate(element => {
    const video = element as HTMLVideoElement
    return video.muted && video.loop && !video.paused
  })).toBe(true)
  await expect(gif.getByTestId('attachment-gif-still')).toHaveCount(0)
  expect(await contentReads(page)).not.toContain('orbit-loader.gif')

  const still = await (async () => {
    const other = await page.context().newPage()
    await withPipeline(other, { autoplayGif: false })
    const otherHistory = await openAlice(other)
    return { page: other, gif: otherHistory.getByTestId('attachment-image').filter({ has: other.getByRole('img', { name: 'orbit-loader.gif' }) }) }
  })()
  await expect(still.gif).toHaveAttribute('data-gif', 'still')
  await expect(still.gif).toHaveAttribute('data-picture', 'still')
  await expect(still.gif.getByTestId('attachment-still')).toBeVisible()
  await still.page.waitForTimeout(600)
  await expect(still.gif.getByTestId('attachment-gif-clip')).toHaveCount(0)
  expect(await contentReads(still.page)).not.toContain('orbit-loader.gif')
})

test('an attachment on its way from another Zone says so and arrives by itself', async ({ page }) => {
  await page.addInitScript(() => {
    (window as never as { __mockObjectAnswers: unknown }).__mockObjectAnswers = {
      'design-brief.pdf': { status: 503, reason: 'attachment-fetching', retryAfter: 1 },
      'harbor-sunset.png': { status: 503, reason: 'attachment-fetching', retryAfter: 1 },
    }
  })
  await page.goto(`/messagehub?entityId=${encodeURIComponent(ALICE)}`)
  const history = page.getByTestId('conversation-history')
  await expect(history.getByTestId('attachment-fetching').filter({ hasText: 'design-brief.pdf' })).toBeVisible({ timeout: 15_000 })
  await expect(history.getByTestId('attachment-fetching').filter({ hasText: 'harbor-sunset.png' })).toBeVisible()
  await expect(history.getByTestId('attachment-error')).toHaveCount(0)
  await page.evaluate(() => { delete (window as never as { __mockObjectAnswers?: unknown }).__mockObjectAnswers })
  await expect(history.getByTestId('attachment-file')).toContainText('design-brief.pdf', { timeout: 15_000 })
  await expect(history.getByRole('img', { name: 'harbor-sunset.png', exact: true })).toBeVisible({ timeout: 15_000 })
})

test('reads give up on a Zone that does not answer, and offer a retry', async ({ page }) => {
  await page.addInitScript(() => {
    (window as never as { __mockObjectAnswers: unknown }).__mockObjectAnswers = {
      'design-brief.pdf': { status: 503, reason: 'attachment-source-unreachable', retryAfter: 1 },
    }
  })
  await page.goto(`/messagehub?entityId=${encodeURIComponent(ALICE)}`)
  const history = page.getByTestId('conversation-history')
  const failed = history.getByTestId('attachment-error').filter({ hasText: 'design-brief.pdf' })
  await expect(failed).toHaveAttribute('data-failure', 'unreachable', { timeout: 15_000 })
  await page.evaluate(() => { delete (window as never as { __mockObjectAnswers?: unknown }).__mockObjectAnswers })
  await failed.getByRole('button').click()
  await expect(history.getByTestId('attachment-file')).toContainText('design-brief.pdf', { timeout: 15_000 })
})

test('a sender not accepted yet is no failure, and accepting brings the attachment', async ({ page }) => {
  await page.addInitScript(() => {
    (window as never as { __mockObjectAnswers: unknown }).__mockObjectAnswers = {
      'design-brief.pdf': { status: 403, reason: 'attachment-awaiting-acceptance' },
    }
  })
  await page.goto(`/messagehub?entityId=${encodeURIComponent(ALICE)}`)
  const history = page.getByTestId('conversation-history')
  const waiting = history.getByTestId('attachment-awaiting').filter({ hasText: 'design-brief.pdf' })
  await expect(waiting).toBeVisible({ timeout: 15_000 })
  await expect(waiting.getByRole('button')).toHaveCount(0)
  await page.evaluate(async () => {
    delete (window as never as { __mockObjectAnswers?: unknown }).__mockObjectAnswers
    const cache = '/src/components/network/cache.ts'
    const { networkActions } = await import(/* @vite-ignore */ cache)
    await networkActions.allowMessages('did:web:stranger.example')
  })
  await expect(history.getByTestId('attachment-file')).toContainText('design-brief.pdf', { timeout: 15_000 })
})

test('what a retry cannot change offers none; what it can, does', async ({ page }) => {
  await page.addInitScript(() => {
    (window as never as { __mockObjectAnswers: unknown }).__mockObjectAnswers = {
      'design-brief.pdf': { status: 415, reason: 'attachment-directory-unsupported' },
      'harbor-sunset.png': { status: 404, reason: 'not-found' },
    }
  })
  await page.goto(`/messagehub?entityId=${encodeURIComponent(ALICE)}`)
  const history = page.getByTestId('conversation-history')
  const directory = history.getByTestId('attachment-error').filter({ hasText: 'design-brief.pdf' })
  await expect(directory).toHaveAttribute('data-failure', 'directory', { timeout: 15_000 })
  await expect(directory.getByRole('button')).toHaveCount(0)
  const missing = history.getByTestId('attachment-error').filter({ hasText: 'harbor-sunset.png' })
  await expect(missing).toHaveAttribute('data-failure', 'not_found')
  await expect(missing.getByRole('button')).toBeVisible()
  await expect(missing).toHaveCSS('height', '150px')
})

test('a described picture keeps its space through failure, retry and sender acceptance', async ({ page }) => {
  await page.addInitScript(() => Object.assign(window, {
    __mockObjectAnswers: { 'harbor-sunset.png': { status: 503, reason: 'attachment-source-unreachable', contentOnly: true } },
  }))
  const history = await openAlice(page)
  const photo = history.locator('[data-attachment-box="harbor-sunset.png"]')
  await expect(photo).toHaveAttribute('data-failure', 'unreachable')
  await expect(photo).toHaveCSS('height', '280px')

  await page.evaluate(() => Object.assign(window, {
    __mockObjectAnswers: { 'harbor-sunset.png': { status: 503, reason: 'attachment-fetching', retryAfter: 1, contentOnly: true } },
  }))
  await photo.getByRole('button').click()
  await expect(photo).toHaveAttribute('data-testid', 'attachment-fetching')
  await expect(photo).toHaveCSS('height', '280px')

  await page.evaluate(() => Object.assign(window, {
    __mockObjectAnswers: { 'harbor-sunset.png': { status: 403, reason: 'attachment-awaiting-acceptance', contentOnly: true } },
  }))
  await expect(photo).toHaveAttribute('data-testid', 'attachment-awaiting')
  await expect(photo).toHaveCSS('height', '280px')
  await expect(photo.getByRole('button')).toHaveCount(0)
  await page.evaluate(async () => {
    delete (window as Window & { __mockObjectAnswers?: unknown }).__mockObjectAnswers
    const cache = '/src/components/network/cache.ts'
    const { networkActions } = await import(/* @vite-ignore */ cache)
    await networkActions.allowMessages('did:web:stranger.example')
  })
  await expect(photo).toHaveAttribute('data-testid', 'attachment-image')
  await expect(photo).toHaveCSS('height', '280px')
})

test('a video still in another Zone is a tile until it is clicked', async ({ page }) => {
  await page.addInitScript(() => {
    (window as never as { __mockRemoteObjects: string[] }).__mockRemoteObjects = ['screen-recording.webm']
  })
  const history = await openAlice(page)
  const clip = history.getByTestId('attachment-video').filter({ has: page.getByRole('img', { name: 'screen-recording.webm' }) })
  await expect(clip).toHaveAttribute('data-thumbnail', 'idle', { timeout: 15_000 })
  await clip.click()
  await expect(page.getByTestId('messagehub-media-preview')).toHaveAttribute('data-renderer', 'video', { timeout: 15_000 })
})

test('clicking media opens the in-window Preview with the conversation media as its session', async ({ page }) => {
  const history = await openAlice(page)
  await history.getByTestId('attachment-image').filter({ has: page.getByRole('img', { name: 'orbit-loader.gif' }) }).click()

  const viewer = page.getByTestId('messagehub-media-viewer')
  await expect(viewer).toBeVisible()
  const preview = viewer.getByTestId('messagehub-media-preview')
  await expect(preview).toHaveAttribute('data-status', 'ready', { timeout: 15_000 })
  await expect(preview).toHaveAttribute('data-renderer', 'image')
  // External image + GIF + PNG + WebM + MOV; the PDF is not part of the media set.
  await expect(preview).toHaveAttribute('data-item-count', '5')
  await expect(preview).toHaveAttribute('data-item-index', '1')
  await page.screenshot({ path: 'test-results/messagehub-media-viewer-gif.png' })

  await page.keyboard.press('PageDown')
  await expect(preview).toHaveAttribute('data-item-index', '2')
  await expect(preview).toHaveAttribute('data-status', 'ready', { timeout: 15_000 })
  await page.keyboard.press('PageDown')
  await expect(preview).toHaveAttribute('data-item-index', '3')
  await expect(preview).toHaveAttribute('data-renderer', 'video', { timeout: 15_000 })
  await expect(preview).toHaveAttribute('data-status', 'ready', { timeout: 15_000 })

  await page.keyboard.press('Escape')
  await expect(viewer).toHaveCount(0)

  // A file card opens on its own (no media browsing set).
  await history.getByTestId('attachment-file').click()
  await expect(preview).toHaveAttribute('data-item-count', '1')
  await expect(preview).toHaveAttribute('data-renderer', 'pdf', { timeout: 15_000 })
  // The backdrop closes the pop-up too.
  await viewer.click({ position: { x: 10, y: 200 } })
  await expect(viewer).toHaveCount(0)
})

test('a video the Runtime cannot play is converted by the Pipeline inside the pop-up', async ({ page }) => {
  const history = await openAlice(page)
  const mov = history.getByTestId('attachment-video').filter({ has: page.getByRole('img', { name: 'interview-cut.mov' }) })
  await mov.click()
  const preview = page.getByTestId('messagehub-media-preview')
  await expect(preview).toHaveAttribute('data-renderer', 'video', { timeout: 20_000 })
  await expect(preview).toHaveAttribute('data-status', 'ready', { timeout: 20_000 })
})

test('media settings: GIF autoplay off shows the first frame; the window target needs the desktop', async ({ page }) => {
  const history = await openAlice(page)
  await page.getByTestId('hub-more-menu').click()
  await page.getByRole('menuitem', { name: 'Media settings', exact: true }).click()
  const dialog = page.getByTestId('messagehub-media-settings')
  await expect(dialog.getByRole('radio', { name: 'Preview window' })).toBeDisabled()
  await dialog.getByRole('switch', { name: 'Autoplay GIFs' }).uncheck()
  await dialog.getByRole('button', { name: 'Close', exact: true }).last().click()
  await expect(dialog).toHaveCount(0)
  const gif = history.getByTestId('attachment-image').filter({ has: page.getByRole('img', { name: 'orbit-loader.gif' }) })
  await expect(gif).toHaveAttribute('data-gif', 'still')
  await expect(gif.getByTestId('attachment-gif-still')).toBeVisible()
  await page.reload()
  await expect(page.getByTestId('attachment-gif-still')).toBeVisible({ timeout: 15_000 })
})

test('desktop: the Preview window preference hands attachments to the Preview App', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.addInitScript(() => window.localStorage.setItem('buckyos.messagehub.media.v1', JSON.stringify({ previewTarget: 'window', autoplayGif: true })))
  await page.route('https://upload.wikimedia.org/**', route => route.fulfill({ contentType: 'image/svg+xml', body: '<svg xmlns="http://www.w3.org/2000/svg" width="80" height="60"/>' }))
  await page.goto('/?scenario=normal')
  await page.getByTestId('desktop-app-messagehub').click()
  const hub = page.getByTestId('window-messagehub')
  await hub.getByText('Alice Chen', { exact: true }).first().click()
  const image = hub.getByTestId('attachment-image').filter({ has: page.getByRole('img', { name: 'harbor-sunset.png' }) })
  await expect(image).toBeVisible({ timeout: 15_000 })
  await image.click()
  await expect(hub.getByTestId('messagehub-media-viewer')).toHaveCount(0)
  const previewWindow = page.getByTestId('window-preview')
  await expect(previewWindow).toBeVisible()
  const preview = previewWindow.getByTestId('content-preview')
  await expect(preview).toHaveAttribute('data-status', 'ready', { timeout: 15_000 })
  await expect(preview).toHaveAttribute('data-renderer', 'image')
  await expect(preview).toHaveAttribute('data-item-count', '5')
  await expect(preview).toHaveAttribute('data-item-index', '2')
  await page.screenshot({ path: 'test-results/messagehub-media-preview-window.png' })
})

test.describe('on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

  async function openHarbor(page: Page, address: string) {
    await page.route('https://upload.wikimedia.org/**', route => route.fulfill({
      contentType: 'image/svg+xml',
      body: '<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600"><rect width="800" height="600" fill="lightblue"/></svg>',
    }))
    await page.goto(address)
    const harbor = page.getByTestId('attachment-image').filter({ has: page.getByRole('img', { name: 'harbor-sunset.png' }) })
    await expect(harbor).toBeVisible({ timeout: 15_000 })
    const header = page.getByTestId('mobile-app-header')
    await expect(header.getByTestId('mobile-header-title')).toHaveText('Alice Chen')
    await expect(header.getByTestId('mobile-header-search-button')).toBeVisible()
    await harbor.click()
    return header
  }

  /** One title and one "more": the row names the item and where it is, its menu has the viewer's actions, and the viewer
   * draws no bar of its own. */
  async function expectOneTitleRow(page: Page, app: Locator, header: Locator) {
    const preview = app.getByTestId('content-preview')
    await expect(preview).toHaveAttribute('data-status', 'ready', { timeout: 15_000 })
    await expect(page.getByTestId('messagehub-media-viewer')).toHaveCount(0)
    await expect(header.getByTestId('mobile-header-title')).toHaveText('harbor-sunset.png')
    await expect(header.getByTestId('mobile-header-subtitle')).toHaveText('3 of 5')
    await expect(header.getByTestId('mobile-header-list')).toHaveCount(0)
    await expect(header.getByTestId('mobile-header-search-button')).toHaveCount(0)
    await preview.tap()
    await expect(preview).toHaveAttribute('data-ui-visible', 'true')
    await expect(app.getByTestId('content-preview-toolbar')).toHaveCount(0)
    await expect(app.getByTestId('content-preview-counter')).toHaveCount(0)
    // The content starts below the row, on the window's own colour.
    const row = (await header.getByTestId('mobile-header-title-block').boundingBox())!
    expect((await preview.boundingBox())!.y).toBeGreaterThanOrEqual(row.y + row.height)
    const windowColour = await page.evaluate(() => getComputedStyle(document.body).backgroundColor)
    await expect(preview).toHaveCSS('background-color', windowColour)

    await header.getByTestId('mobile-header-more').click()
    const menu = page.getByRole('menu', { name: 'App menu' })
    for (const id of ['fit', 'rotate', 'info', 'open-with', 'copy-image']) await expect(menu.locator(`[data-menu-id="${id}"]`)).toBeVisible()
    await expect(menu.locator('[data-menu-id="pin-toolbar"]')).toHaveCount(0)
    await menu.locator('[data-menu-id="info"]').click()
    await expect(app.getByTestId('content-preview-info-panel')).toBeVisible()
  }

  test('an attachment opens in a Preview window of its own with one title row; Back returns to the conversation', async ({ page }) => {
    const header = await openHarbor(page, `/?open-app=messagehub&path=${encodeURIComponent(`/?entityId=${encodeURIComponent(ALICE)}`)}`)
    const app = page.locator('[data-window-id*="|preview|"]').getByTestId('preview-app')
    await expectOneTitleRow(page, app, header)

    await header.getByTestId('mobile-header-back').click()
    await expect(app).toHaveCount(0)
    await expect(header.getByTestId('mobile-header-title')).toHaveText('Alice Chen')
    await expect(header.getByTestId('mobile-header-search-button')).toBeVisible()
  })

  test('MessageHub on a page of its own (as in the client) shows Preview over it the same way', async ({ page }) => {
    const header = await openHarbor(page, `/messagehub?entityId=${encodeURIComponent(ALICE)}`)
    const app = page.getByTestId('standalone-in-page-preview').getByTestId('preview-app')
    await expectOneTitleRow(page, app, header)
    // No other window could read this content, and there is none to keep.
    await header.getByTestId('mobile-header-more').click()
    for (const id of ['open-new-window', 'pin']) await expect(page.locator(`[data-menu-id="${id}"]`)).toHaveCount(0)
    await page.keyboard.press('Escape')

    await header.getByTestId('mobile-header-back').click()
    await expect(app).toHaveCount(0)
    await expect(header.getByTestId('mobile-header-title')).toHaveText('Alice Chen')
  })

  test('media settings offer no place to open attachments in', async ({ page }) => {
    await page.goto(`/messagehub?entityId=${encodeURIComponent(ALICE)}`)
    await page.getByTestId('mobile-header-back').click()
    await page.getByTestId('mobile-header-more').click()
    await page.getByRole('menuitem', { name: 'Media settings', exact: true }).click()
    const dialog = page.getByTestId('messagehub-media-settings')
    await expect(dialog.getByText('Autoplay GIFs', { exact: true })).toBeVisible()
    await expect(dialog.getByRole('radio')).toHaveCount(0)
  })
})
