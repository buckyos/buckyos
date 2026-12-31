/* The preinstalled VibeCoding package in the libraries of a Zone's users: who gets it, what an update leaves alone, how a
   bad version is recovered (notepads/aiws-vibe-coding-cutover-todo.md §5). A service of its own on loopback, started on the
   folder a build made:
     AIWS_PACKAGES=<buckyos>/libexec/buckyos-agent/aiws-packages BUCKYOS_ROOT=<buckyos> AIWS_BIN=… NFS_BIN=… node --test preinstall.test.mjs
   AIWS_TRIAL_PIKG: the 0.2.0 that was handed out before, when it is at hand. Without it the package itself under that number. */
import assert from 'node:assert/strict'
import { execFileSync, fork } from 'node:child_process'
import { once } from 'node:events'
import { copyFileSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import { setTimeout as wait } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { Lab } from './rehearsal/lab.mjs'

const at = (path) => fileURLToPath(new URL(path, import.meta.url))
const source = at('../../src/tools/buckyos-agent/aiws-packages/vibe-coding')
const packages = process.env.AIWS_PACKAGES ?? at('../../src/rootfs/libexec/buckyos-agent/aiws-packages')
const PKG = 'vibe-coding.buckyos.bns.did'
const port = async () => {
  const server = createServer().listen(0, '127.0.0.1')
  await once(server, 'listening')
  const { port } = server.address()
  server.close()
  return port
}
/** A package folder as a build packs it, under a version of ours; `made` is its time, so other bytes under one number. */
const pack = (from, to, version, made = 1796000000) => execFileSync('python3', ['-B', '-c', `
import json, sys
from pathlib import Path
from finish_agent_tools_copy import _bundle, pack_aiws
source, target, version, made = sys.argv[1:]
app = json.loads((Path(source) / 'app.json').read_text())
_, pikg = pack_aiws({**app, 'version': version}, _bundle(Path(source)), int(made))
Path(target).write_bytes(pikg)
`, from, to, version, String(made)], { cwd: at('../../src/tools') })
const appDoc = (pikg) => JSON.parse(execFileSync('python3', ['-c', 'import sys, zipfile; print(zipfile.ZipFile(sys.argv[1]).read("PACKAGE_META.json").decode())', pikg], { encoding: 'utf8' })).app_doc_id

/** A device program that waits for the test: a run that is under way while the service is replaced. As a device does, it
    keeps what it was asked under the number of the operation: asked again, it answers and starts nothing. */
class Waiting extends Lab {
  asked = []
  programs = new Map()
  gate = Promise.withResolvers()
  async runJob(launch, job, artifacts, store) {
    if (job.id !== 'external.run') return super.runJob(launch, job, artifacts, store)
    this.asked.push(job.operation_id)
    if (!this.programs.has(job.operation_id)) this.programs.set(job.operation_id, this.gate.promise)
    await this.programs.get(job.operation_id)
    const answer = { tool: 2, version: '0.2.2', system: 'Linux', dir: '/work/x', repos: [], files: [], package: null, notes: '' }
    return { ok: true, result: { state: 'exited', exit_code: 1, signal: null, stdout: JSON.stringify(answer), stderr: 'stopped by the test', stdout_truncated: false, stderr_truncated: false, truncated: false, duration_ms: 1, store_id: store, op_id: job.operation_id } }
  }
}

test('one entry for everyone, and nothing of what they have made changes', { timeout: 600_000 }, async (t) => {
  const box = mkdtempSync(join(tmpdir(), 'aiws-preinstall-'))
  const offered = join(box, 'offered')
  mkdirSync(offered)
  const [api, nfs, llm, gateway] = await Promise.all([port(), port(), port(), port()])
  const service = `http://127.0.0.1:${api}/kapi/aiworkspace`
  /** What the product of this moment preinstalls. */
  const offer = (...files) => {
    for (const name of readdirSync(offered)) rmSync(join(offered, name))
    for (const file of files) copyFileSync(file, join(offered, file.split(/[\\/]/).at(-1)))
  }
  const built = readdirSync(packages).filter((name) => name.endsWith('.pikg')).map((name) => join(packages, name))
  const ours = built.filter((name) => /vibe-coding-/.test(name))
  assert.equal(ours.length, 1, 'one VibeCoding package in ' + packages)
  const current = /vibe-coding-(.+)\.pikg$/.exec(ours[0])[1]
  const digest = JSON.parse(readFileSync(join(source, 'aiws-manifest.json'), 'utf8')).workspace_templates[0].digest
  const legacy = join(box, 'vibe-coding-0.1.25.pikg')
  pack(join(source, 'legacy'), legacy, '0.1.25')
  const trial = process.env.AIWS_TRIAL_PIKG ?? join(box, 'trial.pikg')
  if (!process.env.AIWS_TRIAL_PIKG) pack(source, trial, '0.2.0')

  offer(legacy)
  const backend = fork(at('../../src/frame/desktop/tests/aiworkspace/start-backend.mjs'), [], { env: {
    ...process.env, AIWS_E2E_PIKG: '', AIWS_E2E_PACKAGE_VERSION: '', AIWS_E2E_PREINSTALLED: offered, AIWS_E2E_BACKEND_PORT: String(api), AIWS_E2E_NDM_PORT: String(nfs),
    AIWS_E2E_LLM_PORT: String(llm), AIWS_E2E_AGENT_PORT: String(gateway), AIWS_MEDIA_PORT: 'off',
  } })
  const lab = new Waiting()
  t.after(async () => {
    lab.close()
    backend.kill('SIGTERM')
    if (backend.exitCode === null) await once(backend, 'exit')
    rmSync(box, { recursive: true, force: true })
  })
  const up = async () => {
    for (let i = 0; ; i++) {
      if (await fetch(service + '/healthz').then((r) => r.ok, () => false) && await fetch(`http://127.0.0.1:${nfs}/`).then(() => true, () => false)) return
      assert(i < 300 && backend.exitCode === null, 'the service did not start')
      await wait(100)
    }
  }
  const restart = async (...files) => {
    offer(...files)
    backend.send('restart')
    await once(backend, 'message')
    await up()
  }
  let seq = 0
  const ask = async (token, method, params = {}) => {
    const response = await fetch(service, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ method, params, sys: [++seq, token] }) })
    const { result, error } = await response.json()
    return error ? { ok: false, error } : result
  }
  const call = async (token, method, params) => {
    const result = await ask(token, method, params)
    assert(result && result.ok !== false && !['conflict', 'rejected'].includes(result.status), method + ' ' + JSON.stringify(result).slice(0, 800))
    return result
  }
  const entry = async (token) => {
    const found = (await call(token, 'ext.list_library')).packages.filter((one) => one.pkg_id === PKG)
    assert(found.length < 2, 'one entry at most')
    return found[0] && { version: found[0].version, origin: found[0].origin, titles: found[0].templates.map((one) => one.title), app_doc: found[0].app_doc_object_id, digest: found[0].pikg_digest, record: found[0].record }
  }
  const create = async (token, title) => (await call(token, 'ext.create_from_template', { pkg_id: PKG, template_id: 'vibe-coding', title })).workspace_id
  const commit = async (token, workspace_id, operations) => {
    const { epoch } = (await call(token, 'ws.list')).workspaces.find((one) => one.workspace_id === workspace_id)
    return call(token, 'doc.commit', { workspace_id, epoch, protocol_version: '1.3', idempotency_key: crypto.randomUUID(), message: '改动', operations })
  }
  const read = async (token, workspace_id, entity_id) => (await call(token, 'doc.read', { workspace_id, entity_id })).content
  /** All a workspace holds: entities, rows, grants, releases and runs, without what only says when it was looked at. */
  const all = async (token, workspace_id) => {
    const { entities } = await call(token, 'doc.outline', { workspace_id })
    const held = {}
    for (const { entity_id, type_id } of entities) {
      const { payload, key_revs } = await read(token, workspace_id, entity_id)
      held[entity_id] = { payload, key_revs }
      if (type_id === 'buckyos.table-source') held[entity_id].rows = (await call(token, 'doc.read', { workspace_id, entity_id, selector: { kind: 'table_query', limit: 200 } })).content.rows
    }
    const { revision, grants, macros } = await call(token, 'macro.commands', { workspace_id })
    return JSON.parse(JSON.stringify({ outline: entities, held, revision, grants, macros, head: (await call(token, 'ws.get_info', { workspace_id })).head_seq }))
  }
  await up()
  await lab.start({ port: gateway, service, token: 'tok-coder', machines: [{ runtime_id: 'rt_ood', name: 'OOD1', os: 'linux' }, { runtime_id: 'rt_dev', name: '开发机', os: 'linux' }] })
  lab.repo('acme/app', 'main', { 'app.txt': 'ok\n' })

  // before the update. alice, bob and hiker have the preinstalled 0.1.25, alice and bob a workspace of it; foot has not
  // opened AI Workspace yet; hiker removed the package
  for (const token of ['tok-alice', 'tok-bob', 'tok-hiker']) assert.deepEqual([(await entry(token)).version, (await entry(token)).origin], ['0.1.25', 'system'])
  await call('tok-hiker', 'ext.uninstall', { pkg_id: PKG })
  const old = { 'tok-alice': await create('tok-alice', '旧工作台'), 'tok-bob': await create('tok-bob', '另一位的旧工作台') }
  for (const [token, workspace_id] of Object.entries(old)) {
    // their own button, layout, column, row and prompt
    const audit = await read(token, workspace_id, 'macro-audit')
    const work = (await call(token, 'doc.outline', { workspace_id })).entities.find((one) => one.entity_id === 'task-card')
    await commit(token, workspace_id, [
      { op: 'entity.set_keys', entity_id: 'macro-audit', keys: [{ key: 'prompt', value: '定制审查', expect: { rev: audit.key_revs.prompt } }] },
      { op: 'tree.place', entity_id: 'task-card', placement: { ...work.placement, x: work.placement.x + 40 } },
      { op: 'entity.create', entity_id: 'my-button', type_id: 'buckyos.cell', parent_id: 'main', order_key: 'zz', placement: { x: 0, y: 2000, w: 200, h: 56 }, payload: { title: '我的按钮', view: { type: 'button' }, on: { click: { kind: 'wish', wish_id: 'macro-config' } } } },
      { op: 'table.add_field', source_id: 'plan-data', field: { field_id: 'mine', name: '我的列', type: 'text', nullable: true } },
      { op: 'table.insert_records', source_id: 'repos-data', records: [{ record_id: 'app', values: { alias: 'app', url: 'https://github.com/acme/app', base: 'main', primary: true } }] },
    ])
  }
  // a grant, a release and a finished run of alice's old workbench
  const github = lab.binding('rt_ood', ['acme/app'])
  const settings = await call('tok-alice', 'macro.commands', { workspace_id: old['tok-alice'] })
  const [{ agent_id: agent }] = settings.agents
  const wanted = (settings.macros.find((one) => one.wish_id === 'macro-sync') ?? {}).draft.commands
  await call('tok-alice', 'macro.grant', { workspace_id: old['tok-alice'], revision: settings.revision, grants: [
    ...wanted.map(({ id, version, resource, max_calls }) => ({ id, version, resource, max_calls, agent, schedule: false, binding: github })),
    { id: 'github.bundle', version: 1, resource: 'github', max_calls: 40, agent, schedule: false, binding: github },
    { id: 'coding.project', version: 1, resource: 'dev', max_calls: 1, agent, schedule: false, binding: lab.binding('rt_dev', ['acme/app']) },
  ] })
  await call('tok-alice', 'macro.publish', { workspace_id: old['tok-alice'], wish_id: 'macro-sync', open: true, subjects: [] })
  const start = async (workspace_id, wish_id, params) => {
    const ready = await call('tok-alice', 'macro.prepare', { workspace_id, wish_id, params })
    assert(ready.confirm_token, JSON.stringify(ready.problems ?? ready))
    return (await call('tok-alice', 'proc.start', { workspace_id, program: 'wish.xllm@1', idempotency_key: crypto.randomUUID(), params: { wish_id, stage: 'run', session_id: 's1', execution: { mode: 'delegated', confirm_token: ready.confirm_token } } })).run_id
  }
  const ended = async (workspace_id, run_id) => {
    for (let i = 0; ; i++) {
      const run = await call('tok-alice', 'proc.get', { workspace_id, run_id })
      if (['succeeded', 'failed', 'cancelled', 'interrupted'].includes(run.state)) return run
      assert(i < 300, 'the run did not end: ' + run.state)
      await wait(200)
    }
  }
  const synced = await start(old['tok-alice'], 'macro-sync', {})
  assert.equal((await ended(old['tok-alice'], synced)).state, 'succeeded')
  // a macro whose steps used to hand files on by themselves is not published again: what to do instead is said
  const refused = await ask('tok-alice', 'macro.publish', { workspace_id: old['tok-alice'], wish_id: 'macro-project', open: true, subjects: [] })
  assert.equal(refused.error?.sub_code, 'COMMAND_REBIND_REQUIRED', JSON.stringify(refused))

  // alice tried 0.2.0 by hand and has a run under way in a workspace of it
  const put = async (pikg) => {
    const [bucket_id, key] = ['user/aiworkspace/alice/exports', pikg.split(/[\\/]/).at(-1)]
    const done = await fetch(`http://127.0.0.1:${nfs}/bucket/v1/${bucket_id}/${key}`, { method: 'PUT', body: readFileSync(pikg) })
    assert(done.ok, await done.text())
    return ask('tok-alice-cli', 'ext.install', { pikg: { bucket_id, key } })
  }
  assert.equal((await put(trial)).action, 'upgraded')
  assert.deepEqual([(await entry('tok-alice')).version, (await entry('tok-alice')).origin], ['0.2.0', 'pikg'])
  const tried = await create('tok-alice', '试用的控制台')
  const console_ = await call('tok-alice', 'macro.commands', { workspace_id: tried })
  await call('tok-alice', 'macro.grant', { workspace_id: tried, revision: console_.revision, grants: [{ id: 'external.run', version: 1, resource: 'linux', max_calls: 1, agent, schedule: false, binding: {
    runtime_id: 'rt_linux', executor_id: 'exec-linux', profile_id: 'dev', account: 'developer', os: 'linux', name: 'linux', root: '/', cwd: '.', program: '/usr/bin/true', argv: [{ param: 'request', type: 'json' }], env: {}, timeout_ms: 600000, max_output_bytes: 131072,
  } }] })
  await call('tok-alice', 'macro.publish', { workspace_id: tried, wish_id: 'back-setup', open: true, subjects: [] })
  for (const [table, record_id, values] of [
    ['repos', 'app', { 名称: 'app', 地址: 'https://github.com/acme/app', 目标分支: 'main', 主仓: true, 布局: '同级目录' }],
    ['versions', 'v1', { 标识: '0.8.0', 名称: '0.8.0' }],
    ['tasks', 't1', { 标识: '0.8.0/t1', 名称: '一个任务', 类型: '开发', 版本: '0.8.0', 英文名: 't1' }],
  ]) {
    const { fields } = await read('tok-alice', tried, table)
    const cells = Object.entries(values).map(([name, value]) => {
      const field = fields.find((one) => one.name === name)
      assert(field, table + ' has no ' + name)
      return [field.field_id, field.options?.find((one) => one.label === value)?.option_id ?? value]
    })
    await commit('tok-alice', tried, [{ op: 'table.insert_records', source_id: table, records: [{ record_id, values: Object.fromEntries(cells) }] }])
  }
  const setup = (await call('tok-alice', 'macro.get', { workspace_id: tried, wish_id: 'back-setup' })).release.params
  const running = await start(tried, 'back-setup', Object.fromEntries(setup.map(({ name, type }) => [name, type === 'record' ? 't1' : 'linux'])))
  for (let i = 0; !lab.asked.length; i++) { assert(i < 150, 'the run did not reach the device'); await wait(200) }

  const before = { alice: await all('tok-alice', old['tok-alice']), bob: await all('tok-bob', old['tok-bob']) }

  // the update: the folder of the build, whole
  await restart(...built)
  for (const token of ['tok-alice', 'tok-bob', 'tok-hiker', 'tok-foot']) {
    const now = await entry(token)
    assert.deepEqual([now.version, now.origin, now.titles], [current, 'system', ['VibeCoding 控制台']], token)
    assert.equal(now.app_doc, appDoc(ours[0]))
    console.log(token, now)
  }
  // the run of before goes on under the operation it had, sent once
  lab.gate.resolve()
  const settled = await ended(tried, running)
  assert.equal(settled.state, 'failed')
  assert(JSON.stringify(settled).includes(lab.asked[0]))
  assert.equal(lab.programs.size, 1, 'asked as ' + lab.asked)
  // the workspaces of 0.1.25: controls, buttons, layout, tables, grants, releases and runs as they were
  assert.deepEqual({ alice: await all('tok-alice', old['tok-alice']), bob: await all('tok-bob', old['tok-bob']) }, before)
  assert.equal((await call('tok-alice', 'proc.get', { workspace_id: old['tok-alice'], run_id: synced })).state, 'succeeded')
  assert.equal((await ask('tok-alice', 'macro.publish', { workspace_id: old['tok-alice'], wish_id: 'macro-project', open: true, subjects: [] })).error?.sub_code, 'COMMAND_REBIND_REQUIRED')
  assert.equal((await read('tok-alice', old['tok-alice'], (await read('tok-alice', old['tok-alice'], 'task-card')).payload.def_ref.entity_id)).payload.provenance.version, '0.1.25')
  // the old script does not write into a workspace of the console
  const upgrade = (workspace) => assert.throws(() => execFileSync(process.execPath, [join(source, 'upgrade.mjs'), '--zone', `http://127.0.0.1:${api}`, '--workspace', workspace], { env: { PATH: process.env.PATH, AIWS_TOKEN: 'tok-alice' }, stdio: 'pipe', encoding: 'utf8' }), /Install the matching Vibe Coding package|was not made from the 0\.1\.x workbench/)
  upgrade(tried)
  upgrade(old['tok-alice'])
  // what is made now is the console, with no device, command or program of its own
  for (const token of ['tok-alice', 'tok-bob', 'tok-hiker', 'tok-foot']) {
    const made = await create(token, '新的控制台')
    const { entities } = await call(token, 'doc.outline', { workspace_id: made })
    for (const id of ['config', 'backlog', 'bench', 's-task', 'front-task', 'back-setup']) assert(entities.some((one) => one.entity_id === id), id)
    const commands = await call(token, 'macro.commands', { workspace_id: made })
    assert.deepEqual([commands.grants, commands.macros.filter((one) => one.release)], [[], []])
    // each command the macros ask for is in the catalog of this system, with as many calls
    for (const { id, version, max_calls } of commands.macros.flatMap((one) => one.draft?.commands ?? [])) {
      assert(commands.catalog.some((one) => one.id === id && one.version === version && one.max_calls >= max_calls), `${id}@${version} × ${max_calls}`)
    }
    assert.deepEqual(entities.filter((one) => one.type_id === 'buckyos.component-def'), [])
  }

  // started again nothing happens; what a person removed stays removed, also under other bytes of the same version
  await call('tok-foot', 'ext.uninstall', { pkg_id: PKG })
  const rebuilt = join(box, `vibe-coding-${current}.pikg`)
  pack(source, rebuilt, current, 1797000000)
  assert.notEqual(appDoc(rebuilt), appDoc(ours[0]))
  await restart(...built.filter((one) => one !== ours[0]), rebuilt)
  assert.equal(await entry('tok-foot'), undefined)
  assert.equal((await entry('tok-bob')).app_doc, appDoc(ours[0]))
  const conflict = await put(rebuilt)
  assert.equal(conflict.ok, false, JSON.stringify(conflict))
  assert.equal((await entry('tok-alice')).app_doc, appDoc(ours[0]))

  // to upgrade an old workspace its version comes back into the library by hand, after the product's was removed; and the other way
  assert.equal((await put(legacy)).ok, false)
  await call('tok-alice', 'ext.uninstall', { pkg_id: PKG })
  assert.equal((await put(legacy)).action, 'installed')
  await restart(...built)
  assert.deepEqual([(await entry('tok-alice')).version, (await entry('tok-alice')).origin], ['0.1.25', 'pikg'])
  await call('tok-alice', 'ext.uninstall', { pkg_id: PKG })
  assert.equal((await put(ours[0])).action, 'installed')
  assert.equal((await entry('tok-alice')).app_doc, appDoc(ours[0]))
  assert.deepEqual(await all('tok-alice', old['tok-alice']), before.alice)

  // alice installs a higher version by hand: the product's next one leaves it, and counts as offered to her
  const [major, minor, patch] = current.split('.').map(Number)
  const next = (n) => [major, minor, patch + n].join('.')
  const make = (version) => { const file = join(box, `vibe-coding-${version}.pikg`); pack(source, file, version); return file }
  assert.equal((await put(make(next(5)))).action, 'upgraded')
  await restart(make(next(1)))
  assert.deepEqual([(await entry('tok-alice')).version, (await entry('tok-alice')).origin], [next(5), 'pikg'])
  assert.equal((await entry('tok-bob')).version, next(1))
  assert.equal((await entry('tok-foot')).version, next(1))
  await call('tok-alice', 'ext.uninstall', { pkg_id: PKG })
  await restart(make(next(1)))
  assert.equal(await entry('tok-alice'), undefined)

  // the product goes back to the version before: nobody's library does. A higher version repairs it for everyone
  await restart(ours[0])
  assert.equal((await entry('tok-bob')).version, next(1))
  await restart(make(next(2)))
  for (const token of ['tok-alice', 'tok-bob', 'tok-hiker', 'tok-foot']) assert.deepEqual([(await entry(token)).version, (await entry(token)).origin], [next(2), 'system'], token)
  // and through all of it the old workspaces are what they were
  assert.deepEqual(await all('tok-bob', old['tok-bob']), before.bob)
})
