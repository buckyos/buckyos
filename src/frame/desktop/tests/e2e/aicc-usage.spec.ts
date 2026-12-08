import { expect, test, type Locator, type Page } from '@playwright/test'
import { openFromAllApps } from './fixtures/desktop'

async function openAiCenter(page: Page, options: { user?: string; chinese?: boolean } = {}) {
  await page.addInitScript(({ user, locale }) => {
    localStorage.setItem('buckyos.prototype.locale.v1', locale)
    if (user) {
      localStorage.setItem('buckyos.mock.control-panel.v1', JSON.stringify({
        account: { user_id: user, user_name: user, user_type: 'user', did: `did:bns:${user}` },
      }))
    }
  }, { user: options.user, locale: options.chinese ? 'zh-CN' : 'en' })
  await page.goto('/?aiccScenario=populated')
  await openFromAllApps(page, 'ai-center')
}

async function expectOwner(rows: Locator, userId: string) {
  await expect(rows.first()).toBeVisible()
  await expect.poll(async () => rows.evaluateAll((elements) => [...new Set(elements.map((element) => element.getAttribute('data-user-id')))])).toEqual([userId])
}

test('administrator can compare users, drill into one user and return to own or system usage', async ({ page }, testInfo) => {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await openAiCenter(page)
  const scope = page.getByTestId('usage-scope')
  const content = page.getByTestId('usage-scope-content')
  const users = page.getByTestId('usage-by-user')
  await expect(scope).toHaveValue('system')
  await expect(content).toHaveAttribute('data-scope', 'system')
  await expect(users.getByTestId('user-usage-row')).toHaveCount(3)
  // Zone-wide rows have no single user to set a policy for.
  await expect(page.getByTestId('usage-set-policy')).toHaveCount(0)
  const alice = users.locator('[data-user-id="alice"]')
  await expect(alice).toContainText('USD')
  await expect(alice).toContainText('EUR')
  await expect(alice).toContainText('CNY')
  await users.screenshot({ path: testInfo.outputPath('usage-by-user.png') })

  await users.getByRole('button', { name: 'bob', exact: true }).click()
  await expect(scope).toHaveValue('user:bob')
  await expect(content).toHaveAttribute('data-scope', 'user:bob')
  await expectOwner(page.getByTestId('recent-usage-row'), 'bob')
  await expect(page.getByTestId('usage-set-policy').first()).toBeVisible()

  await scope.selectOption('mine')
  await expect(content).toHaveAttribute('data-scope', 'mine')
  await expectOwner(page.getByTestId('recent-usage-row'), 'alice')
  await expect(page.getByTestId('usage-set-policy').first()).toBeVisible()

  await scope.selectOption('user:carol')
  await expect(content).toHaveAttribute('data-scope', 'user:carol')
  await expect(page.getByTestId('recent-usage-row')).toHaveCount(0)
  await expect(page.getByText('No usage events match the current filters.', { exact: true })).toBeVisible()

  await scope.selectOption('system')
  await expect(content).toHaveAttribute('data-scope', 'system')
  await expect(users.getByTestId('user-usage-row')).toHaveCount(3)
  expect(errors).toEqual([])
})

test('administrator usage detail keeps every event within the selected user', async ({ page }) => {
  await openAiCenter(page)
  await page.getByRole('button', { name: 'Usage', exact: true }).click()
  await page.getByTestId('usage-scope').selectOption('user:bob')
  await expect(page.getByTestId('usage-scope-content')).toHaveAttribute('data-scope', 'user:bob')
  await expectOwner(page.getByTestId('usage-event-row').filter({ visible: true }), 'bob')
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByText('Page 2', { exact: true })).toBeVisible()
  await expectOwner(page.getByTestId('usage-event-row').filter({ visible: true }), 'bob')
  await page.getByTestId('usage-scope').selectOption('mine')
  await expect(page.getByTestId('usage-scope-content')).toHaveAttribute('data-scope', 'mine')
  await expectOwner(page.getByTestId('usage-event-row').filter({ visible: true }), 'alice')
  await expect(page.getByText('Page 1', { exact: true })).toBeVisible()
  const first = page.getByTestId('usage-event-row').filter({ visible: true }).first()
  const task = first.getByRole('link')
  const id = await task.innerText()
  const model = await first.getByRole('cell').nth(3).getByRole('button').first().innerText()
  await task.click()
  const detail = page.getByTestId('task-detail')
  await expect(detail.getByRole('heading', { name: /^AICC/ })).toBeVisible()
  await expect(detail).toContainText(id)
  await expect(detail).toContainText(model)
})

async function openBillingExamples(page: Page, chinese = false) {
  await openAiCenter(page, { chinese })
  await expect(page.getByTestId('recent-usage-row').first()).toBeVisible()
  await page.evaluate(async () => {
    const path = '/src/api/aicc_mgr.ts'
    const { AICCModelStore } = await import(path)
    const base = {
      timestamp: new Date().toISOString(), tenant_id: 'alice', provider_instance_name: 'local',
      api_type: 'llm', requested_model: 'llm.code', credit: '1', credit_status: 'charged',
    }
    AICCModelStore.prototype.queryUsageEvents = async () => ({
      totalRequests: 2,
      events: [
        { ...base, id: 'usd', exact_model: 'usd-model', status: 'success', session_id: 'task-003-2',
          tokens_in: 120, tokens_out: 0, token_equivalent: 999, finance_snapshot: { currency: 'USD', amount: 1 } },
        { ...base, id: 'eur', exact_model: 'eur-model', status: 'failed',
          tokens_out: 45, finance_snapshot: { currency: 'EUR', amount: 99 } },
      ],
    })
  })
  const phone = (page.viewportSize()?.width ?? 1280) < 768
  await page.getByRole(phone ? 'tab' : 'button', { name: chinese ? '用量' : 'Usage', exact: true }).click()
}

test('usage detail separates input and output, shows USD with credit and opens the associated task', async ({ page }) => {
  await openBillingExamples(page)
  const table = page.getByRole('table').filter({ has: page.getByRole('columnheader', { name: 'Task / Session' }) })
  await expect(table.getByRole('columnheader').first()).toHaveAccessibleName('Status')
  await expect(table.getByRole('columnheader', { name: /Tokens.*Input \| Output/ })).toBeVisible()
  await expect(table.getByRole('columnheader', { name: /^(API type|Cost)$/i })).toHaveCount(0)

  const usd = table.getByRole('row').filter({ hasText: 'usd-model' })
  const eur = table.getByRole('row').filter({ hasText: 'eur-model' })
  await expect(usd.getByRole('cell').first().getByRole('img', { name: 'Success' })).toBeVisible()
  await expect(eur.getByRole('cell').first().getByRole('img', { name: 'Failed' })).toBeVisible()
  await expect(usd.getByRole('cell', { name: '120 | 0', exact: true })).toBeVisible()
  await expect(eur.getByRole('cell', { name: '— | 45', exact: true })).toBeVisible()
  await expect(usd.getByTestId('usage-event-credit')).toHaveText('1.0 (1 usd)')
  await expect(eur.getByTestId('usage-event-credit')).toHaveText('1.0')
  await expect(eur.getByRole('link')).toHaveCount(0)

  const task = usd.getByRole('link', { name: 'task-003-2', exact: true })
  await expect(task).toHaveAttribute('href', '/taskcenter?taskid=task-003-2')
  await task.click()
  await expect(page.getByTestId('task-detail-panel').getByRole('heading', { name: 'Model training - Epoch 2/15' })).toBeVisible()
})

test('ordinary user only sees their own usage and no administrator scope controls', async ({ page }) => {
  await openAiCenter(page, { user: 'bob' })
  await expect(page.getByTestId('usage-scope-content')).toHaveAttribute('data-scope', 'mine')
  await expect(page.getByTestId('usage-scope')).toHaveCount(0)
  await expect(page.getByTestId('usage-by-user')).toHaveCount(0)
  await expect(page.getByText('My usage', { exact: true })).toBeVisible()
  await expectOwner(page.getByTestId('recent-usage-row'), 'bob')
  await page.getByRole('button', { name: 'Usage', exact: true }).click()
  await expect(page.getByTestId('usage-scope')).toHaveCount(0)
  await expectOwner(page.getByTestId('usage-event-row').filter({ visible: true }), 'bob')
})

test.describe('touch viewport', () => {
  test.use({ hasTouch: true })

  test('Chinese usage cards show split tokens, combined credit and a tappable task', async ({ page }) => {
    await page.setViewportSize({ width: 375, height: 812 })
    await openBillingExamples(page, true)
    const usd = page.getByTestId('usage-event-row').filter({ visible: true, hasText: 'usd-model' })
    await expect(usd.getByTitle('成功')).toBeVisible()
    await expect(usd).toContainText('120 | 0')
    await expect(usd).toContainText('1.0（1 usd）')
    await usd.getByRole('link', { name: 'task-003-2', exact: true }).tap()
    await expect(page.getByRole('heading', { name: 'Model training - Epoch 2/15' })).toBeVisible()
  })

  test('mobile Chinese usage scope and user breakdown fit the viewport', async ({ page }, testInfo) => {
    await page.setViewportSize({ width: 375, height: 812 })
    await openAiCenter(page, { chinese: true })
    const scope = page.getByTestId('usage-scope')
    const content = page.getByTestId('usage-scope-content')
    await expect(scope).toHaveValue('system')
    await expect(page.getByTestId('usage-by-user').getByTestId('user-usage-row')).toHaveCount(3)
    const scopeBox = await scope.boundingBox()
    expect(scopeBox!.x).toBeGreaterThanOrEqual(0)
    expect(scopeBox!.x + scopeBox!.width).toBeLessThanOrEqual(375)
    expect(await content.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
    await page.screenshot({ path: testInfo.outputPath('usage-mobile.png'), fullPage: true })
    await page.getByTestId('usage-by-user').screenshot({ path: testInfo.outputPath('usage-by-user-mobile.png') })
    await page.getByTestId('usage-by-user').getByRole('button', { name: 'bob', exact: true }).tap()
    await expect(scope).toHaveValue('user:bob')
    await expectOwner(page.getByTestId('recent-usage-row'), 'bob')
  })
})

/** Wraps the store's usage reads; `patch` runs in the page with the original methods. */
async function patchUsageReads(page: Page, patch: string) {
  await page.evaluate(async (body) => {
    const path = '/src/api/aicc_mgr.ts'
    const { AICCModelStore } = await import(path)
    const proto = AICCModelStore.prototype
    const original = { totals: proto.queryUsageTotals, breakdown: proto.queryUsageBreakdown }
    const win = window as unknown as { __usageCalls: string[] }
    win.__usageCalls = []
    new Function('proto', 'original', 'calls', body)(proto, original, win.__usageCalls)
  }, patch)
}

const usageCalls = (page: Page) => page.evaluate(() => (window as unknown as { __usageCalls: string[] }).__usageCalls)

test('usage parts load and retry on their own, and a late answer for an earlier scope is dropped', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await openAiCenter(page)
  await expect(page.getByTestId('usage-totals')).toBeVisible()
  await patchUsageReads(page, `
    proto.queryUsageBreakdown = async function (scope, dimension, request) {
      if (dimension === 'model' && !scope.zoneWide && !window.__modelBack) throw new Error('model breakdown unavailable')
      return original.breakdown.call(this, scope, dimension, request)
    }
    proto.queryUsageTotals = async function (scope) {
      const value = await original.totals.call(this, scope)
      if (scope.userId !== 'bob') return value
      await new Promise((resolve) => setTimeout(resolve, 1500))
      return { ...value, today_tokens: 987654321 }
    }
  `)
  const scope = page.getByTestId('usage-scope')
  await scope.selectOption('user:bob')
  await scope.selectOption('mine')
  await expect(page.getByTestId('usage-scope-content')).toHaveAttribute('data-scope', 'mine')
  const model = page.getByTestId('usage-breakdown-model')
  await expect(model.getByRole('alert')).toContainText('Could not load usage statistics.')
  // The other parts do not wait for the failed one.
  await expect(page.getByTestId('usage-breakdown-provider').getByTestId('usage-breakdown-row').first()).toBeVisible()
  await expect(page.getByTestId('usage-totals')).toBeVisible()
  await expectOwner(page.getByTestId('recent-usage-row'), 'alice')
  await page.waitForTimeout(1800)
  await expect(page.getByTestId('usage-totals')).not.toContainText('987.7M')
  await page.evaluate(() => { (window as unknown as { __modelBack: boolean }).__modelBack = true })
  await model.getByRole('button', { name: 'Retry', exact: true }).click()
  await expect(model.getByTestId('usage-breakdown-row').first()).toBeVisible()
  await expect(model.getByRole('alert')).toHaveCount(0)
  expect(errors).toEqual([])
})

test('model and Provider breakdowns show the 20 largest first and load more on demand', async ({ page }) => {
  await openAiCenter(page)
  await expect(page.getByTestId('usage-totals')).toBeVisible()
  await patchUsageReads(page, `
    const rows = Array.from({ length: 25 }, (_, index) => ({
      key: 'model-' + String(index + 1).padStart(2, '0') + '@openai-main', total_tokens: 2500 - index * 10, total_requests: 1,
      finance_totals: [], finance_complete: true, credit_total: '0', credit_complete: true,
    }))
    proto.queryUsageBreakdown = async function (scope, dimension, request) {
      calls.push(dimension + ':' + request.limit + ':' + (request.offset ?? 0))
      if (dimension !== 'model') return original.breakdown.call(this, scope, dimension, request)
      const offset = request.offset ?? 0
      const end = offset + request.limit
      return { rows: rows.slice(offset, end), nextOffset: end < rows.length ? end : undefined }
    }
  `)
  await page.getByTestId('usage-scope').selectOption('mine')
  const model = page.getByTestId('usage-breakdown-model')
  await expect(model.getByTestId('usage-breakdown-count')).toHaveText('20+')
  expect(await usageCalls(page)).toEqual(expect.arrayContaining(['provider:20:0', 'model:20:0']))
  await model.getByRole('button', { name: 'View all (16+)', exact: true }).click()
  await expect(model.getByTestId('usage-breakdown-row')).toHaveCount(20)
  await model.getByTestId('usage-breakdown-more').click()
  await expect(model.getByTestId('usage-breakdown-row')).toHaveCount(25)
  await expect(model.getByTestId('usage-breakdown-count')).toHaveText('25')
  await expect(model.getByTestId('usage-breakdown-more')).toHaveCount(0)
  expect(await usageCalls(page)).toContain('model:20:20')
})

test.describe('phone usage parts', () => {
  test.use({ hasTouch: true })

  test('only the breakdown on screen is queried and each part fits the phone', async ({ page }, testInfo) => {
    await page.setViewportSize({ width: 375, height: 812 })
    await openAiCenter(page)
    await expect(page.getByTestId('usage-totals')).toBeVisible()
    await patchUsageReads(page, `
      proto.queryUsageBreakdown = async function (scope, dimension, request) {
        calls.push(dimension)
        return original.breakdown.call(this, scope, dimension, request)
      }
    `)
    await page.getByTestId('usage-scope').selectOption('mine')
    // The dev build's StrictMode runs each load twice (dropping the first answer): compare which parts were asked for.
    const queried = async () => [...new Set(await usageCalls(page))]
    await expect(page.getByTestId('usage-breakdown-provider').getByTestId('usage-breakdown-row').first()).toBeVisible()
    expect(await queried()).toEqual(['provider'])
    await page.getByTestId('usage-breakdown-select').selectOption('model')
    await expect(page.getByTestId('usage-breakdown-model').getByTestId('usage-breakdown-row').first()).toBeVisible()
    expect(await queried()).toEqual(['provider', 'model'])
    const content = page.getByTestId('usage-scope-content')
    expect(await content.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
    await page.screenshot({ path: testInfo.outputPath('home-phone.png'), fullPage: true })

    await page.getByRole('tab', { name: 'Usage', exact: true }).click()
    await page.getByRole('button', { name: 'Filters', exact: true }).tap()
    const total = page.getByTestId('usage-filtered-total')
    await expect(total).toContainText('Total of matching calls')
    const count = await page.getByRole('button', { name: 'Filters', exact: true }).innerText()
    await expect(total.locator('dd').first()).toHaveText(count.trim())
    expect(await page.getByTestId('usage-scope-content').evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
    await page.screenshot({ path: testInfo.outputPath('usage-phone.png'), fullPage: true })
  })

  test('a failed part shows its own retry on the phone', async ({ page }, testInfo) => {
    await page.setViewportSize({ width: 375, height: 812 })
    await openAiCenter(page, { chinese: true })
    await expect(page.getByTestId('usage-totals')).toBeVisible()
    await patchUsageReads(page, `
      proto.queryUsageTotals = async function () { throw new Error('totals unavailable') }
    `)
    await page.getByTestId('usage-scope').selectOption('mine')
    const alerts = page.getByTestId('usage-scope-content').getByRole('alert')
    await expect(alerts.first()).toContainText('无法加载用量统计。')
    await expect(page.getByTestId('usage-breakdown-provider').getByTestId('usage-breakdown-row').first()).toBeVisible()
    await page.screenshot({ path: testInfo.outputPath('home-phone-failed-totals.png'), fullPage: true })
  })
})
