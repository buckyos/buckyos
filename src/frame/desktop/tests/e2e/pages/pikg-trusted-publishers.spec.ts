import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from '../fixtures/desktop'

/* Trusted package publishers (PIKG round 2, Rule B): the `pikg` domain of Settings › Configuration subscription
 * (mock runtime), and the installer dialog saying which table entry made a signature trusted (fake front door). */

test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true })

const ACME = JSON.stringify({
  did: 'did:web:acme.example',
  keys: [{ kid: 'did:web:acme.example#pkg-1', jwk: { kty: 'OKP', crv: 'Ed25519', x: '11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo' } }],
  trust: { aicc: 50 },
})

async function openConfigFeed(page: Page) {
  await page.goto('/?scenario=normal')
  await openFromAllApps(page, 'settings')
  await page.getByRole('button', { name: 'Configuration subscription' }).first().tap()
  const view = page.getByTestId('settings-config-feed-page')
  await expect(view).toBeVisible()
  return view
}

test('pikg is a known domain; trust above 0 for it marks a trusted package signer', async ({ page }) => {
  const view = await openConfigFeed(page)
  // the mock's defaults carry no key, so they sign nothing this Zone could trust
  const official = view.getByTestId('config-feed-publisher-did:web:buckyos.org')
  await expect(official).toContainText('No signing key')
  await expect(official).not.toContainText('Trusted package signer')

  await view.getByTestId('config-feed-publisher-add').tap()
  const dialog = page.getByTestId('config-feed-publisher-dialog')
  await dialog.getByTestId('config-feed-key-jwk').fill(ACME)
  const known = dialog.getByTestId('config-feed-known-domains')
  await expect(known.locator('[data-domain="pikg"]')).toContainText('package signatures')
  await expect(known.locator('[data-domain="aicc"]').getByRole('button')).toHaveCount(0)
  await known.getByTestId('config-feed-add-domain-pikg').tap()
  await expect(dialog.getByTestId('config-feed-trust-domain-1')).toHaveValue('pikg')
  await expect(known.getByTestId('config-feed-add-domain-pikg')).toHaveCount(0)
  const overflow = await dialog.locator('.MuiDialogContent-root').evaluate(node => node.scrollWidth > node.clientWidth)
  expect(overflow).toBe(false)
  await dialog.getByTestId('config-feed-publisher-save').tap()
  await expect(dialog).toHaveCount(0)
  const acme = view.getByTestId('config-feed-publisher-did:web:acme.example')
  await expect(acme).toContainText('Trusted package signer')

  await view.getByTestId('config-feed-stop-did:web:acme.example').tap()
  await expect(acme).toContainText('Not trusted')
  await expect(acme).not.toContainText('Trusted package signer')
  await acme.getByRole('button', { name: 'Delete did:web:acme.example' }).tap()
  await page.getByTestId('config-feed-confirm-delete').getByRole('button', { name: 'Delete' }).tap()
  await expect(acme).toHaveCount(0)
})

const DID = 'did:web:buckyos.org'

function inspection(trust: Record<string, unknown>) {
  return {
    schema_version: 4,
    plan: {
      schema_version: 4, plan_use: 'FRESH_INSTALL', task_id: 't-plan', app_instance_id: 'notes.example.bns.did@alice', owner_user_id: 'alice',
      app: { did: 'did:bns:notes.example', object_id: 'appdoc:notes', show_name: 'Notes', version: '1.2.0' },
      app_doc: { did: 'did:bns:notes.example', version: '1.2.0', app_type: 'web', show_name: 'Notes', pkg_list: {}, permissions: [], service_config_tips: {} },
      target: { node_id: 'ood1', os: 'linux', arch: 'amd64' },
      selected_packages: [], install_params: {}, plan_fingerprint: 'planfp:x',
    },
    status: { plan_fingerprint: 'planfp:x', readiness: {} },
    trust: { signer: { signer_did: DID, public_key: 'NxTrai9UVAy-aWHCMBOIFd5PZtRtBsT1dtUKsd6XnqY' }, content_class: 'sandboxed_code', risk_level: 'low', source: 'zone_file', risk_items: [], ...trust },
    landing: { kind: 'app', installed: null, version_decision: 'install', version_rejection: null },
    caller_is_admin: true,
  }
}

async function installerWith(page: Page, trust: Record<string, unknown>) {
  await page.route('**/src/main.tsx*', async route => {
    const response = await route.fetch()
    await route.fulfill({ response, body: (await response.text()).replace(/if\s*\(!isMockRuntime\(\)\)/, 'if (false)') })
  })
  await page.route('**/src/runtime.ts*', route => route.fulfill({
    contentType: 'text/javascript',
    body: 'export const DESKTOP_USE_MOCK = true; export const isMockRuntime = () => false; export const waitForMockLatency = async () => {};',
  }))
  await page.route('**/src/api/rpc.ts*', route => route.fulfill({
    contentType: 'text/javascript',
    body: `
      export const settle = async (call) => { try { return { data: await call, error: null } } catch (error) { return { data: null, error } } }
      export async function callRpc(method, params) {
        const response = await fetch('/__installer_rpc', { method: 'POST', body: JSON.stringify({ method, params }) })
        const body = await response.json()
        return body.error ? { data: null, error: new Error(body.error) } : { data: body.result, error: null }
      }`,
  }))
  await page.route('**/src/api/account.ts*', route => route.fulfill({
    contentType: 'text/javascript',
    body: `export async function fetchCurrentAccount() { return { user_id: 'alice', user_name: 'alice', user_type: 'admin' } }`,
  }))
  await page.route('**/src/sysdlg/AppInstaller.tsx*', async route => {
    const response = await route.fetch()
    await route.fulfill({ response, body: (await response.text()).replace(/launchParams:\s*parsed\.params/, 'launchParams: window.__installerLaunch ?? parsed.params') })
  })
  await page.route('**/__installer_rpc', async route => {
    const { method } = route.request().postDataJSON() as { method: string }
    const result = method === 'apps.staging.finalize'
      ? { handle: 'pikg-stage-0123456789abcdef0123456789abcdef', pikg_digest: 'sha256:abc', size: 4096, expires_at: 9999999999, content_obj_id: 'cyfile:staged' }
      : method === 'apps.inspect' ? inspection(trust) : {}
    await route.fulfill({ json: { result } })
  })
  await page.addInitScript(() => {
    localStorage.setItem('buckyos.prototype.locale.v1', 'en')
    ;(window as unknown as { __installerLaunch: unknown }).__installerLaunch = { zonePath: '/home/alice/notes.pikg', source: { kind: 'zone_file' } }
  })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
}

test('the installer says which publisher table entry made a signature trusted', async ({ page }) => {
  await installerWith(page, {
    security_level: 'trusted',
    trusted_by: { via: 'publisher_table', publisher: DID, kid: `${DID}#feed-1`, origin: 'default', trust: 100, domain: '*' },
  })
  const row = page.getByTestId('app-installer-trusted-by')
  await expect(row).toContainText('Publisher trust table of this Zone · built in')
  await expect(row).toContainText(`Key ${DID}#feed-1 · trust 100 for all domains`)
  await expect(row).toContainText('Settings › Network & Security › Configuration subscription')
})

test('resolution evidence is named as such, and no reason shows for other levels', async ({ page }) => {
  await installerWith(page, { security_level: 'trusted', trusted_by: { via: 'resolution', publisher: DID } })
  await expect(page.getByTestId('app-installer-trusted-by')).toContainText(`Published identity${DID} resolves with authoritative evidence.`)
  await page.unrouteAll({ behavior: 'ignoreErrors' })
  await installerWith(page, { security_level: 'stranger' })
  await expect(page.getByTestId('app-installer-security-level')).toBeVisible()
  await expect(page.getByTestId('app-installer-trusted-by')).toHaveCount(0)
})
