import { expect, test, type Page } from '@playwright/test'
import { pickLocal } from '../fixtures/selectDialog'
import { openFromAllApps } from '../fixtures/desktop'

/** The mock control panel (src/api/control_panel_mock.ts) merges this object over its defaults. */
const MOCK_KEY = 'buckyos.mock.control-panel.v1'
const AVATAR_PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEUlEQVR4nGN4VmGDFTEMLQkAN6BmgaudJikAAAAASUVORK5CYII=', 'base64')
const BOT_TOKEN = '123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw'

async function seedMock(page: Page, state: Record<string, unknown>) {
  await page.addInitScript(([key, value]) => {
    if (!window.sessionStorage.getItem('mock-seeded')) {
      window.localStorage.setItem(key, value)
      window.sessionStorage.setItem('mock-seeded', '1')
    }
  }, [MOCK_KEY, JSON.stringify(state)] as const)
}

/** No Agent yet: My Agent is a guide and the next Agent becomes the main Agent. */
const NO_AGENTS = { agents: [] }

async function openAddAgentWizard(page: Page) {
  await openFromAllApps(page, 'users-agents')
  await page.getByTestId('window-users-agents').getByTestId('users-agents-add-agent').click()
  const wizard = page.getByTestId('window-agent-setup')
  await expect(wizard).toBeVisible()
  return wizard
}

async function openGuideWizard(page: Page) {
  await page.getByTestId('desktop-app-agent-guide').click()
  const wizard = page.getByTestId('window-agent-setup')
  await expect(wizard).toBeVisible()
  return wizard
}

async function nextPage(wizard: ReturnType<Page['getByTestId']>) {
  await wizard.getByTestId('agent-setup-next').click()
}

test.describe('Agent setup wizard', () => {
  test.use({ viewport: { width: 1440, height: 900 } })

  test('desktop Jarvis guide: create “小白” and the entry turns into the Agent', async ({ page }) => {
    const consoleErrors: string[] = []
    page.on('console', (message) => { if (message.type() === 'error') consoleErrors.push(message.text()) })
    await seedMock(page, NO_AGENTS)
    await page.goto('/?scenario=normal')

    const guide = page.getByTestId('desktop-app-agent-guide')
    await expect(guide).toHaveAttribute('title', 'My Agent')

    const wizard = await openGuideWizard(page)
    // Step 1a: Jarvis prefill, checked name and DID preview.
    await expect(wizard.getByTestId('agent-setup-name')).toHaveValue('jarvis')
    await expect(wizard.getByTestId('agent-setup-nickname')).toHaveValue('Jarvis')
    await expect(wizard.getByTestId('agent-setup-did')).toHaveText('did:bns:jarvis.alice')
    await wizard.getByTestId('agent-setup-name').fill('xiaobai')
    await expect(wizard.getByTestId('agent-setup-next')).toBeDisabled()
    await expect(wizard.getByTestId('agent-setup-did')).toHaveText('did:bns:xiaobai.alice')
    await wizard.getByTestId('agent-setup-nickname').fill('小白')
    // A picture from this device, through the system picker's "This device" (the Zone case is in object-presentation.spec).
    await wizard.getByTestId('agent-setup-avatar-choose').click()
    await pickLocal(page, { name: 'avatar.png', mimeType: 'image/png', buffer: AVATAR_PNG })
    await expect(wizard.getByText('Your image, cropped to a square.')).toBeVisible()
    await expect(wizard.getByTestId('agent-setup-bio')).toHaveValue(/personal assistant/)
    await wizard.getByRole('button', { name: 'Role supplement' }).click()
    await wizard.getByTestId('agent-setup-role').fill('Answer in Chinese by default.')
    await nextPage(wizard)

    await expect(wizard.getByTestId('agent-setup-owner')).toContainText('alice')
    await expect(wizard.getByTestId('agent-setup-permission-read-write').getByRole('radio')).toBeChecked()
    await expect(wizard.getByTestId('agent-setup-permission-read-only').getByRole('radio')).not.toBeChecked()
    // The first Agent becomes the main Agent, which must read and write.
    await expect(wizard.getByTestId('agent-setup-permission-read-only').getByRole('radio')).toBeDisabled()
    await expect(wizard.getByTestId('agent-setup-permission-main')).toContainText('it becomes your main Agent')
    await expect(wizard.getByTestId('agent-setup-permission')).toContainText('always has read and write access to its own working directory')
    // A Windows host: the Agent runs there by default, natively, without its container.
    await expect(wizard.getByTestId('agent-setup-runtime-host').getByRole('radio')).toBeChecked()
    await expect(wizard.getByTestId('agent-setup-runtime-container').getByRole('radio')).not.toBeChecked()
    await expect(wizard.getByTestId('agent-setup-host-runtime')).toContainText('/home/alice')
    await expect(wizard.getByTestId('agent-setup-sharing')).toContainText('Not supported yet')
    await expect(wizard.getByRole('switch', { name: 'Allow other users to use this Agent' })).toBeDisabled()
    await expect(wizard.getByRole('switch', { name: 'Allow this Agent to join group chats' })).toBeChecked()
    // Social: HomeStation page and automatic sharing are on by default; sharing follows the page.
    const homestation = wizard.getByRole('switch', { name: 'Give this Agent a HomeStation page' })
    const autoShare = wizard.getByRole('switch', { name: 'Share results automatically' })
    await expect(homestation).toBeChecked()
    await expect(autoShare).toBeChecked()
    await homestation.click()
    await expect(autoShare).toBeDisabled()
    await homestation.click()
    await expect(autoShare).toBeEnabled()
    await autoShare.click()
    await expect(autoShare).not.toBeChecked()
    await nextPage(wizard)

    // Step 2: Loader, real template list, update policy, summary.
    await expect(wizard.getByRole('combobox', { name: 'Agent Loader' })).toHaveText('OpenDAN')
    await expect(wizard.getByRole('combobox', { name: 'Agent template' })).toHaveText('Jarvis · Built in')
    await expect(wizard.getByTestId('agent-setup-template-info')).toContainText('0.7.0')
    const autoUpdate = wizard.getByRole('checkbox', { name: 'Apply updates of this template automatically' })
    await expect(autoUpdate).toBeChecked()
    await autoUpdate.uncheck()
    await expect(wizard.getByTestId('agent-setup-autoupdate-warning')).toBeVisible()
    await autoUpdate.check()
    await expect(wizard.getByTestId('agent-setup-required-done')).toContainText('talk to “小白”')
    await expect(wizard.getByTestId('agent-setup-required-done')).not.toContainText('has been created')
    await nextPage(wizard)

    // Step 3: Message Center alone is the default, not a skipped step; Telegram needs the Owner identity; Lark is not supported.
    await expect(wizard.getByRole('heading', { name: 'Message channel' })).toBeVisible()
    await expect(wizard.getByTestId('agent-setup-channel-none').getByRole('radio')).toBeChecked()
    await expect(wizard.getByTestId('agent-setup-identity-missing')).toBeVisible()
    await expect(wizard.getByTestId('agent-setup-channel-telegram').getByRole('radio')).toBeDisabled()
    await expect(wizard.getByTestId('agent-setup-channel-lark').getByRole('radio')).toBeDisabled()
    await expect(wizard.getByTestId('agent-setup-channel-lark')).toContainText('Not supported yet')
    await expect(wizard.getByTestId('agent-setup-skip-channel')).toHaveCount(0)
    await expect(wizard).not.toContainText(/skip|optional/i)
    await expect(wizard.getByTestId('agent-setup-next')).toBeEnabled()
    await nextPage(wizard)

    // Confirmation, then the status panel.
    await expect(wizard.getByTestId('agent-setup-confirm-name')).toHaveText('小白')
    await expect(wizard.getByTestId('agent-setup-confirm-main')).toContainText('This Agent becomes your main Agent')
    await expect(wizard.getByTestId('agent-setup-confirm-channel')).toContainText('Message Center')
    await expect(wizard.getByTestId('agent-setup-confirm-channel')).not.toContainText('None')
    await expect(wizard.getByTestId('agent-setup-confirm-runtime')).toContainText('Alice’s computer')
    await expect(wizard.getByTestId('agent-setup-confirm-permission')).toContainText('Read and write (default)')
    const social = wizard.getByTestId('agent-setup-confirm-social')
    await expect(social.getByText('Give this Agent a HomeStation page').locator('..')).toContainText('Yes')
    await expect(social.getByText('Share results automatically').locator('..')).toContainText('No')
    await wizard.getByTestId('agent-setup-create').click()
    const status = wizard.getByTestId('agent-setup-status')
    await expect(status).toBeVisible()
    await expect(status).toHaveAttribute('data-state', /provisioning|bound/)
    const steps = status.getByTestId('agent-setup-status-steps')
    await expect(steps.locator('[aria-current="step"] .cp-orb')).toBeVisible()
    await expect(steps.locator('.cp-orb')).toHaveAttribute('aria-hidden', 'true')
    expect(await page.evaluate((key) => {
      const state = JSON.parse(window.localStorage.getItem(key) ?? '{}')
      return state.agents.find((agent: { name: string }) => agent.name === 'xiaobai')?.permission_mode
    }, MOCK_KEY)).toBe('read_write')
    expect(await page.evaluate((key) => {
      const state = JSON.parse(window.localStorage.getItem(key) ?? '{}')
      const agent = state.agents.find((agent: { name: string }) => agent.name === 'xiaobai')
      return [agent?.settings.homestation, agent?.settings.auto_share_results, agent?.settings.default_runtime_id, agent?.settings.runtimes?.host?.enabled]
    }, MOCK_KEY)).toEqual([true, false, 'host', true])

    // Closing during creation does not cancel it; the guide reopens this creation's status.
    await page.getByTestId('window-agent-setup').getByRole('button', { name: 'Close' }).first().click()
    await expect(page.getByTestId('window-agent-setup')).toHaveCount(0)
    await expect(page.getByTestId('desktop-app-badge-agent-guide')).toBeVisible()
    await guide.click()
    await expect(page.getByTestId('agent-setup-status')).toBeVisible()
    await expect(page.getByTestId('agent-setup-status-success')).toContainText('“小白” has been created and is ready to use.', { timeout: 15_000 })
    await expect(steps.locator('[aria-current="step"], .cp-orb')).toHaveCount(0)
    await page.getByTestId('agent-setup-close').click()
    await expect(page.getByTestId('window-agent-setup')).toHaveCount(0)

    // The entry now shows the Agent's name and avatar, and opens that Agent.
    await expect(guide).toHaveAttribute('title', '小白')
    await expect(guide.locator('img')).toHaveAttribute('src', /^data:image\/jpeg/)
    await expect(page.getByTestId('desktop-app-badge-agent-guide')).toHaveCount(0)
    await guide.click()
    const users = page.getByTestId('window-users-agents')
    await expect(users.getByTestId('agent-detail')).toHaveAttribute('data-agent-id', 'xiaobai.alice')
    await expect(users.getByTestId('agent-profile')).toContainText('小白')
    await expect(users.getByTestId('agent-role-supplement')).toHaveValue(/Answer in Chinese/)
    expect(consoleErrors).toEqual([])
  })

  test('choosing the container survives reload and creates a container-only Agent', async ({ page }) => {
    await seedMock(page, NO_AGENTS)
    await page.goto('/?scenario=normal')
    let wizard = await openGuideWizard(page)
    await nextPage(wizard)
    await wizard.getByTestId('agent-setup-runtime-container').getByRole('radio').click()
    await expect(wizard.getByTestId('agent-setup-host-runtime')).not.toContainText('/home/alice')
    await page.reload()
    wizard = await openGuideWizard(page)
    await expect(wizard.getByTestId('agent-setup-runtime-container').getByRole('radio')).toBeChecked()
    await nextPage(wizard)
    await nextPage(wizard)
    await nextPage(wizard)
    await expect(wizard.getByTestId('agent-setup-confirm-runtime')).toContainText('The Agent container')
    await wizard.getByTestId('agent-setup-create').click()
    await expect(wizard.getByTestId('agent-setup-status')).toBeVisible()
    expect(await page.evaluate((key) => {
      const state = JSON.parse(window.localStorage.getItem(key) ?? '{}')
      const agent = state.agents.find((item: { name: string }) => item.name === 'jarvis')
      return [agent.settings.default_runtime_id, agent.settings.runtimes]
    }, MOCK_KEY)).toEqual(['container', {}])
  })

  for (const scenario of ['closed', 'uninitialized', 'non-owner'] as const) {
    test(`host access is unavailable for ${scenario}`, async ({ page }) => {
      await seedMock(page, scenario === 'closed' ? {
        ...NO_AGENTS,
        runtime_offers: [{ runtime_id: 'host', kind: 'node', node_id: 'desktop', name: 'Closed host', closed: true, computer: 'none' }],
      } : scenario === 'uninitialized' ? { ...NO_AGENTS, runtime_offers: [] } : {
        account: { user_id: 'bob', user_name: 'Bob', user_type: 'user', did: 'did:bns:bob' },
      })
      await page.goto('/?scenario=normal')
      const wizard = await openGuideWizard(page)
      await nextPage(wizard)
      await expect(wizard.getByTestId('agent-setup-runtime-host')).toHaveCount(0)
      await expect(wizard.getByTestId('agent-setup-host-runtime')).toContainText(scenario === 'closed' ? 'administrator has disabled' : 'No host node is available')
      await expect(wizard.getByTestId('agent-setup-next')).toBeEnabled()
    })
  }

  test('a failed host lookup requires a retry before continuing', async ({ page }) => {
    await seedMock(page, { ...NO_AGENTS, runtime_directory_error: 'runtime directory unavailable' })
    await page.goto('/?scenario=normal')
    const wizard = await openGuideWizard(page)
    await nextPage(wizard)
    await expect(wizard.getByTestId('agent-setup-host-runtime')).toContainText('Host node access could not be checked')
    await expect(wizard.getByTestId('agent-setup-next')).toBeDisabled()
    await page.evaluate((key) => {
      const state = JSON.parse(window.localStorage.getItem(key) ?? '{}')
      delete state.runtime_directory_error
      window.localStorage.setItem(key, JSON.stringify(state))
    }, MOCK_KEY)
    await wizard.getByTestId('agent-setup-host-runtime').getByRole('button', { name: 'Retry' }).click()
    await expect(wizard.getByTestId('agent-setup-runtime-host').getByRole('radio')).toBeChecked()
    await expect(wizard.getByTestId('agent-setup-next')).toBeEnabled()
  })

  test('every open runtime is offered; the Agent page links to Settings and its delete confirmation names the runtimes', async ({ page }) => {
    const device = (id: string, name: string, enabled = true) => ({
      executor_id: id, name, owner_user_id: 'alice', enabled, expires_at_ms: null,
      profiles: { default: { workdir_roots: [`/work/${id}`], ops: ['open_stream', 'describe', 'read', 'query', 'cancel'] } },
    })
    await seedMock(page, { executor_devices: [device('free', 'Build box'), device('busy', 'Mac mini'), device('gone', 'Old box', false)] })
    await page.goto('/?scenario=normal')
    await expect.poll(() => page.evaluate((key) => {
      const state = JSON.parse(window.localStorage.getItem(key) ?? '{}')
      if (!state.agents?.[0]) return false
      state.agents[0].settings.runtimes = { 'exec-busy': { enabled: true, target: { kind: 'executor', executor_id: 'busy' } } }
      window.localStorage.setItem(key, JSON.stringify(state))
      return true
    }, MOCK_KEY)).toBe(true)

    // BuckyOS Assistant stays the main Agent, so the new one can be deleted.
    const wizard = await openAddAgentWizard(page)
    await wizard.getByTestId('agent-setup-name').fill('jarvis')
    await expect(wizard.getByTestId('agent-setup-name-available')).toBeVisible()
    await nextPage(wizard)
    const extras = wizard.getByTestId('agent-setup-extra-runtimes')
    await expect(extras).not.toContainText('Old box')
    await expect(extras.getByTestId('agent-setup-runtime-exec-busy')).toContainText('In use by assistant.alice')
    await expect(extras.getByTestId('agent-setup-runtime-exec-busy').getByRole('checkbox')).toBeDisabled()
    const free = extras.getByTestId('agent-setup-runtime-exec-free')
    await expect(free).toContainText('/work/free · Read only · Desktop access: none')
    await expect(free.getByRole('checkbox')).not.toBeChecked()
    await free.getByRole('checkbox').check()
    await nextPage(wizard)
    await nextPage(wizard)
    await nextPage(wizard)
    await expect(wizard.getByTestId('agent-setup-confirm-runtime')).toContainText('Build box')
    await wizard.getByTestId('agent-setup-create').click()
    await expect(page.getByTestId('agent-setup-status-success')).toBeVisible({ timeout: 15_000 })
    expect(await page.evaluate((key) => {
      const state = JSON.parse(window.localStorage.getItem(key) ?? '{}')
      return state.agents.find((item: { name: string }) => item.name === 'jarvis').settings.runtimes
    }, MOCK_KEY)).toEqual({
      host: { enabled: true, target: { kind: 'node', node_id: 'desktop', node_did: 'did:dev:desktop' } },
      'exec-free': { enabled: true, target: { kind: 'executor', executor_id: 'free' } },
    })
    await page.getByTestId('agent-setup-close').click()

    const users = page.getByTestId('window-users-agents')
    await users.getByText('jarvis', { exact: true }).click()
    const detail = users.getByTestId('agent-detail')
    await expect(detail).toHaveAttribute('data-agent-id', 'jarvis.alice')
    await expect(detail.getByTestId('agent-runtime')).toContainText('Alice’s computer · node · on')
    await expect(detail.getByTestId('agent-runtime')).toContainText('Build box · device · on')
    await detail.getByTestId('agent-delete').getByRole('button', { name: 'Delete Agent' }).click()
    const kept = detail.getByTestId('agent-delete-runtimes')
    await expect(kept).toContainText('.opendan/jarvis.alice/')
    await expect(kept).toContainText('is not removed automatically')
    await expect(kept).toContainText('Alice’s computer (host) · allowed directories: /home/alice')
    await expect(kept).toContainText('Build box (exec-free) · allowed directories: /work/free')
    await detail.getByTestId('agent-delete').getByRole('button', { name: 'Cancel' }).click()

    await detail.getByTestId('agent-runtimes-manage').click()
    const settings = page.getByTestId('window-settings')
    await expect(settings.getByTestId('settings-agent-runtimes')).toBeVisible()
    await expect(settings.getByTestId('settings-runtime-exec-free').getByTestId('settings-runtime-assignment-jarvis.alice')).toContainText('On')
  })

  test('a Linux host defaults to the container and the owner may choose the host', async ({ page }) => {
    await seedMock(page, {
      ...NO_AGENTS,
      runtime_offers: [{
        runtime_id: 'host', kind: 'node', node_id: 'ood1', node_did: 'did:dev:ood1', device_type: 'ood', name: 'ood1',
        os: 'linux', workdir_roots: ['/home/alice'], closed: false, computer: 'none',
      }],
    })
    await page.goto('/?scenario=normal')
    const wizard = await openGuideWizard(page)
    await nextPage(wizard)
    await expect(wizard.getByTestId('agent-setup-runtime-container').getByRole('radio')).toBeChecked()
    await expect(wizard.getByTestId('agent-setup-runtime-host').getByRole('radio')).not.toBeChecked()
    await wizard.getByTestId('agent-setup-runtime-host').getByRole('radio').click()
    await expect(wizard.getByTestId('agent-setup-host-runtime')).toContainText('/home/alice')
    await nextPage(wizard)
    await nextPage(wizard)
    await nextPage(wizard)
    await expect(wizard.getByTestId('agent-setup-confirm-runtime')).toContainText('runs natively there')
    await wizard.getByTestId('agent-setup-create').click()
    await expect(wizard.getByTestId('agent-setup-status')).toBeVisible()
    expect(await page.evaluate((key) => {
      const state = JSON.parse(window.localStorage.getItem(key) ?? '{}')
      return state.agents.find((item: { name: string }) => item.name === 'jarvis').settings.default_runtime_id
    }, MOCK_KEY)).toBe('host')
  })

  test('without a container node the Agent runs on the host, with no choice', async ({ page }) => {
    await seedMock(page, { ...NO_AGENTS, container_available: false })
    await page.goto('/?scenario=normal')
    const wizard = await openGuideWizard(page)
    await nextPage(wizard)
    await expect(wizard.getByTestId('agent-setup-runtime-host')).toHaveCount(0)
    await expect(wizard.getByTestId('agent-setup-host-runtime')).toContainText('No node of this Zone runs containers')
    await expect(wizard.getByTestId('agent-setup-host-runtime')).toContainText('/home/alice')
  })

  test('limited users get no guide and a disabled Add Agent', async ({ page }) => {
    await seedMock(page, { account: { user_id: 'lim', user_name: 'Lim', user_type: 'limited', did: 'did:bns:lim' } })
    await page.goto('/?scenario=normal')
    await expect(page.getByTestId('desktop-app-files')).toBeVisible()
    await expect(page.getByTestId('desktop-app-agent-guide')).toHaveCount(0)
    await openFromAllApps(page, 'users-agents')
    const users = page.getByTestId('window-users-agents')
    const addAgent = users.getByTestId('users-agents-add-agent')
    await expect(addAgent).toHaveAttribute('aria-disabled', 'true')
    // Disabled for this account, it still explains why when pressed.
    await addAgent.click({ force: true })
    await expect(page.getByRole('alert').filter({ hasText: 'Your account type cannot create Agents.' })).toBeVisible()
    await expect(page.getByTestId('window-agent-setup')).toHaveCount(0)
  })

  test('read-only permissions survive a reload and are used to create the Agent', async ({ page }) => {
    await seedMock(page, { step_ms: 250 })
    await page.goto('/?scenario=normal')
    // BuckyOS Assistant is the main Agent, so another one may be read-only.
    let wizard = await openAddAgentWizard(page)
    await wizard.getByTestId('agent-setup-name').fill('reader')
    await expect(wizard.getByTestId('agent-setup-name-available')).toBeVisible()
    await nextPage(wizard)
    await wizard.getByTestId('agent-setup-permission-read-only').getByRole('radio').click()
    await expect(wizard.getByTestId('agent-setup-permission-read-write').getByRole('radio')).not.toBeChecked()

    await page.reload()
    wizard = await openAddAgentWizard(page)
    await expect(wizard.getByTestId('agent-setup-permission-read-only').getByRole('radio')).toBeChecked()
    await expect(wizard.getByTestId('agent-setup-permission-main')).toHaveCount(0)
    await nextPage(wizard)
    await expect(wizard.getByTestId('agent-setup-runtime-summary')).toContainText('Read only')
    await nextPage(wizard)
    await nextPage(wizard)
    const permission = wizard.getByTestId('agent-setup-confirm-permission')
    await expect(permission).toContainText('Read only')
    await expect(permission).toContainText('always has read and write access to its own working directory')
    await expect(wizard.getByTestId('agent-setup-confirm-main')).toHaveCount(0)
    await wizard.getByTestId('agent-setup-create').click()
    await expect(wizard.getByTestId('agent-setup-status-success')).toBeVisible({ timeout: 15_000 })
    expect(await page.evaluate((key) => {
      const state = JSON.parse(window.localStorage.getItem(key) ?? '{}')
      return state.agents.find((agent: { name: string }) => agent.name === 'reader')?.permission_mode
    }, MOCK_KEY)).toBe('read_only')
  })

  test('Telegram needs the Owner identity; it is added on the profile and re-checked without losing the draft', async ({ page }) => {
    await seedMock(page, { ...NO_AGENTS, step_ms: 250 })
    await page.goto('/?scenario=normal')
    const wizard = await openGuideWizard(page)
    await wizard.getByTestId('agent-setup-name').fill('tgbot')
    await expect(wizard.getByTestId('agent-setup-name-available')).toBeVisible()
    await nextPage(wizard)
    await nextPage(wizard)
    await expect(wizard.getByRole('combobox', { name: 'Agent template' })).toBeVisible()
    await nextPage(wizard)

    await expect(wizard.getByTestId('agent-setup-telegram-identity')).toHaveText('Owner identity missing')
    await wizard.getByRole('button', { name: 'Open my profile' }).click()
    const users = page.getByTestId('window-users-agents')
    const social = users.getByTestId('social-accounts')
    await social.getByRole('button', { name: 'Add Telegram' }).click()
    await page.getByTestId('social-telegram-id').fill('@me')
    await expect(page.getByText('A Telegram user ID contains digits only.')).toBeVisible()
    await page.getByTestId('social-telegram-id').fill('424242424')
    await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click()
    await expect(social.locator('[data-platform="telegram"]')).toContainText('424242424')

    await page.getByTestId('window-drag-agent-setup').click()
    await expect(wizard.getByTestId('agent-setup-telegram-identity')).toHaveText('Owner identity configured')
    await wizard.getByTestId('agent-setup-channel-telegram').getByRole('radio').click()
    await expect(wizard.getByTestId('agent-setup-next')).toBeDisabled()
    await wizard.getByTestId('agent-setup-bot-token').fill('not-a-token')
    await expect(wizard.getByText('This does not look like a Telegram bot token.')).toBeVisible()
    await wizard.getByTestId('agent-setup-bot-token').fill(BOT_TOKEN)
    await expect(wizard.getByTestId('agent-setup-channel-status')).toContainText('Filled in')
    await nextPage(wizard)

    const channel = wizard.getByTestId('agent-setup-confirm-channel')
    await expect(channel).toContainText('Telegram')
    await expect(channel).toContainText('Bot Token filled in (hidden)')
    await expect(wizard).not.toContainText(BOT_TOKEN)
    await wizard.getByTestId('agent-setup-create').click()
    await expect(wizard.getByTestId('agent-setup-status-success')).toBeVisible({ timeout: 15_000 })
    await expect(wizard.getByTestId('agent-setup-status-channel')).toContainText('Channel bound')
  })

  test('a failed channel binding can be finished without the channel', async ({ page }) => {
    await seedMock(page, { ...NO_AGENTS, step_ms: 250, user_bindings: [{ platform: 'telegram', account_id: '4242424242' }] })
    await page.goto('/?scenario=normal')
    const wizard = await openGuideWizard(page)
    await wizard.getByTestId('agent-setup-name').fill('tgfail')
    await expect(wizard.getByTestId('agent-setup-name-available')).toBeVisible()
    await nextPage(wizard)
    await nextPage(wizard)
    await nextPage(wizard)
    await wizard.getByTestId('agent-setup-channel-telegram').getByRole('radio').click()
    await wizard.getByTestId('agent-setup-bot-token').fill('123456789:FAILdqTcvCH1vGWJxfSeofSAs0K5PALDsaw')
    await nextPage(wizard)
    await wizard.getByTestId('agent-setup-create').click()
    const failure = wizard.getByTestId('agent-setup-status-failure')
    await expect(failure).toContainText('binding the Telegram channel failed', { timeout: 15_000 })
    await expect(wizard.locator('[data-step="tunnel"]')).toHaveAttribute('data-phase', 'failed')
    await expect(wizard.getByTestId('agent-setup-tunnel-reason')).toContainText('Bot Token is invalid')
    await wizard.getByRole('button', { name: 'Finish without binding the channel' }).click()
    await expect(wizard.getByTestId('agent-setup-status-success')).toBeVisible({ timeout: 15_000 })
    await expect(wizard.locator('[data-step="tunnel"]')).toHaveAttribute('data-phase', 'skipped')
  })

  test('a failed creation can be cancelled and the draft comes back', async ({ page }) => {
    await seedMock(page, { ...NO_AGENTS, step_ms: 250 })
    await page.goto('/?scenario=normal')
    const wizard = await openGuideWizard(page)
    await wizard.getByTestId('agent-setup-name').fill('fail-runtime')
    await expect(wizard.getByTestId('agent-setup-name-available')).toBeVisible()
    await wizard.getByTestId('agent-setup-nickname').fill('Broken')
    await nextPage(wizard)
    await nextPage(wizard)
    await nextPage(wizard)
    await nextPage(wizard)
    await wizard.getByTestId('agent-setup-create').click()
    await expect(wizard.getByTestId('agent-setup-status-failure')).toBeVisible({ timeout: 15_000 })
    await expect(wizard.getByTestId('agent-setup-status-error')).toContainText('image pull timed out')
    await expect(page.getByTestId('desktop-app-badge-agent-guide')).toBeVisible()
    await wizard.getByRole('button', { name: 'Cancel creation' }).click()
    await wizard.getByTestId('agent-setup-discard-confirm').getByRole('button', { name: 'Cancel creation' }).click()
    await expect(wizard.getByTestId('agent-setup-confirm-name')).toHaveText('Broken')
    await expect(page.getByTestId('desktop-app-badge-agent-guide')).toHaveCount(0)
  })

  test('the draft survives a reload and templates refresh after a CLI install', async ({ page }) => {
    await seedMock(page, NO_AGENTS)
    await page.goto('/?scenario=normal')
    let wizard = await openGuideWizard(page)
    await wizard.getByTestId('agent-setup-name').fill('keeper')
    await wizard.getByTestId('agent-setup-nickname').fill('Keeper')
    await expect(wizard.getByTestId('agent-setup-name-available')).toBeVisible()
    await nextPage(wizard)
    await nextPage(wizard)
    await expect(wizard.getByRole('combobox', { name: 'Agent template' })).toHaveText('Jarvis · Built in')

    await page.reload()
    wizard = await openGuideWizard(page)
    await expect(wizard.getByRole('combobox', { name: 'Agent template' })).toBeVisible()
    await page.evaluate((key) => {
      const state = JSON.parse(window.localStorage.getItem(key) ?? '{}')
      state.templates = [...state.templates, {
        template_id: 'installed:coder.example', source: 'installed', app_id: 'coder.example', app_did: 'did:bns:coder.example',
        name: 'coder', show_name: 'Coder', description: 'Writes and reviews code.', version: '1.2.0', icon: null, loader: 'opendan', is_default: false,
      }]
      window.localStorage.setItem(key, JSON.stringify(state))
    }, MOCK_KEY)
    await expect(wizard.getByTestId('agent-setup-install-template')).toContainText('Install another template')
    await wizard.getByRole('button', { name: 'Refresh template list' }).click()
    await wizard.getByRole('button', { name: 'Manage templates' }).click()
    await expect(wizard.getByTestId('agent-template-list')).toContainText('Coder')
    await expect(wizard.locator('[data-template-id="installed:coder.example"]')).toContainText('Not used by any Agent')
    await wizard.getByRole('combobox', { name: 'Agent template' }).click()
    await page.getByRole('option', { name: 'Coder · Installed by me' }).click()
    await expect(wizard.getByTestId('agent-setup-template-info')).toContainText('Writes and reviews code.')
    await wizard.getByRole('button', { name: 'Back' }).click()
    await wizard.getByRole('button', { name: 'Back' }).click()
    await expect(wizard.getByTestId('agent-setup-name')).toHaveValue('keeper')
    await expect(wizard.getByTestId('agent-setup-nickname')).toHaveValue('Keeper')
    await expect(wizard.getByTestId('agent-setup-bio')).toHaveValue('Writes and reviews code.')
  })

  test('from the guide an untaken suggestion replaces a taken “jarvis”', async ({ page }) => {
    await seedMock(page, { ...NO_AGENTS, user_names: ['alice', 'bob', 'jarvis'] })
    await page.goto('/?scenario=normal')
    const wizard = await openGuideWizard(page)
    await expect(wizard.getByTestId('agent-setup-name')).toHaveValue('alice-jarvis')
    await expect(wizard.getByTestId('agent-setup-did')).toHaveText('did:bns:alice-jarvis.alice')
    await expect(wizard.getByTestId('agent-setup-nickname')).toHaveValue('Jarvis')
  })

  test('a name taken before submit sends the user back to the user name, keeping the rest', async ({ page }) => {
    await seedMock(page, NO_AGENTS)
    await page.goto('/?scenario=normal')
    const wizard = await openGuideWizard(page)
    await wizard.getByTestId('agent-setup-name').fill('racer')
    await wizard.getByTestId('agent-setup-nickname').fill('Racer')
    await expect(wizard.getByTestId('agent-setup-name-available')).toBeVisible()
    await nextPage(wizard)
    await nextPage(wizard)
    await nextPage(wizard)
    await nextPage(wizard)
    await page.evaluate((key) => {
      const state = JSON.parse(window.localStorage.getItem(key) ?? '{}')
      state.user_names = [...(state.user_names ?? ['alice']), 'racer']
      window.localStorage.setItem(key, JSON.stringify(state))
    }, MOCK_KEY)
    await wizard.getByTestId('agent-setup-create').click()
    await expect(wizard.getByTestId('agent-setup-name-conflict')).toBeVisible()
    await expect(wizard.getByTestId('agent-setup-name')).toHaveValue('racer')
    await expect(wizard.getByTestId('agent-setup-name-unavailable')).toContainText('alice-racer')
    await expect(wizard.getByTestId('agent-setup-nickname')).toHaveValue('Racer')
    await expect(wizard.getByTestId('agent-setup-next')).toBeDisabled()
  })

  test('BuckyOS Desktop Lite runs one Agent: Add Agent explains the taken run slot', async ({ page }) => {
    await seedMock(page, { edition: 'lite' })
    await page.goto('/?scenario=normal')
    await openFromAllApps(page, 'users-agents')
    await page.getByTestId('window-users-agents').getByTestId('users-agents-add-agent').click()
    const wizard = page.getByTestId('window-agent-setup')
    await expect(wizard.getByTestId('agent-setup-slot-occupied')).toContainText('assistant.alice')
    await expect(wizard.getByTestId('agent-setup-name')).toHaveCount(0)
  })

  test('Add Agent uses the same wizard; a taken name offers the Owner-prefixed suggestion', async ({ page }) => {
    await page.goto('/?scenario=normal')
    await openFromAllApps(page, 'users-agents')
    await page.getByTestId('window-users-agents').getByTestId('users-agents-add-agent').click()
    const wizard = page.getByTestId('window-agent-setup')
    await expect(wizard.getByTestId('agent-setup-name')).toHaveValue('')
    await expect(wizard.getByTestId('agent-setup-nickname')).toHaveValue('')
    await wizard.getByTestId('agent-setup-name').fill('assistant')
    await expect(wizard.getByTestId('agent-setup-name-unavailable')).toContainText('An Agent already has this name.')
    await wizard.getByRole('button', { name: 'alice-assistant' }).click()
    await expect(wizard.getByTestId('agent-setup-did')).toHaveText('did:bns:alice-assistant.alice')
    await wizard.getByTestId('agent-setup-name').fill('Bad_Name')
    await expect(wizard.getByTestId('agent-setup-name')).toHaveValue('bad_name')
    await expect(wizard.getByText('Use 1–63 lowercase letters, digits or hyphens')).toBeVisible()
    await expect(wizard.getByTestId('agent-setup-next')).toBeDisabled()
  })
})

test.describe('Agent details and group chats', () => {
  test.use({ viewport: { width: 1440, height: 900 } })

  test('a pinned Agent moves to the new template after the change summary; its setup is edited in place', async ({ page }) => {
    await seedMock(page, {
      templates: [
        {
          template_id: 'bundled:jarvis.buckyos.bns.did', source: 'bundled', app_id: 'jarvis.buckyos.bns.did', app_did: 'did:bns:jarvis.buckyos',
          name: 'jarvis', show_name: 'Jarvis', description: '', version: '0.7.1', icon: null, loader: 'opendan', is_default: true,
        },
        {
          template_id: 'installed:coder.example', source: 'installed', app_id: 'coder.example', app_did: 'did:bns:coder.example',
          name: 'coder', show_name: 'Coder', description: '', version: '1.2.0', icon: null, loader: 'opendan', is_default: false,
        },
      ],
    })
    await page.goto('/?scenario=normal')
    await openFromAllApps(page, 'users-agents')
    const users = page.getByTestId('window-users-agents')
    await users.getByText('BuckyOS Assistant', { exact: true }).click()
    const card = users.getByTestId('agent-template')
    await expect(card.getByTestId('agent-template-update-state')).toContainText('Version 0.7.1 of the template is available.')
    await card.getByRole('switch', { name: 'Follow template updates' }).click()
    await expect(card.getByRole('switch', { name: 'Follow template updates' })).not.toBeChecked()

    await card.getByTestId('agent-template-update').click()
    const plan = card.getByTestId('agent-template-plan')
    await expect(plan.getByTestId('agent-template-plan-added')).toContainText('cmd_skills/release_notes/SKILL.md')
    await expect(plan.getByTestId('agent-template-plan-updated')).toContainText('the Agent’s own values kept: runtime.language')
    await expect(plan.getByTestId('agent-template-plan-kept')).toContainText('role.md')
    await expect(plan.getByTestId('agent-template-plan-removed')).toContainText('cmd_skills/legacy/SKILL.md')
    await plan.getByTestId('agent-template-plan-confirm').click()
    await expect(card).toContainText('Updating: the Agent restarts once its App is rebuilt.')
    await expect(card.getByTestId('agent-template-update-state')).toContainText('The Agent is on the current version of its template.')

    await card.getByTestId('agent-role-supplement').fill('Answer in Japanese.')
    await card.getByRole('button', { name: 'Save', exact: true }).click()
    await expect(card).toContainText('Saved')

    // The library: who uses what; a template in use is not offered for deletion.
    await users.getByTestId('users-agents-agent-templates').click()
    const library = users.getByTestId('agent-templates-page')
    await expect(library.locator('[data-template-id="bundled:jarvis.buckyos.bns.did"]')).toContainText('BuckyOS Assistant (pinned at 0.7.1)')
    await expect(library.locator('[data-template-id="installed:coder.example"]')).toContainText('Not used by any Agent')
    await expect(library.locator('[data-template-id="bundled:jarvis.buckyos.bns.did"]').getByRole('button', { name: 'Delete' })).toHaveCount(0)
    await expect(library.locator('[data-template-id="installed:coder.example"]').getByRole('button', { name: 'Delete' })).toBeVisible()
  })

  test('details toggle group chats, MessageHub explains a disabled Agent, and delete asks in the page', async ({ page }) => {
    await page.goto('/?scenario=normal')
    await page.getByTestId('desktop-app-messagehub').click()
    const hub = page.getByTestId('window-messagehub')
    await hub.getByTestId('hub-create-menu').click()
    await hub.getByTestId('new-group').click()
    const form = hub.getByTestId('create-group-form')
    await form.getByRole('searchbox', { name: 'Search people' }).fill('Bucky')
    await form.getByRole('button', { name: 'BuckyOS Assistant', exact: true }).click()
    await form.getByRole('button', { name: 'Create group', exact: true }).click()
    await expect(form.getByRole('alert')).toContainText('not allowed to join group chats')
    await form.getByTestId('agent-group-settings-link').click()

    const users = page.getByTestId('window-users-agents')
    const detail = users.getByTestId('agent-detail')
    await expect(detail).toHaveAttribute('data-agent-id', 'assistant.alice')
    const group = detail.getByRole('switch', { name: 'Allow this Agent to join group chats' })
    await expect(group).not.toBeChecked()
    await group.click()
    await expect(group).toBeChecked()

    await page.getByTestId('window-drag-messagehub').click()
    await form.getByRole('button', { name: 'Create group', exact: true }).click()
    await expect(form).toHaveCount(0)

    await hub.getByRole('button', { name: 'Close' }).first().click()
    // The only Agent is the main Agent: it cannot be deleted; a new one has to replace it first.
    const remove = detail.getByTestId('agent-delete')
    await expect(remove.getByRole('button', { name: 'Delete Agent' })).toBeDisabled()
    await expect(remove.getByTestId('agent-delete-main')).toContainText('To replace it, create a new Agent and make it the main Agent, then delete this one.')
    await remove.getByTestId('agent-delete-main-create').click()
    await expect(page.getByTestId('window-agent-setup')).toBeVisible()
  })
})
