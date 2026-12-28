import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from '../fixtures/desktop'

const STORAGE_KEY = 'buckyos.mock.control-panel.v1'

async function mockState(page: Page) {
  return page.evaluate(key => JSON.parse(localStorage.getItem(key)!), STORAGE_KEY)
}

test('an administrator invites a user by password link; the recipient sets a name and password and is signed in', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/?scenario=normal')
  await openFromAllApps(page, 'users-agents')
  const win = page.getByTestId('window-users-agents')
  await win.getByLabel('Add User').click()
  await win.getByRole('button', { name: 'Invite a user to this Zone' }).click()

  // Password is the default credential: no DID or Google email to fill in.
  await expect(win.getByLabel('Login credential')).toHaveValue('password')
  await expect(win.getByLabel('Recipient DID')).toHaveCount(0)
  await win.getByLabel('Local username').fill('Erin')
  await win.getByLabel('User type').selectOption('limited')
  await win.getByRole('button', { name: 'Create invitation link' }).click()
  await expect(win.getByText('It is shown only this once')).toBeVisible()
  const link = await win.getByLabel('Invitation link').inputValue()
  expect(new URL(link).hash).toMatch(/^#s=uinv_/)

  // The recipient has no account and no BuckyOS.
  await page.evaluate(key => {
    const state = JSON.parse(localStorage.getItem(key)!)
    state.session = { kind: 'anonymous' }
    localStorage.setItem(key, JSON.stringify(state))
  }, STORAGE_KEY)
  await page.goto(link)
  const form = page.getByTestId('user-invite-password-form')
  await expect(form).toBeVisible()
  await expect(page.getByTestId('user-invite-user-id').locator('input')).toHaveValue('erin')
  await form.getByLabel('Display name (optional)').fill('Erin E.')
  await form.getByLabel('Password', { exact: true }).fill('short')
  await form.getByLabel('Confirm password').fill('short')
  await page.getByTestId('user-invite-password-submit').click()
  await expect(form.getByText('Use at least 8 characters.')).toBeVisible()
  await form.getByLabel('Password', { exact: true }).fill('erin-password-1')
  await form.getByLabel('Confirm password').fill('erin-password-1')
  await page.getByTestId('user-invite-password-submit').click()
  await page.waitForURL(url => url.pathname === '/')

  const state = await mockState(page)
  const invite = Object.values(state.user_invites as Record<string, Record<string, unknown>>)[0]
  expect(invite).toMatchObject({ state: 'accepted', accepted_user_id: 'erin', default_user_type: 'limited' })
  expect(state.zone_users.erin).toEqual({ user_type: 'limited', is_local: true, show_name: 'Erin E.' })
  expect(state.account.user_id).toBe('erin')
  expect(state.session).toMatchObject({ kind: 'account', auth_method: 'password' })

  // The link is spent: opening it again only points to the sign-in page.
  await page.goto(link)
  await expect(page.getByTestId('user-invite-accepted')).toContainText('Sign in as erin')
  await expect(page.getByTestId('user-invite-password-form')).toHaveCount(0)
})

async function seedPasswordInvite(page: Page, loginDenial?: string) {
  await page.addInitScript(({ key, detail }) => {
    if (sessionStorage.getItem('password-invite-seeded')) return
    localStorage.setItem(key, JSON.stringify({
      session: { kind: 'anonymous' },
      login_denial: detail ? { reason: 'credential_state', detail } : undefined,
      zone_users: { gina: { user_type: 'user', state: 'pending', is_local: true } },
      user_invites: {
        'invite-gina': {
          invite_id: 'invite-gina', created_by: 'alice', created_at: 1, state: 'pending',
          target_user_id: 'gina', default_user_type: 'user', link_secret: 'uinv_right',
        },
      },
    }))
    sessionStorage.setItem('password-invite-seeded', '1')
  }, { key: STORAGE_KEY, detail: loginDenial })
}

test('a clock mismatch after activation keeps the account ready and offers sign-in', async ({ page }) => {
  await seedPasswordInvite(page, 'login_nonce_too_old')
  await page.addInitScript(() => localStorage.setItem('buckyos.prototype.locale.v1', 'zh-CN'))
  await page.goto('/users/invite/invite-gina#s=uinv_right')
  const form = page.getByTestId('user-invite-password-form')
  await form.getByLabel('密码', { exact: true }).fill('gina-password-1')
  await form.getByLabel('确认密码').fill('gina-password-1')
  await page.getByTestId('user-invite-password-submit').click()
  await expect(page.getByTestId('user-invite-accepted')).toContainText('账号已启用')
  await expect(page.getByText(/请求时间落后于服务器时间.*检查本机和服务器的时间是否同步/)).toBeVisible()
  await expect(page.getByRole('link', { name: '登录' })).toBeVisible()
})

test('a password invitation link missing its secret asks for the complete link', async ({ page }) => {
  await seedPasswordInvite(page)
  // A fresh document each time: a change of fragment alone does not reload the page.
  for (const suffix of ['', '#s=uinv_wrong']) {
    await page.goto('about:blank')
    await page.goto(`/users/invite/invite-gina${suffix}`)
    await expect(page.getByTestId('user-invite-incomplete')).toBeVisible()
    await expect(page.getByTestId('user-invite-password-form')).toHaveCount(0)
  }
  await page.goto('about:blank')
  await page.goto('/users/invite/invite-gina#s=uinv_right')
  await expect(page.getByTestId('user-invite-password-form')).toBeVisible()
})

test('deleting the reserved account before acceptance makes the link unavailable', async ({ page }) => {
  await page.addInitScript(key => {
    localStorage.setItem(key, JSON.stringify({
      session: { kind: 'anonymous' },
      zone_users: { frank: { user_type: 'user', state: 'deleted', is_local: true } },
      user_invites: {
        'invite-frank': {
          invite_id: 'invite-frank', created_by: 'alice', created_at: 1, state: 'pending',
          target_user_id: 'frank', default_user_type: 'user', link_secret: 'uinv_frank',
        },
      },
    }))
  }, STORAGE_KEY)
  await page.goto('/users/invite/invite-frank#s=uinv_frank')
  await expect(page.getByTestId('user-invite-unavailable')).toBeVisible()
  await expect(page.getByTestId('user-invite-password-form')).toHaveCount(0)
})
