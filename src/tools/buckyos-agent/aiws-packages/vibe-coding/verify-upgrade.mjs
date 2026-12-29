import assert from 'node:assert/strict'
import { execFileSync, fork } from 'node:child_process'
import { once } from 'node:events'
import { readFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { fileURLToPath } from 'node:url'
import { setTimeout as wait } from 'node:timers/promises'

const [previous, next] = process.argv.slice(2)
assert(previous && next, 'node verify-upgrade.mjs <0.1.22.pikg> <new.pikg>')
const at = (path) => fileURLToPath(new URL(path, import.meta.url))
const address = async () => {
  const server = createServer().listen(0, '127.0.0.1')
  await once(server, 'listening')
  const { port } = server.address()
  server.close()
  return 'http://127.0.0.1:' + port
}
const zone = await address()
const nfs = await address()
const api = zone + '/kapi/aiworkspace'
const service = fork(at('../../../../frame/desktop/tests/aiworkspace/start-backend.mjs'), [], {
  env: {
    PATH: process.env.PATH,
    AIWS_E2E_PIKG: previous,
    AIWS_E2E_PACKAGE_VERSION: '0.1.22',
    AIWS_E2E_BACKEND_PORT: new URL(zone).port,
    AIWS_E2E_NDM_PORT: new URL(nfs).port,
    AIWS_BIN: process.env.AIWS_BIN || at('../../../../target/debug/aiworkspace'),
    NFS_BIN: process.env.NFS_BIN || at('../../../../target/debug/nfs_server'),
    AIWS_MEDIA_PORT: 'off',
  },
})
let seq = 0
async function call(method, params, token = 'tok-alice') {
  const res = await fetch(api, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ method, params, sys: [++seq, token] }),
  })
  const { result, error } = await res.json()
  assert(result && !error && result.ok !== false && !['conflict', 'rejected'].includes(result.status), method + ' ' + JSON.stringify(error ?? result).slice(0, 1000))
  return result
}
try {
  for (let i = 0; i < 300; i++) {
    if (service.exitCode !== null) throw Error('Standalone backend exited')
    if (await fetch(api + '/healthz').then((r) => r.ok, () => false) && await fetch(nfs).then(() => true, () => false)) break
    await wait(100)
  }
  const { workspace_id } = await call('ext.create_from_template', { pkg_id: 'vibe-coding.buckyos.bns.did', template_id: 'vibe-coding', title: '0.1.22 副本' })
  const ws = (await call('ws.list', {})).workspaces.find((w) => w.workspace_id === workspace_id)
  const read = async (entity_id, selector) => (await call('doc.read', { workspace_id, entity_id, selector })).content
  const rows = async (id) => (await read(id, { kind: 'table_query', limit: 100 })).rows
  const old = await read('macro-audit')
  const prior = (await read('task-card')).payload.def_ref
  await call('doc.commit', {
    workspace_id, epoch: ws.epoch, protocol_version: '1.3', idempotency_key: crypto.randomUUID(), message: '保留原任务',
    operations: [
      { op: 'table.insert_records', source_id: 'repos-data', records: [{ record_id: 'app', values: { alias: 'app', url: 'https://github.com/acme/app', base: 'main', primary: true } }] },
      { op: 'table.insert_records', source_id: 'plan-data', records: [{ record_id: 't1', values: {
        title: '旧任务', task_name: 'existing', repo: 'app', branch: 'feat/old', base: 'a'.repeat(40), head: 'b'.repeat(40),
        status: 'doing', dirty: '1 个文件', device: '工作机', prompt: '保留自定义提示词',
      } }] },
      { op: 'entity.set_keys', entity_id: 'macro-audit', keys: [{ key: 'prompt', value: '定制审查', expect: { rev: old.key_revs.prompt } }] },
    ],
  })
  const bucket_id = 'user/aiworkspace/alice/exports', key = 'upgrade.pikg'
  const upload = await fetch(nfs + '/bucket/v1/' + bucket_id + '/' + key, { method: 'PUT', body: readFileSync(next) })
  assert(upload.ok, await upload.text())
  await call('ext.install', { pikg: { bucket_id, key } }, 'tok-alice-cli')
  const upgrade = (...args) => execFileSync(process.execPath, [at('upgrade.mjs'), '--zone', zone, '--workspace', workspace_id, ...args], {
    env: { PATH: process.env.PATH, AIWS_TOKEN: 'tok-alice' }, encoding: 'utf8',
  })
  const before = (await rows('plan-data'))[0].values
  const preview = JSON.parse(upgrade())
  assert.deepEqual((await rows('plan-data'))[0].values, before)
  assert.deepEqual(preview.skipped, ['macro-audit'])
  assert.equal(preview.tasks[0].directory, 'tasks/existing/app')
  upgrade('--apply', preview.digest)
  const migrated = (await rows('plan-data'))[0].values
  for (const [name, value] of Object.entries(before)) assert.deepEqual(migrated[name], value, name)
  assert.equal(JSON.parse(migrated.repositories)[0].head, before.head)
  assert.equal(JSON.parse(migrated.project).legacy, true)
  assert.equal((await read('macro-audit')).payload.prompt, '定制审查')
  assert.equal((await read('settings-work')).payload.on.run_pack.wish_id, 'macro-project')
  assert.equal((await read('branch-work')).payload.on.run_config.wish_id, 'macro-lifecycle')
  assert.deepEqual((await read('task-card')).payload.def_ref, prior)
  const again = JSON.parse(upgrade())
  assert.deepEqual([again.control, again.macros, again.fields, again.tasks], [false, [], [], []])
  console.log(JSON.stringify({ workspace_id, version: preview.version, fields: preview.fields, tasks: preview.tasks, skipped: preview.skipped, repeated: again.macros }))
} finally {
  service.kill('SIGTERM')
  if (service.exitCode === null) await once(service, 'exit')
}
