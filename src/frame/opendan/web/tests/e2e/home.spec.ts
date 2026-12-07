import { expect, test, type Page } from '@playwright/test'
import { fakeZone, pickerParams, pickLocal } from './picker'

const AGENT = 'did:bns:jarvis.devtest'
const UI = 'ui-7f3a2c91'
const WORK_RUNNING = 'work-b41d09e2'
const WORK_PENDING = 'work-5c8e17aa'
const WORK_FAILED = 'work-e02b66f4'
const CHECK = 'work-20261101-4'

const open = async (page: Page, query = '') => {
  const errors: string[] = []
  page.on('pageerror', (e) => errors.push(e.message))
  await page.goto(`/?data=mock${query}`)
  await expect(page.getByTestId('data-source')).toHaveText('data: mock')
  return errors
}

const centerX = (box: { x: number; width: number }) => box.x + box.width / 2

/** The card's actions sit in one row, none wrapped onto a second line; of three the primary one is widest, two share
 * the row equally. */
const expectActionsInOneRow = async (page: Page, count: number) => {
  const actions = page.getByTestId('agent-actions').getByRole('link')
  await expect(actions).toHaveCount(count)
  const boxes = await Promise.all((await actions.all()).map(async (a) => (await a.boundingBox())!))
  for (const box of boxes) {
    expect(box.y).toBe(boxes[0].y)
    expect(box.height).toBe(44)
  }
  if (count === 3) expect(boxes[0].width).toBeGreaterThan(boxes[1].width)
  expect(Math.abs(boxes[1].width - boxes[count - 1].width)).toBeLessThanOrEqual(1)
  if (count === 2) expect(Math.abs(boxes[0].width - boxes[1].width)).toBeLessThanOrEqual(1)
  const row = (await page.getByTestId('agent-actions').boundingBox())!
  expect(boxes[count - 1].x + boxes[count - 1].width).toBeLessThanOrEqual(row.x + row.width)
}

const inShell = async (page: Page, query = '') => {
  await page.goto(`/tests/harness/shell.html?data=mock&lang=en${query}`)
  await page.waitForFunction(() => (window as unknown as { frameReady?: boolean }).frameReady === true)
  return page.frameLocator('#app')
}

const appOpens = (page: Page) => page.evaluate(() => (window as unknown as { appOpens: unknown[] }).appOpens)

test('Desktop Lite shows one native runtime with private and owner roles', async ({ page }) => {
  await page.goto('/?data=mock&runtime=native')
  const runtimes = page.getByTestId('known-runtimes')
  await expect(runtimes.getByTestId('runtime-current').locator('li')).toHaveCount(1)
  await expect(runtimes.getByTestId('runtime-history')).toHaveCount(0)
  const row = runtimes.getByTestId('runtime-private')
  await expect(row.getByTestId('runtime-line')).toContainText('Provider · also the owner’s machine · Always on')
  await expect(row.getByTestId('runtime-toggle')).toHaveCount(0)
  await row.getByRole('link').click()
  const native = page.getByTestId('runtime-page')
  await expect(native.getByTestId('runtime-role')).toHaveText('Provider')
  await expect(native.getByTestId('runtime-default')).toHaveText('Owner’s default')
  await expect(native).toContainText('local IPC')
  await expect(native.getByTestId('runtime-toggle')).toHaveCount(0)
  await expect(native.getByTestId('runtime-make-default')).toHaveCount(0)
  await expect(native.getByTestId('runtime-remove')).toHaveCount(0)
  // Desktop access and the environment are the runtime's own configuration: shown, not edited here.
  await expect(native.getByTestId('runtime-baseline')).toHaveText('Standard environment')
  await expect(native.getByTestId('runtime-computer')).toHaveText('Desktop access: Screenshots')
  await expect(native.locator('select')).toHaveCount(0)
  await expect(native.getByTestId('runtime-config-hint')).toContainText('Settings > Agent Runtimes')
})

test('home shows the agent card and the work overview', async ({ page }) => {
  const errors = await open(page)
  const card = page.getByTestId('agent-card')
  await expect(card.getByRole('heading', { name: 'Jarvis' })).toBeVisible()
  await expect(card).toContainText('Your personal agent')
  await expect(card.getByTestId('agent-did')).toHaveText(AGENT)
  await expect(card.getByRole('button', { name: 'Edit profile' })).toBeVisible()
  await expect(card.getByTestId('open-default-session')).toHaveAccessibleName('Open session')
  await expect(card.getByTestId('open-agent-browser')).toHaveAccessibleName('Browser')
  await expect(card.getByRole('link', { name: 'Settings' })).toHaveAttribute('href', '#/agent')
  // A profile header across the page: the avatar, name, introduction and DID on the card's centre line.
  const middle = centerX((await card.boundingBox())!)
  for (const part of [card.locator('img, div[aria-hidden]').first(), card.getByRole('heading', { name: 'Jarvis' }), card.getByRole('button', { name: 'Copy DID' })]) {
    expect(Math.abs(centerX((await part.boundingBox())!) - middle)).toBeLessThanOrEqual(1)
  }
  expect((await card.boundingBox())!.width).toBeGreaterThan((await page.getByTestId('session-list').boundingBox())!.width)
  await expectActionsInOneRow(page, 3)

  const overview = page.getByTestId('work-overview')
  await expect(overview.getByTestId('stat-working')).toContainText('1')
  await expect(overview.getByTestId('stat-waiting')).toContainText('1')
  await expect(overview.getByTestId('stat-failed')).toContainText('1')
  await expect(overview.getByTestId('stat-total')).toContainText('5')
  // The model usage is one line, the most used model and its total, until it is opened.
  const summary = overview.getByTestId('model-summary')
  await expect(summary).toContainText('claude-sonnet-5-5')
  await expect(summary).toContainText('4.1M')
  const models = overview.getByTestId('model-row')
  await expect(models).toHaveCount(3)
  await expect(models.first()).toBeHidden()
  await expect(overview.getByText(/^Recorded since/)).toBeHidden()
  await summary.click()
  await expect(models.first()).toBeVisible()
  await expect(models.first()).toContainText('claude-sonnet-5-5')
  await expect(models.first()).toContainText('45k')
  await expect(models.first()).toContainText('660k')
  await expect(models.first()).toContainText('4.1M')
  await expect(overview.getByText(/^Recorded since/)).toBeVisible()
  expect(errors).toEqual([])
})

test('outside a zone the card opens the latest conversation and has no browser', async ({ page }) => {
  const errors = await open(page, '&zone=off')
  const card = page.getByTestId('agent-card')
  await expect(card.getByTestId('open-agent-browser')).toHaveCount(0)
  await expectActionsInOneRow(page, 2)
  await expect(card.getByTestId('open-default-session')).toHaveAttribute('href', `#/session/${UI}`)
  await card.getByTestId('open-default-session').click()
  await expect(page.getByTestId('session-summary')).toContainText(UI)
  expect(errors).toEqual([])
})

test('in a Desktop window the card and the session list ask the shell to open MessageHub', async ({ page }) => {
  const app = await inShell(page)
  const card = app.getByTestId('agent-card')
  await card.getByTestId('open-default-session').click()
  await expect.poll(() => appOpens(page)).toEqual([{ app: 'messagehub', path: `/?entityId=${encodeURIComponent(AGENT)}` }])
  await app.getByTestId(`home-session-${UI}`).getByRole('link').click()
  await expect.poll(async () => (await appOpens(page))[1]).toEqual({
    app: 'messagehub',
    path: `/?entityId=${encodeURIComponent(AGENT)}&sessionId=${encodeURIComponent(`dm:${AGENT}`)}`,
  })
  await card.getByTestId('open-agent-browser').click()
  await expect.poll(async () => (await appOpens(page))[2]).toEqual({ app: 'agent-browser', path: `/?agent=${encodeURIComponent(AGENT)}` })
  await app.getByTestId('runtime-add').click()
  await app.getByTestId('runtime-add-open').click()
  await expect.poll(async () => (await appOpens(page))[3]).toEqual({ app: 'settings', path: '/agent-runtimes' })
  await app.getByTestId('runtime-add-dialog').getByRole('button', { name: 'Close' }).click()
  // Nothing was left: the WebUI stays on its home page.
  await expect(card).toBeVisible()
  await expect(card.getByRole('alert')).toHaveCount(0)

  // When the system cannot open it, the link's own page opens in a new tab and the card says why.
  await page.context().route('https://test.buckyos.io/**', (route) => route.fulfill({ body: 'desktop' }))
  await page.evaluate(() => { (window as unknown as { appOpenReply: unknown }).appOpenReply = { ok: false, code: 'not_found' } })
  const popup = page.waitForEvent('popup')
  await card.getByTestId('open-default-session').click()
  expect((await popup).url()).toBe(`https://test.buckyos.io/messagehub?entityId=${encodeURIComponent(AGENT)}`)
  await expect(card.getByRole('alert')).toContainText('not_found')
})

test('in a tab of its own the card opens MessageHub’s own page in a tab, not the Desktop', async ({ page }) => {
  await open(page)
  // `vite dev` is its own system entry.
  const system = new URL(page.url()).origin
  await page.context().route(`${system}/app/**`, (route) => route.fulfill({ body: 'messagehub' }))
  const popup = page.waitForEvent('popup')
  await page.getByTestId('open-default-session').click()
  const tab = await popup
  await expect.poll(() => tab.url()).toBe(`${system}/app/messagehub?entityId=${encodeURIComponent(AGENT)}`)
  await expect(page.getByRole('alert')).toHaveCount(0)
})

test('home previews the workspaces used most recently; the page keeps every registration', async ({ page }) => {
  const errors = await open(page)
  const workspaces = page.getByTestId('workspaces')
  await expect(workspaces.getByRole('heading')).toContainText('Workspaces')
  await expect(workspaces.getByRole('heading')).toContainText('6')
  const previews = workspaces.locator('[data-testid^="workspace-preview-"]')
  await expect(previews).toHaveCount(5)
  // Most recently used first: the workspace a session is working in now.
  await expect(previews.first()).toHaveAttribute('data-testid', 'workspace-preview-ws-downloads')
  await expect(previews.first()).toContainText('Private runtime · /home/devtest/Downloads')
  await expect(previews.first()).toContainText('Weekly reports from shared downloads.')
  await expect(workspaces.getByTestId('workspace-preview-ws-photos')).toContainText('https://github.com/example/photos')
  await expect(workspaces.getByTestId('workspace-preview-ws-site')).toContainText("Owner's desktop · /Users/devtest/Sites/family")
  await expect(workspaces.getByTestId('workspace-preview-ws-scratch')).toHaveCount(0)

  await workspaces.getByTestId('workspaces-all').click()
  const all = page.getByTestId('workspaces-page')
  await expect(all.locator('[data-testid^="workspace-ws-"]')).toHaveCount(6)
  const downloads = all.getByTestId('workspace-ws-downloads')
  await expect(downloads).toContainText('ws-downloads')
  await expect(downloads).toContainText('Collaborative')
  await expect(downloads).toContainText('/home/devtest/Downloads')
  await expect(downloads).toContainText('1 unfinished sessions')
  await expect(downloads.getByRole('link', { name: /Summarize last week/ })).toHaveAttribute('href', `#/session/${WORK_RUNNING}`)
  await expect(downloads.getByRole('link', { name: 'art-weekly-report', exact: true })).toHaveAttribute('href', `#/session/${WORK_RUNNING}`)
  const archive = all.getByTestId('workspace-ws-design-archive')
  await expect(archive).toContainText('Archived')
  await expect(archive).toContainText('Runtime unavailable')
  await expect(archive).toContainText('studio-workstation')
  await expect(archive).toContainText('/projects/design/archive')
  await expect(archive).toContainText('registration is retained')
  await archive.getByRole('button', { name: 'Check access', exact: true }).click()
  await expect(archive).toContainText('Checked just now')
  await expect(archive).toContainText('Runtime unavailable')
  await expect(all.locator('[data-testid^="workspace-ws-"]')).toHaveCount(6)
  await page.reload()
  await expect(page.getByTestId('workspaces-page')).toBeVisible()
  await page.getByTestId('back-home').click()
  await expect(page.getByTestId('agent-card')).toBeVisible()
  expect(errors).toEqual([])
})

test('a workspace is added by hand in three steps: runtime, directory, result', async ({ page }) => {
  const errors = await open(page)
  await page.getByTestId('workspaces').getByTestId('workspace-add').click()
  const wizard = page.getByTestId('workspace-wizard')
  await expect(wizard.getByTestId('workspace-wizard-step')).toHaveText('Step 1 of 3')
  await expect(wizard).toContainText('on which machine the agent reaches the directory')
  const select = wizard.getByTestId('workspace-runtime-select')
  // Only runtimes that can hold a workspace: enabled, usable, writable, no end date.
  await expect(select.locator('option')).toHaveCount(3)
  await expect(select).toHaveValue('host')
  await select.selectOption('private')
  await wizard.getByRole('button', { name: 'Next' }).click()

  await expect(wizard.getByTestId('workspace-wizard-step')).toHaveText('Step 2 of 3')
  await expect(wizard).toContainText('On Private runtime')
  await expect(wizard.getByTestId('workspace-mode-import')).toHaveAttribute('aria-checked', 'true')
  await wizard.getByTestId('workspace-directory').fill('projects/blog')
  await wizard.getByTestId('workspace-url').fill('https://github.com/example/blog')
  await wizard.getByRole('button', { name: 'Add and check' }).click()

  // The check failed: nothing is registered, the reason is shown and the form can be corrected.
  const result = wizard.getByTestId('workspace-wizard-result')
  await expect(wizard.getByTestId('workspace-wizard-step')).toHaveText('Step 3 of 3')
  await expect(result.getByRole('alert')).toContainText('must be absolute')
  await expect(result).toContainText('not added')
  await wizard.getByRole('button', { name: 'Back' }).click()
  await expect(wizard.getByTestId('workspace-directory')).toHaveValue('projects/blog')
  await wizard.getByTestId('workspace-mode-create').click()
  await wizard.getByTestId('workspace-directory').fill('/home/devtest/projects/blog')
  await wizard.getByRole('button', { name: 'Add and check' }).click()
  await expect(wizard.getByRole('alert')).toContainText('required')
  await wizard.getByTestId('workspace-name').fill('Blog')
  await wizard.getByRole('button', { name: 'Add and check' }).click()
  await expect(result).toContainText('The workspace is registered.')
  await expect(result).toContainText('/home/devtest/projects/blog')
  await expect(result).toContainText('Available')
  await wizard.getByRole('button', { name: 'Done' }).click()
  await expect(wizard).toHaveCount(0)

  const workspaces = page.getByTestId('workspaces')
  await expect(workspaces.getByRole('heading')).toContainText('7')
  const first = workspaces.locator('[data-testid^="workspace-preview-"]').first()
  await expect(first).toContainText('Blog')
  await expect(first).toContainText('https://github.com/example/blog')
  expect(errors).toEqual([])
})

test('home lists the runtimes of this agent in three roles, with the retired ones folded away', async ({ page }) => {
  const errors = await open(page)
  const runtimes = page.getByTestId('known-runtimes')
  const current = runtimes.getByTestId('runtime-current')
  await expect(current.locator('li')).toHaveCount(3)
  await expect(current.locator('li').nth(0)).toHaveAttribute('data-testid', 'runtime-private')
  await expect(current.locator('li').nth(1)).toHaveAttribute('data-testid', 'runtime-host')
  await expect(current.locator('li').nth(2)).toHaveAttribute('data-testid', 'runtime-build-box')
  const container = current.getByTestId('runtime-private')
  await expect(container).toContainText('Private runtime')
  await expect(container.getByTestId('runtime-line')).toContainText('Provider · Always on')
  await expect(container.getByTestId('runtime-toggle')).toHaveCount(0)
  await expect(current.getByTestId('runtime-host').getByTestId('runtime-line')).toContainText('Owner’s default')
  await expect(current.getByTestId('runtime-host').getByTestId('runtime-toggle')).toHaveAttribute('aria-checked', 'true')
  await expect(current.getByTestId('runtime-build-box').getByTestId('runtime-line')).toContainText('Assigned')
  // The details live on the runtime's own page.
  await expect(runtimes.getByTestId('runtime-ext')).toHaveCount(0)
  await expect(runtimes.getByTestId('runtime-ext-packages')).toHaveCount(0)

  const history = runtimes.getByTestId('runtime-history')
  await expect(history).not.toHaveAttribute('open', '')
  await history.locator('summary').click()
  await expect(history.getByTestId('runtime-old-laptop')).toContainText('Old laptop')
  await expect(history.getByTestId('runtime-old-laptop')).toContainText('Last used 30 d ago · Used by 7 sessions')
  await history.getByTestId('runtime-old-laptop').getByRole('link').click()
  const retired = page.getByTestId('runtime-page')
  await expect(retired).toContainText('Retired')
  await expect(retired.getByTestId('runtime-actions')).toHaveCount(0)
  expect(errors).toEqual([])
})

test('a runtime page shows its declared environment and what its tool check found', async ({ page }) => {
  const errors = await open(page)
  await page.getByTestId('runtime-private').getByRole('link').click()
  const container = page.getByTestId('runtime-page')
  await expect(container.getByTestId('runtime-role')).toHaveText('Provider')
  await expect(container).toContainText('Available')
  await expect(container).toContainText('Built in')
  await expect(container.getByTestId('runtime-computer')).toHaveText('Desktop access: None')
  await expect(container.getByTestId('runtime-baseline')).toHaveText('Extended environment')
  // What a declared extended environment lacks is said once, on the extension line.
  await expect(container.getByTestId('runtime-tool-check')).toHaveCount(0)
  await expect(container.getByTestId('runtime-ext')).toHaveText('Extension tools: missing pandoc')
  await expect(container.getByTestId('runtime-ext')).toHaveClass(/text-warn/)
  await container.getByRole('button', { name: 'Check', exact: true }).click()
  await expect(container.getByTestId('runtime-ext')).toHaveText('Extension tools: complete, some from this machine (ffmpeg, python3)')
  await expect(container.getByTestId('runtime-ext')).toHaveClass(/text-mute/)
  await expect(container.getByTestId('runtime-ext-packages')).toContainText('ext-core 1.1.0')
  await expect(container.getByTestId('runtime-ext-packages')).toContainText('Extension Tools')
  await expect(container.getByTestId('runtime-usage')).toContainText('12 sessions')
  await expect(container.getByTestId('runtime-toggle')).toHaveCount(0)
  await expect(container.getByTestId('runtime-remove')).toHaveCount(0)

  await page.goto('/?data=mock#/runtime/host')
  await page.reload()
  const host = page.getByTestId('runtime-page')
  await expect(host.getByRole('heading', { level: 1 })).toHaveText("Owner's desktop")
  await expect(host.getByTestId('runtime-default')).toHaveText('Owner’s default')
  await expect(host).toContainText('/Users/devtest')
  await expect(host).toContainText('macos · zsh')
  await expect(host.getByTestId('runtime-baseline')).toHaveText('Standard environment')
  await expect(host.getByTestId('runtime-tool-check')).toHaveText('Tools missing: aicc-tool, gen_image')
  await expect(host.getByTestId('runtime-ext')).toHaveText('Extension tools: missing pandoc, tesseract')
  await expect(host.getByTestId('runtime-ext')).toHaveClass(/text-mute/)
  await expect(host.getByTestId('runtime-computer')).toHaveText('Desktop access: Screenshots')
  await expect(host.locator('select')).toHaveCount(0)
  await expect(host.getByTestId('runtime-config-hint')).toContainText('Settings > Agent Runtimes')
  expect(errors).toEqual([])
})

test('a runtime with sessions in progress is not disabled or removed: the sessions are shown', async ({ page }) => {
  const errors = await open(page)
  const host = page.getByTestId('known-runtimes').getByTestId('runtime-host')
  await host.getByTestId('runtime-toggle').click()
  const dialog = page.getByTestId('runtime-impact')
  await expect(dialog).toContainText("“Owner's desktop” is in use")
  await expect(dialog.getByTestId('runtime-impact-sessions')).toContainText('Summarize last week')
  await expect(dialog.getByTestId('runtime-impact-sessions').getByRole('link')).toHaveAttribute('href', `#/session/${WORK_RUNNING}`)
  await expect(dialog.getByRole('button', { name: 'Disable', exact: true })).toHaveCount(0)
  await dialog.getByRole('button', { name: 'Close', exact: true }).click()
  await expect(dialog).toHaveCount(0)
  await expect(host.getByTestId('runtime-toggle')).toHaveAttribute('aria-checked', 'true')
  await expect(host.getByTestId('runtime-line')).toContainText('Owner’s default')

  await host.getByRole('link').click()
  await page.getByTestId('runtime-remove').click()
  await expect(dialog).toContainText('then remove it')
  await expect(dialog.getByTestId('runtime-impact-sessions')).toContainText('Summarize last week')
  await expect(dialog.getByRole('button', { name: 'Remove', exact: true })).toHaveCount(0)
  await expect(page.getByTestId('runtime-remove-dialog')).toHaveCount(0)
  expect(errors).toEqual([])
})

test('a disabled runtime stays listed and keeps its default mark; a removed one moves to the history', async ({ page }) => {
  const errors = await open(page)
  const runtimes = page.getByTestId('known-runtimes')
  await runtimes.getByTestId('runtime-build-box').getByRole('link').click()
  const detail = page.getByTestId('runtime-page')
  await detail.getByTestId('runtime-make-default').click()
  await expect(detail.getByTestId('runtime-default')).toHaveText('Owner’s default')
  await page.getByTestId('back-home').click()

  const box = runtimes.getByTestId('runtime-build-box')
  await expect(box.getByTestId('runtime-line')).toContainText('Owner’s default')
  await expect(runtimes.getByTestId('runtime-host').getByTestId('runtime-line')).toContainText('Assigned')
  await box.getByTestId('runtime-toggle').click()
  await expect(box.getByTestId('runtime-toggle')).toHaveAttribute('aria-checked', 'false')
  await expect(box.getByTestId('runtime-line')).toContainText('Owner’s default')
  await expect(runtimes.getByTestId('runtime-current').locator('li')).toHaveCount(3)
  await box.getByRole('link').click()
  await expect(detail.getByTestId('runtime-default')).toHaveText('Owner’s default (off)')
  await detail.getByTestId('runtime-toggle').click()
  await expect(detail.getByTestId('runtime-default')).toHaveText('Owner’s default')

  await detail.getByTestId('runtime-remove').click()
  const dialog = page.getByTestId('runtime-remove-dialog')
  await expect(dialog).toContainText('Remove “Build box” from this agent?')
  await expect(dialog).toContainText('The device stays in the runtime catalog and can be assigned again')
  await expect(dialog.getByTestId('runtime-remove-impact')).toContainText('Used by 4 sessions')
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await detail.getByTestId('runtime-remove').click()
  await dialog.getByRole('button', { name: 'Remove', exact: true }).click()
  await expect(page.getByTestId('agent-card')).toBeVisible()
  await expect(runtimes.getByTestId('runtime-current').locator('li')).toHaveCount(2)
  await expect(runtimes.getByTestId('runtime-current').getByTestId('runtime-build-box')).toHaveCount(0)
  await runtimes.getByTestId('runtime-history').locator('summary').click()
  await expect(runtimes.getByTestId('runtime-history').getByTestId('runtime-build-box')).toContainText('Used by 4 sessions')
  expect(errors).toEqual([])
})

test('adding a runtime leads to the Desktop catalog', async ({ page }) => {
  await open(page)
  const runtimes = page.getByTestId('known-runtimes')
  await expect(runtimes).toContainText('Settings > Agent Runtimes')
  // The add actions are text buttons: no frame, no ground until pointed at, still a finger's height.
  for (const add of [runtimes.getByTestId('runtime-add'), page.getByTestId('workspaces').getByTestId('workspace-add')]) {
    await expect(add).toHaveCSS('border-top-width', '0px')
    await expect(add).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)')
    expect((await add.boundingBox())!.height).toBeGreaterThanOrEqual(44)
  }
  await runtimes.getByTestId('runtime-add').click()
  const dialog = page.getByTestId('runtime-add-dialog')
  await expect(dialog).toContainText('assigned to an agent there')
  await expect(dialog.getByTestId('runtime-add-open')).toHaveAttribute('href', 'https://test.buckyos.io/?settings=agent-runtimes')
  await dialog.getByRole('button', { name: 'Close' }).click()
  await expect(dialog).toHaveCount(0)
})

test('relocation keeps identity and exposes errors without hiding the registration', async ({ page }) => {
  await open(page)
  await page.getByTestId('workspaces-all').click()
  const workspace = page.getByTestId('workspace-ws-project-notes')
  await workspace.getByRole('button', { name: 'Locate moved workspace' }).click()
  const dialog = page.getByRole('dialog', { name: 'Locate moved workspace' })
  await dialog.getByTestId('workspace-runtime-select').selectOption('container')
  await dialog.getByLabel('Directory', { exact: true }).fill('/home/devtest/Downloads')
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(dialog.getByRole('alert')).toContainText('identity does not match')
  await expect(workspace).toContainText('/home/devtest/Projects/notes-old')
  await dialog.getByLabel('Directory', { exact: true }).fill('/home/devtest/Projects/notes')
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(dialog).toBeHidden()
  await expect(workspace).toContainText('ws-project-notes')
  await expect(workspace).toContainText('/home/devtest/Projects/notes')
  await expect(workspace).toContainText('Archived')
  await expect(workspace).toContainText('Available')
  await expect(workspace).not.toContainText('Directory missing')
})

test('sessions open in MessageHub when they are conversations, else on their detail page', async ({ page }) => {
  await open(page)
  const list = page.getByTestId('session-list')
  await expect(list.getByTestId('open-default-session')).toHaveCount(0)
  await expect(page.getByTestId('agent-card').getByTestId('open-default-session')).toHaveAttribute(
    'href',
    `https://test.buckyos.io/messagehub?entityId=${encodeURIComponent(AGENT)}`,
  )
  // Only root sessions are listed until a tree is expanded.
  await expect(list.getByRole('listitem')).toHaveCount(2)
  const ui = list.getByTestId(`home-session-${UI}`)
  await expect(ui).toContainText('Chat with devtest')
  await expect(ui.getByRole('link')).toHaveAttribute(
    'href',
    `https://test.buckyos.io/messagehub?entityId=${encodeURIComponent(AGENT)}&sessionId=${encodeURIComponent(`dm:${AGENT}`)}`,
  )
  await expect(list.getByTestId(`home-session-${CHECK}`).getByRole('link')).toHaveAttribute('href', `#/session/${CHECK}`)

  await ui.getByRole('button', { name: /Show sub sessions \(2\)/ }).click()
  const running = list.getByTestId(`home-session-${WORK_RUNNING}`)
  await expect(running).toContainText('Working')
  await expect(list.getByTestId(`home-session-${WORK_PENDING}`)).toContainText('Done')
  await expect(list.getByTestId(`home-session-${WORK_FAILED}`)).toHaveCount(0)
  await running.getByRole('button', { name: /Show sub sessions \(1\)/ }).click()
  await expect(list.getByTestId(`home-session-${WORK_FAILED}`)).toContainText('Failed')
  await ui.getByRole('button', { name: /Hide sub sessions/ }).click()
  await expect(list.getByRole('listitem')).toHaveCount(2)

  await ui.getByRole('button', { name: /Show sub sessions/ }).click()
  await running.getByRole('link').click()
  await expect(page.getByTestId('session-summary')).toContainText(WORK_RUNNING)
  await page.getByRole('link', { name: 'Home' }).click()
  await expect(page.getByTestId('agent-card')).toBeVisible()
})

test('the profile is edited from the card', async ({ page }) => {
  await fakeZone(page)
  await open(page)
  const card = page.getByTestId('agent-card')
  await card.getByRole('button', { name: 'Edit profile' }).click()
  const dialog = page.getByRole('dialog', { name: 'Edit profile' })
  await dialog.getByLabel('Name').fill('')
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(dialog.getByRole('alert')).toContainText('A name is required')
  await dialog.getByLabel('Name').fill('Friday')
  await dialog.getByLabel(/About/).fill('Keeps the house in order.')
  await dialog.getByRole('button', { name: 'Change photo' }).click()
  expect(await pickerParams(page)).toMatchObject({ mode: 'open', allowLocal: true, accept: [{ mime: 'image/*' }] })
  await pickLocal(page, {
    name: 'a.png',
    mimeType: 'image/png',
    buffer: Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==', 'base64'),
  })
  await expect(dialog.getByRole('button', { name: 'Remove photo' })).toBeVisible()
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(dialog).toBeHidden()
  await expect(card.getByRole('heading', { name: 'Friday' })).toBeVisible()
  await expect(card).toContainText('Keeps the house in order.')
  await expect(card.locator('img')).toHaveAttribute('src', /^data:image\/jpeg/)
})

test('the Telegram channel is bound, replaced and unbound from Edit profile, apart from Save', async ({ page }) => {
  await open(page)
  await page.getByTestId('agent-card').getByRole('button', { name: 'Edit profile' }).click()
  const dialog = page.getByRole('dialog', { name: 'Edit profile' })
  const channel = dialog.getByTestId('channel-telegram')
  await expect(channel.getByTestId('channel-state')).toHaveText('Not bound')
  await expect(channel).toContainText('through a bot you create')
  await channel.getByRole('button', { name: 'Bind' }).click()
  const token = channel.getByLabel('Bot Token')
  await expect(token).toHaveAttribute('type', 'password')
  await expect(channel).toContainText('From @BotFather')
  await token.fill('12345:short')
  await expect(channel).toContainText('does not look like a Telegram bot token')
  await expect(channel.getByRole('button', { name: 'Bind' })).toBeDisabled()
  await token.fill('404012345:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA')
  await channel.getByRole('button', { name: 'Bind' }).click()
  await expect(channel.getByRole('alert')).toContainText('Telegram did not accept this Bot Token')
  await token.fill('7012345678:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw')
  // Enter binds the channel; it does not save (or close) the profile.
  await token.press('Enter')
  await expect(channel.getByTestId('channel-bot')).toHaveText('@7012345678')
  await expect(channel.getByTestId('channel-state')).toHaveText('Bound')
  await expect(dialog).toBeVisible()
  await expect(channel.getByLabel('Bot Token')).toHaveCount(0)

  await channel.getByRole('button', { name: 'Replace' }).click()
  await channel.getByLabel('Bot Token').fill('7099999999:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw')
  await channel.getByRole('button', { name: 'Bind' }).click()
  await expect(channel.getByTestId('channel-bot')).toHaveText('@7099999999')

  await channel.getByRole('button', { name: 'Unbind' }).click()
  await expect(channel).toContainText('Unbind @7099999999?')
  await channel.getByRole('button', { name: 'Cancel' }).click()
  await expect(channel.getByTestId('channel-bot')).toHaveText('@7099999999')
  await channel.getByRole('button', { name: 'Unbind' }).click()
  await channel.getByRole('group', { name: 'Unbind' }).getByRole('button', { name: 'Unbind' }).click()
  await expect(channel.getByTestId('channel-bot')).toHaveCount(0)
  await expect(channel.getByTestId('channel-state')).toHaveText('Not bound')
  await expect(channel.getByRole('button', { name: 'Bind' })).toBeVisible()
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(dialog).toBeHidden()
})

test('without a Telegram identity the channel says why and leads to the owner\'s profile', async ({ page }) => {
  const app = await inShell(page, '&tunnel=no-identity')
  await app.getByTestId('agent-card').getByRole('button', { name: 'Edit profile' }).click()
  const channel = app.getByTestId('channel-telegram')
  await expect(channel).toContainText('cannot tell which Telegram messages come from you')
  await expect(channel.getByRole('button', { name: 'Bind' })).toHaveCount(0)
  await channel.getByRole('link', { name: 'Add it' }).click()
  await expect.poll(() => appOpens(page)).toEqual([{ app: 'users-agents', path: '/self' }])
  await channel.getByRole('button', { name: 'Check again' }).click()
  await expect(channel.getByRole('button', { name: 'Bind' })).toBeVisible()
})

test('outside a zone Edit profile has no message channel', async ({ page }) => {
  await open(page, '&zone=off')
  await page.getByTestId('agent-card').getByRole('button', { name: 'Edit profile' }).click()
  await expect(page.getByRole('dialog', { name: 'Edit profile' }).getByLabel('Name')).toBeVisible()
  await expect(page.getByTestId('channel-section')).toHaveCount(0)
})

test.describe('on a phone', () => {
  test.use({ viewport: { width: 375, height: 740 }, hasTouch: true, isMobile: true })

  test('home fits the screen', async ({ page }) => {
    await open(page)
    await expect(page.getByTestId('model-row')).toHaveCount(3)
    await expectActionsInOneRow(page, 3)
    // The overview is a row of numbers and one line of model usage.
    expect((await page.getByTestId('work-overview').boundingBox())!.height).toBeLessThanOrEqual(160)
    await page.getByTestId(`home-session-${UI}`).getByRole('button', { name: /Show sub sessions/ }).click()
    await expect(page.getByTestId(`home-session-${WORK_RUNNING}`)).toBeVisible()
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)
    expect(overflow).toBeLessThanOrEqual(0)
    for (const target of await page.getByTestId('session-list').getByRole('link').all()) {
      expect((await target.boundingBox())!.height).toBeGreaterThanOrEqual(44)
    }
    await page.screenshot({ path: 'test-results/home-mobile.png', fullPage: true })
    await page.goto('/?data=mock&lang=zh')
    await expect(page.getByTestId('work-overview')).toContainText('工作概况')
    await page.screenshot({ path: 'test-results/home-mobile-zh.png', fullPage: true })
  })

  test('the detail pages in the home style fit the screen', async ({ page }) => {
    await open(page)
    const overflow = () => page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)
    for (const [hash, testId] of [['#/memory', 'memory-page'], ['#/workspaces', 'workspaces-page'], ['#/runtime/host', 'runtime-page']]) {
      await page.goto(`/?data=mock&lang=zh${hash}`)
      await expect(page.getByTestId(testId)).toBeVisible()
      await expect(page.getByTestId(testId).locator('.card').first()).toBeVisible()
      expect(await overflow()).toBeLessThanOrEqual(0)
      await page.screenshot({ path: `test-results/${testId}-mobile-zh.png`, fullPage: true })
      await page.reload()
      await expect(page.getByTestId(testId)).toBeVisible()
    }
    await page.goto('/?data=mock&scene=restart')
    await expect(page.getByTestId('interrupted')).toBeVisible()
    expect(await overflow()).toBeLessThanOrEqual(0)
    await page.screenshot({ path: 'test-results/home-interrupted-mobile.png', fullPage: true })
  })
})

test('home on a wide screen', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await open(page)
  await expect(page.getByTestId('model-row')).toHaveCount(3)
  await page.screenshot({ path: 'test-results/home-desktop.png', fullPage: true })
})

test('a runtime whose tool check found commands waiting for their online item says so after the extension line', async ({ page }) => {
  const errors = await open(page)
  await page.getByTestId('known-runtimes').getByTestId('runtime-build-box').getByRole('link').click()
  const detail = page.getByTestId('runtime-page')
  await expect(detail.getByTestId('runtime-ext')).toHaveText('Extension tools: complete · waiting for download: chromium, page-render')
  await expect(detail.getByTestId('runtime-ext')).toHaveClass(/text-mute/)
  expect(errors).toEqual([])
})
