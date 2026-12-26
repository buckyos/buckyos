import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, test, type Locator, type Page } from '@playwright/test'

/** Desktop: these pages live under the rail's "More" menu. */
async function openFromMore(page: Page, testId: string) {
  await page.getByTestId('hs-nav-more').click()
  await page.getByTestId(testId).click()
}

const DEV = 'hsDevToken=tok-me'

function trackErrors(page: Page) {
  const errors: string[] = []
  page.on('console', message => {
    if (message.type() === 'error') errors.push(message.text())
  })
  page.on('pageerror', error => errors.push(error.message))
  return errors
}

/** The publishing agreement is asked once per user and remembered by the service (L2, L3). */
async function acceptTermsIfAsked(page: Page) {
  const gate = page.getByTestId('hs-terms-gate')
  await expect(gate.or(page.getByTestId('hs-card').first()).first()).toBeVisible()
  if (await gate.isVisible()) {
    await gate.getByTestId('hs-terms-agree').click()
    await expect(gate).toHaveCount(0)
  }
}

async function openHomeStation(page: Page) {
  await page.goto(`/homestation?${DEV}`)
  await acceptTermsIfAsked(page)
  await expect(page.getByTestId('hs-card').first()).toBeVisible()
}

const card = (page: Page, text: string) => page.getByTestId('hs-card').filter({ hasText: text })
const post = (page: Page, text: string) => page.locator('[data-testid="hs-card"]:not([data-content-type="comment"])').filter({ hasText: text })

async function scrollToCard(page: Page, target: Locator) {
  const scroll = page.getByTestId('hs-feed-scroll')
  await expect.poll(async () => {
    if ((await target.count()) > 0) return true
    await scroll.evaluate(element => element.scrollTo(0, element.scrollHeight))
    return false
  }, { timeout: 20_000, intervals: [300] }).toBe(true)
  await target.first().scrollIntoViewIfNeeded()
  return target.first()
}

// In a zone the gateway serves the upload, representation and bucket endpoints on this origin.
async function routeToNfsServer(page: Page) {
  const nfs = readFileSync(join(process.env.HS_E2E_DATA_DIR ?? '', 'me', 'nfs.url'), 'utf8').trim()
  await page.route(/\/(?:(?:ndm|bucket)\/v1\/|nfs\/v1\/(?:hello|repr|get_repr)$)/, async route => {
    const url = new URL(route.request().url())
    const response = await route.fetch({ url: `${nfs}${url.pathname}${url.search}` })
    const headers = { ...response.headers() }
    if (headers.location) headers.location = headers.location.replace(nfs, url.origin)
    await route.fulfill({ response, headers })
  })
  return nfs
}

test.describe('HomeStation on the homestation service (devnet)', () => {
  test.skip(!process.env.HS_REAL_E2E, 'run through playwright.homestation.config.ts')
  test.use({ viewport: { width: 1440, height: 900 } })

  test('the publishing agreement is asked on the first visit and remembered by the service', async ({ page }) => {
    const errors = trackErrors(page)
    await page.goto(`/homestation?${DEV}`)
    const gate = page.getByTestId('hs-terms-gate')
    await expect(gate).toBeVisible()
    await expect(gate).toContainText('BuckyOS HomeStation Publishing Agreement')
    await gate.getByTestId('hs-terms-agree').click()
    await expect(gate).toHaveCount(0)
    await page.reload()
    await expect(page.getByTestId('hs-card').first()).toBeVisible()
    await expect(gate).toHaveCount(0)
    await openFromMore(page, 'hs-nav-terms')
    await expect(page.getByTestId('hs-terms-status')).toHaveAttribute('data-accepted', 'true')
    expect(errors).toEqual([])
  })

  test('the reading list shows Alice’s seeded posts with their media and article body', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await expect(page.getByTestId('hs-card-publisher').filter({ hasText: 'Alice Chen' }).first()).toBeVisible()
    await expect(await scrollToCard(page, post(page, 'Started our balcony garden today'))).toHaveAttribute('data-content-type', 'text')
    const gallery = await scrollToCard(page, post(page, 'Before and after of the garden weekend'))
    await expect(gallery).toHaveAttribute('data-content-type', 'image')
    const images = gallery.getByTestId('hs-media-grid').locator('img')
    await expect(images).toHaveCount(2)
    // A Preview Pipeline thumbnail when the node has ffmpeg, else the original content URL.
    await expect(images.first()).toHaveAttribute('src', /^\/(home\/me\/objects\/cyfile[^/]+\/content\?access=|bucket\/v1\/zone\/nfs-server\/_\/preview-cache\/)/)
    await expect.poll(() => images.evaluateAll(list => list.every(img => (img as HTMLImageElement).complete && (img as HTMLImageElement).naturalWidth > 0))).toBe(true)
    const article = await scrollToCard(page, post(page, 'A week of balcony gardening'))
    await expect(article).toHaveAttribute('data-content-type', 'article')
    await article.getByText('A week of balcony gardening').first().click()
    await expect(page.getByTestId('hs-detail')).toBeVisible()
    await expect(page.getByTestId('hs-article-body')).toHaveAttribute('data-state', 'ready')
    await expect(page.getByTestId('hs-article-body')).toContainText('Six hours of sun is the minimum for tomatoes.')
    await page.getByRole('button', { name: 'Back' }).click()
    await gallery.getByTestId('hs-media-grid').click()
    await expect(page.getByTestId('hs-image-preview')).toBeVisible()
    await expect(page.getByTestId('hs-image-preview').locator('img').first()).toBeVisible()
    expect(errors).toEqual([])
  })

  test('AI-tagged items are hidden by default and shown on request', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await expect(page.getByTestId('hs-hidden-summary')).toContainText(/\d+ hidden by your filters/)
    await scrollToCard(page, post(page, 'A week of balcony gardening'))
    await expect(card(page, 'AIGC experiment: a poem about soil')).toHaveCount(0)
    await page.getByTestId('hs-toggle-filtered').click()
    const filtered = await scrollToCard(page, post(page, 'AIGC experiment: a poem about soil'))
    await expect(filtered.getByTestId('hs-filtered-badge')).toBeVisible()
    await page.getByTestId('hs-toggle-filtered').click()
    await expect(card(page, 'AIGC experiment: a poem about soil')).toHaveCount(0)
    expect(errors).toEqual([])
  })

  test('a like is stored by the service and survives a reload', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const target = await scrollToCard(page, post(page, 'Before and after of the garden weekend'))
    await expect(target.getByTestId('hs-like')).toHaveAttribute('aria-pressed', 'false')
    await target.getByTestId('hs-like').click()
    await expect(target.getByTestId('hs-like')).toHaveAttribute('aria-pressed', 'true')
    await expect(target.getByTestId('hs-like-count')).toHaveText('1')
    await page.reload()
    await expect(page.getByTestId('hs-card').first()).toBeVisible()
    const reloaded = await scrollToCard(page, post(page, 'Before and after of the garden weekend'))
    await expect(reloaded.getByTestId('hs-like')).toHaveAttribute('aria-pressed', 'true')
    await openFromMore(page, 'hs-nav-published')
    await page.getByTestId('hs-published-kind-reactions').click()
    await expect(card(page, 'Before and after of the garden weekend')).toHaveCount(1)
    expect(errors).toEqual([])
  })

  test('a comment on Alice’s post appears in the detail view', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const target = await scrollToCard(page, post(page, 'Started our balcony garden today'))
    await target.getByTestId('hs-comment').click()
    await expect(page.getByTestId('hs-detail')).toBeVisible()
    await expect(page.getByTestId('hs-comment-row').filter({ hasText: 'Try leafy greens first, they forgive mistakes.' })).toBeVisible()
    const text = `Basil wants the sunniest box (${Date.now().toString(36)})`
    await page.getByTestId('hs-comment-form').getByRole('textbox').fill(text)
    await page.getByTestId('hs-comment-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Comment published' })).toBeVisible()
    await expect(page.getByTestId('hs-comment-row').filter({ hasText: text })).toBeVisible()
    await page.getByRole('button', { name: 'Back' }).click()
    await openFromMore(page, 'hs-nav-published')
    await page.getByTestId('hs-published-kind-comments').click()
    await expect(card(page, text)).toHaveCount(1)
    expect(errors).toEqual([])
  })

  test('a published text post is listed in My publications with its delivery state', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-info-open').click()
    const text = `Hello from the HomeStation e2e suite (${Date.now().toString(36)})`
    await page.getByTestId('hs-quick-text').fill(text)
    await page.getByTestId('hs-quick-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible()
    // Own posts join the reading feed (TODO F1).
    await expect(card(page, text)).toHaveCount(1)
    await expect(card(page, text).getByTestId('hs-reason')).toHaveAttribute('data-reason', 'own')
    await openFromMore(page, 'hs-nav-published')
    const mine = card(page, text)
    await expect(mine).toHaveCount(1)
    const status = mine.getByTestId('hs-publish-status')
    await expect(status).toHaveAttribute('data-stage', 'published')
    await expect(status).toHaveAttribute('data-delivery', /^(delivering|delivered|partially_failed)$/)
    await expect(status).toHaveAttribute('data-delivery', 'delivered', { timeout: 45_000 })
    await expect(mine.getByTestId('hs-published-audience')).toContainText('Public')
    expect(errors).toEqual([])
  })

  test('a PDF tile opens the posted document in Preview and can download its original', async ({ page }) => {
    const nfs = await routeToNfsServer(page)
    const hello = await page.request.post(`${nfs}/nfs/v1/hello`, { data: { args: {} } })
    expect(hello.ok()).toBe(true)
    const hasPdfThumbnail = (await hello.json()).result.repr?.pdftoppm
    await page.goto(`/homestation?${DEV}&fbData=nfsp`)
    await acceptTermsIfAsked(page)
    await page.getByTestId('hs-publish-open').click()
    const pdf = join(import.meta.dirname, '../../../../nfs_server/tests/fixtures/preview/pages.pdf')
    await page.getByTestId('hs-publish-generic-file').setInputFiles(pdf)
    await page.getByTestId('hs-publish-submit').click()
    await page.getByTestId('hs-toast').getByRole('button', { name: 'View', exact: true }).click()

    const tile = page.locator('[data-testid="hs-object-attachment"][data-name="pages.pdf"]').first()
    if (hasPdfThumbnail) {
      const thumbnail = tile.locator('img')
      await expect(thumbnail).toHaveAttribute('src', /\/preview-cache\//, { timeout: 30_000 })
      await thumbnail.evaluate((img: HTMLImageElement) => img.decode())
      await expect(tile.getByTestId('thumb-type')).toBeVisible()
    }
    await tile.getByRole('button', { name: 'pages.pdf', exact: true }).click()
    const preview = page.getByTestId('hs-attachment-preview')
    await expect(preview).toHaveAttribute('data-renderer', 'pdf')
    await expect(preview).toHaveAttribute('data-status', 'ready')
    await expect(preview.getByTestId('content-preview-pdf').or(preview.getByTestId('content-preview-pdfjs'))).toBeVisible()
    await preview.hover()
    await preview.getByTestId('content-preview-more').click()
    const [download] = await Promise.all([
      page.waitForEvent('download'),
      page.getByRole('menuitem', { name: 'Download original' }).click(),
    ])
    expect(download.suggestedFilename()).toBe('pages.pdf')
    expect(readFileSync((await download.path())!)).toEqual(readFileSync(pdf))
  })

  test('an uploaded photo carries what its bytes say in the object itself', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-info-open').click()
    // A 6000x4000 JPEG header with EXIF and GPS: `jpeg_exif_little_endian` of the SDK's tests/media_meta_vectors.json.
    const photo = Buffer.from('/9j/4AAQSkZJRgABAgAAAQABAAD/4QAraHR0cDovL25zLmFkb2JlLmNvbS94YXAvMS4wLwA8eDp4bXBtZXRhLz7/4QHURXhpZgAASUkqAAgAAAAEAA8BAgAFAAAAPgAAABABAgAJAAAAQwAAAGmHBAABAAAATAAAACWIBAABAAAAHgEAAAAAAABTb255AElMQ0UtN00zAAoAmoIFAAEAAADKAAAAnYIFAAEAAADSAAAAJ4gDAAEAAACQAQAAA5ACABQAAADaAAAABJACABQAAADuAAAAEZACAAcAAAACAQAAkZICAAQAAAAxMjUACpIFAAEAAAAJAQAABaQDAAEAAABLAAAANKQCAA0AAAARAQAAAAAAAAoAAACwBAAAHAAAAAoAAAAyMDI0OjAyOjI5IDEzOjA1OjA5ADIwMjA6MDE6MDEgMDA6MDA6MDAAKzA4OjAwAIgTAABkAAAARkUgNTBtbSBGMS44AAgAAQACAAIAAABOAAAAAgAFAAMAAACEAQAAAwACAAIAAABFAAAABAAFAAMAAACcAQAABQABAAEAAAAAAAAABgAFAAEAAAC0AQAAEQAFAAEAAAC8AQAAHwAFAAEAAADEAQAAAAAAACIAAAABAAAAOwAAAAEAAABEEAAAZAAAAIcAAAABAAAALQAAAAEAAABsCQAAZAAAANIEAABkAAAAWiMAAGQAAABBAAAACgAAAP/AAAsID6AXcAEBEQD/2gAC/9k=', 'base64')
    await routeToNfsServer(page)
    const registered = page.waitForResponse(response => response.url().endsWith('/kapi/homestation') && (response.request().postData() ?? '').includes('"object.register"'))
    await page.getByTestId('hs-quick-file').setInputFiles({ name: 'shot.bin', mimeType: 'application/octet-stream', buffer: photo })
    const response = await registered
    expect(response.request().postData()).not.toContain('metadata')
    const { result } = await response.json() as { result: { objId: string; object: Record<string, unknown> } }
    expect(result.object).toMatchObject({
      name: 'shot.bin',
      mime: 'image/jpeg',
      width: 6000,
      height: 4000,
      captured_at: '2024-02-29T13:05:09.125+08:00',
      camera: { make: 'Sony', model: 'ILCE-7M3' },
      exposure: { exposure_time: '1/120', f_number: 2.8 },
    })
    // The location is removed from the bytes and the meta before upload (TODO F5).
    expect(result.object).not.toHaveProperty('geo')
    await expect(page.getByTestId('hs-quick-attachments').locator('li')).toHaveAttribute('data-status', 'uploaded')
    const text = `A photo from the HomeStation e2e suite (${Date.now().toString(36)})`
    await page.getByTestId('hs-quick-text').fill(text)
    await page.getByTestId('hs-quick-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible()
    await openFromMore(page, 'hs-nav-published')
    await expect(card(page, text).getByTestId('hs-publish-status')).toHaveAttribute('data-stage', 'published')
    const content = await page.request.get(`/home/me/objects/${encodeURIComponent(result.objId)}/content?access=tok-me`)
    expect(content.headers()['content-type']).toBe('image/jpeg')
    // A lookup miss answers 404 by design, and this JPEG has no image data for the card to decode.
    expect(errors.filter(error => !error.includes('Failed to load resource'))).toEqual([])
  })

  test('the followed-candidates view loads', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-nav-candidates').click()
    const view = page.getByTestId('hs-candidates')
    await expect(view).toBeVisible()
    await expect(view.getByTestId('hs-loading')).toHaveCount(0)
    await expect(view.getByTestId('hs-error')).toHaveCount(0)
    await expect(view).toContainText('Kept for 14 days')
    await expect(view.getByTestId('hs-candidate-footer').or(view.getByTestId('hs-empty')).first()).toBeVisible()
    expect(errors).toEqual([])
  })

  test('owner previews read as a real follower and friend', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-nav-profile').click()
    await expect(page.getByTestId('hs-preview-follower')).toHaveText('Follower (Sarah Kim)')
    await expect(page.getByTestId('hs-preview-friend')).toHaveText(/^Friend \((Alice Chen|Bob Zhang|Kai Wen)\)$/)
    const list = page.getByTestId('hs-profile-list')
    await page.getByTestId('hs-preview-friend').click()
    await expect(page.locator('[data-testid="hs-profile"][data-reader="friend"]')).toBeVisible()
    await expect(list).toContainText('Friends only: dinner photos coming soon')
    await page.getByTestId('hs-preview-follower').click()
    await expect(page.locator('[data-testid="hs-profile"][data-reader="follower"]')).toBeVisible()
    await expect(list).toContainText('Testing my HomeStation')
    await expect(list).not.toContainText('Friends only: dinner photos coming soon')
    await expect(page.getByTestId('hs-reader-approximated')).toHaveCount(0)
    expect(errors).toEqual([])
  })

  test('mute choices come from the HomeStation’s people', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await expect(post(page, 'Color palettes for winter interfaces')).toBeVisible()
    await openFromMore(page, 'hs-nav-prefs')
    const choice = page.getByTestId('hs-mute-choice')
    await expect(choice.locator('option[value="person|did:test:sarah"]')).toHaveText('Sarah Kim')
    await expect(choice.locator('option[value="person|did:test:alice"]')).toHaveText('Alice Chen')
    await expect(choice.locator('option[value^="person|did:bns:"]')).toHaveCount(0)
    await choice.selectOption('person|did:test:sarah')
    await page.getByTestId('hs-mute-add').click()
    await expect(page.getByTestId('hs-mute-list')).toContainText('Sarah Kim')
    await page.getByTestId('hs-nav-feed').click()
    await expect(page.getByTestId('hs-hidden-summary')).toContainText(/\d+ from people you chose not to see/)
    await expect(post(page, 'Color palettes for winter interfaces')).toHaveCount(0)
    await openFromMore(page, 'hs-nav-prefs')
    await page.getByTestId('hs-mute-list').getByTestId('hs-unmute').click()
    await expect(page.getByTestId('hs-mute-list')).not.toContainText('Sarah Kim')
    expect(errors).toEqual([])
  })

  test('changes are checked once a minute, not while the page is hidden, and at once on refresh', async ({ page }) => {
    const errors = trackErrors(page)
    const polls: number[] = []
    page.on('request', request => {
      if (request.url().endsWith('/kapi/homestation') && request.postData()?.includes('"ui.versions"')) polls.push(Date.now())
    })
    await page.clock.install()
    await openHomeStation(page)
    // Opening reads the versions with the bootstrap; the first check comes a minute later.
    const opened = polls.length
    await page.clock.fastForward(30_000)
    await page.waitForTimeout(500)
    expect(polls.length).toBe(opened)
    await page.clock.fastForward(31_000)
    await expect.poll(() => polls.length, { timeout: 5_000 }).toBeGreaterThan(opened)
    const setHidden = (hidden: boolean) => page.evaluate(value => {
      Object.defineProperty(document, 'hidden', { configurable: true, get: () => value })
      document.dispatchEvent(new Event('visibilitychange'))
    }, hidden)
    await setHidden(true)
    await page.waitForTimeout(500)
    const paused = polls.length
    await page.clock.fastForward(180_000)
    await page.waitForTimeout(500)
    expect(polls.length).toBe(paused)
    await setHidden(false)
    await expect.poll(() => polls.length, { timeout: 5_000 }).toBeGreaterThan(paused)
    // The button checks at once.
    const shown = polls.length
    await page.getByTestId('hs-refresh').click()
    await expect.poll(() => polls.length, { timeout: 5_000 }).toBeGreaterThan(shown)
    await expect(page.getByTestId('hs-refresh')).toBeEnabled()
    expect(errors).toEqual([])
  })

  test('a user’s portal shows public posts to visitors and more to a signed-in friend of the same zone', async ({ page }) => {
    const errors = trackErrors(page)
    await page.goto('/homestation/me?hsDevToken=anonymous')
    await expect(page.getByTestId('hs-portal')).toHaveAttribute('data-feed', 'me')
    await expect(page.getByTestId('hs-portal-sign-in')).toBeVisible()
    await expect(page.getByTestId('hs-profile')).toContainText('Lin')
    const list = page.getByTestId('hs-profile-list')
    await expect(list).toContainText('Testing my HomeStation')
    await expect(list).not.toContainText('Friends only: dinner photos coming soon')
    // Kai lives in the same zone and is Lin's friend: the same page, read as Kai.
    await page.goto('/homestation/me?hsDevToken=tok-kai')
    // Kai hasn't agreed to the publishing agreement yet: browsing doesn't need it.
    await page.getByTestId('hs-terms-gate').getByTestId('hs-terms-later').click()
    await expect(page.getByTestId('hs-portal-my-page')).toHaveAttribute('href', '/homestation/kai')
    await expect(list).toContainText('Friends only: dinner photos coming soon')
    // A post has its own link: /homestation/<user>/<key>.
    await card(page, 'Testing my HomeStation').first().getByText('Testing my HomeStation').click()
    await expect(page).toHaveURL(/\/homestation\/me\/p-[0-9a-f]+$/)
    await expect(page.getByTestId('hs-detail')).toContainText('Testing my HomeStation')
    await page.reload()
    await expect(page.getByTestId('hs-detail')).toContainText('Testing my HomeStation')
    expect(errors).toEqual([])
  })

  test('the zone feed lists what users chose to show there, including a new post', async ({ page }) => {
    const errors = trackErrors(page)
    await page.goto('/homestation/~zone?hsDevToken=anonymous')
    const zone = page.getByTestId('hs-zone-list')
    await expect(zone).toContainText('Testing my HomeStation')
    await expect(zone).toContainText('our zone now has a shared front page')
    await expect(zone).not.toContainText('Only for my own home feed')
    await zone.getByTestId('hs-zone-author').filter({ hasText: 'kai' }).first().click()
    await expect(page.getByTestId('hs-portal')).toHaveAttribute('data-feed', 'kai')
    await expect(page.getByTestId('hs-profile-list')).toContainText('Only for my own home feed')

    await page.goto(`/homestation?${DEV}`)
    await acceptTermsIfAsked(page)
    await page.getByTestId('hs-info-open').click()
    const text = `On the zone page too (${Date.now().toString(36)})`
    await page.getByTestId('hs-quick-text').fill(text)
    await page.getByTestId('hs-quick-zone-feed').locator('input').check()
    await page.getByTestId('hs-quick-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible()
    await openFromMore(page, 'hs-nav-published')
    await expect(card(page, text).getByTestId('hs-published-zone')).toBeVisible()
    await page.goto('/homestation/~zone?hsDevToken=anonymous')
    await expect(page.getByTestId('hs-zone-list')).toContainText(text)
    expect(errors).toEqual([])
  })

  test('`/` on the www short host opens the zone’s default feed; its links point at the zone host', async ({ page, baseURL }) => {
    const errors = trackErrors(page)
    const port = new URL(baseURL!).port
    await page.goto(`http://www.localhost:${port}/?hsDevToken=anonymous`)
    await expect(page.getByTestId('hs-portal')).toHaveAttribute('data-feed', 'me')
    await expect(page.getByTestId('hs-profile-list')).toContainText('Testing my HomeStation')
    await expect(page.getByTestId('hs-portal-zone')).toHaveAttribute('href', `http://localhost:${port}/homestation/~zone`)
    expect(errors).toEqual([])
  })

  test('a friend’s HEIC photo without a bucket reference displays as a decoded JPEG', async ({ page }) => {
    const nfs = await routeToNfsServer(page)
    const hello = await page.request.post(`${nfs}/nfs/v1/hello`, { data: { args: {} } })
    expect(hello.ok()).toBe(true)
    test.skip(!(await hello.json()).result.repr?.heif, 'requires HEIC conversion on the devnet nfs-server')
    await page.goto('/homestation?hsDevToken=tok-kai')
    await acceptTermsIfAsked(page)
    await page.getByTestId('hs-info-open').click()
    const text = `A portrait from Kai’s iPhone (${Date.now().toString(36)})`
    const photo = readFileSync(join(import.meta.dirname, '../../../../nfs_server/tests/fixtures/preview/portrait_grid.heic'))
    const registered = page.waitForResponse(response => response.url().endsWith('/kapi/homestation') && response.request().postDataJSON()?.method === 'object.register')
    await page.getByTestId('hs-quick-file').setInputFiles({ name: 'IMG_1687.HEIC', mimeType: '', buffer: photo })
    const { result: { objId } } = await (await registered).json() as { result: { objId: string } }
    await expect(page.getByTestId('hs-quick-attachments').locator('li')).toHaveAttribute('data-status', 'uploaded')
    await page.getByTestId('hs-quick-text').fill(text)
    await page.getByTestId('hs-quick-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible()

    const objectPath = `/home/me/objects/${encodeURIComponent(objId)}`
    await page.route(url => url.pathname === `${objectPath}/ref`, route => route.fulfill({ status: 404, body: 'not bound' }))
    const [granted] = await Promise.all([
      page.waitForResponse(response => new URL(response.url()).pathname === `${objectPath}/save` && response.request().method() === 'POST'),
      page.goto(`/homestation?${DEV}&fbData=nfsp`),
    ])
    expect(granted.ok()).toBe(true)
    await acceptTermsIfAsked(page)
    const target = post(page, text)
    await expect(target.getByTestId('hs-card-publisher')).toHaveText('Kai Wen', { timeout: 45_000 })
    const image = target.getByTestId('hs-media-grid').locator('img')
    await expect(image).toHaveAttribute('data-thumb', 'pipeline', { timeout: 30_000 })
    await expect(image).toHaveAttribute('src', /\/bucket\/v1\/zone\/nfs-server\/_\/preview-cache\//)
    const size = await image.evaluate(async (element: HTMLImageElement) => {
      await element.decode()
      const response = await fetch(element.currentSrc)
      return { type: response.headers.get('Content-Type'), width: element.naturalWidth, height: element.naturalHeight }
    })
    expect(size.type).toBe('image/jpeg')
    expect(size.height).toBeGreaterThan(size.width)
    expect(size.width).toBeGreaterThan(0)
    expect(size.height).toBeLessThanOrEqual(640)

    await page.route('**/nfs/v1/hello', async route => {
      const response = await route.fetch({ url: `${nfs}/nfs/v1/hello` })
      const body = await response.json()
      body.result.features = body.result.features.filter((feature: string) => feature !== 'repr')
      body.result.repr = { available: false }
      await route.fulfill({ response, json: body })
    })
    await page.reload()
    const grid = target.getByTestId('hs-media-grid')
    await expect(grid.locator('[data-thumb="error"]')).toBeVisible()
    await expect(grid.locator('img')).toHaveCount(0)
  })

  test('a picture that cannot be shown says whether it is not shared or can be tried again', async ({ page }) => {
    await routeToNfsServer(page)
    await openHomeStation(page)
    await page.getByTestId('hs-info-open').click()
    const text = `A picture that comes and goes (${Date.now().toString(36)})`
    const photo = await page.evaluate(() => {
      const canvas = document.createElement('canvas')
      canvas.width = canvas.height = 96
      canvas.getContext('2d')!.fillRect(0, 0, 48, 96)
      return canvas.toDataURL('image/png').split(',')[1]
    })
    const registered = page.waitForResponse(response => response.url().endsWith('/kapi/homestation') && response.request().postDataJSON()?.method === 'object.register')
    await page.getByTestId('hs-quick-file').setInputFiles({ name: 'comes-and-goes.png', mimeType: 'image/png', buffer: Buffer.from(photo, 'base64') })
    const { result: { objId } } = await (await registered).json() as { result: { objId: string } }
    await expect(page.getByTestId('hs-quick-attachments').locator('li')).toHaveAttribute('data-status', 'uploaded')
    await page.getByTestId('hs-quick-text').fill(text)
    await page.getByTestId('hs-quick-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible()

    const errors = trackErrors(page)
    // As HomeStation answers for a friend's picture it has the description of, not the bytes.
    let content: number | null = 404
    await page.route(url => url.pathname.startsWith(`/home/me/objects/${encodeURIComponent(objId)}/`), async route => {
      const path = new URL(route.request().url()).pathname
      if (content === null) return route.fallback()
      if (path.endsWith('/ref')) return route.fulfill({ status: 204 })
      return route.fulfill({ status: path.endsWith('/content') ? content : 404, body: 'no' })
    })
    await page.goto(`/homestation/me?${DEV}`)
    const tile = post(page, text).getByTestId('hs-media-grid')
    await expect(tile.locator('[data-problem="missing"]')).toContainText('This picture could not be loaded')
    await expect(tile).toContainText('Retry')
    await tile.screenshot({ path: test.info().outputPath('missing.png') })
    content = 403
    await tile.click()
    await expect(tile.locator('[data-problem="denied"]')).toHaveText('Not shared with you by its publisher')
    await tile.screenshot({ path: test.info().outputPath('denied.png') })
    await expect(tile).toHaveAttribute('aria-disabled', 'true')
    await tile.click({ force: true })
    await expect(page.getByTestId('hs-image-preview')).toHaveCount(0)

    content = 404
    await page.reload()
    await expect(tile.locator('[data-problem="missing"]')).toBeVisible()
    content = null
    await tile.click()
    await expect(tile.locator('img')).toBeVisible()
    await tile.click()
    await expect(page.getByTestId('hs-image-preview')).toBeVisible()
    expect(errors.filter(error => error.includes('Maximum update depth'))).toEqual([])
  })
})

/** What the page asks the node's Preview Pipeline (`repr`): the purpose, a still's ladder step, the answer's state. */
function reprAsks(page: Page) {
  const asks: { purpose: string; edge?: number; state?: string }[] = []
  page.on('requestfinished', async request => {
    if (!new URL(request.url()).pathname.endsWith('/nfs/v1/repr')) return
    const body = request.postDataJSON() as { args?: Record<string, unknown> }
    const args = (body.args ?? body) as { purpose?: string; max_edge?: number }
    const answer = await (await request.response())?.json().catch(() => null) as { result?: { state?: string } } | null
    asks.push({ purpose: String(args.purpose), edge: args.max_edge, state: answer?.result?.state })
  })
  return asks
}

const fixture = (name: string) => join(import.meta.dirname, '../../../../nfs_server/tests/fixtures/preview', name)

test.describe('HomeStation renditions on the homestation service (devnet), 1280 × 800 at 2×', () => {
  test.skip(!process.env.HS_REAL_E2E, 'run through playwright.homestation.config.ts')
  test.use({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 2 })

  test('a long read’s picture is asked at the size the reader shows it, at 2048 in the editor', async ({ page }) => {
    const nfs = await routeToNfsServer(page)
    const hello = await (await page.request.post(`${nfs}/nfs/v1/hello`, { data: { args: {} } })).json()
    test.skip(!hello.result.repr?.thumbnail_edges, 'the node has no thumbnail ladder')
    const asks = reprAsks(page)
    await page.goto(`/homestation?${DEV}&fbData=nfsp`)
    await acceptTermsIfAsked(page)
    await page.getByTestId('hs-publish-open').click()
    await page.getByTestId('hs-publish-mode-article').click()
    const title = `A grid study (${Date.now().toString(36)})`
    await page.getByTestId('hs-article-title').fill(title)
    await page.getByTestId('hs-article-editor').click()
    await page.keyboard.type('A portrait grid, taken on a phone.')
    await page.keyboard.press('Enter')
    await page.getByTestId('hs-article-image-file').setInputFiles(fixture('portrait_grid.heic'))
    await expect(page.getByTestId('hs-article-image')).toHaveAttribute('data-status', 'uploaded', { timeout: 30_000 })
    await page.getByTestId('hs-publish-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible()

    await openFromMore(page, 'hs-nav-published')
    await card(page, title).first().getByText(title).first().click()
    const picture = page.getByTestId('hs-article-body').getByTestId('hs-article-picture').locator('img')
    await expect(picture).toHaveAttribute('data-thumb', 'pipeline', { timeout: 30_000 })
    // the step for the measured box at 2×: the smallest of the node's ladder at least 80 % of it
    const shown = Number(await picture.getAttribute('data-edge'))
    const step = (hello.result.repr.thumbnail_edges as number[]).find(edge => edge >= shown * 2 * 0.8) ?? 2048
    expect(step).toBeGreaterThan(640)
    expect(asks).toContainEqual(expect.objectContaining({ purpose: 'thumbnail', edge: step }))

    await page.getByTestId('hs-detail').getByTestId('hs-card-more').click()
    await page.getByRole('menuitem', { name: /Edit/ }).click()
    await expect(page.getByTestId('hs-article-editor').getByTestId('hs-article-image').locator('img')).toHaveAttribute('data-thumb', 'pipeline', { timeout: 30_000 })
    expect(asks).toContainEqual(expect.objectContaining({ purpose: 'thumbnail', edge: 2048 }))
    // the cover templates around it: the 1280 step
    await expect(page.getByTestId('hs-article-cover-image')).toBeEnabled()
    await expect.poll(() => asks.filter(ask => ask.edge === 1280).length, { timeout: 30_000 }).toBeGreaterThan(0)
  })

  test('a video’s inline clip is asked for as soon as its upload finishes', async ({ page }) => {
    const nfs = await routeToNfsServer(page)
    const hello = await (await page.request.post(`${nfs}/nfs/v1/hello`, { data: { args: {} } })).json()
    test.skip(!hello.result.repr?.profiles?.includes('inline-video'), 'the node makes no inline clips')
    const asks = reprAsks(page)
    await page.goto(`/homestation?${DEV}&fbData=nfsp`)
    await acceptTermsIfAsked(page)
    await page.getByTestId('hs-publish-open').click()
    await page.getByTestId('hs-publish-file').setInputFiles(fixture('h264_aac.mov'))
    await expect(page.getByTestId('hs-publish-attachment').filter({ hasText: 'h264_aac.mov' })).toHaveAttribute('data-status', 'uploaded', { timeout: 30_000 })
    await expect.poll(() => asks.filter(ask => ask.purpose === 'inline'), { timeout: 15_000 }).toEqual([
      expect.objectContaining({ purpose: 'inline', state: expect.stringMatching(/^(processing|completed)$/) }),
    ])
  })
})
