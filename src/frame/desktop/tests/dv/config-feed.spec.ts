import { expect, test, type Page } from '@playwright/test'

/* Configuration subscription against a real Zone, at phone width: Settings ›
 * Configuration subscription lists the official publishers, AI Center's
 * status card shows the metadata generation, and a default-layer usecase
 * names where the default tree came from.
 *
 * Run: BUCKYOS_TEST_ZONE_HOST=test.buckyos.io BUCKYOS_TEST_ADMIN_PASSWORD=bucky2025 \
 *      pnpm exec playwright test --config=playwright.dv.config.ts tests/dv/config-feed.spec.ts
 */

const zoneHost = process.env.BUCKYOS_TEST_ZONE_HOST || 'test.buckyos.io'
const base = process.env.BUCKYOS_UI_DV_BASE_URL || `https://${zoneHost}`
const owner = process.env.BUCKYOS_TEST_ADMIN_USER || 'devtest'
const ownerPassword = process.env.BUCKYOS_TEST_ADMIN_PASSWORD || 'bucky2025'
const shots = process.env.BUCKYOS_DV_SCREENSHOT_DIR

/** The owner's Desktop language decides the labels (devtest may be English or Chinese). */
const SETTINGS = /^(Settings|设置)$/
const CONFIG_FEED = /^(Configuration subscription|配置订阅)$/
const AI_CENTER = /^(AI Center|AI 中心)$/
const PROVIDERS = /^(Providers|提供商)$/
const ROUTING = /^(Routing management|路由管理)$/

test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true })

async function signIn(page: Page) {
  await page.goto(`${base}/`)
  await page.getByLabel('Username', { exact: true }).fill(owner)
  await page.getByLabel('Password', { exact: true }).fill(ownerPassword)
  await page.getByRole('button', { name: 'Sign In', exact: true }).tap()
  await expect(page.getByRole('button', { name: SETTINGS }).first()).toBeVisible({ timeout: 40_000 })
}

async function shot(page: Page, name: string) {
  if (shots) await page.screenshot({ path: `${shots}/${name}.png`, fullPage: true })
}

test('settings, AI Center card and usecase source on the real Zone', async ({ page }) => {
  await signIn(page)

  await page.getByRole('button', { name: SETTINGS }).first().tap()
  const search = page.getByPlaceholder(/^(Search settings|搜索设置)$/)
  const chinese = (await search.getAttribute('placeholder')) === '搜索设置'
  await search.fill(chinese ? '配置订阅' : 'Configuration subscription')
  await page.getByRole('button', { name: CONFIG_FEED }).first().tap()
  const view = page.getByTestId('settings-config-feed-page')
  await expect(view).toBeVisible()
  const official = view.getByTestId('config-feed-publisher-did:web:buckyos.org')
  await expect(official).toContainText(/Default|默认/)
  await expect(official).toContainText('100')
  await expect(view.getByTestId('config-feed-publisher-did:bns:buckyos')).toBeVisible()
  await expect(view.getByTestId('config-feed-effect-hint')).toBeVisible()
  await shot(page, 'settings-config-feed')

  await page.goto(`${base}/`)
  await page.getByRole('button', { name: AI_CENTER }).first().tap()
  await page.getByRole('button', { name: PROVIDERS }).first().tap()
  const card = page.getByTestId('aicenter-config-feed')
  await card.scrollIntoViewIfNeeded()
  await expect(card).toBeVisible()
  await card.getByTestId('aicenter-config-feed-details').tap()
  await shot(page, 'aicenter-config-feed')

  await page.getByRole('button', { name: ROUTING }).first().tap()
  const code = page.locator('[data-testid="usecase-row"][data-usecase="llm.code"]')
  await expect(code.getByTestId('usecase-default-tree')).toContainText(/built in|预装|official release|官方/)
  await shot(page, 'usecase-default-tree')
})
