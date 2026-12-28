import { test, expect, type Frame, type Page } from '@playwright/test'
import type { ConversationEmbedReceipt, ConversationEmbedSend } from 'buckyos/app-frame'
import { routeAppHost, routeAppSdk } from '../fixtures/desktop'

// The fixture App is fulfilled by Playwright (no address) and frames the dev server on 127.0.0.1; Chrome's Local
// Network Access check would treat that as a public page reaching into the local network. In a Zone, the App host
// and the Zone root resolve to the same gateway.
test.use({ launchOptions: { args: ['--disable-features=LocalNetworkAccessChecks,PrivateNetworkAccessForNavigations,PrivateNetworkAccessRespectPreflightResults'] } })

const SYSTEM = 'http://127.0.0.1:4173'
const APP = 'http://chat-fixture.localhost:4173/'
const SOURCES = 'buckyos.conversation.mock.sources.v1'
const SELF = 'did:buckyos:user:self'
/** CodeAssistant asks a question there (mock seed). */
const ASKING = 'session-coder-ask'
/** CodeAssistant handles the message in front there (mock seed). */
const WORK = 'session-coder-work'

/**
 * E6 of notepads/conversation-ui-component-todo.md: a third-party App shows a conversation with the owner's Agent
 * inside its own page (`/embed/conversation`, `buckyos.conversation-embed`). The fixture is a plain page that speaks
 * the protocol on the wire, as any App would: it learns the state and the Turn, never the messages.
 */
const fixture = (target: unknown, early?: { requestId: string; text: string }) => `<!doctype html><title>Chat fixture</title>
<output id="state"></output><output id="created"></output><output id="early"></output><output id="session"></output><output id="turns"></output><output id="errors"></output>
<iframe id="embed" style="width:420px;height:640px;border:0"></iframe><script>
  const system = ${JSON.stringify(SYSTEM)}
  const nonce = crypto.randomUUID()
  const embed = document.querySelector('#embed')
  const post = (type, payload) => embed.contentWindow.postMessage({ protocol: 'buckyos.conversation-embed', version: 1, type, payload }, system)
  const out = (id, text) => { document.querySelector(id).textContent = text }
  const turns = [], errors = [], calls = new Map()
  window.request = (requestId, message) => new Promise(resolve => {
    const callId = crypto.randomUUID()
    calls.set(callId, resolve)
    post(message ? 'embed.request' : 'embed.query', { callId, requestId, ...message })
  })
  window.sendToAgent = (text, attachments) => post('embed.send', attachments ? { text, attachments } : { text })
  addEventListener('message', e => {
    const m = e.data
    if (e.source !== embed.contentWindow || e.origin !== system || m.protocol !== 'buckyos.conversation-embed') return
    if (m.type === 'embed.login_required' && m.payload.nonce === nonce) out('#state', 'login_required')
    if (m.type === 'embed.receipt') { calls.get(m.payload.callId)?.(m.payload); calls.delete(m.payload.callId) }
    if (m.type === 'embed.hello' && m.payload.nonce === nonce) {
      post('embed.init', { nonce, target: ${JSON.stringify(target)}, theme: 'light', locale: 'en', placeholder: 'Ask about this page' })
      const early = ${JSON.stringify(early)}
      if (early) window.request(early.requestId, { text: early.text }).then(r => out('#early', JSON.stringify(r)))
    }
    if (m.type === 'embed.state') { out('#state', m.payload.status); out('#created', String(m.payload.created ?? '')); out('#session', m.payload.sessionId ?? '') }
    if (m.type === 'embed.turn') { turns.push(m.payload.mode); out('#turns', turns.join(',')) }
    if (m.type === 'embed.error') { errors.push(m.payload.code); out('#errors', errors.join(',')) }
  })
  embed.src = system + '/embed/conversation#bce=' + nonce + '&po=' + encodeURIComponent(location.origin)
</script>`

async function openFixture(page: Page, target: unknown, sources: Record<string, string> = {}, early?: { requestId: string; text: string }) {
  await page.addInitScript(([key, value, origin]) => {
    if (location.origin === origin && !sessionStorage.getItem('seeded') && Object.keys(value).length) { localStorage.setItem(key, value); sessionStorage.setItem('seeded', '1') }
  }, [SOURCES, JSON.stringify(sources), SYSTEM] as const)
  await routeAppHost(page, APP, fixture(target, early))
  await page.goto(APP)
  return page.frameLocator('#embed')
}

const embedFrame = (page: Page) => page.frames().find((frame) => frame.url().startsWith(`${SYSTEM}/embed/conversation`))!

test('the first message of an App starts a conversation with the Agent that carries the App as its source', async ({ page }) => {
  const embed = await openFixture(page, { kind: 'agent' })
  await expect(page.locator('#state')).toHaveText('ready')
  await expect(page.locator('#session')).toHaveText('')
  const input = embed.getByRole('textbox', { name: 'Ask about this page' })
  await expect(input).toBeVisible()

  // The App says something in the user's name; a path it names goes as text.
  await page.evaluate(() => (window as unknown as { sendToAgent: (text: string, attachments?: unknown[]) => void }).sendToAgent('What is this page about?', [{ kind: 'cyfs-path', path: 'cyfs:///home/notes/plan.md' }]))
  await expect(page.locator('#session')).not.toHaveText('')
  const session = await page.locator('#session').textContent()
  await expect(embed.getByTestId('conversation-embed-session')).toHaveAttribute('data-session', session!)
  await expect(embed.locator('.mh-row', { hasText: 'What is this page about?' })).toContainText('cyfs:///home/notes/plan.md')
  expect(await embedFrame(page).evaluate((key) => JSON.parse(localStorage.getItem(key) ?? '{}'), SOURCES)).toEqual({ [`${SELF}\n${session}`]: 'chat-fixture' })

  // The user goes on typing in the same conversation.
  await embed.getByRole('textbox', { name: 'Ask about this page' }).fill('And the second part?')
  await embed.getByRole('button', { name: 'Send', exact: true }).click()
  await expect(embed.locator('.mh-row', { hasText: 'And the second part?' })).toBeVisible()
  await expect(page.locator('#turns')).toContainText('idle')
  await expect(page.locator('#errors')).toHaveText('')
})

function request(page: Page | Frame, requestId: string, message?: ConversationEmbedSend): Promise<ConversationEmbedReceipt> {
  return page.evaluate(({ requestId, message }) => (window as unknown as {
    request(id: string, message?: ConversationEmbedSend): Promise<ConversationEmbedReceipt>
  }).request(requestId, message), { requestId, message })
}

const game = { kind: 'agent', conversationKey: 'match-1', title: 'Match 1', memoryMode: 'no_read_write' }
const move = { requestId: 'move-1', text: 'Black at A1' }

test('the installed SDK queues a move before hello and queries it after a reload', async ({ page }) => {
  await routeAppSdk(page)
  await routeAppHost(page, APP, `<!doctype html>
    <output id="events"></output><output id="result"></output><iframe></iframe>
    <script type="module">
      import { ConversationEmbed } from '/sdk/app-frame.mjs'
      const frame = document.querySelector('iframe')
      const events = []
      const embed = new ConversationEmbed({
        systemOrigin: ${JSON.stringify(SYSTEM)},
        frame: () => frame,
        init: { target: ${JSON.stringify(game)}, theme: 'light', locale: 'en' },
        onReceipt: receipt => { events.push(receipt.status); document.querySelector('#events').textContent = events.join(',') },
      })
      const move = ${JSON.stringify(move)}
      const operation = sessionStorage.recover ? embed.getRequestStatus(move.requestId) : embed.sendWithReceipt(move)
      frame.src = embed.url
      const receipt = await operation
      sessionStorage.recover = 'true'
      document.querySelector('#result').textContent = JSON.stringify(receipt)
    </script>`)
  await page.goto(APP)
  await expect(page.locator('#events')).toHaveText('queued,accepted')
  const first = JSON.parse(await page.locator('#result').innerText()) as ConversationEmbedReceipt
  expect(first.messageId).toBeTruthy()
  await page.reload()
  await expect(page.locator('#events')).toHaveText('accepted')
  expect(JSON.parse(await page.locator('#result').innerText())).toEqual(first)
  await expect(page.frameLocator('iframe').locator('.mh-row', { hasText: move.text })).toHaveCount(1)
})

test('an anonymous system page reports login_required without acknowledging a request', async ({ page }) => {
  await page.addInitScript(origin => {
    if (location.origin === origin) localStorage.setItem('buckyos.mock.control-panel.v1', JSON.stringify({ session: { kind: 'anonymous' } }))
  }, SYSTEM)
  await page.route(SYSTEM + '/login?**', route => route.fulfill({ contentType: 'text/html', body: 'Login' }))
  await openFixture(page, game, {}, move)
  await expect(page.locator('#state')).toHaveText('login_required')
  await expect(page.locator('#early')).toHaveText('')
  await expect(page.frameLocator('#embed').locator('body')).toHaveText('Login')
})

test('object references take part in idempotency and a different app cannot recover a receipt', async ({ page }) => {
  await openFixture(page, game)
  await expect(page.locator('#created')).toHaveText('true')
  const attachment = (objectId: string) => ({ text: '', attachments: [{ kind: 'object-id' as const, objectId }] })
  const first = await request(page, 'attachment', attachment('file:abc'))
  expect(first.status).toBe('accepted')
  expect(await request(page, 'attachment', attachment('file:abc'))).toMatchObject({ messageId: first.messageId })
  expect(await request(page, 'attachment', attachment('file:def'))).toMatchObject({ status: 'failed', error: 'conflict' })
  const foreign = 'http://other-fixture.localhost:4173/'
  await routeAppHost(page, foreign, fixture({ kind: 'session', sessionId: first.sessionId }))
  await page.evaluate(src => {
    const frame = document.createElement('iframe')
    frame.src = src
    document.body.append(frame)
  }, foreign)
  await expect(page.frameLocator('iframe[src="' + foreign + '"]').locator('#state')).toHaveText('error')
  const other = page.frame({ url: foreign })!
  await expect(other.locator('#errors')).toHaveText('denied')
  const denied = await request(other, 'attachment')
  expect(denied).toMatchObject({ status: 'failed', error: 'denied' })
  expect(denied.messageId).toBeUndefined()
})

test('two tabs open the same game and submit the same move during the handshake only once', async ({ page }) => {
  const second = await page.context().newPage()
  await Promise.all([openFixture(page, game, {}, move), openFixture(second, game, {}, move)])
  for (const tab of [page, second]) await expect(tab.locator('#early')).toContainText('"status":"accepted"')
  const [a, b] = await Promise.all([page, second].map(async tab => JSON.parse(await tab.locator('#early').innerText()) as ConversationEmbedReceipt))
  expect(a.messageId).toBeTruthy()
  expect(a.sessionId).toBeTruthy()
  expect(b).toMatchObject({ requestId: move.requestId, messageId: a.messageId, sessionId: a.sessionId })
  expect(Object.keys(a).sort()).toEqual(['callId', 'messageId', 'requestId', 'sessionId', 'status'])
  expect((await Promise.all([page, second].map(tab => tab.locator('#created').textContent()))).sort()).toEqual(['false', 'true'])
  await page.close()
  expect(await request(second, move.requestId, { text: 'different' })).toMatchObject({ status: 'failed', error: 'conflict', retryable: false })
  expect(await request(second, 'move-2', { text: 'Black at C3' })).toMatchObject({ status: 'accepted' })
  expect(await request(second, move.requestId)).toMatchObject({ status: 'accepted', messageId: a.messageId })
  const messages = await embedFrame(second).evaluate(id => window.__messageHubMock.getSnapshot().messages[JSON.stringify([window.__messageHubMock.defaultContext().ownerDid, id])], a.sessionId)
  expect(messages.map(msg => msg.content.content)).toEqual([move.text, 'Black at C3'])
})

test('reopening by key preserves a renamed title, previous inputs and receipt after unrelated activity', async ({ page }) => {
  await openFixture(page, game)
  await expect(page.locator('#created')).toHaveText('true')
  const first = await request(page, move.requestId, { text: move.text })
  await embedFrame(page).evaluate(async id => {
    const store = window.__messageHubMock
    const context = store.defaultContext()
    if (store.title(context, store.sessions(context).find(s => s.id === id)!) !== 'Match 1') throw Error('initial title missing')
    await store.updatePreferences(context, id!, { title: 'My game' })
  }, first.sessionId)
  const next = await openFixture(page, { ...game, conversationKey: 'match-2', title: 'Match 2' })
  await expect(page.locator('#created')).toHaveText('true')
  expect(await page.locator('#session').textContent()).not.toBe(first.sessionId)
  await expect(next.locator('.mh-row', { hasText: move.text })).toHaveCount(0)
  expect(await request(page, move.requestId)).toMatchObject({ status: 'not_found' })
  const other = await request(page, move.requestId, { text: 'Black at B2' })
  expect(other.messageId).not.toBe(first.messageId)
  const previous = await openFixture(page, { ...game, title: 'Ignored' })
  await expect(page.locator('#created')).toHaveText('false')
  await expect(page.locator('#session')).toHaveText(first.sessionId!)
  await expect(previous.locator('.mh-row', { hasText: move.text })).toHaveCount(1)
  expect(await request(page, move.requestId)).toMatchObject({ messageId: first.messageId, status: 'accepted' })
  expect(await embedFrame(page).evaluate(id => {
    const store = window.__messageHubMock
    const context = store.defaultContext()
    return store.title(context, store.sessions(context).find(s => s.id === id)!)
  }, first.sessionId)).toBe('My game')
})

test('a reply lost after acceptance is recovered from another tab without another send', async ({ page }) => {
  await page.addInitScript(() => {
    window.addEventListener('message', event => {
      if (event.data?.type === 'embed.receipt') {
        event.stopImmediatePropagation()
        document.body.dataset.dropped = 'true'
      }
    }, true)
  })
  const embed = await openFixture(page, game, {}, move)
  await expect(page.locator('body')).toHaveAttribute('data-dropped', 'true')
  await expect(page.locator('#early')).toHaveText('')
  await expect(embed.locator('.mh-row', { hasText: move.text })).toHaveCount(1)
  const sessionId = await page.locator('#session').innerText()
  const other = await page.context().newPage()
  await page.close()
  const restored = await openFixture(other, { kind: 'session', sessionId })
  await expect(other.locator('#created')).toHaveText('false')
  const receipt = await request(other, move.requestId)
  expect(receipt).toMatchObject({ sessionId, status: 'accepted', requestId: move.requestId })
  expect(receipt.messageId).toBeTruthy()
  await expect(restored.locator('.mh-row', { hasText: move.text })).toHaveCount(1)
})

test('an unsuccessful send is safe to retry and a read never starts a session or replays the move', async ({ page }) => {
  const embed = await openFixture(page, { kind: 'agent' })
  await expect(page.locator('#state')).toHaveText('ready')
  expect(await request(page, move.requestId)).toMatchObject({ status: 'not_found' })
  await expect(page.locator('#session')).toHaveText('')
  await embedFrame(page).evaluate(() => window.__messageHubMock.configure({ failNext: 'unavailable' }))
  expect(await request(page, move.requestId, move)).toMatchObject({ status: 'unknown', error: 'unavailable', retryable: true })
  const first = await request(page, move.requestId, move)
  expect(first.status).toBe('accepted')
  await page.reload()
  await expect(page.locator('#session')).toHaveText(first.sessionId!)
  expect(await request(page, move.requestId)).toMatchObject({ status: 'accepted', messageId: first.messageId })
  expect(await request(page, move.requestId, move)).toMatchObject({ status: 'accepted', messageId: first.messageId })
  await expect(embed.locator('.mh-row', { hasText: move.text })).toHaveCount(1)
})

test('explicit new sessions are distinct, and incompatible, archived or deleted targets do not fall back', async ({ page }) => {
  await openFixture(page, { kind: 'agent', newSession: true })
  await expect(page.locator('#created')).toHaveText('true')
  const fresh = await page.locator('#session').textContent()
  await page.reload()
  await expect(page.locator('#created')).toHaveText('true')
  expect(await page.locator('#session').textContent()).not.toBe(fresh)
  await openFixture(page, { ...game, newSession: true })
  await expect(page.locator('#errors')).toHaveText('invalid_params')
  await openFixture(page, game)
  await expect(page.locator('#created')).toHaveText('true')
  const id = await page.locator('#session').innerText()
  const other = await page.context().newPage()
  await openFixture(other, { ...game, memoryMode: 'normal' })
  await expect(other.locator('#errors')).toHaveText('memory_mode_conflict')
  const manage = (action: 'archive' | 'delete') => embedFrame(page).evaluate(({ id, action }) => {
    const store = window.__messageHubMock
    return store.manage(store.defaultContext(), id, action)
  }, { id, action })
  await manage('archive')
  await openFixture(other, game)
  await expect(other.locator('#errors')).toHaveText('archived')
  await manage('delete')
  await other.reload()
  await expect(other.locator('#errors')).toHaveText('deleted')
  expect(await request(other, move.requestId, move)).toMatchObject({ status: 'failed', error: 'deleted' })
})

test('an open question of the Agent is answered in the embedded conversation', async ({ page }) => {
  const embed = await openFixture(page, { kind: 'session', sessionId: ASKING }, { [`${SELF}\n${ASKING}`]: 'chat-fixture' })
  await expect(page.locator('#session')).toHaveText(ASKING)
  const answer = embed.getByTestId('composer-answer')
  await expect(answer).toBeVisible()
  await expect(page.locator('#turns')).toHaveText(/answer$/)
  await answer.getByTestId('answer-option').first().click()
  await expect(embed.getByTestId('composer-answer')).toHaveCount(0)
  await expect(page.locator('#turns')).not.toHaveText(/answer$/)
})

test('the Turn in front is stopped from the embedded conversation, and the App hears that it stopped', async ({ page }) => {
  const embed = await openFixture(page, { kind: 'session', sessionId: WORK }, { [`${SELF}\n${WORK}`]: 'chat-fixture' })
  const blocked = embed.getByTestId('composer-blocked')
  await expect(blocked).toHaveAttribute('data-mode', 'running')
  await expect(page.locator('#turns')).toHaveText(/running$/)
  await blocked.getByTestId('turn-stop').click()
  await expect(embed.getByTestId('composer-blocked')).toHaveCount(0)
  await expect(page.locator('#turns')).toHaveText(/idle$/)
})

test('an App may only open the conversations it started, and a malformed target is refused', async ({ page }) => {
  await openFixture(page, { kind: 'session', sessionId: ASKING })
  await expect(page.locator('#errors')).toHaveText('denied')
  await expect(page.locator('#state')).toHaveText('error')

  const other = await page.context().newPage()
  await openFixture(other, { kind: 'url', href: 'https://example.com' })
  await expect(other.locator('#errors')).toHaveText('invalid_params')
  await other.close()
})

/** Opens a conversation in the fixture, whose iframe does not delegate `clipboard-write`, and points at a message. */
async function pointAtMessage(page: Page) {
  // The browser's own permission is there: only the missing delegation refuses the write (#865).
  await page.context().grantPermissions(['clipboard-write'])
  const embed = await openFixture(page, { kind: 'session', sessionId: ASKING }, { [`${SELF}\n${ASKING}`]: 'chat-fixture' })
  await expect(page.locator('#session')).toHaveText(ASKING)
  const bubble = embed.getByTestId('message-bubble').filter({ has: embed.getByTestId('message-copy') }).last()
  await bubble.hover()
  return { embed, bubble, copy: bubble.getByTestId('message-hover-bar').getByTestId('message-copy') }
}

test('a message is copied in a frame the App did not delegate the clipboard to', async ({ page }) => {
  const { embed, bubble, copy } = await pointAtMessage(page)
  await page.evaluate(() => { const area = document.createElement('textarea'); area.id = 'paste'; document.body.append(area) })
  await copy.click()
  await expect(copy).toHaveAttribute('data-copied', 'true')
  await expect(embed.getByRole('alert')).toHaveCount(0)
  expect(await embedFrame(page).evaluate(() => navigator.clipboard.writeText('refused').then(() => '', (error: DOMException) => error.name))).toBe('NotAllowedError')

  await page.locator('#paste').click()
  await page.keyboard.press('ControlOrMeta+V')
  const pasted = await page.locator('#paste').inputValue()
  expect(pasted.trim()).not.toBe('')
  const words = (text: string) => text.replace(/[\s*`#>-]+/g, '')
  expect(words((await bubble.textContent())!)).toContain(words(pasted).slice(0, 20))
})

test('a refused copy says so, not that the group service refused', async ({ page }) => {
  const { embed, copy } = await pointAtMessage(page)
  await embedFrame(page).evaluate(() => { document.execCommand = () => false })
  await copy.click()
  await expect(embed.getByRole('alert')).toHaveText('Could not copy. Select the text and copy it by hand.')
  await expect(copy).not.toHaveAttribute('data-copied')
  await expect(embed.getByText('group service')).toHaveCount(0)
})

test.describe('phone', () => {
  test.use({ viewport: { width: 360, height: 640 }, isMobile: true, hasTouch: true })

  test('the embedded conversation fits a 360px wide frame', async ({ page }) => {
    await routeAppHost(page, APP, fixture({ kind: 'agent' }).replace('width:420px;height:640px', 'width:100%;height:600px'))
    await page.goto(APP)
    const embed = page.frameLocator('#embed')
    const input = embed.getByRole('textbox', { name: 'Ask about this page' })
    await expect(input).toBeVisible()
    const frame = embedFrame(page)
    expect(await frame.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
    const box = (await input.boundingBox())!
    const frameBox = (await page.locator('#embed').boundingBox())!
    expect(box.y + box.height).toBeLessThanOrEqual(frameBox.y + frameBox.height)
  })
})
