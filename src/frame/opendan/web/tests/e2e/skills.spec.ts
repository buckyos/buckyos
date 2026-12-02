import { AppFrameClient } from 'buckyos/app-frame'
import { expect, test, type Page } from '@playwright/test'
import { fakeInstaller, fakeZone, installer } from './picker'

const open = async (page: Page, hash = '#/skills') => {
  const errors: string[] = []
  page.on('pageerror', (e) => errors.push(e.message))
  await page.goto(`/?data=mock&lang=en${hash}`)
  await expect(page.getByTestId('data-source')).toHaveText('data: mock')
  return errors
}

test('home counts the skills and links to the page', async ({ page }) => {
  const errors = await open(page, '')
  const card = page.getByTestId('skills-card')
  await expect(card.getByTestId('skills-card-summary')).toHaveText('8 available / 1 disabled')
  await card.getByRole('link').click()
  await expect(page.getByTestId('skills-page')).toBeVisible()
  await expect(page.getByTestId('skills-summary')).toHaveText('8 available / 1 disabled')
  expect(errors).toEqual([])
})

test('skills are grouped by kind with the availability of the selected runtime', async ({ page }) => {
  const errors = await open(page)
  await expect(page.getByTestId('skills-work').locator('tbody tr')).toHaveCount(8)
  await expect(page.getByTestId('skills-plan').locator('tbody tr')).toHaveCount(1)
  await expect(page.getByTestId('skills-goal')).toHaveCount(0)
  await expect(page.getByTestId('skills-runtime-select')).toHaveValue('private')

  const old = page.getByTestId('skill-work-old_invoice_flow')
  await expect(old).toContainText('Disabled')
  await expect(old.getByTestId('skill-disabled-reason')).toContainText('the accounting tool changed')
  await expect(page.getByTestId('skill-work-share')).toContainText('ui,work')
  await expect(page.getByTestId('skill-work-share')).toContainText('1 references')

  // The three levels, on the private runtime.
  await expect(page.getByTestId('skill-availability-win_registry')).toContainText('Not available')
  await expect(page.getByTestId('skill-availability-win_registry')).toContainText('works on windows only')
  const convert = page.getByTestId('skill-availability-doc_convert')
  await expect(convert).toContainText('Some steps lack commands')
  await expect(convert.getByTestId('skill-missing')).toHaveText('Missing: pandoc')
  await expect(convert.getByTestId('skill-recommended')).toContainText('ext-docs 0.3.1 (brings pandoc)')
  await expect(convert).toContainText('Requires: the extended environment')
  const audio = page.getByTestId('skill-availability-aigc_audio')
  await expect(audio).toContainText('Commands complete')
  await expect(audio).toContainText('owner’s own installation')
  await expect(page.getByTestId('skill-availability-ui_core')).toContainText('The manual names no commands.')

  // A skill is text: nothing of its own is installed on a runtime, so there is nothing to install or re-check.
  await expect(page.getByTestId('skill-availability-yt_fetch')).toContainText('Commands complete')
  await expect(page.getByTestId('skill-install-yt_fetch')).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Install commands here' })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Re-check' })).toHaveCount(0)

  await page.getByTestId('skills-runtime-select').selectOption('host')
  await expect(page.getByTestId('skill-availability-doc_convert')).toContainText('needs the extended environment')
  expect(errors).toEqual([])
})

test('a command waiting for its online item is not missing: it says what it waits for and where to download it', async ({ page }) => {
  const errors = await open(page)
  const browser = page.getByTestId('skill-availability-browser')
  await expect(browser).toContainText('Some steps lack commands')
  const waiting = browser.getByTestId('skill-waiting-online')
  await expect(waiting).toContainText('Waiting for ext-core’s online item chromium to download (chromium)')
  await expect(waiting).toContainText('Settings > Extension Tools')
  await expect(waiting.getByTestId('skill-waiting-open')).toHaveAttribute('href', 'https://test.buckyos.io/?settings=ext-tools')
  // Neither missing nor a package to enable: ext-core is there.
  await expect(browser.getByTestId('skill-missing')).toHaveCount(0)
  await expect(browser.getByTestId('skill-recommended')).toHaveCount(0)
  expect(errors).toEqual([])
})

test('disable with a reason, enable, and remove an installed skill', async ({ page }) => {
  const errors = await open(page)
  const share = page.getByTestId('skill-work-share')
  await share.getByRole('button', { name: 'Disable' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Reason (optional)').fill('not sharing for now')
  await dialog.getByRole('button', { name: 'Disable' }).click()
  await expect(share.getByTestId('skill-disabled-reason')).toContainText('not sharing for now')
  await expect(page.getByTestId('skills-summary')).toHaveText('7 available / 2 disabled')
  await share.getByRole('button', { name: 'Enable' }).click()
  await expect(share.getByTestId('skill-disabled-reason')).toHaveCount(0)

  // Only installed and imported skills can be removed.
  await expect(page.getByTestId('skill-work-ui_core').getByRole('button', { name: 'Remove' })).toHaveCount(0)
  await page.getByTestId('skill-work-old_invoice_flow').getByRole('button', { name: 'Remove' }).click()
  await expect(page.getByRole('dialog')).toContainText('cannot be undone')
  await page.getByRole('dialog').getByRole('button', { name: 'Remove' }).click()
  await expect(page.getByTestId('skill-work-old_invoice_flow')).toHaveCount(0)

  await page.getByTestId('skills-audit-toggle').click()
  const rows = page.getByTestId('audit-row')
  await expect(rows.first()).toContainText('remove')
  await expect(rows.first()).toContainText('work:old_invoice_flow')
  expect(errors).toEqual([])
})

test('the UI set is edited and reset to the default', async ({ page }) => {
  const errors = await open(page)
  const set = page.getByTestId('skills-ui-set')
  await expect(set.getByTestId('skills-ui-source')).toContainText('default')
  await expect(set.getByTestId('ui-skill-ui_core')).toBeVisible()
  await expect(set).toContainText('conversations started from now on')
  await set.getByRole('button', { name: 'Add', exact: true }).click()
  await expect(set.getByTestId('ui-skill-share')).toBeVisible()
  await expect(set.getByTestId('skills-ui-source')).toContainText('set by the owner · 8.4 KB')
  await set.getByRole('button', { name: 'Remove ui_core' }).click()
  await expect(set.getByTestId('ui-skill-ui_core')).toHaveCount(0)
  await set.getByRole('button', { name: 'Reset to the default' }).click()
  await expect(set.getByTestId('ui-skill-ui_core')).toBeVisible()
  await expect(set.getByTestId('ui-skill-share')).toHaveCount(0)
  expect(errors).toEqual([])
})

test('a skill package goes to the system installer for this Agent: the page reads no package itself', async ({ page }) => {
  test.skip(!('openAppInstaller' in AppFrameClient.prototype), 'needs the websdk whose App Frame opens the installer')
  await fakeZone(page)
  await fakeInstaller(page)
  const errors = await open(page)
  const panel = page.getByTestId('skills-install')
  await expect(panel).toContainText('system installer')
  await panel.getByTestId('skills-package-install').click()
  const params = installer(page).getByTestId('fake-installer')
  await params.filter({ hasText: /\{/ }).waitFor()
  expect(JSON.parse(await params.textContent() ?? '{}')).toEqual({ expect_kind: 'agent_skills', agent_id: 'jarvis' })
  await expect(page.locator('[data-buckyos-sysdlg="select"]')).toHaveCount(0)
  await installer(page).getByRole('button', { name: 'Answer installed' }).click()
  await expect(page.getByTestId('skills-notice')).toHaveText('Installed hello-skills.devtest.bns.did 0.1.0')
  await expect(page.locator('[data-buckyos-sysdlg]')).toHaveCount(0)

  // Closing the installer changes nothing.
  await panel.getByTestId('skills-package-install').click()
  await installer(page).getByRole('button', { name: 'Answer closed' }).click()
  await expect(page.locator('[data-buckyos-sysdlg]')).toHaveCount(0)
  await expect(panel.getByTestId('skills-package-install')).toBeEnabled()
  await expect(page.getByTestId('skill-plan-dialog')).toHaveCount(0)
  expect(errors).toEqual([])
})

test('in a Desktop window the text import asks the shell for the picker', async ({ page }) => {
  await fakeZone(page, { '/home/devtest/notes/invoice.md': Buffer.from('# Invoices\n\nFile them monthly.\n') })
  await page.goto('/tests/harness/shell.html?data=mock&lang=en')
  await page.waitForFunction(() => (window as unknown as { frameReady?: boolean }).frameReady === true)
  const frame = page.frame({ url: /bfp=/ })!
  await frame.evaluate(() => { location.hash = '#/skills' })
  const app = page.frameLocator('#app')
  await app.getByTestId('skills-import-file').click()
  await page.waitForFunction(() => (window as unknown as { dialogs: unknown[] }).dialogs.length === 1)
  expect(await page.evaluate(() => (window as unknown as { dialogs: unknown[] }).dialogs[0])).toMatchObject({ path: 'sysdlg/select', params: { mode: 'open', allowLocal: true } })
  // The shell draws the dialog over the window: nothing is framed over the WebUI itself.
  await expect(app.locator('[data-buckyos-sysdlg]')).toHaveCount(0)
  await page.evaluate(() => (window as unknown as { answerDialog: (r: unknown) => void }).answerDialog({ action: 'selected', items: [{ origin: 'zone', kind: 'file', source: { kind: 'cyfs-path', path: 'cyfs:///home/devtest/notes/invoice.md' }, hints: { name: 'invoice.md' } }] }))
  const panel = app.getByTestId('skills-import')
  await expect(panel.getByRole('textbox').first()).toHaveValue('# Invoices\n\nFile them monthly.\n')
  await expect(panel).toContainText('invoice.md')
})

test('drafts are viewed, installed after the plan, or discarded; an import starts a session', async ({ page }) => {
  const errors = await open(page)
  const drafts = page.getByTestId('skills-drafts')
  await expect(drafts.locator('li')).toHaveCount(2)
  await expect(drafts.getByTestId('draft-broken-notes').getByTestId('draft-error')).toHaveText('draft.json is missing')
  await expect(drafts.getByTestId('draft-broken-notes').getByRole('button', { name: 'Install' })).toBeDisabled()

  const minutes = drafts.getByTestId('draft-meeting-minutes')
  await minutes.getByRole('button', { name: 'View' }).click()
  await expect(minutes.getByTestId('draft-risk')).toContainText('Sending the mail cannot be undone')
  await minutes.getByRole('button', { name: 'cmd_skills/meeting_minutes/SKILL.md' }).click()
  await expect(minutes).toContainText('Mail them to the attendees')

  // The plan checks the commands on the runtime the page shows.
  await page.getByTestId('skills-runtime-select').selectOption('host')
  await minutes.getByRole('button', { name: 'Install' }).click()
  const dialog = page.getByTestId('skill-plan-dialog')
  await expect(dialog).toContainText('Some steps lack commands · host')
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await page.getByTestId('skills-runtime-select').selectOption('private')
  await minutes.getByRole('button', { name: 'Install' }).click()
  await expect(dialog.getByTestId('plan-findings')).toContainText('imported_text')
  await expect(dialog.getByTestId('plan-text-only')).toContainText('no script runs and no command is installed')
  await expect(dialog.locator('select')).toHaveCount(0)
  await expect(dialog).toContainText('Missing: pandoc')
  await dialog.getByTestId('plan-confirm').click()
  await expect(page.getByTestId('skill-work-meeting_minutes')).toContainText('Imported')
  await expect(drafts.getByTestId('draft-meeting-minutes')).toHaveCount(0)

  await drafts.getByTestId('draft-broken-notes').getByRole('button', { name: 'Discard' }).click()
  await page.getByRole('dialog').getByRole('button', { name: 'Discard' }).click()
  await expect(drafts.locator('li')).toHaveCount(0)

  const form = page.getByTestId('skills-import')
  await form.getByLabel('Text to import').fill('How to rotate the logs\n1. stop the service')
  await form.getByLabel('Name (optional)').fill('log-rotation')
  await form.getByRole('button', { name: 'Import', exact: true }).click()
  await expect(form.getByTestId('skills-import-started').getByRole('link')).toHaveAttribute('href', '#/session/work-b41d09e2')
  await expect(drafts.getByTestId('draft-log-rotation')).toBeVisible()
  expect(errors).toEqual([])
})

test('the owner switches the duties of the self improvement goal on and off', async ({ page }) => {
  const errors = await open(page)
  const panel = page.getByTestId('skills-self-improve')
  await expect(panel).toContainText('daily budget: 1.8M tokens')
  await expect(panel.getByRole('link', { name: 'Open the goal' })).toHaveAttribute('href', '#/goal/goal-self-improve')
  await expect(panel.getByRole('switch')).toHaveCount(3)
  // A duty without a switch is on.
  for (const duty of ['memory', 'manuals', 'tools']) {
    await expect(panel.getByTestId(`skills-duty-${duty}`).getByRole('switch')).toBeChecked()
    await expect(panel.getByTestId(`skills-duty-${duty}`).getByTestId('duty-state')).toHaveText('On')
  }
  await expect(panel.getByTestId('skills-duty-memory')).toContainText('Turns what the agent perceived into lasting memory')
  await expect(panel.getByTestId('skills-duty-manuals')).toContainText('revises the agent’s own manuals')
  await expect(panel.getByTestId('skills-duty-tools')).toContainText('commands that work keeps lacking')

  await page.getByTestId('skills-audit-toggle').click()
  const rows = page.getByTestId('audit-row')
  await expect(rows.first()).toContainText('revise')
  await expect(rows.nth(1)).toContainText('add')
  await expect(rows.nth(1)).toContainText('work:xlsx2csv')

  const tools = panel.getByTestId('skills-duty-tools')
  await tools.getByRole('switch').click()
  await expect(tools.getByRole('switch')).not.toBeChecked()
  await expect(tools.getByTestId('duty-state')).toHaveText('Off')
  await expect(panel.getByTestId('skills-duty-manuals').getByTestId('duty-state')).toHaveText('On')
  await expect(rows.first()).toContainText('tools_off')
  await tools.getByRole('switch').click()
  await expect(tools.getByTestId('duty-state')).toHaveText('On')
  await expect(rows.first()).toContainText('tools_on')

  const memory = panel.getByTestId('skills-duty-memory')
  await memory.getByRole('switch').click()
  await expect(memory.getByTestId('duty-state')).toHaveText('Off')
  await expect(rows.first()).toContainText('memory_off')

  await page.goto('/?data=mock&lang=zh#/skills')
  await expect(panel).toContainText('自我改进')
  await expect(panel).toContainText('1.8M tokens')
  await expect(panel).toContainText('整理 Memory')
  expect(errors).toEqual([])
})

test.describe('on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

  test('the self improvement panel fits the screen', async ({ page }) => {
    const errors = await open(page)
    const panel = page.getByTestId('skills-self-improve')
    await panel.getByTestId('skills-duty-manuals').getByRole('switch').tap()
    await expect(panel.getByTestId('skills-duty-manuals').getByTestId('duty-state')).toHaveText('Off')
    expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0)
    expect(await panel.locator('> div').evaluate((e) => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(0)
    expect(errors).toEqual([])
  })
})
