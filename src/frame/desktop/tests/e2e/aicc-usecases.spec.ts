import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from './fixtures/desktop'

// The usecase table, routing groups and the Add Provider coverage step against the mock usecase world
// (src/app/ai-center/mock/usecases.ts): in the populated scenario the Zone default locks llm.plan to
// gpt-5.1@openai-main and gives llm.code the "next model" policy; no mock model meets llm.vision. 19 of the 36
// usecases are essential (the mock marks them as the preinstalled default tree does); only those are warned about.

async function openAiCenter(page: Page, options: { user?: string; populated?: boolean } = {}) {
  await page.addInitScript(({ user }) => {
    localStorage.setItem('buckyos.prototype.locale.v1', 'en')
    if (user) {
      localStorage.setItem('buckyos.mock.control-panel.v1', JSON.stringify({
        account: { user_id: user, user_name: user, user_type: 'user', did: `did:bns:${user}` },
      }))
    }
  }, { user: options.user })
  await page.goto(options.populated === false ? '/' : '/?aiccScenario=populated')
  await openFromAllApps(page, 'ai-center')
}

async function openPage(page: Page, name: string) {
  const nav = page.getByRole('navigation')
  const target = await nav.count() > 0 ? nav : page
  await target.getByRole('button', { name, exact: true }).click()
}

function trackErrors(page: Page) {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  page.on('console', (message) => { if (message.type() === 'error') errors.push(message.text()) })
  return errors
}

const row = (page: Page, usecase: string) => page.locator(`[data-testid="usecase-row"][data-usecase="${usecase}"]`)
const modelInput = (page: Page) => page.getByTestId('usecase-model-picker').getByRole('combobox')
const modelOption = (page: Page, id: string) => page.locator(`[role="option"][data-testid="usecase-model-option"][data-value="${id}"]`)

async function chooseModel(page: Page, id: string) {
  const input = modelInput(page)
  await input.click()
  await input.fill(id === 'follow' ? '' : id.split('@')[0])
  await modelOption(page, id).click()
}

/** The `routing.usecase.set` requests the mock received (`window.__mockUsecases.sets()`). */
const sentSets = (page: Page) => page.evaluate(() => (window as unknown as { __mockUsecases: { sets: () => Record<string, unknown>[] } }).__mockUsecases.sets())

async function closePanel(page: Page) {
  await page.getByTestId('usecase-edit').getByRole('button', { name: 'Close', exact: true }).last().click()
  await expect(page.getByTestId('usecase-edit')).toHaveCount(0)
}

test('usecase table: sources, locks and coverage; edit a usecase, Zone default with a lock, fallback LLM', async ({ page }, testInfo) => {
  const errors = trackErrors(page)
  await openAiCenter(page)
  await openPage(page, 'Routing management')

  // The Essential tab is first and selected: only essential usecases.
  const filter = page.getByTestId('usecase-filter')
  await expect(filter.getByRole('radio')).toHaveText(['Essential (19)', 'All (36)', 'Needs attention (7)'])
  await expect(filter.getByRole('radio', { name: /^Essential/ })).toHaveAttribute('aria-checked', 'true')
  await expect(page.getByTestId('usecase-row')).toHaveCount(19)
  await expect(page.locator('[data-testid="usecase-row"][data-essential="false"]')).toHaveCount(0)
  await filter.getByRole('radio', { name: /^All/ }).click()

  await expect(page.getByTestId('usecase-row')).toHaveCount(36)
  await expect(page.locator('[data-testid="usecase-row"][data-essential="true"]')).toHaveCount(19)
  await expect(row(page, 'llm.chat')).toHaveAttribute('data-essential', 'true')
  await expect(row(page, 'llm.plan')).toHaveAttribute('data-essential', 'true')
  await expect(row(page, 'video.generate')).toHaveAttribute('data-essential', 'true')
  await expect(row(page, 'image.inpaint')).toHaveAttribute('data-essential', 'false')
  await expect(row(page, 'audio.caption')).toHaveAttribute('data-essential', 'false')
  await expect(row(page, 'llm.chat').getByTestId('usecase-essential')).toHaveText('Essential')
  await expect(row(page, 'image.inpaint').getByTestId('usecase-essential')).toHaveText('Optional')
  // Essential usecases come first.
  const order = await page.getByTestId('usecase-row').evaluateAll((cards) => cards.map((card) => card.getAttribute('data-essential')))
  expect(order.indexOf('false')).toBe(19)
  expect(order.lastIndexOf('true')).toBe(18)
  for (const usecase of ['llm.write', 'llm.find', 'llm.research', 'llm.explore', 'llm.media', 'audio.caption']) {
    await expect(row(page, usecase).locator('h3')).not.toHaveText(usecase)
  }
  for (const description of await page.getByTestId('usecase-description').allTextContents()) {
    expect(description.trim().length).toBeGreaterThan(0)
    expect(description).not.toContain('requests for this usecase')
  }
  await expect(page.getByTestId('usecase-description')).toHaveCount(36)
  await expect(page.getByTestId('usecase-table').locator('table')).toHaveCount(0)
  await expect(row(page, 'llm.plan').getByTestId('usecase-source')).toHaveText('Zone default')
  await expect(row(page, 'llm.plan').getByTestId('usecase-lock')).toBeVisible()
  await expect(row(page, 'llm.code').getByTestId('usecase-policy')).toContainText('Next model')
  await expect(row(page, 'llm.code').getByTestId('usecase-policy')).toContainText('would switch to gpt-5.1@openai-main')
  // Composing is served by one model alone; an ordinary LLM does not cover it.
  await expect(row(page, 'llm.compose').locator('h3')).toHaveText('Compose')
  await expect(row(page, 'llm.compose')).toHaveAttribute('data-coverage', 'uncovered')
  await expect(row(page, 'llm.compose').getByTestId('usecase-reason')).toContainText('Only gpt-6.3-astra can do this')
  await expect(row(page, 'audio.music').locator('h3')).toHaveText('Generate music')
  await expect(row(page, 'llm.vision')).toHaveAttribute('data-coverage', 'uncovered')
  await expect(row(page, 'llm.vision').getByTestId('usecase-reason')).toContainText('none meets what this usecase needs')
  await expect(row(page, 'video.generate').getByTestId('usecase-reason')).toContainText('No connected Provider offers a model of this type')
  // Without a model, an essential usecase is an error; an optional one is shown in a neutral tone.
  await expect(row(page, 'video.generate').getByTestId('usecase-status').locator('.aic-dot')).toHaveAttribute('data-tone', 'error')
  await expect(row(page, 'video.edit')).toHaveAttribute('data-coverage', 'uncovered')
  await expect(row(page, 'video.edit').getByTestId('usecase-status').locator('.aic-dot')).toHaveAttribute('data-tone', 'muted')
  await page.getByTestId('usecase-filter').getByRole('radio', { name: /^Needs attention/ }).click()
  await expect(row(page, 'llm.chat')).toHaveCount(0)
  await expect(row(page, 'video.edit')).toHaveCount(0)
  await expect(row(page, 'audio.caption')).toHaveCount(0)
  await expect(row(page, 'llm.vision')).toBeVisible()
  await expect(row(page, 'video.generate')).toBeVisible()
  await expect(page.getByTestId('usecase-row')).toHaveCount(7)
  await page.getByTestId('usecase-filter').getByRole('radio', { name: /^All/ }).click()
  await page.screenshot({ path: testInfo.outputPath('usecases.png'), fullPage: true })

  // My own layer: another model and a policy; the explanation says how prices are judged.
  await row(page, 'llm.chat').click()
  const panel = page.getByTestId('usecase-edit')
  const dialog = page.getByRole('dialog', { name: 'Chat' })
  await expect(dialog).toHaveAttribute('aria-modal', 'true')
  const paper = await dialog.boundingBox()
  const backdrop = await panel.boundingBox()
  expect(Math.abs(paper!.x + paper!.width / 2 - backdrop!.x - backdrop!.width / 2)).toBeLessThan(2)
  await expect(modelInput(page)).toBeFocused()
  await expect(panel.getByTestId('usecase-save')).toBeDisabled()
  await chooseModel(page, 'gpt-5.1-mini@openai-main')
  await expect(panel.getByTestId('usecase-reasoning-level')).toHaveCount(0)
  const policy = panel.getByTestId('usecase-policy-select')
  await policy.selectOption('next_model')
  await expect(panel.getByTestId('usecase-policy-hint')).toContainText('costs more')
  await policy.selectOption('not_pricier')
  await expect(panel.getByTestId('usecase-policy-hint')).toContainText('known price')
  await page.screenshot({ path: testInfo.outputPath('usecase-edit.png'), fullPage: true })
  await panel.getByTestId('usecase-save').click()
  await expect(panel.getByTestId('usecase-edit-saved')).toBeVisible()
  await expect(panel.getByTestId('usecase-edit-prediction')).toContainText('no model with a known price that is not higher')
  await closePanel(page)
  await expect(row(page, 'llm.chat').getByTestId('usecase-model')).toHaveText('gpt-5.1-mini@openai-main')
  await expect(row(page, 'llm.chat').getByTestId('usecase-source')).toHaveText('Me')
  await expect(row(page, 'llm.chat').getByTestId('usecase-policy')).toHaveAttribute('data-policy', 'not_pricier')

  // A cell the administrator locked cannot be changed in my layer.
  await row(page, 'llm.plan').click()
  await expect(panel.getByTestId('usecase-edit-locked').first()).toBeVisible()
  await expect(modelInput(page)).toBeDisabled()
  await expect(panel.getByTestId('usecase-policy-select')).toBeEnabled()
  await panel.getByText('Fallback details', { exact: true }).click()
  await expect(panel.locator('[data-testid="usecase-layer"][data-layer="zone"]')).toContainText('gpt-5.1@openai-main')
  await closePanel(page)

  // Zone default: my layer is not part of it; lock the policy of llm.chat for everyone.
  await page.getByTestId('usecase-view-select').selectOption('zone')
  await expect(page.getByTestId('usecase-view')).toHaveAttribute('data-view', 'zone')
  await expect(row(page, 'llm.chat').getByTestId('usecase-source')).toHaveText('Default')
  await row(page, 'llm.chat').click()
  await policy.selectOption('same_model')
  await panel.getByTestId('usecase-lock-policy').check()
  await panel.getByTestId('usecase-save').click()
  await expect(panel.getByTestId('usecase-edit-saved')).toBeVisible()
  await closePanel(page)
  await expect(row(page, 'llm.chat').getByTestId('usecase-policy')).toHaveAttribute('data-policy', 'same_model')
  await page.getByTestId('usecase-view-select').selectOption('self')
  const chatPolicy = row(page, 'llm.chat').getByTestId('usecase-policy')
  await expect(chatPolicy).toHaveAttribute('data-policy', 'same_model')
  await expect(chatPolicy.getByTestId('usecase-lock')).toBeVisible()
  await expect(chatPolicy).toContainText('no other model to switch to')

  // Follow the lower layer again: the default model comes back.
  await row(page, 'llm.chat').click()
  await expect(policy).toBeDisabled()
  await chooseModel(page, 'follow')
  await panel.getByTestId('usecase-save').click()
  await expect(panel.getByTestId('usecase-edit-saved')).toBeVisible()
  await closePanel(page)
  await expect(row(page, 'llm.chat').getByTestId('usecase-source')).toHaveText('Default')
  await expect(row(page, 'llm.chat').getByTestId('usecase-model')).toHaveText('claude-sonnet-4.5@anthropic-work')

  // The fallback LLM serves the LLM usecase without a model once an administrator turns it on.
  const fallback = page.getByTestId('fallback-llm')
  await expect(fallback).toHaveAttribute('data-enabled', 'false')
  await fallback.getByTestId('fallback-llm-switch').click()
  await expect(fallback).toHaveAttribute('data-enabled', 'true')
  await expect(row(page, 'llm.vision')).toHaveAttribute('data-coverage', 'fallback_llm')
  await expect(row(page, 'llm.vision').getByTestId('usecase-source')).toHaveText('Fallback LLM')
  await expect(row(page, 'llm.vision').getByTestId('usecase-model')).toHaveText('sn-router-balanced@sn-router')
  await expect(row(page, 'video.generate')).toHaveAttribute('data-coverage', 'uncovered')

  await openPage(page, 'Home')
  const health = page.getByTestId('usecase-health')
  await expect(health.getByTestId('home-uncovered')).toContainText('Essential usecases without a model: 7')
  await expect(health.getByTestId('home-uncovered')).toHaveAttribute('data-count', '7')
  await expect(health.getByTestId('home-uncovered')).toContainText('Served by the fallback LLM: 1')
  await expect(health.getByTestId('home-uncovered').locator('.aic-dot')).toHaveAttribute('data-tone', 'error')
  await expect(health.getByTestId('home-switches')).toContainText('Recent switches by an unavailable policy: 1')
  await page.screenshot({ path: testInfo.outputPath('home.png'), fullPage: true })
  await health.getByTestId('home-switches').click()
  await expect(page.getByTestId('usage-fallback-only')).toBeChecked()
  await expect(page.getByTestId('usage-fallback-from').first()).toContainText('Switched from claude-sonnet-4.5@anthropic-work')
  expect(errors).toEqual([])
})

test('a model search lists one choice per provider model and saves its selected thinking level', async ({ page }) => {
  await openAiCenter(page)
  await openPage(page, 'Routing management')
  const chat = row(page, 'llm.chat')
  await chat.click()
  const dialog = page.getByRole('dialog', { name: 'Chat' })
  const input = modelInput(page)
  const levels = dialog.getByTestId('usecase-reasoning-level')
  const policy = dialog.getByTestId('usecase-policy-select')
  const gpt = 'gpt-5.1@openai-main'
  const high = 'gpt-5.1:reasoning-high@openai-main'
  const low = 'gpt-5.1:reasoning-low@openai-main'
  await policy.selectOption('none')
  await input.fill('nonexistent-model')
  await expect(dialog.getByTestId('usecase-save')).toBeDisabled()
  await input.fill('gpt-5.1')
  await expect(modelOption(page, gpt)).toBeVisible()
  await expect(modelOption(page, high)).toHaveCount(0)
  await input.press('Tab')
  await expect(levels).toHaveValue(gpt)

  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  await page.evaluate((exact) => navigator.clipboard.writeText(exact), high)
  await input.focus()
  await input.press('ControlOrMeta+a')
  await input.press('ControlOrMeta+v')
  await expect(input).toHaveValue(high)
  await input.press('Tab')
  await expect(levels).toHaveValue(high)

  await input.fill('')
  await input.fill(gpt)
  await expect(modelOption(page, gpt)).toBeVisible()
  await input.press('ArrowDown')
  await input.press('Enter')
  await expect(levels).toHaveValue(gpt)
  await expect(levels.locator('option')).toHaveCount(3)
  await levels.selectOption(high)
  await input.fill('')
  await input.fill(gpt)
  await modelOption(page, gpt).click()
  await expect(levels).toHaveValue(gpt)

  const levelBox = await levels.boundingBox()
  const policyBox = await policy.boundingBox()
  expect(policyBox!.y).toBeGreaterThan(levelBox!.y)
  await levels.selectOption(high)
  await expect(policy).toHaveValue('none')
  await dialog.getByTestId('usecase-save').click()
  await expect(dialog.getByTestId('usecase-edit-saved')).toBeVisible()
  await closePanel(page)
  await expect(chat.getByTestId('usecase-model')).toHaveText(high)

  await chat.click()
  await expect(levels).toHaveValue(high)
  await expect(policy).toHaveValue('none')
  await levels.selectOption(low)
  await dialog.getByTestId('usecase-save').click()
  await expect(dialog.getByTestId('usecase-edit-saved')).toBeVisible()
  await closePanel(page)
  await expect(chat.getByTestId('usecase-model')).toHaveText(low)

  await chat.click()
  await chooseModel(page, 'follow')
  await policy.selectOption('follow')
  await dialog.getByTestId('usecase-save').click()
  await expect(dialog.getByTestId('usecase-edit-saved')).toBeVisible()
  await closePanel(page)
  await expect(chat.getByTestId('usecase-source')).toHaveText('Default')
  await expect(chat.getByTestId('usecase-model')).toHaveText('claude-sonnet-4.5@anthropic-work')
})

test('an ordinary user changes only their own layer', async ({ page }) => {
  const errors = trackErrors(page)
  await openAiCenter(page, { user: 'bob' })
  await openPage(page, 'Routing management')
  await expect(page.getByTestId('usecase-view-select').locator('option[value="zone"]')).toHaveCount(0)
  await expect(page.getByTestId('fallback-llm-switch')).toHaveCount(0)
  await expect(page.getByTestId('fallback-llm')).toContainText('Only an administrator can turn it on or off.')
  await row(page, 'llm.summarize').click()
  // The scheduler profile is only shown: an administrator sets it in the Zone default.
  await expect(page.getByTestId('usecase-profile-select')).toHaveCount(0)
  await expect(page.getByTestId('usecase-profile-readonly')).toContainText('Balanced · Default')
  await chooseModel(page, 'gpt-5.1@openai-main')
  await page.getByTestId('usecase-save').click()
  await expect(page.getByTestId('usecase-edit-saved')).toBeVisible()
  expect((await sentSets(page)).at(-1)).toEqual({ target: 'user', usecase: 'llm.summarize', model: 'gpt-5.1@openai-main', revision: 0 })
  await closePanel(page)
  await expect(row(page, 'llm.summarize').getByTestId('usecase-source')).toHaveText('Me')
  await expect(row(page, 'llm.summarize').getByTestId('usecase-model')).toHaveText('gpt-5.1@openai-main')
  expect(errors).toEqual([])
})

test('the Zone default sets a usecase\'s scheduler profile, local first or local only, and clears it', async ({ page }, testInfo) => {
  const errors = trackErrors(page)
  await openAiCenter(page)
  await openPage(page, 'Routing management')
  const panel = page.getByTestId('usecase-edit')
  const profile = panel.getByTestId('usecase-profile-select')
  const hint = panel.getByTestId('usecase-profile-hint')

  await page.getByTestId('usecase-view-select').selectOption('zone')
  await row(page, 'llm.chat').click()
  await expect(profile).toHaveValue('follow')
  await expect(profile.locator('option[value="follow"]')).toHaveText('Use the built-in setting (Balanced)')
  await expect(panel.getByTestId('usecase-profile-about')).toContainText('only when no layer chose a model')
  await expect(panel.getByTestId('usecase-lock-profile')).toBeDisabled()
  for (const [value, text] of [
    ['latency_first', 'priorities only'],
    ['quality_first', 'most exactly'],
    ['balanced', 'against your priorities'],
    ['strict_local', 'is skipped too'],
    ['local_first', 'prefers ones running on your Zone'],
  ]) {
    await profile.selectOption(value)
    await expect(hint).toContainText(text)
  }
  await page.screenshot({ path: testInfo.outputPath('usecase-profile.png'), fullPage: true })
  await panel.getByTestId('usecase-save').click()
  await expect(panel.getByTestId('usecase-edit-saved')).toBeVisible()
  expect((await sentSets(page)).at(-1)).toEqual({ target: 'zone', usecase: 'llm.chat', profile: { value: 'local_first', locked: false }, revision: 1 })
  await closePanel(page)
  // No layer chose a model for llm.chat: the default route now takes the local model.
  await expect(row(page, 'llm.chat').getByTestId('usecase-model')).toHaveText('qwen2.5-coder-32b@local')

  // Local only, locked, where the Zone default chose a cloud model: that model is skipped.
  await row(page, 'llm.plan').click()
  await profile.selectOption('strict_local')
  await panel.getByTestId('usecase-lock-profile').check()
  await panel.getByTestId('usecase-save').click()
  await expect(panel.getByTestId('usecase-edit-saved')).toBeVisible()
  expect((await sentSets(page)).at(-1)).toEqual({ target: 'zone', usecase: 'llm.plan', profile: { value: 'strict_local', locked: true }, revision: 2 })
  await closePanel(page)
  await expect(row(page, 'llm.plan').getByTestId('usecase-model')).toHaveText('qwen2.5-coder-32b@local')

  // Back to the built-in profile.
  await row(page, 'llm.chat').click()
  await expect(profile).toHaveValue('local_first')
  await expect(profile.locator('option[value="follow"]')).toHaveText('Use the built-in setting')
  await profile.selectOption('follow')
  await panel.getByTestId('usecase-save').click()
  await expect(panel.getByTestId('usecase-edit-saved')).toBeVisible()
  expect((await sentSets(page)).at(-1)).toEqual({ target: 'zone', usecase: 'llm.chat', clear: ['profile'], revision: 3 })
  await expect(profile).toHaveValue('follow')
  await closePanel(page)

  // In my own view the administrator's profile and its lock are shown, read-only.
  await page.getByTestId('usecase-view-select').selectOption('self')
  await row(page, 'llm.plan').click()
  await expect(profile).toHaveCount(0)
  await expect(panel.getByTestId('usecase-profile-readonly')).toHaveText('Local only · Zone default (locked)')
  await expect(panel.getByTestId('usecase-profile-hint')).toContainText('is skipped too')
  await closePanel(page)
  expect(errors).toEqual([])
})

test('create a routing profile, assign it to an App and a user, preview it, and delete it', async ({ page }, testInfo) => {
  const errors = trackErrors(page)
  await openAiCenter(page)
  await openPage(page, 'Routing management')
  await page.getByRole('button', { name: 'New group' }).click()
  await page.getByTestId('routing-group-name').fill('Coding agent')
  await page.getByTestId('routing-group-name-save').click()
  const profile = page.getByTestId('usecase-view-select')
  await expect(profile).toHaveValue(/^group:/)
  const groupProfile = await profile.inputValue()
  const groupId = groupProfile.slice('group:'.length)
  await expect(page.getByTestId('usecase-view')).toHaveAttribute('data-view', groupProfile)

  await row(page, 'llm.code').click()
  await chooseModel(page, 'gpt-5.1@openai-main')
  await page.getByTestId('usecase-save').click()
  await expect(page.getByTestId('usecase-edit-saved')).toBeVisible()
  await closePanel(page)
  await expect(row(page, 'llm.code').getByTestId('usecase-source')).toHaveText('Group Coding agent')

  await openPage(page, 'Routing assignments')
  const assignments = page.getByTestId('routing-assignments-page')
  const binding = (kind: string, id: string) => assignments.locator(`[data-subject="${kind}:${id}"]`)
  const assign = async (kind: 'app' | 'user', id: string) => {
    await assignments.getByTestId('routing-assignment-add').click()
    const dialog = page.getByTestId('routing-assignment-dialog')
    await dialog.getByTestId('routing-assignment-kind').selectOption(kind)
    await dialog.getByTestId('routing-assignment-entity').selectOption(id)
    await dialog.getByTestId('routing-assignment-group').selectOption(groupId)
    await dialog.getByTestId('routing-assignment-save').click()
    await expect(binding(kind, id)).toContainText('Coding agent')
  }
  await assign('app', 'aiworkspace')
  await assign('user', 'bob')
  await page.screenshot({ path: testInfo.outputPath('assignments.png'), fullPage: true })

  await openPage(page, 'Routing management')
  await page.getByTestId('usecase-view-select').selectOption('app:aiworkspace')
  await expect(page.getByTestId('usecase-view')).toHaveAttribute('data-can-edit', 'false')
  await expect(page.getByTestId('usecase-view-hint')).toContainText('Coding agent')
  await expect(row(page, 'llm.code').getByTestId('usecase-source')).toHaveText('Group Coding agent')
  await row(page, 'llm.code').click()
  await expect(page.getByTestId('usecase-edit-readonly')).toBeVisible()
  await expect(page.getByTestId('usecase-save')).toHaveCount(0)
  await page.keyboard.press('Escape')

  await page.getByTestId('routing-group-new').click()
  await page.getByTestId('routing-group-name').fill('Writing')
  await page.getByTestId('routing-group-name-save').click()
  await expect(profile.locator('option:checked')).toHaveText('Writing')
  await openPage(page, 'Routing assignments')
  const userBinding = binding('user', 'bob')
  await userBinding.getByTestId('routing-assignment-edit').click()
  await page.getByTestId('routing-assignment-group').selectOption({ label: 'Writing' })
  await page.getByTestId('routing-assignment-save').click()
  await expect(userBinding).toContainText('Writing')
  await expect(binding('app', 'aiworkspace')).toContainText('Coding agent')
  await userBinding.getByTestId('routing-assignment-remove').click()
  await page.getByRole('button', { name: 'Remove', exact: true }).last().click()
  await expect(userBinding).toHaveCount(0)

  await openPage(page, 'Routing management')
  await expect(profile.locator('option', { hasText: 'Writing' })).toHaveCount(1)
  await profile.selectOption(groupProfile)
  await page.getByTestId('routing-group-delete').click()
  await page.getByRole('button', { name: 'Delete', exact: true }).last().click()
  await expect(profile).toHaveValue('self')
  await expect(profile.locator(`option[value="${groupProfile}"]`)).toHaveCount(0)
  await openPage(page, 'Routing assignments')
  await expect(assignments).toBeVisible()
  await expect(assignments.getByTestId('routing-assignment-row')).toHaveCount(0)
  expect(errors).toEqual([])
})

test('Add Provider shows the usecase coverage and keeps an unchecked usecase on its old model', async ({ page }, testInfo) => {
  const errors = trackErrors(page)
  await openAiCenter(page, { populated: false })
  const addProvider = async (name: RegExp) => {
    await openPage(page, 'Providers')
    await page.getByRole('button', { name: 'Add Provider' }).first().click()
    await page.getByRole('button', { name }).click()
    await page.getByRole('button', { name: 'Next', exact: true }).click()
    await page.getByPlaceholder(/^sk-|API/).first().fill('mock-key')
    await page.getByRole('button', { name: 'Next', exact: true }).click()
    await expect(page.getByRole('button', { name: 'Next', exact: true })).toBeEnabled()
    await page.getByRole('button', { name: 'Next', exact: true }).click()
    return page.getByTestId('wizard-coverage')
  }

  let coverage = await addProvider(/^OpenAI/)
  await expect(coverage.getByTestId('coverage-newly').locator('[data-usecase="llm.chat"]')).toContainText('gpt-5.1@openai-main')
  await expect(coverage.getByTestId('coverage-changed')).toHaveCount(0)
  await expect(coverage.getByTestId('coverage-uncovered').locator('[data-usecase="video.generate"]')).toBeVisible()
  await expect(coverage.getByTestId('coverage-uncovered').locator('[data-usecase="video.edit"]')).toHaveCount(0)
  await expect(coverage.getByTestId('coverage-optional').locator('[data-usecase="video.edit"]')).toBeVisible()
  const essentialLeft = await coverage.getByTestId('coverage-uncovered').getAttribute('data-count')
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByText(`Essential usecases still without a model: ${essentialLeft}`)).toBeVisible()
  await page.getByRole('button', { name: 'Create Provider', exact: true }).click()
  await page.getByTestId('provider-created-done').click()

  coverage = await addProvider(/Anthropic Claude/)
  const plan = coverage.getByTestId('coverage-changed').locator('[data-usecase="llm.plan"]')
  await expect(plan).toContainText('gpt-5.1@openai-main')
  await expect(plan).toContainText('claude-opus-4.7@claude-main')
  await plan.getByTestId('coverage-use-new').uncheck()
  await expect(plan).toContainText('Keeps gpt-5.1@openai-main (saved in the Zone default)')
  await page.screenshot({ path: testInfo.outputPath('wizard-coverage.png'), fullPage: true })
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByText(/Model changes: \d+ \(kept: 1\)/)).toBeVisible()
  await page.getByRole('button', { name: 'Create Provider', exact: true }).click()
  await expect(page.getByTestId('provider-kept-models')).toContainText('1')
  await page.getByTestId('provider-created-done').click()

  await openPage(page, 'Routing management')
  await expect(row(page, 'llm.plan').getByTestId('usecase-model')).toHaveText('gpt-5.1@openai-main')
  await expect(row(page, 'llm.plan').getByTestId('usecase-source')).toHaveText('Zone default')
  await expect(row(page, 'llm.code').getByTestId('usecase-model')).toHaveText('claude-sonnet-4.5@claude-main')
  expect(errors).toEqual([])
})

test.describe('touch viewport', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

  test('the usecase table is one card per usecase and the editor fits the phone', async ({ page }, testInfo) => {
    const errors = trackErrors(page)
    await openAiCenter(page)
    await page.getByRole('tab', { name: 'Routing management', exact: true }).click()
    await expect(row(page, 'llm.chat')).toBeVisible()
    await expect(page.locator('table[data-testid="usecase-table"], [data-testid="usecase-table"] table')).toHaveCount(0)
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
    await page.screenshot({ path: testInfo.outputPath('usecases-phone.png'), fullPage: true })
    await row(page, 'llm.translate').click()
    const dialog = page.getByRole('dialog', { name: 'Translation' })
    await expect(dialog).toHaveAttribute('aria-modal', 'true')
    const fits = await dialog.evaluate((element) => {
      const bounds = element.getBoundingClientRect()
      return bounds.left >= 0 && bounds.right <= window.innerWidth && bounds.top >= 0 && bounds.bottom <= window.innerHeight + 1
        && element.scrollWidth <= element.clientWidth
    })
    expect(fits).toBe(true)
    await chooseModel(page, 'gpt-5.1-mini@openai-main')
    await page.getByTestId('usecase-save').click()
    await expect(page.getByTestId('usecase-edit-saved')).toBeVisible()
    await page.screenshot({ path: testInfo.outputPath('usecase-edit-phone.png') })
    await closePanel(page)
    await expect(row(page, 'llm.translate').getByTestId('usecase-source')).toHaveText('Me')
    expect(errors).toEqual([])
  })
})
