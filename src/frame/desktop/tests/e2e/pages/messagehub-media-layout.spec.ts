import { expect, test, type Locator, type Page, type Route } from '@playwright/test'

const viewer = 'did:buckyos:user:self'
const peer = 'did:buckyos:person:alice'
const mediaOrigin = 'https://upload.wikimedia.org/layout-test/'

test.use({ viewport: { width: 1280, height: 720 } })

/** Open a saved conversation with outstanding image responses, optionally grouping the images into one message. */
async function openSlowConversation(page: Page, tailCount: number, groupImages?: string[]) {
  const requests = new Map<string, Route>()
  await page.route(`${mediaOrigin}*`, route => {
    requests.set(new URL(route.request().url()).pathname.split('/').pop()!, route)
  })
  await page.goto('/messagehub?entityId=did%3Abuckyos%3Aperson%3Abob')
  await expect(page.getByTestId('conversation-history')).toBeVisible()
  const sessionId = await page.evaluate(async ({ viewer, peer, mediaOrigin, tailCount, groupImages }) => {
    const store = window.__messageHubMock
    const context = { viewerDid: viewer, ownerDid: viewer, mode: 'self' as const }
    const session = await store.create(context, { entityId: peer, title: 'Delayed pictures', connection: 'native' })
    const labels = groupImages ? ['Pictures'] : ['upper.png', 'Reading here', 'lower.png']
    labels.push(...Array.from({ length: tailCount }, (_, i) => `After ${i}`))
    const now = store.now()
    for (const [i, label] of labels.entries()) {
      const images = label === 'Pictures' && groupImages ? groupImages : label.endsWith('.png') ? [label] : []
      const refs = images.map(name => ({
        role: 'input' as const, label: name, target: { type: 'data_obj' as const, obj_id: 'cyfile:' + name, uri_hint: mediaOrigin + name },
      }))
      await store.injectMessage(viewer, session.id, {
        kind: 'chat', from: peer, to: [viewer], created_at_ms: now + i, ui_message_id: 'layout-' + i,
        content: { format: 'text/plain', content: refs.length ? '' : label, refs },
      })
    }
    return session.id
  }, { viewer, peer, mediaOrigin, tailCount, groupImages })
  await page.goto(`/messagehub?entityId=${encodeURIComponent(peer)}&sessionId=${sessionId}`, { waitUntil: 'domcontentloaded' })
  const scroller = page.getByTestId('conversation-history').locator('.shell-scrollbar')
  await expect.poll(() => requests.size).toBe(groupImages?.length ?? 2)
  await expect(scroller.getByText('After ' + (tailCount - 1), { exact: true })).toBeAttached()
  return {
    scroller,
    async deliver(label: string, width: number, height: number) {
      await requests.get(label)!.fulfill({
        contentType: 'image/svg+xml',
        body: `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}"/>`,
      })
      await expect.poll(() => scroller.getByRole('img', { name: label, exact: true }).evaluate(img => (img as HTMLImageElement).naturalWidth), { intervals: [8] }).toBe(width)
    },
  }
}

/** Measure the largest displacement during loading, including positions later corrected by the virtualizer. */
async function trackRow(row: Locator) {
  return row.evaluateHandle(element => {
    const scroller = element.closest('.shell-scrollbar')!
    const position = () => element.getBoundingClientRect().top - scroller.getBoundingClientRect().top
    const origin = position()
    const state = { drift: 0, frame: 0 }
    const sample = () => {
      state.drift = Math.max(state.drift, Math.abs(position() - origin))
      state.frame = requestAnimationFrame(sample)
    }
    sample()
    return state
  })
}

async function putAtTop(target: Locator, offset: number) {
  await target.evaluate((element, offset) => {
    const scroller = element.closest('.shell-scrollbar')!
    scroller.scrollTop += element.getBoundingClientRect().top - scroller.getBoundingClientRect().top - offset
  }, offset)
  await expect.poll(() => target.evaluate((el, offset) =>
    Math.abs(el.getBoundingClientRect().top - el.closest('.shell-scrollbar')!.getBoundingClientRect().top - offset), offset))
    .toBeLessThanOrEqual(1)
}

for (const mode of ['bottom', 'reading'] as const) {
  test('delayed images keep the ' + mode + ' anchor through each frame', async ({ page }) => {
    const { scroller, deliver } = await openSlowConversation(page, 18)
    const row = scroller.locator('[data-message-index]').filter({ hasText: mode === 'bottom' ? /^After 17/ : /Reading here/ })
    await expect(row).toHaveCount(1)
    if (mode === 'reading') {
      // Put the bottom edge of upper.png just above the top of the viewport.
      await putAtTop(row, -3)
    } else {
      await expect.poll(() => scroller.evaluate(el => el.scrollHeight - el.clientHeight - el.scrollTop)).toBeLessThanOrEqual(1)
    }
    const trace = await trackRow(row)
    await deliver('upper.png', 700, 1000)
    await deliver('lower.png', 900, 280)
    const drift = await trace.evaluate(state => {
      cancelAnimationFrame(state.frame)
      return state.drift
    })
    expect(drift).toBeLessThanOrEqual(1)
  })
}

test('pictures in a short conversation grow upward into the free space', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 1100 })
  const { scroller, deliver } = await openSlowConversation(page, 1)
  const gapBelowLastRow = () => scroller.evaluate(el => {
    const last = Array.from(el.querySelectorAll('[data-index]')).at(-1)!
    return el.getBoundingClientRect().bottom - last.getBoundingClientRect().bottom - parseFloat(getComputedStyle(el).paddingBottom)
  })
  await expect.poll(gapBelowLastRow).toBeCloseTo(0, 0)
  const last = scroller.locator('[data-message-index]').last()
  const trace = await trackRow(last)
  await deliver('upper.png', 700, 1000)
  await deliver('lower.png', 80, 60)
  expect(await scroller.evaluate(el => el.scrollHeight - el.clientHeight)).toBe(0)
  expect(await trace.evaluate(state => { cancelAnimationFrame(state.frame); return state.drift })).toBeLessThanOrEqual(1)
})

test('the visible picture in a multi-image message stays in place as an earlier picture loads', async ({ page }) => {
  const { scroller, deliver } = await openSlowConversation(page, 18, ['upper.png', 'lower.png'])
  const second = scroller.locator('[data-attachment-box="lower.png"]')
  await putAtTop(second, -12)
  const trace = await trackRow(second)
  await deliver('upper.png', 700, 1000)
  expect(await trace.evaluate(state => { cancelAnimationFrame(state.frame); return state.drift })).toBeLessThanOrEqual(1)
})

test('a wheel into a tall photo message keeps the visible picture steady as earlier pictures grow and shrink', async ({ page }) => {
  const { scroller, deliver } = await openSlowConversation(page, 18, ['upper.png', 'middle.png', 'panorama.png', 'reading.png', 'lower.png'])
  const photo = (label: string) => scroller.locator(`[data-attachment-box="${label}"]`)
  const height = (label: string) => photo(label).evaluate(el => el.getBoundingClientRect().height)
  const reading = photo('reading.png')
  const previousUpper = await height('upper.png')
  const previousPanorama = await height('panorama.png')
  await putAtTop(reading, 8)
  await scroller.hover()
  await page.mouse.wheel(0, 20)
  await expect.poll(() => reading.evaluate(el => el.getBoundingClientRect().top - el.closest('.shell-scrollbar')!.getBoundingClientRect().top), { intervals: [5] }).toBeCloseTo(-12, 0)

  const trace = await trackRow(reading)
  await deliver('upper.png', 670, 1200)
  await expect.poll(() => height('upper.png'), { intervals: [8] }).toBeGreaterThan(previousUpper)
  await deliver('panorama.png', 1200, 200)
  await expect.poll(() => height('panorama.png'), { intervals: [8] }).toBeLessThan(previousPanorama)
  // Keep sampling through the virtualizer's scroll-end debounce as well as both decodes.
  await page.waitForTimeout(225)
  expect(await trace.evaluate(state => { cancelAnimationFrame(state.frame); return state.drift })).toBeLessThanOrEqual(1)
})

test('a previously decoded image reserves its responsive box on reload before its bytes arrive', async ({ page }) => {
  const { scroller, deliver } = await openSlowConversation(page, 1)
  await deliver('upper.png', 1200, 600)
  await deliver('lower.png', 160, 72)
  const upper = scroller.getByTestId('attachment-image').filter({ has: page.locator('[alt="upper.png"]') })
  await expect.poll(() => upper.evaluate(el => Math.round(el.getBoundingClientRect().width))).toBe(420)
  // The routes remain held on reload. Only persistent dimensions are available to the new page.
  await page.setViewportSize({ width: 390, height: 780 })
  await page.reload({ waitUntil: 'domcontentloaded' })
  await expect(upper).toBeAttached()
  const firstSize = await upper.evaluate(el => {
    const { width, height } = el.getBoundingClientRect()
    return { width, height, naturalWidth: el.querySelector('img')!.naturalWidth }
  })
  expect(firstSize.naturalWidth).toBe(0)
  expect(firstSize.width).toBeGreaterThan(0)
  expect(firstSize.width).toBeLessThan(420)
  expect(Math.abs(firstSize.width / 2 - firstSize.height)).toBeLessThanOrEqual(1)
  await deliver('upper.png', 1200, 600)
  expect(Math.abs(await upper.evaluate(el => el.getBoundingClientRect().height) - firstSize.height)).toBeLessThanOrEqual(1)
})

test('a file object reserves its described size before download and remembers it before the next describe', async ({ page }) => {
  await page.addInitScript(() => Object.assign(window, {
    __mockObjectAnswers: {
      'harbor-sunset.png': { status: 503, reason: 'attachment-fetching', retryAfter: 1, contentOnly: !sessionStorage.getItem('hold-description') },
    },
  }))
  await page.route('https://upload.wikimedia.org/**', route => route.fulfill({
    contentType: 'image/svg+xml', body: '<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"/>',
  }))
  await page.goto(`/messagehub?entityId=${encodeURIComponent(peer)}`)
  const photo = page.locator('[data-attachment-box="harbor-sunset.png"]')
  await expect(photo).toHaveCSS('height', '280px')
  await expect(photo.locator('img')).toHaveCount(0)
  await page.evaluate(() => {
    delete (window as Window & { __mockObjectAnswers?: unknown }).__mockObjectAnswers
    sessionStorage.setItem('hold-description', '1')
  })
  await expect.poll(() => photo.locator('img').evaluate(img => (img as HTMLImageElement).naturalWidth)).toBe(1200)
  await expect(photo).toHaveCSS('height', '280px')

  await page.reload({ waitUntil: 'domcontentloaded' })
  await expect(photo).toHaveCSS('height', '280px')
  await expect(photo.locator('img')).toHaveCount(0)
})
