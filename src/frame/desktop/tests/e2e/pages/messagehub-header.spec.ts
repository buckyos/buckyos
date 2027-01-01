import { expect, test, type Page } from '@playwright/test'

/**
 * The entity list's title bar on the desktop layout: edit on the left, the signed-in user with the
 * unread total (or the sync status) in the middle, + and ⋮ menus on the right. On a phone the host's
 * one title row takes its place (proposals/mobile-app-frame/TODO.md T4.2).
 */

declare global {
  interface Window {
    __messageHubMock: import('../../../src/app/messagehub/mock/store').MessageHubMockStore
    __mockZoneLink: { setDown(down: boolean): void }
  }
}

const SELF = 'did:buckyos:user:self'
const OWN = { viewerDid: SELF, ownerDid: SELF, mode: 'self' as const }
const CODER = 'did:buckyos:agent:codeassistant'
const ALICE = 'did:buckyos:person:alice'
/**
 * "Mark all as read" acknowledges the notices and leaves the questions alone: the ones nobody has looked at keep
 * their unread record (one in each notification session, and the copy in the CodeAssistant conversation).
 */
const UNSEEN_QUESTIONS: Record<string, number> = { 'sysnotify:todo': 1, 'sysnotify:agent': 1, 'sysnotify:app': 1, 'session-coder-notify': 1 }
const UNSEEN = Object.values(UNSEEN_QUESTIONS).reduce((sum, count) => sum + count, 0)

async function openHub(page: Page, phone = false) {
  await page.route('https://upload.wikimedia.org/**', route => route.fulfill({ contentType: 'image/svg+xml', body: '<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600"/>' }))
  await page.goto('/messagehub')
  if (!phone) {
    await expect(page.getByTestId('hub-create-menu')).toBeVisible()
    return
  }
  // On a phone the most recent conversation opens first; the title row's Back leads to the list.
  await page.getByTestId('mobile-header-back').click()
  await expect(page.getByTestId('mobile-header-title')).toHaveText('Messages')
}

const header = (page: Page) => page.getByTestId('mobile-app-header')
const appMenu = (page: Page) => page.getByRole('menu', { name: 'App menu' })
async function openAppMenu(page: Page) {
  await page.getByTestId('mobile-header-more').click()
  await expect(appMenu(page)).toBeVisible()
  return appMenu(page)
}

const unreadTotal = (page: Page) => page.evaluate(context => window.__messageHubMock.entities(context).reduce((total, entity) => total + (entity.isMuted ? 0 : entity.unreadCount), 0), OWN)

test('the title shows the signed-in user and the unread total; a long name is cut with an ellipsis', async ({ page }) => {
  const longName = 'Alexandria Montgomery-Wellington of the Northern Reaches'
  await page.addInitScript(name => {
    window.localStorage.setItem('buckyos.mock.control-panel.v1', JSON.stringify({ account: { user_id: 'alice', user_name: name, user_type: 'admin', did: 'did:bns:alice' } }))
  }, longName)
  await page.setViewportSize({ width: 1280, height: 760 })
  await openHub(page)
  const name = page.getByTestId('hub-identity-name')
  await expect(name).toHaveText(longName)
  await expect(name).toHaveAttribute('title', longName)
  expect(await name.evaluate(element => getComputedStyle(element).textOverflow)).toBe('ellipsis')
  expect(await name.evaluate(element => element.scrollWidth > element.clientWidth)).toBe(true)
  await expect(page.getByTestId('hub-unread-total')).toHaveText(String(await unreadTotal(page)))
  const pane = (await page.getByTestId('entity-list-header').boundingBox())!
  for (const id of ['entity-list-edit', 'hub-identity', 'hub-create-menu', 'hub-more-menu']) {
    const box = await page.getByTestId(id).boundingBox()
    expect(box && box.x >= pane.x - 8 && box.x + box.width <= pane.x + pane.width + 8).toBe(true)
  }
  await expect(header(page)).toHaveCount(0)
})

test.describe('on a phone', () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true })

  test('the list page has one title row: Messages, the unread count, search, the filters in the title\'s menu and the menu', async ({ page }) => {
    await openHub(page, true)
    await expect(header(page)).toHaveCount(1)
    await expect(header(page)).toHaveAttribute('data-kind', 'immersive')
    // No title bar of the list's own inside the page.
    for (const id of ['entity-list-header', 'entity-filters', 'hub-create-menu', 'hub-more-menu', 'entity-list-edit', 'hub-identity']) await expect(page.getByTestId(id)).toHaveCount(0)
    await expect(page.getByTestId('standalone-messagehub').getByRole('banner')).toHaveCount(1)
    await expect(page.getByTestId('mobile-header-avatar')).toBeVisible()
    await expect(page.getByTestId('mobile-header-back')).toHaveCount(0)
    await expect(page.getByTestId('mobile-header-subtitle')).toHaveText(`${await unreadTotal(page)} unread`)
    // No row of tabs: the categories are picked from the title's menu.
    await expect(page.getByTestId('mobile-header-tabs')).toHaveCount(0)
    const title = page.getByTestId('mobile-header-title-button')
    // The list runs under the floating row: its scroller starts at the top of the screen and keeps its first row clear of the row.
    const scroller = page.getByTestId('entity-list-scroller')
    expect(Math.round((await scroller.boundingBox())!.y)).toBe(0)
    const rowBottom = (await header(page).boundingBox())!
    const first = (await scroller.getByRole('button').first().boundingBox())!
    expect(first.y).toBeGreaterThanOrEqual(rowBottom.y + rowBottom.height)
    await page.screenshot({ path: 'test-results/messagehub-header-phone-list.png' })

    await title.click()
    const categories = page.getByRole('menu')
    await expect(categories.getByRole('menuitem')).toHaveText(['All', 'Unread', 'People', 'Agents', 'Groups', 'Requests'])
    await expect(categories.getByRole('menuitem', { name: 'All' })).toHaveClass(/Mui-selected/)
    await categories.getByRole('menuitem', { name: 'Agents' }).click()
    await expect(page.getByTestId('mobile-header-title')).toHaveText('Agents')
    await expect(page.getByRole('button', { name: /^CodeAssistant/ })).toBeVisible()
    await expect(page.getByRole('button', { name: /^Alice Chen/ })).toHaveCount(0)
    await title.click()
    await expect(page.getByRole('menu').getByRole('menuitem', { name: 'Agents' })).toHaveClass(/Mui-selected/)
    await page.getByRole('menu').getByRole('menuitem', { name: 'All' }).click()
    await expect(page.getByTestId('mobile-header-title')).toHaveText('Messages')

    await page.getByTestId('mobile-header-search-button').click()
    await page.getByTestId('mobile-header-search').getByRole('searchbox').fill('alice')
    await expect(page.getByRole('button', { name: /^Alice Chen/ })).toBeVisible()
    await expect(page.getByRole('button', { name: /^CodeAssistant/ })).toHaveCount(0)
    await page.getByTestId('mobile-header-search').getByRole('button', { name: 'Cancel' }).click()
    await expect(page.getByRole('button', { name: /^CodeAssistant/ })).toBeVisible()

    const menu = await openAppMenu(page)
    await expect(menu.getByRole('menuitem')).toHaveText(['Edit chats', 'New chat', 'New group', 'Join group', 'Mark all as read', 'Media settings'])
    await menu.getByRole('menuitem', { name: 'Mark all as read' }).click()
    await expect.poll(() => unreadTotal(page)).toBe(UNSEEN)
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
  })

  test('edit mode is in the menu; its title counts the picks and Back leaves it', async ({ page }) => {
    await openHub(page, true)
    await (await openAppMenu(page)).getByRole('menuitem', { name: 'Edit chats' }).click()
    await expect(page.getByTestId('mobile-header-title')).toHaveText('Select chats')
    await expect(page.getByTestId('mobile-header-back')).toBeVisible()
    await page.getByTestId('entity-select-row').filter({ hasNot: page.locator(':disabled') }).first().click()
    await expect(page.getByTestId('mobile-header-title')).toHaveText('1 selected')
    await expect(page.getByTestId('entity-edit-actions')).toBeVisible()
    await page.getByTestId('mobile-header-back').click()
    await expect(page.getByTestId('entity-select-row')).toHaveCount(0)
    await expect(page.getByTestId('mobile-header-title')).toHaveText('Messages')
    await expect(page.getByTestId('mobile-header-avatar')).toBeVisible()
  })

  test('the sync status takes the unread count\'s place in the subtitle', async ({ page }) => {
    await openHub(page, true)
    await page.evaluate(() => window.__messageHubMock.configure({ sync: 'connecting' }))
    await expect(page.getByTestId('mobile-header-subtitle')).toHaveText('Connecting…')
    await page.evaluate(() => window.__messageHubMock.configure({ sync: 'online' }))
    await expect(page.getByTestId('mobile-header-subtitle')).toHaveText(/\d+ unread/)
  })

  test('a conversation has Back, the session list button, the peer\'s name and its menu in the one title row', async ({ page }) => {
    await page.goto(`/messagehub?entityId=${encodeURIComponent(CODER)}`)
    await expect(page.getByTestId('conversation-history')).toBeVisible()
    await expect(header(page)).toHaveCount(1)
    await expect(page.getByTestId('mobile-header-back')).toBeVisible()
    await expect(page.getByTestId('mobile-header-avatar')).toHaveCount(0)
    await expect(page.getByTestId('mobile-header-title')).toHaveText('CodeAssistant')
    await expect(page.getByTestId('mobile-header-subtitle')).toHaveText('Auth Module Refactor')
    // The conversation's own header is gone.
    for (const name of ['Sessions', 'Back to conversation list', 'Session menu', 'Entity details: CodeAssistant']) await expect(page.getByRole('button', { name, exact: true })).toHaveCount(0)
    await expect(page.getByTestId('session-menu')).toHaveCount(0)
    // The history runs under the row (its glass shows it through); its first row starts below it.
    const row = (await header(page).boundingBox())!
    expect((await page.getByTestId('conversation-history').boundingBox())!.y).toBeLessThan(row.y + 1)
    expect((await page.getByTestId('floating-top').boundingBox())!.height).toBeGreaterThanOrEqual(row.y + row.height - 1)
    // One capsule on each side (Back and the list share one), the title between them.
    await expect(page.getByTestId('mobile-header-lead').getByRole('button')).toHaveCount(2)
    await expect(page.getByTestId('mobile-header-capsule').getByTestId('mobile-header-search-button')).toBeVisible()
    const [lead, title, capsule] = await Promise.all(['mobile-header-lead', 'mobile-header-title-block', 'mobile-header-capsule'].map(async id => (await page.getByTestId(id).boundingBox())!))
    expect(title.x).toBeGreaterThanOrEqual(lead.x + lead.width + 7)
    expect(title.x + title.width).toBeLessThanOrEqual(capsule.x - 7)
    await page.screenshot({ path: 'test-results/messagehub-header-phone-conversation.png' })

    const list = page.getByTestId('mobile-header-list')
    await expect(list).toHaveAttribute('aria-pressed', 'false')
    await list.click()
    await expect(page.getByTestId('session-sidebar')).toBeVisible()
    await expect(list).toHaveAttribute('aria-pressed', 'true')
    await list.click()
    await expect(page.getByTestId('session-sidebar')).toHaveCount(0)

    const menu = await openAppMenu(page)
    await expect(menu.getByRole('menuitem')).toHaveText(['Agent panel', 'Edit info', 'Mute', 'Clear history'])
    await menu.getByRole('menuitem', { name: 'Agent panel' }).click()
    await expect(page.getByTestId('agent-panel')).toBeVisible()
    await expect(page.getByTestId('mobile-header-list')).toHaveCount(0)
    await page.getByTestId('mobile-header-back').click()
    await expect(page.getByTestId('agent-panel')).toHaveCount(0)
    await expect(page.getByTestId('mobile-header-list')).toBeVisible()

    // Back leaves the session list first, then the conversation.
    await list.click()
    await page.getByTestId('mobile-header-back').click()
    await expect(page.getByTestId('session-sidebar')).toHaveCount(0)
    await expect(page.getByTestId('conversation-history')).toBeVisible()
    await page.getByTestId('mobile-header-back').click()
    await expect(page.getByTestId('mobile-header-title')).toHaveText('Messages')
    await expect(page.getByTestId('conversation-history')).toHaveCount(0)
  })
})

test('the sync status takes the identity\'s place while the Zone is out of reach or reconnecting', async ({ page }) => {
  await openHub(page)
  const status = page.getByTestId('hub-sync-status')
  await expect(status).toHaveCount(0)
  await page.evaluate(() => window.__mockZoneLink.setDown(true))
  await expect(status).toHaveText('Zone unreachable', { timeout: 10_000 })
  await expect(page.getByTestId('hub-identity-name')).toHaveCount(0)
  await expect(page.getByRole('status').filter({ hasText: 'Zone unreachable' })).toHaveCount(1)
  await page.evaluate(() => window.__mockZoneLink.setDown(false))
  await expect(status).toHaveCount(0)
  await page.evaluate(() => window.__messageHubMock.configure({ sync: 'connecting' }))
  await expect(status).toHaveText('Connecting…')
  await page.evaluate(() => window.__messageHubMock.configure({ sync: 'online' }))
  await expect(page.getByTestId('hub-identity-name')).toBeVisible()
})

test('without any network the Zone still answers: nothing says offline and everything can be marked read', async ({ page, context }) => {
  await openHub(page)
  await context.setOffline(true)
  expect(await page.evaluate(() => navigator.onLine)).toBe(false)
  await page.waitForTimeout(6_500)
  await expect(page.getByTestId('hub-sync-status')).toHaveCount(0)
  await expect(page.getByTestId('hub-unread-total')).toBeVisible()
  await page.getByTestId('hub-more-menu').click()
  await page.getByTestId('mark-all-read').click()
  await expect(page.getByTestId('hub-unread-total')).toHaveText(String(UNSEEN))
})

test('+ holds the new entries and ⋮ the rest; Escape closes a menu back to its button', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await openHub(page)
  await page.getByTestId('hub-create-menu').click()
  const create = page.getByRole('menu', { name: 'New' })
  await expect(create.getByRole('menuitem')).toHaveText(['New chat', 'New group', 'Join group'])
  await page.keyboard.press('Escape')
  await expect(create).toHaveCount(0)
  await expect(page.getByTestId('hub-create-menu')).toBeFocused()
  await page.getByTestId('hub-more-menu').click()
  const more = page.getByRole('menu', { name: 'More' })
  await expect(more.getByRole('menuitem')).toHaveText(['Mark all as read', 'Back to desktop', 'Media settings', 'Collapse list'])
  await page.screenshot({ path: 'test-results/messagehub-mark-all-read-menu.png', clip: { x: 0, y: 0, width: 420, height: 300 } })
  await more.getByRole('menuitem', { name: 'Collapse list' }).click()
  await expect(page.getByTestId('entity-list-header')).toHaveCount(0)
  await page.getByRole('button', { name: 'Expand list' }).click()
  await expect(page.getByTestId('entity-list-header')).toBeVisible()
  await page.getByTestId('hub-create-menu').click()
  await page.getByRole('menuitem', { name: 'New chat', exact: true }).click()
  await expect(page.getByRole('dialog', { name: 'New chat' })).toBeVisible()
})

test('mark all as read clears every badge but the unseen questions and persists, including muted and archived chats; new messages become unread', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await openHub(page)
  await page.getByRole('button', { name: /^CodeAssistant/ }).click()
  const before = await page.evaluate(async ({ context, agent, alice }) => {
    const store = window.__messageHubMock
    await store.manage(context, 'session-coder-ask', 'archive')
    for (const session of store.sessions(context, alice)) await store.updatePreferences(context, session.id, { muted: true })
    return {
      sessions: store.sessions(context).map(session => ({ id: session.id, lifecycle: session.lifecycle, unreadCount: session.unreadCount })).sort((a, b) => a.id.localeCompare(b.id)),
      coderUnread: store.entities(context).find(entity => entity.id === agent)!.unreadCount,
      mutedUnread: store.entities(context).find(entity => entity.id === alice)!.unreadCount,
      observed: store.sessions({ ...context, ownerDid: agent, mode: 'observe' }).map(session => session.unreadCount),
    }
  }, { context: OWN, agent: CODER, alice: ALICE })
  expect(before.mutedUnread).toBeGreaterThan(0)
  const cleared = before.sessions.map(session => ({ ...session, unreadCount: UNSEEN_QUESTIONS[session.id] ?? 0 }))
  const sessions = () => page.evaluate(context => window.__messageHubMock.sessions(context).map(session => ({ id: session.id, lifecycle: session.lifecycle, unreadCount: session.unreadCount })).sort((a, b) => a.id.localeCompare(b.id)), OWN)
  const coder = page.getByRole('button', { name: /^CodeAssistant/ })
  await expect(coder.getByText(String(before.coderUnread), { exact: true })).toBeVisible()
  await expect(page.getByTestId('hub-unread-total')).toBeVisible()
  await expect(page.getByTestId('other-sessions-unread')).toBeVisible()
  await page.getByRole('button', { name: 'Sessions', exact: true }).click()
  await expect(page.getByTestId('archived-unread')).toHaveText('1')
  const currentSession = page.locator('[data-session-id="session-coder-1"]')
  await expect(currentSession.getByText('3', { exact: true })).toBeVisible()

  await page.getByTestId('hub-more-menu').click()
  await page.getByTestId('mark-all-read').click()
  await expect(page.getByTestId('hub-unread-total')).toHaveText(String(UNSEEN))
  await expect(page.getByTestId('other-sessions-unread')).toHaveText('1')
  await expect(page.getByTestId('archived-unread')).toHaveCount(0)
  await expect(coder.getByText('1', { exact: true })).toBeVisible()
  await expect(currentSession.getByText(/^\d+$/)).toHaveCount(0)
  await expect.poll(sessions).toEqual(cleared)
  expect(await page.evaluate(({ context, agent }) => window.__messageHubMock.sessions({ ...context, ownerDid: agent, mode: 'observe' }).map(session => session.unreadCount), { context: OWN, agent: CODER })).toEqual(before.observed)

  await page.reload()
  await expect(page.getByTestId('hub-identity-name')).toBeVisible()
  await expect(page.getByTestId('hub-unread-total')).toHaveText(String(UNSEEN))
  await expect.poll(sessions).toEqual(cleared)
  await page.evaluate(() => window.__messageHubMock.simulateIncoming('session-coder-2', { content: { format: 'text/plain', content: 'New message after clearing unread' } }))
  await expect(page.getByTestId('hub-unread-total')).toHaveText(String(UNSEEN + 1))
  await expect(coder.getByText('2', { exact: true })).toBeVisible()
})

test('mark all as read prevents duplicate requests and keeps unread counts after a failed attempt', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await openHub(page)
  await expect(page.getByRole('button', { name: 'Sessions', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Sessions', exact: true }).click()
  const before = await unreadTotal(page)
  await page.evaluate(() => window.__messageHubMock.configure({ failNext: 'mock_failure', delayMs: 1200 }))
  await page.getByTestId('hub-more-menu').click()
  await page.getByTestId('mark-all-read').click()
  await page.locator('[data-session-id="session-coder-2"] button').first().click()
  await page.getByTestId('hub-more-menu').click()
  await expect(page.getByTestId('mark-all-read')).toBeDisabled()
  await page.keyboard.press('Escape')
  const error = page.getByRole('dialog')
  await expect(error).toContainText('Some messages could not be marked as read. Please try again.')
  await expect(page.getByTestId('hub-unread-total')).toHaveText(String(before))
  expect(await unreadTotal(page)).toBe(before)
  await error.getByRole('button', { name: 'Close', exact: true }).click()
  await page.evaluate(() => window.__messageHubMock.configure({ delayMs: 0 }))
  await page.getByTestId('hub-more-menu').click()
  await expect(page.getByTestId('mark-all-read')).toBeEnabled()
  await page.getByTestId('mark-all-read').click()
  await expect(page.getByTestId('hub-unread-total')).toHaveText(String(UNSEEN))
})

test('edit mode pins and mutes the selected chats; chats without a session cannot be picked', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await openHub(page)
  const picks = await page.evaluate(context => {
    const store = window.__messageHubMock
    const entities = store.entities(context)
    return {
      names: entities.filter(entity => !entity.isPinned && !entity.isMuted && store.sessions(context, entity.id).length > 0).slice(0, 2).map(entity => entity.name),
      empty: entities.find(entity => store.sessions(context, entity.id).length === 0)?.name,
    }
  }, OWN)
  expect(picks.names).toHaveLength(2)
  const state = () => page.evaluate(({ context, names }) => {
    const store = window.__messageHubMock
    return store.entities(context).filter(entity => names.includes(entity.name)).map(entity => ({ pinned: !!entity.isPinned, muted: !!entity.isMuted }))
  }, { context: OWN, names: picks.names })
  const edit = page.getByTestId('entity-list-edit')
  const row = (name: string) => page.getByTestId('entity-select-row').filter({ has: page.getByText(name, { exact: true }) })

  await edit.click()
  await expect(edit).toHaveAttribute('aria-pressed', 'true')
  await expect(page.getByTestId('hub-identity')).toContainText('Select chats')
  if (picks.empty) await expect(row(picks.empty)).toBeDisabled()
  const actions = page.getByTestId('entity-edit-actions')
  await expect(actions.getByRole('button', { name: 'Pin' })).toBeDisabled()
  for (const name of picks.names) await row(name).click()
  await expect(row(picks.names[0])).toHaveAttribute('aria-pressed', 'true')
  await expect(page.getByTestId('hub-identity')).toContainText('2 selected')
  await page.screenshot({ path: 'test-results/messagehub-header-edit.png' })
  await actions.getByRole('button', { name: 'Pin' }).click()
  await expect(edit).toHaveAttribute('aria-pressed', 'false')
  await expect.poll(state).toEqual([{ pinned: true, muted: false }, { pinned: true, muted: false }])

  await edit.click()
  for (const name of picks.names) await row(name).click()
  await expect(actions.getByRole('button', { name: 'Unpin' })).toBeVisible()
  await actions.getByRole('button', { name: 'Mute' }).click()
  await expect.poll(state).toEqual([{ pinned: true, muted: true }, { pinned: true, muted: true }])
  await expect(page.getByTestId('hub-unread-total')).toHaveText(String(await unreadTotal(page)))

  await edit.click()
  await row(picks.names[0]).click()
  await page.keyboard.press('Escape')
  await expect(edit).toHaveAttribute('aria-pressed', 'false')
  await expect(page.getByTestId('entity-select-row')).toHaveCount(0)
})

test('an observer sees the observed owner and can neither edit nor create', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto(`/messagehub?entityId=${encodeURIComponent(ALICE)}&ownerDid=${encodeURIComponent(CODER)}&mode=observe`)
  await expect(page.getByTestId('owner-banner')).toBeVisible()
  await expect(page.getByTestId('hub-identity-name')).toHaveText('CodeAssistant')
  await expect(page.getByTestId('entity-list-edit')).toBeDisabled()
  await expect(page.getByTestId('hub-create-menu')).toBeDisabled()
  await expect(page.getByTestId('hub-more-menu')).toBeEnabled()
  await page.getByTestId('hub-more-menu').click()
  await expect(page.getByTestId('mark-all-read')).toHaveCount(0)
  const unread = await page.getByTestId('hub-unread-total').innerText()
  expect(await page.evaluate(async ({ context, agent }) => {
    try { await window.__messageHubMock.markAllRead({ ...context, ownerDid: agent, mode: 'observe' }); return false } catch { return true }
  }, { context: OWN, agent: CODER })).toBe(true)
  await expect(page.getByTestId('hub-unread-total')).toHaveText(unread)
})

for (const theme of ['light', 'dark'] as const) {
  test(`the title bar, its menu and edit mode in the ${theme} theme`, async ({ page }) => {
    await page.addInitScript(value => window.localStorage.setItem('buckyos.prototype.theme.v1', value), theme)
    await page.setViewportSize({ width: 1400, height: 900 })
    await openHub(page)
    await page.getByTestId('hub-create-menu').click()
    await page.getByRole('menuitem', { name: 'New group' }).hover()
    await page.screenshot({ path: `test-results/messagehub-header-menu-${theme}.png`, clip: { x: 0, y: 0, width: 420, height: 260 } })
    await page.keyboard.press('Escape')
    await page.getByTestId('entity-list-edit').click()
    await page.getByTestId('entity-select-row').first().click()
    await page.screenshot({ path: `test-results/messagehub-header-edit-${theme}.png`, clip: { x: 0, y: 0, width: 420, height: 900 } })
  })
}
