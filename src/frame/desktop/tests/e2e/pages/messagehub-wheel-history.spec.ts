import { expect, test, type Locator, type Page } from '@playwright/test'
import type { MessageObject } from '../../../src/components/conversation/model/msgobj'

/** Drive the real session reader through the pane. The normal mock store has no older pages. */
async function openHistory(page: Page, loaded: number, older = 0, suffix = '') {
  await page.goto('/messagehub?entityId=did%3Abuckyos%3Aperson%3Abob')
  const history = page.getByTestId('conversation-history')
  await expect(history).toBeVisible()
  const paging = await page.evaluateHandle(async ({ loaded, older, suffix }) => {
    const { SessionApiReader, upsertMessages, emptyHistory } = await import('/src/app/messagehub/api/' + 'reader.ts') as typeof import('../../../src/app/messagehub/api/reader')
    const store = window.__messageHubMock
    const messages = Array.from({ length: loaded + older }, (_, i): MessageObject => ({
      ...(older > 0 && i > older && i < older + loaded - 1 ? { relates_to: { rel: 'edit', target: 'wheel-' + older } } : {}),
      kind: 'chat', from: 'did:buckyos:person:bob', to: ['did:buckyos:user:self'], created_at_ms: 1_700_000_000_000 + i,
      ui_message_id: 'wheel-' + i, content: { format: 'text/plain', content: 'History message ' + i + suffix },
    }))
    let history = upsertMessages(emptyHistory, messages.slice(older), { loaded: true, hasOlder: older > 0 })
    let reader = new SessionApiReader('wheel-history', history)
    let requests = 0
    let release: (() => void) | undefined
    store.reader = () => reader
    store.hasOlder = () => history.hasOlder
    store.loadOlder = async () => {
      requests++
      await new Promise<void>(resolve => { release = resolve })
      history = upsertMessages(history, messages.slice(0, older), { hasOlder: false })
      reader = new SessionApiReader('wheel-history', history)
      store.configure({ sync: 'online' })
      return true
    }
    store.configure({ sync: 'online' })
    return {
      requests: () => requests,
      holdWindow() {
        const read = reader.readRange.bind(reader)
        const gate = new Promise<void>(resolve => { release = resolve })
        reader.readRange = async (...args) => { await gate; return read(...args) }
      },
      release: () => release?.(),
    }
  }, { loaded, older, suffix })
  await expect(history).toHaveAttribute('data-raw-count', String(older ? 2 : loaded))
  const scroller = history.locator('.shell-scrollbar')
  await expect(scroller.getByText('History message ' + (loaded + older - 1) + suffix, { exact: true })).toBeVisible()
  await scroller.hover()
  // Follow the actual message at the middle of the screen. Preserving scrollTop across
  // two different virtual windows does not necessarily keep the same content in view.
  const trace = await scroller.evaluateHandle(el => {
    const samples: number[] = []
    const sample = () => {
      const middle = el.getBoundingClientRect().top + el.clientHeight / 2
      for (const row of el.querySelectorAll<HTMLElement>('[data-message-index]')) {
        const rect = row.getBoundingClientRect()
        if (rect.top > middle) break
        if (rect.bottom > middle) {
          const match = /wheel-(\d+)$/.exec(row.dataset.messageKey!)
          if (match) {
            const position = Number(match[1]) + (middle - rect.top) / rect.height
            if (samples.at(-1) !== position) samples.push(position)
          }
          break
        }
      }
    }
    const state = { samples, frame: 0 }
    const tick = () => { sample(); state.frame = requestAnimationFrame(tick) }
    tick()
    return state
  })
  return { history, scroller, paging, trace }
}

test('a wheel seek into an unmounted range keeps the reading position through placeholder measurement', async ({ page, browserName }) => {
  test.skip(browserName !== 'chromium', 'Firefox limits a single wheel packet to a page')
  // These messages are longer than the short-text estimate but still render on a single line.
  const suffix = ' from a conversation earlier in the day.'
  const { scroller, paging, trace } = await openHistory(page, 512, 0, suffix)
  await trace.evaluate(t => cancelAnimationFrame(t.frame))
  await paging.evaluate(p => p.holdWindow())
  const top = await scroller.evaluateHandle(el => {
    const frames: { id: number; offset: number; height: number; measured: boolean }[] = []
    const state = { frames, frame: 0 }
    const tick = () => {
      const edge = el.getBoundingClientRect().top
      const rows = Array.from(el.querySelectorAll<HTMLElement>('[data-message-key]'))
      const first = rows.find(row => row.getBoundingClientRect().bottom > edge)
      const rect = first?.getBoundingClientRect()
      if (first && rect && rect.top <= edge) {
        const id = Number(first.dataset.messageKey?.split('wheel-')[1])
        frames.push({ id, offset: rect.top - edge, height: rect.height, measured: first.hasAttribute('data-message-index') })
      } else if (frames.some(f => !f.measured)) {
        frames.push({ id: -1, offset: Infinity, height: 0, measured: false })
      }
      state.frame = requestAnimationFrame(tick)
    }
    tick()
    return state
  })
  const firstMounted = await scroller.locator('[data-message-index]').first().getAttribute('data-message-index')
  await page.mouse.wheel(0, -11000)
  await expect.poll(() => top.evaluate(t => t.frames.some(f => !f.measured))).toBe(true)
  const destination = await top.evaluate(t => t.frames.find(f => !f.measured)!)
  expect(destination.id).toBeLessThan(Number(firstMounted))
  expect(destination.height).toBe(180)

  await paging.evaluate(p => p.release())
  const message = scroller.locator(`[data-message-key="message:wheel-${destination.id}"][data-message-index]`)
  await expect(message).toContainText('History message ' + destination.id + suffix)
  const frames = await top.evaluate(async t => {
    // Cover both the first materialized paint and the end of the wheel gesture.
    await new Promise(resolve => setTimeout(resolve, 300))
    cancelAnimationFrame(t.frame)
    return t.frames.slice(t.frames.findIndex(f => !f.measured))
  })
  const last = frames.at(-1)!
  expect(last.measured).toBe(true)
  expect(last.height).toBeLessThan(destination.height)
  // Shrinking the destination may expose the next row. Check the key and its
  // visible offset against the same reading position on every painted frame.
  for (const frame of frames) {
    expect(frame.height, 'a message covers the top edge throughout the handoff').toBeGreaterThan(0)
    const exposedRows = Math.floor(-destination.offset / frame.height)
    expect(frame.id).toBe(destination.id + exposedRows)
    expect(Math.abs(frame.offset - (destination.offset + exposedRows * frame.height))).toBeLessThanOrEqual(1)
  }
})

test('a wheel can request older messages when a page of edits fits on screen', async ({ page }) => {
  // Of the newest 64 records, 62 are edits folded into the first message.
  const { history, scroller, paging, trace } = await openHistory(page, 64, 64)
  expect(await scroller.evaluate(el => el.scrollHeight - el.clientHeight)).toBe(0)
  for (let i = 0; i < 3; i++) await page.mouse.wheel(0, -160)
  await expect.poll(() => paging.evaluate(p => p.requests())).toBe(1)
  await paging.evaluate(p => p.release())
  await expect(history).toHaveAttribute('data-raw-count', '66')

  for (let i = 0; i < 6; i++) await page.mouse.wheel(0, -180)
  await expect.poll(() => trace.evaluate(t => t.samples.at(-1) ?? Infinity), { message: 'wheel reaches a message on the older page' }).toBeLessThan(60)
  await trace.evaluate(t => cancelAnimationFrame(t.frame))
})

async function turnWheel(page: Page, pixels: number, count: number) {
  for (let i = 0; i < count; i++) {
    await page.mouse.wheel(0, -pixels)
    // Separate the one-pixel nudges so the browser can't merge them into a larger input.
    if (pixels === 1) await page.evaluate(() => new Promise<void>(done => requestAnimationFrame(() => requestAnimationFrame(() => done()))))
  }
}

/** Firefox clamps large wheel deltas to a page. Measure native travel for this browser and viewport. */
async function nativeTravel(page: Page, scroller: Locator, pixels: number, count: number) {
  const control = await scroller.evaluateHandle(el => {
    const bounds = el.getBoundingClientRect()
    const control = document.createElement('div')
    Object.assign(control.style, {
      position: 'fixed', top: bounds.top + 'px', left: bounds.left + 'px',
      height: el.clientHeight + 'px', width: el.clientWidth + 'px', zIndex: '2147483647', overflowY: 'auto',
    })
    const content = document.createElement('div')
    content.style.height = '50000px'
    control.append(content)
    document.body.append(control)
    control.scrollTop = control.scrollHeight
    return control
  })
  await control.hover()
  await turnWheel(page, pixels, count)
  const distance = await control.evaluate(el => new Promise<number>(resolve => {
    let last = el.scrollTop
    let stillSince = performance.now()
    const check = (now: number) => {
      if (el.scrollTop !== last) { last = el.scrollTop; stillSince = now }
      if (now - stillSince < 100) requestAnimationFrame(check)
      else resolve(el.scrollHeight - el.clientHeight - last)
    }
    requestAnimationFrame(check)
  }))
  await control.evaluate(el => el.remove())
  await scroller.hover()
  expect(distance).toBeGreaterThan(0)
  return distance
}

for (const { title, pixels, count } of [
  { title: 'one-pixel wheel nudges release the bottom of a long conversation', pixels: 1, count: 24 },
  { title: 'continuous upward wheel packets do not jump back to later messages in a virtual history', pixels: 2200, count: 5 },
]) {
  test(title, async ({ page }) => {
    const { trace, scroller } = await openHistory(page, 512)
    await expect.poll(() => trace.evaluate(t => t.samples.at(-1))).toBeGreaterThan(500)
    const nativeDistance = await nativeTravel(page, scroller, pixels, count)
    const start = await trace.evaluate(t => t.samples.at(-1)!)
    const rowHeight = await scroller.locator('[data-message-index]').last().evaluate(row => row.getBoundingClientRect().height)

    if (pixels === 1) {
      const follow = page.getByRole('button', { name: 'Scroll to bottom' })
      await expect(follow).toBeHidden()
      await turnWheel(page, pixels, 1)
      await expect(follow).toBeVisible()
      await turnWheel(page, pixels, count - 1)
    } else {
      await turnWheel(page, pixels, count)
    }
    // Newly measured row heights can affect a large jump. Most of the requested travel must reach the reader.
    await expect.poll(() => trace.evaluate(t => t.samples.at(-1))).toBeLessThan(start - 0.75 * nativeDistance / rowHeight)
    const samples = await trace.evaluate(async t => {
      await new Promise<void>(done => requestAnimationFrame(() => requestAnimationFrame(() => done())))
      cancelAnimationFrame(t.frame)
      return t.samples
    })
    let earliest = Infinity, reversal = 0
    for (const position of samples) {
      earliest = Math.min(earliest, position)
      reversal = Math.max(reversal, position - earliest)
    }
    expect(reversal, 'visible message sequence ' + samples.map(n => n.toFixed(1)).join(', ')).toBeLessThan(1)
  })
}
