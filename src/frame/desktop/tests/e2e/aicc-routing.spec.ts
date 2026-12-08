import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from './fixtures/desktop'

async function openAiCenter(page: Page, chinese = false) {
  await page.addInitScript((locale) => localStorage.setItem('buckyos.prototype.locale.v1', locale), chinese ? 'zh-CN' : 'en')
  await page.goto('/?aiccScenario=populated')
  await openFromAllApps(page, 'ai-center')
}

async function openPage(page: Page, name: string) {
  await page.getByRole('button', { name, exact: true }).click()
}

async function openRoutingDetails(page: Page, chinese = false) {
  await openPage(page, chinese ? '路由管理' : 'Routing management')
  await page.getByTestId('usecase-view-select').selectOption('zone')
  await page.getByTestId('routing-mode').getByRole('radio', { name: chinese ? '路由细节' : 'Routing details' }).click()
}

function directory(page: Page, path: string) {
  return page.locator(`[data-testid="routing-directory"][data-path="${path}"]`)
}

test('routing observation, manual and simple adjustments, events', async ({ page }, testInfo) => {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  page.on('console', (message) => { if (message.type() === 'error') errors.push(message.text()) })
  await openAiCenter(page)
  await openRoutingDetails(page)

  const rows = page.getByTestId('routing-directory')
  await expect(rows.first()).toBeVisible()
  await expect(page.getByRole('radiogroup', { name: 'Directory filter' }).getByRole('radio')).toHaveText(['Use cases', 'Available', 'Specifications', 'All'])
  await expect(page.getByRole('radio', { name: 'Use cases', exact: true })).toHaveAttribute('aria-checked', 'true')
  await expect(page.locator('[data-testid="routing-directory"]:not([data-kind="task"])')).toHaveCount(0)
  await page.getByRole('radio', { name: 'Available', exact: true }).click()
  const availableCount = await rows.count()
  await expect(page.locator('[data-testid="routing-directory"][data-available="false"]')).toHaveCount(0)
  await page.getByRole('radio', { name: 'All', exact: true }).click()
  await expect.poll(() => rows.count()).toBeGreaterThan(availableCount)
  await expect(page.locator('[data-testid="routing-directory"][data-available="false"]').first()).toBeVisible()
  await page.getByRole('radio', { name: 'Specifications', exact: true }).click()
  await expect(page.locator('[data-testid="routing-directory"]:not([data-kind="spec"])')).toHaveCount(0)
  await page.getByRole('radio', { name: 'Use cases', exact: true }).click()
  await expect(page.locator('[data-testid="routing-directory"]:not([data-kind="task"])')).toHaveCount(0)

  await directory(page, 'llm.chat').click()
  const winner = page.getByTestId('routing-winner-model')
  await expect(winner).toHaveText('claude-sonnet-4.5')
  await expect(page.getByTestId('routing-winner-reason')).not.toBeEmpty()
  await expect(page.locator('[data-testid="routing-tree-row"][data-state="expanded"]').first()).toBeVisible()
  await expect(page.locator('[data-testid="routing-tree-row"][data-target="llm.gpt-mini"]')).toHaveCount(0)
  await page.getByLabel('Show skipped items').check()
  await expect(page.locator('[data-testid="routing-tree-row"][data-target="llm.gpt-mini"]')).toHaveAttribute('data-state', 'not_expanded')
  await page.screenshot({ path: testInfo.outputPath('routing-candidates.png'), fullPage: true })

  await page.getByRole('button', { name: 'Directory weights' }).click()
  const gpt = page.locator('[data-testid="routing-item"][data-item="gpt-standard"]')
  await gpt.getByRole('button', { name: 'Prefer' }).click()
  await expect(winner).toHaveText('gpt-5.1')
  await expect(page.getByTestId('routing-adjustments')).toContainText('1')
  await expect(gpt).toContainText('3.0')
  await page.screenshot({ path: testInfo.outputPath('routing-advanced.png'), fullPage: true })

  await openPage(page, 'Models')
  const anthropic = page.getByRole('region', { name: 'Anthropic', exact: true })
  const vendorFactor = anthropic.getByTestId('weight-factor').first()
  await vendorFactor.getByRole('spinbutton').fill('2')
  await vendorFactor.getByRole('button', { name: 'Apply' }).click()
  await expect(vendorFactor.getByTestId('weight-factor-value')).toHaveText('× 2.0')

  await openRoutingDetails(page)
  await page.getByRole('radio', { name: 'Use cases', exact: true }).click()
  await directory(page, 'llm.chat').click()
  await expect(winner).toHaveText('claude-sonnet-4.5')
  await page.getByTestId('routing-adjustments').getByRole('button').first().click()
  await expect(page.getByTestId('routing-adjustments')).toContainText('Vendor claude')

  await openPage(page, 'Home')
  const events = page.getByTestId('aicc-events')
  await expect(events).toContainText('Routing adjustments saved (2 active)')
  await page.screenshot({ path: testInfo.outputPath('home-events.png'), fullPage: true })
  expect(errors).toEqual([])
})

test('routing page is localized', async ({ page }) => {
  await openAiCenter(page, true)
  await openRoutingDetails(page, true)
  await expect(page.getByRole('heading', { name: '路由细节', exact: true })).toBeVisible()
  await expect(page.getByRole('radio', { name: '用途', exact: true })).toHaveAttribute('aria-checked', 'true')
  await page.locator('[data-testid="routing-directory"][data-path="llm.chat"]').click()
  await expect(page.getByText('当前胜出模型')).toBeVisible()
  await expect(page.getByRole('button', { name: '目录权重' })).toBeVisible()
})


test('editing a group directory changes its winner in both views and preserves the personal profile', async ({ page }) => {
  await openAiCenter(page)
  await openPage(page, 'Routing management')
  await page.getByTestId('routing-group-new').click()
  await page.getByTestId('routing-group-name').fill('Coding')
  await page.getByTestId('routing-group-name-save').click()
  const profiles = page.getByTestId('usecase-view-select')
  await expect(profiles).toHaveValue(/^group:/)
  const group = await profiles.inputValue()
  const modes = page.getByTestId('routing-mode')
  await modes.getByRole('radio', { name: 'Routing details' }).click()
  await directory(page, 'llm.chat').click()
  await page.getByTestId('routing-edit-usecase').click()
  const dialog = page.getByRole('dialog', { name: 'Chat' })
  await dialog.getByTestId('usecase-model-picker').getByRole('combobox').fill('gpt-5.1')
  await page.locator('[role="option"][data-value="gpt-5.1@openai-main"]').click()
  await page.getByTestId('usecase-save').click()
  await expect(page.getByTestId('usecase-edit-saved')).toBeVisible()
  await dialog.getByRole('button', { name: 'Close', exact: true }).last().click()
  const winner = page.getByTestId('routing-winner-model')
  await expect(winner).toHaveText('gpt-5.1')
  await expect(page.getByTestId('routing-winner-reason')).toContainText('Group Coding')
  await expect(page.getByTestId('routing-adjustments')).toHaveCount(0)
  await page.getByRole('button', { name: 'Directory weights' }).click()
  await expect(page.getByTestId('routing-readonly')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Prefer' })).toHaveCount(0)
  await profiles.selectOption('self')
  await directory(page, 'llm.chat').click()
  await expect(winner).toHaveText('claude-sonnet-4.5')
  await profiles.selectOption(group)
  await directory(page, 'llm.chat').click()
  await expect(winner).toHaveText('gpt-5.1')
  await modes.getByRole('radio', { name: 'Usecase cards' }).click()
  const card = page.locator('[data-testid="usecase-row"][data-usecase="llm.chat"]')
  await expect(card.getByTestId('usecase-model')).toHaveText('gpt-5.1@openai-main')
})
