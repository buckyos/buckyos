import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from './fixtures/desktop'

// AICC as a Provider of another AICC (notepads/aicc-zone-aicc-provider-todo.md) against the mock runtime: API Tokens
// and provider_access live in the mock policy world (src/app/ai-center/mock/policy.ts), the "BuckyOS AICC" Provider
// validation in the mock store (hosts `closed.*` open nothing, `old.*` have no Provider view, tokens must be bkai_…).

const KEY = /^bkai_[0-9a-f]{16}_[0-9a-f]{64}$/

async function openAiCenter(page: Page, options: { user?: string; chinese?: boolean; snState?: string } = {}) {
  await page.addInitScript(({ user, locale }) => {
    localStorage.setItem('buckyos.prototype.locale.v1', locale)
    localStorage.setItem('buckyos.mock.control-panel.v1', JSON.stringify({
      user_groups: [],
      ...(user ? { account: { user_id: user, user_name: user, user_type: 'user', did: `did:bns:${user}` } } : {}),
    }))
  }, { user: options.user, locale: options.chinese ? 'zh-CN' : 'en' })
  await page.goto(`/?aiccScenario=populated${options.snState ? `&aiccSnState=${options.snState}` : ''}`)
  await openFromAllApps(page, 'ai-center')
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

async function createQuota(page: Page, name: string, amount: string, outsideAccess = false) {
  await page.getByTestId('policy-create').click()
  await page.getByTestId('policy-definition-name').fill(name)
  await page.getByTestId('policy-rule-add').click()
  await page.getByTestId('limit-amount').fill(amount)
  await page.getByTestId('policy-rule-confirm').click()
  if (outsideAccess) {
    await page.getByTestId('policy-rule-add').click()
    await page.getByTestId('policy-rule-kind').selectOption('access')
    await page.getByTestId('policy-rule-access').selectOption('true')
    await page.getByTestId('policy-rule-confirm').click()
  }
  await page.getByTestId('policy-definition-save').click()
  const row = page.getByTestId('policy-definition-row').filter({ has: page.getByRole('heading', { name, exact: true }) })
  await expect(row).toBeVisible()
  return row
}

test('issue an independent token without user groups, see its policy reference, recharge and revoke it', async ({ page }, testInfo) => {
  const errors = trackErrors(page)
  await openAiCenter(page)
  await openPage(page, 'API Tokens')
  const tokensPage = page.getByTestId('api-tokens-page')
  await expect(tokensPage.getByTestId('api-token-url-openai-value')).toHaveText(/^https:\/\/.+\/kapi\/aicc\/openai\/v1$/)
  await expect(tokensPage.getByTestId('api-token-url-anthropic-value')).toHaveText(/^https:\/\/.+\/kapi\/aicc\/anthropic$/)
  await expect(tokensPage.getByTestId('api-token-url-aicc-value')).toHaveText(/^https:\/\/.+\/kapi\/aicc$/)

  const create = page.getByTestId('api-token-create')
  await tokensPage.getByTestId('api-token-issue-group').click()
  await expect(create.getByTestId('api-token-create-submit')).toBeDisabled()
  await create.getByRole('button', { name: 'Policy list' }).click()
  const policy = await createQuota(page, 'Zone allowance', '5')
  await expect(policy.getByTestId('policy-references')).toContainText('No entities')

  await openPage(page, 'API Tokens')
  await tokensPage.getByTestId('api-token-issue-group').click()
  await expect(create.getByTestId('api-token-group')).toHaveCount(0)
  await create.getByTestId('api-token-name').fill('zone-a')
  await expect(create.getByTestId('api-token-create-submit')).toBeDisabled()
  await create.getByTestId('api-token-policy-select').selectOption({ label: 'Zone allowance' })
  await create.getByTestId('api-token-expiry').selectOption('90')
  await create.getByTestId('api-token-create-submit').click()
  const keyDialog = page.getByTestId('api-token-key-dialog')
  await expect(keyDialog.getByTestId('api-token-key-value')).toHaveText(KEY)
  await expect(keyDialog.getByTestId('api-token-key-warning')).toContainText('only time the key is shown')
  await page.screenshot({ path: testInfo.outputPath('api-token-key.png'), fullPage: true })
  await keyDialog.getByTestId('api-token-key-done').click()
  await expect(keyDialog).toHaveCount(0)

  const row = tokensPage.locator('[data-testid="api-token"][data-kind="group"]')
  await expect(row).toContainText('zone-a')
  await expect(row).toContainText('Zone allowance')
  await expect(row.getByTestId('api-token-state')).toHaveAttribute('data-status', 'active')
  const tokenId = await row.getAttribute('data-token-id')
  expect(tokenId).toMatch(/^[0-9a-f]{16}$/)
  await page.screenshot({ path: testInfo.outputPath('api-tokens.png'), fullPage: true })
  await row.getByTestId('api-token-policy').click()
  await expect(page.getByTestId('policy-assignment-target')).toHaveAttribute('data-subject', `token:${tokenId}`)
  await expect(page.getByTestId('policy-entity-policy').locator('option:checked')).toHaveText('Zone allowance')
  await page.getByRole('button', { name: 'Cancel', exact: true }).click()
  await page.getByRole('tab', { name: 'Policy list' }).click()
  await expect(policy.getByTestId('policy-references')).toContainText('API Token zone-a')
  await expect(policy.getByTestId('policy-definition-delete')).toBeDisabled()

  await openPage(page, 'AI Credit')
  const account = page.locator(`[data-testid="credit-account"][data-user-id="token:${tokenId}"]`)
  await expect(account).toContainText('zone-a')
  await account.getByTestId('credit-recharge-open').click()
  const recharge = page.getByTestId('credit-recharge')
  await recharge.getByTestId('credit-amount').fill('10')
  await recharge.getByTestId('credit-submit').click()
  await expect(recharge.getByTestId('credit-entry-done')).toBeVisible()
  await recharge.getByRole('button', { name: 'Close', exact: true }).click()
  await expect(account.getByTestId('credit-balance')).toHaveText('10.00')

  await openPage(page, 'API Tokens')
  await expect(row.getByTestId('api-token-balance')).toHaveText('10.00')
  await row.getByTestId('api-token-revoke').click()
  await page.getByRole('button', { name: 'Revoke', exact: true }).last().click()
  await expect(row).toHaveCount(0)
  await tokensPage.getByTestId('api-token-show-revoked').check()
  await expect(row.getByTestId('api-token-state')).toHaveAttribute('data-status', 'revoked')
  await openPage(page, 'AI Credit')
  await expect(page.getByTestId('credit-account').first()).toBeVisible()
  await expect(account).toHaveCount(0)
  await openPage(page, 'Quota policies')
  await expect(policy.getByTestId('policy-references')).toContainText('No entities')
  expect(errors).toEqual([])
})

test('a sub-account token selects a narrowing policy within the owner’s access and uses their AI Credit', async ({ page }) => {
  const errors = trackErrors(page)
  await openAiCenter(page)
  await openPage(page, 'Quota policies')
  await createQuota(page, 'Account access', '20', true)
  await createQuota(page, 'Script limit', '2')
  await page.getByRole('tab', { name: 'Entity list' }).click()
  await page.getByTestId('policy-entity-add').click()
  await page.getByTestId('policy-entity-value').selectOption('bob')
  await page.getByRole('button', { name: 'Select a policy', exact: true }).click()
  await page.getByTestId('policy-entity-policy').selectOption({ label: 'Account access' })
  await page.getByTestId('policy-entity-save').click()
  await expect(page.getByTestId('policy-entity-row')).toContainText('Account access')

  // Switch the mock control panel's signed-in account after the administrator grants access.
  await page.evaluate(() => {
    const key = 'buckyos.mock.control-panel.v1'
    const state = JSON.parse(localStorage.getItem(key) ?? '{}')
    state.account = { user_id: 'bob', user_name: 'Bob', user_type: 'user', did: 'did:bns:bob' }
    localStorage.setItem(key, JSON.stringify(state))
  })
  await openPage(page, 'API Tokens')
  const mine = page.getByTestId('api-tokens-mine')
  await mine.getByTestId('api-token-new-own').click()
  const create = page.getByTestId('api-token-create')
  const policies = create.getByTestId('api-token-policy-select')
  await expect(policies.getByRole('option', { name: 'Account access' })).toHaveCount(0)
  await policies.selectOption({ label: 'Script limit' })
  await create.getByTestId('api-token-name').fill('my scripts')
  await create.getByTestId('api-token-create-submit').click()
  const keyDialog = page.getByTestId('api-token-key-dialog')
  await expect(keyDialog.getByTestId('api-token-key-value')).toHaveText(KEY)
  await keyDialog.getByTestId('api-token-key-policy').click()
  await expect(page.getByTestId('policy-assignment-target')).toHaveAttribute('data-subject', /^token:[0-9a-f]{16}$/)
  await expect(page.getByTestId('policy-entity-policy').locator('option:checked')).toHaveText('Script limit')
  await expect(page.getByTestId('policy-body-summary').last()).toContainText('2.00')
  await page.getByRole('button', { name: 'Cancel', exact: true }).click()

  await openPage(page, 'API Tokens')
  const own = mine.locator('[data-testid="api-token"][data-kind="sub_account"]')
  await expect(own).toContainText('my scripts')
  await expect(own).toContainText('Script limit')
  await expect(own).toContainText('Charged to bob')
  await expect(page.getByTestId('api-tokens-all')).toHaveCount(0)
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

  await page.getByRole('button', { name: 'Go back to fix', exact: true }).click()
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
  await openFromAllApps(page, 'users-agents')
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
    await page.getByRole('tab', { name: '配额策略', exact: true }).tap()
    await page.getByTestId('policy-create').tap()
    const name = page.getByTestId('policy-definition-name')
    await name.fill('额'.repeat(101))
    await expect(page.getByTestId('policy-definition-save')).toBeDisabled()
    await name.fill('外部配额')
    const addRule = page.getByTestId('policy-rule-add')
    await addRule.tap()
    await expect(page.getByTestId('policy-rule-dialog').getByRole('dialog')).toHaveAttribute('aria-modal', 'true')
    await page.getByTestId('limit-amount').fill('7')
    await page.getByTestId('policy-rule-confirm').focus()
    await page.keyboard.press('Tab')
    await expect(page.getByTestId('policy-rule-scope')).toBeFocused()
    await page.keyboard.press('Shift+Tab')
    await expect(page.getByTestId('policy-rule-confirm')).toBeFocused()
    await page.keyboard.press('Escape')
    await expect(page.getByTestId('policy-rule-dialog')).toHaveCount(0)
    await expect(addRule).toBeFocused()
    await addRule.tap()
    await page.getByRole('button', { name: '返回', exact: true }).tap()
    await expect(page.getByTestId('policy-rule-dialog')).toHaveCount(0)
    await expect(name).toHaveValue('外部配额')
    await addRule.tap()
    await page.getByTestId('limit-amount').fill('5')
    await page.getByTestId('policy-rule-confirm').tap()
    await page.getByRole('tab', { name: '实体列表' }).tap()
    await page.getByRole('tab', { name: '策略列表' }).tap()
    await expect(name).toHaveValue('外部配额')
    await expect(page.getByTestId('policy-rule-row')).toContainText('5.00')
    await page.getByTestId('policy-definition-save').tap()
    await expect(page.getByTestId('policy-definition-row')).toContainText('外部配额')
    await page.getByRole('tab', { name: 'API Token', exact: true }).tap()
    const tokensPage = page.getByTestId('api-tokens-page')
    await expect(tokensPage.getByRole('heading', { name: 'API Token' })).toBeVisible()
    await tokensPage.getByTestId('api-token-issue-group').tap()
    await page.getByTestId('api-token-name').fill('zone-a')
    await page.getByTestId('api-token-policy-select').selectOption({ label: '外部配额' })
    await page.getByTestId('api-token-create-submit').tap()
    await page.getByTestId('api-token-key-done').tap()
    await expect(tokensPage.locator('[data-testid="api-token"][data-kind="group"]')).toBeVisible()
    expect(await tokensPage.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
    await page.screenshot({ path: testInfo.outputPath('api-tokens-mobile.png'), fullPage: true })
  })
})

// The managed SN Provider `sn-aicc-provider` is a BuckyOS AICC at the Zone's SN. The mock SN (sn.buckyos.ai) says
// `ready`, or the state named by `?aiccSnState=` (src/app/ai-center/mock/seed.ts).

function snRouterCard(page: Page) {
  return page.getByRole('button').filter({ hasText: 'sn-aicc-provider/zone-aicc' })
}

async function deleteSnRouter(page: Page) {
  await snRouterCard(page).click()
  await page.getByRole('button', { name: 'Provider actions', exact: true }).click()
  await page.getByRole('button', { name: 'Delete', exact: true }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toContainText('The Zone owner can restore SN Router in My SN or add it again from Add Provider.')
  await dialog.getByRole('button', { name: 'Delete', exact: true }).click()
  await expect(snRouterCard(page)).toHaveCount(0)
}

test('SN Router: system managed, deletable, with Top up and Manage from the SN and a Home card that opens the top-up page', async ({ page }, testInfo) => {
  const errors = trackErrors(page)
  await page.context().route('https://sn.buckyos.ai/**', (route) => route.fulfill({ contentType: 'text/html', body: '<title>SN account</title>' }))
  await openAiCenter(page)

  const credit = page.getByRole('button', { name: /SN Credit/ })
  await expect(credit).toContainText('Top up')
  await expect(credit).not.toHaveAttribute('href')
  await expect(page.getByText('SN Router does not expose a balance query.')).toHaveCount(0)
  await page.screenshot({ path: testInfo.outputPath('sn-home-card.png') })
  const [topUpPage] = await Promise.all([page.waitForEvent('popup'), credit.click()])
  await expect(topUpPage).toHaveURL('https://sn.buckyos.ai/account/recharge')
  await topUpPage.close()

  await openPage(page, 'Providers')
  const card = snRouterCard(page)
  await expect(card).toContainText('SN Router')
  await expect(card).toContainText('System managed')
  await card.click()
  const notice = page.getByTestId('provider-notice')
  await expect(notice).toHaveAttribute('data-upstream-state', 'ready')
  await expect(notice).toHaveText('Your SN account provides AI for this Zone. Nothing needs to be set up.')
  await expect(page.getByTestId('provider-upstream-message')).toHaveCount(0)
  await expect(page.getByText('aicc-1.buckyos.ai', { exact: true })).toBeVisible()
  await expect(page.getByTestId('provider-top-up')).toHaveText('Top up')
  await expect(page.getByTestId('provider-top-up')).not.toHaveAttribute('href')
  await expect(page.getByTestId('provider-manage')).toHaveText('Manage')
  await page.screenshot({ path: testInfo.outputPath('sn-provider-ready.png') })
  const [managePage] = await Promise.all([page.waitForEvent('popup'), page.getByTestId('provider-manage').click()])
  await expect(managePage).toHaveURL('https://sn.buckyos.ai/account')
  await managePage.close()

  await page.getByRole('button', { name: 'Provider actions', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Disable Provider', exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Update Key', exact: true })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Delete', exact: true })).toBeVisible()
  expect(errors).toEqual([])
})

const SN_STATES: Array<[state: string, explained: string, snMessage: string, pages: boolean]> = [
  ['pending', 'The SN is still setting up AI for your account. You don’t need to do anything', 'AI service is being set up for your SN account. It will be ready shortly.', true],
  ['switching', 'The SN is moving your account to another AI server.', 'Your SN account is moving to another AI server. Service resumes automatically when it is done.', true],
  ['blocked', 'AI for your SN account is on hold and has to be sorted out by the SN operator.', 'AI service for your SN account is on hold. Check your account on the SN website.', true],
  ['ineligible', 'This SN does not provide AI for your account. To use AI in this Zone, add another Provider.', 'This SN does not provide AI service for your account.', false],
  ['maintenance', 'The SN reported a status this version of BuckyOS does not know: maintenance.', 'AI service for your SN account is not available right now.', true],
]

for (const [state, explained, snMessage, pages] of SN_STATES) {
  test(`SN Router while the SN says ${state}: the state is explained, with the SN's own message`, async ({ page }, testInfo) => {
    const errors = trackErrors(page)
    await openAiCenter(page, { snState: state })
    await expect(page.getByRole('button', { name: /SN Credit/ })).toHaveCount(pages ? 1 : 0)
    await openPage(page, 'Providers')
    await snRouterCard(page).click()
    const notice = page.getByTestId('provider-notice')
    await expect(notice).toHaveAttribute('data-upstream-state', state)
    await expect(notice).toContainText(explained)
    await expect(page.getByTestId('provider-upstream-message')).toHaveText(`Message from the SN: ${snMessage}`)
    await expect(page.getByTestId('provider-top-up')).toHaveCount(pages ? 1 : 0)
    await expect(page.getByTestId('provider-manage')).toHaveCount(pages ? 1 : 0)
    await page.screenshot({ path: testInfo.outputPath(`sn-provider-${state}.png`) })
    expect(errors).toEqual([])
  })
}

test('SN Router hides the owner’s account actions from other users', async ({ page }) => {
  await openAiCenter(page, { user: 'bob' })
  await expect(page.getByTestId('usage-scope-content')).toBeVisible()
  await expect(page.getByRole('button', { name: /SN Credit/ })).toHaveCount(0)
  await openPage(page, 'Providers')
  await snRouterCard(page).click()
  await expect(page.getByTestId('provider-notice')).toHaveAttribute('data-upstream-state', 'ready')
  await expect(page.getByTestId('provider-top-up')).toHaveCount(0)
  await expect(page.getByTestId('provider-manage')).toHaveCount(0)
})

test('SN Router in Chinese: 充值 and 管理', async ({ page }) => {
  await openAiCenter(page, { chinese: true, snState: 'blocked' })
  await expect(page.getByRole('button', { name: /SN 积分/ })).toContainText('充值')
  await openPage(page, '提供商')
  await snRouterCard(page).click()
  await expect(page.getByTestId('provider-notice')).toContainText('你的 SN 账号的 AI 已暂停')
  await expect(page.getByTestId('provider-top-up')).toHaveText('充值')
  await expect(page.getByTestId('provider-manage')).toHaveText('管理')
})

test('My SN restores a deleted SN Router in the open AI Center', async ({ page }) => {
  const errors = trackErrors(page)
  await openAiCenter(page)
  await openPage(page, 'Providers')
  await deleteSnRouter(page)
  await openFromAllApps(page, 'my-sn-account')
  const provider = page.getByTestId('sn-provider')
  await provider.getByRole('button', { name: 'Restore and enable' }).click()
  await expect(provider).toContainText('Enabled')
  await expect(snRouterCard(page)).toHaveCount(1)
  await expect(page.getByTestId('my-sn-account')).toContainText('aicc-1.buckyos.ai')
  expect(errors).toEqual([])
})

test('Add Provider: a deleted SN Router is added back in one click, and offered only while it is missing', async ({ page }, testInfo) => {
  const errors = trackErrors(page)
  await openAiCenter(page)
  await openPage(page, 'Providers')
  await page.getByRole('button', { name: 'Add Provider' }).click()
  await expect(page.getByTestId('provider-group-cloud')).toBeVisible()
  await expect(page.getByTestId('provider-group-sn')).toHaveCount(0)
  await expect(page.getByRole('button', { name: /SN Router/ })).toHaveCount(0)

  await openPage(page, 'Providers')
  await deleteSnRouter(page)
  await openPage(page, 'Home')
  await expect(page.getByTestId('usage-scope-content')).toBeVisible()
  await expect(page.getByRole('button', { name: /SN Credit/ })).toHaveCount(0)

  await openPage(page, 'Providers')
  await page.getByRole('button', { name: 'Add Provider' }).click()
  const entry = page.getByTestId('provider-group-sn')
  await expect(entry).toContainText('SN Router')
  await expect(entry).toContainText('https://sn.buckyos.ai/kapi/aicc')
  await page.screenshot({ path: testInfo.outputPath('sn-add-entry.png'), fullPage: true })
  await entry.getByTestId('provider-add-sn').click()
  await expect(page.getByTestId('provider-created')).toContainText('sn-aicc-provider is added')
  await page.getByTestId('provider-created-done').click()

  await openPage(page, 'Providers')
  const card = snRouterCard(page)
  await expect(card).toContainText('SN Router')
  await expect(card).toContainText('System managed')
  await card.click()
  await expect(page.getByTestId('provider-notice')).toHaveAttribute('data-upstream-state', 'ready')
  await page.getByRole('button', { name: 'Add Provider' }).click()
  await expect(page.getByTestId('provider-group-cloud')).toBeVisible()
  await expect(page.getByTestId('provider-group-sn')).toHaveCount(0)
  expect(errors).toEqual([])
})

test('Add Provider: SN Router is not added while the SN is not ready, and the SN’s reason is shown', async ({ page }) => {
  await openAiCenter(page, { snState: 'pending' })
  await openPage(page, 'Providers')
  await deleteSnRouter(page)
  await page.getByRole('button', { name: 'Add Provider' }).click()
  await page.getByTestId('provider-add-sn').click()
  const error = page.getByTestId('provider-add-sn-error')
  await expect(error).toContainText('SN Router could not be added:')
  await expect(error).toContainText('AI service is being set up for your SN account. It will be ready shortly.')
  await expect(page.getByTestId('provider-created')).toHaveCount(0)
  await openPage(page, 'Providers')
  await expect(snRouterCard(page)).toHaveCount(0)
})

test('the SN Provider of a Zone activated earlier (the SN’s own protocol) stays listed as SN Router, without Delete', async ({ page }) => {
  await page.route('**/src/app/ai-center/mock/seed.ts*', async (route) => {
    const response = await route.fetch()
    const body = (await response.text()).replace(/const providers = \[/, "const providers = [provider('sn-legacy-1', 'SN Router', 'sn', 'sn-ai-provider-default', 'sn', snModels),")
    await route.fulfill({ response, body })
  })
  await openAiCenter(page)
  // The Home card comes from the instance the SN answered for, wherever it is listed.
  await expect(page.getByRole('button', { name: /SN Credit/ })).toBeVisible()
  await openPage(page, 'Providers')
  const card = page.getByRole('button').filter({ hasText: 'sn-ai-provider-default/sn' })
  await expect(card).toContainText('SN Router')
  await expect(card).toContainText('System managed')
  await card.click()
  await expect(page.getByText('SN SSO via device login')).toBeVisible()
  await expect(page.getByTestId('provider-top-up')).toHaveCount(0)
  await page.getByRole('button', { name: 'Provider actions', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Disable Provider', exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Update Key', exact: true })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Delete', exact: true })).toHaveCount(0)
})

test.describe('phone', () => {
  test.use({ hasTouch: true })

  test('SN Router on a phone: the SN’s state and its actions fit, and the App menu offers Delete without Update Key', async ({ page }, testInfo) => {
    await page.setViewportSize({ width: 390, height: 844 })
    await openAiCenter(page, { snState: 'blocked' })
    await page.getByRole('tab', { name: 'Providers', exact: true }).click()
    await snRouterCard(page).tap()
    for (const part of ['provider-notice', 'provider-upstream-message', 'provider-top-up', 'provider-manage']) {
      const box = await page.getByTestId(part).boundingBox()
      expect(box && box.x >= 0 && box.x + box.width <= 390, part).toBe(true)
    }
    await page.screenshot({ path: testInfo.outputPath('sn-provider-phone.png') })
    await page.getByTestId('mobile-header-more').tap()
    await expect(page.getByRole('menuitem', { name: 'Disable Provider', exact: true })).toBeVisible()
    await expect(page.getByRole('menuitem', { name: 'Delete', exact: true })).toBeVisible()
    await expect(page.getByRole('menuitem', { name: 'Update Key', exact: true })).toHaveCount(0)
  })
})
