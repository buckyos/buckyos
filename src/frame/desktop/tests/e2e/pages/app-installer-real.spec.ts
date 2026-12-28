import { expect, test, type Page } from '@playwright/test'
import { closeSelect, pickZoneFolder, selectDialog } from '../fixtures/selectDialog'

/**
 * The installer dialog over the real backend (PIKG freeze U1–U4, U10): the runtime is switched to real, the
 * control_panel calls go to a fake front door kept by the test, the sudo password to a fake Verify Hub, and an
 * Agent's `skills.*` to the same fake. A Desktop caller's launch (`useOpenPikgInstaller`) is put on the installer's
 * own page through `window.__installerLaunch`.
 */

type Call = { method: string; params: Record<string, unknown>; sessionToken?: string | null }
type Handler = (call: Call, calls: Call[]) => unknown

const DID = 'did:bns:notes.example'
const INSTANCE = 'notes.example.bns.did@alice'
const ready = { document_syntax: 'READY', trust: 'READY', package_integrity: 'READY', content: 'READY', target: 'READY', config: 'READY', install: 'OFFLINE_READY' }

function appDoc(appType = 'dapp') {
  return {
    did: DID, version: '1.2.0', app_type: appType, show_name: 'Notes', author: 'did:bns:claims-to-be-famous',
    pkg_list: { amd64_docker_image: { pkg_id: 'notes#1.2.0', required: true } },
    permissions: [
      { scope_path: 'zone/public', required: true, actions: ['read'], exp: null },
      { scope_path: 'msg-center/notify', required: false, actions: [], exp: null },
    ],
    service_config_tips: {
      service_endpoints: { www: { protocol: 'http', inner_port: 80, required: true, expose: { route: { type: 'web' }, scope: '', allow_guest: false } } },
      bash_envs: { LANG: { required: true } },
      container_param: '--privileged',
    },
  }
}

function inspection(fingerprint: string, extra: Record<string, unknown> = {}, appType = 'dapp', params: Record<string, unknown> = { permissions: [{ scope_path: 'zone/public', required: true, actions: ['read'], exp: null }], bash_envs: { LANG: 'en_US.UTF-8' } }) {
  return {
    schema_version: 4,
    plan: {
      schema_version: 4, plan_use: 'FRESH_INSTALL', task_id: 't-plan', app_instance_id: INSTANCE, owner_user_id: 'alice',
      app: { did: DID, object_id: 'appdoc:notes', show_name: 'Notes', version: '1.2.0' },
      app_doc: appDoc(appType), target: { node_id: 'ood1', os: 'linux', arch: 'amd64' },
      selected_packages: [{ sub_pkg_name: 'amd64_docker_image', pkg_id: 'notes#1.2.0', required: true }],
      install_params: params, plan_fingerprint: fingerprint,
    },
    status: { plan_fingerprint: fingerprint, readiness: ready },
    trust: { security_level: 'unsigned', signer: null, content_class: 'node_code', risk_level: 'high', source: 'zone_file', risk_items: ['executes_on_node', 'permissions', 'container_param'] },
    landing: { kind: 'app', installed: null, version_decision: 'install', version_rejection: null },
    high_risk_params: { container_param: '--privileged' },
    caller_is_admin: true,
    ...extra,
  }
}

const staged = { handle: 'pikg-stage-0123456789abcdef0123456789abcdef', pikg_digest: 'sha256:abc', size: 4096, expires_at: 9999999999, content_obj_id: 'cyfile:staged' }

async function realInstaller(page: Page, handle: Handler, launch?: unknown) {
  const calls: Call[] = []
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
      export async function callRpc(method, params, options = {}) {
        const response = await fetch('/__installer_rpc', { method: 'POST', body: JSON.stringify({ method, params, sessionToken: options.sessionToken ?? null }) })
        const body = await response.json()
        return body.error ? { data: null, error: new Error(body.error) } : { data: body.result, error: null }
      }`,
  }))
  await page.route('**/src/api/account.ts*', route => route.fulfill({
    contentType: 'text/javascript',
    body: `export async function fetchCurrentAccount() { return { user_id: 'alice', user_name: 'alice', user_type: 'admin' } }`,
  }))
  await page.route('**/src/api/aicc_mgr.ts*', async route => {
    const response = await route.fetch()
    const body = (await response.text())
      .replace(/buckyos\.getAccountInfo\(\)/, '({ session_token: "viewer-token" })')
      .replace(/buckyos\.getServiceRpcClient\(["']aicc["']\)/, `({ async call(method, params, options) {
        const { callRpc } = await import('/src/api/rpc.ts')
        const { data, error } = await callRpc('aicc:' + method, params, options)
        if (error) throw error
        return data
      } })`)
    await route.fulfill({ response, body })
  })
  await page.route('**/src/sysdlg/app_installer/rpc.ts*', async route => {
    const response = await route.fetch()
    const body = (await response.text()).replace(/buckyos\.getServiceRpcClient\(agentId\)\.call\(method, params\)/, `fetch('/__installer_rpc', { method: 'POST', body: JSON.stringify({ method: 'agent:' + agentId + ':' + method, params }) }).then(r => r.json()).then(b => { if (b.error) throw new Error(b.error); return b.result })`)
    await route.fulfill({ response, body })
  })
  await page.route('**/src/sysdlg/AppInstaller.tsx*', async route => {
    const response = await route.fetch()
    await route.fulfill({ response, body: (await response.text()).replace(/launchParams:\s*parsed\.params/, 'launchParams: window.__installerLaunch ?? parsed.params') })
  })
  await page.route('**/kapi/verify-hub**', route => route.fulfill({ json: { result: { session_token: 'sudo-token' } } }))
  await page.route('**/__installer_rpc', async route => {
    const call = route.request().postDataJSON() as Call
    calls.push(call)
    try {
      await route.fulfill({ json: { result: handle(call, calls) } })
    } catch (error) {
      await route.fulfill({ json: { error: error instanceof Error ? error.message : String(error) } })
    }
  })
  await page.addInitScript(launch => {
    if (location.pathname === '/sysdlg/app_installer' && !location.hash) history.replaceState(null, '', '#direct')
    localStorage.setItem('buckyos.prototype.locale.v1', 'en')
    if (launch) (window as unknown as { __installerLaunch: unknown }).__installerLaunch = launch
  }, launch)
  return calls
}

const methods = (calls: Call[]) => calls.map(call => call.method)
async function approve(page: Page) {
  await page.getByLabel('Password', { exact: true }).fill('admin-password')
  await page.getByRole('button', { name: 'Authorize this plan', exact: true }).click()
}

test('an App from a Zone file: staged where it is, levels and risk items shown, plan rechecked, approved with sudo', async ({ page }) => {
  let fingerprint = 'planfp:first'
  let status = 0
  const calls = await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.staging.finalize': return staged
      case 'apps.inspect': return inspection(fingerprint)
      case 'zone.devices.list': return { devices: [{ name: 'ood1', is_ood: true, online: true, os: 'linux', arch: 'amd64' }, { name: 'pi', online: false, os: 'linux', arch: 'aarch64' }] }
      case 'apps.plan.recompute':
        fingerprint = 'planfp:second'
        return inspection(fingerprint, {}, 'dapp', (call.params.install_params as Record<string, unknown>))
      case 'apps.submit': return { action: 'fresh_install', task_id: 't-0123456789abcdef0123456789abcdef', app_instance_id: INSTANCE, plan_fingerprint: fingerprint, version_decision: 'install' }
      case 'apps.install.status':
        status += 1
        return { task_id: 't-0123456789abcdef0123456789abcdef', task_phase: 'Terminal', task_outcome: 'Succeeded', app_name: 'Notes', app_version: '1.2.0', app_instance_id: INSTANCE, commit_point: 'NodeConfigPublished' }
      case 'apps.staging.release': return {}
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { zonePath: '/home/alice/Downloads/notes.pikg', source: { kind: 'zone_file' } })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect(page.getByTestId('app-installer-package-name')).toHaveText('Notes')
  const finalize = calls.find(call => call.method === 'apps.staging.finalize')!
  expect(finalize.params).toEqual({ zone_path: '/home/alice/Downloads/notes.pikg', purpose: 'install', source: { kind: 'zone_file' } })
  expect(calls.find(call => call.method === 'apps.inspect')!.params).toEqual({ source: { kind: 'local_pikg', staging_handle: staged.handle } })
  await expect(page.getByTestId('app-installer-security-level')).toContainText('Not signed (development)')
  await expect(page.getByTestId('app-installer-risk-level')).toContainText('High')
  const risks = page.getByTestId('app-installer-risk-items')
  await expect(risks).toContainText('Runs its own programs on your devices')
  await expect(risks).toContainText('--privileged')
  await expect(page.getByTestId('app-installer-signer')).toContainText('Not signed')
  await expect(page.getByTestId('app-installer-dialog')).not.toContainText(staged.handle)

  await page.getByTestId('app-installer-configure').click()
  await expect(page.getByTestId('app-installer-target')).toContainText('pi')
  await page.getByLabel(/^LANG/).fill('zh_CN.UTF-8')
  await expect(page.getByTestId('app-installer-submit')).toHaveCount(0)
  await page.getByTestId('app-installer-recheck').click()
  await expect(page.getByTestId('app-installer-approved-summary')).toContainText('LANG=zh_CN.UTF-8')
  const recompute = calls.find(call => call.method === 'apps.plan.recompute')!
  expect((recompute.params.plan as { plan_fingerprint: string }).plan_fingerprint).toBe('planfp:first')
  expect(recompute.params.install_params).toMatchObject({ bash_envs: { LANG: 'zh_CN.UTF-8' } })

  await page.getByTestId('app-installer-submit').click()
  await approve(page)
  await expect(page.getByRole('heading', { name: 'Installation configuration published' })).toBeVisible()
  const submit = calls.find(call => call.method === 'apps.submit')!
  expect(submit.sessionToken).toBe('sudo-token')
  expect(submit.params.approved_plan_fingerprint).toBe('planfp:second')
  expect((submit.params.plan as { plan_fingerprint: string }).plan_fingerprint).toBe('planfp:second')
  expect(submit.params.install_params).toMatchObject({ bash_envs: { LANG: 'zh_CN.UTF-8' } })
  expect(String(submit.params.idempotency_key)).toMatch(/:planfp:second$/)
  await expect(page).toHaveURL(/task_id=t-0123456789abcdef0123456789abcdef$/)
  await expect(page.getByRole('button', { name: 'Open app' })).toBeVisible()
  expect(status).toBeGreaterThan(0)
  // the staging handle went to the task: it is not released
  expect(methods(calls)).not.toContain('apps.staging.release')
})

test('a package with nothing to list: the front door leaves risk_items out and the page still shows the plan', async ({ page }) => {
  const trust = { security_level: 'unsigned', signer: null, content_class: 'no_code', risk_level: 'medium', source: 'zone_file' }
  await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.staging.finalize': return staged
      case 'apps.inspect': return inspection('planfp:first', { trust, high_risk_params: {} })
      case 'zone.devices.list': return { devices: [{ name: 'ood1', is_ood: true, online: true, os: 'linux', arch: 'amd64' }] }
      case 'apps.staging.release': return {}
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { zonePath: '/home/alice/Downloads/notes.pikg', source: { kind: 'zone_file' } })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect(page.getByTestId('app-installer-package-name')).toHaveText('Notes')
  await expect(page.getByTestId('app-installer-risk-level')).toContainText('Medium')
  await expect(page.getByTestId('app-installer-risk-items')).toHaveCount(0)
  await expect(page.getByTestId('app-installer-trust')).toHaveAttribute('data-risk', 'medium')
})

// notepads/shelf-publish-app-did-todo.md: I1 (why the publisher cannot be checked), Q7 (a package signed by the App's
// owner stands in for an App DID not published yet) and Q6 (another version than the one the publisher publishes).
const ownerSigned = { security_level: 'trusted', signer: { signer_did: 'did:bns:example', kid: '#main_key' }, content_class: 'node_code', risk_level: 'high', source: 'zone_file', risk_items: ['executes_on_node'] }
const devices = { devices: [{ name: 'ood1', is_ood: true, online: true, os: 'linux', arch: 'amd64' }] }

test('a trusted package whose App DID is not published: it says the publisher has not published it yet', async ({ page }) => {
  await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.staging.finalize': return staged
      case 'apps.inspect': return inspection('planfp:first', {
        trust: ownerSigned,
        resolution_status: { document_status: 'Missing' },
        status: { plan_fingerprint: 'planfp:first', readiness: { ...ready, trust: 'NOT_READY', install: 'TRUST_RESOLUTION_REQUIRED' } },
      })
      case 'zone.devices.list': return devices
      case 'apps.staging.release': return {}
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { zonePath: '/home/alice/Downloads/notes.pikg', source: { kind: 'zone_file' } })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect(page.getByTestId('app-installer-publisher-notice')).toContainText('The publisher has not published this App on their own Zone yet')
})

test('a package signed by the App\'s owner stands in for its unpublished App DID, with the hint', async ({ page }) => {
  await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.staging.finalize': return staged
      case 'apps.inspect': return inspection('planfp:first', {
        trust: ownerSigned,
        resolution_status: { document_status: 'Missing' },
        status: { plan_fingerprint: 'planfp:first', readiness: ready, warnings: ['app_did_not_published'] },
      })
      case 'zone.devices.list': return devices
      case 'apps.staging.release': return {}
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { zonePath: '/home/alice/Downloads/notes.pikg', source: { kind: 'zone_file' } })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  const notice = page.getByTestId('app-installer-publisher-notice')
  await expect(notice).toContainText('The publisher has not published this App yet')
  await expect(notice).toContainText('it can be installed')
  await expect(page.getByTestId('app-installer-dialog')).not.toContainText('app_did_not_published')
  await expect(page.getByTestId('app-installer-configure')).toBeEnabled()
})

test('a package of another version than the one its publisher publishes is refused with both versions', async ({ page }) => {
  const refusal = { stage: 'resolve', code: 'PUBLISHED_VERSION_MISMATCH', retryable: false, message: 'the publisher of did:bns:notes.example currently publishes 1.3.0; this package (1.2.0) is not it', details: { published_version: '1.3.0', package_version: '1.2.0' } }
  await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.staging.finalize': return staged
      case 'apps.inspect': throw new Error(`RPC call error: ${JSON.stringify(refusal)}`)
      case 'apps.staging.release': return {}
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { zonePath: '/home/alice/Downloads/notes.pikg', source: { kind: 'zone_file' } })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect(page.getByTestId('app-installer-call-error')).toContainText('The publisher currently publishes version 1.3.0. This package (1.2.0) is not that version.')
})

test('a mount is turned on by choosing a Zone folder: the plan carries its cyfs:/// path', async ({ page }) => {
  const withMounts = (fingerprint: string, params?: Record<string, unknown>) => {
    const result = params ? inspection(fingerprint, {}, 'dapp', params) : inspection(fingerprint)
    Object.assign(result.plan.app_doc.service_config_tips, {
      external_mount_points: { '/photos': { mount_point_name: 'Photos', access: 'read_only', reason: { en: 'Shows your photos where they are' } } },
      data_mount_points: { '/library': null },
    })
    return result
  }
  const calls = await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.staging.finalize': return staged
      case 'apps.inspect': return withMounts('planfp:first')
      case 'zone.devices.list': return { devices: [{ name: 'ood1', is_ood: true, online: true, os: 'linux', arch: 'amd64' }] }
      case 'apps.plan.recompute': return withMounts('planfp:second', call.params.install_params as Record<string, unknown>)
      case 'apps.staging.release': return {}
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { zonePath: '/home/alice/Downloads/notes.pikg', source: { kind: 'zone_file' } })
  await page.route('**/src/app/filebrowser/data/install.ts*', async route => {
    const response = await route.fetch()
    await route.fulfill({ response, body: (await response.text()).replace(/function dataModeOverride\(\)\s*\{/, '$& return "mock";') })
  })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await page.getByTestId('app-installer-configure').click()
  const photos = page.locator('[data-testid="app-installer-mount"][data-mount="/photos"]')
  const library = page.locator('[data-testid="app-installer-mount"][data-mount="/library"]')
  await expect(photos).toContainText('Shows your photos where they are')
  await expect(photos.getByRole('checkbox')).not.toBeChecked()

  await photos.getByRole('checkbox').click()
  const dialog = selectDialog(page)
  await expect(dialog).toHaveAttribute('data-mode', 'folder')
  await closeSelect(page)
  await expect(photos.getByRole('checkbox')).not.toBeChecked()
  await expect(page.getByTestId('app-installer-recheck')).toHaveCount(0)

  await photos.getByRole('checkbox').click()
  await pickZoneFolder(dialog, '/home/Pictures')
  await expect(photos.getByRole('checkbox')).toBeChecked()
  await expect(photos.getByTestId('app-installer-mount-target')).toHaveText('cyfs:///home/Pictures')

  await library.getByRole('checkbox').click()
  await pickZoneFolder(dialog, '/home/Documents')
  await photos.getByRole('button', { name: 'Change folder' }).click()
  await expect(dialog.getByTestId('select-crumbs')).toContainText('Pictures')
  await closeSelect(page)
  await expect(photos.getByTestId('app-installer-mount-target')).toHaveText('cyfs:///home/Pictures')

  await page.getByTestId('app-installer-recheck').click()
  await expect(page.getByTestId('app-installer-approved-summary')).toContainText('/photos → cyfs:///home/Pictures (Read only)')
  const recompute = calls.find(call => call.method === 'apps.plan.recompute')!
  expect(recompute.params.install_params).toMatchObject({
    external_mount_points: { '/photos': { target_path: 'cyfs:///home/Pictures', access: 'read_only' } },
    data_mount_points: { '/library': { target_path: 'cyfs:///home/Documents', access: 'read_write' } },
  })

  await library.getByRole('checkbox').click()
  await page.getByTestId('app-installer-recheck').click()
  await expect(page.getByTestId('app-installer-approved-summary')).not.toContainText('/library')
})

test('who reaches the App, the folders it opens and what it stores itself are told apart (#806)', async ({ page }, testInfo) => {
  const declared = (fingerprint: string, params?: Record<string, unknown>) => {
    const result = params ? inspection(fingerprint, {}, 'dapp', params) : inspection(fingerprint)
    Object.assign(result.plan.app_doc.service_config_tips, {
      external_mount_points: { '/opt/buckyos/bing-archive': { mount_point_name: 'Pictures/bing', access: 'read_write' } },
      buckets: { library: { kind: 'data', data_policy: 'documents' }, tmp: { kind: 'data', data_policy: 'temp' }, board: { kind: 'object', data_policy: 'app_data', scope: 'zone' } },
    })
    return result
  }
  const calls = await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.staging.finalize': return staged
      case 'apps.inspect': return declared('planfp:first')
      case 'zone.devices.list': return { devices: [] }
      case 'apps.plan.recompute': return declared('planfp:second', call.params.install_params as Record<string, unknown>)
      case 'apps.staging.release': return {}
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { zonePath: '/home/alice/Downloads/notes.pikg', source: { kind: 'zone_file' } })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  const service = page.getByTestId('app-installer-service')
  await expect(service).toContainText('www · People sign in to your Zone to open it')
  await expect(service).toContainText('Inside the App: http port 80. Your network does not see this port.')
  const folders = page.getByTestId('app-installer-folders')
  await expect(folders).toContainText('No folder yet: you choose one on the next page · Read and write')
  await expect(folders).toContainText('The App sees it as /opt/buckyos/bing-archive')
  const own = page.getByTestId('app-installer-buckets').getByRole('listitem')
  await expect(own).toHaveText([
    'Your documents. They show in Files, in the Apps folder, and stay when the App is removed',
    'Temporary files, cleaned up by themselves',
    'The App’s own data, not shown in Files · shared by everyone in the Zone',
  ])
  await page.screenshot({ path: testInfo.outputPath('check.png'), fullPage: true })

  await page.getByTestId('app-installer-configure').click()
  await page.getByLabel('Who can open it').selectOption({ label: 'Anyone who has its address can open it, without signing in' })
  await page.getByTestId('app-installer-recheck').click()
  const summary = page.getByTestId('app-installer-approved-summary')
  await expect(summary).toContainText('www: Anyone who has its address can open it, without signing in')
  await expect(summary).toContainText('Temporary files, cleaned up by themselves')
  expect(calls.find(call => call.method === 'apps.plan.recompute')!.params.install_params).toMatchObject({ service_settings: { services: { www: { enabled: true, expose: { allow_guest: true } } } } })
})

test('a non-administrator sees the inspection and stops at "needs an administrator"; closing releases the staging', async ({ page }) => {
  const calls = await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.staging.finalize': return staged
      case 'apps.inspect': return inspection('planfp:x', { caller_is_admin: false, blockers: ['admin_required'], trust: { security_level: 'friend', signer: { signer_did: 'did:bns:bob', public_key: 'k' }, content_class: 'node_code', risk_level: 'high', source: 'message', risk_items: [] } })
      case 'apps.staging.release': return {}
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { zonePath: '/home/alice/x.pikg', expectKind: 'aiws' })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect(page.getByTestId('app-installer-admin-required')).toBeVisible()
  await expect(page.getByTestId('app-installer-kind-mismatch')).toContainText('not a AI Workspace package')
  await expect(page.getByTestId('app-installer-signer')).toContainText('did:bns:bob')
  await expect(page.getByTestId('app-installer-security-level')).toContainText('Signed by a contact')
  await expect(page.getByTestId('app-installer-configure')).toBeDisabled()
  await page.getByTestId('app-installer-dialog').getByRole('button', { name: 'Close', exact: true }).first().click()
  await expect.poll(() => calls.find(call => call.method === 'apps.staging.release')?.params).toEqual({ staging_handle: staged.handle })
})

test('a skill package goes onto one of the caller\'s own Agents through that Agent\'s plan', async ({ page }) => {
  const calls = await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.staging.finalize': return staged
      case 'apps.inspect': return inspection('planfp:s', { landing: { kind: 'agent_skills', installed: null, version_decision: 'install', version_rejection: null }, trust: { security_level: 'self_signed', signer: { signer_did: 'did:bns:alice', public_key: 'k' }, content_class: 'agent_text', risk_level: 'low', source: 'zone_file', risk_items: [] } }, 'agent_skills')
      case 'agent.list': return { agents: [
        { agent_id: 'jarvis', agent_did: 'did:bns:jarvis', owner_user_id: 'alice', display_name: 'Jarvis', runtime: { app_instance_id: 'jarvis@alice' } },
        { agent_id: 'bobs', agent_did: 'did:bns:bobs', owner_user_id: 'bob', display_name: 'Bob’s Agent' },
      ] }
      case 'agent:jarvis:skills.install_plan': return { package: 'notes', version: '1.2.0', plan_digest: 'plan-1', skills: [{ name: 'notes', kind: 'work', replaces: 'builtin' }], risk: { level: 'low', findings: [] }, command_status: [{ name: 'notes', commands: ['notes-cli'], status: { missing: ['notes-cli'] } }] }
      case 'agent:jarvis:skills.install': return { ok: true }
      case 'apps.staging.release': return {}
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { zonePath: '/home/alice/notes-skills.pikg', expectKind: 'agent_skills' })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect(page.getByTestId('app-installer-package-kind')).toHaveAttribute('data-kind', 'agent_skills')
  await expect(page.getByTestId('app-installer-kind-mismatch')).toHaveCount(0)
  await expect(page.getByTestId('app-installer-skills')).not.toContainText('Bob’s Agent')
  await page.getByRole('radio', { name: 'Jarvis' }).check()
  await page.getByTestId('app-installer-skills-next').click()
  const plan = page.getByTestId('app-installer-skills-plan')
  await expect(plan).toContainText('Replaces the one from builtin')
  await expect(plan).toContainText('notes: notes-cli')
  expect(calls.find(call => call.method === 'agent:jarvis:skills.install_plan')!.params).toEqual({ pikg: { content_obj_id: 'cyfile:staged', pikg_digest: 'sha256:abc' } })
  await page.getByRole('button', { name: 'Replace and install' }).click()
  await expect(page.getByTestId('app-installer-done')).toContainText('Skills installed on Jarvis')
  expect(calls.find(call => call.method === 'agent:jarvis:skills.install')!.params).toEqual({ pikg: { content_obj_id: 'cyfile:staged', pikg_digest: 'sha256:abc' }, plan_digest: 'plan-1', replace: true })
})

const templateLanding = { landing: { kind: 'agent_template', installed: null, version_decision: 'install', version_rejection: null } }

test('an Agent template that fails the loader\'s package check lists its problems and cannot be registered (M8)', async ({ page }) => {
  await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.staging.finalize': return staged
      case 'apps.inspect': return inspection('planfp:t', {
        ...templateLanding,
        blockers: ['package_check_failed'],
        package_check: { ok: false, problems: [{ file: 'agent.toml', message: 'unknown key `loder`' }, { file: 'behaviors/plan.toml', message: 'missing `steps`' }] },
      }, 'agent')
      case 'apps.staging.release': return {}
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { zonePath: '/home/alice/helper-template.pikg', expectKind: 'agent_template' })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  const check = page.getByTestId('app-installer-package-check')
  await expect(check).toContainText('does not pass the Agent loader’s checks')
  await expect(check).toContainText('agent.toml: unknown key `loder`')
  await expect(check).toContainText('behaviors/plan.toml: missing `steps`')
  await expect(page.getByTestId('app-installer-blockers')).toHaveCount(0)
  await expect(page.getByTestId('app-installer-submit')).toBeDisabled()
})

test('an Agent template whose check was skipped says so; a refusal at submit shows the problems', async ({ page }) => {
  const check = { ok: false, problems: [{ file: 'agent.toml', message: 'runtime `deno` is not provided' }] }
  const calls = await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.staging.finalize': return staged
      case 'apps.inspect': return inspection('planfp:t', { ...templateLanding, package_check: { ok: true, skipped: 'opendan_unavailable', problems: [] } }, 'agent')
      case 'apps.submit': throw new Error(`RPC call error: ${JSON.stringify({ stage: 'inspect', code: 'INVALID_PACKAGE', retryable: false, message: 'the Agent package does not load', details: { package_check: check } })}`)
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { zonePath: '/home/alice/helper-template.pikg' })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect(page.getByTestId('app-installer-package-check-skipped')).toContainText('The Agent service is not running')
  await expect(page.getByTestId('app-installer-package-check')).toHaveCount(0)
  await page.getByTestId('app-installer-submit').click()
  await approve(page)
  await expect(page.getByTestId('app-installer-package-check')).toContainText('agent.toml: runtime `deno` is not provided')
  await expect(page.getByTestId('app-installer-submit')).toBeDisabled()
  expect(calls.find(call => call.method === 'apps.submit')).toMatchObject({ params: { approved_plan_fingerprint: 'planfp:t' }, sessionToken: 'sudo-token' })
})

test('an AI Workspace package lists its controls and templates before it is added to the library', async ({ page }) => {
  const calls = await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.staging.finalize': return staged
      case 'apps.inspect': return inspection('planfp:w', {
        landing: { kind: 'aiws', installed: { version: '1.1.0', app_doc_object_id: 'appdoc:old' }, version_decision: null, version_rejection: null },
        trust: { security_level: 'self_signed', signer: { signer_did: 'did:bns:alice', public_key: 'k' }, content_class: 'sandboxed_code', risk_level: 'low', source: 'zone_file', risk_items: ['html_controls'] },
        contents: {
          controls: [{ ident: 'chart', name: 'chart', kind: 'declarative', title: 'Chart', version: '1.0.0' }, { ident: 'board', name: 'board', kind: 'html', title: 'Board' }],
          workspace_templates: [{ id: 'morning', title: 'Morning paper', category: 'paper' }],
        },
      }, 'aiws')
      case 'apps.submit': return { action: 'installed', task_id: null, pkg_id: 'notes.example.bns.did', version: '1.2.0', controls: [{ name: 'chart', kind: 'declarative' }, { name: 'board', kind: 'html' }], app_doc_object_id: 'appdoc:notes', proof_id: null }
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { zonePath: '/home/alice/notes-controls.pikg', expectKind: 'aiws' })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  const contents = page.getByTestId('app-installer-aiws-contents')
  await expect(contents).toContainText('Chart · declarative · v1.0.0')
  await expect(contents.locator('[data-control-kind="html"]')).toContainText('Runs its own code in your Workspace pages')
  await expect(contents).toContainText('Morning paper · pictorial')
  await expect(page.getByTestId('app-installer-html-controls')).toBeVisible()
  expect(methods(calls)).not.toContain('apps.submit')
  await page.getByTestId('app-installer-submit').click()
  await approve(page)
  await expect(page.getByTestId('app-installer-done')).toContainText('Added to your AI Workspace library')
  await expect(page.getByTestId('app-installer-done-open-aiws')).toBeVisible()
  expect(calls.find(call => call.method === 'apps.submit')).toMatchObject({ params: { approved_plan_fingerprint: 'planfp:w', source: { kind: 'local_pikg', staging_handle: staged.handle } }, sessionToken: 'sudo-token' })
})

test('extension tools: a dry run first, another publisher\'s id confirmed at import, enabled with its AppId and replace', async ({ page }) => {
  const manifest = { id: 'ext-notes', version: '1.2.0', provides: [{ command: 'notes-cli' }], platforms: ['linux-amd64'], requires: [{ id: 'ext-core', version: '1.3.3' }] }
  const entry = { manifest, pikg_digest: 'sha256:abc', content_id: 'cyfile:repo', app_id: 'ext-notes.alice.bns.did' }
  const conflict = { app_id: 'ext-notes.vendor.bns.did', versions: ['1.0.0'], enabled: true }
  const plan = (replace: boolean) => ({
    enable: [{ manifest: { id: 'ext-core', version: '1.3.3' }, pikg_digest: 'sha256:core', app_id: 'ext-core.buckyos.bns.did' }, entry],
    disable: [], errors: replace ? [] : ['ext-notes: enabled from ext-notes.vendor.bns.did; replacing it needs replace'],
    decisions: { 'ext-core': 'satisfied', 'ext-notes': 'install' },
    replaces: [{ id: 'ext-notes', app_id: 'ext-notes.vendor.bns.did', by_app_id: 'ext-notes.alice.bns.did' }],
  })
  const preview = { id: 'ext-notes', app_id: entry.app_id, version: '1.2.0', manifest, in_repo: false, rejection: null, conflicts: [conflict], enabled: { app_id: conflict.app_id, version: '1.0.0' }, enable_plan: plan(true) }
  const calls = await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.staging.finalize': return staged
      case 'apps.inspect': return inspection('planfp:e', { landing: { kind: 'ext_tools', installed: null, version_decision: 'install', version_rejection: null } }, 'ext_tools')
      case 'ext_tools.import':
        if (call.params.dry_run) return { ...preview, ok: true, dry_run: true }
        if (!call.params.confirm_conflict) throw new Error('ext-notes is also the id of another publisher\'s package: importing it needs confirm_conflict')
        return { ...preview, ok: true, stored: true, content_id: entry.content_id, entry }
      case 'ext_tools.plan': return plan(call.params.replace === true)
      case 'ext_tools.set_desired': return { ok: true }
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { zonePath: '/home/alice/ext-notes.pikg' })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect(page.getByTestId('app-installer-ext-manifest')).toContainText('notes-cli')
  await expect(page.getByTestId('app-installer-ext-plan')).toContainText('ext-core 1.3.3 · already enabled')
  await expect(page.getByTestId('app-installer-ext-conflicts')).toContainText('ext-notes.vendor.bns.did · 1.0.0 · enabled now')
  expect(calls.find(call => call.method === 'ext_tools.import')).toMatchObject({ params: { staging_handle: staged.handle, dry_run: true }, sessionToken: null })
  await expect(page.getByTestId('app-installer-submit')).toBeDisabled()
  await page.getByTestId('app-installer-ext-conflicts').getByRole('checkbox').check()
  await page.getByTestId('app-installer-submit').click()
  await approve(page)
  await expect(page.getByTestId('app-installer-ext-enable')).toContainText('Imported into the Zone')
  expect(calls.filter(call => call.method === 'ext_tools.import').at(-1)).toMatchObject({ params: { staging_handle: staged.handle, confirm_conflict: true }, sessionToken: 'sudo-token' })
  await expect(page.getByTestId('app-installer-ext-enable-now')).toBeDisabled()
  await page.getByTestId('app-installer-ext-replace').getByRole('checkbox').check()
  await expect.poll(() => calls.find(call => call.method === 'ext_tools.plan')?.params).toEqual({ id: 'ext-notes', enabled: true, version: '1.2.0', app_id: 'ext-notes.alice.bns.did', replace: true })
  await page.getByTestId('app-installer-ext-enable-now').click()
  await expect(page.getByTestId('app-installer-done')).toContainText('ext-notes 1.2.0')
  expect(calls.find(call => call.method === 'ext_tools.set_desired')!.params).toEqual({ id: 'ext-notes', enabled: true, version: '1.2.0', app_id: 'ext-notes.alice.bns.did', replace: true })
})

test('extension tools: the same version with other content is refused before import', async ({ page }) => {
  await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.staging.finalize': return staged
      case 'apps.inspect': return inspection('planfp:r', { landing: { kind: 'ext_tools', installed: null, version_decision: null, version_rejection: null } }, 'ext_tools')
      case 'ext_tools.import': return { id: 'ext-notes', app_id: 'ext-notes.alice.bns.did', version: '1.2.0', manifest: { id: 'ext-notes', version: '1.2.0' }, in_repo: true, rejection: { code: 'same_version_different_content', version: '1.2.0' }, conflicts: [], enabled: null, enable_plan: { enable: [], disable: [], errors: [] }, ok: true, dry_run: true }
      case 'apps.staging.release': return {}
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { zonePath: '/home/alice/ext-notes.pikg' })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect(page.getByTestId('app-installer-ext-rejection')).toContainText('same version but different content')
  await expect(page.getByTestId('app-installer-submit')).toBeDisabled()
})

test('an upgrade task asking for new permissions waits for approval and is confirmed with sudo (M2)', async ({ page }) => {
  const id = 't-fedcba9876543210fedcba9876543210'
  let confirmed = false
  const calls = await realInstaller(page, call => {
    if (call.method === 'apps.install.confirm') { confirmed = true; return { task_id: id } }
    if (call.method !== 'apps.install.status') throw new Error(`unexpected ${call.method}`)
    return confirmed
      ? { task_id: id, task_type: 'app.update', task_phase: 'Running', app_name: 'Notes', app_version: '1.3.0', stage: 'acquire', available_actions: ['cancel'] }
      : {
        task_id: id, task_type: 'app.update', task_phase: 'Waiting', app_name: 'Notes', app_version: '1.3.0', available_actions: ['confirm', 'cancel'],
        approval_request: { plan_fingerprint: 'planfp:upgrade', inspection: { plan_fingerprint: 'planfp:upgrade', readiness: ready, upgrade_from: { did: DID, object_id: 'appdoc:old', show_name: 'Notes', version: '1.2.0' }, new_permissions: [{ scope_path: 'user/home', required: true, actions: ['read'] }] } },
      }
  })
  await page.goto(`/sysdlg/app_installer?task_id=${id}`)
  const approval = page.getByTestId('app-installer-approval')
  await expect(approval).toContainText('user/home (read)')
  await page.getByTestId('app-installer-approve').click()
  await approve(page)
  await expect(page.getByTestId('app-installer-approval')).toHaveCount(0)
  expect(calls.find(call => call.method === 'apps.install.confirm')).toMatchObject({ params: { task_id: id, plan_fingerprint: 'planfp:upgrade' }, sessionToken: 'sudo-token' })
})

test.describe('phone', () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true })
  test('the check and plan pages fit at 375px', async ({ page }) => {
    await realInstaller(page, call => {
      switch (call.method) {
        case 'apps.staging.finalize': return staged
        case 'apps.inspect': return inspection('planfp:m')
        case 'zone.devices.list': return { devices: [{ name: 'ood1', is_ood: true, online: true, os: 'linux', arch: 'amd64' }] }
        case 'apps.staging.release': return {}
        default: throw new Error(`unexpected ${call.method}`)
      }
    }, { zonePath: '/home/alice/Downloads/a-package-with-a-rather-long-file-name-for-a-phone.pikg' })
    await page.goto('/sysdlg/app_installer?identifier=placeholder')
    await expect(page.getByTestId('app-installer-risk-items')).toBeVisible()
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBeTruthy()
    await page.getByTestId('app-installer-configure').click()
    await expect(page.getByTestId('app-installer-approved-summary')).toBeVisible()
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBeTruthy()
    await page.screenshot({ path: 'test-results/pkg-c/installer-phone-plan.png', fullPage: true })
  })
})

// A model App (local models §4.12): size, free disk, fit per node and license; nothing to configure; "won't start"
// warns and asks again, too little disk blocks.
const MODEL_DID = 'did:bns:qwen3-5-27b-q4-k-m.buckyos'
const GiB = 1024 ** 3
const LLAMA = { engine: 'llama.cpp', display_name: 'llama.cpp', backend: 'cuda', chosen: true }
const modelInfo = (fit: string, extra: { need_mb?: number; disk_free_bytes?: number; download_bytes?: number; engine?: Record<string, unknown>; no_engine?: Record<string, unknown>[]; variant_installed?: Record<string, unknown> } = {}) => ({
  size_bytes: 16.7 * GiB, download_bytes: 16.7 * GiB, disk_free_bytes: 120 * GiB, catalog: { driver: 'qwen', id: 'qwen3.5-27b' }, variant: 'q4_k_m', engine: LLAMA,
  license: { name: 'Apache-2.0', url: 'https://www.apache.org/licenses/LICENSE-2.0' }, need_mb: 18200, ...extra,
  fits: [{ node_id: 'ood1', fit, need_mb: extra.need_mb ?? 18200 }],
})
const chatModel = {
  ...modelInfo('partial', { engine: { ...LLAMA, unsupported_features: ['web_search'] } }),
  mode: 'chat', defaults: { ctx_size: 16384, parallel: 1 },
}
const modelDirectory = {
  catalog: { revision: 1, vendors: [{ id: chatModel.catalog.driver, revision: 1, specs: [], models: [{
    id: chatModel.catalog.id, providers: [], metadata: { api_types: ['llm'], capabilities: { vision: true, max_context_tokens: 262144 } },
  }] }] },
  logical_definitions: [{ kind: 'task', path: 'llm.vision', api_type: 'llm', min_line: { vision: true, min_context_tokens: 32768 } }],
}
const feedTrust = (publisher: string) => ({
  security_level: 'trusted', signer: null, content_class: 'node_code', risk_level: 'medium', source: 'link', risk_items: ['executes_on_node'],
  trusted_by: { via: 'config_feed', publisher, domain: 'local-models' },
})
function modelInspection(model: Record<string, unknown>, extra: { status?: Record<string, unknown>; top?: Record<string, unknown>; publisher?: string; sourceUrl?: string } = {}) {
  const base = inspection('planfp:model', { high_risk_params: {}, trust: feedTrust(extra.publisher ?? 'preinstalled') }, 'model', {})
  return {
    ...base,
    ...extra.top,
    plan: {
      ...base.plan, app_instance_id: 'qwen3-5-27b-q4-k-m.buckyos.bns.did@alice', selected_packages: [],
      app: { did: MODEL_DID, object_id: 'appdoc:qwen', show_name: 'Qwen3.5 27B · Q4_K_M', version: '1.0.0' },
      app_doc: { did: MODEL_DID, version: '1.0.0', app_type: 'model', show_name: 'Qwen3.5 27B · Q4_K_M', author: 'did:bns:buckyos', pkg_list: extra.sourceUrl ? { model: { pkg_id: 'qwen3-5-27b-q4-k-m', source_url: extra.sourceUrl } } : {} },
    },
    status: { plan_fingerprint: 'planfp:model', readiness: { ...ready, install: 'CONTENT_DOWNLOAD_REQUIRED' }, model, ...extra.status },
  }
}
const NO_FIT_WARNING = 'no device of this Zone has enough memory to run this model (about 37500 MiB): it can be installed, but will not start until memory is freed or added (model_no_fit)'
const DISK_FULL_ISSUE = 'not enough disk space for the model weights: 16.7 GB to download, 2 GB free (disk_full)'
const modelTask = { task_id: 't-model', task_phase: 'Terminal', task_outcome: 'Succeeded', app_name: 'Qwen3.5 27B · Q4_K_M', app_version: '1.0.0', app_instance_id: 'qwen3-5-27b-q4-k-m.buckyos.bns.did@alice', commit_point: 'NodeConfigPublished', plan: { app_doc: { app_type: 'model' }, target: { node_id: 'ood1', os: 'linux', arch: 'amd64' }, app: { version: '1.0.0' } } }

test('a model App: size, free disk, engine, fit and license, no options; installed it opens AI Center, not an app', async ({ page }, testInfo) => {
  const calls = await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.inspect': return modelInspection(chatModel, { sourceUrl: 'https://huggingface.co/unsloth/Qwen3.5-27B-GGUF' })
      case 'aicc:models.list': return modelDirectory
      case 'apps.submit': return { action: 'fresh_install', task_id: 't-model', app_instance_id: 'qwen3-5-27b-q4-k-m.buckyos.bns.did@alice', plan_fingerprint: 'planfp:model', version_decision: 'install' }
      case 'apps.install.status': return modelTask
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { identifier: MODEL_DID })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect(page.getByTestId('app-installer-package-kind')).toContainText('Model')
  await expect(page.getByTestId('app-installer-model-size')).toContainText('16.7 GB')
  await expect(page.getByTestId('app-installer-model-disk')).toContainText('120 GB')
  await expect(page.getByTestId('app-installer-model-fit')).toContainText('Runs, but slower')
  const context = page.getByTestId('local-context')
  await expect(context).toHaveAttribute('data-window', '16384')
  const vision = context.locator('[data-usecase="llm.vision"][data-fit="short"]')
  await expect(vision).toBeVisible()
  await expect(vision).toContainText('Needs 32,768 tokens per request, short by 16,384')
  await expect(page.getByTestId('app-installer-model-license').getByRole('link')).toHaveAttribute('href', 'https://www.apache.org/licenses/LICENSE-2.0')
  // The engine chosen in the model page; not "code" from "a link", which is what the generic trust fields say.
  await expect(page.getByTestId('app-installer-model-engine').locator('[data-engine]')).toHaveText('llama.cpp · CUDA')
  await expect(page.getByTestId('app-installer-content')).toContainText('Model weights, no executable code; run by the system’s inference engine')
  await expect(page.getByTestId('app-installer-source')).toContainText('The model subscription; weights download from huggingface.co')
  await expect(page.getByTestId('app-installer-trusted-by')).toContainText('Built into this BuckyOS release')
  await expect(page.getByTestId('app-installer-signer')).toHaveCount(0)
  await page.screenshot({ path: testInfo.outputPath('model-installer-desktop.png'), fullPage: true })
  await expect(page.getByTestId('app-installer-configure')).toHaveCount(0)
  await expect(page.getByTestId('app-installer-target')).toHaveCount(0)
  await expect(page.getByTestId('app-installer-model-no-fit')).toHaveCount(0)
  await page.getByTestId('app-installer-model-install').click()
  await approve(page)
  await expect(page.getByTestId('app-installer-open-models')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Open app' })).toHaveCount(0)
  const submit = calls.find(call => call.method === 'apps.submit')!
  expect(submit.sessionToken).toBe('sudo-token')
  expect(submit.params.approved_plan_fingerprint).toBe('planfp:model')
  expect(submit.params.install_params).toBeUndefined()
})

test('a model App can still be installed when AICC cannot check usecase requirements', async ({ page }) => {
  const calls = await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.inspect': return modelInspection(chatModel)
      case 'aicc:models.list': throw new Error('AICC unavailable')
      case 'apps.submit': return { action: 'fresh_install', task_id: modelTask.task_id, app_instance_id: modelTask.app_instance_id, plan_fingerprint: 'planfp:model', version_decision: 'install' }
      case 'apps.install.status': return modelTask
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { identifier: MODEL_DID })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect.poll(() => methods(calls)).toContain('aicc:models.list')
  await expect(page.getByTestId('app-installer-model')).toContainText('Usecase requirements could not be checked.')
  await expect(page.locator('[data-usecase="llm.vision"]')).toHaveCount(0)
  await page.getByTestId('app-installer-model-install').click()
  await approve(page)
  await expect(page.getByTestId('app-installer-open-models')).toBeVisible()
  expect(methods(calls).filter(method => method === 'apps.submit')).toHaveLength(1)
})

// The backend's issue text ends with the code; what the page says comes from `model.no_engine` / `model.variant_installed`.
const NO_ENGINE_ISSUE = 'no engine can run this model on any device of this Zone: mlx on ood1: platform darwin-arm64, mlx on node2: os_version 26.2, test-engine on ood1: engine_outdated 1.1.0, llama.cpp on ood1: engine_unusable: CUDA 12.4 needs driver 550, this one is 535 (no_engine)'
const VARIANT_ISSUE = 'qwen3.5-27b is installed already as qwen3-5-27b-q8-0.buckyos.bns.did (variant q8_0): one variant of a model per Zone; uninstall it first (model_variant_installed)'
const noEngineOption = (engine: string, engine_name: string, node_id: string, why: Record<string, unknown>) => ({
  engine, engine_name, app_did: MODEL_DID, app_id: 'qwen3-5-27b-q4-k-m', variant: 'q4_k_m', format: engine === 'mlx' ? 'mlx' : 'gguf', node_id,
  fit: 'fits', need_mb: 18200, size_bytes: 16.7 * GiB, engine_download_bytes: 0, available: false, recommended: false, ...why,
})
const NO_ENGINE = [
  noEngineOption('mlx', 'MLX (mlx-serve)', 'ood1', { unavailable: 'platform', requires: 'darwin-arm64' }),
  noEngineOption('mlx', 'MLX (mlx-serve)', 'node2', { unavailable: 'os_version', requires: '26.2' }),
  noEngineOption('test-engine', 'test-engine', 'ood1', { unavailable: 'engine_outdated', requires: '1.1.0' }),
  noEngineOption('llama.cpp', 'llama.cpp', 'ood1', { unavailable: 'engine_unusable', detail: 'CUDA 12.4 needs driver 550, this one is 535' }),
]
const VARIANT_INSTALLED = { catalog_id: 'qwen3.5-27b', app_id: 'qwen3-5-27b-q8-0', variant: 'q8_0' }

test('a model App no engine can run, or another quantization of which is installed, says why in words and is not installed', async ({ page }, testInfo) => {
  const blocked = (issue: string, model: Parameters<typeof modelInfo>[1]) => modelInspection(modelInfo('gpu', model), {
    status: { target_issues: [issue], readiness: { ...ready, target: 'NOT_READY', install: 'UNSUPPORTED_TARGET' } },
  })
  let current = blocked(NO_ENGINE_ISSUE, { no_engine: NO_ENGINE })
  await realInstaller(page, call => {
    if (call.method === 'apps.inspect') return current
    throw new Error(`unexpected ${call.method}`)
  }, { identifier: MODEL_DID })
  await page.setViewportSize({ width: 375, height: 812 })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  const noEngine = page.getByTestId('app-installer-model-no-engine')
  await expect(noEngine).toContainText('No engine can run this model on any device of this Zone.')
  await expect(noEngine.getByRole('listitem')).toHaveText([
    'MLX (mlx-serve) on ood1: Needs a Mac with Apple silicon.',
    'MLX (mlx-serve) on node2: Needs macOS 26.2 or later.',
    'test-engine on ood1: Needs a newer engine package: ext-model-loader 1.1.0 or later (Settings › Extension tools).',
    'llama.cpp on ood1: Can’t run on this device: CUDA 12.4 needs driver 550, this one is 535',
  ])
  await expect(page.getByText('(no_engine)')).toHaveCount(0)
  await expect(page.getByTestId('app-installer-model-install')).toBeDisabled()
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBeTruthy()
  await page.screenshot({ path: testInfo.outputPath('model-installer-phone-no-engine.png'), fullPage: true })

  current = blocked(VARIANT_ISSUE, { variant_installed: VARIANT_INSTALLED })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect(page.getByTestId('app-installer-model-variant-installed')).toHaveText('The q8_0 quantization of qwen3.5-27b is installed already, and a Zone keeps one quantization of a model. Delete it in AI Center › Models first.')
  await expect(page.getByText('(model_variant_installed)')).toHaveCount(0)
  await expect(page.getByTestId('app-installer-model-install')).toBeDisabled()

  // Without the data the code only picks the issue: its text stays, and it still blocks.
  current = blocked(VARIANT_ISSUE, {})
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect(page.getByTestId('app-installer-blocking-reason')).toHaveText(VARIANT_ISSUE)
  await expect(page.getByTestId('app-installer-model-variant-installed')).toHaveCount(0)
  await expect(page.getByTestId('app-installer-model-install')).toBeDisabled()

  // Owner 12-04: the Control Panel and local-models on two nodes; the code alone says it, in words, and blocks.
  current = blocked('local models run on ood2, where local-models runs, but their weights would be downloaded to ood1, where the Control Panel runs; local models are not supported yet in a Zone where these are two nodes (local_models_on_another_node)', {})
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect(page.getByTestId('app-installer-model-other-node')).toHaveText('Local models aren’t supported in this Zone yet: the model would be downloaded to one device but run on another. Zones with more than one device will be supported later.')
  await expect(page.getByText('(local_models_on_another_node)')).toHaveCount(0)
  await expect(page.getByTestId('app-installer-model-install')).toBeDisabled()
})

test('a model App that fits no node warns and asks again; too little disk blocks', async ({ page }, testInfo) => {
  let current = modelInspection(modelInfo('no_fit', { need_mb: 37500 }), { status: { warnings: [NO_FIT_WARNING] }, publisher: 'did:bns:buckyos' })
  const calls = await realInstaller(page, call => {
    switch (call.method) {
      case 'apps.inspect': return current
      case 'apps.submit': return { action: 'fresh_install', task_id: 't-model', app_instance_id: 'x', plan_fingerprint: 'planfp:model', version_decision: 'install' }
      case 'apps.install.status': return modelTask
      default: throw new Error(`unexpected ${call.method}`)
    }
  }, { identifier: MODEL_DID })
  await page.setViewportSize({ width: 375, height: 812 })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect(page.getByTestId('app-installer-model-no-fit')).toContainText('won’t start')
  await expect(page.getByTestId('app-installer-source')).toHaveText(/The model subscription$/)
  await expect(page.getByTestId('app-installer-model-fit')).toContainText('it won’t start even if installed')
  await expect(page.getByTestId('app-installer-trusted-by')).toContainText('Signed by did:bns:buckyos via the official model feed')
  await expect(page.getByText('(model_no_fit)')).toHaveCount(0)
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBeTruthy()
  await page.screenshot({ path: testInfo.outputPath('model-installer-phone-no-fit.png'), fullPage: true })
  await page.getByTestId('app-installer-model-install').click()
  await expect(page.getByTestId('app-installer-model-confirm-no-fit')).toContainText('needs about 36.6 GB of memory')
  expect(methods(calls)).not.toContain('apps.submit')
  await page.getByTestId('app-installer-model-install-anyway').click()
  await approve(page)
  await expect(page.getByTestId('app-installer-open-models')).toBeVisible()

  // Too little disk for what still downloads: the backend's `(disk_full)` blocks.
  current = modelInspection(modelInfo('gpu', { disk_free_bytes: 2 * GiB }), {
    status: { target_issues: [DISK_FULL_ISSUE], readiness: { ...ready, target: 'NOT_READY', install: 'UNSUPPORTED_TARGET' } },
  })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect(page.getByTestId('app-installer-model-disk-short')).toContainText('16.7 GB is needed and 2 GB is free')
  await expect(page.getByTestId('app-installer-model-install')).toBeDisabled()
  await expect(page.getByTestId('app-installer-blockers')).toHaveCount(0)
  await expect(page.getByText('(disk_full)')).toHaveCount(0)

  // Most of the weights already on the Zone: only the rest is compared with free disk, not the whole package size;
  // an engine not chosen in the model page is the recommended one.
  current = modelInspection(modelInfo('gpu', { download_bytes: 1.5 * GiB, disk_free_bytes: 2 * GiB, engine: { ...LLAMA, backend: 'vulkan', chosen: false } }), {
    top: { size: { bytes: 16.7 * GiB, limit_bytes: 2 * GiB, exceeded: true } },
  })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  await expect(page.getByTestId('app-installer-model-size')).toContainText('1.5 GB (of 16.7 GB; the rest is already on your Zone)')
  await expect(page.getByTestId('app-installer-model-disk-short')).toHaveCount(0)
  await expect(page.getByTestId('app-installer-model-engine')).toContainText('llama.cpp · Vulkan')
  await expect(page.getByTestId('app-installer-model-engine')).toContainText('Recommended')
  await expect(page.getByTestId('app-installer-model-engine').locator('[data-chosen="false"]')).toHaveCount(1)
  await expect(page.getByTestId('app-installer-model-install')).toBeEnabled()
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBeTruthy()
  await page.screenshot({ path: testInfo.outputPath('model-installer-phone-engine.png'), fullPage: true })
})

test('RDB inspection shows the approved migration path and write interruption', async ({ page }) => {
  const checked = inspection('planfp:data')
  const rdb_upgrade = {
    declaration: { mode: 'progressive' }, reason: 'upgrade', required_bytes: 1048576, available_bytes: 8388608,
    resources: [{ name: 'library', partition: 'user_data', target: 3,
      sources: [{ version: 2, copyId: 'two' }, { version: 1, copyId: 'one' }],
      steps: [{ from: 1, to: 2, id: 'split', digest: 'sha256:aaa' }, { from: 2, to: 3, id: 'backfill', digest: 'sha256:bbb' }],
    }],
  }
  await realInstaller(page, call => {
    if (call.method === 'apps.staging.finalize') return staged
    if (call.method === 'apps.staging.release') return {}
    if (call.method === 'apps.inspect') return { ...checked, plan: { ...checked.plan, service_spec_config: { rdb_upgrade } } }
    if (call.method === 'zone.devices.list') return devices
    throw new Error(call.method)
  }, { zonePath: '/home/alice/Downloads/notes.pikg', source: { kind: 'zone_file' } })
  await page.goto('/sysdlg/app_installer?identifier=placeholder')
  const card = page.getByTestId('app-installer-rdb')
  await expect(card).toContainText('library')
  await expect(card).toContainText('v2 + v1 → v3')
  await expect(card).toContainText('split')
  await expect(card).toContainText('Writes pause during handoff')
  await expect(card).toContainText('Estimated extra space')
})
