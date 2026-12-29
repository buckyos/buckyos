import { readFileSync } from 'node:fs'
import { expect, test as base, type FrameLocator, type Page } from '@playwright/test'
import { archive, command, GitHub, load, repoPath, runId, type Config, type Who } from '../../../../../test/aiws_vibe_coding/env.mjs'
import { grantRows } from '../../src/app/aiworkspace/ui/wish/commandGrants'
import { login, workspaceOrigin, type Actor } from './aiworkspace.fixtures'

export { command, repoPath }
export type { Actor }

// eslint-disable-next-line @typescript-eslint/no-explicit-any
export type Json = any
export type Role = keyof Config['devices']
export type Alias = 'app' | 'sdk'
export type Person = 'owner' | 'developer' | 'observer'

export const PACKAGE = 'vibe-coding.buckyos.bns.did'
export const EDITOR = ['read', 'comment', 'append', 'update', 'delete', 'structure', 'run']
const HOSTS: Record<string, Role> = { github: 'ood1', dev: 'linux', dv: 'dv', box: 'dv' }
export const AGENTS = ['coding.analyze', 'coding.develop']

export let config: Config
export let gh: GitHub
export let run = ''
export let box: ReturnType<typeof archive>
export let state: Json = {}
export let patience = 60_000
let name = 'state.json'

export const keep = (patch: Json) => {
  state = { ...state, ...patch }
  box.write(name, state)
}
export const at = () => ({ workspace_id: state.workspace_id as string, epoch: state.epoch as string })

export const test = base.extend<{ as: (who: Person) => Promise<Actor> }>({
  as: async ({ browser, baseURL }, use, info) => {
    const signed = new Map<Person, Actor>()
    await use(async (who) => {
      const known = signed.get(who)
      if (known) return known
      const { user, password_file }: Who = config.zone[who]
      const context = await browser.newContext({ baseURL, ignoreHTTPSErrors: true, viewport: { width: 1600, height: 1000 } })
      context.setDefaultTimeout(30_000)
      const page = await context.newPage()
      page.on('dialog', (one) => void one.accept())
      const actor = await login(page, user, readFileSync(password_file, 'utf8').trimEnd())
      signed.set(who, actor)
      return actor
    })
    for (const [who, { page }] of signed) {
      await info.attach(who, { body: await page.screenshot(), contentType: 'image/png' }).catch(() => undefined)
      await page.context().close()
    }
  },
})

export const shell = (text: string) => ({ run: text })
export const tell = (role: Role, ...steps: Json[]) => {
  if (!config.rehearsal) return
  const done = command(config.rehearsal.answers[role], { input: JSON.stringify(steps) })
  expect(done.ok, done.err).toBe(true)
}
export const fault = (...args: string[]) => {
  if (!config.faults) throw Error('faults in the configuration names how to reach the fault command on OOD1')
  const done = command([...config.faults, '-'], { input: JSON.stringify(args) })
  expect(done.ok, done.err).toBe(true)
}
export const power = (role: Role, way: 'stop' | 'start') => {
  const argv = config.devices[role][way]
  if (!argv) throw Error(`devices.${role}.${way} is not set`)
  const done = command(argv)
  expect(done.ok, done.err).toBe(true)
}

export const listed = () => new Promise((done) => setTimeout(done, config.rehearsal ? 0 : 20_000))
export const mine = (alias: Alias) => {
  const repo = repoPath(config, alias)
  return { issues: gh.issues(repo).filter((one) => one.title.includes(run)), pulls: gh.pulls(repo).filter((one) => one.title.includes(run) || one.head.startsWith(run + '/')) }
}
export const totals = () => Object.fromEntries((['app', 'sdk'] as Alias[]).flatMap((alias) => [[alias + ' issues', gh.issues(repoPath(config, alias)).length], [alias + ' pulls', gh.pulls(repoPath(config, alias)).length]]))

export const control = (page: Page, id: string): FrameLocator => page.getByTestId('aiws-html-active-' + id).frameLocator('iframe.aiws-html-frame')
export const dialog = (page: Page) => page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-run"]')
export const progress = (page: Page) => dialog(page).getByTestId('aiws-device-run')

export async function open(actor: Actor, surface: string) {
  const url = `${workspaceOrigin(actor, at())}/w/s?id=${encodeURIComponent(surface)}`
  await actor.page.goto(url)
  if (!await actor.page.locator('#root > *').first().waitFor({ state: 'attached', timeout: 20_000 }).then(() => true, () => false)) {
    console.log('The page stayed empty and was opened again: ' + url)
    await actor.page.goto(url)
  }
  await expect(actor.page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', state.workspace_id, { timeout: 60_000 })
  await expect(actor.page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 60_000 })
  const status = actor.page.getByTestId('aiws-status')
  if (await status.getAttribute('aria-expanded') === 'true') await status.click()
}

export async function rows(actor: Actor, name: string): Promise<Json[]> {
  const { content } = await actor.client.ok<{ content: Json }>('doc.read', { workspace_id: state.workspace_id, entity_id: name + '-data' })
  const page = await actor.client.table(at(), { source_id: name + '-data', limit: 500 })
  const text = (field: Json, value: Json) => field.options?.find((one: Json) => one.option_id === value)?.label ?? value
  return page.rows.map((row: Json) => ({ _id: row.record_id, _revs: row.revs, ...Object.fromEntries(content.fields.map((field: Json) => [field.name, text(field, row.values[field.field_id])])) }))
}

export async function write(actor: Actor, name: string, record: string, patch: Record<string, Json>) {
  const { content } = await actor.client.ok<{ content: Json }>('doc.read', { workspace_id: state.workspace_id, entity_id: name + '-data' })
  const row = (await actor.client.table(at(), { source_id: name + '-data', limit: 500 })).rows.find((one: Json) => one.record_id === record) as Json
  const values = Object.entries(patch).map(([title, value]) => {
    const field = content.fields.find((one: Json) => one.name === title)
    return { record_id: record, field_id: field.field_id, value: field.options?.find((one: Json) => one.label === value)?.option_id ?? value, expect: { rev: row.revs?.[field.field_id] ?? 0 } }
  })
  const done = await actor.client.commit(at(), [{ op: 'table.set_values', source_id: name + '-data', values }] as Json)
  expect(done.status, JSON.stringify(done)).toBe('accepted')
}

export async function insert(actor: Actor, name: string, record_id: string, values: Record<string, Json>) {
  const { content } = await actor.client.ok<{ content: Json }>('doc.read', { workspace_id: state.workspace_id, entity_id: name + '-data' })
  const stored = Object.fromEntries(Object.entries(values).map(([title, value]) => {
    const field = content.fields.find((one: Json) => one.name === title)
    return [field.field_id, field.options?.find((one: Json) => one.label === value)?.option_id ?? value]
  }))
  const done = await actor.client.commit(at(), [{ op: 'table.insert_records', source_id: name + '-data', records: [{ record_id, values: stored }] }] as Json)
  expect(done.status, JSON.stringify(done)).toBe('accepted')
}

export const read = (actor: Actor, run_id: string) => actor.client.ok<Json>('proc.get', { workspace_id: state.workspace_id, run_id })
export const runsOf = async (actor: Actor, macro: string) => (await actor.client.ok<{ runs: Json[] }>('proc.list', { workspace_id: state.workspace_id, wish_id: 'macro-' + macro, limit: 500 })).runs
export const lastOf = async (actor: Actor, macro: string) => read(actor, (await runsOf(actor, macro)).sort((a, b) => (a.created_at < b.created_at ? 1 : -1))[0].run_id)
export const started = (one: Json, ...actions: string[]) => (one.steps ?? []).filter((step: Json) => step.kind === 'command' && actions.includes(step.action))

export async function grant(owner: Actor, overrides: Record<string, Role> = {}) {
  const { workspace_id } = state
  const data = await owner.client.ok<Json>('macro.commands', { workspace_id })
  const agent = config.zone.agent ?? (data.agents.length === 1 ? data.agents[0].agent_id : null)
  expect(data.agents.some((one: Json) => one.agent_id === agent), 'Set zone.agent to a workspace owner Agent').toBe(true)
  const repos = [repoPath(config, 'app'), repoPath(config, 'sdk')]
  const roles = { ...state.roles, ...overrides }
  const grants = grantRows(data).filter(({ request }) => request.max_calls > 0).map(({ request, definition }) => {
    const { id, version, resource, max_calls } = request
    const role: Role = roles[resource] ?? HOSTS[resource]
    const device = config.devices[role]
    expect(device?.runtime, 'Configure devices.' + role + ' for ' + id).toBeTruthy()
    const binding = { runtime_id: device.runtime, ...device.binding, name: device.binding.name ?? device.runtime, repos }
    const schedule = id.startsWith('github.') && definition?.triggers.includes('schedule') && definition.effect === 'read'
    return { id, version, resource, max_calls, agent, binding, schedule: Boolean(schedule) }
  })
  const saved = await owner.client.ok<Json>('macro.grant', { workspace_id, grants, revision: data.revision })
  keep({ roles, approvals: [...(state.approvals ?? []), { at: new Date().toISOString(), revision: saved.revision, before: data.grants, after: saved.grants }] })
  return { ...saved, agent }
}

export async function publish(owner: Actor, keys: string[] | null = null, subjects = [config.zone.developer.user], overrides: Record<string, Role> = {}) {
  const { macros, revision, agent } = await grant(owner, overrides)
  const versions: Json = { ...state.versions }
  for (const { wish_id, draft, draft_digest } of macros) {
    if (!draft || keys && !keys.includes(wish_id.replace('macro-', ''))) continue
    const done = await owner.client.ok<Json>('macro.publish', { workspace_id: state.workspace_id, wish_id, revision, draft_digest, agent, open: true, subjects })
    expect(done.release?.state, JSON.stringify(done)).toBe('open')
    versions[wish_id] = done.release.version
  }
  keep({ versions })
}

export async function confirm(page: Page, wanted = 'succeeded') {
  await expect(dialog(page)).toBeVisible()
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled({ timeout: 60_000 })
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await settled(page, wanted)
}
export async function settled(page: Page, wanted = 'succeeded') {
  await expect(progress(page)).toHaveAttribute('data-state', /^(succeeded|failed|cancelled|interrupted|write_failed|needs_write)$/, { timeout: patience })
  await expect(progress(page)).toHaveAttribute('data-state', wanted)
  await dialog(page).getByTestId('aiws-device-run-done').click()
  await expect(dialog(page)).toHaveCount(0)
}

export const devicesOf = (one: Json): Record<string, Json> => Object.fromEntries((one.steps ?? []).filter((step: Json) => step.kind === 'command').map((step: Json) => {
  const match = Object.values(config.devices).filter((device) => device.runtime && (device.binding.name ?? device.runtime) === step.device)
  expect(match, JSON.stringify(step)).toHaveLength(1)
  expect(step.op_id).toBeTruthy()
  return [step.target, { runtime_id: match[0].runtime, name: step.device }]
}))
export const onSchedule = (one: Json) => Boolean(one.params?.request?.trigger?.schedule)
export function acceptance(file: string, workspace = 'state.json') {
  name = workspace
  test.beforeAll(() => {
    config = load()
    run = runId(process.env.AIWS_VIBE_RUN)
    if (config.github.reviewer_config_dir) gh = new GitHub(config)
    box = archive(config, run)
    state = box.has(name) ? box.read(name) : {}
    patience = config.rehearsal ? 120_000 : 3_600_000
  })

  test.beforeEach(({}, info) => {
    info.setTimeout(config.rehearsal ? 900_000 : 6 * 3_600_000)
  })

  test.afterEach(async ({ as }, info) => {
    const code = info.title.split(' ')[0]
    if (state.workspace_id) keep({ cases: { ...state.cases, [code]: { result: info.status, at: new Date().toISOString(), seconds: Math.round(info.duration / 1000), launch: process.env.AIWS_VIBE_LAUNCH ?? null } } })
    if (!state.workspace_id) return
    const owner = await as('owner')
    const { entities } = await owner.client.ok<{ entities: Json[] }>('doc.outline', { workspace_id: state.workspace_id })
    const details = []
    for (const { entity_id } of entities.filter((one) => one.type_id === 'buckyos.wish')) for (const one of await runsOf(owner, entity_id.replace('macro-', ''))) details.push(await read(owner, one.run_id))
    box.write(file + '-runs.json', details)
    if (file === 'flow') box.write(file + '-github.json', { at: new Date().toISOString(), ...Object.fromEntries((['app', 'sdk'] as Alias[]).map((alias) => [alias, mine(alias)])) })
  })
}
