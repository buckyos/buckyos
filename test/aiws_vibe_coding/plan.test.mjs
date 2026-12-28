import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import { macros } from '../../src/tools/buckyos-agent/aiws-packages/vibe-coding/src/macros.mjs'
import { load, options } from './env.mjs'
import { checkArchive, checkCatalog, checkDevice, ops, selectCases, validatePlan } from './plan.mjs'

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

test('the full workbench declaration must match the catalog, including scheduled reads', () => {
  const objects = new URL('../../src/tools/buckyos-agent/aiws-packages/vibe-coding/templates/vibe-coding/objects/', import.meta.url)
  const drafts = readdirSync(objects).filter((name) => name.endsWith('.jobj'))
    .map((name) => JSON.parse(readFileSync(new URL(name, objects), 'utf8')))
    .filter((one) => one.ws_type === 'buckyos.wish')
    .map(({ content }) => ({
      wish_id: 'macro-' + Object.keys(macros).find((key) => macros[key].title === content.title),
      declared: Array.isArray(content.program.manifest.commands),
      draft: content.program.manifest,
    }))
  const catalog = drafts.flatMap((one) => one.draft.commands.map((c) => ({ ...c, max_calls: 100, device: true, triggers: ['manual', 'schedule'], effect: 'read' })))
  const data = { revision: '0', macros: drafts, catalog }
  checkCatalog(data, true)
  assert.throws(() => checkCatalog({ ...data, macros: drafts.slice(1) }, true))
  catalog.find((one) => one.id === 'github.issues').triggers = ['manual']
  assert.throws(() => checkCatalog(data, true))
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
