import { expect, test, type Page } from '@playwright/test'

// AICC as a Provider of another AICC (notepads/aicc-zone-aicc-provider-todo.md) against the mock runtime: API Tokens
// and provider_access live in the mock policy world (src/app/ai-center/mock/policy.ts), the "BuckyOS AICC" Provider
// validation in the mock store (hosts `closed.*` open nothing, `old.*` have no Provider view, tokens must be bkai_…).

const KEY = /^bkai_[0-9a-f]{16}_[0-9a-f]{64}$/

async function openAiCenter(page: Page, options: { user?: string; chinese?: boolean } = {}) {
  await page.addInitScript(({ user, locale }) => {
    localStorage.setItem('buckyos.prototype.locale.v1', locale)
    localStorage.setItem('buckyos.mock.control-panel.v1', JSON.stringify({
      user_groups: [{ group_id: 'peers', name: 'Peers', updated_by: 'alice', created_at: 0, updated_at: 0, members: [] }],
      ...(user ? { account: { user_id: user, user_name: user, user_type: 'user', did: `did:bns:${user}` } } : {}),
    }))
  }, { user: options.user, locale: options.chinese ? 'zh-CN' : 'en' })
  await page.goto('/?aiccScenario=populated')
  await page.getByTestId('desktop-app-ai-center').click()
}

async function openPage(page: Page, name: string) {
  await page.getByRole('navigation').getByRole('button', { name, exact: true }).click()
}

function trackErrors(page: Page) {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  page.on('console', (message) => { if (message.type() === 'error') errors.push(message.text()) })
  return errors
}

test('API Tokens: issue a group token, see its key once, recharge it in AI Credit, write its policy, revoke it', async ({ page }, testInfo) => {
  const errors = trackErrors(page)
  await openAiCenter(page)
  await openPage(page, 'API Tokens')
  const tokensPage = page.getByTestId('api-tokens-page')
  await expect(tokensPage.getByTestId('api-token-url-openai-value')).toHaveText(/^https:\/\/.+\/kapi\/aicc\/openai\/v1$/)
  await expect(tokensPage.getByTestId('api-token-url-aicc-value')).toHaveText(/^https:\/\/.+\/kapi\/aicc$/)

  await tokensPage.getByTestId('api-token-issue-group').click()
  const create = page.getByTestId('api-token-create')
  await expect(create.getByTestId('api-token-group')).toHaveValue('peers')
  await expect(create.getByTestId('api-token-create-submit')).toBeDisabled()
  await create.getByTestId('api-token-name').fill('zone-a')
  await create.getByTestId('api-token-expiry').selectOption('90')
  await create.getByTestId('api-token-create-submit').click()

  const keyDialog = page.getByTestId('api-token-key-dialog')
  await expect(keyDialog.getByTestId('api-token-key-value')).toHaveText(KEY)
  await expect(keyDialog.getByTestId('api-token-key-warning')).toContainText('only time the key is shown')
  await page.screenshot({ path: testInfo.outputPath('api-token-key.png'), fullPage: true })
  await keyDialog.getByTestId('api-token-key-done').click()
  await expect(keyDialog).toHaveCount(0)

  const row = tokensPage.locator('[data-testid="api-token"][data-kind="group"]')
  await expect(row).toHaveCount(1)
  await expect(row).toContainText('zone-a')
  await expect(row).toContainText('Group Peers')
  await expect(row.getByTestId('api-token-state')).toHaveAttribute('data-status', 'active')
  const tokenId = await row.getAttribute('data-token-id')
  expect(tokenId).toMatch(/^[0-9a-f]{16}$/)
  await page.screenshot({ path: testInfo.outputPath('api-tokens.png'), fullPage: true })

  // The group token is an AI Credit account of its own.
  await openPage(page, 'AI Credit')
  const account = page.locator(`[data-testid="credit-account"][data-user-id="token:${tokenId}"]`)
  await expect(account).toContainText('zone-a')
  await expect(account.getByTestId('credit-token-tag')).toHaveText('Group API Token')
  await account.getByTestId('credit-recharge-open').click()
  const recharge = page.getByTestId('credit-recharge')
  await recharge.getByTestId('credit-amount').fill('10')
  await recharge.getByTestId('credit-submit').click()
  await expect(recharge.getByTestId('credit-entry-done')).toBeVisible()
  await recharge.getByRole('button', { name: 'Close', exact: true }).click()
  await expect(account.getByTestId('credit-balance')).toHaveText('10.00')

  // Its own policy overrides the group's: the user side editor, without "Allow use from outside".
  await openPage(page, 'API Tokens')
  await expect(row.getByTestId('api-token-balance')).toHaveText('10.00')
  await row.getByTestId('api-token-policy').click()
  const detail = page.getByTestId('policy-detail')
  await expect(detail).toHaveAttribute('data-subject', `token:${tokenId}`)
  await expect(detail).toContainText('API Token zone-a')
  await expect(detail.getByTestId('policy-editor')).toHaveAttribute('data-mode', 'user_side')
  await expect(detail.getByTestId('policy-provider-access')).toHaveCount(0)
  await detail.getByTestId('policy-limits-add').click()
  await detail.getByTestId('policy-limits').getByTestId('limit-amount').fill('5')
  await detail.getByTestId('policy-review').click()
  await page.getByTestId('policy-confirm').getByTestId('policy-save').click()
  await expect(page.locator(`[data-testid="policy-subject"][data-subject="token:${tokenId}"]`)).toContainText('Limits: 1')

  // Revoking stops it at once and takes it out of the Credit accounts.
  await openPage(page, 'API Tokens')
  await row.getByTestId('api-token-revoke').click()
  await page.getByRole('button', { name: 'Revoke', exact: true }).last().click()
  await expect(row).toHaveCount(0)
  await tokensPage.getByTestId('api-token-show-revoked').check()
  await expect(row.getByTestId('api-token-state')).toHaveAttribute('data-status', 'revoked')
  await expect(row.getByTestId('api-token-revoke')).toHaveCount(0)
  await openPage(page, 'AI Credit')
  await expect(page.getByTestId('credit-account').first()).toBeVisible()
  await expect(account).toHaveCount(0)
  expect(errors).toEqual([])
})

test('provider_access: the switch is saved on a user side policy and opens My API Tokens; a sub-account token is narrowed', async ({ page }) => {
  const errors = trackErrors(page)
  await openAiCenter(page)
  await openPage(page, 'Policies')
  const detail = page.getByTestId('policy-detail')

  // Not on App side policies.
  await page.locator('[data-testid="policy-subject"][data-subject="app:aiworkspace"]').click()
  await expect(detail).toHaveAttribute('data-subject', 'app:aiworkspace')
  await expect(detail.getByTestId('policy-provider-access')).toHaveCount(0)

  await page.locator('[data-testid="policy-subject"][data-subject="type:admin"]').click()
  const access = detail.getByTestId('policy-provider-access')
  await expect(access.getByRole('radio', { name: 'Not set', exact: true })).toHaveAttribute('aria-checked', 'true')
  await access.getByRole('radio', { name: 'Allowed', exact: true }).click()
  await detail.getByTestId('policy-review').click()
  await page.getByTestId('policy-confirm').getByTestId('policy-save').click()
  await expect(page.getByTestId('policy-confirm')).toHaveCount(0)
  await expect(page.locator('[data-testid="policy-subject"][data-subject="type:admin"]')).toContainText('Open to outside use')
  await expect(detail.getByTestId('policy-provider-access').getByRole('radio', { name: 'Allowed', exact: true })).toHaveAttribute('aria-checked', 'true')

  await openPage(page, 'API Tokens')
  const mine = page.getByTestId('api-tokens-mine')
  await mine.getByTestId('api-token-new-own').click()
  const create = page.getByTestId('api-token-create')
  await expect(create.getByTestId('api-token-group')).toHaveCount(0)
  await create.getByTestId('api-token-name').fill('my scripts')
  await create.getByTestId('api-token-create-submit').click()
  const keyDialog = page.getByTestId('api-token-key-dialog')
  await expect(keyDialog.getByTestId('api-token-key-value')).toHaveText(KEY)
  await keyDialog.getByTestId('api-token-key-policy').click()

  // A sub-account token only narrows its owner's policy: no coefficient, no widening.
  await expect(detail).toHaveAttribute('data-subject', /^token:[0-9a-f]{16}$/)
  await expect(detail.getByTestId('policy-editor')).toHaveAttribute('data-mode', 'app_side')
  await expect(detail.getByTestId('policy-coefficient')).toHaveCount(0)
  await detail.getByTestId('policy-limits-add').click()
  await detail.getByTestId('policy-limits').getByTestId('limit-amount').fill('2')
  await detail.getByTestId('policy-review').click()
  await page.getByTestId('policy-confirm').getByTestId('policy-save').click()
  await expect(page.getByTestId('policy-confirm')).toHaveCount(0)

  await openPage(page, 'API Tokens')
  const own = mine.locator('[data-testid="api-token"][data-kind="sub_account"]')
  await expect(own).toContainText('my scripts')
  await expect(own).toContainText('Charged to alice')
  await expect(page.getByTestId('api-tokens-all').locator('[data-testid="api-token"][data-kind="sub_account"]')).toContainText('User alice')
  expect(errors).toEqual([])
})

test('an ordinary user without "Allow use from outside" has no API Tokens page', async ({ page }) => {
  await openAiCenter(page, { user: 'bob' })
  await expect(page.getByRole('navigation').getByRole('button', { name: 'AI Credit', exact: true })).toBeVisible()
  await expect(page.getByRole('navigation').getByRole('button', { name: 'API Tokens', exact: true })).toHaveCount(0)
})

test('Add Provider: BuckyOS AICC by Zone or by endpoint + token, with its three validation hints', async ({ page }, testInfo) => {
  const errors = trackErrors(page)
  await openAiCenter(page)
  await openPage(page, 'Providers')
  await page.getByRole('button', { name: 'Add Provider' }).click()
  await page.getByRole('button', { name: /BuckyOS AICC/ }).click()
  await page.getByRole('button', { name: 'Next', exact: true }).click()

  const connection = page.getByTestId('zone-aicc-connection')
  await expect(connection).toHaveAttribute('data-mode', 'zone')
  await expect(connection.getByTestId('zone-aicc-owner-did-value')).toHaveText('did:bns:alice')
  await expect(connection.getByTestId('zone-aicc-privacy')).toContainText('administrator can see what goes through this Provider')
  const next = page.getByRole('button', { name: 'Next', exact: true })
  await expect(next).toBeDisabled()
  const zone = page.getByPlaceholder('zone-b.example.com · did:web:zone-b.example.com')
  await zone.fill('did:web:closed.example.com')
  await expect(connection.getByTestId('zone-aicc-currency')).toContainText('credit:closed.example.com')
  await page.screenshot({ path: testInfo.outputPath('zone-aicc-connection.png'), fullPage: true })
  await next.click()
  const hint = page.getByTestId('zone-aicc-hint')
  await expect(hint).toHaveAttribute('data-kind', 'models')
  await expect(hint).toContainText('hasn’t opened AI access for you yet')

  await page.getByRole('button', { name: 'Previous', exact: true }).click()
  await expect(zone).toHaveValue('closed.example.com')
  await zone.fill('old.example.com')
  await next.click()
  await expect(hint).toHaveAttribute('data-kind', 'protocol')
  await expect(hint).toContainText('too old to be added')

  await page.getByRole('button', { name: 'Previous', exact: true }).click()
  await page.getByTestId('zone-aicc-mode').getByRole('radio', { name: 'Endpoint + token', exact: true }).click()
  await expect(connection).toHaveAttribute('data-mode', 'token')
  const endpoint = page.getByPlaceholder('https://zone-b.example.com/kapi/aicc')
  await expect(endpoint).toHaveValue('https://old.example.com/kapi/aicc')
  await endpoint.fill('https://zone-b.example.com/kapi/aicc')
  const token = page.getByPlaceholder('bkai_…')
  await token.fill('not-a-token')
  await next.click()
  await expect(hint).toHaveAttribute('data-kind', 'authentication')
  await expect(hint).toContainText('invalid or was revoked')
  await page.screenshot({ path: testInfo.outputPath('zone-aicc-hint.png'), fullPage: true })

  await page.getByRole('button', { name: 'Go Back to Fix', exact: true }).click()
  await token.fill(`bkai_0123456789abcdef_${'ab'.repeat(32)}`)
  await next.click()
  await expect(hint).toHaveCount(0)
  await expect(page.getByText('2 models discovered')).toBeVisible()
  await expect(next).toBeEnabled()
  await next.click()
  await expect(page.getByTestId('wizard-coverage')).toBeVisible()
  await next.click()
  await page.getByRole('button', { name: 'Create Provider', exact: true }).click()
  await expect(page.getByTestId('provider-created')).toBeVisible()
  expect(errors).toEqual([])
})

test('Users & Agents: an account bound to another Zone’s DID needs no password; DIDs are bound and removed later', async ({ page }) => {
  const errors = trackErrors(page)
  page.on('dialog', (dialog) => void dialog.accept())
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/?scenario=normal')
  await page.getByTestId('desktop-app-users-agents').click()
  const win = page.getByTestId('window-users-agents')
  await win.getByLabel('Add User').click()
  await win.getByLabel('Local username').fill('zoneb')
  await win.getByLabel('Display name').fill('Zone B')
  await win.getByTestId('new-user-bound-did').fill('zone-b.example.com')
  await expect(win.getByLabel('User type')).toHaveValue('limited')
  await win.getByRole('button', { name: 'Next' }).click()
  await expect(win.locator('form')).toContainText('zone-b.example.com')
  await win.getByRole('button', { name: 'Create user' }).click()

  await win.locator('[data-entity-id="zoneb"]').click()
  const bindings = win.getByTestId('user-did-bindings')
  await expect(bindings.getByTestId('user-did-binding')).toHaveText('did:web:zone-b.example.com')
  await bindings.getByTestId('user-did-binding-input').fill('did:web:zone-c.example.com')
  await bindings.getByRole('button', { name: 'Bind DID' }).click()
  await expect(bindings.getByTestId('user-did-binding')).toHaveCount(2)
  await bindings.getByRole('button', { name: 'Remove did:web:zone-b.example.com' }).click()
  await expect(bindings.getByTestId('user-did-binding')).toHaveCount(1)
  await expect(bindings.getByTestId('user-did-binding')).toHaveText('did:web:zone-c.example.com')
  expect(errors).toEqual([])
})

test.describe('touch viewport', () => {
  test.use({ hasTouch: true })

  test('mobile Chinese API Tokens page fits the viewport', async ({ page }, testInfo) => {
    await page.setViewportSize({ width: 375, height: 812 })
    await openAiCenter(page, { chinese: true })
    await page.getByRole('button', { name: 'API Token', exact: true }).tap()
    const tokensPage = page.getByTestId('api-tokens-page')
    await expect(tokensPage.getByRole('heading', { name: 'API Token' })).toBeVisible()
    await tokensPage.getByTestId('api-token-issue-group').tap()
    await page.getByTestId('api-token-name').fill('zone-a')
    await page.getByTestId('api-token-create-submit').tap()
    await page.getByTestId('api-token-key-done').tap()
    await expect(tokensPage.locator('[data-testid="api-token"][data-kind="group"]')).toBeVisible()
    expect(await tokensPage.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
    await page.screenshot({ path: testInfo.outputPath('api-tokens-mobile.png'), fullPage: true })
  })
})
