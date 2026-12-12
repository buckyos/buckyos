import { expect, test, type Page } from '@playwright/test'
import { closeSessionList, openNewSession, openSessionDetails } from '../fixtures/messagehub'

/**
 * Group sender pictures and profiles, the conversation header (search and the
 * ⋮ session menu), the list's "New chat" and the session list's "New Session".
 * On a phone the host's title row has the peer's name and the menu.
 */

declare global {
  interface Window { __messageHubMock: import('../../../src/app/messagehub/mock/store').MessageHubMockStore }
}

const SELF = 'did:buckyos:user:self'
const OWN = { viewerDid: SELF, ownerDid: SELF, mode: 'self' as const }
const CODER = 'did:buckyos:agent:codeassistant'
const ALICE = 'did:buckyos:person:alice'
const BOB = 'did:buckyos:person:bob'
const TEAM = 'did:buckyos:group:product-team'
const TEAM_SESSION = 'session-team-1'

async function openHub(page: Page, entityId: string) {
  await page.route('https://upload.wikimedia.org/**', route => route.fulfill({ contentType: 'image/svg+xml', body: '<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600"/>' }))
  await page.goto(`/messagehub?entityId=${encodeURIComponent(entityId)}`)
  await expect(page.getByRole('button', { name: 'Sessions', exact: true }).or(page.getByTestId('mobile-header-list'))).toBeVisible()
}

/** The conversation's ⋮ menu: its own on the desktop, the title row's on a phone. */
async function openSessionMenu(page: Page, phone: boolean) {
  await page.getByTestId(phone ? 'mobile-header-more' : 'session-menu').click()
  const menu = page.getByRole('menu', { name: phone ? 'App menu' : 'Session menu' })
  await expect(menu).toBeVisible()
  return menu
}

const row = (page: Page, text: string) => page.locator('.mh-row', { hasText: text })

test('a group conversation shows each sender\'s picture at the bottom of their run; a direct one shows none', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await openHub(page, TEAM)
  const history = page.getByTestId('conversation-history')
  await expect(row(page, 'Sprint review at 3pm today').getByTestId('message-avatar')).toHaveAttribute('data-did', BOB)
  await expect(row(page, 'Shared the updated design tokens').getByTestId('message-avatar')).toHaveAttribute('data-did', 'did:buckyos:person:carol')
  // The viewer's own bubbles stay on the right without a picture.
  await expect(row(page, 'review the onboarding flow after lunch').getByTestId('message-avatar-slot')).toHaveCount(0)
  // The picture sits left of the bubble, its bottom level with the bubble's square corner; the bubble keeps its width limit.
  const avatar = await row(page, 'Sprint review at 3pm today').getByTestId('message-avatar').boundingBox()
  const bubble = await row(page, 'Sprint review at 3pm today').getByTestId('message-bubble').boundingBox()
  expect(avatar!.x + avatar!.width).toBeLessThanOrEqual(bubble!.x)
  expect(Math.round(avatar!.width)).toBe(32)
  expect(Math.abs((avatar!.y + avatar!.height) - (bubble!.y + bubble!.height))).toBeLessThanOrEqual(1)

  // More messages of the same sender continue the run: the picture moves to the last one, the earlier slots stay empty and the bubbles aligned.
  for (const text of ['One more thing: bring the demo laptop.', 'And the spare charger.']) {
    await page.evaluate(({ session, bob, team, text }) => window.__messageHubMock.simulateIncoming(session, { from: bob, to: [team], kind: 'group_msg', ui_sender_name: 'Bob', content: { content: text } }), { session: TEAM_SESSION, bob: BOB, team: TEAM, text })
  }
  const started = row(page, 'bring the demo laptop'), ended = row(page, 'And the spare charger')
  await expect(ended.getByTestId('message-avatar')).toHaveAttribute('data-did', BOB)
  await expect(started.getByTestId('message-avatar-slot')).toHaveCount(1)
  await expect(started.getByTestId('message-avatar')).toHaveCount(0)
  expect(Math.round((await ended.getByTestId('message-bubble').boundingBox())!.x)).toBe(Math.round((await started.getByTestId('message-bubble').boundingBox())!.x))
  const endedAvatar = (await ended.getByTestId('message-avatar').boundingBox())!, endedBubble = (await ended.getByTestId('message-bubble').boundingBox())!
  expect(Math.abs((endedAvatar.y + endedAvatar.height) - (endedBubble.y + endedBubble.height))).toBeLessThanOrEqual(1)
  await page.screenshot({ path: 'test-results/messagehub-group-avatars.png' })

  await openHub(page, ALICE)
  await expect(history.getByTestId('message-bubble').first()).toBeVisible()
  await expect(history.getByTestId('message-avatar-slot')).toHaveCount(0)
})

test('desktop: a sender\'s picture opens the entity info dialog, whose Send message opens the conversation with them', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await openHub(page, TEAM)
  const avatar = row(page, 'Sprint review at 3pm today').getByTestId('message-avatar')
  await expect(avatar).toHaveAccessibleName('Profile of Bob')
  await avatar.click()
  const dialog = page.getByRole('dialog', { name: 'Profile' })
  const info = dialog.getByTestId('entity-info')
  await expect(info).toHaveAttribute('data-did', BOB)
  await expect(info).toContainText('Bob Zhang')
  await expect(info).toContainText(BOB)
  await expect(info.getByTestId('entity-info-relationship')).toBeVisible()
  await page.screenshot({ path: 'test-results/messagehub-profile-dialog.png' })
  await page.keyboard.press('Escape')
  await dialog.getByRole('button', { name: 'Close dialog' }).click()
  await expect(dialog).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Entity details: Product Team' })).toBeVisible()

  await avatar.click()
  await dialog.getByTestId('entity-info-message').click()
  await expect(dialog).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Entity details: Bob Zhang' })).toBeVisible()
  await expect(page.locator('textarea')).toBeVisible()
})

test('phone: a sender\'s picture opens their profile as a details page', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 780 })
  await openHub(page, TEAM)
  await row(page, 'Sprint review at 3pm today').getByTestId('message-avatar').click()
  const profile = page.getByTestId('profile-details')
  await expect(profile).toBeVisible()
  await expect(page.getByRole('dialog')).toHaveCount(0)
  await expect(profile.getByTestId('entity-info')).toHaveAttribute('data-did', BOB)
  const box = await profile.boundingBox()
  expect(Math.round(box!.width)).toBe(390)
  await page.screenshot({ path: 'test-results/messagehub-profile-phone.png' })
  // The page sits below the title row; the title row's Back closes it.
  const titleRow = (await page.getByTestId('mobile-app-header').boundingBox())!
  expect(box!.y).toBeGreaterThanOrEqual(titleRow.y + titleRow.height - 1)
  await page.getByTestId('mobile-header-back').click()
  await expect(profile).toHaveCount(0)
  await expect(page.getByTestId('mobile-header-title')).toHaveText('Product Team')

  await row(page, 'Sprint review at 3pm today').getByTestId('message-avatar').click()
  await profile.getByTestId('entity-info-message').click()
  await expect(profile).toHaveCount(0)
  await expect(page.getByTestId('mobile-header-title')).toHaveText('Bob Zhang')
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
})

for (const width of [1280, 390]) {
  test(`the header has search and a ⋮ menu instead of New Session; the menu edits, mutes and clears at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 860 })
    await openHub(page, ALICE)
    const sessionId = await page.evaluate(({ context, alice }) => window.__messageHubMock.defaultSession(context, alice)!.id, { context: OWN, alice: ALICE })
    const phone = width < 769
    if (!phone) {
      const identity = page.getByTestId('conversation-identity')
      const [avatar, name, title] = await Promise.all([
        identity.getByTestId('hub-avatar').filter({ visible: true }).boundingBox(),
        identity.getByText('Alice Chen', { exact: true }).filter({ visible: true }).boundingBox(),
        identity.getByText('Direct Message', { exact: true }).filter({ visible: true }).boundingBox(),
      ])
      expect(Math.abs(name!.x - title!.x)).toBeLessThanOrEqual(1)
      expect(title!.y).toBeGreaterThanOrEqual(name!.y + name!.height - 1)
      expect(avatar!.x + avatar!.width).toBeLessThan(name!.x)
      expect(avatar!.y).toBeLessThanOrEqual(name!.y + 2)
      expect(avatar!.y + avatar!.height).toBeGreaterThanOrEqual(title!.y + title!.height - 2)
    }
    await expect(page.getByRole('button', { name: 'New Session', exact: true })).toHaveCount(0)
    // A phone's search is the title row's (in its capsule, beside the menu).
    await expect(phone ? page.getByTestId('mobile-header-capsule').getByTestId('mobile-header-search-button') : page.getByRole('button', { name: 'Search messages', exact: true })).toBeVisible()
    const item = (name: string) => page.getByRole('menuitem', { name, exact: true })

    const menu = await openSessionMenu(page, phone)
    await expect(menu.getByRole('menuitem')).toHaveText([...(phone ? ['Entity details'] : []), 'Edit info', 'Mute', 'Clear history'])
    await page.screenshot({ path: `test-results/messagehub-session-menu-${width}.png` })
    await page.keyboard.press('Escape')
    await expect(menu).toHaveCount(0)
    if (!phone) await expect(page.getByRole('button', { name: 'Session menu', exact: true })).toBeFocused()

    if (phone) {
      await (await openSessionMenu(page, true)).getByRole('menuitem', { name: 'Edit info' }).click()
      const details = page.getByTestId('session-details')
      await expect(details.getByLabel('Personal display title')).toBeVisible()
      await page.getByTestId('mobile-header-back').click()
      await expect(details).toHaveCount(0)
    } else {
      const details = await openSessionDetails(page)
      await expect(details.getByLabel('Personal display title')).toBeVisible()
      await details.getByRole('button', { name: 'Close', exact: true }).click()
    }

    // Muted shows beside the name, or after the status in the title row's subtitle.
    const mutedMark = phone ? page.getByTestId('mobile-header-subtitle').filter({ hasText: /· Muted$/ }) : page.getByTestId('session-muted').filter({ visible: true })
    await openSessionMenu(page, phone)
    await item('Mute').click()
    await expect(mutedMark).toHaveCount(1)
    expect(await page.evaluate(({ context, id }) => window.__messageHubMock.preferences(context, id).muted, { context: OWN, id: sessionId })).toBe(true)
    await openSessionMenu(page, phone)
    await item('Unmute').click()
    await expect(mutedMark).toHaveCount(0)
    expect(await page.evaluate(({ context, id }) => window.__messageHubMock.preferences(context, id).muted, { context: OWN, id: sessionId })).toBe(false)

    const history = page.getByTestId('conversation-history')
    const before = Number(await history.getAttribute('data-raw-count'))
    expect(before).toBeGreaterThan(0)
    await openSessionMenu(page, phone)
    await item('Clear history').click()
    const confirm = page.getByRole('dialog', { name: 'Clear history' })
    await expect(confirm).toContainText('cannot be restored')
    await page.screenshot({ path: `test-results/messagehub-clear-history-${width}.png` })
    await confirm.getByRole('button', { name: 'Cancel' }).click()
    await expect(history).toHaveAttribute('data-raw-count', String(before))

    await openSessionMenu(page, phone)
    await item('Clear history').click()
    await confirm.getByRole('button', { name: 'Clear history', exact: true }).click()
    await expect(confirm).toHaveCount(0)
    await expect(history).toHaveAttribute('data-raw-count', '0')
    // The session and its entity stay; only the history is gone, and the entry has nothing left to clear.
    await expect(phone ? page.getByTestId('mobile-header-title') : page.getByRole('button', { name: 'Entity details: Alice Chen' }).getByText('Alice Chen', { exact: true })).toHaveText('Alice Chen')
    expect(await page.evaluate(({ context, id }) => window.__messageHubMock.sessions(context).some(session => session.id === id), { context: OWN, id: sessionId })).toBe(true)
    await openSessionMenu(page, phone)
    // The title row's menu leaves out what cannot be done.
    if (phone) await expect(item('Clear history')).toHaveCount(0)
    else await expect(page.getByTestId('session-menu-clear-history')).toBeDisabled()
    await page.keyboard.press('Escape')

    await page.locator('textarea').fill('A fresh start')
    await page.locator('textarea').press('Enter')
    await expect(history).toHaveAttribute('data-raw-count', '1')
    await expect(history.getByTestId('delivery-status')).toHaveAttribute('data-status', 'sent')
    await page.reload()
    await expect(page.getByRole('button', { name: 'Sessions', exact: true }).or(page.getByTestId('mobile-header-list'))).toBeVisible()
    await expect(history).toHaveAttribute('data-raw-count', '1')
    await expect(history.getByText('A fresh start', { exact: true })).toBeVisible()
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
  })
}

test('an observer sees the menu but cannot mute or clear; a notification session has no search and no clear', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 860 })
  await openHub(page, CODER)
  await page.goto(`/messagehub?entityId=${encodeURIComponent(ALICE)}&ownerDid=${encodeURIComponent(CODER)}&mode=observe`)
  await expect(page.getByTestId('owner-banner')).toContainText('Read only')
  await page.getByTestId('session-menu').click()
  await expect(page.getByRole('menu', { name: 'Session menu' }).getByRole('menuitem')).toHaveText(['Edit info'])
  await page.keyboard.press('Escape')

  await page.goto('/messagehub')
  await page.getByRole('button', { name: /^System notifications/ }).click()
  await expect(page.getByTestId('notify-filter')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Search messages', exact: true })).toHaveCount(0)
  await page.getByTestId('session-menu').click()
  await expect(page.getByRole('menu', { name: 'Session menu' }).getByRole('menuitem')).toHaveText(['Edit info', 'Mute'])
})

for (const width of [1280]) {
  test(`search steps through the matches of the session from the newest and locates each at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 860 })
    await openHub(page, TEAM)
    await page.getByRole('button', { name: 'Search messages', exact: true }).click()
    const bar = page.getByTestId('conversation-search')
    const input = bar.getByRole('searchbox', { name: 'Search in this session' })
    await expect(input).toBeFocused()
    // The header gives way to the search bar.
    await expect(page.getByRole('button', { name: 'Session menu', exact: true })).toHaveCount(0)
    await expect(bar.getByTestId('conversation-search-older')).toBeDisabled()

    await input.fill('ONBOARDING')
    await expect(bar.getByTestId('conversation-search-status')).toHaveText('1 of 2')
    await expect(page.locator('.mh-row[data-highlight="true"]')).toContainText('review the onboarding flow after lunch')
    await expect(bar.getByTestId('conversation-search-newer')).toBeDisabled()
    await page.screenshot({ path: `test-results/messagehub-search-${width}.png` })

    await input.press('Enter')
    await expect(bar.getByTestId('conversation-search-status')).toHaveText('2 of 2')
    await expect(page.locator('.mh-row[data-highlight="true"]')).toContainText('pushed the new onboarding flow to staging')
    await expect(row(page, 'pushed the new onboarding flow to staging')).toBeInViewport()
    await expect(bar.getByTestId('conversation-search-older')).toBeDisabled()

    await bar.getByTestId('conversation-search-newer').click()
    await expect(bar.getByTestId('conversation-search-status')).toHaveText('1 of 2')
    await input.press('Enter')
    await input.press('Shift+Enter')
    await expect(bar.getByTestId('conversation-search-status')).toHaveText('1 of 2')

    await input.fill('onboarding staging')
    await expect(bar.getByTestId('conversation-search-status')).toHaveText('1 of 1')
    await input.fill('no such words')
    await expect(bar.getByTestId('conversation-search-status')).toHaveText('No results')
    await expect(bar.getByTestId('conversation-search-older')).toBeDisabled()

    // A message that arrives while searching joins the matches without moving the current one.
    await input.fill('onboarding')
    await expect(bar.getByTestId('conversation-search-status')).toHaveText('1 of 2')
    await input.press('Enter')
    await expect(bar.getByTestId('conversation-search-status')).toHaveText('2 of 2')
    await page.evaluate(({ session, bob, team }) => window.__messageHubMock.simulateIncoming(session, { from: bob, to: [team], kind: 'group_msg', ui_sender_name: 'Bob', content: { content: 'The onboarding copy is final.' } }), { session: TEAM_SESSION, bob: BOB, team: TEAM })
    await expect(bar.getByTestId('conversation-search-status')).toHaveText('3 of 3')

    await input.press('Escape')
    await expect(bar).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Search messages', exact: true })).toBeFocused()
    await expect(width < 769 ? page.getByTestId('mobile-header-more') : page.getByRole('button', { name: 'Session menu', exact: true })).toBeVisible()
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
  })
}

test('a phone searches the session from the title row and steps through the matches under it', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 860 })
  await openHub(page, TEAM)
  // The title row's capsule holds the search and the menu; the surface has no search button of its own.
  const capsule = page.getByTestId('mobile-header-capsule')
  await expect(capsule.getByTestId('mobile-header-search-button')).toBeVisible()
  await expect(capsule.getByTestId('mobile-header-more')).toBeVisible()
  await expect(page.getByTestId('conversation-search-open')).toHaveCount(0)
  await capsule.getByTestId('mobile-header-search-button').click()
  const input = page.getByTestId('mobile-header-search').getByRole('searchbox', { name: 'Search in this session' })
  await expect(input).toBeFocused()
  const bar = page.getByTestId('conversation-search')
  await expect(bar).toHaveCount(0)

  await input.fill('ONBOARDING')
  await expect(bar.getByTestId('conversation-search-status')).toHaveText('1 of 2')
  await expect(page.locator('.mh-row[data-highlight="true"]')).toContainText('review the onboarding flow after lunch')
  await expect(bar.getByTestId('conversation-search-newer')).toBeDisabled()
  await page.screenshot({ path: 'test-results/messagehub-search-390.png' })
  await bar.getByTestId('conversation-search-older').click()
  await expect(bar.getByTestId('conversation-search-status')).toHaveText('2 of 2')
  await expect(row(page, 'pushed the new onboarding flow to staging')).toBeInViewport()
  await expect(bar.getByTestId('conversation-search-older')).toBeDisabled()
  await bar.getByTestId('conversation-search-newer').click()
  await expect(bar.getByTestId('conversation-search-status')).toHaveText('1 of 2')
  await input.fill('no such words')
  await expect(bar.getByTestId('conversation-search-status')).toHaveText('No results')

  await page.getByTestId('mobile-header-search').getByRole('button', { name: 'Cancel', exact: true }).click()
  await expect(bar).toHaveCount(0)
  await expect(page.getByTestId('mobile-header-more')).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
})

test('New chat filters entities fuzzily as you type, keeps one selected and opens it on its latest session', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 860 })
  await openHub(page, ALICE)
  // The Agent's other session becomes its most recent one.
  await page.evaluate(({ agent, self }) => window.__messageHubMock.simulateIncoming('session-coder-2', { from: agent, to: [self], kind: 'chat', content: { content: 'Latest news in the second session' } }), { agent: CODER, self: SELF })
  await page.getByTestId('hub-create-menu').click()
  await page.getByRole('menuitem', { name: 'New chat', exact: true }).click()
  const dialog = page.getByRole('dialog', { name: 'New chat' })
  const search = dialog.getByRole('combobox', { name: 'Search by name or DID' })
  await expect(search).toBeFocused()
  // No name, description or connection here: only the search and the entities.
  await expect(dialog.getByRole('textbox')).toHaveCount(0)
  await expect(dialog.locator('select')).toHaveCount(0)
  const options = dialog.getByRole('option')
  await expect(options.first()).toHaveAttribute('aria-selected', 'true')
  await expect(dialog.getByRole('option', { selected: true })).toHaveCount(1)
  // Each row: a picture and two lines.
  await expect(options.first().getByTestId('hub-avatar')).toBeVisible()
  expect(await options.first().locator('span.block').count()).toBe(2)

  await search.fill('cdast')
  await expect(dialog.getByRole('option', { selected: true })).toContainText('CodeAssistant')
  await search.fill('a')
  const first = await dialog.getByRole('option', { selected: true }).getAttribute('data-entity-id')
  await search.press('ArrowDown')
  const second = await dialog.getByRole('option', { selected: true }).getAttribute('data-entity-id')
  expect(second).not.toBe(first)
  expect(await options.nth(1).getAttribute('aria-selected')).toBe('true')
  await search.press('ArrowUp')
  expect(await dialog.getByRole('option', { selected: true }).getAttribute('data-entity-id')).toBe(first)
  await page.screenshot({ path: 'test-results/messagehub-new-chat.png' })

  await search.fill('zzzz-nobody')
  await expect(dialog.getByTestId('new-chat-empty')).toBeVisible()
  await expect(dialog.getByRole('button', { name: 'Open', exact: true })).toBeDisabled()

  await search.fill('codeass')
  await expect(dialog.getByRole('option', { selected: true })).toContainText('CodeAssistant')
  await search.press('Enter')
  await expect(dialog).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Entity details: CodeAssistant' })).toBeVisible()
  await expect(page.getByTestId('conversation-history').getByText('Latest news in the second session', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Sessions', exact: true }).click()
  await expect(page.locator('[data-session-id="session-coder-2"] button').first()).toHaveAttribute('aria-current', 'true')
})

test('New chat offers “+” next to someone found who is not a friend, and shows a request already sent', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 860 })
  await openHub(page, ALICE)
  await page.getByTestId('hub-create-menu').click()
  await page.getByRole('menuitem', { name: 'New chat', exact: true }).click()
  const dialog = page.getByRole('dialog', { name: 'New chat' })
  const search = dialog.getByRole('combobox', { name: 'Search by name or DID' })

  // A request is already waiting: its state, no “+”.
  await search.fill('ivan')
  const ivan = dialog.locator('[data-entity-id="did:bns:ivan"]')
  await expect(ivan.getByTestId('new-chat-relation')).toHaveText('Waiting for confirmation')
  await expect(ivan.getByTestId('new-chat-add-friend')).toHaveCount(0)

  await search.fill('nora')
  const nora = dialog.locator('[data-entity-id="did:bns:nora"]')
  const add = nora.getByRole('button', { name: 'Add friend', exact: true })
  await expect(add).toBeVisible()
  await page.screenshot({ path: 'test-results/messagehub-new-chat-add-friend.png' })
  await add.click()
  // The network's own add-friend flow, over New chat.
  const addDialog = page.getByRole('dialog', { name: 'Add Friend / Contact' })
  await expect(addDialog.getByTestId('add-friend-profile')).toBeVisible()
  await addDialog.getByTestId('add-friend-send').click()
  await expect(addDialog.getByTestId('add-friend-outcome')).toHaveAttribute('data-outcome', 'request_pending')
  await addDialog.getByRole('button', { name: 'Done', exact: true }).click()
  await expect(addDialog).toHaveCount(0)

  // Back in New chat with Nora picked: the request shows, and Open still starts the conversation.
  await expect(dialog).toBeVisible()
  await expect(nora.getByTestId('new-chat-add-friend')).toHaveCount(0)
  await expect(nora.getByTestId('new-chat-relation')).toHaveText('Waiting for confirmation')
  await expect(nora).toHaveAttribute('aria-selected', 'true')
  await page.screenshot({ path: 'test-results/messagehub-new-chat-request-sent.png' })
  await dialog.getByRole('button', { name: 'Open', exact: true }).click()
  await expect(dialog).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Entity details: Nora' })).toBeVisible()
})

test('phone: New chat “+” fits a narrow row and adds a person of this Zone right away', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 780 })
  await openHub(page, ALICE)
  await page.getByTestId('mobile-header-back').click()
  await page.getByTestId('mobile-header-more').click()
  await page.getByRole('menuitem', { name: 'New chat', exact: true }).click()
  const dialog = page.getByRole('dialog', { name: 'New chat' })
  await dialog.getByTestId('new-chat-search').fill('dave')
  const dave = dialog.locator('[data-entity-id="did:bns:dave"]')
  const add = dave.getByTestId('new-chat-add-friend')
  await expect(add).toBeVisible()
  const box = (await add.boundingBox())!
  expect(Math.min(box.width, box.height)).toBeGreaterThanOrEqual(44)
  expect(box.x + box.width).toBeLessThanOrEqual(390)
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
  await page.screenshot({ path: 'test-results/messagehub-new-chat-add-friend-phone.png' })
  await add.click()
  const addDialog = page.getByRole('dialog', { name: 'Add Friend / Contact' })
  await addDialog.getByTestId('add-friend-send').click()
  await expect(addDialog.getByTestId('add-friend-outcome')).toHaveAttribute('data-outcome', 'friends')
  await addDialog.getByRole('button', { name: 'Done', exact: true }).click()
  // Friends now: neither “+” nor a pending state.
  await expect(dave).toBeVisible()
  await expect(dave.getByTestId('new-chat-add-friend')).toHaveCount(0)
  await expect(dave.getByTestId('new-chat-relation')).toHaveCount(0)
})

test('phone: New chat picks by tap and opens the conversation', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 780 })
  await openHub(page, ALICE)
  await page.getByTestId('mobile-header-back').click()
  await page.getByTestId('mobile-header-more').click()
  await page.getByRole('menuitem', { name: 'New chat', exact: true }).click()
  const dialog = page.getByRole('dialog', { name: 'New chat' })
  await dialog.getByTestId('new-chat-search').fill('team')
  await dialog.getByRole('option').filter({ hasText: 'Product Team' }).click()
  await expect(dialog.getByRole('option', { selected: true })).toContainText('Product Team')
  await page.screenshot({ path: 'test-results/messagehub-new-chat-phone.png' })
  await dialog.getByRole('button', { name: 'Open', exact: true }).click()
  await expect(dialog).toHaveCount(0)
  await expect(page.getByTestId('mobile-header-title')).toHaveText('Product Team')
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
})

test('New Session in the session list asks for a name, an optional description and the connection', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 860 })
  await openHub(page, CODER)
  await openNewSession(page)
  const dialog = page.getByRole('dialog', { name: 'New Session: CodeAssistant' })
  await expect(dialog.getByLabel('Session name', { exact: true })).toBeFocused()
  // The entity is the one whose session list this is: nothing to pick.
  await expect(dialog.getByRole('combobox')).toHaveCount(2)
  await expect(dialog.getByRole('combobox', { name: 'Memory', exact: true })).toHaveValue('normal')
  const connection = dialog.getByRole('combobox', { name: 'Connection', exact: true })
  await expect(connection).toHaveValue('native')
  await expect(connection.locator('option:checked')).toHaveText('Named Message Protocol')
  await page.screenshot({ path: 'test-results/messagehub-new-session.png' })

  await dialog.getByRole('button', { name: 'Create', exact: true }).click()
  await expect(dialog.getByRole('alert')).toHaveText('Enter a name of up to 64 characters.')
  await dialog.getByLabel('Session name', { exact: true }).fill('Release plan')
  await dialog.getByLabel('Description (optional)', { exact: true }).fill('Everything for the 0.7 release')
  await dialog.getByRole('button', { name: 'Create', exact: true }).click()
  await expect(dialog).toHaveCount(0)
  await expect(page.getByTestId('conversation-history')).toHaveAttribute('data-raw-count', '0')

  const created = await page.evaluate(({ context, agent }) => {
    const session = window.__messageHubMock.sessions(context, agent).find(item => item.shared.title === 'Release plan')!
    return { id: session.id, description: session.shared.description, kind: session.binding.kind }
  }, { context: OWN, agent: CODER })
  expect(created).toMatchObject({ description: 'Everything for the 0.7 release', kind: 'native' })
  const listed = page.locator(`[data-session-id="${created.id}"]`)
  await expect(listed.getByRole('button').first()).toHaveAttribute('aria-current', 'true')
  await expect(listed.getByTestId('session-description')).toHaveText('Everything for the 0.7 release')
  await closeSessionList(page)

  const details = await openSessionDetails(page)
  await expect(details.getByRole('heading', { name: 'Release plan', exact: true })).toBeVisible()
  await expect(details.getByTestId('session-description')).toHaveText('Everything for the 0.7 release')
  // The owner's own description takes over where it is set.
  await details.getByLabel('Personal description').fill('My notes for the release')
  await details.locator('form').filter({ has: page.getByLabel('Personal description') }).getByRole('button', { name: 'Save', exact: true }).click()
  await expect(details.getByTestId('session-description')).toHaveText('My notes for the release')
})
