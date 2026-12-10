import { existsSync, readFileSync, statSync } from 'node:fs'
import { extname, join, resolve } from 'node:path'
import { expect, test, type Page } from '@playwright/test'

/**
 * My Agent in the BuckyOS client on a real Zone: `/app/agent-guide` asks the client to open the main Agent's App and
 * goes once the client has; a client that cannot (one too old to know an Agent's App) gets the Agent's details instead.
 *
 *   BUCKYOS_UI_DV_BASE_URL=https://test.buckyos.io [BUCKYOS_DV_LOCAL_DIST=<a `vite build --outDir` of this tree>] \
 *   pnpm exec playwright test --config=playwright.dv.config.ts tests/dv/agent-guide-client.spec.ts
 *
 * The Zone answers everything but the main Agent: `user.main_agent.get`, `agent.list` and `apps.list` get a ready Agent
 * with a web page and its constructed App, so the Zone's own Agents stay as they are.
 */

const adminUser = process.env.BUCKYOS_TEST_ADMIN_USER || 'devtest'
const adminPassword = process.env.BUCKYOS_TEST_ADMIN_PASSWORD || 'bucky2025'
const localDist = process.env.BUCKYOS_DV_LOCAL_DIST ? resolve(process.env.BUCKYOS_DV_LOCAL_DIST) : undefined

test.use({ viewport: { width: 1440, height: 900 }, serviceWorkers: 'block' })
test.setTimeout(180_000)

const TYPES: Record<string, string> = {
  '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.html': 'text/html', '.svg': 'image/svg+xml', '.png': 'image/png',
  '.json': 'application/json', '.wasm': 'application/wasm', '.woff2': 'font/woff2', '.ico': 'image/x-icon', '.webmanifest': 'application/manifest+json',
}

const AGENT_ID = 'guidedv.test.buckyos.io'
const INSTANCE = `${AGENT_ID}@${adminUser}`

function withAgent(method: string, result: Record<string, unknown>): Record<string, unknown> {
  const now = Date.now()
  if (method === 'user.main_agent.get') return { agent_id: AGENT_ID, did: `did:web:${AGENT_ID}`, explicit: true }
  if (method === 'agent.list') {
    const agent = {
      agent_id: AGENT_ID, agent_did: `did:web:${AGENT_ID}`, owner_user_id: adminUser, owner_did: `did:bns:${adminUser}`, permission_mode: 'read_write',
      name: 'guidedv', display_name: 'Guide DV', profile: { display_name: 'Guide DV' },
      settings: { enabled: true, auto_start: true, allow_other_users: false, allow_group: true, role_supplement: '', template_auto_update: true, msg_tunnels: [], runtimes: {}, default_runtime_id: 'container' },
      install: { agent_id: AGENT_ID, agent_did: `did:web:${AGENT_ID}`, owner_user_id: adminUser, state: 'ready', step: 'done', tunnel_state: 'ready', created_at: now, updated_at: now },
      template: null,
      runtime: { app_instance_id: INSTANCE, app_host_name: 'guidedv', has_web: true, state: 'running' },
    }
    return { ...result, agents: [...((result.agents as unknown[]) ?? []), agent] }
  }
  if (method === 'apps.list') {
    const app = {
      app_id: AGENT_ID, app_instance_id: INSTANCE, runtime_type: 'agent', owner_user_id: adminUser, name: 'guidedv', show_name: 'Guide DV',
      categories: [], version: '0.1.0', enable: true, state: 'running', web_hosts: ['guidedv'], window: null, app_icon_url: null, presentation: null,
    }
    return { ...result, apps: [...((result.apps as unknown[]) ?? []), app] }
  }
  return result
}

async function serveLocalBuild(page: Page, baseURL: string): Promise<string | null> {
  const origin = new URL(baseURL).origin
  const controlPanel = (url: URL) => url.origin === origin && /^\/kapi\/control-panel\/?$/.test(url.pathname)
  await page.route(controlPanel, async (route) => {
    const method = (route.request().postDataJSON() as { method?: string } | null)?.method ?? ''
    if (!['user.main_agent.get', 'agent.list', 'apps.list'].includes(method)) return route.fallback()
    const response = await route.fetch()
    const body = await response.json() as { result?: Record<string, unknown> }
    if (body.result) body.result = withAgent(method, body.result)
    return route.fulfill({ response, json: body })
  })
  if (!localDist) return null
  const index = readFileSync(join(localDist, 'index.html'))
  await page.route((url) => url.origin === origin && !controlPanel(url), async (route) => {
    const request = route.request()
    const url = new URL(request.url())
    if (request.method() !== 'GET' || /^\/(kapi|ndm|sso|1\.0)(\/|$)/.test(url.pathname)) return route.continue()
    const file = join(localDist, decodeURIComponent(url.pathname))
    if (url.pathname !== '/' && file.startsWith(localDist + '/') && existsSync(file) && statSync(file).isFile()) {
      return route.fulfill({ body: readFileSync(file), contentType: TYPES[extname(file)] ?? 'application/octet-stream' })
    }
    if (request.resourceType() === 'document') {
      const response = await route.fetch({ maxRedirects: 0 })
      if (response.status() === 200 && /assets\/index-[\w-]+\.js/.test(await response.text())) return route.fulfill({ body: index, contentType: 'text/html' })
      return route.fulfill({ response })
    }
    return route.continue()
  })
  return /assets\/(index-[\w-]+\.js)/.exec(index.toString())?.[1] ?? null
}

async function login(page: Page, baseURL: string) {
  const entry = await serveLocalBuild(page, baseURL)
  const loaded: string[] = []
  page.on('request', (request) => { if (/\/assets\/index-[\w-]+\.js$/.test(request.url())) loaded.push(request.url()) })
  await page.goto('/')
  await expect(page.getByLabel('Username')).toBeVisible({ timeout: 30_000 })
  await page.getByLabel('Username').fill(adminUser)
  await page.getByLabel('Password').fill(adminPassword)
  await page.getByRole('button', { name: 'Sign In', exact: true }).click()
  await expect(page.getByRole('button', { name: 'BuckyOS', exact: true })).toBeVisible({ timeout: 30_000 })
  await page.goto('/')
  await expect(page.getByRole('button', { name: 'BuckyOS', exact: true })).toBeVisible({ timeout: 30_000 })
  if (entry) expect(loaded.some((url) => url.endsWith(entry)), `the local build ${entry} is what runs`).toBe(true)
}

async function inClient(page: Page, reply: Record<string, unknown>) {
  await page.addInitScript((reply) => {
    const handlers: Array<(message: unknown) => void> = []
    const sent: Array<{ type: string; id?: string; payload: Record<string, unknown> }> = JSON.parse(sessionStorage.getItem('dv.frame.sent') ?? '[]')
    const post = (message: Record<string, unknown>) => handlers.forEach((handler) => handler({ protocol: 'buckyos.app-frame', version: 1, ...message }))
    Object.assign(window, {
      __frame: { sent },
      BuckyApi: {
        env: { container: 'mobile-app', formFactor: 'mobile', platform: 'android', clientVersion: '1.0.0', capabilities: ['app.open'] },
        on: (event: string, handler: (message: unknown) => void) => { if (event === 'frame.message') handlers.push(handler); return () => {} },
        call: async (name: string, payload: { type: string; id?: string; payload: Record<string, unknown> }) => {
          if (name !== 'frame.post') throw Object.assign(new Error(name), { code: 'unsupported' })
          sent.push(payload)
          sessionStorage.setItem('dv.frame.sent', JSON.stringify(sent))
          if (payload.type === 'frame.hello') setTimeout(() => post({ type: 'frame.init', payload: { nonce: payload.payload.nonce, windowId: 'zone|agent-guide|', formFactor: 'mobile', theme: { mode: 'light' }, locale: 'en', shellCapabilities: ['app.open', 'content.open', 'beforeClose', 'back'], presentation: 'window', container: 'mobile-app' } }), 0)
          if (payload.type === 'app.open') setTimeout(() => post({ type: 'app.openResult', replyTo: payload.id, payload: reply }), 0)
          return null
        },
      },
    })
  }, reply)
}

const sent = (page: Page, type: string) => page.evaluate((type) => (window as unknown as { __frame: { sent: Array<{ type: string; payload: unknown }> } }).__frame.sent.filter((message) => message.type === type).map((message) => message.payload), type)

test('a client that opens the Agent\'s App gets it, and the guide page goes', async ({ page, baseURL }) => {
  await login(page, baseURL!)
  await inClient(page, { ok: true })
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/app/agent-guide')
  await expect.poll(() => sent(page, 'app.open'), { timeout: 30_000 }).toHaveLength(1)
  const [request] = await sent(page, 'app.open') as Array<{ app: string }>
  console.log(`app.open ${JSON.stringify(request)}`)
  expect(request.app).toBe(AGENT_ID)
  await expect.poll(() => sent(page, 'window.requestClose')).toHaveLength(1)
  expect(page.url()).toContain('/app/agent-guide')
})

test('a client that cannot open the Agent\'s App shows the Agent\'s details instead', async ({ page, baseURL }) => {
  await login(page, baseURL!)
  await inClient(page, { ok: false, code: 'not_found' })
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/app/agent-guide')
  await expect(page.getByTestId('standalone-users-agents')).toBeVisible({ timeout: 30_000 })
  expect(page.url()).toContain('/app/users-agents')
  expect(await sent(page, 'app.open')).toHaveLength(1)
  expect(await sent(page, 'window.requestClose')).toHaveLength(0)
})
