import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from '../fixtures/desktop'
import type { Command, Device, Layout, Tab } from '../../../src/app/terminal/rpc'

const local: Device = { device_id: 'ood1', kind: 'local', name: 'OOD1', os: 'Windows' }
const remote: Device = { device_id: 'lab-12345678', kind: 'remote', name: 'dev-box', os: 'Linux' }
const devices = [local, remote, { ...remote, device_id: 'lab-87654321', reason: 'read_only' }]
const first: Tab = { ...local, id: 'first', title: '', pending_close: false }

async function desktop(page: Page, owner = true) {
  const state = {
    error: '', offline: false, revoked: false, readonly: false, unavailable: false, exited: false,
    layout: { tabs: [first], selected: first.id, revision: 1 } as Layout,
    commands: [] as Command[],
    calls: [] as string[], input: '', cols: 80, rows: 24, append: '', dropInput: false, receivedBackground: false,
  }
  await page.route('**/src/runtime.ts*', route => route.fulfill({
    contentType: 'text/javascript',
    body: 'export const DESKTOP_USE_MOCK = false; export const isMockRuntime = () => false; export const waitForMockLatency = async () => {};',
  }))
  await page.route('**/src/main.tsx*', async route => {
    const response = await route.fetch()
    const setup = `
      const account = { user_id: 'alice', user_name: 'alice', user_type: 'admin', session_token: 'fixture' }
      Object.assign(buckyos, {
        initBuckyOS: async () => {},
        getZoneHostName: () => 'localhost',
        getZoneServiceURL: () => '/kapi/control-panel',
        getAppId: () => 'control-panel',
        getTaskManagerClient: () => ({ listTaskSchemas: async () => [] }),
        getCurrentIdentity: async () => ({ kind: 'account', ...account, did: 'did:test:alice', zone_host: 'localhost', restricted: false }),
        getAccountInfo: async () => account,
        getServiceRpcClient: () => ({ getSessionToken: () => account.session_token, call: async (method, params) => {
          if (method === 'apps.list') return {user_id: 'alice', is_zone_owner: ${owner}, total: 0, apps: []}
          if (method.startsWith('terminal.')) return window.terminalRpc(method.slice(9), params)
          if (method === 'system.metrics') return {cpu: {usagePercent: 1}, memory: {usagePercent: 1}, disk: {usagePercent: 1}, network: {}}
          if (method === 'agent.list') return { agents: [] }
          if (method === 'user.main_agent.get') return { agent_id: null, did: null, explicit: false }
          if (method === 'notify.list') return { items: [], next_cursor: null }
          if (method === 'user.get') return account
          return {}
        }}),
      });
    `
    await route.fulfill({ response, body: setup + await response.text() })
  })
  await page.route('**/api/desktop', route => route.fulfill({ json: {
    ok: true, data: route.request().postDataJSON().action === 'items.list'
      ? { path: '/home/alice/Desktop', created: false, items: [] }
      : { value: null, exists: false },
  } }))
  await page.exposeFunction('terminalRpc', async (method: string, params: Record<string, string>) => {
    state.calls.push(method)
    const { layout, error } = state
    if (error) return { error }
    const tab = layout.tabs.find(item => item.id === params.id)
    const lease = state.readonly ? null : 'token'
    switch (method) {
      case 'open':
        if (!layout.tabs.length) {
          layout.tabs = [first]
          layout.selected = first.id
          layout.revision++
        }
        return layout
      case 'layout': return layout
      case 'read': {
        if (params.wait) await new Promise(resolve => setTimeout(resolve, 250))
        const revision = layout.revision
        if (tab?.kind === 'remote') {
          if (state.revoked) return { state: 'blocked', reason: 'revoked', revision }
          if (state.offline) return { state: 'offline', reason: 'offline', revision }
          return { state: 'running', lease, revision, commands: state.commands.map(item => params.known?.includes(item.id) ? { id: item.id, unchanged: true } : item) }
        }
        if (state.unavailable) return { state: 'failed', reason: 'host_account', revision }
        const reset = params.after == null
        const extra = tab?.id === first.id && !(+params.after >= 2) ? state.append : ''
        if (extra) state.receivedBackground = true
        const bytes = (reset ? '\x1b[32mPS C:\\demo>\x1b[0m 中文\x1b[6n' : '') + extra
        return {
          revision, lease, reset, cursor: state.append ? 2 : 1, cols: state.cols, rows: state.rows,
          state: state.exited ? 'exited' : 'running', exit_code: 0, exit_time: Date.now(),
          data: Buffer.from(bytes).toString('base64'),
        }
      }
      case 'devices': return { devices }
      case 'create':
        layout.tabs.push({ ...devices.find(item => item.device_id === params.device_id)!, id: params.id, title: '', pending_close: false })
        layout.selected = params.id
        break
      case 'select': layout.selected = params.id; break
      case 'rename': layout.tabs = layout.tabs.map(item => item.id === params.id ? { ...item, title: params.title } : item); break
      case 'reorder': layout.tabs.sort((a, b) => params.ids.indexOf(a.id) - params.ids.indexOf(b.id)); break
      case 'close':
        layout.tabs = layout.tabs.filter(item => item !== tab)
        if (layout.selected === params.id) layout.selected = layout.tabs.at(-1)?.id ?? null
        break
      case 'retry': state.unavailable = false; break
      case 'takeover': state.readonly = false; return { lease: 'token' }
      case 'resize':
        state.cols = +params.cols
        state.rows = +params.rows
        return { ok: true }
      case 'input':
        state.input += params.data
        if (state.dropInput) throw new Error('lost acknowledgement')
        return { ok: true }
      case 'exec':
        state.commands.push({ id: params.operation_id, state: 'completed', stdout: 'disk output', exit_code: 0 })
        layout.revision++
        return { ok: true }
      default: return { ok: true }
    }
    layout.revision++
    return layout
  })
  await page.goto('/')
  return state
}

test('Terminal fits the new font size without restarting the session', async ({ page }) => {
  const state = await desktop(page)
  await openFromAllApps(page, 'terminal')
  const rows = page.getByTestId('window-terminal').locator('.xterm-rows')
  await expect(rows).toContainText('中文')
  await expect.poll(() => state.calls).toContain('resize')
  const cols = state.cols
  const settings = await page.context().newPage()
  await settings.goto('/app/settings/appearance')
  await settings.getByTestId('settings-font-size').getByText('Extra large').click()
  await expect.poll(() => state.cols).toBeLessThan(cols)
  await expect(rows).toContainText('中文')
  expect(state.calls).not.toContain('detach')
  await settings.close()
})

test('Terminal restores a real emulator, sends keys once and keeps sessions when its window closes', async ({ page }) => {
  const state = await desktop(page)
  await openFromAllApps(page, 'terminal')
  const win = page.getByTestId('window-terminal')
  const input = win.getByRole('textbox', { name: 'Terminal input' })
  await expect(input).toBeFocused()
  await expect(win.locator('.xterm-rows')).toContainText('中文')
  expect(state.input).toBe('')
  await page.keyboard.type('abc')
  await page.keyboard.press('Enter')
  await page.keyboard.press('Control+c')
  await expect.poll(() => state.input).toBe('abc\r\x03')
  await input.evaluate(node => {
    const clipboardData = new DataTransfer()
    clipboardData.setData('text/plain', 'one\ntwo')
    node.dispatchEvent(new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }))
  })
  await expect(win.getByRole('button', { name: 'Cancel' })).toBeFocused()
  await win.getByRole('button', { name: 'Cancel' }).click()
  expect(state.input).toBe('abc\r\x03')
  await win.getByRole('tab', { name: 'OOD1' }).dblclick()
  await win.getByRole('textbox', { name: 'Rename tab' }).fill('Build')
  await win.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(win.getByRole('tab', { name: 'Build · OOD1' })).toBeVisible()
  await win.getByRole('button', { name: 'New terminal' }).click()
  await win.getByRole('button', { name: /OOD1 · Local terminal/ }).click()
  await expect(win.getByRole('tab')).toHaveCount(2)
  await expect(win.getByRole('tab', { selected: true })).toHaveText('OOD1 2')
  await expect(input).toBeFocused()
  state.append = '\r\nbackground output'
  await expect.poll(() => state.receivedBackground).toBe(true)
  await expect(input).toBeFocused()
  await win.getByRole('tab', { name: 'Build · OOD1' }).click()
  await expect(input).toBeFocused()
  await expect(win.locator('.terminal-pane:not([hidden]) .xterm-rows')).toContainText('background output')
  await win.getByRole('tab', { name: 'OOD1 2' }).click()
  await expect(input).toBeFocused()
  await win.getByRole('button', { name: 'Close tab · OOD1 2' }).click()
  await expect(win.getByRole('button', { name: 'Cancel' })).toBeFocused()
  await page.keyboard.press('Enter')
  await expect(win.getByRole('tab')).toHaveCount(2)
  await win.locator('.terminal-tab').first().dragTo(win.locator('.terminal-tab').last())
  await expect(win.getByRole('tab').first()).toHaveText('OOD1 1')
  await win.getByRole('button', { name: 'Close', exact: true }).click()
  await expect(win).toHaveCount(0)
  await expect.poll(() => state.calls.filter(method => method === 'detach')).toHaveLength(1)
  await openFromAllApps(page, 'terminal')
  await expect(win.getByRole('tab')).toHaveCount(2)
  await expect(win.getByRole('tab', { selected: true })).toHaveText('OOD1 1')
  expect(state.calls.filter(method => method === 'close' || method === 'create')).toEqual(['create'])
  await page.setViewportSize({ width: 390, height: 844 })
  await expect(page.getByTestId('mobile-header-title')).toHaveText('OOD1 1')
  await page.getByTestId('mobile-header-title-button').click()
  await page.getByText('Build · OOD1', { exact: true }).last().click()
  await expect(page.getByTestId('mobile-header-title')).toHaveText('Build · OOD1')
  await expect(input).toBeFocused()
  await expect(win.locator('.terminal-pane:not([hidden]) .xterm-rows')).toContainText('background output')
  await expect.poll(() => state.cols).toBeLessThan(55)
})

test('Terminal diagnostics only query existing results across reconnection and scrub output on revocation', async ({ page }) => {
  const state = await desktop(page)
  await openFromAllApps(page, 'terminal')
  const win = page.getByTestId('window-terminal')
  await win.getByRole('button', { name: 'New terminal' }).click()
  await expect(win.getByRole('button', { name: /dev-box · 87654321/ })).toBeDisabled()
  await win.getByRole('button', { name: /dev-box · 12345678/ }).click()
  const prompt = win.getByRole('textbox', { name: 'Enter a command' })
  await prompt.fill('df -h')
  await prompt.press('Enter')
  await expect(win).toContainText('disk output')
  await expect(win).toContainText('df -h')
  await expect(win).toContainText('Exit code 0')
  state.offline = true
  await expect(win).toContainText('Device offline')
  await expect(prompt).not.toBeEditable()
  await expect(win).toContainText('disk output')
  state.offline = false
  await expect(prompt).toBeEditable()
  await win.getByRole('button', { name: 'Close tab · OOD1' }).click()
  await win.getByRole('button', { name: 'End session', exact: true }).click()
  await expect(win.getByRole('tab')).toHaveCount(1)
  await page.reload()
  await openFromAllApps(page, 'terminal')
  await expect(win.getByRole('tab')).toHaveCount(1)
  await expect(win).toContainText('disk output')
  state.revoked = true
  await expect(win).toContainText('Device authorization revoked')
  await expect(win).not.toContainText('disk output')
  await expect(prompt).toHaveCount(0)
  expect(state.calls.filter(method => method === 'exec')).toHaveLength(1)
})

test('Terminal never auto-retries creation on load failure, supports explicit takeover and keeps final output', async ({ page }) => {
  const state = await desktop(page)
  state.error = 'storage'
  await openFromAllApps(page, 'terminal')
  const win = page.getByTestId('window-terminal')
  await expect(win).toContainText('Could not load or save')
  expect(state.calls).toEqual(['open'])
  state.error = ''
  state.unavailable = true
  await win.getByRole('button', { name: 'Retry' }).click()
  await expect(win).toContainText('No authorized host account')
  await expect(win.getByRole('button', { name: 'Choose another device' })).toBeVisible()
  state.readonly = true
  await win.getByRole('button', { name: 'Retry' }).click()
  await win.getByRole('button', { name: 'Take control here' }).click()
  await expect(win.getByRole('textbox', { name: 'Terminal input' })).toBeFocused()
  state.exited = true
  await expect(win).toContainText('Shell exited')
  await expect(win.locator('.xterm-rows')).toContainText('中文')
  await win.getByRole('button', { name: 'Close tab · OOD1' }).click()
  await expect(win.getByRole('tab')).toHaveCount(0)
  await expect(win.getByRole('button', { name: 'New terminal' })).toBeVisible()
  expect(state.calls.filter(method => method === 'create')).toHaveLength(0)
})

test('Terminal hides the launcher from an administrator who is not Zone Owner', async ({ page }) => {
  const state = await desktop(page, false)
  await page.getByTestId('desktop-taskbar-avatar').click()
  await page.getByTestId('taskbar-all-apps').click()
  await expect(page.getByTestId('all-apps-item-settings')).toBeVisible()
  await expect(page.getByTestId('all-apps-item-terminal')).toHaveCount(0)
  expect(state.calls).toHaveLength(0)
})

test('Terminal drops unacknowledged input, releases a page lease and clears the emulator on denial', async ({ page }) => {
  const state = await desktop(page)
  await openFromAllApps(page, 'terminal')
  const win = page.getByTestId('window-terminal')
  const input = win.getByRole('textbox', { name: 'Terminal input' })
  await expect(input).toBeFocused()
  await openFromAllApps(page, 'terminal')
  await expect(win).toHaveCount(1)
  expect(state.calls.filter(method => method === 'open')).toHaveLength(1)
  await input.focus()
  state.dropInput = true
  await page.keyboard.press('Enter')
  await expect(win).toContainText('Input paused')
  state.dropInput = false
  await expect(win).not.toContainText('Input paused')
  expect(state.input).toBe('\r')
  state.error = 'forbidden'
  await expect(win).toContainText('Zone Owner')
  await expect(win.locator('.xterm')).toHaveCount(0)
  await expect(win.getByRole('tab')).toHaveCount(0)
  state.error = ''
  await win.getByRole('button', { name: 'Retry' }).click()
  await expect(input).toBeFocused()
  const leaving = page.waitForRequest(request => request.url().endsWith('/kapi/control-panel'))
  await page.route('**/kapi/control-panel', route => route.fulfill({ json: { result: { ok: true } } }))
  await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent('pagehide')))
  const request = await leaving
  expect(request.postDataJSON().method).toBe('terminal.detach')
  expect(request.postDataJSON().params.client_id).toBeTruthy()
  expect(state.calls).not.toContain('close')
})

test('CP-01 a copy the browser refuses is said in the terminal until something else is selected', async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: () => Promise.reject(new DOMException('refused', 'NotAllowedError')) } })
    document.execCommand = () => false
  })
  await desktop(page)
  await openFromAllApps(page, 'terminal')
  const win = page.getByTestId('window-terminal')
  const row = win.locator('.xterm-rows > div').first()
  await expect(row).toContainText('demo')
  const box = (await row.boundingBox())!
  const select = async (from: number, to: number) => {
    await page.mouse.move(box.x + from, box.y + box.height / 2)
    await page.mouse.down()
    await page.mouse.move(box.x + to, box.y + box.height / 2, { steps: 4 })
    await page.mouse.up()
  }
  await select(2, 60)
  await page.keyboard.press('Control+Shift+C')
  const failed = win.getByRole('alert').filter({ hasText: 'Could not copy' })
  await expect(failed).toBeVisible()
  await select(10, 40)
  await expect(failed).toHaveCount(0)
})
