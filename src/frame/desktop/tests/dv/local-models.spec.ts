import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from '../e2e/fixtures/desktop'

/* Local models against a real Zone (TODO local-model-runtime §8, DV 2 and 12):
 * AI Center › Models lists the installed model Apps from `local-models`, the
 * hardware panel shows this node, Deploy on a model that is not installed opens
 * the system installer with size, disk, fit and license (closed without
 * installing), App management shows model Apps as type Model, and the desktop
 * has no icon for them. Read only: needs model Apps installed and at least one
 * catalog model (`BUCKYOS_DV_DEPLOY_MODEL`, default qwen3.6-35b-a3b) not installed.
 *
 * Run: BUCKYOS_TEST_ZONE_HOST=test.buckyos.io BUCKYOS_TEST_ADMIN_PASSWORD=bucky2025 \
 *      pnpm exec playwright test --config=playwright.dv.config.ts tests/dv/local-models.spec.ts
 */

const zoneHost = process.env.BUCKYOS_TEST_ZONE_HOST || 'test.buckyos.io'
const base = process.env.BUCKYOS_UI_DV_BASE_URL || `https://${zoneHost}`
const owner = process.env.BUCKYOS_TEST_ADMIN_USER || 'devtest'
const ownerPassword = process.env.BUCKYOS_TEST_ADMIN_PASSWORD || 'bucky2025'
const deployModel = process.env.BUCKYOS_DV_DEPLOY_MODEL || 'qwen3.6-35b-a3b'
const shots = process.env.BUCKYOS_DV_SCREENSHOT_DIR

const SETTINGS = /^(Settings|设置)$/
const MODELS = /^(Models|模型)$/

async function signIn(page: Page) {
  await page.goto(`${base}/`)
  await page.getByLabel('Username', { exact: true }).fill(owner)
  await page.getByLabel('Password', { exact: true }).fill(ownerPassword)
  await page.getByRole('button', { name: 'Sign In', exact: true }).click()
  await expect(page.getByRole('button', { name: SETTINGS }).first()).toBeVisible({ timeout: 40_000 })
}

async function shot(page: Page, name: string) {
  if (shots) await page.screenshot({ path: `${shots}/${name}.png`, fullPage: true })
}

test('local models on the real Zone: list, hardware, installer dialog, App management, desktop', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await signIn(page)
  await expect(page.locator('[data-testid^="desktop-app-"][data-testid*="qwen"]')).toHaveCount(0)

  await openFromAllApps(page, 'ai-center')
  await page.getByRole('button', { name: MODELS }).first().click()
  const list = page.getByTestId('local-models')
  await expect(list).toBeVisible()
  const rows = list.getByTestId('local-model-row')
  await expect(rows.first()).toBeVisible()
  const installed = await rows.count()
  expect(installed).toBeGreaterThan(0)
  await shot(page, 'local-models-list')

  await page.getByTestId('local-hardware-open').click()
  const panel = page.getByTestId('local-hardware-panel')
  await expect(panel.getByTestId('local-hardware-node').first()).toBeVisible()
  await expect(panel.locator('[data-testid="local-hardware-pool"][data-pool="mem"]')).toBeVisible()
  await shot(page, 'local-hardware')
  await page.keyboard.press('Escape')
  await expect(panel).toHaveCount(0)

  await page.locator(`[data-model="${deployModel}"]`).first().click()
  const deployment = page.getByTestId('local-deployment')
  await expect(deployment.getByTestId('local-variant').first()).toBeVisible()
  await shot(page, 'local-deployment')
  await deployment.getByRole('button', { name: /^(Deploy|部署) / }).first().click()
  const installer = page.getByTestId('app-installer-dialog')
  await expect(installer).toBeVisible()
  const model = installer.getByTestId('app-installer-model')
  await expect(model).toBeVisible({ timeout: 60_000 })
  for (const id of ['app-installer-model-size', 'app-installer-model-disk', 'app-installer-model-fit', 'app-installer-model-license']) {
    await expect(model.getByTestId(id)).toBeVisible()
  }
  await shot(page, 'model-installer')
  await installer.getByRole('button', { name: /^(Close|关闭|Cancel|取消)$/ }).first().click()

  await page.goto(`${base}/`)
  await openFromAllApps(page, 'app-service')
  const cards = page.locator('[data-testid^="app-service-card-qwen"]')
  await expect(cards.first()).toBeVisible()
  expect(await cards.count()).toBe(installed)
  for (let i = 0; i < installed; i++) await expect(cards.nth(i)).toContainText(/Model|模型/)
  await shot(page, 'app-service-models')

  expect(errors).toEqual([])
})
