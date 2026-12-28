import { expect, test, type Locator, type Page } from '@playwright/test'
import { openFromAllApps } from '../fixtures/desktop'

/* Settings › Configuration subscription and AI Center's status card, at phone width first.
 * The mock runtime keeps the two documents in memory (api/config_feed.ts). */

test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true })

/** RFC 8032 test vector 1, as `config-feed keygen` prints an entry. */
const KEYGEN_ENTRY = JSON.stringify({
  did: 'did:web:acme.example',
  keys: [{ kid: 'did:web:acme.example#feed-1', jwk: { kty: 'OKP', crv: 'Ed25519', x: '11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo' } }],
  trust: { '*': 50 },
})

async function openPage(page: Page) {
  await page.goto('/?scenario=normal')
  await openFromAllApps(page, 'settings')
  await page.getByRole('button', { name: 'Configuration subscription' }).first().tap()
  const view = page.getByTestId('settings-config-feed-page')
  await expect(view).toBeVisible()
  return view
}

async function noHorizontalScroll(locator: Locator) {
  const overflow = await locator.evaluate((node) => {
    let element: HTMLElement | null = node as HTMLElement
    while (element && element.scrollWidth <= element.clientWidth) element = element.parentElement
    return element ? { tag: element.tagName, scroll: element.scrollWidth, client: element.clientWidth } : null
  })
  expect(overflow).toBeNull()
}

test('publishers: defaults, add a publisher by pasting the keygen entry, stop trusting and restore', async ({ page }) => {
  const view = await openPage(page)
  await expect(view.getByTestId('config-feed-effect-hint')).toBeVisible()
  const official = view.getByTestId('config-feed-publisher-did:web:buckyos.org')
  await expect(official).toContainText('Default')
  await expect(official).toContainText('Trust: all domains 100')
  await noHorizontalScroll(official)

  await view.getByTestId('config-feed-publisher-add').tap()
  const dialog = page.getByTestId('config-feed-publisher-dialog')
  await dialog.getByTestId('config-feed-key-jwk').fill(KEYGEN_ENTRY)
  await expect(dialog.getByTestId('config-feed-publisher-did')).toHaveValue('did:web:acme.example')
  await expect(dialog).toContainText('did:web:acme.example#feed-1')
  await dialog.getByTestId('config-feed-trust-value-0').fill('900')
  await expect(dialog.getByTestId('config-feed-publisher-save')).toBeDisabled()
  await dialog.getByTestId('config-feed-trust-value-0').fill('50')
  await dialog.getByTestId('config-feed-publisher-save').tap()
  await expect(dialog).toHaveCount(0)
  const added = view.getByTestId('config-feed-publisher-did:web:acme.example')
  await expect(added).toContainText('Added by administrator')
  await expect(added).toContainText('1 signing keys')

  await view.getByTestId('config-feed-stop-did:web:buckyos.org').tap()
  await expect(official).toContainText('Changed by administrator')
  await expect(official).toContainText('Not trusted')
  await expect(official).toContainText('Trust: all domains -1')
  await view.getByTestId('config-feed-restore-did:web:buckyos.org').tap()
  await expect(official).toContainText('Default')
  await expect(official).toContainText('Trust: all domains 100')

  await added.getByRole('button', { name: 'Delete did:web:acme.example' }).tap()
  await page.getByTestId('config-feed-confirm-delete').getByRole('button', { name: 'Delete' }).tap()
  await expect(added).toHaveCount(0)
})

test('a new publisher starts without a domain and cannot be saved until one is chosen; * warns what it also covers', async ({ page }, testInfo) => {
  const view = await openPage(page)
  await view.getByTestId('config-feed-publisher-add').tap()
  const dialog = page.getByTestId('config-feed-publisher-dialog')
  await dialog.getByTestId('config-feed-publisher-did').fill('did:web:models.example')
  await expect(dialog.getByTestId('config-feed-trust-domain-0')).toHaveValue('')
  await expect(dialog.getByTestId('config-feed-publisher-save')).toBeDisabled()
  await expect(dialog.getByTestId('config-feed-known-domains').locator('[data-domain="local-models"]')).toContainText('model weights')

  await dialog.getByTestId('config-feed-add-domain-aicc').tap()
  await expect(dialog.getByTestId('config-feed-trust-domain-0')).toHaveValue('aicc')
  await expect(dialog.getByTestId('config-feed-any-warning')).toHaveCount(0)
  await expect(dialog.getByTestId('config-feed-publisher-save')).toBeEnabled()
  await dialog.getByRole('button', { name: 'Add domain', exact: true }).tap()
  await expect(dialog.getByTestId('config-feed-trust-domain-1')).toHaveValue('')
  await expect(dialog.getByTestId('config-feed-publisher-save')).toBeDisabled()

  await dialog.getByTestId('config-feed-add-domain-any').tap()
  await expect(dialog.getByTestId('config-feed-trust-domain-1')).toHaveValue('*')
  const warning = dialog.getByTestId('config-feed-any-warning')
  await expect(warning).toContainText('local-models')
  await expect(warning).toContainText('pikg')
  await noHorizontalScroll(warning)
  await warning.scrollIntoViewIfNeeded()
  await page.screenshot({ path: testInfo.outputPath('config-feed-any-warning-phone.png') })
  await dialog.getByTestId('config-feed-add-domain-local-models').tap()
  await expect(dialog.getByTestId('config-feed-trust-domain-2')).toHaveValue('local-models')
  await expect(warning).not.toContainText('local-models')
  await expect(warning).toContainText('pikg')
  await dialog.getByTestId('config-feed-trust-value-1').fill('-1')
  await expect(warning).toHaveCount(0)

  await dialog.getByTestId('config-feed-publisher-save').tap()
  await expect(dialog).toHaveCount(0)
  await expect(view.getByTestId('config-feed-publisher-did:web:models.example')).toContainText('Trust: all domains -1 · aicc 50 · local-models 50')
})

test('sources: add, refuse a bad address, turn a default off and back', async ({ page }) => {
  const view = await openPage(page)
  const builtin = view.getByTestId('config-feed-source-https://buckyos.org/config_feed')
  await expect(builtin).toContainText('Channel stable · every 6 h')

  await view.getByTestId('config-feed-source-add').tap()
  const dialog = page.getByTestId('config-feed-source-dialog')
  await dialog.getByTestId('config-feed-source-url').fill('https://mirror.example/feed?token=1')
  await expect(dialog).toContainText('Use an http or https address')
  await dialog.getByTestId('config-feed-source-url').fill('https://mirror.example/feed/')
  await dialog.getByTestId('config-feed-source-interval').fill('30')
  await dialog.getByTestId('config-feed-source-save').tap()
  await expect(dialog).toHaveCount(0)
  const mirror = view.getByTestId('config-feed-source-https://mirror.example/feed')
  await expect(mirror).toContainText('Added by administrator')
  await expect(mirror).toContainText('every 30 min')
  await noHorizontalScroll(mirror)

  await builtin.getByRole('switch').tap()
  await expect(builtin).toContainText('Off')
  await expect(builtin).toContainText('Changed by administrator')
  await builtin.getByRole('button', { name: 'Restore default' }).tap()
  await expect(builtin).not.toContainText('Off')
  await expect(builtin).toContainText('Default')
})

test('AI Center status card fits the phone and names the shadowed official release', async ({ page }) => {
  await page.goto('/?scenario=normal&aiccScenario=populated')
  await openFromAllApps(page, 'ai-center')
  await page.getByRole('tab', { name: 'Providers', exact: true }).tap()
  const card = page.getByTestId('aicenter-config-feed')
  await card.scrollIntoViewIfNeeded()
  await expect(card.getByTestId('aicenter-config-feed-shadow')).toContainText('openai Model Driver')
  await card.getByTestId('aicenter-config-feed-details').tap()
  await expect(card.getByTestId('aicenter-config-feed-source')).toBeVisible()
  await noHorizontalScroll(card)
})

test('AI Center status card names the format version of a node past version 1', async ({ page }) => {
  await page.goto('/?scenario=normal&aiccScenario=populated&feedCompat=2')
  await openFromAllApps(page, 'ai-center')
  await page.getByRole('tab', { name: 'Providers', exact: true }).tap()
  const card = page.getByTestId('aicenter-config-feed')
  await card.scrollIntoViewIfNeeded()
  await card.getByTestId('aicenter-config-feed-details').tap()
  await expect(card.getByTestId('aicenter-config-feed-stream')).toHaveText('Channel stable · format version 2')
  await noHorizontalScroll(card)
})

test('a default-layer usecase card says where the default tree came from', async ({ page }) => {
  await page.goto('/?scenario=normal&aiccScenario=populated')
  await openFromAllApps(page, 'ai-center')
  await page.getByRole('tab', { name: 'Routing management', exact: true }).tap()
  const chat = page.locator('[data-testid="usecase-row"][data-usecase="llm.chat"]')
  await expect(chat.getByTestId('usecase-source')).toHaveText('Default')
  await expect(chat.getByTestId('usecase-default-tree')).toHaveText('built in, 2026-12-02')
  const plan = page.locator('[data-testid="usecase-row"][data-usecase="llm.plan"]')
  await expect(plan.getByTestId('usecase-source')).toHaveText('Zone default')
  await expect(plan.getByTestId('usecase-default-tree')).toHaveCount(0)
})
