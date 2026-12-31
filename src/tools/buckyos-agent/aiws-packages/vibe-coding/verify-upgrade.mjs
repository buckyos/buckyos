import assert from 'node:assert/strict'
import { execFileSync, fork } from 'node:child_process'
import { once } from 'node:events'
import { readFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { fileURLToPath } from 'node:url'
import { setTimeout as wait } from 'node:timers/promises'

const [previous, next, direct] = process.argv.slice(2)
assert(previous && next, 'node verify-upgrade.mjs <old.pikg> <new.pikg> [staged-directory]')
const sourceVersion = execFileSync('python3', ['-c',
  'import json, sys, zipfile; print(json.loads(zipfile.ZipFile(sys.argv[1]).read("APPDOC.json"))["version"])', previous,
], { encoding: 'utf8' }).trim()
assert(['0.1.22', '0.1.23', '0.1.24', '0.1.25'].includes(sourceVersion), 'Unsupported source version ' + sourceVersion)
const hasProject = sourceVersion !== '0.1.22'
const hasResume = ['0.1.24','0.1.25'].includes(sourceVersion)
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
    AIWS_E2E_PACKAGE_VERSION: sourceVersion,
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
  const { workspace_id } = await call('ext.create_from_template', { pkg_id: 'vibe-coding.buckyos.bns.did', template_id: 'vibe-coding', title: sourceVersion + ' 副本' })
  const ws = (await call('ws.list', {})).workspaces.find((w) => w.workspace_id === workspace_id)
  const head = async () => (await call('ws.get_info', { workspace_id })).head_seq
  const read = async (entity_id, selector) => (await call('doc.read', { workspace_id, entity_id, selector })).content
  const rows = async (id) => (await read(id, { kind: 'table_query', limit: 100 })).rows
  const old = await read('macro-audit')
  const prior = (await read('task-card')).payload.def_ref
  const task = {
    title: '旧任务', task_name: 'existing', repo: 'app', branch: 'feat/old', base: 'a'.repeat(40), head: 'b'.repeat(40),
    status: 'doing', dirty: '1 个文件', device: '工作机', prompt: '保留自定义提示词',
  }
  const imported = []
  if (hasProject) {
    const repos = [{ name: 'app', repo: 'acme/app', base: 'main', sha: task.base, role: 'write', branch: task.branch, head: task.head }]
    task.location = 'versions/v071/tasks/existing/app'
    task.repositories = JSON.stringify(repos)
    task.project = JSON.stringify({ version: 'v071', primary: 'app', entry: task.base, task: task.task_name, worktree: 't1', device: task.device, directory: task.location, cwd: 'app', repos })
    const since = '2026-06-01T01:02:03Z'
    const layout = {
      primary: 'app', source: 'acme/app', base: 'main', version: 'main', entry: task.base, runtime: 'rt_dev',
      repos: [repos[0], { name: 'sdk', repo: 'acme/sdk', base: 'main', role: 'read' }], missing: ['acme/sdk'],
    }
    const [policy] = await rows('policy-data')
    imported.push(
      { op: 'table.set_values', source_id: 'policy-data', values: Object.entries({ product: 'app', preview: JSON.stringify(layout) }).map(([field_id, value]) => ({
        record_id: policy.record_id, field_id, value, expect: { rev: policy.revs[field_id] ?? 0 },
      })) },
      { op: 'table.insert_records', source_id: 'sync-data', records: [{ record_id: 'app-sync', values: {
        repo_id: 'repo-1', repo: 'app', result: '新增 47 · 更新 0', at: since,
        ...(hasResume
          ? { resume: JSON.stringify({ path: 'acme/app', offset: 47, latest: since }), problem: '尚未读完，请再次同步 Issue 继续。' }
          : { since, problem: '这次没有读完，下次从断点继续。' }),
      } }] },
      { op: 'table.insert_records', source_id: 'inbox-data', records: Array.from({ length: 47 }, (_, i) => ({
        record_id: 'issue-' + (i + 1), values: {
          repo_id: 'repo-1', repo: 'app', number: i + 1, title: '问题 ' + (i + 1), state: 'open', updated: since,
          ...(i === 0 ? { note: '保留人工补充', handled: 'o2' } : {}),
        },
      })) },
    )
  }
  await call('doc.commit', {
    workspace_id, epoch: ws.epoch, protocol_version: '1.3', idempotency_key: crypto.randomUUID(), message: '保留原任务',
    operations: [
      { op: 'table.insert_records', source_id: 'repos-data', records: [{ record_id: 'app', values: { alias: 'app', url: 'https://github.com/acme/app', base: 'main', primary: true } }] },
      { op: 'table.insert_records', source_id: 'plan-data', records: [{ record_id: 't1', values: task }] },
      ...imported,
      { op: 'entity.set_keys', entity_id: 'macro-audit', keys: [{ key: 'prompt', value: '定制审查', expect: { rev: old.key_revs.prompt } }] },
    ],
  })
  const bucket_id = 'user/aiworkspace/alice/exports', key = 'upgrade.pikg'
  const upload = await fetch(nfs + '/bucket/v1/' + bucket_id + '/' + key, { method: 'PUT', body: readFileSync(next) })
  assert(upload.ok, await upload.text())
  await call('ext.install', { pikg: { bucket_id, key } }, 'tok-alice-cli')
  const upgrade = (...args) => execFileSync(process.execPath, [at('upgrade.mjs'), '--zone', zone, '--workspace', workspace_id, ...(direct ? ['--direct', direct] : []), ...args], {
    env: { PATH: process.env.PATH, AIWS_TOKEN: 'tok-alice' }, encoding: 'utf8',
  })
  const before = (await rows('plan-data'))[0].values
  const retained = async () => ({
    audit: (await read('macro-audit')).payload,
    preview: (await rows('policy-data'))[0].values.preview,
    sync: (await rows('sync-data')).map(({ record_id, values }) => ({ record_id, values })),
    inbox: (await rows('inbox-data')).map(({ record_id, values }) => ({ record_id, values })),
  })
  const saved = await retained()
  const projectDigest = hasProject ? (await read('macro-project')).payload.program.digest : null
  const syncDigest = (await read('macro-sync')).payload.program.digest
  const originalHead = await head()
  const preview = JSON.parse(upgrade())
  assert.equal(await head(), originalHead)
  assert.deepEqual((await rows('plan-data'))[0].values, before)
  assert.equal(preview.control, true)
  assert.equal(preview.version, direct ? '0.1.26' : '0.1.25')
  if (hasProject) {
    assert.deepEqual(preview.fields, hasResume ? [] : ['sync-data.resume'])
    if (direct) {
      assert(preview.macros.includes('macro-project'))
      assert(preview.macros.includes('macro-step'))
      assert(!preview.macros.includes('macro-audit'))
    } else {
      assert.deepEqual(preview.macros, hasResume ? ['macro-project'] : ['macro-project', 'macro-sync'])
    }
    assert.deepEqual([preview.controls, preview.tasks, preview.skipped], [[], [], direct ? ['macro-audit'] : []])
    assert.deepEqual(JSON.parse(saved.preview).missing, ['acme/sdk'])
    assert.equal(saved.inbox.length, 47)
    assert.equal(saved.inbox.find((row) => row.record_id === 'issue-1').values.note, '保留人工补充')
  } else {
    assert.deepEqual(preview.skipped, ['macro-audit'])
    assert.equal(preview.tasks[0].directory, 'tasks/existing/app')
  }
  upgrade('--apply', preview.digest)
  const migrated = (await rows('plan-data'))[0].values
  if (hasProject) {
    assert.deepEqual(migrated, before)
  } else {
    for (const [name, value] of Object.entries(before)) assert.deepEqual(migrated[name], value, name)
    assert.equal(JSON.parse(migrated.repositories)[0].head, before.head)
    assert.equal(JSON.parse(migrated.project).legacy, true)
  }
  assert.equal(saved.audit.prompt, '定制审查')
  assert.deepEqual(await retained(), saved)
  assert.notEqual((await read('macro-project')).payload.program.digest, projectDigest)
  assert.equal((await read('macro-sync')).payload.program.digest === syncDigest, hasResume && !direct)
  const resume = (await read('sync-data')).fields.find((f) => f.field_id === 'resume')
  assert.deepEqual([resume.name, resume.type, resume.nullable], ['续读位置', 'text', true])
  assert.equal((await read('settings-work')).payload.on.run_pack.wish_id, 'macro-project')
  assert.equal((await read('branch-work')).payload.on.run_config.wish_id, 'macro-lifecycle')
  assert.deepEqual((await read('task-card')).payload.def_ref, prior)
  assert.equal((await read(prior.entity_id)).payload.provenance.digest, JSON.parse(readFileSync(direct ? direct + '/aiws-manifest.json' : at('legacy/aiws-manifest.json'))).controls[0].digest)
  const upgradedHead = await head()
  const again = JSON.parse(upgrade())
  assert.deepEqual([again.control, again.controls, again.macros, again.fields, again.tasks], [false, [], [], [], []])
  upgrade('--apply', again.digest)
  assert.equal(await head(), upgradedHead)
  console.log(JSON.stringify({ workspace_id, sourceVersion, version: preview.version, fields: preview.fields, macros: preview.macros, tasks: preview.tasks, inbox: saved.inbox.length, skipped: preview.skipped, repeated: again.macros }))
} finally {
  service.kill('SIGTERM')
  if (service.exitCode === null) await once(service, 'exit')
}
