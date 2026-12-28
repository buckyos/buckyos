import { expect, test, type Page } from '@playwright/test'

const MOCK_KEY = 'buckyos.mock.control-panel.v1'
const ZONE_USERS = {
  alice: { user_type: 'admin' },
  bob: { user_type: 'user' },
  carol: { user_type: 'user', state: 'pending' },
  dave: { user_type: 'limited' },
}

declare global {
  interface Window {
    __cpCalls: Array<{ method: string; params: Record<string, unknown> }>
  }
}

async function recordControlPanel(page: Page) {
  await page.route('**/src/api/control_panel_mock.ts*', async (route) => {
    if (new URL(route.request().url()).searchParams.has('self-security-original')) {
      await route.continue()
      return
    }
    await route.fulfill({
      contentType: 'application/javascript',
      body: `
        import { callMockControlPanel as original } from '/src/api/control_panel_mock.ts?self-security-original';
        export * from '/src/api/control_panel_mock.ts?self-security-original';
        window.__cpCalls = [];
        export async function callMockControlPanel(method, params) {
          window.__cpCalls.push({ method, params });
          return original(method, params);
        }
      `,
    })
  })
}

async function stubVerifyHub(page: Page, wrongFirst = 0) {
  const requests: Array<Record<string, unknown>> = []
  await page.route('**/kapi/verify-hub', async (route) => {
    const request = route.request().postDataJSON()
    requests.push(request.params)
    if (requests.length <= wrongFirst) {
      await route.fulfill({ json: { error: 'InvalidPassword', sys: [request.sys[0]] } })
      return
    }
    await route.fulfill({ json: {
      result: { session_token: `self.${Buffer.from(JSON.stringify({ exp: Math.floor(Date.now() / 1000) + 180 })).toString('base64url')}.signature` },
      sys: [request.sys[0]],
    } })
  })
  return requests
}

async function seedMock(page: Page, state: Record<string, unknown>) {
  await page.addInitScript(([key, value]) => {
    if (!window.sessionStorage.getItem('mock-seeded')) {
      window.localStorage.setItem(key, value)
      window.sessionStorage.setItem('mock-seeded', '1')
    }
  }, [MOCK_KEY, JSON.stringify(state)] as const)
}

async function openSelf(page: Page) {
  await page.addInitScript(() => localStorage.setItem('buckyos.prototype.locale.v1', 'en'))
  await page.goto('/?scenario=normal')
  await page.getByTestId('desktop-taskbar-avatar').hover()
  await page.getByTestId('taskbar-profile-card').getByRole('button', { name: 'Manage account' }).click()
  const win = page.getByTestId('window-users-agents')
  await expect(win.getByTestId('self-security')).toBeVisible()
  return win
}

test('sudo shows clock guidance for a request ahead of the server time', async ({ page }) => {
  await page.route('**/kapi/verify-hub', route => route.fulfill({ json: {
    error: 'access denied',
    code: 'access_denied',
    data: { reason: 'credential_state', detail: 'login_nonce_in_future', adjust: { party: 'self', location: 'credential' } },
    sys: [route.request().postDataJSON().sys[0]],
  } }))
  const win = await openSelf(page)
  await win.getByTestId('self-password-change').click()
  const dialog = page.getByTestId('self-password-dialog')
  await dialog.getByTestId('self-password-current').fill('old-password')
  await dialog.getByTestId('self-password-new').fill('new-password-1')
  await dialog.getByTestId('self-password-again').fill('new-password-1')
  await dialog.getByTestId('self-password-submit').click()
  await expect(dialog.getByTestId('self-password-error')).toContainText('more than 8 hours ahead of the server time')
})

test('change password: the current password is checked first, the new one is entered twice', async ({ page }, testInfo) => {
  await recordControlPanel(page)
  const sudo = await stubVerifyHub(page, 1)
  const win = await openSelf(page)
  const security = win.getByTestId('self-security')
  await expect(security).not.toContainText('Two-Factor')
  await expect(security).not.toContainText('Last login')
  await expect(security).not.toContainText('Invalid Date')

  await security.getByTestId('self-password-change').click()
  const dialog = page.getByTestId('self-password-dialog')
  await expect(page.getByRole('dialog', { name: 'Change password' })).toBeVisible()
  await dialog.getByTestId('self-password-current').fill('old-password')
  await dialog.getByTestId('self-password-new').fill('short')
  await dialog.getByTestId('self-password-again').fill('short')
  await dialog.getByTestId('self-password-submit').click()
  await expect(dialog.getByTestId('self-password-error')).toHaveText('Use at least 8 characters.')

  await dialog.getByTestId('self-password-new').fill('new-password-1')
  await dialog.getByTestId('self-password-again').fill('new-password-2')
  await dialog.getByTestId('self-password-submit').click()
  await expect(dialog.getByTestId('self-password-error')).toHaveText('The two new passwords do not match.')
  expect(sudo).toHaveLength(0)

  await dialog.getByTestId('self-password-again').fill('new-password-1')
  await dialog.getByTestId('self-password-submit').click()
  await expect(dialog.getByTestId('self-password-error')).toHaveText('Incorrect password. Please try again.')
  await expect(dialog.getByTestId('self-password-current')).toHaveValue('')
  await page.screenshot({ path: testInfo.outputPath('self-password-wrong-current.png') })

  await dialog.getByTestId('self-password-current').fill('old-password')
  await dialog.getByTestId('self-password-submit').click()
  await expect(dialog).toHaveCount(0)
  await expect(security.getByTestId('self-password-changed')).toHaveText('Password changed. Use the new password the next time you sign in.')
  expect(sudo).toHaveLength(2)
  expect(sudo[1]).toMatchObject({ username: 'alice', aud: 'system-config', target: { kind: 'system', service_id: 'control-panel' } })
  const calls = await page.evaluate(() => window.__cpCalls.filter((call) => call.method === 'user.change_password'))
  expect(calls).toHaveLength(1)
  expect(calls[0].params.new_password_hash).toMatch(/^[A-Za-z0-9+/]{43}=$/)
  expect(calls[0].params.user_id).toBeUndefined()
  await page.screenshot({ path: testInfo.outputPath('self-password-changed.png') })
})

async function openLocalUser(page: Page, userId: string) {
  await page.addInitScript(() => localStorage.setItem('buckyos.prototype.locale.v1', 'en'))
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/?scenario=normal')
  await page.getByTestId('desktop-taskbar-avatar').hover()
  await page.getByTestId('taskbar-profile-card').getByRole('button', { name: 'Manage account' }).click()
  const win = page.getByTestId('window-users-agents')
  await win.locator(`[data-entity-id="${userId}"]`).click()
  await expect(win.getByTestId('local-user-delete')).toBeVisible()
  return win
}

test('an administrator resets another account\'s password with their own password, never the owner\'s', async ({ page }, testInfo) => {
  await seedMock(page, { zone_users: ZONE_USERS, zone_owner: 'alice' })
  await recordControlPanel(page)
  const sudo = await stubVerifyHub(page, 1)
  const win = await openLocalUser(page, 'bob')
  await win.getByTestId('local-user-password-reset').click()
  const dialog = page.getByTestId('local-user-password-dialog')
  await expect(page.getByRole('dialog', { name: 'Reset password for Bob' })).toBeVisible()
  await expect(dialog.getByLabel('Your password')).toBeVisible()
  await dialog.getByTestId('local-user-password-current').fill('admin-password')
  await dialog.getByTestId('local-user-password-new').fill('bob-new-password')
  await dialog.getByTestId('local-user-password-again').fill('bob-new-password')
  await dialog.getByTestId('local-user-password-submit').click()
  await expect(dialog.getByTestId('local-user-password-error')).toHaveText('Incorrect password. Please try again.')
  await dialog.getByTestId('local-user-password-current').fill('admin-password')
  await dialog.getByTestId('local-user-password-submit').click()
  await expect(dialog).toHaveCount(0)
  await expect(win.getByTestId('local-user-password-reset-done')).toContainText('Give Bob the new password')
  expect(sudo[1]).toMatchObject({ username: 'alice', aud: 'system-config', target: { kind: 'system', service_id: 'control-panel' } })
  const calls = await page.evaluate(() => window.__cpCalls.filter((call) => call.method === 'user.change_password'))
  expect(calls).toHaveLength(1)
  expect(calls[0].params.user_id).toBe('bob')
  expect(calls[0].params.new_password_hash).toMatch(/^[A-Za-z0-9+/]{43}=$/)
  await page.screenshot({ path: testInfo.outputPath('admin-password-reset.png') })
})

test('the Zone owner\'s account has no Reset password button for another administrator', async ({ page }) => {
  await seedMock(page, { zone_users: { ...ZONE_USERS, bob: { user_type: 'admin' } }, zone_owner: 'bob' })
  const win = await openLocalUser(page, 'bob')
  await expect(win.getByTestId('local-user-password-reset')).toHaveCount(0)
  await win.locator('[data-entity-id="dave"]').click()
  await expect(win.getByTestId('local-user-password-reset')).toBeVisible()
})

test('an account an administrator keeps from changing its password has no Change button', async ({ page }) => {
  await seedMock(page, { zone_users: { ...ZONE_USERS, alice: { user_type: 'admin', allow_password_change: false } } })
  const win = await openSelf(page)
  const security = win.getByTestId('self-security')
  await expect(security.getByTestId('self-password-managed')).toHaveText('Managed by an administrator')
  await expect(security.getByTestId('self-password-change')).toHaveCount(0)
})

test('social accounts: only Telegram is added, and nothing is kept that the Zone does not store', async ({ page }) => {
  const win = await openSelf(page)
  const social = win.getByTestId('social-accounts')
  const email = social.locator('[data-platform="email"]')
  await expect(email).toContainText('alice@example.com')
  await expect(email.getByRole('switch')).toHaveCount(0)
  await expect(email.getByRole('checkbox')).toHaveCount(0)
  await expect(email.getByRole('button')).toHaveCount(0)

  await social.getByTestId('social-add-telegram').click()
  const dialog = page.getByRole('dialog', { name: 'Telegram account' })
  await expect(dialog).not.toContainText('GitHub')
  await page.getByTestId('social-telegram-id').fill('424242424')
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(dialog).toHaveCount(0)
  const telegram = social.locator('[data-platform="telegram"]')
  await expect(telegram).toContainText('424242424')
  await expect(social.getByTestId('social-add-telegram')).toHaveCount(0)
  await expect(social).not.toContainText('new@example.com')

  await telegram.getByRole('button', { name: 'Remove telegram' }).click()
  await expect(telegram).toHaveCount(0)
  await expect(social.getByTestId('social-add-telegram')).toBeVisible()
  await expect(social.locator('[data-platform]')).toHaveCount(1)
})
