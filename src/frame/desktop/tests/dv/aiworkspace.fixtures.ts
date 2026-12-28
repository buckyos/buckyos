import { execFileSync } from 'node:child_process'
import { createHash, randomBytes, randomUUID } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { expect, test as base, type BrowserContext, type Page, type TestInfo } from '@playwright/test'
import { ServiceFailure, unwrap } from '../../src/app/aiworkspace/api/client'
import { queryBySql } from '../../src/app/aiworkspace/api/tableQuery'
import { PROTOCOL_VERSION, type CommitResult, type Operation, type QueryPage, type QueryParams, type Result, type RichTextContent, type SqlResult, type WorkspaceInfo, type WorkspaceSummary } from '../../src/app/aiworkspace/api/types'
import { workspaceAppId } from '@buckyos/desktop-shared/workspaceApps'
import { backToList, chooseFromDevice, core, desktopLabel, expectAllCommitted, openedPicker, workspaceWindow, zoneGoto, type PickedFile } from '../aiworkspace/fixtures'
import { openFromAllApps } from '../e2e/fixtures/desktop'
import { selectRow } from '../e2e/fixtures/selectDialog'

type Params = Record<string, unknown>
type Workspace = Pick<WorkspaceInfo, 'workspace_id' | 'epoch'>
type Cell = { value: unknown; rev: number; is_set: boolean }
export type Actor = { page: Page; client: ZoneClient; userId: string }
/** `signIn`: the login form the page shows, filled in and sent. */
type Peer = Actor & { loginAgain: (page: Page) => Promise<Actor>; signIn: (page: Page) => Promise<void> }

export class ZoneClient {
  readonly page: Page
  readonly token: string
  private readonly renew: (() => Promise<string>) | null
  readonly owned = new Set<string>()
  readonly prefix = `dv-aiws-${randomUUID()}`
  private seq = 0

  private renewed: string | null = null

  /** `renew`: a fresh session of the same user (a password login), for a test that outlives its login token. */
  constructor(page: Page, token: string, renew: (() => Promise<string>) | null = null) {
    this.page = page
    this.token = token
    this.renew = renew
  }

  /** The session this user has now: the newest of the login token, the browser's (refreshed) session cookies and a
   * renewed login. */
  async session(): Promise<string> {
    const exp = (jwt: string) => { try { return (JSON.parse(Buffer.from(jwt.split('.')[1], 'base64url').toString('utf8')) as { exp?: number }).exp ?? 0 } catch { return 0 } }
    const cookies = (await this.page.context().cookies(this.page.url())).filter((c) => c.name === 'buckyos_session_token').map((c) => c.value)
    const best = [this.token, ...cookies, ...(this.renewed ? [this.renewed] : [])].reduce((a, t) => (exp(t) > exp(a) ? t : a))
    if (this.renew && exp(best) * 1000 < Date.now() + 60_000) this.renewed = await this.renew()
    return this.renewed && exp(this.renewed) >= exp(best) ? this.renewed : best
  }

  async service<T>(service: string, method: string, params: Params, explicit?: string | null): Promise<T> {
    const token = explicit === undefined ? await this.session() : explicit
    const reply = await this.page.evaluate(async (input) => {
      const response = await fetch(`/kapi/${input.service}`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ method: input.method, params: input.params, sys: input.token === null ? [input.seq] : [input.seq, input.token] }),
      })
      return { status: response.status, body: await response.json() as { result?: unknown; error?: string } }
    }, { service, method, params, token, seq: ++this.seq })
    if (reply.status !== 200) throw new Error(`${service}.${method}: HTTP ${reply.status}`)
    if (reply.body.error) throw new Error(`${service}.${method}: ${reply.body.error}`)
    if (!('result' in reply.body)) throw new Error(`${service}.${method}: missing result`)
    return reply.body.result as T
  }

  call<T>(method: string, params: Params, token?: string | null) {
    return this.service<T>('aiworkspace', method, params, token)
  }

  async ok<T>(method: string, params: Params): Promise<T> {
    return unwrap(await this.call<Result<T>>(method, params))
  }

  /** The rows of a table or table view as a session without a replica reads them (the view compiled to SQL). */
  table(ws: Workspace, params: QueryParams): Promise<QueryPage> {
    return queryBySql({
      read: async (ids) => (await this.ok<{ results: Record<string, unknown>[] }>('doc.read', { workspace_id: ws.workspace_id, targets: ids.map((entity_id) => ({ entity_id })) })).results,
      sql: (p) => this.ok<SqlResult>('doc.query', { workspace_id: ws.workspace_id, ...p }),
      sourceQuery: (p) => this.ok<QueryPage>('doc.source_query', { workspace_id: ws.workspace_id, ...p }),
      viewSql: (table, fields, view, projection) => core().view_sql(table, fields, view, projection),
      fail: (e) => new ServiceFailure(e),
    }, params)
  }

  info(ws: Workspace) { return this.ok<WorkspaceInfo>('ws.get_info', { workspace_id: ws.workspace_id }) }
  list() { return this.ok<{ workspaces: WorkspaceSummary[] }>('ws.list', {}) }

  async cell(ws: Workspace, record: string, field: string): Promise<Cell> {
    return (await this.ok<{ content: Cell }>('doc.read', {
      workspace_id: ws.workspace_id, entity_id: 'tasks',
      selector: { kind: 'table_cell', record_id: record, field_id: field },
    })).content
  }

  async ast(ws: Workspace) {
    return (await this.ok<{ content: RichTextContent }>('doc.read', { workspace_id: ws.workspace_id, entity_id: 'notes' })).content.content
  }

  commit(ws: Workspace, operations: Operation[], key = randomUUID()) {
    return this.call<CommitResult>('doc.commit', {
      workspace_id: ws.workspace_id, epoch: ws.epoch, protocol_version: PROTOCOL_VERSION, session_id: 'dv-aiws',
      idempotency_key: key, operations,
    })
  }
}

function password() {
  const path = process.env.BUCKYOS_TEST_ADMIN_PASSWORD_FILE
  const value = path ? readFileSync(path, 'utf8').trimEnd() : process.env.BUCKYOS_TEST_ADMIN_PASSWORD
  if (!value) throw new Error('Set BUCKYOS_TEST_ADMIN_PASSWORD_FILE or BUCKYOS_TEST_ADMIN_PASSWORD')
  return value
}

function hashPassword(user: string, value: string, nonce?: number) {
  const stored = createHash('sha256').update(`${value}${user}.buckyos`).digest('base64')
  return nonce === undefined ? stored : createHash('sha256').update(`${stored}${nonce}`).digest('base64')
}

async function signIn(page: Page, userId: string, value: string) {
  await page.getByLabel('Username', { exact: true }).fill(userId)
  await page.getByLabel('Password', { exact: true }).fill(value)
  await page.getByRole('button', { name: 'Sign In', exact: true }).click()
}

export async function login(page: Page, userId: string, value: string): Promise<Actor> {
  await page.goto('/')
  await signIn(page, userId, value)
  await expect(page.getByTestId('desktop-taskbar').or(page.getByTestId('mobile-taskbar'))).toBeAttached({ timeout: 30_000 })
  const cookie = (await page.context().cookies(page.url())).find((entry) => entry.name === 'buckyos_session_token')
  if (!cookie) throw new Error('Real login returned no BuckyOS session cookie')
  const claims = JSON.parse(Buffer.from(cookie.value.split('.')[1], 'base64url').toString('utf8')) as { sub: string }
  expect(claims.sub).toBe(userId)
  expect(await page.evaluate(() => localStorage.getItem('aiworkspace.dev'))).toBeNull()
  const client: ZoneClient = new ZoneClient(page, cookie.value, async () => {
    const nonce = Date.now()
    const renewed = await client.service<{ session_token: string }>('verify-hub', 'login_by_password', {
      type: 'password', username: userId, password: hashPassword(userId, value, nonce), target: { kind: 'system', service_id: 'control-panel' }, login_nonce: nonce,
    }, null)
    return renewed.session_token
  })
  await client.list()
  return { page, client, userId }
}

function observe(page: Page, errors: string[]) {
  page.on('pageerror', (error) => errors.push(error.message))
  page.on('console', (message) => {
    if (message.type() !== 'error') return
    if (message.location().url.endsWith('/sso_refresh') && message.text().includes('401')) return
    // the picker's save mode stats the name it was given: not found means the name is free
    if (message.location().url.endsWith('/nfs/v1/stat') && message.text().includes('404')) return
    // a large upload first asks how much of the file is there already: not found means none of it
    if (message.location().url.includes('/kapi/aiworkspace/upload/') && message.text().includes('404')) return
    errors.push(message.text())
  })
}

async function screenshot(page: Page, info: TestInfo, name: string) {
  const path = info.outputPath(`${name}.png`)
  await page.screenshot({ path, fullPage: true })
  await info.attach(name, { path, contentType: 'image/png' })
}

/** A workspace's own origin on this Zone (T4-8): `https://aiws-<label>.<zone host>`. */
export function workspaceOrigin(actor: Actor, ws: Workspace): string {
  // the Zone host, also when the page is already on a workspace's own origin (a reload there)
  const zone = new URL(actor.page.url()).host.replace(/^(?:sys|aiws-[a-z0-9]+)\./, '')
  const app = workspaceAppId(ws.workspace_id)
  if (!app) throw new Error('Invalid workspace id')
  return `https://${app}.${zone}`
}

/** Open the workspace's page on its own origin: a signed-in Desktop user is handed over by the Zone host's login
 * page (the one-time callback signs them into that origin) when the page has no session yet. */
export async function openWorkspace(actor: Actor, ws: Workspace) {
  await actor.page.goto(`${workspaceOrigin(actor, ws)}/w`)
  await expect(actor.page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', ws.workspace_id)
  await expect(actor.page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')
  await expect(actor.page.getByTestId('aiws-principal')).toHaveAttribute('data-principal', actor.userId)
}

export async function openDesktopList(page: Page) {
  await openFromAllApps(page, 'aiworkspace')
  await backToList(page)
  return page.getByTestId('window-aiworkspace')
}

export async function expectDesktopWorkspace(page: Page, workspaceId: string, options: { maximize?: boolean } = {}) {
  const win = workspaceWindow(page, workspaceId)
  await expect(win.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', workspaceId, { timeout: 30_000 })
  await expect(win.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')
  if (options.maximize) await win.getByRole('button', { name: desktopLabel('common.maximize') }).click()
  return win
}

export async function createTemplate(actor: Actor, template: 'sample' | 'quarterly', desktop = false): Promise<Workspace> {
  const page = actor.page
  if (desktop) await openDesktopList(page)
  else await page.goto('/workspace')
  await expect(page.getByTestId('aiws-list')).toBeVisible({ timeout: 30_000 })
  if (await page.getByTestId('aiws-transport').count()) await expect(page.getByTestId('aiws-transport')).toHaveText(/^Zone (service|服务)$/)
  await page.getByTestId('aiws-new').click()
  await page.getByTestId(`aiws-template-${template}`).click()
  await page.getByLabel(/^(Workspace title|工作区标题)$/).fill(actor.client.prefix)
  const [created] = await Promise.all([page.waitForResponse((response) => {
    if (new URL(response.url()).pathname.replace(/\/+$/, '') !== '/kapi/aiworkspace' || response.request().method() !== 'POST') return false
    return response.request().postDataJSON()?.method === 'ws.create'
  }, { timeout: 30_000 }), page.getByTestId('aiws-create-template').click()])
  const body = await created.json() as { result: Result<WorkspaceSummary> }
  const ws = unwrap(body.result)
  actor.client.owned.add(ws.workspace_id)
  if (desktop) await expectDesktopWorkspace(page, ws.workspace_id, { maximize: true })
  else {
    await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', ws.workspace_id, { timeout: 30_000 })
    await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')
  }
  await expectAllCommitted(page)
  expect((await actor.client.info(ws)).title).toBe(actor.client.prefix)
  return { workspace_id: ws.workspace_id, epoch: ws.epoch }
}

export function createSample(actor: Actor, desktop = false) {
  return createTemplate(actor, 'sample', desktop)
}

export const test = base.extend<{ owner: Actor; peer: Peer }>({
  owner: async ({ page }, use, info) => {
    const errors: string[] = []
    observe(page, errors)
    const actor = await login(page, process.env.BUCKYOS_TEST_ADMIN_USER || 'devtest', password())
    try {
      await use(actor)
    } finally {
      if (!page.isClosed()) await screenshot(page, info, 'owner-final').catch((error: unknown) => errors.push(String(error)))
      const active = (await actor.client.list()).workspaces
      const ids = [...new Set([...actor.client.owned, ...active.filter((ws) => ws.title === actor.client.prefix).map((ws) => ws.workspace_id)])]
      const failures: string[] = []
      for (const workspace_id of ids) {
        try {
          const current = await actor.client.ok<WorkspaceInfo>('ws.get_info', { workspace_id })
          expect(current.title).toBe(actor.client.prefix)
          await actor.client.ok('ws.delete', { workspace_id })
        } catch (error) {
          failures.push(String(error))
        }
      }
      const remaining = (await actor.client.list()).workspaces.filter((ws) => ids.includes(ws.workspace_id))
      await info.attach('workspace-cleanup', {
        body: Buffer.from(JSON.stringify({ created: ids, remaining: remaining.map((ws) => ws.workspace_id), failures })),
        contentType: 'application/json',
      })
      await info.attach('browser-errors', { body: Buffer.from(JSON.stringify(errors)), contentType: 'application/json' })
      expect(failures, 'workspace cleanup failures').toEqual([])
      expect(remaining, 'test workspaces left in the active list').toEqual([])
      expect(errors, 'unexpected owner browser errors').toEqual([])
    }
  },
  peer: async ({ owner, browser, baseURL }, use, info) => {
    const userId = `dvaiws${randomBytes(8).toString('hex')}`
    const value = `Dv-${randomBytes(18).toString('hex')}!`
    const sudo = async () => {
      const nonce = Date.now()
      const result = await owner.client.service<{ session_token: string }>('verify-hub', 'sudo_by_password', {
        username: owner.userId, password: hashPassword(owner.userId, password(), nonce),
        target: { kind: 'system', service_id: 'control-panel' }, aud: 'system-config', login_nonce: nonce,
      })
      if (!result.session_token) throw new Error('sudo_by_password returned no session')
      return result.session_token
    }
    let created = false
    let context: BrowserContext | null = null
    const errors: string[] = []
    try {
      const result = await owner.client.service<{ ok: boolean; created: boolean }>('control-panel', 'user.create', {
        user_id: userId, show_name: `AI Workspace DV ${userId}`, password_hash: hashPassword(userId, value),
      }, await sudo())
      created = result.created
      expect(result).toMatchObject({ ok: true, created: true })
      context = await browser.newContext({ baseURL, ignoreHTTPSErrors: true, viewport: { width: 1600, height: 1000 } })
      const page = await context.newPage()
      observe(page, errors)
      const actor = await login(page, userId, value)
      const loginAgain = (other: Page) => {
        observe(other, errors)
        return login(other, userId, value)
      }
      try { await use({ ...actor, loginAgain, signIn: (other) => signIn(other, userId, value) }) } finally { await screenshot(page, info, 'peer-final').catch((error: unknown) => errors.push(String(error))) }
    } finally {
      await context?.close().catch((error: unknown) => errors.push(String(error)))
      if (created) {
        const deleted = await owner.client.service('control-panel', 'user.delete', { user_id: userId }, await sudo())
        expect(deleted).toMatchObject({ ok: true, user_id: userId })
        const detail = await owner.client.service('control-panel', 'user.get', { user_id: userId }, await sudo())
        expect(detail).toMatchObject({ user_id: userId, state: 'deleted' })
      }
      await info.attach('peer-cleanup', { body: Buffer.from(JSON.stringify({ user_id: userId, deleted: created, errors })), contentType: 'application/json' })
      expect(errors, 'unexpected peer browser errors').toEqual([])
    }
  },
})

/** Writes a file below the actor's home folder over NFSP (the Zone's file service, with the actor's session): what
 * the system file picker then chooses from the Zone. `dir` is relative to the home folder. */
export async function putHomeFile(actor: Actor, dir: string, file: PickedFile) {
  let seq = 0
  const call = async (method: string, body: Params) => {
    const parsed = await (await actor.page.request.post(`/nfs/v1/${method}`, { headers: { Authorization: `Bearer ${actor.client.token}` }, data: body })).json()
    if (!parsed.ok) throw new Error(`${method}: ${JSON.stringify(parsed.error)}`)
    return parsed.result
  }
  const session = (await call('hello', { args: {} })).session
  let path = `/home/${actor.userId}`
  for (const segment of dir.split('/').filter(Boolean)) {
    path = `${path}/${segment}`
    await call('mkdir', { session, seq: ++seq, args: {}, at: { realm: 'dfs', path } }).catch(() => undefined)
  }
  const parent = await call('stat', { session, args: {}, at: { realm: 'dfs', path } })
  const open = await call('open_write', { session, seq: ++seq, args: { parent_ref: parent.ref, name: file.name, size: file.buffer.length } })
  await actor.page.request.fetch(`/nfs/v1/uploads/${open.fb_handle}`, { method: 'PATCH', headers: { Authorization: `Bearer ${actor.client.token}`, 'Upload-Offset': '0', 'Tus-Resumable': '1.0.0', 'Content-Type': 'application/offset+octet-stream' }, data: file.buffer })
  await call('commit_file', { session, seq: ++seq, args: { name: file.name, fb_handle: open.fb_handle, lease_id: open.lease.lease_id, overwrite: true }, at: { ref: parent.ref } })
}

/** Chooses a file from the Zone in the system file picker `open` brings up (path A in the Desktop window, path C framed
 * over a Workspace's own page): it is written into the home folder first. */
export async function chooseFromHome(actor: Actor, open: () => Promise<unknown>, dir: string, file: PickedFile) {
  await putHomeFile(actor, dir, file)
  await open()
  const { dialog } = await openedPicker(actor.page)
  await zoneGoto(dialog, dir.split('/').filter(Boolean))
  await selectRow(dialog, file.name).click()
  await dialog.getByTestId('select-confirm').click()
}

export { chooseFromDevice, expect, expectAllCommitted, screenshot }

/** The buckyos CLI of the websdk checkout next to this repository, as the signed-in owner. */
export function cli(token: string, baseURL: string, cwd: string, ...args: string[]): Record<string, unknown> {
  const launcher = resolve(process.env.BUCKYOS_WEBSDK_DIR ?? '../../../../buckyos-websdk', 'cli/launcher.mjs')
  // the Zone comes from the environment: local commands (pikg) refuse an explicit --endpoint
  let out: string
  try {
    out = execFileSync(process.execPath, [launcher, '--non-interactive', '--yes', '--output', 'json', '--timeout', '5m', ...args], {
      cwd, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024, stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...process.env, BUCKYOS_TOOL_ENDPOINT: baseURL, BUCKYOS_APPCLIENT_SESSION_TOKEN: token, NODE_TLS_REJECT_UNAUTHORIZED: '0', HOME: cwd },
    })
  } catch (error) {
    const failed = error as { stdout?: string; stderr?: string }
    throw new Error(`buckyos ${args.slice(0, 2).join(' ')} failed: ${failed.stdout ?? ''} ${failed.stderr?.slice(-2000) ?? ''}`)
  }
  const envelope = JSON.parse(out) as { ok: boolean; data: Record<string, unknown>; error?: unknown }
  expect(envelope.ok, out).toBe(true)
  return envelope.data
}
