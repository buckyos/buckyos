import { createHash, randomUUID } from 'node:crypto'
import { readdirSync, readFileSync } from 'node:fs'
import { parseArgs } from 'node:util'
import { macroOps, macros } from './src/macros.mjs'

const { values: { zone, workspace: workspace_id, apply } } = parseArgs({
  options: { zone: { type: 'string' }, workspace: { type: 'string' }, apply: { type: 'string' } },
})
const token = process.env.AIWS_TOKEN
if (!token || !zone || !workspace_id) throw Error('AIWS_TOKEN required. Usage: node upgrade.mjs --zone https://ZONE --workspace WS [--apply DIGEST]')
const url = new URL(zone)
if (url.protocol !== 'https:' && !(url.protocol === 'http:' && ['127.0.0.1', 'localhost'].includes(url.hostname))) {
  throw Error('Use HTTPS or a loopback test server')
}
if (url.href !== url.origin + '/') throw Error('--zone requires an origin')
let seq = 0
async function rpc(method, params) {
  const res = await fetch(url.origin + '/kapi/aiworkspace', {
    method: 'POST',
    redirect: 'error',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ method, params, sys: [++seq, token] }),
  })
  const { error, result } = await res.json()
  if (!res.ok || error || !result || result.ok === false || ['conflict', 'rejected'].includes(result.status)) {
    throw Error(method + ' ' + JSON.stringify(error ?? result?.error ?? result?.status ?? res.status))
  }
  return result
}

const pkg_id = 'vibe-coding.buckyos.bns.did'
const read = async (entity_id) => (await rpc('doc.read', { workspace_id, entity_id })).content
const json = (path) => JSON.parse(readFileSync(new URL(path, import.meta.url), 'utf8'))
const previous = {
  'config': '98ea71a2a6d7b2c64bcb4380f42715c1eec1f9b97b74e36e81838f8919f3a4c8',
  'gh-status': 'cce14367d9879d32b9654f764c17bcf98656e550b28ef6e177e9b91f1aeb2aa3',
  'sync': '9e18c51a49ef0168eafa23b082ba2baf8cab692503590054ca769e2272a8796d',
  'scan-pr': 'c91969ce17545bf5f68c57761f9204d2734b61f54c65ae5e86d35000a05ca110',
  'draft': '7837c0b9453c877268a2760c4f7c342fa2f3216959ae93491f16f15bd9afb139',
  'plan': '845df95f17ad4a0f7f71978ee65c9df8a753b38459f20620f9b845c6a58e4bcc',
  'develop': '7250daba171e993c6cad9475c793a289a939f7b924b4c74fa0914e0cbdc43c12',
  'start': '4883746e5c9f35d32c468e3fddfe4617f73b99cbe68f3a31e533f1a9ae7c4abe',
  'step': '8daf8eee6757d04bb86582347fa8b36b664cf9061c40bb103aca7f6d67724b7f',
  'verify': '77663fd7de4b921be9a5165b4e8ec49ac0ed3f38b2b66124ad9ca39045f21ea2',
  'pr': '12f56d8e19ecebc81f6814ba19c845270f3b47543eef639cf743873e9ed10fa7',
  'audit': '51f4559ab3c764d9357ef85bd20094ac7135c3e624ac4cc6277d4f3c0d7358c1',
  'return': 'c5af332e720dbedbef781921db4f5eb75e4d1353fcd2739498c21353176fc12d',
  'test': '13a0b8c3502ae62d2cf0b478a4400224858574ce0512e400e5c811572d2f93ba',
  'pack': '3b8fe33dc55edb99ef1abb01c7444787488347238d6f5e2300d3d40644022b7f',
}
const version = json('app.json').version
const digest = json('aiws-manifest.json').controls[0].digest
const from = 'sha256:ba6375f7961c2a4191185ae3265b6e3daf0e6d46f79af2eb197a1d1b122985b7'
const ws = (await rpc('ws.list', {})).workspaces.find((e) => e.workspace_id === workspace_id)
if (!ws?.owner) throw Error('Run this upgrade as the workspace owner')
const library = await rpc('ext.list_library', {})
const pkg = library.packages.find((p) => p.pkg_id === pkg_id && p.version === version)
if (pkg?.controls?.[0]?.digest !== digest) throw Error('Install the matching Vibe Coding package in your library first')
const def_entity_id = (await read('task-card')).payload.def_ref.entity_id
const def = (await read(def_entity_id)).payload.provenance
if (def?.pkg_id !== pkg_id || ![from, digest].includes(def.digest)) throw Error('Unknown or customized workbench control')
const upgrade = (dry_run) => rpc('ext.upgrade', { workspace_id, items: [{ def_entity_id, pkg_id }], dry_run })
const control = def.digest !== digest
if (control) {
  const preview = await upgrade(true)
  if (preview.controls[0]?.to !== version) throw Error('Control version mismatch')
}
const source = new Map()
const objects = 'templates/vibe-coding/objects/'
for (const file of readdirSync(new URL(objects, import.meta.url))) {
  if (!file.endsWith('.jobj')) continue
  const program = json(objects + file).content?.program
  if (program) source.set(program.digest, program.source)
}
const operations = []
const skipped = []
for (const name of Object.keys(macros)) {
  const { entity_id, payload } = macroOps(name, 'macros-content', 'm')
  const { payload: old, key_revs } = await read(entity_id)
  if (old.program?.digest === payload.program.digest) continue
  const keys = ['prompt', 'inputs', 'analysis', 'program']
  if (old.program?.digest !== previous[name] || keys.some((key) => key_revs[key] !== 1) || old.title !== payload.title) {
    skipped.push(entity_id)
    continue
  }
  payload.program.source = source.get(payload.program.digest)
  if (!payload.program.source) throw Error('Rebuild the exported template before upgrading')
  operations.push({ op: 'entity.set_keys', entity_id, keys: keys.map((key) => ({ key, value: payload[key], expect: { rev: key_revs[key] } })) })
}
const fingerprint = createHash('sha256').update(JSON.stringify([url.origin, workspace_id, ws.epoch, operations, def, digest])).digest('hex')
console.log(
  JSON.stringify({ workspace_id, title: ws.title, version, control, macros: operations.map((op) => op.entity_id), skipped, digest: fingerprint }, null, 2),
)
if (apply === undefined) process.exit(0)
if (apply !== fingerprint) throw Error('Upgrade plan changed. Preview again.')
for (const op of operations) {
  const { source: obj_id } = op.keys.find((k) => k.key === 'program').value
  const uploaded = await rpc('asset.import_object', { workspace_id, obj_id })
  if (uploaded.object_id !== obj_id) throw Error('Staged program does not match the package')
}
if (operations.length) {
  const reply = await rpc('doc.commit', {
    workspace_id,
    epoch: ws.epoch,
    protocol_version: '1.3',
    idempotency_key: randomUUID(),
    message: '升级工作台命令宏 ' + version,
    operations,
  })
  if (reply.status !== 'accepted') throw Error('Macro update refused')
}
if (control) await upgrade(false)
console.log('Upgrade applied. Review and authorize commands before publishing the upgraded macros.')
