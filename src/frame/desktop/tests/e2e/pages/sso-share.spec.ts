import { expect, test, type Page } from '@playwright/test'
import type { ShareIdentities } from '../../../src/api/sso'

const inviteId = 'inv-MockDirectedShareForBob000000000'
const SHARE = '/sso/share/' + inviteId
const BOB = 'did:bns:bob'
const CAROL = 'did:web:carol.example.org'
const TARGET = 'https://notes.example.org/doc/42?mode=edit#comments'
const acceptCall = (source: string, did: string) => ({
  method: 'auth.share.accept', params: { invite_id: inviteId, source, expected_did: did },
})

async function mockInvitation(page: Page, identities: Partial<ShareIdentities> = {}, options: {
  recipient?: string
  unavailable?: string
  expiresAt?: number
  disableRegistration?: boolean
  didOnly?: boolean
} = {}) {
  const calls: { method: string, params: Record<string, string> }[] = []
  const pending: ((reply: { data: unknown, error?: string }) => void)[] = []
  await page.addInitScript(({ allowRegistration, session }) => {
    localStorage.setItem('buckyos.mock.control-panel.v1', JSON.stringify({
      session: session ? { kind: 'account', auth_method: 'password' } : { kind: 'anonymous' },
      account: session ? { user_id: 'bob', user_name: 'Bob', user_type: 'user', did: session } : undefined,
      sso: { settings: {
        did_login_enabled: true,
        self_register_enabled: allowRegistration,
        oauth_sources: [
          { id: 'work', display_name: 'Work', enabled: true },
          { id: 'school', display_name: 'School', enabled: true },
        ],
      } },
    }))
  }, { allowRegistration: !options.disableRegistration, session: identities.session })
  await page.exposeFunction('shareRpc', (method: string, params: Record<string, string>) => {
    if (method === 'auth.share.identity') return { data: { session: null, native: null, oauth: null, ...identities } }
    calls.push({ method, params })
    return new Promise((resolve) => pending.push(resolve))
  })
  const share = {
    audience: options.recipient ? { kind: 'directed', did: options.recipient } : { kind: 'open' },
    methods: options.didOnly
      ? { guest: false, password: false, self_register: false, did_login: true }
      : { guest: true, password: true, self_register: true, did_login: true, oauth: true },
    unavailable_reason: options.unavailable ?? null,
    expires_at: options.expiresAt,
    target_url: TARGET,
  }
  await page.route('**/src/api/control_panel_mock.ts*', async (route) => {
    if (new URL(route.request().url()).searchParams.has('share-original')) return route.continue()
    await route.fulfill({
      contentType: 'application/javascript',
      body: `
        import { callMockControlPanel as original } from '/src/api/control_panel_mock.ts?share-original'
        export * from '/src/api/control_panel_mock.ts?share-original'
        export async function callMockControlPanel(method, params) {
          if (['auth.share.identity', 'auth.share.accept', 'auth.did.begin', 'auth.oauth.begin', 'auth.register'].includes(method))
            return window.shareRpc(method, params)
          const reply = await original(method, params)
          if (method === 'auth.share.describe') Object.assign(reply.data, ${JSON.stringify(share)})
          return reply
        }
      `,
    })
  })
  await page.route('https://notes.example.org/**', (route) => route.fulfill({ contentType: 'text/html', body: 'Notes' }))
  return { calls, reply: (data: unknown, error?: string) => pending.shift()!({ data, error }) }
}

test.describe('resource invitation page', () => {
  test('another signed-in account must confirm signing out before verifying the locked DID', async ({ page }) => {
    await page.goto(`${SHARE}?from=link&did_error=identity_conflict#comments`)
    await expect(page.getByTestId('sso-share-page')).toContainText(BOB)
    await expect(page.getByTestId('sso-share-interrupted')).toHaveText(
      'This browser is signed in as another account. Switch accounts, then sign in as the invited identity.',
    )
    await expect(page.getByTestId('sso-share-mismatch')).toBeVisible()
    await expect(page.getByTestId('sso-share-accept')).toHaveCount(0)
    await expect(page.getByTestId('sso-did-form')).toHaveCount(0)

    await page.getByTestId('sso-share-switch').click()
    await expect(page.getByTestId('sso-share-confirm-switch')).toBeVisible()
    await page.getByTestId('sso-share-cancel').click()
    await expect(page.getByTestId('sso-share-mismatch')).toBeVisible()
    await page.getByTestId('sso-share-switch').click()
    await expect(page.getByTestId('sso-did-form')).toHaveCount(0)
    await page.getByTestId('sso-share-confirm-switch').click()

    await expect(page.getByTestId('sso-did-input')).toHaveValue(BOB)
    await expect(page.getByTestId('sso-did-input')).toBeDisabled()
    await expect(page.getByTestId('sso-share-switch')).toHaveCount(0)
    await expect(page.getByTestId('sso-share-mismatch')).toHaveCount(0)
    await expect(page.getByTestId('sso-share-interrupted')).toHaveCount(0)
    await expect(page).toHaveURL(`${SHARE}?from=link#comments`)
  })

  test('other callback failures keep the invitation wording', async ({ page }) => {
    for (const reason of ['access_denied', 'oauth_validation_failed']) {
      await page.goto(`${SHARE}?did_error=${reason}`)
      await expect(page.getByTestId('sso-share-interrupted')).toHaveText(
        'Sign-in did not complete. You can retry this invitation or switch accounts.',
      )
    }
  })

  test('DID verification locks all entries and returns to the same invitation for explicit acceptance', async ({ page }) => {
    const identities: Partial<ShareIdentities> = {}
    const { calls, reply } = await mockInvitation(page, identities)
    await page.goto(`${SHARE}?from=shared%20link&did_error=access_denied#details`)
    const back = page.url().replace('&did_error=access_denied', '')
    const home = 'https://bob.example.org/sso/federate'
    await page.route(home, (route) => route.fulfill({ contentType: 'text/html', body: `<a href="${back}">Agree</a>` }))
    const input = page.getByTestId('sso-did-input')
    await input.fill(BOB)
    await expect(page.getByTestId('sso-did-submit')).toHaveText('Verify in my Zone')
    await expect(page.getByTestId('sso-did-form')).toContainText('Your Zone will verify your identity.')
    await expect(page.getByTestId('sso-share-accept')).toHaveCount(0)
    await page.getByTestId('sso-did-form').evaluate((form: HTMLFormElement) => {
      form.requestSubmit()
      form.requestSubmit()
    })
    await page.keyboard.press('Enter')
    for (const id of ['sso-did-submit', 'sso-share-password', 'sso-share-guest', 'sso-share-cancel']) {
      await expect(page.getByTestId(id)).toBeDisabled()
    }
    await expect(page.getByRole('button', { name: 'Create an account here' })).toBeDisabled()
    await expect(page.getByRole('button', { name: 'Continue with Work' })).toBeDisabled()
    await expect.poll(() => calls).toEqual([{ method: 'auth.did.begin', params: {
      did: BOB, redirect_url: back, purpose: 'share', invite_id: inviteId,
    } }])
    reply({ status: 'redirect', url: home })
    await expect(page).toHaveURL(home)
    identities.native = BOB
    await page.getByRole('link', { name: 'Agree' }).click()
    await expect(page).toHaveURL(back)
    await expect(page.getByTestId('sso-share-identity')).toHaveText(BOB)
    await expect(page.getByTestId('sso-did-form')).toHaveCount(0)
    expect(calls).toHaveLength(1)
    await page.getByTestId('sso-share-accept').click()
    await expect.poll(() => calls[1]).toEqual(acceptCall('native', BOB))
    reply({ callback_url: TARGET })
    await expect(page).toHaveURL(TARGET)
    expect(calls).toHaveLength(2)
  })

  test('an existing native proof offers just one acceptance and locks the whole card under repeated input', async ({ page }) => {
    const { calls, reply } = await mockInvitation(page, { native: BOB })
    await page.goto(SHARE)
    const accept = page.getByTestId('sso-share-accept')
    await expect(page.getByTestId('sso-share-identity')).toHaveText(BOB)
    await expect(accept).toHaveText('Accept invitation and continue')
    await expect(page.getByTestId('sso-did-form')).toHaveCount(0)
    await expect(page.getByTestId('sso-share-password')).toHaveCount(0)
    await expect(page.getByTestId('sso-share-guest')).toHaveCount(0)
    await expect(page.getByRole('button', { name: /Continue with|Create an account/ })).toHaveCount(0)
    expect(calls).toEqual([])
    await accept.dblclick()
    await page.keyboard.press('Enter')
    await expect(accept).toBeDisabled()
    await expect(accept).toHaveText(/Accepting/)
    await expect(page.getByTestId('sso-share-switch')).toBeDisabled()
    await expect(page.getByTestId('sso-share-cancel')).toBeDisabled()
    await expect.poll(() => calls).toEqual([acceptCall('native', BOB)])
    reply({ callback_url: TARGET })
    await expect(page).toHaveURL(TARGET)
    expect(calls).toHaveLength(1)
  })

  test('a timeout keeps the chosen identity and waits for manual retry', async ({ page }) => {
    await page.clock.install()
    const { calls, reply } = await mockInvitation(page, { native: BOB, oauth: CAROL })
    await page.goto(SHARE)
    const accept = page.getByTestId('sso-share-accept')
    await expect(page.getByRole('radio')).toHaveCount(2)
    await expect(accept).toBeDisabled()
    await page.getByRole('radio', { name: /carol/ }).check()
    await accept.click()
    await expect.poll(() => calls).toEqual([acceptCall('oauth', CAROL)])
    await page.clock.fastForward(31_000)
    await expect(accept).toHaveText('Retry with this identity')
    reply({ callback_url: TARGET + '-late' })
    await expect(page.getByTestId('sso-share-identity')).toHaveText(CAROL)
    await expect(page.getByTestId('sso-share-switch')).toHaveCount(0)
    await expect(page.getByRole('radio')).toHaveCount(0)
    await expect(page).toHaveURL(SHARE)
    expect(calls).toHaveLength(1)
    await accept.click()
    await expect.poll(() => calls).toEqual([acceptCall('oauth', CAROL), acceptCall('oauth', CAROL)])
    reply({ callback_url: TARGET })
    await expect(page).toHaveURL(TARGET)
  })

  test('switching away from a proof needs no logout and never accepts the invitation', async ({ page }) => {
    const { calls, reply } = await mockInvitation(page, { native: BOB }, { disableRegistration: true })
    await page.goto(SHARE)
    await page.getByTestId('sso-share-switch').click()
    await expect(page.getByTestId('sso-did-input')).toBeEditable()
    await expect(page.getByTestId('sso-share-accept')).toHaveCount(0)
    await expect(page.getByTestId('sso-share-confirm-switch')).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Create an account here' })).toHaveCount(0)
    await page.getByRole('button', { name: 'Continue with Work' }).click()
    await expect(page.getByTestId('sso-did-submit')).toBeDisabled()
    await expect(page.getByTestId('sso-share-password')).toBeDisabled()
    await expect(page.getByTestId('sso-share-cancel')).toBeDisabled()
    await expect(page.getByRole('button', { name: 'Continue with School' })).toBeDisabled()
    await expect.poll(() => calls).toEqual([{ method: 'auth.oauth.begin', params: {
      source_id: 'work', redirect_url: page.url(), purpose: 'share', invite_id: inviteId,
    } }])
    reply(null, 'Provider unavailable')
    await expect(page.getByTestId('sso-did-submit')).toBeEnabled()
    await page.getByTestId('sso-share-cancel').click()
    await expect(page.getByTestId('sso-share-identity')).toHaveText(BOB)
    expect(calls).toHaveLength(1)
  })

  test('returning from password sign-in opens DID verification even if the old proof is still valid', async ({ page }) => {
    const { calls } = await mockInvitation(page, { native: BOB })
    await page.goto(SHARE + '?entry=example#notes')
    await page.getByTestId('sso-share-switch').click()
    await page.getByTestId('sso-share-password').click()
    const back = page.getByTestId('login-back-to-share')
    await expect(back).toHaveText('Return to the invitation to verify with a DID')
    await back.click()
    await expect(page).toHaveURL(SHARE + '?entry=example#notes')
    await expect(page.getByTestId('sso-did-input')).toBeEditable()
    await expect(page.getByTestId('sso-share-accept')).toHaveCount(0)
    expect(calls).toEqual([])
  })

  test('registration has its own step and blocks cancellation while submitting', async ({ page }) => {
    const { calls, reply } = await mockInvitation(page)
    await page.goto(SHARE)
    await page.getByRole('button', { name: 'Create an account here' }).click()
    const form = page.getByTestId('sso-register-form')
    await form.getByLabel('User name').fill('bob')
    await form.getByLabel('Password', { exact: true }).fill('correct-horse')
    await form.getByLabel('Confirm password').fill('correct-horse')
    await form.getByTestId('sso-register-submit').dblclick()
    const cancel = form.getByRole('button', { name: 'Cancel' })
    await expect(cancel).toBeDisabled()
    await expect(page.getByTestId('sso-did-form')).toHaveCount(0)
    await expect(page.getByTestId('sso-share-password')).toHaveCount(0)
    await expect.poll(() => calls).toMatchObject([{ method: 'auth.register', params: { entry_id: inviteId } }])
    reply({ status: 'name_taken' })
    await cancel.click()
    await expect(page.getByTestId('sso-did-input')).toBeEditable()
  })

  test('an account that needs DID verification can verify without signing out', async ({ page }) => {
    const { calls } = await mockInvitation(page, { session: BOB }, { recipient: BOB, didOnly: true })
    await page.goto(SHARE)
    await expect(page.getByTestId('sso-did-input')).toHaveValue(BOB)
    await expect(page.getByTestId('sso-did-submit')).toBeEnabled()
    await expect(page.getByTestId('sso-share-confirm-switch')).toHaveCount(0)
    await expect(page.getByTestId('sso-share-accept')).toHaveCount(0)
    expect(calls).toEqual([])
  })

  test('the same identity only needs one confirmation when several proofs match', async ({ page }) => {
    const { calls, reply } = await mockInvitation(page, { session: BOB, native: BOB, oauth: BOB })
    await page.goto(SHARE)
    await expect(page.getByTestId('sso-share-identity')).toHaveText(BOB)
    await expect(page.getByRole('radio')).toHaveCount(0)
    await page.getByTestId('sso-share-accept').click()
    await expect.poll(() => calls).toEqual([acceptCall('session', BOB)])
    reply({ callback_url: TARGET })
    await expect(page).toHaveURL(TARGET)
  })

  test('an open invitation excludes a proof that conflicts with the current session', async ({ page }) => {
    const { calls, reply } = await mockInvitation(page, { session: BOB, native: CAROL, mismatches: ['native'] })
    await page.goto(SHARE)
    await expect(page.getByTestId('sso-share-identity')).toHaveText(BOB)
    await expect(page.getByRole('radio')).toHaveCount(0)
    await expect(page.getByTestId('sso-share-mismatch')).toHaveCount(0)
    await page.getByTestId('sso-share-accept').click()
    await expect.poll(() => calls).toEqual([acceptCall('session', BOB)])
    reply({ callback_url: TARGET })
    await expect(page).toHaveURL(TARGET)
  })

  test('a directed invitation respects mismatches and a required provider', async ({ page }) => {
    const { calls } = await mockInvitation(page, {
      native: BOB, mismatches: ['native'], required_source: 'work',
    }, { recipient: CAROL })
    await page.goto(SHARE)
    await expect(page.getByTestId('sso-share-mismatch')).toBeVisible()
    await expect(page.getByTestId('sso-share-accept')).toHaveCount(0)
    await expect(page.getByTestId('sso-did-form')).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Continue with Work' })).toBeEnabled()
    await expect(page.getByRole('button', { name: 'Continue with School' })).toHaveCount(0)
    await expect(page.getByTestId('sso-share-guest')).toHaveCount(0)
    await expect(page.getByTestId('sso-share-password')).toHaveCount(0)
    expect(calls).toEqual([])
  })

  test('a disabled required provider cannot be replaced with another login method', async ({ page }) => {
    const { calls } = await mockInvitation(page, { required_source: 'disabled', oauth: CAROL }, { recipient: CAROL })
    await page.goto(SHARE)
    await expect(page.getByRole('alert')).toContainText('The login provider for this invitation is disabled.')
    await expect(page.getByTestId('sso-did-form')).toHaveCount(0)
    await expect(page.getByTestId('sso-share-password')).toHaveCount(0)
    await expect(page.getByRole('button', { name: /Continue with/ })).toHaveCount(0)
    expect(calls).toEqual([])
  })

  test('the server may recognize a bound account even if its DID differs from the recipient', async ({ page }) => {
    const { calls } = await mockInvitation(page, { native: 'did:bns:bound', mismatches: [] }, { recipient: BOB })
    await page.goto(SHARE)
    await expect(page.getByTestId('sso-share-identity')).toHaveText('did:bns:bound')
    await expect(page.getByTestId('sso-share-accept')).toBeEnabled()
    expect(calls).toEqual([])
  })

  test('an unavailable invitation offers neither acceptance nor verification even with a proof', async ({ page }) => {
    const { calls } = await mockInvitation(page, { native: BOB }, { unavailable: 'expired' })
    await page.goto(SHARE)
    await expect(page.getByTestId('sso-share-page').getByRole('alert')).toBeVisible()
    for (const id of ['sso-share-accept', 'sso-did-form', 'sso-share-password', 'sso-share-guest']) {
      await expect(page.getByTestId(id)).toHaveCount(0)
    }
    await expect(page.getByRole('button', { name: /Continue with|Create an account/ })).toHaveCount(0)
    expect(calls).toEqual([])
  })

  test('an invitation that expires while being reviewed can no longer be submitted', async ({ page }) => {
    await page.clock.install()
    const { calls } = await mockInvitation(page, { native: BOB }, { expiresAt: Math.floor(Date.now() / 1000) + 60 })
    await page.goto(SHARE)
    await expect(page.getByTestId('sso-share-accept')).toBeEnabled()
    await page.clock.fastForward(61_000)
    await expect(page.getByRole('alert')).toContainText('Invitation unavailable')
    await expect(page.getByTestId('sso-share-accept')).toHaveCount(0)
    expect(calls).toEqual([])
  })
})
