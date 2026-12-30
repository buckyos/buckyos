import { contentRefsRepresentations } from 'buckyos/transfer'
import type { ZoneContent } from 'buckyos/content'
import { expect, test, type Page } from '@playwright/test'

/* HomeStation composer: editing a post, long reads, drafts and schedules, paste and drop, @-mentions, place and the
   photo-location rule (notepads/homestation-ui-improve-todo.md E, P, F5). Mock store. */

const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAMAAAACCAIAAAASFvFNAAAAEElEQVR4nGOQSGiAIAY4CwA3xAXR9dQuOAAAAABJRU5ErkJggg==', 'base64')
const JPEG = Buffer.from('/9j/4AAQSkZJRgABAgAAAQABAAD//gAQTGF2YzYxLjE5LjEwMQD/2wBDAAgEBAQEBAUFBQUFBQYGBgYGBgYGBgYGBgYHBwcICAgHBwcGBgcHCAgICAkJCQgICAgJCQoKCgwMCwsODg4RERT/xABMAAEBAAAAAAAAAAAAAAAAAAAABQEBAQAAAAAAAAAAAAAAAAAABAUQAQAAAAAAAAAAAAAAAAAAAAARAQAAAAAAAAAAAAAAAAAAAAD/wAARCAAGAAgDASIAAhEAAxEA/9oADAMBAAIRAxEAPwCOAOkv/9k=', 'base64')

/** Two seconds of video: 0.6 s of black, then colour (the cover should skip the black). */
const WEBM = Buffer.from('GkXfo59ChoEBQveBAULygQRC84EIQoKEd2VibUKHgQJChYECGFOAZwEAAAAAAATEEU2bdLpNu4tTq4QVSalmU6yBoU27i1OrhBZUrmtTrIHWTbuMU6uEElTDZ1OsggEjTbuMU6uEHFO7a1OsggRk7AEAAAAAAABZAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAVSalmsCrXsYMPQkBNgIxMYXZmNjEuNy4xMDNXQYxMYXZmNjEuNy4xMDNEiYhAoTAAAAAAABZUrmvIrgEAAAAAAAA/14EBc8WI7XU/02O4NYScgQAitZyDdW5kiIEAhoVWX1ZQOIOBASPjg4QF9eEA4JCwgUC6gSSagQJVsIRVuYEBElTDZ/tzc59jwIBnyJlFo4dFTkNPREVSRIeMTGF2ZjYxLjcuMTAzc3PWY8CLY8WI7XU/02O4NYRnyKFFo4dFTkNPREVSRIeUTGF2YzYxLjE5LjEwMSBsaWJ2cHhnyKFFo4hEVVJBVElPTkSHkzAwOjAwOjAyLjIwMDAwMDAwMAAfQ7Z1QrvngQCjqIEAAICwAgCdASpAACQAAEcIhYWIhYSIAgIABo5PzMeb8VgA/v+rUICjloEAZADRAQABEBAAGAAYWC/0AAiMAACjloEAyADRAQABEBAAGAAYWC/0AAiMAACjloEBLADRAQABEBAAGAAYWC/0AAiMAACjloEBkADRAQABEBAAGAAYWC/0AAiMAACjqIEB9ICwAgCdASpAACQAAEcIhYWIhYSIAgIABo5PzMeb8VgA/v+rUICjloECWADRAQABEBAAGAAYWC/0AAiMAACjloECvADRAQABEBAAGAAYWC/0AAiMAACjwoEDIIBQAwCdASpAACQAAEcIhYWIhYSIAgICdaoD+AIHCNVnmY830gD+8FMf/33w974e98P84v/3Hl+48v3Hl/7igKOWgQOEANEBAAEQEAAYABhYL/QACIwAAKOWgQPoANEBAAEQEAAYABhYL/QACIwAAKOWgQRMANEBAAEQEAAYABhYL/QACIwAAKOWgQSwANEBAAEQEAAYABhYL/QACIwAAKPCgQUUgFADAJ0BKkAAJAAARwiFhYiFhIgCAgJ1qgP4AgcI1WeZjzfSAP7wUx//ffD3vh73w/zi//ceX7jy/ceX/uKAo5aBBXgA0QEAARAQABgAGFgv9AAIjAAAo5aBBdwA0QEAARAQABgAGFgv9AAIjAAAo5aBBkAA0QEAARAQABgAGFgv9AAIjAAAo5aBBqQA0QEAARAQABgAGFgv9AAIjAAAo8KBBwiAUAMAnQEqQAAkAABHCIWFiIWEiAICAnWqA/gCBwjVZ5mPN9IA/vBTH/998Pe+HvfD/OL/9x5fuPL9x5f+4oCjloEHbADRAQABEBAAGAAYWC/0AAiMAACjloEH0ADRAQABEBAAGAAYWC/0AAiMAACjloEINADRAQABEBAAGAAYWC/0AAiMAAAcU7tr27uPs4EAt4r3gQHxggGj8IEDu5CzggH0t4r3gQHxggGj8IGNu5CzggMgt4r3gQHxggGj8IHnu5GzggUUt4v3gQHxggGj8IIBi7uRs4IHCLeL94EB8YIBo/CCAi8=', 'base64')

/** The JPEG above with an Exif GPS directory (35°40′30″N 139°45′10″E) after its SOI marker. */
function jpegWithGps(): Buffer {
  const tiff = Buffer.alloc(128)
  tiff.write('II', 0, 'latin1')
  tiff.writeUInt16LE(42, 2)
  tiff.writeUInt32LE(8, 4)
  tiff.writeUInt16LE(1, 8)
  tiff.writeUInt16LE(0x8825, 10)
  tiff.writeUInt16LE(4, 12)
  tiff.writeUInt32LE(1, 14)
  tiff.writeUInt32LE(26, 18)
  tiff.writeUInt16LE(4, 26)
  const entry = (index: number, tag: number, type: number, count: number, value: number) => {
    const at = 28 + index * 12
    tiff.writeUInt16LE(tag, at)
    tiff.writeUInt16LE(type, at + 2)
    tiff.writeUInt32LE(count, at + 4)
    tiff.writeUInt32LE(value, at + 8)
  }
  entry(0, 1, 2, 2, 0x4e)
  entry(1, 2, 5, 3, 80)
  entry(2, 3, 2, 2, 0x45)
  entry(3, 4, 5, 3, 104)
  ;[[80, [35, 40, 30]], [104, [139, 45, 10]]].forEach(([at, values]) => (values as number[]).forEach((value, index) => {
    tiff.writeUInt32LE(value, (at as number) + index * 8)
    tiff.writeUInt32LE(1, (at as number) + index * 8 + 4)
  }))
  const header = Buffer.from([0xff, 0xe1, 0, 0, 0x45, 0x78, 0x69, 0x66, 0, 0])
  header.writeUInt16BE(2 + 6 + tiff.length, 2)
  return Buffer.concat([JPEG.subarray(0, 2), header, tiff, JPEG.subarray(2)])
}

function trackErrors(page: Page) {
  const errors: string[] = []
  page.on('console', message => {
    if (message.type() === 'error') errors.push(message.text())
  })
  page.on('pageerror', error => errors.push(error.message))
  return errors
}

async function openHomeStation(page: Page) {
  await page.goto('/homestation')
  await expect(page.getByTestId('hs-card').first()).toBeVisible()
}

async function openFromMore(page: Page, testId: string) {
  await page.getByTestId('hs-nav-more').click()
  await page.getByTestId(testId).click()
}

const card = (page: Page, text: string) => page.getByTestId('hs-card').filter({ hasText: text })

test.describe('HomeStation composer on a desktop', () => {
  test.use({ viewport: { width: 1440, height: 900 } })

  test('E1 E2 E4 an own post is edited in the full composer: a picture added, history kept private', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await openFromMore(page, 'hs-nav-published')
    const mine = card(page, 'Spent the weekend wiring HomeStation').first()
    await mine.getByTestId('hs-card-more').click()
    await page.getByRole('menuitem', { name: /Edit/ }).click()
    const text = page.getByTestId('hs-publish-text')
    await expect(text).toHaveValue(/Spent the weekend wiring HomeStation/)
    await expect(page.getByTestId('hs-publish-audience')).toHaveCount(0)
    await text.fill('Spent the weekend wiring HomeStation into my OOD. Photo of the rack below.')
    await page.getByTestId('hs-publish-file').setInputFiles({ name: 'rack.png', mimeType: 'image/png', buffer: PNG })
    await expect(page.getByTestId('hs-publish-attachment').filter({ hasText: 'rack.png' })).toHaveAttribute('data-status', 'uploaded')
    const history = page.getByTestId('hs-publish-history-toggle')
    await expect(history).toBeChecked()
    await history.uncheck()
    await expect(page.getByTestId('hs-publish-history')).toContainText('can’t be recalled')
    await page.getByTestId('hs-publish-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'New version published' })).toBeVisible()
    const edited = card(page, 'Photo of the rack below').first()
    await expect(edited).toBeVisible()
    await edited.getByText('Photo of the rack below', { exact: false }).first().click()
    await expect(page.getByTestId('hs-detail')).toContainText('Photo of the rack below')
    expect(errors).toEqual([])
  })

  test('P1 P2 a long read with a picture and a template cover reads back with its picture', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-publish-open').click()
    await page.getByTestId('hs-publish-mode-article').click()
    await expect(page.getByTestId('hs-article-open-aiws')).toBeVisible()
    await page.getByTestId('hs-article-title').fill('Notes from the balcony')
    const editor = page.getByTestId('hs-article-editor')
    await editor.click()
    await page.keyboard.type('## Week one')
    await page.keyboard.press('Enter')
    await page.keyboard.type('Tomatoes went in on **Saturday** morning.')
    await expect(editor.locator('h2')).toHaveText('Week one')
    await expect(editor.locator('strong')).toHaveText('Saturday')
    await page.keyboard.press('Enter')
    await page.getByTestId('hs-article-image-file').setInputFiles({ name: 'beds.png', mimeType: 'image/png', buffer: PNG })
    const figure = editor.getByTestId('hs-article-image')
    await expect(figure).toHaveAttribute('data-status', 'uploaded')
    await page.keyboard.type('Thanks @Sar')
    await page.getByTestId('hs-mention-menu').getByRole('button', { name: 'Sarah Kim' }).click()
    await expect(editor).toContainText('Thanks @Sarah Kim')
    await expect(page.getByTestId('hs-article-summary')).toHaveValue(/Week one Tomatoes went in on Saturday morning/)
    await expect(page.getByTestId('hs-article-cover-image')).toBeEnabled()
    await page.getByTestId('hs-article-cover-color').click()
    await expect(page.getByTestId('hs-article-cover-color')).toHaveAttribute('aria-checked', 'true')
    await page.getByTestId('hs-publish-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible()

    await openFromMore(page, 'hs-nav-published')
    await card(page, 'Notes from the balcony').first().getByText('Notes from the balcony').first().click()
    const body = page.getByTestId('hs-article-body')
    await expect(body).toHaveAttribute('data-state', 'ready')
    await expect(body.locator('h3')).toHaveText('Week one')
    await expect(body.locator('strong')).toHaveText('Saturday')
    await expect(body.getByTestId('hs-article-picture')).toHaveAttribute('data-name', 'beds.png')
    // the template cover was drawn and uploaded as an object of the post
    await expect(body.locator('img[data-object]').first()).toBeVisible()
    expect(await body.locator('img[data-object]').count()).toBeGreaterThanOrEqual(2)

    // editing starts from the published body, its picture and its cover
    await page.getByTestId('hs-detail').getByTestId('hs-card-more').click()
    await page.getByRole('menuitem', { name: /Edit/ }).click()
    await expect(page.getByTestId('hs-article-title')).toHaveValue('Notes from the balcony')
    const again = page.getByTestId('hs-article-editor')
    await expect(again.locator('h2')).toHaveText('Week one')
    await expect(again.getByTestId('hs-article-image')).toHaveAttribute('data-status', 'uploaded')
    await expect(page.getByTestId('hs-article-cover-current')).toHaveAttribute('aria-checked', 'true')
    await page.getByTestId('hs-article-title').fill('Notes from the balcony, week one')
    await page.getByTestId('hs-publish-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'New version published' })).toBeVisible()
    await page.getByTestId('hs-open-latest').click()
    await expect(page.getByTestId('hs-article-body').locator('h1')).toHaveText('Notes from the balcony, week one')
    await expect(page.getByTestId('hs-article-body').getByTestId('hs-article-picture')).toHaveAttribute('data-name', 'beds.png')
    expect(errors).toEqual([])
  })

  test('P1 the reader resolves a long read’s pictures through its directory', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const target = card(page, 'A balcony garden journal')
    await expect.poll(async () => {
      if (await target.count()) return true
      await page.getByTestId('hs-feed-scroll').evaluate(element => element.scrollTo(0, element.scrollHeight))
      return false
    }, { timeout: 15_000 }).toBe(true)
    await target.first().getByText('A balcony garden journal').first().click()
    const body = page.getByTestId('hs-article-body')
    await expect(body).toHaveAttribute('data-state', 'ready')
    await expect(body.getByTestId('hs-article-picture')).toHaveCount(2)
    await expect(body.locator('[data-testid="hs-article-picture"][data-name="beds.jpg"] img')).toBeVisible()
    expect(errors).toEqual([])
  })

  test('F4 a video is published with its first frame that isn’t black as the cover', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-publish-open').click()
    await page.getByTestId('hs-publish-text').fill('Sunset clip with a picked cover')
    await page.getByTestId('hs-publish-file').setInputFiles({ name: 'sunset.webm', mimeType: 'video/webm', buffer: WEBM })
    const picker = page.getByTestId('hs-video-cover')
    await expect(picker).toHaveAttribute('data-state', 'ready')
    expect(Number(await page.getByTestId('hs-video-cover-slider').inputValue())).toBeGreaterThan(0.5)
    await expect(page.getByTestId('hs-publish-attachment').filter({ hasText: 'sunset.webm' })).toHaveAttribute('data-status', 'uploaded')
    await page.getByTestId('hs-publish-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible()
    await openFromMore(page, 'hs-nav-published')
    const post = card(page, 'Sunset clip with a picked cover').first()
    await expect(post.locator('img[data-object]').first()).toBeVisible()
    await expect(post.getByTestId('hs-cover-placeholder')).toHaveCount(0)
    expect(errors).toEqual([])
  })

  test('P1 Markdown pasted as text becomes formatted text; Shift+paste keeps it as typed', async ({ page }) => {
    await openHomeStation(page)
    await page.getByTestId('hs-publish-open').click()
    await page.getByTestId('hs-publish-mode-article').click()
    const editor = page.getByTestId('hs-article-editor')
    await editor.click()
    const paste = (text: string, shift: boolean) => editor.evaluate((element, args) => {
      const data = new DataTransfer()
      data.setData('text/plain', args.text)
      if (args.shift) element.dispatchEvent(new KeyboardEvent('keydown', { key: 'Shift', shiftKey: true, bubbles: true }))
      element.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
      if (args.shift) element.dispatchEvent(new KeyboardEvent('keyup', { key: 'Shift', bubbles: true }))
    }, { text, shift })
    await paste('# Pasted heading\n\n- one\n- two', false)
    await expect(editor.locator('h1')).toHaveText('Pasted heading')
    await expect(editor.locator('li')).toHaveCount(2)
    await paste('**kept as typed**', true)
    await expect(editor).toContainText('**kept as typed**')
  })

  test('P4 a draft saves itself, survives leaving, and opens again from Drafts', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-publish-open').click()
    await page.getByTestId('hs-publish-text').fill('Half-written thoughts about weekend backups')
    // autosave about two seconds after typing stops
    await page.waitForTimeout(2600)
    await page.getByRole('button', { name: 'Back' }).click()
    const leave = page.getByTestId('hs-compose-leave')
    await expect(leave).toBeVisible()
    await page.getByTestId('hs-compose-leave-save').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Saved to Drafts' })).toBeVisible()
    await openFromMore(page, 'hs-nav-drafts')
    const saved = page.getByTestId('hs-draft').filter({ hasText: 'Half-written thoughts' })
    await expect(saved).toHaveCount(1)
    await saved.getByTestId('hs-draft-open').click()
    await expect(page.getByTestId('hs-publish-text')).toHaveValue('Half-written thoughts about weekend backups')
    await page.getByTestId('hs-publish-text').fill('Half-written thoughts about weekend backups, now finished.')
    await page.getByTestId('hs-publish-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible()
    await expect(page.getByTestId('hs-drafts')).toBeVisible()
    await expect(page.getByTestId('hs-draft').filter({ hasText: 'Half-written thoughts' })).toHaveCount(0)

    // discarding a new post leaves nothing behind
    await page.getByTestId('hs-publish-open').click()
    await page.getByTestId('hs-publish-text').fill('Never mind this one')
    await page.waitForTimeout(2600)
    await page.getByRole('button', { name: 'Back' }).click()
    await page.getByTestId('hs-compose-leave-discard').click()
    await openFromMore(page, 'hs-nav-drafts')
    await expect(page.getByTestId('hs-drafts')).toBeVisible()
    await expect(page.getByTestId('hs-draft').filter({ hasText: 'Never mind this one' })).toHaveCount(0)
    expect(errors).toEqual([])
  })

  test('P5 a scheduled post shows its time and publishes when due', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-publish-open').click()
    const text = 'Scheduled hello from the composer'
    await page.getByTestId('hs-publish-text').fill(text)
    await page.getByTestId('hs-publish-schedule').click()
    const when = await page.evaluate(() => {
      const at = new Date(Date.now() + 4000)
      const pad = (value: number) => String(value).padStart(2, '0')
      return `${at.getFullYear()}-${pad(at.getMonth() + 1)}-${pad(at.getDate())}T${pad(at.getHours())}:${pad(at.getMinutes())}:${pad(at.getSeconds())}`
    })
    await page.getByTestId('hs-publish-schedule-input').fill(when)
    await page.getByTestId('hs-publish-schedule-save').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Scheduled ·' })).toBeVisible()
    await expect(page.getByTestId('hs-publish-text')).toHaveValue('')
    await page.waitForTimeout(6000)
    await openFromMore(page, 'hs-nav-published')
    await expect(card(page, text)).toHaveCount(1)
    expect(errors).toEqual([])
  })

  test('P6 a pasted picture is attached, a pasted URL offers a card, attachments reorder by drag', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-publish-open').click()
    const text = page.getByTestId('hs-publish-text')
    await text.click()
    await text.evaluate(async (element, base64) => {
      const bytes = Uint8Array.from(atob(base64), char => char.charCodeAt(0))
      const data = new DataTransfer()
      data.items.add(new File([bytes], 'screenshot.png', { type: 'image/png' }))
      element.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
    }, PNG.toString('base64'))
    await expect(page.getByTestId('hs-publish-attachment').filter({ hasText: 'screenshot.png' })).toHaveAttribute('data-status', 'uploaded')
    await page.getByTestId('hs-publish-file').setInputFiles({ name: 'second.png', mimeType: 'image/png', buffer: PNG })
    const rows = page.getByTestId('hs-publish-attachment')
    await expect(rows).toHaveCount(2)
    await expect(rows.nth(1)).toHaveAttribute('data-status', 'uploaded')
    const handle = rows.nth(1).getByTestId('hs-attachment-handle')
    const target = await rows.nth(0).boundingBox()
    const start = await handle.boundingBox()
    await page.mouse.move(start!.x + start!.width / 2, start!.y + start!.height / 2)
    await page.mouse.down()
    await page.mouse.move(start!.x + start!.width / 2, target!.y + 4, { steps: 6 })
    await page.mouse.up()
    expect(await rows.evaluateAll(items => items.map(item => item.getAttribute('data-name')))).toEqual(['second.png', 'screenshot.png'])

    await text.evaluate(element => {
      const data = new DataTransfer()
      data.setData('text/plain', 'https://example.org/notes/balcony-garden')
      element.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
    })
    await expect(page.getByTestId('hs-publish-link-offer')).toBeVisible()
    await page.getByTestId('hs-publish-link-offer-accept').click()
    await expect(page.getByTestId('hs-publish-link')).toContainText('example.org/notes/balcony-garden')

    // Zone references: one with an object ID is attached as it is, one without waits for snapshot
    await text.evaluate(element => {
      const data = new DataTransfer()
      data.setData('application/vnd.buckyos.content-refs+json', JSON.stringify({ v: 1, items: [
        { origin: 'zone', kind: 'file', source: { kind: 'object-id', objectId: 'cyfile:mock-zone-photo' }, objId: 'cyfile:mock-zone-photo', hints: { name: 'zone-photo.jpg', mime: 'image/jpeg' } },
        { origin: 'zone', kind: 'file', source: { kind: 'cyfs-path', path: 'cyfs:///home/leo/Pictures/trip.jpg' }, hints: { name: 'trip.jpg', mime: 'image/jpeg' } },
      ] }))
      element.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
    })
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'can’t be attached directly yet' })).toBeVisible()
    await expect(rows.filter({ hasText: 'zone-photo.jpg' })).toHaveAttribute('data-status', 'uploaded')
    await expect(rows.filter({ hasText: 'trip.jpg' })).toHaveCount(0)
    expect(errors).toEqual([])
  })

  test('HS-01 a picture copied together with words: one attachment, the words at the caret, no file name', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-publish-open').click()
    const photo: ZoneContent = { origin: 'zone', kind: 'file', source: { kind: 'object-id', objectId: 'cyfile:mock-zone-photo' }, objId: 'cyfile:mock-zone-photo', hints: { name: 'zone-photo.jpg', mime: 'image/jpeg' } }
    const html = `${contentRefsRepresentations([photo])['text/html']}<p>from the balcony</p>`
    const paste = (element: HTMLElement, html: string) => {
      const data = new DataTransfer()
      data.setData('text/html', html)
      data.setData('text/plain', 'zone-photo.jpg\nfrom the balcony')
      element.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
    }
    const text = page.getByTestId('hs-publish-text')
    await text.fill('A view , at last')
    await text.evaluate((element: HTMLTextAreaElement) => { element.focus(); element.setSelectionRange(7, 7) })
    await text.evaluate(paste, html)
    await expect(page.getByTestId('hs-publish-attachment')).toHaveCount(1)
    await expect(page.getByTestId('hs-publish-attachment')).toHaveAttribute('data-name', 'zone-photo.jpg')
    await expect(text).toHaveValue('A view from the balcony, at last')

    // dropped, the words go to the text as well
    await text.fill('')
    await text.evaluate((element, html) => {
      const data = new DataTransfer()
      data.setData('text/html', html)
      data.setData('text/plain', 'zone-photo.jpg\nfrom the balcony')
      element.dispatchEvent(new DragEvent('drop', { dataTransfer: data, bubbles: true, cancelable: true }))
    }, html)
    await expect(page.getByTestId('hs-publish-attachment')).toHaveCount(2)
    await expect(text).toHaveValue('from the balcony')
    expect(errors).toEqual([])
  })

  test('HS-01 a long read takes the picture and the words once, pasted or dropped', async ({ page }) => {
    await openHomeStation(page)
    await page.getByTestId('hs-publish-open').click()
    await page.getByTestId('hs-publish-mode-article').click()
    const editor = page.getByTestId('hs-article-editor')
    await editor.click()
    const photo: ZoneContent = { origin: 'zone', kind: 'file', source: { kind: 'object-id', objectId: 'cyfile:mock-zone-photo' }, hints: { name: 'zone-photo.jpg' } }
    const html = `${contentRefsRepresentations([photo])['text/html']}<p>from the balcony</p>`
    for (const kind of ['paste', 'drop'] as const) {
      await editor.evaluate((element, { html, kind }) => {
        const data = new DataTransfer()
        data.setData('text/html', html)
        data.setData('text/plain', 'zone-photo.jpg\nfrom the balcony')
        const box = element.getBoundingClientRect()
        element.dispatchEvent(kind === 'paste' ? new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true })
          : new DragEvent('drop', { dataTransfer: data, bubbles: true, cancelable: true, clientX: box.x + 20, clientY: box.bottom - 4 }))
      }, { html, kind })
      await expect(editor.getByTestId('hs-article-image'), kind).toHaveCount(kind === 'paste' ? 1 : 2)
      await expect(editor.getByText('from the balcony'), kind).toHaveCount(kind === 'paste' ? 1 : 2)
      await expect(editor.getByText('zone-photo.jpg'), kind).toHaveCount(0)
    }
  })

  test('HS-02 cells copied in Excel are text only; a screenshot on its own is an attachment', async ({ page, context }) => {
    await context.grantPermissions(['clipboard-read', 'clipboard-write'])
    await openHomeStation(page)
    await page.getByTestId('hs-publish-open').click()
    const text = page.getByTestId('hs-publish-text')
    const write = (cells: boolean) => page.evaluate(async ({ cells, base64 }) => {
      const png = await (await fetch(`data:image/png;base64,${base64}`)).blob()
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': png, ...(cells ? {
        'text/plain': new Blob(['Item\tPrice\nApple\t12\n'], { type: 'text/plain' }),
        'text/html': new Blob(['<table><tr><td>Item</td><td>Price</td></tr><tr><td>Apple</td><td>12</td></tr></table>'], { type: 'text/html' }),
      } : {}) })])
    }, { cells, base64: PNG.toString('base64') })
    await write(true)
    await text.focus()
    await page.keyboard.press('ControlOrMeta+V')
    await expect(text).toHaveValue(/^Item\tPrice\nApple\t12\n?$/)
    await expect(page.getByTestId('hs-publish-attachment')).toHaveCount(0)
    await write(false)
    await text.focus()
    await page.keyboard.press('ControlOrMeta+V')
    await expect(page.getByTestId('hs-publish-attachment')).toHaveCount(1)
  })

  test('P10 @ in a comment picks a person; someone who can’t see the post is pointed out first', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await card(page, 'New design explorations').first().getByTestId('hs-comment').click()
    const box = page.getByTestId('hs-comment-form').getByRole('textbox')
    await box.click()
    await page.keyboard.type('Looks great, @Ali')
    await page.getByTestId('hs-mention-menu').getByRole('button', { name: 'Alice Chen' }).click()
    await expect(box).toHaveValue('Looks great, @Alice Chen ')
    await page.getByTestId('hs-comment-submit').click()
    await expect(page.getByTestId('hs-comment-row').filter({ hasText: 'Looks great, @Alice Chen' })).toBeVisible()

    // a restricted post: the comment goes to its author only, so another mentioned person can't see it
    await page.goto('/homestation')
    const friendsOnly = card(page, 'Family BBQ this weekend')
    await expect.poll(async () => {
      if (await friendsOnly.count()) return true
      await page.getByTestId('hs-feed-scroll').evaluate(element => element.scrollTo(0, element.scrollHeight))
      return false
    }, { timeout: 15_000 }).toBe(true)
    await friendsOnly.first().getByTestId('hs-comment').click()
    const restricted = page.getByTestId('hs-comment-form').getByRole('textbox')
    await restricted.click()
    await page.keyboard.type('Save me a plate @Bob')
    await page.keyboard.press('Enter')
    await expect(restricted).toHaveValue('Save me a plate @Bob Zhang ')
    await page.getByTestId('hs-comment-submit').click()
    await expect(page.getByTestId('hs-mention-unseen')).toContainText('Bob Zhang can’t see this post')
    await page.getByTestId('hs-mention-remove').click()
    await page.getByTestId('hs-comment-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'to the author only' })).toBeVisible()
    expect(errors).toEqual([])
  })

  test('F5 F7 a photo’s location is removed before upload; a place, a person and a status are added by hand', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-publish-open').click()
    await page.getByTestId('hs-publish-text').fill('Morning walk')
    await page.getByTestId('hs-publish-file').setInputFiles({ name: 'walk.jpg', mimeType: 'image/jpeg', buffer: jpegWithGps() })
    const offer = page.getByTestId('hs-publish-place-offer')
    await expect(offer).toHaveAttribute('data-kept', 'false')
    await expect(offer).toContainText('removed before uploading')
    await page.getByTestId('hs-publish-place-offer-input').fill('Kyoto')
    await page.getByTestId('hs-publish-place-offer-add').click()
    await expect(page.getByTestId('hs-publish-tag').filter({ hasText: 'Kyoto' })).toHaveAttribute('data-dimension', 'place')
    await page.getByTestId('hs-publish-person').click()
    await page.getByTestId('hs-publish-person-input').fill('Grandma Li')
    await page.keyboard.press('Enter')
    await expect(page.getByTestId('hs-publish-tag').filter({ hasText: 'Grandma Li' })).toHaveAttribute('data-dimension', 'person')
    await page.getByTestId('hs-publish-status').click()
    await page.getByTestId('hs-publish-status-input').fill('Walking')
    await expect(page.getByTestId('hs-publish-status-chip')).toContainText('Walking')

    // the bytes uploaded no longer carry GPS, and nothing location-like goes into the file's meta
    const probe = await page.evaluate(async base64 => {
      const { prepareForUpload } = await import('/src/app/homestation/publish/privacy.ts')
      const { probedMetaOf, fileMetaOf } = await import('/src/app/homestation/api/fileKind.ts')
      const original = new File([Uint8Array.from(atob(base64), char => char.charCodeAt(0))], 'walk.jpg', { type: 'image/jpeg' })
      const prepared = await prepareForUpload(original)
      return { before: (await probedMetaOf(original)).geo ?? null, after: (await probedMetaOf(prepared.file)).geo ?? null, meta: 'geo' in await fileMetaOf(original), size: prepared.file.size === original.size }
    }, jpegWithGps().toString('base64'))
    expect(probe.before).toEqual({ lat: 35.675, lon: 139.752778 })
    expect(probe.after).toBeNull()
    expect(probe.meta).toBe(false)
    expect(probe.size).toBe(true)
    await expect(page.getByTestId('hs-publish-attachment').filter({ hasText: 'walk.jpg' })).toHaveAttribute('data-status', 'uploaded')
    await page.getByTestId('hs-publish-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible()
    expect(errors).toEqual([])
  })
})

test.describe('HomeStation composer on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

  test('the long-read composer fits a phone and a closed post asks to be kept', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-publish-open').tap()
    await page.getByTestId('hs-publish-mode-article').tap()
    await page.getByTestId('hs-article-title').fill('Phone long read')
    await page.getByTestId('hs-article-editor').tap()
    await page.keyboard.type('Typed on a phone.')
    await expect(page.getByTestId('hs-article-cover')).toBeVisible()
    const width = await page.evaluate(() => Math.max(document.documentElement.scrollWidth, document.body.scrollWidth))
    expect(width).toBeLessThanOrEqual(390)
    await page.getByRole('button', { name: 'Back' }).tap()
    await expect(page.getByTestId('hs-compose-leave')).toBeVisible()
    await page.getByTestId('hs-compose-leave-stay').tap()
    await expect(page.getByTestId('hs-article-title')).toHaveValue('Phone long read')
    expect(errors).toEqual([])
  })
})

/**
 * HomeStation files on a node with a Preview Pipeline: originals that are too large to stand in for their stills (the
 * mock resolves them as bytes in memory, which would), and each ask of the Pipeline recorded as `name:purpose@step`.
 */
async function recordPipeline(page: Page) {
  await page.evaluate(async () => {
    const sources = '/src/components/preview/hostSources.ts'
    const providers = '/src/components/preview/provider.ts'
    const media = '/src/components/preview/mediaTypes.ts'
    const { previewSourceResolverFor, registerPreviewSourceResolver } = await import(sources) as typeof import('../../../src/components/preview/hostSources')
    const { ensurePreviewProvider, registerPreviewProvider } = await import(providers) as typeof import('../../../src/components/preview/provider')
    const { thumbnailEdge } = await import(media) as typeof import('../../../src/components/preview/mediaTypes')
    const resolver = previewSourceResolverFor('homestation-file')!
    registerPreviewSourceResolver('homestation-file', {
      resolvePreviewSource: resolver.resolvePreviewSource,
      async describePreviewSource(source) {
        const value = (source as { value: { objId: string; name: string } }).value
        const type = value.name.endsWith('.webm') ? 'video/webm' : 'image/png'
        return { originalSource: source, sourceObjectId: value.objId, inputObjectId: value.objId, displayName: value.name, size: 4_000_000, objectType: 'file', mediaTypeHints: [type] }
      },
    })
    const base = await ensurePreviewProvider()
    const asked: string[] = []
    Object.assign(window, { __asked: asked })
    registerPreviewProvider({
      ...base,
      ensurePreviewWork(request) {
        const { purpose, viewport } = request.targetProfile
        asked.push(`${request.source.displayName}:${purpose}${purpose === 'thumbnail' ? `@${thumbnailEdge(viewport)}` : ''}`)
        return base.ensurePreviewWork(request)
      },
    })
  })
}

const asked = (page: Page) => page.evaluate(() => [...(window as never as { __asked: string[] }).__asked].sort())

test.describe('HomeStation composer renditions on a 1280 px screen at 2×', () => {
  test.use({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 2 })

  test('P1 P2 an edited long read shows its picture as the 2048 still; the cover templates share one 1280 still, the cover is drawn from the 2048 one', async ({ page }) => {
    const errors = trackErrors(page)
    // Pictures drawn on a canvas are decoded (`decode()`); one shown in an <img> is not.
    await page.addInitScript(() => {
      const decodes: string[] = []
      Object.assign(window, { __decodes: decodes, __mockPreviewPlans: { 'beds.png': ['thumbnail'] } })
      const decode = HTMLImageElement.prototype.decode
      HTMLImageElement.prototype.decode = function (this: HTMLImageElement) {
        decodes.push(this.src)
        return decode.call(this)
      }
    })
    const decodes = () => page.evaluate(() => (window as never as { __decodes: string[] }).__decodes.length)
    await openHomeStation(page)
    await page.getByTestId('hs-publish-open').click()
    await page.getByTestId('hs-publish-mode-article').click()
    await page.getByTestId('hs-article-title').fill('Beds after a week')
    await page.getByTestId('hs-article-editor').click()
    await page.keyboard.type('Both boxes are full now.')
    await page.keyboard.press('Enter')
    await page.getByTestId('hs-article-image-file').setInputFiles({ name: 'beds.png', mimeType: 'image/png', buffer: PNG })
    await expect(page.getByTestId('hs-article-image')).toHaveAttribute('data-status', 'uploaded')
    // a picture of this device is shown from its own copy
    await expect(page.getByTestId('hs-article-image').locator('img')).toHaveAttribute('data-thumb', 'local')
    await page.getByTestId('hs-publish-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible()

    await recordPipeline(page)
    const before = await decodes()
    await openFromMore(page, 'hs-nav-published')
    await card(page, 'Beds after a week').first().getByText('Beds after a week').first().click()
    await expect(page.getByTestId('hs-article-body')).toHaveAttribute('data-state', 'ready')
    await page.getByTestId('hs-detail').getByTestId('hs-card-more').click()
    await page.getByRole('menuitem', { name: /Edit/ }).click()
    const picture = page.getByTestId('hs-article-editor').getByTestId('hs-article-image').locator('img')
    await expect(picture).toHaveAttribute('data-thumb', 'pipeline', { timeout: 15_000 })
    await expect(picture).toHaveAttribute('src', /^blob:/)
    await expect(page.getByTestId('hs-article-cover-image')).toBeEnabled()
    await expect.poll(() => asked(page), { timeout: 15_000 }).toEqual(['beds.png:thumbnail@1280', 'beds.png:thumbnail@2048'])
    await expect.poll(decodes).toBe(before + 1)
    // the five template canvases redraw as the title changes, from the same decoded still
    for (const title of ['Beds after one week', 'Beds after week one', 'The beds after week one']) {
      await page.getByTestId('hs-article-title').fill(title)
      await page.waitForTimeout(250)
    }
    expect(await decodes()).toBe(before + 1)

    await page.getByTestId('hs-article-cover-image').click()
    await page.getByTestId('hs-publish-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'New version published' })).toBeVisible()
    // the uploaded 1200 × 900 cover is drawn from the editor's 2048 still: nothing more is asked, one more decode
    expect(await asked(page)).toEqual(['beds.png:thumbnail@1280', 'beds.png:thumbnail@2048'])
    expect(await decodes()).toBe(before + 2)
    expect(errors).toEqual([])
  })

  test('F2 a video’s inline clip is asked for once its upload finishes, before anyone reads the post', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await recordPipeline(page)
    await page.getByTestId('hs-publish-open').click()
    await page.getByTestId('hs-publish-text').fill('Sunset, inline clip made at upload')
    await page.getByTestId('hs-publish-file').setInputFiles({ name: 'sunset.webm', mimeType: 'video/webm', buffer: WEBM })
    await expect(page.getByTestId('hs-publish-attachment').filter({ hasText: 'sunset.webm' })).toHaveAttribute('data-status', 'uploaded')
    await expect.poll(() => asked(page)).toEqual(['sunset.webm:inline'])
    await page.getByTestId('hs-publish-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible()
    expect(await asked(page)).toEqual(['sunset.webm:inline'])
    expect(errors).toEqual([])
  })
})
