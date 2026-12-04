import { expect, test, type Locator, type Page } from '@playwright/test'
import { createNamedSession, openNewSession, openSessionDetails } from '../fixtures/messagehub'

test.describe('Users & Agents app panel', () => {
  test('desktop: internal entity manager renders and validates local-user form', async ({ page }) => {
    const consoleErrors: string[] = []
    let currentAction = 'open page'
    page.on('console', (message) => {
      if (message.type() === 'error') consoleErrors.push(`${currentAction}: ${message.text()}`)
    })

    await page.setViewportSize({ width: 1440, height: 900 })
    await page.goto('/?scenario=normal')

    await page.getByTestId('desktop-app-users-agents').click()
    const win = page.getByTestId('window-users-agents')
    await expect(win).toBeVisible()

    await expect(win.getByText('Internal Entities')).toBeVisible()
    await expect(win.getByLabel('Add User')).toBeVisible()
    await expect(win.getByLabel('Add Agent')).toBeVisible()
    await expect(win.getByText('BuckyOS Assistant')).toBeVisible()
    await expect(win.getByText('Carol')).toBeVisible()
    await expect(win.getByText('Collections', { exact: true })).toHaveCount(0)

    await win.getByLabel('Search or filter').click()
    await win.getByPlaceholder('Search name, DID, role, tag, status...').fill('Carol')
    await expect(win.getByText('Carol')).toBeVisible()
    await expect(win.getByText('Bob')).toHaveCount(0)

    await win.getByText('Carol').click()
    await expect(win.getByText('Pending DID Confirmation')).toBeVisible()
    await expect(win.getByText('Target user must confirm binded_zone_list update')).toBeVisible()
    await expect(win.locator('button[aria-current="page"]')).toHaveCount(1)

    await win.getByPlaceholder('Search name, DID, role, tag, status...').fill('assistant')
    await win.getByText('BuckyOS Assistant').click()
    const detail = win.getByTestId('agent-detail')
    await expect(detail.getByTestId('agent-install-status')).toContainText('Running')
    await expect(detail.getByTestId('agent-profile')).toContainText('assistant')
    await expect(detail.getByTestId('agent-channels')).toContainText('@bucky_bot')
    await expect(detail.getByRole('switch', { name: 'Allow this Agent to join group chats' })).not.toBeChecked()
    await expect(detail.getByRole('switch', { name: 'Allow other users to use this Agent' })).toBeDisabled()
    const social = detail.getByTestId('agent-social')
    const autoShare = social.getByRole('switch', { name: 'Share results automatically' })
    await expect(social.getByRole('switch', { name: 'Give this Agent a HomeStation page' })).toBeChecked()
    await expect(autoShare).toBeChecked()
    await autoShare.click()
    await expect(autoShare).not.toBeChecked()
    await expect(autoShare).toBeEnabled()
    await social.getByRole('switch', { name: 'Give this Agent a HomeStation page' }).click()
    await expect(autoShare).toBeDisabled()

    currentAction = 'open Add Agent'
    await win.getByLabel('Add Agent').click()
    const wizard = page.getByTestId('window-agent-setup')
    await expect(wizard.getByText('Create Agent', { exact: true }).last()).toBeVisible()
    await expect(wizard.getByTestId('agent-setup-name')).toHaveValue('')
    await wizard.getByRole('button', { name: 'Close' }).first().click()
    await win.click({ position: { x: 400, y: 20 } })

    currentAction = 'open Add User'
    await win.getByLabel('Add User').click()
    await expect(win.getByText('New Local User')).toBeVisible()
    await expect(win.getByText('Primary DID invite')).toHaveCount(0)
    await expect(win.getByText('Available apps')).toHaveCount(0)
    await expect(win.getByText('Storage quota')).toHaveCount(0)
    await win.getByLabel('Local username').fill('Maria.Local')
    await win.getByLabel('Display name').fill('Maria')
    await win.getByLabel('Initial password').fill('local-password-1')
    await win.getByLabel('Confirm password').fill('different-password')
    currentAction = 'validate password mismatch'
    await win.getByRole('button', { name: 'Next' }).click()
    await expect(win.getByText('Passwords do not match.')).toBeVisible()
    await win.getByLabel('Confirm password').fill('local-password-1')
    currentAction = 'open review'
    await win.getByRole('button', { name: 'Next' }).click()
    await expect(win.getByText('maria.local')).toBeVisible()
    await expect(win.getByText('No apps are installed or promised')).toBeVisible()
    await expect(win.getByRole('button', { name: 'Create User', exact: true })).toBeVisible()
    currentAction = 'close wizard'
    await win.getByLabel('Close new user wizard').click()

    expect(consoleErrors).toEqual([])
  })
})

test.describe('Users & Agents mobile panel', () => {
  test.use({
    viewport: { width: 375, height: 812 },
    hasTouch: true,
    isMobile: true,
  })

  test('mobile: internal entity search and detail layers stay within viewport', async ({ page }) => {
    const consoleErrors: string[] = []
    page.on('console', (message) => {
      if (message.type() === 'error') consoleErrors.push(message.text())
    })

    await page.goto('/?scenario=normal')

    const usersAgentsButton = page.getByRole('button', { name: 'Users & Agents' })
    await usersAgentsButton.scrollIntoViewIfNeeded()
    const box = await usersAgentsButton.boundingBox()
    expect(box).not.toBeNull()

    const startX = (box?.x ?? 0) + (box?.width ?? 0) / 2
    const startY = (box?.y ?? 0) + (box?.height ?? 0) / 2
    await usersAgentsButton.dispatchEvent('pointerdown', {
      bubbles: true,
      clientX: startX,
      clientY: startY,
      pointerId: 7,
      pointerType: 'touch',
    })
    await page.locator('body').dispatchEvent('pointerup', {
      bubbles: true,
      clientX: startX + 6,
      clientY: startY + 6,
      pointerId: 7,
      pointerType: 'touch',
    })

    await expect(page.getByText('Internal Entities', { exact: true })).toBeVisible()
    await expect(page.getByText('Collections', { exact: true })).toHaveCount(0)
    // The search is the title row's.
    const search = page.getByPlaceholder('Search name, DID, role, tag, status...')
    await page.getByTestId('mobile-header-search-button').click()
    await search.fill('Carol')
    await page.getByRole('button', { name: /Carol/ }).click()
    await expect(page.getByText('Pending DID Confirmation')).toBeVisible()

    await page.getByRole('button', { name: 'Back', exact: true }).click()
    // Back on the list the search may still be open with what was typed.
    await expect(page.getByText('Internal Entities', { exact: true })).toBeVisible()
    if (!(await search.isVisible())) await page.getByTestId('mobile-header-search-button').click()
    await search.fill('assistant')
    await page.getByRole('button', { name: /BuckyOS Assistant/ }).click()
    await page.getByRole('button', { name: 'View Agent sessions', exact: true }).click()
    const hub = page.getByTestId('owner-banner')
    await expect(hub).toContainText('assistant.alice')
    await openSessionDetails(page)
    await expect(page.getByTestId('session-details').getByRole('button', { name: 'Manage session', exact: true })).toBeDisabled()
    await page.screenshot({ path: 'test-results/messagehub-mobile-embedded-observer.png' })
    await page.getByRole('button', { name: 'Return to my messages', exact: true }).click()
    // On a phone the conversation's entity details are in the title row's "more" menu.
    await page.getByTestId('mobile-header-more').click()
    await page.getByRole('menuitem', { name: 'Entity details' }).click()
    await page.getByLabel('Allow manual sessions with this entity').selectOption('allow')
    await page.getByRole('button', { name: 'Save', exact: true }).click()
    await page.getByRole('button', { name: 'Close', exact: true }).last().click()
    await openNewSession(page)
    const dialog = page.getByRole('dialog')
    await expect(dialog.getByRole('combobox', { name: 'Connection', exact: true })).toHaveValue('native')
    await dialog.getByLabel('Session name').fill('Mobile window session')
    await page.screenshot({ path: 'test-results/messagehub-mobile-embedded-create.png' })
    await dialog.getByRole('button', { name: 'Create', exact: true }).click()
    await expect(dialog).toHaveCount(0)
    await openSessionDetails(page)
    await page.getByTestId('session-details').getByRole('button', { name: 'Manage session', exact: true }).click()
    await page.screenshot({ path: 'test-results/messagehub-mobile-embedded-manage.png' })
    await page.getByRole('dialog').getByRole('button', { name: 'Cancel' }).click()
    await expect(page.getByRole('dialog')).toHaveCount(0)

    // The phone home scrolls the document (its pages run down it); with an App open it is locked, and the App's
    // layer is exactly the viewport.
    const overflow = await page.evaluate(() => {
      const layer = document.querySelector('[data-window-id]')!.getBoundingClientRect()
      return {
        horizontal: document.documentElement.scrollWidth > window.innerWidth,
        vertical: layer.top < 0 || layer.bottom > window.innerHeight,
        scrollable: getComputedStyle(document.documentElement).overflow !== 'hidden',
      }
    })
    expect(overflow.horizontal).toBeFalsy()
    expect(overflow.vertical).toBeFalsy()
    expect(overflow.scrollable).toBeFalsy()
    expect(consoleErrors).toEqual([])
  })
})

/** The phone's one title row is the shell's: nothing of the App's own above its content, which starts below the row. */
async function expectOneTitleRow(page: Page, first: Locator) {
  const header = page.getByTestId('mobile-app-header')
  await expect(header).toHaveCount(1)
  await expect(header).toHaveAttribute('data-kind', 'immersive')
  await expect(page.locator('[data-window-content]').locator('header, [role=banner]')).toHaveCount(0)
  await expect(first).toBeVisible()
  await expect.poll(async () => {
    const row = (await header.boundingBox())!
    return (await first.boundingBox())!.y - (row.y + row.height)
  }).toBeGreaterThanOrEqual(0)
}

test.describe('Users & Agents: the phone title row', () => {
  test.use({ viewport: { width: 375, height: 812 } })

  test('the search and the add actions are the row’s; the list and a page start below it', async ({ page }) => {
    await page.goto('/?scenario=normal')
    await page.getByTestId('desktop-app-users-agents').click()
    const content = page.locator('[data-window-content]')
    await expect(page.getByTestId('mobile-header-title')).toHaveText('Users & Agents')
    // No section bar of the App's own: its search and add buttons are gone from the content.
    await expect(content.getByRole('button', { name: 'Search or filter' })).toHaveCount(0)
    await expect(content.getByTestId('users-agents-add-agent')).toHaveCount(0)
    await expect(content.getByRole('button', { name: 'Add User' })).toHaveCount(0)
    await expectOneTitleRow(page, content.getByTestId('users-agents-internal-label'))
    expect(await content.getByTestId('users-agents-mobile-home').evaluate((element) => element.scrollTop)).toBe(0)

    // The filters stay in the content; the search is the row's.
    await content.getByTestId('users-agents-filters').getByRole('button', { name: 'Agent', exact: true }).click()
    await expect(content.getByRole('button', { name: /BuckyOS Assistant/ })).toBeVisible()
    await expect(content.getByRole('button', { name: /Carol/ })).toHaveCount(0)
    await content.getByTestId('users-agents-filters').getByRole('button', { name: 'All', exact: true }).click()
    await page.getByTestId('mobile-header-search-button').click()
    await page.getByRole('searchbox', { name: 'Search name, DID, role, tag, status...' }).fill('carol')
    await expect(content.getByRole('button', { name: /Carol/ })).toBeVisible()
    await expect(content.getByRole('button', { name: /Bob/ })).toHaveCount(0)
    await page.getByRole('button', { name: 'Cancel', exact: true }).click()
    await expect(content.getByRole('button', { name: /Bob/ })).toBeVisible()

    // Add Agent and Add User are in the "more" menu.
    await page.getByTestId('mobile-header-more').click()
    await expect(page.getByRole('menuitem', { name: 'Add Agent', exact: true })).toBeVisible()
    await page.getByRole('menuitem', { name: 'Add User', exact: true }).click()
    await expect(content.getByText('New Local User')).toBeVisible()
    await expectOneTitleRow(page, content.locator('form').first())
    await page.getByTestId('mobile-header-back').click()

    // A page of one entity.
    await content.getByRole('button', { name: /Bob/ }).click()
    await expect(page.getByTestId('mobile-header-back')).toBeVisible()
    await expectOneTitleRow(page, content.locator('main > div > *').first())
  })
})

test('Agent detail opens an explicit read-only owner view in a desktop window', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/?scenario=normal')
  await page.getByTestId('desktop-app-users-agents').click()
  const users = page.getByTestId('window-users-agents')
  await users.getByText('BuckyOS Assistant', { exact: true }).click()
  await expect(users.getByRole('button', { name: 'Chat with Agent', exact: true })).toBeVisible()
  await users.getByRole('button', { name: 'View Agent sessions', exact: true }).click()
  const hub = page.getByTestId('window-messagehub')
  await expect(hub.getByTestId('owner-banner')).toContainText('assistant.alice')
  await expect(hub.getByTestId('owner-banner')).toContainText('Read only')
  await openSessionDetails(hub)
  await expect(hub.getByTestId('session-details').getByRole('button', { name: 'Manage session', exact: true })).toBeDisabled()
  await page.screenshot({ path: 'test-results/messagehub-desktop-agent-observer.png' })
  await hub.getByRole('button', { name: 'Return to my messages', exact: true }).click()
  await expect(hub.getByTestId('owner-banner')).toHaveCount(0)
  await expect(hub.locator('textarea')).toBeVisible()
  await expect(page).toHaveURL(/scenario=normal/)
  await hub.getByRole('button', { name: 'Entity details: Alice Chen' }).click()
  await hub.getByLabel('Allow manual sessions with this entity').selectOption('allow')
  await hub.getByRole('button', { name: 'Save', exact: true }).click()
  await hub.getByRole('button', { name: 'Close', exact: true }).last().click()
  await createNamedSession(hub, 'Desktop window session')
  await expect(hub.getByTestId('conversation-history')).toHaveAttribute('data-raw-count', '0')
  await openSessionDetails(hub)
  await hub.getByTestId('session-details').getByRole('button', { name: 'Manage session', exact: true }).click()
  await page.screenshot({ path: 'test-results/messagehub-desktop-manage.png' })
  await hub.getByRole('dialog').getByRole('button', { name: 'Cancel' }).click()
  await expect(hub.getByRole('dialog')).toHaveCount(0)
})

test('Agent detail shows the main Agent, makes another one main, and only then deletes the old one', async ({ page }) => {
  await page.addInitScript(() => {
    const agent = (id: string, name: string, display: string, createdAt: number, mode = 'read_write') => ({
      agent_id: `${id}.alice`,
      agent_did: `did:bns:${id}.alice`,
      owner_user_id: 'alice',
      owner_did: 'did:bns:alice',
      permission_mode: mode,
      name,
      profile: { display_name: display },
      settings: {
        enabled: true, auto_start: true, allow_other_users: false, allow_group: false, role_supplement: '',
        template_auto_update: true, desktop_entry: null, homestation: true, auto_share_results: true, msg_tunnels: [],
      },
      bot_token: null,
      template: { template_id: 'bundled:jarvis', source: 'bundled', app_did: 'did:bns:jarvis', version: '0.7.0', loaded_version: '0.7.0' },
      install: {
        agent_id: `${id}.alice`, agent_did: `did:bns:${id}.alice`, owner_user_id: 'alice',
        state: 'ready', step: 'done', tunnel_state: 'none', created_at: createdAt, updated_at: createdAt,
      },
      idempotency_key: `seed-${id}`,
      fail_steps: [],
      step_started_at: 0,
      installed: true,
    })
    localStorage.setItem('buckyos.mock.control-panel.v1', JSON.stringify({
      // The earliest Agent is read-only, so it is never the main Agent.
      agents: [agent('helper', 'helper', 'Helper', 200), agent('assistant', 'assistant', 'BuckyOS Assistant', 100), agent('reader', 'reader', 'Reader', 50, 'read_only')],
    }))
  })
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/?scenario=normal')
  // My Agent opens the main Agent.
  const guide = page.getByTestId('desktop-app-agent-guide')
  await expect(guide).toHaveAttribute('title', 'BuckyOS Assistant')
  await page.getByTestId('desktop-app-users-agents').click()
  const win = page.getByTestId('window-users-agents')
  await win.getByText('BuckyOS Assistant', { exact: true }).click()
  const detail = win.getByTestId('agent-detail')
  await expect(detail).toHaveAttribute('data-agent-id', 'assistant.alice')
  await expect(detail.getByTestId('agent-main-badge')).toHaveText('Main Agent')
  await expect(detail.getByTestId('agent-main-state')).toHaveText('This is the main Agent: it is the first read-and-write Agent created.')
  await expect(detail.getByTestId('agent-set-main')).toHaveCount(0)
  // The main Agent is neither deleted nor made read-only.
  await expect(detail.getByTestId('agent-delete').getByRole('button', { name: 'Delete Agent' })).toBeDisabled()
  await expect(detail.getByTestId('agent-delete-main')).toContainText('Make another Agent the main Agent first, then delete this one.')
  await expect(detail.getByTestId('agent-delete-main-create')).toHaveCount(0)
  await expect(detail.getByTestId('agent-permission-main')).toContainText('The main Agent must read and write.')
  await detail.getByTestId('agent-permission-mode').locator('..').getByRole('combobox').click()
  await expect(page.getByRole('option', { name: 'Read only' })).toHaveAttribute('aria-disabled', 'true')
  await page.keyboard.press('Escape')

  await win.getByText('Reader', { exact: true }).click()
  await expect(detail).toHaveAttribute('data-agent-id', 'reader.alice')
  await expect(detail.getByTestId('agent-main-read-only')).toHaveText('A read-only Agent cannot be the main Agent.')
  await expect(detail.getByTestId('agent-set-main')).toHaveCount(0)

  await win.getByText('Helper', { exact: true }).click()
  await expect(detail).toHaveAttribute('data-agent-id', 'helper.alice')
  await expect(detail.getByTestId('agent-main-badge')).toHaveCount(0)
  await expect(detail.getByTestId('agent-main-state')).toHaveText('The main Agent is BuckyOS Assistant.')
  await detail.getByTestId('agent-set-main').click()
  await expect(detail.getByTestId('agent-main-badge')).toBeVisible()
  await expect(detail.getByTestId('agent-main-state')).toHaveText('This is the main Agent.')

  // The icon follows at once.
  await expect(guide).toHaveAttribute('title', 'Helper')

  await win.getByText('BuckyOS Assistant', { exact: true }).click()
  await expect(detail.getByTestId('agent-main-state')).toHaveText('The main Agent is Helper.')
  await expect(detail.getByTestId('agent-set-main')).toBeVisible()
  await detail.getByTestId('agent-delete').getByRole('button', { name: 'Delete Agent' }).click()
  await detail.getByTestId('agent-delete').getByRole('button', { name: 'Delete Agent' }).click()
  await expect(win.getByText('BuckyOS Assistant', { exact: true })).toHaveCount(0)
})
