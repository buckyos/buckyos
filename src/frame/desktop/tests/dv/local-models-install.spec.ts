import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from '../e2e/fixtures/desktop'

/* Local models, the real install from the official download service (TODO local-model-runtime §8,
 * DV 2): AI Center › Models › the model's local deployment › Deploy opens the system installer on
 * the model App from the `local-models` feed; it shows size, disk, fit, license and "Built into
 * this BuckyOS release" with no signer row; the admin authorizes with the password; the download
 * shows in the local models list and ends as an installed model; App management lists it as a
 * Model. Writes: installs the model. Needs the catalog model `BUCKYOS_DV_INSTALL_MODEL` (default
 * qwen3.5-4b) not installed yet.
 *
 * Run: BUCKYOS_TEST_ZONE_HOST=test.buckyos.io BUCKYOS_TEST_ADMIN_PASSWORD=bucky2025 \
 *      pnpm exec playwright test --config=playwright.dv.config.ts tests/dv/local-models-install.spec.ts
 */

const zoneHost = process.env.BUCKYOS_TEST_ZONE_HOST || 'test.buckyos.io'
const base = process.env.BUCKYOS_UI_DV_BASE_URL || `https://${zoneHost}`
const owner = process.env.BUCKYOS_TEST_ADMIN_USER || 'devtest'
const ownerPassword = process.env.BUCKYOS_TEST_ADMIN_PASSWORD || 'bucky2025'
const model = process.env.BUCKYOS_DV_INSTALL_MODEL || 'qwen3.5-4b'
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

async function openModels(page: Page) {
  await page.goto(`${base}/`)
  await openFromAllApps(page, 'ai-center')
  await page.getByRole('button', { name: MODELS }).first().click()
  await expect(page.getByTestId('local-models')).toBeVisible()
}

test('a model App installs from the official download service through the system installer', async ({ page }) => {
  test.setTimeout(20 * 60_000)
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await signIn(page)
  await openModels(page)
  const list = page.getByTestId('local-models')
  const installedBefore = await list.locator('[data-testid="local-model-row"][data-app-id]').count()

  await page.locator(`[data-model="${model}"]`).first().click()
  const deployment = page.getByTestId('local-deployment')
  await expect(deployment.getByTestId('local-variant').first()).toBeVisible()
  await deployment.getByRole('button', { name: /^(Deploy|部署) / }).first().click()
  const installer = page.getByTestId('app-installer-dialog')
  await expect(installer).toBeVisible()
  const panel = installer.getByTestId('app-installer-model')
  await expect(panel).toBeVisible({ timeout: 60_000 })
  for (const id of ['app-installer-model-size', 'app-installer-model-disk', 'app-installer-model-fit', 'app-installer-model-license']) {
    await expect(panel.getByTestId(id)).toBeVisible()
  }
  await expect(installer.getByTestId('app-installer-trusted-by')).toContainText(/Built into this BuckyOS release|随本 BuckyOS 版本内置|内置/)
  await expect(installer.getByTestId('app-installer-signer')).toHaveCount(0)
  await shot(page, 'install-dialog')

  await installer.getByTestId('app-installer-model-install').click({ timeout: 30_000 })
  await shot(page, 'install-approval')
  // The administrator permission dialog is its own modal, outside the installer.
  await page.getByLabel('Password', { exact: true }).fill(ownerPassword, { timeout: 30_000 })
  await page.getByRole('button', { name: /^(Authorize this plan|授权此计划)$/ }).click({ timeout: 30_000 })
  // The installer shows the install task until it ends; the download runs inside it.
  const started = Date.now()
  await page.waitForTimeout(20_000)
  await shot(page, 'install-downloading')
  await expect(installer.getByTestId('app-installer-open-models')).toBeVisible({ timeout: 15 * 60_000 })
  console.log(`installed ${model} in ${Math.round((Date.now() - started) / 1000)} s after authorizing`)
  await shot(page, 'install-submitted')

  await openModels(page)
  await expect(list.locator('[data-testid="local-model-row"][data-app-id]')).toHaveCount(installedBefore + 1)
  await expect(list.locator('[data-testid="local-model-row"][data-state="downloading"]')).toHaveCount(0)
  await shot(page, 'install-done')

  await page.goto(`${base}/`)
  await openFromAllApps(page, 'app-service')
  const card = page.locator(`[data-testid^="app-service-card-${model.replaceAll('.', '-')}"]`).first()
  await expect(card).toBeVisible()
  await expect(card).toContainText(/Model|模型/)
  expect(errors).toEqual([])
})
