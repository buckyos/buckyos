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
  await page.getByTestId('app-service-shelf-confirm-unpublish').click()
  await authorize(page, 'Unpublish')
  await expect(items).toHaveCount(1)
})

test('on a Zone an upgrade asks no password: the waiting task, a replay, nothing to do and the batch form', async ({ page }) => {
  await page.route('**/manage-harness', (route) => route.fulfill({ contentType: 'text/html', body: '<!doctype html><title>Manage</title>' }))
  await page.route('**/src/app/app-service/data/real.ts*', async (route) => {
    const response = await route.fetch()
    const body = (await response.text()).replace(/import\s*\{\s*callRpc\s*\}\s*from\s*[^;]+;/, 'const { callRpc } = globalThis.upgradeStub;')
    await route.fulfill({ response, body })
  })
  await page.goto('/manage-harness')
  const results = await page.evaluate(async () => {
    const calls: Array<{ method: string; params: Record<string, unknown>; options: Record<string, unknown> }> = []
    const answers: unknown[] = [
      { action: 'upgrade', task_id: 't-upgrade', app_instance_id: 'notes@alice', app_did: 'did:bns:notes', from_version: '1.0.0', to_version: '1.1.0', waiting_for: 'approval' },
      { action: 'replay', task_id: 't-upgrade', phase: 'Waiting', outcome: null },
      { action: 'UP_TO_DATE', task_id: null, app_instance_id: 'notes@alice', availability: { state: 'UP_TO_DATE', installed_version: '1.1.0', resolved_version: '1.1.0', checked_at: 1 } },
      { action: 'batch_upgrade', task_id: 't-batch', total: 3 },
    ]
    ;(globalThis as unknown as { upgradeStub: unknown }).upgradeStub = {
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
  })
})
