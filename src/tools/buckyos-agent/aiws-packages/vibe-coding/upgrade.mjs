import { createHash, randomUUID } from 'node:crypto'
import { readdirSync, readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { parseArgs } from 'node:util'
import { directoryHandlers } from './src/app.mjs'
import { legacyTask } from './src/legacy.mjs'
import { repoPath } from './src/workflow.mjs'
import { macroOps, macros } from './src/macros.mjs'
import { sourceId, tables } from './src/schema.mjs'

const { values: { zone, workspace: workspace_id, apply, direct } } = parseArgs({
  options: { zone: { type: 'string' }, workspace: { type: 'string' }, apply: { type: 'string' }, direct: { type: 'string' } },
})
const token = process.env.AIWS_TOKEN
if (!token || !zone || !workspace_id) throw Error('AIWS_TOKEN required. Usage: node upgrade.mjs --zone https://ZONE --workspace WS [--direct STAGED_DIRECTORY] [--apply DIGEST]')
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
    throw Error(method + ' ' + JSON.stringify(error ?? result?.error ?? result?.errors?.[0] ?? result?.status ?? res.status))
  }
  return result
}

const pkg_id = 'vibe-coding.buckyos.bns.did'
const read = async (entity_id) => (await rpc('doc.read', { workspace_id, entity_id })).content
const released = new URL('legacy/', import.meta.url)
const staging = direct ? pathToFileURL(resolve(direct) + '/') : released
const json = (path, base = staging) => JSON.parse(readFileSync(new URL(path, base), 'utf8'))
const hash = (data) => createHash('sha256').update(JSON.stringify(data, (_, v) =>
  v && typeof v === 'object' && !Array.isArray(v) ? Object.fromEntries(Object.keys(v).sort().map((k) => [k, v[k]])) : v,
)).digest('hex')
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
// A prior migration from 0.1.16 also wrote these keys, so their revision may exceed 1.
// Match both the program and all four values from the 0.1.19–21 template before replacing them.
const keys = ['prompt', 'inputs', 'analysis', 'program']
const beforeWorktrees = {
  develop: {
    digest: '5cfc3aea27b3370ba82671e3137de16f12c5c4e434a52f3c1a78cab0b83ca3d3',
    values: '391a86f3a95f9014973c7016860a093e2c3010ba178734838a35644ef69f06b5',
  },
  step: {
    digest: 'b4676e64250f4d3c8824e4afdac1096da68a60a628f0150f8bd40c93af5b5aaa',
    values: '45cf03f2fb4bfd67040d4ac7e517a149a00db326eadbcf9033e642a2206296d4',
  },
  start: {
    digest: 'bec46071833d710bc5ee13c7f1b656a1ee9eafbb12ba1c02cb22d0327f9ed968',
    values: 'eadca047f7117ba2ecf5ffc8f92e7efc939734f536a7681bb94e4a3d397f7b04',
  },
}
const from23 = {
  project: '5fda92f23885f4546ed8b73d4199af73a35e025d4eee2ac17e0ccb56269671f4',
  sync: '5405f3afb3cfa070df9666f127af47899ef905b36c03f8b4aa958fe05c720345',
}
const from22 = {
  "config": "86364e9763b4d532556513929e9dbcb7718924e060deb347d414039666f21477",
  "gh-status": "1e21b206d573b75de65ccd83b411e709eeadaece13adb57c137d57122774c3ad",
  "sync": "cc3d41f8d87bd3ffb0628baeb769bcc7882c0bc61453541c2bce1b0635263904",
  "scan-pr": "5afe8b457d3febfcad44e2c1f3c7fa60c6d3790a4b8953be29d86442c988497f",
  "draft": "fb85b5ca5b9e520d349271c21dfa9b6c3e041bc7158df03a0f94b17168b4db3c",
  "plan": "92176266a7d5009f8c9c93dfb68d9a5713fd3b4a50484063ba710b3ed10fb62f",
  "develop": "efc7ab4cbfde92ff7f8260fd19f3fb90482425dd0a3e866cec02ae54b5a8cc9b",
  "start": "80969761816c2ba7141ec6060cfb0f641f59aa455a96a2bb7e26a8e9487c1516",
  "step": "b91d385202c07e670a30392773cdeef708693e90bcdb48d0ea4744130b1a93cf",
  "verify": "47640d04126e44585a1a609ebcab9c0738e3d72af63a76c514269c9492534652",
  "pr": "9d1e07c4c46bd636642d7fe0beff994a1dbe46b4d20e82df94536413ee31310e",
  "audit": "bbd1534ddc2fa1916e6f3231c4ddf740c047098b36487b2927fe487964cfd29b",
  "return": "58ad47455da72ed674ad5cba29f4d8f06dcfd63a76c8b670f79274f32da27cd3",
  "test": "e5c419df2c7a34d26f2f3070270ad30bff27d371b4ec29197d7e9e5426766860",
  "pack": "393c9ba650f35257905299829b8afe825403446781a83247c0eeb766991273fb"
}
const version = json('app.json').version
// the console (0.2) shares the package id and nothing else: its pages are not made of this control and these macros
if (!version.startsWith('0.1.')) throw Error('This upgrade writes the 0.1.x workbench only, not ' + version)
const digest = json('aiws-manifest.json').controls[0].digest
const from = [
  'sha256:9b9a6e5e79b069613850dcca563e482bb0742b334f4786647ea4e5dd05144b35',
  'sha256:18922347e1c7315abc98d796ebef6bb3f370fc846c30d986ccccb82535d9bbd6',
  'sha256:84add872944513b76edd5764e1ea0ec9ec15db5f95e61bc895ed209f60f2bb1a',
  'sha256:5fde048b14b24fdd62fcccda7fd33b770ad0b682006d3640c8ae84a1b9c94cbe',
  'sha256:ba6375f7961c2a4191185ae3265b6e3daf0e6d46f79af2eb197a1d1b122985b7',
  'sha256:e8c4bb4d9b0647ad8154f86b383f26fbb5b5f4b89f6c2877b2e153f29c630c39',
  'sha256:7d73e22ac888c8913efaa236befb437fba659a3a9d8ed644e4f6de871f6895cc',
  'sha256:16efbc1314721124d4c4e4d4fbaf2b3fb01c5dbc53a7530fb312311c0cd45847',
]
const ws = (await rpc('ws.list', {})).workspaces.find((e) => e.workspace_id === workspace_id)
if (!ws?.owner) throw Error('Run this upgrade as the workspace owner')
const library = await rpc('ext.list_library', {})
const pkg = library.packages.find((p) => p.pkg_id === pkg_id && p.version === version)
if (pkg?.controls?.[0]?.digest !== digest) throw Error('Install the matching Vibe Coding package in your library first')
const outline = (await rpc('doc.outline', { workspace_id })).entities
const ids = new Set(outline.map((one) => one.entity_id))
if (!ids.has('task-card')) throw Error('This workspace was not made from the 0.1.x workbench. Nothing was changed.')
const def_entity_id = (await read('task-card')).payload.def_ref.entity_id
const def = (await read(def_entity_id)).payload.provenance
if (def?.pkg_id !== pkg_id || ![...from, digest].includes(def.digest)) throw Error('Unknown or customized workbench control')
const upgrade = (dry_run) => rpc('ext.upgrade', { workspace_id, items: [{ def_entity_id, pkg_id }], dry_run })
const control = def.digest !== digest
if (control) {
  const preview = await upgrade(true)
  if (preview.controls[0]?.to !== version) throw Error('Control version mismatch')
}
const fields = []
const preconditions = []
const additions = {
  sync: ['resume'],
  policy: ['worktree_hook', 'product', 'version_id', 'preview', 'project', 'history', 'location'],
  plan: ['task_name', 'repositories', 'project', 'location'],
}
for (const [table, fieldsToAdd] of Object.entries({ ...additions, repos: [] })) {
  const source_id = sourceId(table)
  const { content: current, content_rev } = await rpc('doc.read', { workspace_id, entity_id: source_id })
  preconditions.push({ target: { entity_id: source_id }, expect: { rev: content_rev } })
  for (const field_id of fieldsToAdd) {
    const field = tables[table].fields.find((f) => f.field_id === field_id)
    if (!field || !Array.isArray(current.fields)) throw Error('Missing table schema for ' + source_id)
    const matches = current.fields.filter((f) => f.field_id === field_id || f.name === field.name)
    if (!matches.length) {
      fields.push({ op: 'table.add_field', source_id, field })
      continue
    }
    const [f] = matches
    if (matches.length !== 1 || f.field_id !== field_id || f.name !== field.name || f.type !== field.type ||
        f.nullable !== true || f.required || f.unique || f.submitter || f.maintained_by === 'program' || f.default !== undefined) {
      throw Error('Conflicting field ' + source_id + '.' + field_id + ' (' + field.name + ')')
    }
  }
}
const request = {
  workspace_id,
  epoch: ws.epoch,
  protocol_version: '1.3',
  idempotency_key: randomUUID(),
  message: '升级工作台字段与命令宏 ' + version,
  preconditions,
}
// doc.read omits deleted fields whose IDs are still reserved. Check additions without staging any assets.
if (fields.length) {
  const preview = await rpc('doc.prepare', { ...request, operations: fields })
  if (preview.status !== 'ok') throw Error('Table update refused')
}
function programs(base) {
  const byTitle = new Map()
  const objects = 'templates/vibe-coding/objects/'
  for (const file of readdirSync(new URL(objects, base))) {
    if (!file.endsWith('.jobj')) continue
    const payload = json(objects + file, base).content
    if (payload?.program) byTitle.set(payload.title, payload)
  }
  return byTitle
}
const target = programs(staging)
const installed = programs(released)
const records = async (entity_id) => {
  const rows = []
  let cursor
  do {
    const selector = { kind: 'table_query', limit: 200, ...(cursor ? { cursor } : {}) }
    const { content } = await rpc('doc.read', { workspace_id, entity_id, selector })
    rows.push(...content.rows)
    cursor = content.next_cursor
  } while (cursor)
  return rows
}
const tasks = []
const mappings = []
const [policy] = await records('policy-data')
const siblings = (await records('repos-data')).filter((r) => !r.values.sample).map(({ values: r }) =>
  ({ alias: r.alias, path: repoPath(r.url), base: r.base }))
for (const { record_id, values: r, revs } of await records('plan-data')) {
  if (r.sample || !r.base || r.project || r.repositories) continue
  const project = legacyTask(record_id, r, siblings, policy?.values.worktree_hook)
  const { directory, originalTask: task, repos: list } = project
  tasks.push({ id: record_id, directory, repo: list[0].repo, base: list[0].base, entry: r.base, hook: project.hook, device: project.device, branch: r.branch, head: r.head || r.base, dirty: Boolean(r.dirty) })
  for (const [field_id, value] of Object.entries({ repositories: JSON.stringify(list), project: JSON.stringify(project), location: directory, ...(!r.task_name ? { task_name: task } : {}) }))
    mappings.push({ record_id, field_id, value, expect: { rev: revs[field_id] ?? 0 } })
}
const updates = []
const skipped = []
const created = []
for (const [i, name] of Object.keys(macros).entries()) {
  const op = macroOps(name, 'macros-content', 'mz' + String.fromCharCode(97 + i))
  const { entity_id } = op
  const payload = target.get(op.payload.title)
  if (!payload?.program.source) throw Error('Rebuild the exported template before upgrading')
  delete payload.analysis.basis
  if (direct) {
    op.payload.program.source = payload.program.source
    if (hash(payload) !== hash(op.payload)) throw Error('Rebuild the exported template before upgrading')
  }
  const bundled = installed.get(payload.title)
  op.payload = payload
  if (['project', 'lifecycle'].includes(name) && !ids.has(entity_id)) {
    created.push(op)
    created.push({
      op: 'entity.create', entity_id: 'device-' + name, type_id: 'buckyos.cell', parent_id: 'macros', order_key: 'z' + String.fromCharCode(97 + i),
      placement: { x: name === 'project' ? 0 : 430, y: 2480, w: 410, h: 236 },
      payload: { view: { type: 'wish' }, source_ref: { entity_id }, config: { show_links: false } },
    })
    continue
  }
  const { payload: old, key_revs } = await read(entity_id)
  if (old.program?.digest === payload.program.digest) continue
  const prior = beforeWorktrees[name]
  const original = old.program?.digest === previous[name] && keys.every((key) => key_revs[key] === 1)
  const values = hash(keys.map((key) => old[key]))
  const shipped = (bundled && values === hash(keys.map((key) => bundled[key]))) ||
    values === from23[name] || values === from22[name] ||
    (prior && old.program?.digest === prior.digest && values === prior.values)
  if ((!original && !shipped) || old.title !== payload.title) {
    skipped.push(entity_id)
    continue
  }
  updates.push({ op: 'entity.set_keys', entity_id, keys: keys.map((key) => ({ key, value: payload[key], expect: { rev: key_revs[key] } })) })
}
const bindings = []
for (const { entity_id, parent_id } of outline) {
  if (!['settings-work', 'branch-work'].includes(entity_id) && !/^req-.+-work$/.test(entity_id)) continue
  const { payload, key_revs } = await read(entity_id)
  if (payload.def_ref?.entity_id !== def_entity_id) continue
  const on = directoryHandlers(payload.on, parent_id)
  if (hash(on) === hash(payload.on)) continue
  const key = parent_id === 'settings' ? 'run_pack' : 'run_config'
  if (payload.on?.[key]?.wish_id !== (key === 'run_pack' ? 'macro-pack' : 'macro-config') || skipped.includes(on[key].wish_id)) {
    skipped.push(entity_id)
    continue
  }
  bindings.push({ op: 'entity.set_keys', entity_id, keys: [{ key: 'on', value: on, expect: { rev: key_revs.on } }] })
}
const operations = [...fields, ...created, ...updates, ...bindings, ...(mappings.length ? [{ op: 'table.set_values', source_id: 'plan-data', values: mappings }] : [])]
const fingerprint = hash([url.origin, workspace_id, ws.epoch, version, operations, preconditions, skipped, def_entity_id, def, digest])
console.log(JSON.stringify({
  workspace_id, title: ws.title, version, control,
  fields: fields.map((op) => op.source_id + '.' + op.field.field_id),
  macros: [...created, ...updates].filter((op) => op.entity_id.startsWith('macro-')).map((op) => op.entity_id),
  controls: bindings.map((op) => op.entity_id),
  tasks,
  skipped, digest: fingerprint,
}, null, 2))
if (apply === undefined) process.exit(0)
if (apply !== fingerprint) throw Error('Upgrade plan changed. Preview again.')
for (const op of [...updates, ...created.filter((c) => c.payload.program)]) {
  const { source: obj_id } = op.payload?.program ?? op.keys.find((k) => k.key === 'program').value
  const uploaded = await rpc('asset.import_object', { workspace_id, obj_id })
  if (uploaded.object_id !== obj_id) throw Error('Staged program does not match the package')
}
if (operations.length && (await rpc('doc.prepare', { ...request, operations })).status !== 'ok') throw Error('Upgrade refused')
if (operations.length) {
  const reply = await rpc('doc.commit', { ...request, operations })
  if (reply.status !== 'accepted') throw Error('Table or macro update refused')
}
if (control) await upgrade(false)
console.log('Upgrade applied. Review and authorize commands before publishing the upgraded macros.')
