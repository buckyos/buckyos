import { expect, test, type Page } from '@playwright/test'

// A fresh mock catalog has no assignments. Credit balances and historical usage are seeded independently.

async function openAiCenter(page: Page, options: { user?: string; chinese?: boolean; dark?: boolean } = {}) {
  await page.addInitScript(({ user, locale, theme }) => {
    localStorage.setItem('buckyos.prototype.locale.v1', locale)
    if (theme) localStorage.setItem('buckyos.prototype.theme.v1', theme)
    if (user) {
      localStorage.setItem('buckyos.mock.control-panel.v1', JSON.stringify({
        account: { user_id: user, user_name: user, user_type: 'user', did: `did:bns:${user}` },
      }))
    }
  }, { user: options.user, locale: options.chinese ? 'zh-CN' : 'en', theme: options.dark ? 'dark' : '' })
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

async function createPolicy(page: Page, name: string, limit?: string, openAll = true) {
  await page.getByRole('tab', { name: 'Policy list' }).click()
  await page.getByTestId('policy-create').click()
  await page.getByTestId('policy-definition-name').fill(name)
  if (openAll) await page.getByRole('radio', { name: 'Allow all providers' }).click()
  if (limit) {
    await page.getByTestId('policy-rule-add').click()
    await expect(page.getByTestId('policy-rule-confirm')).toBeDisabled()
    await page.getByTestId('limit-amount').fill(limit)
    await page.getByTestId('policy-rule-confirm').click()
  }
  await page.getByTestId('policy-definition-save').click()
  await expect(page.getByTestId('policy-definition-row').filter({ hasText: name })).toBeVisible()
}

async function applyToUser(page: Page, user: string, policy: string) {
  await page.getByRole('tab', { name: 'Entity list' }).click()
  await page.getByTestId('policy-entity-add').click()
  await expect(page.getByTestId('policy-entity-policy')).toHaveCount(0)
  await page.getByTestId('policy-entity-value').selectOption(user)
  await page.getByRole('button', { name: 'Select a policy', exact: true }).click()
  await page.getByTestId('policy-entity-policy').selectOption({ label: policy })
  await page.getByTestId('policy-entity-save').click()
  await expect(page.getByTestId('policy-assignment-dialog')).toHaveCount(0)
}

test('quota policies are reusable, update every reference, and can be detached independently', async ({ page }, testInfo) => {
  const errors = trackErrors(page)
  await openAiCenter(page)
  await openPage(page, 'Quota policies')
  await page.getByRole('tab', { name: 'Entity list' }).click()
  await expect(page.getByText('No entity has a quota policy yet.')).toBeVisible()
  await createPolicy(page, 'Daily allowance', '20')
  const definition = page.getByTestId('policy-definition-row').filter({ hasText: 'Daily allowance' })
  await expect(definition.getByTestId('policy-references')).toContainText('No entities')
  await page.getByRole('tab', { name: 'Entity list' }).click()
  await expect(page.getByTestId('policy-entity-row')).toHaveCount(0)
  await applyToUser(page, 'bob', 'Daily allowance')
  await applyToUser(page, 'carol', 'Daily allowance')
  await page.getByRole('tab', { name: 'Policy list' }).click()
  await expect(definition.getByTestId('policy-references')).toContainText('User bob')
  await expect(definition.getByTestId('policy-references')).toContainText('User carol')
  await expect(definition.getByTestId('policy-definition-delete')).toBeDisabled()
  await definition.getByTestId('policy-definition-edit').click()
  await page.getByTestId('policy-rule-remove').click()
  await expect(page.getByTestId('policy-rule-row')).toHaveCount(0)
  await page.getByTestId('policy-rule-add').click()
  await page.getByTestId('limit-amount').fill('25')
  await page.getByTestId('policy-rule-confirm').click()
  await page.getByTestId('policy-definition-save').click()
  await expect(definition).toContainText('25.00')
  await page.getByRole('tab', { name: 'Preview effects' }).click()
  for (const user of ['bob', 'carol']) {
    await page.getByTestId('policy-effective-user').selectOption(user)
    await expect(page.getByTestId('effective-limit')).toContainText('25.00')
    await expect(page.getByTestId('effective-limit')).toContainText(user)
  }
  await createPolicy(page, 'Short allowance', '3')
  await page.getByRole('tab', { name: 'Entity list' }).click()
  const bob = page.locator('[data-testid="policy-entity-row"][data-subject="user:bob"]')
  await bob.getByRole('button', { name: 'Edit' }).click()
  await page.getByTestId('policy-entity-policy').selectOption({ label: 'Short allowance' })
  await page.getByTestId('policy-entity-save').click()
  await expect(bob).toContainText('Short allowance')
  await page.locator('[data-testid="policy-entity-row"][data-subject="user:carol"]').getByRole('button', { name: 'Delete' }).click()
  await page.getByRole('button', { name: 'Delete', exact: true }).last().click()
  await expect(page.getByTestId('policy-entity-row')).toHaveCount(1)
  await page.getByRole('tab', { name: 'Policy list' }).click()
  await expect(definition.getByTestId('policy-references')).toContainText('No entities')
  await page.screenshot({ path: testInfo.outputPath('quota-policies.png'), fullPage: true })
  await definition.getByTestId('policy-definition-delete').click()
  await page.getByRole('button', { name: 'Delete policy', exact: true }).click()
  await expect(definition).toHaveCount(0)
  expect(errors).toEqual([])
})

test('price list: unpriced notice and filter, model price, Credit rate', async ({ page }, testInfo) => {
  const errors = trackErrors(page)
  await openAiCenter(page)
  await openPage(page, 'Price list')
  await expect(page.getByTestId('prices-unpriced')).toContainText('Models without a price: 3')
  await page.getByTestId('prices-show-unpriced').click()
  await expect(page.getByTestId('prices-filter')).toHaveValue('unpriced')
  const mini = page.locator('[data-testid="price-model"][data-key="model:openai:gpt-5.1-mini"]')
  await expect(mini).toBeVisible()
  await expect(page.locator('[data-testid="price-model"][data-key="model:openai:gpt-5.1"]')).toHaveCount(0)
  await expect(page.getByTestId('price-unmapped')).toHaveCount(2)

  await mini.getByTestId('price-edit').click()
  const dialog = page.getByTestId('price-dialog')
  await dialog.getByTestId('price-input').fill('2')
  await dialog.getByTestId('price-output').fill('8')
  await page.screenshot({ path: testInfo.outputPath('price-dialog.png'), fullPage: true })
  await dialog.getByTestId('price-save').click()
  await expect(dialog).toHaveCount(0)
  await expect(page.getByTestId('prices-unpriced')).toContainText('Models without a price: 2')
  await page.getByTestId('prices-filter').selectOption('in_use')
  await expect(page.locator('[data-testid="price-model"][data-key="model:openai:gpt-5.1-mini"]').getByTestId('price-value')).toContainText('In 2 · Out 8')

  await page.getByTestId('price-rates-edit').click()
  const rates = page.getByTestId('price-rates-dialog')
  await rates.getByTestId('price-rate-add').click()
  await rates.getByTestId('price-rate-currency').fill('usd')
  await rates.getByTestId('price-rate-value').fill('100')
  await rates.getByTestId('price-rates-save').click()
  await expect(page.getByTestId('price-rate')).toHaveText('1 USD = 100 AI Credit')
  // The models left report a USD cost: the rate prices them now.
  await expect(page.getByTestId('prices-unpriced')).toHaveCount(0)
  await page.screenshot({ path: testInfo.outputPath('prices.png'), fullPage: true })
  expect(errors).toEqual([])
})

test('AI Credit: balances, recharge once with a preview, adjustment with a reason, ledger', async ({ page }, testInfo) => {
  const errors = trackErrors(page)
  await openAiCenter(page)
  await openPage(page, 'AI Credit')
  const bob = page.locator('[data-testid="credit-account"][data-user-id="bob"]')
  await expect(bob.getByTestId('credit-balance')).toHaveText('3.25')
  await expect(page.locator('[data-testid="credit-account"][data-user-id="dave"]').getByTestId('credit-balance')).toHaveText('-2.50')
  await expect(page.getByTestId('credit-negative')).toBeVisible()

  await bob.getByTestId('credit-recharge-open').click()
  const recharge = page.getByTestId('credit-recharge')
  await expect(recharge.getByTestId('credit-entry-id')).toContainText('rc-')
  await recharge.getByTestId('credit-amount').fill('10')
  await expect(recharge.getByTestId('credit-after')).toContainText('13.25')
  await page.screenshot({ path: testInfo.outputPath('credit-recharge.png'), fullPage: true })
  await recharge.getByTestId('credit-submit').click()
  await expect(recharge.getByTestId('credit-entry-done')).toBeVisible()
  await recharge.getByRole('button', { name: 'Close', exact: true }).click()
  await expect(bob.getByTestId('credit-balance')).toHaveText('13.25')

  const dave = page.locator('[data-testid="credit-account"][data-user-id="dave"]')
  await dave.getByTestId('credit-adjust-open').click()
  const adjust = page.getByTestId('credit-adjust')
  await adjust.getByTestId('credit-amount').fill('-1')
  await expect(adjust.getByTestId('credit-submit')).toBeDisabled()
  await adjust.getByTestId('credit-note').fill('Correction')
  await adjust.getByTestId('credit-submit').click()
  await expect(adjust.getByTestId('credit-entry-done')).toBeVisible()
  await adjust.getByRole('button', { name: 'Close', exact: true }).click()
  await expect(dave.getByTestId('credit-balance')).toHaveText('-3.50')

  await bob.getByRole('button', { name: 'bob', exact: true }).click()
  const ledger = page.getByTestId('credit-ledger-panel')
  await expect(ledger.getByTestId('ledger-item').first()).toHaveAttribute('data-type', 'recharge')
  await expect(ledger.locator('[data-testid="ledger-item"][data-type="charge"]')).toHaveCount(3)
  await page.screenshot({ path: testInfo.outputPath('credit-ledger.png'), fullPage: true })

  // Records imported with another Zone's data name that Zone; the balance moved in once.
  await ledger.getByRole('button', { name: 'Close', exact: true }).click()
  await page.getByRole('button', { name: 'alice', exact: true }).click()
  await expect(ledger.locator('[data-testid="ledger-item"][data-type="transfer_in"]')).toContainText('Moved from another Zone')
  const moved = ledger.locator('[data-testid="ledger-item"][data-type="transfer_out"]')
  await expect(moved).toContainText('Moved to another Zone')
  await expect(moved).toContainText('Recorded in did:web:us01.example')
  await expect(ledger.locator('[data-testid="ledger-item"][data-type="transfer_in"]')).not.toContainText('Recorded in')
  await page.screenshot({ path: testInfo.outputPath('credit-ledger-moved.png'), fullPage: true })
  expect(errors).toEqual([])
})

test('a user can create personal limits and apply them to their own App', async ({ page }) => {
  const errors = trackErrors(page)
  await openAiCenter(page, { user: 'bob' })
  await expect(page.getByTestId('credit-home-balance')).toHaveText('3.25')
  await expect(page.getByRole('navigation').getByRole('button', { name: 'Price list', exact: true })).toHaveCount(0)
  await openPage(page, 'Quota policies')
  await createPolicy(page, 'My App limit', '2', false)
  await page.getByRole('tab', { name: 'Entity list' }).click()
  await page.getByTestId('policy-entity-add').click()
  await page.getByTestId('policy-entity-value').fill('aiworkspace')
  await page.getByRole('button', { name: 'Select a policy', exact: true }).click()
  await page.getByTestId('policy-entity-policy').selectOption({ label: 'My App limit' })
  await page.getByTestId('policy-entity-save').click()
  await expect(page.locator('[data-testid="policy-entity-row"][data-subject="user_app:bob/aiworkspace"]')).toContainText('My App limit')
  await openPage(page, 'AI Credit')
  await expect(page.getByTestId('credit-own-balance')).toHaveText('3.25')
  await expect(page.getByTestId('ledger-item').first()).toBeVisible()
  expect(errors).toEqual([])
})

test('Usage: AI Credit per event and user, usage by user group, a breakdown row opens its policy', async ({ page }) => {
  const errors = trackErrors(page)
  await openAiCenter(page)
  await expect(page.getByTestId('usage-by-user').locator('[data-user-id="bob"]').getByTestId('user-usage-credit')).not.toHaveText('0.00')
  const groups = page.getByTestId('usage-by-group')
  await expect(groups.locator('[data-subject="type:user"]')).toBeVisible()
  await expect(groups.locator('[data-subject="type:admin"]')).toBeVisible()

  await page.getByTestId('usage-scope').selectOption('user:bob')
  await expect(page.getByTestId('usage-by-group')).toHaveCount(0)
  await page.getByTestId('usage-set-policy').first().click()
  await expect(page.getByTestId('policy-assignment-target')).toHaveAttribute('data-subject', 'user:bob')
  await page.getByRole('button', { name: 'Cancel', exact: true }).click()

  await openPage(page, 'Usage')
  await page.getByTestId('usage-scope').selectOption('user:bob')
  await expect(page.getByTestId('usage-event-credit').filter({ visible: true }).first()).toBeVisible()
  expect(errors).toEqual([])
})

test('Playground explains an AI Credit refusal apart from a Provider balance', async ({ page }) => {
  await page.route('**/src/api/aicc_playground.ts*', (route) => route.fulfill({ contentType: 'application/javascript', body: `
    export async function listPlaygroundModels() { return [{ exact_model: 'gpt-5.1@openai-main', provider: 'openai-main', api_types: ['llm'] }] }
    export async function invokePlayground() {
      throw Object.assign(new Error('credit_insufficient'), { code: 'credit_insufficient', data: { code: 'credit_insufficient', details: { balance: '-2.5', provider_instance_name: 'openai-main', exact_model: 'gpt-5.1@openai-main' } } })
    }
    export async function getPlaygroundTask() { return {} }
    export async function cancelPlaygroundTask() { return {} }
  ` }))
  await openAiCenter(page)
  await openPage(page, 'Quota policies')
  await createPolicy(page, 'Priced models')
  await applyToUser(page, 'alice', 'Priced models')
  await openPage(page, 'Playground')
  const model = page.getByRole('combobox', { name: 'Exact model', exact: true })
  await expect(model.locator('option[value="gpt-5.1@openai-main"]')).toContainText('In 10 · Out 40')
  await model.selectOption('gpt-5.1@openai-main')
  await page.getByRole('textbox', { name: 'messages[0].content[0].text', exact: true }).fill('Hello')
  await page.getByRole('button', { name: 'Run request', exact: true }).click()
  const note = page.getByTestId('policy-refusal')
  await expect(note).toHaveAttribute('data-code', 'credit_insufficient')
  await expect(note).toContainText('AI Credit balance is -2.50')
  await expect(note).toContainText('not the Provider account balance')
})

test('Add Provider: open it, see how much is priced and make it free', async ({ page }, testInfo) => {
  const errors = trackErrors(page)
  await openAiCenter(page)
  await openPage(page, 'Providers')
  await page.getByRole('button', { name: 'Add Provider' }).click()
  await page.getByRole('button', { name: /Google Gemini/ }).click()
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await page.getByPlaceholder(/^sk-|API/).first().fill('mock-key')
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Next', exact: true })).toBeEnabled()
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByTestId('wizard-coverage')).toBeVisible()
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  const access = page.getByTestId('provider-access')
  await expect(access).toContainText('No user type or group follows all Providers')
  await access.locator('[data-testid="provider-access-subject"][data-subject="type:user"]').check()
  await expect(access.locator('[data-testid="provider-access-subject"][data-subject="type:limited"]')).toBeVisible()
  await page.screenshot({ path: testInfo.outputPath('wizard-access.png'), fullPage: true })
  await page.getByRole('button', { name: 'Create Provider', exact: true }).click()
  const created = page.getByTestId('provider-created')
  await expect(created.getByTestId('provider-price-coverage')).toContainText('0 of its 2 models have an AI Credit price, 2 do not')
  await created.getByTestId('provider-make-free').click()
  await expect(created.getByTestId('provider-make-free')).toHaveCount(0)
  await expect(created).toContainText('It is free for everyone who can use it.')
  await page.screenshot({ path: testInfo.outputPath('wizard-created.png'), fullPage: true })
  await created.getByTestId('provider-created-done').click()

  await openPage(page, 'Quota policies')
  const granted = page.getByTestId('policy-definition-row').filter({ hasText: 'google-gemini-main' })
  await expect(granted).toContainText('Free')
  await expect(granted.getByTestId('policy-references')).toContainText('Users')
  expect(errors).toEqual([])
})

test('dark theme policies and credit pages', async ({ page }, testInfo) => {
  await openAiCenter(page, { dark: true })
  await openPage(page, 'Quota policies')
  await expect(page.getByTestId('policy-definitions')).toBeVisible()
  await page.screenshot({ path: testInfo.outputPath('policies-dark.png'), fullPage: true })
  await openPage(page, 'Price list')
  await expect(page.getByTestId('prices-models')).toBeVisible()
  await page.screenshot({ path: testInfo.outputPath('prices-dark.png'), fullPage: true })
  await openPage(page, 'AI Credit')
  await expect(page.getByTestId('credit-account').first()).toBeVisible()
  await page.screenshot({ path: testInfo.outputPath('credit-dark.png'), fullPage: true })
})

test.describe('touch viewport', () => {
  test.use({ hasTouch: true })

  test('mobile Chinese policies, price list and AI Credit fit the viewport', async ({ page }, testInfo) => {
    await page.setViewportSize({ width: 375, height: 812 })
    await page.addInitScript(() => localStorage.setItem('buckyos.prototype.locale.v1', 'zh-CN'))
    await page.goto('/?aiccScenario=populated')
    await page.getByTestId('desktop-app-ai-center').tap()
    await page.getByRole('tab', { name: '配额策略', exact: true }).tap()
    const policies = page.getByTestId('policies-page')
    await expect(policies.getByRole('heading', { name: '配额策略' })).toBeVisible()
    await policies.getByRole('tab', { name: '实体列表' }).tap()
    await expect(policies.getByRole('button', { name: '应用一条策略' })).toBeVisible()
    await policies.getByRole('tab', { name: '策略列表' }).tap()
    await policies.getByTestId('policy-create').tap()
    await policies.getByTestId('policy-rule-add').tap()
    await expect(policies.getByRole('dialog', { name: '添加规则' })).toBeVisible()
    await policies.getByRole('dialog').getByRole('button', { name: '取消' }).tap()
    expect(await policies.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
    await page.screenshot({ path: testInfo.outputPath('policies-mobile.png'), fullPage: true })

    await page.getByRole('tab', { name: '价目表', exact: true }).tap()
    const prices = page.getByTestId('prices-page')
    await expect(prices.getByTestId('price-model').first()).toBeVisible()
    expect(await prices.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
    await page.screenshot({ path: testInfo.outputPath('prices-mobile.png'), fullPage: true })

    await page.getByRole('tab', { name: 'AI 点数', exact: true }).tap()
    const credit = page.getByTestId('credit-page')
    await expect(credit.getByTestId('credit-account').first()).toBeVisible()
    expect(await credit.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
    await credit.getByTestId('credit-recharge-open').first().tap()
    await expect(page.getByTestId('credit-recharge')).toBeVisible()
    await page.screenshot({ path: testInfo.outputPath('credit-mobile.png'), fullPage: true })
  })
})
