import { expect, test, type Page } from '@playwright/test'

/** BuckyOS links in a message get a card under the text (site-group-trip-story-todo T1): what the link is, its title
 * and its Zone. A card of this Zone opens where the Desktop opens it; any other opens in a new tab. */

declare global {
  interface Window {
    __messageHubMock: import('../../../src/app/messagehub/mock/store').MessageHubMockStore
  }
}

const SELF = 'did:buckyos:user:self'
const OWN = { viewerDid: SELF, ownerDid: SELF, mode: 'self' as const }
const BOB = 'did:buckyos:person:bob'
const TOKEN = 'Qm9iLXNoYXJlLXRva2VuLWZvci10ZXN0cy0xMjM0NTY3OA'
const WORKSPACE = 'https://aiws-2612a0b3.alice.example/kyoto-trip'
const SHARE = `https://share.bob.example/s/${TOKEN}`
const INVITE = 'https://alice.example/sso/share/inv-AbC_d-1234567890abcdefghijkl'

type Content = { format: string; content: string }

async function receive(page: Page, id: string, content: Content) {
  await page.evaluate(({ context, peer, id, content }) => {
    const mock = window.__messageHubMock
    mock.injectMessage(context.ownerDid, mock.defaultSession(context, peer)!.id, { from: peer, to: [context.ownerDid], kind: 'chat', created_at_ms: Date.now(), ui_message_id: id, ui_sender_name: 'Bob', content } as never)
  }, { context: OWN, peer: BOB, id, content })
}

const history = (page: Page) => page.getByTestId('conversation-history')

async function openBob(page: Page) {
  await page.goto(`/messagehub?entityId=${encodeURIComponent(BOB)}`)
  await expect(history(page)).toBeVisible()
}

test('a card for each BuckyOS link under the text: kind, title and Zone; other links stay plain', async ({ page }) => {
  await openBob(page)
  // A link in code is not one: it would be the first card.
  await receive(page, 'msg-cards', { format: 'text/markdown', content: `\`\`\`\n${WORKSPACE}/in-code\n\`\`\`\n\nTrip plan: [**京都**四日游](${WORKSPACE}), photos ${SHARE} and join ${INVITE}. Weather https://example.com/kyoto` })
  const bubble = history(page).getByTestId('message-bubble').filter({ hasText: 'Trip plan' })
  const cards = bubble.getByTestId('link-card')
  await expect(cards).toHaveCount(3)

  await expect(cards.nth(0)).toHaveAttribute('data-kind', 'workspace')
  await expect(cards.nth(0)).toHaveAttribute('href', WORKSPACE)
  await expect(cards.nth(0)).toHaveAttribute('data-target', 'tab')
  await expect(cards.nth(0).getByTestId('link-card-title')).toHaveText('京都四日游')
  await expect(cards.nth(0).getByTestId('link-card-meta')).toHaveText('AI Workspace · alice.example')
  await expect(cards.nth(1)).toHaveAttribute('data-kind', 'file_share')
  await expect(cards.nth(1).getByTestId('link-card-title')).toHaveText('Shared files')
  await expect(cards.nth(1).getByTestId('link-card-meta')).toHaveText('bob.example')
  await expect(cards.nth(2)).toHaveAttribute('data-kind', 'share_invite')
  await expect(cards.nth(2).getByTestId('link-card-title')).toHaveText('Invitation')
  await expect(cards.nth(2).getByTestId('link-card-meta')).toHaveText('alice.example')

  // The text keeps all its links; the cards come under it.
  await expect(bubble.locator('.mh-markdown').getByRole('link')).toHaveCount(4)
  const text = (await bubble.locator('.mh-markdown').boundingBox())!
  const first = (await cards.first().boundingBox())!
  expect(first.y).toBeGreaterThanOrEqual(text.y + text.height)
  await bubble.screenshot({ path: test.info().outputPath('link-cards-peer.png') })
})

test('plain text: the address written out is no title, each address once, at most three cards', async ({ page }) => {
  await openBob(page)
  const other = 'https://aiws-2612zzzz.alice.example/'
  await receive(page, 'msg-plain', { format: 'text/plain', content: `see ${WORKSPACE} and again ${WORKSPACE}, ${SHARE} ${INVITE} ${other}` })
  const bubble = history(page).getByTestId('message-bubble').filter({ hasText: 'and again' })
  const cards = bubble.getByTestId('link-card')
  await expect(cards).toHaveCount(3)
  await expect(cards.nth(0).getByTestId('link-card-title')).toHaveText('kyoto-trip')
  await expect(cards.nth(1)).toHaveAttribute('data-kind', 'file_share')
  await expect(cards.nth(2)).toHaveAttribute('data-kind', 'share_invite')
  await expect(bubble.locator('p').getByRole('link')).toHaveCount(5)
})

test('a card of another Zone opens in a new tab and not the bubble actions', async ({ page, context }) => {
  await context.route('https://aiws-2612a0b3.alice.example/**', route => route.fulfill({ contentType: 'text/html', body: '<title>workspace</title>' }))
  await openBob(page)
  await receive(page, 'msg-open', { format: 'text/markdown', content: `[Kyoto](${WORKSPACE})` })
  const bubble = history(page).getByTestId('message-bubble').filter({ hasText: 'Kyoto' })
  const opened = context.waitForEvent('page')
  await bubble.getByTestId('link-card').click()
  await expect.poll(async () => (await opened).url()).toBe(WORKSPACE)
  await expect(bubble).not.toHaveAttribute('data-actions-open', 'true')
  await expect(page).toHaveURL(/\/messagehub/)
})

test('own messages carry the card in the self bubble', async ({ page }) => {
  await openBob(page)
  const composer = page.getByTestId('message-composer').locator('textarea')
  await composer.fill(`mine ${INVITE}`)
  await composer.press('Enter')
  const bubble = history(page).getByTestId('message-bubble').filter({ hasText: 'mine https' })
  await expect(bubble.getByTestId('link-card')).toHaveAttribute('data-kind', 'share_invite')
  await bubble.screenshot({ path: test.info().outputPath('link-cards-self.png') })
})

test('in the Desktop a card of this Zone opens the App in a window here', async ({ page, context }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto(`/?scenario=normal&open-app=messagehub&path=${encodeURIComponent(`/?entityId=${encodeURIComponent(BOB)}`)}`)
  const hub = page.getByTestId('window-messagehub')
  await expect(hub.getByTestId('conversation-history')).toBeVisible({ timeout: 15_000 })
  const origin = new URL(page.url()).origin
  await receive(page, 'msg-here', { format: 'text/plain', content: `my browser ${origin}/?agent_browser=codeassistant&mode=home` })
  const card = hub.getByTestId('message-bubble').filter({ hasText: 'my browser' }).getByTestId('link-card')
  await expect(card).toHaveAttribute('data-kind', 'agent_browser')
  await expect(card).toHaveAttribute('data-target', 'desktop')
  await expect(card.getByTestId('link-card-title')).toHaveText('Agent Browser')
  await expect(card.getByTestId('link-card-meta')).toHaveText(new URL(origin).hostname)

  let tabs = 0
  context.on('page', () => { tabs++ })
  await card.click()
  await expect(page.getByTestId('window-agent-browser')).toBeVisible()
  expect(tabs).toBe(0)
})
