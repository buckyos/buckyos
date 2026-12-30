import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from '../fixtures/desktop'

/**
 * Managing an installed App in the App Service prototype (PIKG TODO U5, U12, I6, I9, M5, M7, §3.7): restart, the
 * deployment facts, checking for and starting an upgrade, going back to the kept version, uninstalling with a data
 * choice, the garden warning, the revoked notice, the administrator rule, and the packages the user published.
 */

const ALICE_HA = 'home-assistant.buckyos.bns.did@alice'
const ALICE_RELAY = 'nostr-relay.buckyos.bns.did@alice'
const ALICE_DASHBOARD = 'home-dashboard.buckyos.bns.did@alice'
const BOB_RELAY = 'nostr-relay.buckyos.bns.did@bob'

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    if (!sessionStorage.getItem('app-manage-test')) {
      localStorage.clear()
      sessionStorage.setItem('app-manage-test', '1')
    }
    if (!localStorage.getItem('buckyos.prototype.locale.v1')) localStorage.setItem('buckyos.prototype.locale.v1', 'en')
  })
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  page.on('console', (msg) => { if (msg.type() === 'error') errors.push(msg.text()) })
  page.on('request', (req) => { if (req.url().includes('/kapi/')) errors.push(req.url()) })
  await page.exposeFunction('manageErrors', () => errors)
})

test.afterEach(async ({ page }) => {
  if (!page.isClosed()) expect(await page.evaluate(() => (window as unknown as { manageErrors: () => Promise<string[]> }).manageErrors())).toEqual([])
})

async function openApp(page: Page, query = '') {
  await page.goto(`/?scenario=normal${query}`)
  await openFromAllApps(page, 'app-service')
  await expect(page.getByRole('heading', { name: 'App Service', exact: true })).toBeVisible()
}

async function openDetail(page: Page, id: string, query = '') {
  await openApp(page, query)
  await page.getByTestId(`app-service-card-${id}`).click()
  await expect(page.getByTestId('app-service-manage')).toBeVisible()
}

async function authorize(page: Page, confirm: string) {
  const dialog = page.getByRole('dialog').filter({ has: page.getByLabel('Password', { exact: true }) })
  await dialog.getByLabel('Password', { exact: true }).fill('prototype-admin')
  await dialog.getByRole('button', { name: confirm, exact: true }).click()
}

test('system service settings require confirmation and sudo, and can be reversed', async ({ page }) => {
  await openApp(page)
  const services = page.getByTestId('app-service-system')
  const homestation = services.getByTestId('app-service-system-homestation')
  await expect(homestation).toContainText('Enabled')
  await expect(services.getByRole('listitem')).toHaveCount(6)
  for (const id of ['scheduler', 'kmsg', 'workflow', 'control-panel', 'nfs-server']) {
    await expect(services.getByTestId(`app-service-system-${id}`)).toHaveCount(0)
  }
  await services.getByRole('button', { name: 'Disable homestation', exact: true }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toContainText('Disable homestation for this Zone?')
  await expect(dialog).toContainText('Data and settings are kept')
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(homestation).toContainText('Enabled')
  await homestation.getByRole('button', { name: 'Disable' }).click()
  await dialog.getByRole('button', { name: 'Disable', exact: true }).click()
  await expect(homestation).toContainText('Enabled')
  await authorize(page, 'Disable')
  await expect(homestation).toContainText('Disabled')
  await expect(services.getByTestId('app-service-system-aicc')).toContainText('Enabled')
  await services.getByRole('button', { name: 'Enable homestation', exact: true }).click()
  await dialog.getByRole('button', { name: 'Enable', exact: true }).click()
  await expect(homestation).toContainText('Enabled')
})

test('restart goes through stop and start, and the deployment facts are shown apart', async ({ page }) => {
  await openDetail(page, ALICE_RELAY)
  const deployment = page.getByTestId('app-service-deployment')
  await expect(deployment.getByTestId('app-service-deployment-configPublished')).toHaveAttribute('data-value', 'true')
  await expect(deployment.getByTestId('app-service-deployment-deployed')).toHaveAttribute('data-value', 'true')
  await expect(deployment.getByTestId('app-service-deployment-healthy')).toHaveAttribute('data-value', 'true')
  await expect(deployment.getByTestId('app-service-deployment-node')).toContainText('home-server')

  await page.getByRole('button', { name: 'Restart', exact: true }).click()
  await expect(page.getByTestId('app-service-runtime-status')).toHaveText('Stopping')
  await expect(page.getByTestId('app-service-runtime-status')).toHaveText('Installed · starting')
  await expect(page.getByTestId('app-service-runtime-status')).toHaveText('Running normally')
})

test('an upgrade is checked here and confirmed in the installer, with its new permissions', async ({ page }) => {
  await openDetail(page, ALICE_HA)
  const upgrade = page.getByTestId('app-service-manage-upgrade')
  await upgrade.getByTestId('app-service-upgrade-check').click()
  await expect(upgrade.getByTestId('app-service-upgrade-state')).toHaveAttribute('data-state', 'PERMISSION_RECONFIRM_REQUIRED')
  await expect(upgrade).toContainText('Version 29.0.0 is available.')
  await expect(upgrade.getByTestId('app-service-upgrade-permissions')).toContainText('msg-center/notify (write)')
  // Home Assistant is stopped: nothing is interrupted.
  await expect(upgrade.getByTestId('app-service-upgrade-interrupted')).toHaveCount(0)
  await upgrade.getByTestId('app-service-upgrade-start').click()
  await expect(page.getByTestId('app-installer-dialog')).toBeVisible()
})

test('upgrading a running service says it is interrupted; an App that is up to date says so', async ({ page }) => {
  await openDetail(page, 'opendan.buckyos.bns.did@alice')
  await page.getByTestId('app-service-upgrade-check').click()
  await expect(page.getByTestId('app-service-upgrade-state')).toHaveAttribute('data-state', 'UPDATE_AVAILABLE')
  await expect(page.getByTestId('app-service-upgrade-interrupted')).toBeVisible()
  await page.getByRole('button', { name: 'Back to applications' }).click()
  await page.getByTestId(`app-service-card-${ALICE_DASHBOARD}`).click()
  await page.getByTestId('app-service-upgrade-check').click()
  await expect(page.getByTestId('app-service-upgrade-state')).toHaveText('This is the latest version.')
})

test('back to the kept version says its data is not rolled back and runs as a task', async ({ page }) => {
  await openDetail(page, ALICE_RELAY)
  const row = page.getByTestId('app-service-manage-rollback')
  await expect(row).toContainText('Back to version 1.1.0')
  await expect(row).toContainText('App data is not rolled back.')
  await row.getByTestId('app-service-rollback').click()
  await expect(page.getByRole('dialog')).toContainText('Its data is not rolled back')
  await page.getByTestId('app-service-rollback-confirm').click()
  await authorize(page, 'Go back')
  const operation = page.getByTestId('app-service-operation')
  await expect(operation).toHaveAttribute('data-state', 'running')
  await expect(operation).toHaveAttribute('data-state', 'succeeded')
  await expect(page.getByTestId('app-service-manage-rollback')).toHaveCount(0)
})

test('uninstalling asks what happens to the data and needs the administrator password', async ({ page }) => {
  await openDetail(page, ALICE_HA)
  await page.getByTestId('app-service-uninstall').click()
  const dialog = page.getByTestId('app-service-uninstall-dialog')
  await expect(dialog.getByTestId('app-service-uninstall-retain')).toHaveAttribute('aria-checked', 'true')
  await expect(dialog.getByTestId('app-service-uninstall-garden')).toHaveCount(0)
  await dialog.getByTestId('app-service-uninstall-delete').click()
  await expect(dialog.getByTestId('app-service-uninstall-delete')).toHaveAttribute('aria-checked', 'true')
  await dialog.getByTestId('app-service-uninstall-confirm').click()
  await authorize(page, 'Uninstall')
  const operation = page.getByTestId('app-service-operation')
  await expect(operation).toHaveAttribute('data-kind', 'uninstall')
  await expect(operation).toHaveAttribute('data-state', 'succeeded')
  await expect(operation).toContainText('Uninstalled.')
})

test('uninstalling a secret garden warns that its grant goes too', async ({ page }) => {
  await openDetail(page, ALICE_DASHBOARD, '&appServiceScenario=garden')
  await page.getByTestId('app-service-uninstall').click()
  await expect(page.getByTestId('app-service-uninstall-garden')).toContainText('secret garden')
  await page.getByRole('dialog').getByRole('button', { name: 'Cancel', exact: true }).click()
  await expect(page.getByTestId('app-service-uninstall-dialog')).toHaveCount(0)
})

test('a revoked App is explained on its page and keeps running', async ({ page }) => {
  await openDetail(page, ALICE_RELAY, '&appServiceScenario=revoked-doc')
  await expect(page.getByTestId('app-service-revoked')).toContainText('The publisher revoked this App')
  await expect(page.getByTestId('app-service-runtime-status')).toHaveText('Running normally')
})

test('someone who is not an administrator sees the administrator actions disabled, with the reason', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('buckyos.app-service.context.v4', JSON.stringify({ zone_id: 'prototype-zone', user_id: 'bob', role: 'user' })))
  await openDetail(page, BOB_RELAY)
  await expect(page.getByTestId('app-service-manage-admin-only')).toHaveText('Only a Zone administrator can do this.')
  await expect(page.getByTestId('app-service-upgrade-check')).toBeDisabled()
  await expect(page.getByTestId('app-service-reconfigure')).toBeDisabled()
  await expect(page.getByTestId('app-service-uninstall')).toBeDisabled()
  await page.getByRole('button', { name: 'Back to applications' }).click()
  await expect(page.getByTestId('app-service-system')).toHaveCount(0)
  await page.getByTestId('app-service-open-shelf').click()
  await expect(page.getByTestId('app-service-shelf-share').first()).toBeDisabled()
})

test('my published packages: listed with type, version and size; unpublishing asks first', async ({ page }) => {
  await openApp(page)
  await page.getByTestId('app-service-open-shelf').click()
  const items = page.getByTestId('app-service-shelf-item')
  await expect(items).toHaveCount(2)
  await expect(items.first()).toContainText('Home Dashboard')
  await expect(items.first()).toContainText('Web app · Version 0.8.4')
  // The version the App DID names (notepads/shelf-publish-app-did-todo.md §2.6), and only that one.
  await expect(items.first().getByTestId('app-service-shelf-did-current')).toHaveText('Current published version')
  await expect(items.nth(1).getByTestId('app-service-shelf-did-current')).toHaveCount(0)
  await expect(page.getByTestId('app-service-shelf-publish')).toBeEnabled()
  await items.nth(1).getByRole('button', { name: 'Unpublish' }).click()
  await expect(page.getByRole('dialog')).toContainText('disables all links to this version. Installed copies stay in place.')
  await page.getByTestId('app-service-shelf-confirm-unpublish').click()
  await authorize(page, 'Unpublish')
  await expect(items).toHaveCount(1)
})

test('installation links stay with one shelf entry, can be copied and revoked individually, and expire', async ({ page }, testInfo) => {
  await page.clock.install()
  await page.addInitScript(() => {
    let copied = ''
    Object.defineProperty(navigator, 'clipboard', { value: {
      writeText: async (text: string) => { copied = text },
      readText: async () => copied,
    } })
  })
  await openApp(page)
  await page.getByTestId('app-service-open-shelf').click()
  const share = page.getByTestId('app-service-shelf-share')
  const panel = page.getByTestId('app-service-shelf-links')
  const links = panel.getByTestId('app-service-shelf-link')
  await expect(panel).toHaveCount(0)
  await share.first().click()
  await expect(panel).toContainText('Anyone with the link can download version 0.8.4')
  await expect(panel).toContainText('No links for this version yet')
  const expiry = panel.getByRole('combobox')
  await expect(expiry).toHaveValue('7')
  await expect(expiry.getByRole('option')).toHaveCount(3)
  const create = panel.getByRole('button', { name: 'Create install link' })
  await create.click()
  await expect(links).toHaveCount(0)
  await authorize(page, 'Create install link')
  await expect(links).toHaveCount(1)
  const url = await links.getByRole('textbox').inputValue()
  expect(url).toMatch(/^https:\/\/share\.alice\.example\/s\/[\w-]{43}$/)
  await links.getByRole('button', { name: 'Copy link' }).click()
  await expect(links).toContainText('Copied')
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(url)
  await share.nth(1).click()
  await expect(panel).toContainText('No links for this version yet')
  await share.first().click()
  await expect(links.getByRole('textbox')).toHaveValue(url)
  await expiry.selectOption('1')
  await create.click()
  await expect(links).toHaveCount(2)
  await expect(links.first().getByRole('textbox')).not.toHaveValue(url)
  await panel.scrollIntoViewIfNeeded()
  await page.screenshot({ path: testInfo.outputPath('shelf-links.png') })
  await links.last().getByRole('button', { name: 'Revoke link' }).click()
  await links.last().getByRole('button', { name: 'Cancel' }).click()
  await expect(links.last().getByRole('textbox')).toHaveValue(url)
  await links.last().getByRole('button', { name: 'Revoke link' }).click()
  await panel.getByTestId('app-service-shelf-confirm-revoke').click()
  await expect(links.last()).toHaveAttribute('data-status', 'stopped')
  await expect(links.last().getByRole('textbox')).toHaveCount(0)
  await expect(links.first()).toHaveAttribute('data-status', 'active')
  await page.clock.fastForward(86_401_000)
  await expect(links.first()).toHaveAttribute('data-status', 'expired')
  await expect(panel.getByRole('textbox')).toHaveCount(0)
  await panel.getByRole('button', { name: 'Refresh' }).click()
  await expect(links.first()).toHaveAttribute('data-status', 'expired')
  await expect(links.last()).toHaveAttribute('data-status', 'stopped')
})

test('refresh recovers from an unavailable shelf package and a missing share host still allows revocation', async ({ page }) => {
  await openApp(page)
  await page.getByTestId('app-service-open-shelf').click()
  await page.evaluate(async () => {
    const path = '/src/app/app-service/data/mock.ts'
    const { mockManagement: { shelf } } = await import(path)
    const url = 'https://share.alice.example/s/example'
    shelf.listShares = async () => {
      if (!sessionStorage.getItem('shelf-package-available')) {
        throw new Error('shelf_package_unavailable: this version is no longer on your shelf')
      }
      const createdAt = Math.floor(Date.now() / 1000)
      const link = { createdAt, expiresAt: createdAt + 604800, status: 'active' }
      return [{ ...link, shareId: 'a', url: null }, { ...link, shareId: 'b', url }]
    }
    shelf.revokeShare = async () => {}
    Object.defineProperty(navigator, 'clipboard', { value: undefined })
    document.execCommand = () => false
  })
  await page.getByTestId('app-service-shelf-share').first().click()
  const panel = page.getByTestId('app-service-shelf-links')
  await expect(panel.getByRole('alert')).toContainText('This package version is no longer available')
  await page.evaluate(() => sessionStorage.setItem('shelf-package-available', 'true'))
  await panel.getByRole('button', { name: 'Refresh' }).click()
  const links = panel.getByTestId('app-service-shelf-link')
  await expect(links.first()).toContainText('Share links are not set up on this server')
  await expect(links.first().getByRole('button', { name: 'Copy link' })).toBeDisabled()
  await links.first().getByRole('button', { name: 'Revoke link' }).click()
  await panel.getByTestId('app-service-shelf-confirm-revoke').click()
  await authorize(page, 'Revoke link')
  await expect(links.first()).toHaveAttribute('data-status', 'stopped')
  await links.last().getByRole('button', { name: 'Copy link' }).click()
  await expect(panel.getByRole('alert')).toContainText('Could not copy')
  await expect(links.last().getByRole('textbox')).toBeVisible()
})

async function openManagementHarness(page: Page) {
  await page.route('**/manage-harness', (route) => route.fulfill({ contentType: 'text/html', body: '<!doctype html><title>Manage</title>' }))
  await page.route('**/src/app/app-service/data/real.ts*', async (route) => {
    const response = await route.fetch()
    const body = (await response.text()).replace(/import\s*\{\s*callRpc\s*\}\s*from\s*[^;]+;/, 'const { callRpc } = globalThis.managementStub;')
    await route.fulfill({ response, body })
  })
  await page.goto('/manage-harness')
}

test('system service RPCs keep sudo on writes and verify the saved service and setting', async ({ page }) => {
  await openManagementHarness(page)
  const results = await page.evaluate(async () => {
    const calls: unknown[] = []
    const off = { service_id: 'homestation', enabled: false }
    const answers = [{ services: [off] }, { ...off, enabled: true }, off, { ...off, service_id: 'aicc' }]
    ;(globalThis as unknown as { managementStub: unknown }).managementStub = {
      callRpc: async (...args: unknown[]) => {
        calls.push(args)
        return { data: answers.shift(), error: null }
      },
    }
    const modulePath = '/src/app/app-service/data/real.ts'
    const { realManagement: { systemServices } } = await import(modulePath)
    const list = await systemServices.list()
    const save = () => systemServices.setEnabled('homestation', true, { sessionToken: 'test-sudo' })
    await save()
    const errors = await Promise.allSettled([save(), save()])
    return { list, calls, errors: errors.map((item) => item.status) }
  })
  expect(results.list).toEqual([{ serviceId: 'homestation', enabled: false }])
  expect(results.calls.slice(0, 2)).toEqual([
    ['system.services.list', {}, {}],
    ['system.services.set_enabled', { service_id: 'homestation', enabled: true }, { sessionToken: 'test-sudo' }],
  ])
  expect(results.errors).toEqual(['rejected', 'rejected'])
})

test('shelf RPCs use the content ID, authorize mutations and reject missing link data', async ({ page }) => {
  await openManagementHarness(page)
  const results = await page.evaluate(async () => {
    const calls: unknown[] = []
    const share = { share_id: 'link-a', created_at: 123, expires_at: 604923, status: 'active', url: 'https://share.alice.example/s/example' }
    const answers = [{ share }, { items: [share, { ...share, share_id: 'link-b', status: 'stopped' }, { ...share, share_id: 'link-c', url: null }] }, { ok: true }, { share: { ...share, url: null } }, { ok: false }]
    ;(globalThis as unknown as { managementStub: unknown }).managementStub = {
      callRpc: async (...args: unknown[]) => {
        calls.push(args)
        return { data: answers.shift(), error: null }
      },
    }
    const modulePath = '/src/app/app-service/data/real.ts'
    const { realManagement: { shelf } } = await import(modulePath)
    const auth = { sessionToken: 'test-sudo' }
    const created = await shelf.createShare('content-a', 604800, auth)
    const listed = await shelf.listShares('content-a')
    await shelf.revokeShare('content-a', created.shareId, auth)
    const errors = await Promise.allSettled([shelf.createShare('content-a', 86400, auth), shelf.revokeShare('content-a', 'link-b', auth)])
    return { created, listed, calls, errors: errors.map((item) => item.status) }
  })
  expect(results.calls.slice(0, 3)).toEqual([
    ['apps.shelf.share.create', { content_id: 'content-a', expires_in: 604800 }, { sessionToken: 'test-sudo' }],
    ['apps.shelf.share.list', { content_id: 'content-a' }, {}],
    ['apps.shelf.share.revoke', { content_id: 'content-a', share_id: 'link-a' }, { sessionToken: 'test-sudo' }],
  ])
  expect(results.created).toEqual({ shareId: 'link-a', createdAt: 123, expiresAt: 604923, status: 'active', url: 'https://share.alice.example/s/example' })
  expect(results.listed).toEqual([results.created, { ...results.created, shareId: 'link-b', status: 'stopped', url: null }, { ...results.created, shareId: 'link-c', url: null }])
  expect(results.errors).toEqual(['rejected', 'rejected'])
})

test('on a Zone an upgrade asks no password: the waiting task, a replay, nothing to do and the batch form', async ({ page }) => {
  await openManagementHarness(page)
  const results = await page.evaluate(async () => {
    const calls: Array<{ method: string; params: Record<string, unknown>; options: Record<string, unknown> }> = []
    const answers: unknown[] = [
      { action: 'upgrade', task_id: 't-upgrade', app_instance_id: 'notes@alice', app_did: 'did:bns:notes', from_version: '1.0.0', to_version: '1.1.0', waiting_for: 'approval' },
      { action: 'replay', task_id: 't-upgrade', phase: 'Waiting', outcome: null },
      { action: 'UP_TO_DATE', task_id: null, app_instance_id: 'notes@alice', availability: { state: 'UP_TO_DATE', installed_version: '1.1.0', resolved_version: '1.1.0', checked_at: 1 } },
      { action: 'batch_upgrade', task_id: 't-batch', total: 3 },
    ]
    ;(globalThis as unknown as { managementStub: unknown }).managementStub = {
      callRpc: async (method: string, params: Record<string, unknown>, options: Record<string, unknown>) => {
        calls.push({ method, params, options })
        return { data: answers.shift(), error: null }
      },
    }
    const modulePath = '/src/app/app-service/data/real.ts'
    const { realManagement } = await import(modulePath)
    const out: unknown[] = []
    for (let i = 0; i < 4; i += 1) {
      try {
        out.push(await realManagement.upgrade('notes@alice', 'key-1'))
      } catch (error) {
        out.push({ error: (error as Error).message })
      }
    }
    return { out, calls }
  })
  expect(results.out[0]).toEqual({ launch: { taskId: 't-upgrade' } })
  expect(results.out[1]).toEqual({ launch: { taskId: 't-upgrade' } })
  expect(results.out[2]).toMatchObject({ check: { state: 'UP_TO_DATE', installedVersion: '1.1.0' } })
  expect(results.out[3]).toEqual({ error: 'the Zone started a batch upgrade instead of upgrading this App' })
  for (const call of results.calls) {
    expect(call).toEqual({ method: 'apps.upgrade', params: { selector: 'notes@alice', idempotency_key: 'key-1' }, options: {} })
  }
})

test.describe('on a phone', () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true })

  test('system services explain the impact before disabling local models', async ({ page }) => {
    await page.goto('/?scenario=normal')
    await openFromAllApps(page, 'app-service')
    const row = page.getByTestId('app-service-system-local-models')
    await row.getByRole('button', { name: 'Disable' }).click()
    await expect(page.getByRole('dialog')).toContainText('Disabling pauses local model instances')
    await page.getByRole('dialog').getByRole('button', { name: 'Cancel' }).click()
    await expect(row).toContainText('Enabled')
    expect(await row.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBeTruthy()
  })

  test('the detail page and the published packages stay within the screen', async ({ page }, testInfo) => {
    await page.goto('/?scenario=normal')
    await openFromAllApps(page, 'app-service')
    await page.getByTestId(`app-service-card-${ALICE_HA}`).click()
    await expect(page.getByTestId('app-service-manage')).toBeVisible()
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBeTruthy()
    const root = page.getByTestId('app-service-root')
    expect(await root.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBeTruthy()
    await page.getByTestId('app-service-manage').scrollIntoViewIfNeeded()
    await page.screenshot({ path: testInfo.outputPath('detail-manage.png') })
    await page.getByTestId('app-service-uninstall').click()
    await expect(page.getByTestId('app-service-uninstall-dialog')).toBeVisible()
    await page.screenshot({ path: testInfo.outputPath('uninstall-sheet.png') })
    await page.getByRole('dialog').getByRole('button', { name: 'Cancel', exact: true }).click()

    await page.getByTestId('mobile-header-back').click()
    await page.getByTestId('mobile-header-more').click()
    await page.getByRole('menuitem', { name: 'My published packages' }).click()
    await expect(page.getByTestId('mobile-header-title')).toHaveText('My published packages')
    await expect(page.getByTestId('app-service-shelf-item')).toHaveCount(2)
    expect(await root.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBeTruthy()
    await page.screenshot({ path: testInfo.outputPath('shelf.png') })
    await page.getByTestId('app-service-shelf-share').first().click()
    const links = page.getByTestId('app-service-shelf-links')
    await links.getByRole('combobox').selectOption('30')
    await links.getByRole('button', { name: 'Create install link' }).click()
    await authorize(page, 'Create install link')
    await expect(links.getByRole('textbox')).toBeVisible()
    expect(await links.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBeTruthy()
    await page.screenshot({ path: testInfo.outputPath('shelf-links-mobile.png') })
  })
})

test('application data migration distinguishes the published and serving versions', async ({ page }) => {
  await openManagementHarness(page)
  const values = await page.evaluate(async () => {
    const data = {
      app_version: '3', serving_version: '2', desired_deployment: { task_id: 'update-3' },
      deployment: { config_published: true },
      rdb_upgrade: {
        phase: 'preparing', activeVersion: '2', targetDeployment: { task_id: 'update-3' },
        sources: [{ version: 2 }, { version: 1 }], progress: { done: 100, total: 5000 }, retainedBytes: 100000,
      },
    }
    ;(globalThis as unknown as { managementStub: unknown }).managementStub = { callRpc: async () => ({ data, error: null }) }
    const modulePath = '/src/app/app-service/data/real.ts'
    const { realManagement } = await import(modulePath)
    const load = async () => (await realManagement.state('notes@alice')).deployment.upgrade
    const preparing = await load()
    data.rdb_upgrade.phase = 'serving'
    data.serving_version = data.rdb_upgrade.activeVersion = '3'
    const migrating = await load()
    data.rdb_upgrade.sources = []
    const serving = await load()
    Object.assign(data.rdb_upgrade, { phase: 'failed', progress: 'verification', error: 'bad checksum' })
    const failed = await load()
    data.desired_deployment.task_id = 'update-4'
    return [preparing, migrating, serving, failed, await load()]
  })
  expect(values[0]).toMatchObject({ phase: 'preparing', servingVersion: '2', targetVersion: '3' })
  expect(values[1]).toMatchObject({ phase: 'migrating', servingVersion: '3', progress: '100 / 5000', retainedBytes: 100000 })
  expect(values[2]).toMatchObject({ phase: 'serving', servingVersion: '3' })
  expect(values[3]).toMatchObject({ phase: 'failed', progress: 'verification', error: 'bad checksum' })
  expect(values[4]).toMatchObject({ phase: 'preparing', progress: null, error: null })
})
