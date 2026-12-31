import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import { macroOps } from '../../src/tools/buckyos-agent/aiws-packages/vibe-coding/src/macros.mjs'
import { load, options } from './env.mjs'
import { checkArchive, checkCatalog, checkDevice, ops, selectCases, validatePlan, workbenches } from './plan.mjs'

function plan() {
  const config = load(fileURLToPath(new URL('config.example.json', import.meta.url)))
  config.workspaces = { devices: 'ws_a', flow: 'ws_b' }
  for (const [role, device] of Object.entries(config.devices)) {
    device.runtime = 'exec-' + role
    device.binding.executor_id = role
  }
  return config
}

test('a mistyped option cannot turn on writes or expand a selection to the entire run', () => {
  const names = ['K01', 'V01', 'second-run']
  assert.deepEqual(selectCases(names, ['--cases=K01,V01']), names.slice(0, 2))
  for (const args of [['--cases='], ['--cases=K01,KV2'], ['--case=K01'], ['--cases=K01', '--cases=V01']]) {
    assert.throws(() => selectCases(names, args))
  }
  for (const args of [['--write=false'], ['--config', '--write'], ['--run=']]) assert.throws(() => options(args))
})

test('legacy configuration and mismatched workspace archives are refused before reset', () => {
  validatePlan(plan())
  for (const change of [
    (c) => delete c.workspaces,
    (c) => { c.workspaces.devices = c.workspaces.flow },
    (c) => delete c.devices.dv.binding,
    (c) => { c.devices.dv.binding.executor_id = 'linux' },
    (c) => { c.devices.ood1.binding.isolated = true },
    (c) => { c.dv_reset = 'rollback' },
  ]) {
    const config = plan()
    change(config)
    assert.throws(() => validatePlan(config))
  }
  assert.throws(() => checkArchive(plan(), { has: () => true, read: () => ({ devices: 'ws_old' }) }))
  assert.throws(() => checkArchive(plan(), { has: () => false }, ['V02']))
  checkArchive(plan(), { has: () => false }, ['K01', 'V01', 'V02'])
})

/** The macros of a build, as a workspace made from it has them: the released one out of its frozen snapshot, the trial as src/ writes it. */
const drafts = {
  '0.1.25': () => {
    const objects = new URL('../../src/tools/buckyos-agent/aiws-packages/vibe-coding/legacy/templates/vibe-coding/objects/', import.meta.url)
    return readdirSync(objects).filter((name) => name.endsWith('.jobj'))
      .map((name) => JSON.parse(readFileSync(new URL(name, objects), 'utf8')))
      .filter((one) => one.ws_type === 'buckyos.wish')
      .map((one) => one.content)
  },
  '0.1.26': () => Object.keys(workbenches['0.1.26']).map((name, i) => macroOps(name, 'macros-content', 'm' + i).payload),
}

for (const [version, build] of Object.entries(workbenches)) test('the workbench ' + version + ' declares what it was made with, and the catalog offers it, scheduled reads included', () => {
  const macros = drafts[version]().map((payload) => ({
    wish_id: 'macro-' + Object.keys(build).find((key) => build[key].title === payload.title),
    declared: Array.isArray(payload.program.manifest.commands),
    draft: payload.program.manifest,
  }))
  const catalog = macros.flatMap((one) => one.draft.commands.map((c) => ({ ...c, max_calls: 100, device: true, triggers: ['manual', 'schedule'], effect: 'read' })))
  const data = { revision: '0', macros, catalog }
  checkCatalog(data, true, version)
  checkCatalog(data, true)
  // the declarations of the other build, a macro less, a command more: refused
  const [other] = Object.keys(workbenches).filter((one) => one !== version)
  assert.throws(() => checkCatalog(data, true, other), /of no known workbench/)
  assert.throws(() => checkCatalog({ ...data, macros: macros.slice(1) }, true))
  const [first, ...others] = macros
  const changed = { ...first, draft: { ...first.draft, commands: [...first.draft.commands, { id: 'external.run', version: 1, resource: 'box', max_calls: 9 }] } }
  assert.throws(() => checkCatalog({ ...data, macros: [changed, ...others] }, true), /of no known workbench/)
  catalog.find((one) => one.id === 'github.issues').triggers = ['manual']
  assert.throws(() => checkCatalog(data, true), /Scheduled reads unavailable/)
})

test('one non-default profile may be selected implicitly only with the correct assignment and resource scope', () => {
  const config = plan()
  const { binding: b, runtime } = config.devices.linux
  const target = { kind: 'executor', executor_id: b.executor_id }
  const agent = { settings: { runtimes: { [runtime]: { enabled: true, target } } } }
  const env = { AIWS_REPOS: config.github.allow.join(',').toLowerCase(), AIWS_ISOLATED: '1', AIWS_WORKSPACES: 'ws_a,ws_b' }
  const profile = { ops: [...ops], workdir_roots: ['/work'], env }
  const device = { enabled: true, executor_id: b.executor_id, profiles: { [b.profile_id]: profile } }
  const capabilities = { identity_mode: 'current_user', platform: b.os, os_session: 'uid:1000', file: { ready: true }, command: { ready: true } }
  const online = { profiles: [b.profile_id], capabilities }
  const check = () => checkDevice(config, 'linux', [{ device, online }], agent)
  assert.equal(check().device, device)
  target.profile_id = 'default'
  assert.throws(check)
  target.profile_id = b.profile_id
  profile.ops.push('exec')
  assert.throws(check)
  profile.ops.pop()
  env.AIWS_WORKSPACES = 'ws_old'
  assert.throws(check)
})
