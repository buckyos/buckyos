import { control, panel } from './app.mjs'
import { note, surface, text } from './blocks.mjs'
import { edge } from './edges.mjs'
import { assets, macroOps, macros } from './macros.mjs'
import { needDoc, needPage, PLAN_COLUMNS } from './need.mjs'
import * as samples from './samples.mjs'
import { sourceId, stepTemplate, tables } from './schema.mjs'

const commits = []
const add = (message, ...parts) => commits.push({ message, operations: parts.flat() })
const rect = (x, y, w, h) => ({ x, y, w, h })
const page = (id, title, order, mode = 'flow', parent = 'surfaces') => surface(id, title, mode, order, { interactive: true }, parent)

const stored = (table, values) =>
  Object.fromEntries(
    Object.entries(values)
      .filter(([, value]) => value !== '' && value !== undefined)
      .map(([name, value]) => {
        const field = tables[table].fields.find((one) => one.name === name)
        if (!field) throw Error(table + ' has no field ' + name)
        return [field.field_id, field.options?.find((option) => option.label === value)?.option_id ?? value]
      }),
  )
const records = (table, rows) => (rows.length ? [{ op: 'table.insert_records', source_id: sourceId(table), records: rows.map(([record_id, values]) => ({ record_id, values: stored(table, values) })) }] : [])
const sampled = (rows) => rows.map(([id, values]) => [id, { ...values, 样例: true }])

const source = (name, folder, order) => ({
  op: 'entity.create',
  entity_id: sourceId(name),
  type_id: 'buckyos.table-source',
  parent_id: folder,
  order_key: order,
  name: tables[name].title,
  ...(tables[name].schema ? { schema_id: tables[name].schema } : {}),
  payload: { title_field_id: tables[name].fields.find((field) => field.type === 'text').field_id, fields: tables[name].fields },
})
const grid = (id, parent, order, name, columns, more = {}) => ({
  op: 'entity.create',
  entity_id: id,
  type_id: 'buckyos.cell',
  parent_id: parent,
  order_key: order,
  payload: {
    title: tables[name].title,
    view: { type: 'table' },
    source_ref: { entity_id: sourceId(name) },
    fields: columns.map(([field_id, width]) => ({ field_id, width })),
    ...more,
  },
})
const work = (id, parent, order, title, placement) => ({
  op: 'entity.create',
  entity_id: id,
  type_id: 'buckyos.cell',
  parent_id: parent,
  order_key: order,
  ...(placement ? { placement } : {}),
  payload: { ...panel, title },
})
const wish = (key, parent, order, placement) => ({
  op: 'entity.create',
  entity_id: 'device-' + key,
  type_id: 'buckyos.cell',
  parent_id: parent,
  order_key: order,
  placement,
  payload: { view: { type: 'wish' }, source_ref: { entity_id: 'macro-' + key }, config: { show_links: false } },
})

add(
  '建立版本目录和画布',
  { op: 'entity.create', entity_id: 'current', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', name: '当前版本', payload: { kind: 'folder', title: '当前版本' } },
  page('main', '版本主画布', 'a', 'free', 'current'),
  page('branch', '开发计划', 'b', 'flow', 'current'),
  page('release', '发布准备', 'c', 'flow', 'current'),
  page('settings', '工作区配置', 'p'),
  page('intents', '原始意图与候选需求', 'q'),
  page('macros', '设备与授权', 'r', 'free'),
  page('records', '交付记录', 's'),
  page('history', '操作记录', 't'),
  page('backlog', '未规划版本', 'u', 'free'),
  { op: 'entity.create', entity_id: 'req-docs', type_id: 'buckyos.container', parent_id: 'data', order_key: 'v', name: '需求文档', payload: { kind: 'folder', title: '需求文档' } },
)

const home = { repos: 'settings', policy: 'settings', templates: 'settings', checks: 'settings', sync: 'settings', inbox: 'intents', candidates: 'intents', items: 'records', plan: 'branch', verify: 'records', deliveries: 'records', pulls: 'records', reviews: 'records', releases: 'release', log: 'history' }
add('建立业务数据表', ...Object.entries(home).map(([name, parent], i) => source(name, parent + '-content', 'b' + String.fromCharCode(97 + i))))

const prompts = [
  ['draft', '整理意图', '把下面的便签和 Issue 按用户目标归纳成需求。同一目标合并，保留每条来源，写清验收条件，拿不准的列为待决问题。'],
  ['plan', '更新需求', '根据补充意图修订《{{需求}}》，列出有变化的验收标准和边界条件，不要删掉仍然有效的内容。'],
  ['develop', '开始开发', '把《{{需求}}》拆成开发任务。每项只改一个仓库、用一个分支，写明开发环境和可以运行的验证方法。'],
  ['step', '执行下一项', stepTemplate],
  ['audit', '执行 Review', '审查 {{PR}}《{{需求}}》从 {{分支}} 到 {{目标分支}} 的改动。检查正确性、改动范围、回归风险和测试覆盖，结论写清文件和行。'],
  ['start', '批准开发计划'],
  ['verify', '运行 DV'],
  ['pr', '创建主 Issue 和 PR'],
  ['return', '发送审查意见'],
  ['test', '运行发布测试'],
  ['gh-status', '检查 OOD1 GitHub CLI'],
  ['sync', '同步 Issue'],
  ['scan-pr', '扫描 PR'],
].map(([id, 操作, 提示词]) => [id, { 操作, 提示词 }])
add(
  '填入配置和样例',
  records('repos', sampled(samples.repos)),
  records('policy', [['policy', { 工作区: '我的项目', '自动同步 Issue': false, '草稿 PR': true }]]),
  records('templates', prompts),
  records('inbox', sampled(samples.inbox)),
  records('items', sampled([
    ...samples.needs.map(({ id, code, title, owner, stage, sources = [] }) => [id, { 编号: code, 标题: title, 负责人: owner, 类型: '需求', 阶段: stage, 标识: id, 文档: 'doc-' + id, 画布: 'req-' + id, 来源: sources.map(([ref]) => ref).join(',') }]),
    ...samples.pulls,
  ])),
  records('plan', sampled(samples.planRows)),
)

const spots = [rect(14, 122, 201, 139), rect(14, 268, 201, 139), rect(14, 414, 201, 139), rect(14, 560, 201, 139)]
const card = rect(259, 8, 900, 690)
add(
  '布置版本主画布',
  text('product', 'main', 'a', rect(6, 0, 420, 62), '# 我的项目'),
  text('ideas', 'main', 'b', rect(6, 65, 218, 49), '## 原始意图'),
  ...samples.notes.map(([id, body, look, color], i) => note(id, 'main', 'c' + String.fromCharCode(97 + i), spots[i], body, look, color)),
  work('task-card', 'main', 'g', '开发任务', card),
)
add(
  '写入样例需求',
  ...samples.needs.flatMap(({ id, title, body, sources = [] }, i) => {
    const order = 'd' + String.fromCharCode(97 + i)
    return [
      needDoc({ need: id, title, body: '# ' + title + '\n' + body, sources, order }),
      ...needPage({ need: id, title, order, panel: { ...panel, bindings: { ...panel.bindings, doc: { entity_id: 'doc-' + id } } } }),
    ]
  }),
)
const wires = samples.notes.map(([id, , , , need], i) => need && ['wire-' + id, i, id]).filter(Boolean)
add('关联便签和需求', ...wires.map(([wire, i, id]) => edge(wire, 'main', 'x' + String.fromCharCode(97 + i), { id, ...spots[i] }, { id: 'task-card', ...card }, 'w')))

add(
  '布置计划、配置和记录',
  text('branch-nav', 'branch', 'a', null, '[版本主画布](#main)　[工作区配置](#settings)'),
  work('branch-work', 'branch', 'b', '计划总览'),
  grid('plan-grid', 'branch', 'c', 'plan', PLAN_COLUMNS),
  text('settings-nav', 'settings', 'a', null, '[版本主画布](#main)　[原始意图](#intents)　[操作记录](#history)'),
  work('settings-work', 'settings', 'b', '配置检查'),
  grid('repos-grid', 'settings', 'c', 'repos', [['alias', 95], ['url', 340], ['base', 118], ['primary', 90], ['sample', 70]]),
  grid('policy-grid', 'settings', 'd', 'policy', [['title', 130], ['version', 90], ['auto', 120], ['draft', 84], ['account', 120], ['author', 120], ['email', 170]]),
  text('settings-tip', 'settings', 'e', null, 'GitHub 账号填 OOD1 上 gh 登录的机器账号，用来核对，不用填令牌。\n### 提示词和默认设备\n默认设备填设备名称，可以写多台，用逗号隔开，会按开发环境匹配。修改「执行下一项」的提示词只影响之后新建的 TODO。可用 {{需求}}、{{任务}}、{{仓库}}、{{分支}}、{{目标分支}}、{{开发环境}} 和 {{验证方法}}。'),
  grid('templates-grid', 'settings', 'f', 'templates', [['title', 150], ['runtime', 150], ['prompt', 430]]),
  text('intents-nav', 'intents', 'a', null, '[版本主画布](#main)　[工作区配置](#settings)'),
  work('intents-work', 'intents', 'b', '候选需求'),
  grid('inbox-grid', 'intents', 'c', 'inbox', [['title', 230], ['repo', 70], ['number', 70], ['state', 90], ['handled', 90], ['note', 180], ['url', 220]]),
  text('release-nav', 'release', 'a', null, '[版本主画布](#main)　[工作区配置](#settings)　[交付记录](#records)'),
  work('release-work', 'release', 'b', '发布测试'),
  grid('releases-grid', 'release', 'c', 'releases', [['version', 90], ['platform', 90], ['repo', 80], ['build', 120], ['artifact', 200], ['result', 90]]),
  text('records-nav', 'records', 'a', null, '[版本主画布](#main)　[操作记录](#history)'),
  grid('deliveries-grid', 'records', 'b', 'deliveries', [['title', 190], ['decision', 70], ['state', 90], ['at', 130], ['issue', 220], ['problem', 200]]),
  grid('pulls-grid', 'records', 'c', 'pulls', [['repo', 150], ['branch', 160], ['state', 90], ['url', 240], ['problem', 180]]),
  grid('verify-grid', 'records', 'd', 'verify', [['result', 80], ['final', 90], ['versions', 260], ['device', 120], ['at', 130], ['report', 260]]),
  grid('reviews-grid', 'records', 'e', 'reviews', [['code', 90], ['round', 60], ['result', 100], ['head', 150], ['at', 130], ['report', 280]]),
  grid('items-grid', 'records', 'f', 'items', [['code', 90], ['title', 200], ['kind', 60], ['stage', 90], ['owner', 90], ['repo', 80], ['closed', 60]]),
  text('history-nav', 'history', 'a', null, '[版本主画布](#main)　[交付记录](#records)'),
  grid('log-grid', 'history', 'b', 'log', [['title', 130], ['subject', 170], ['result', 110], ['device', 110], ['executor', 80], ['at', 130], ['report', 300]], { sorts: [{ field_id: 'at', direction: 'desc' }] }),
  text('backlog-head', 'backlog', 'a', rect(30, 20, 640, 105), '# 未规划版本\n先收集想法，再决定进入哪个版本。[版本主画布](#main)'),
)

const groups = [
  ['github', '## OOD1 上的 GitHub 操作\n选择装有 gh 的 Linux 设备。「同步 Issue」和「扫描 PR」可以设定周期。', ['gh-status', 'sync', 'scan-pr', 'start', 'pr', 'return']],
  ['dev', '## 开发机上的 Agent\n为 Linux、macOS、Windows 各选可用的设备，设备上要装好 git，以及 Codex 或 Claude Code。', ['draft', 'plan', 'develop', 'step', 'audit']],
  ['dv', '## DV 和发布测试\n选择独立的测试环境，不要用开发机或 OOD1。', ['verify', 'test']],
  ['local', '## 不需要设备\n这两项只读取工作区里的内容。', ['config', 'pack']],
]
add('放置业务宏', ...Object.keys(macros).map((key, i) => macroOps(key, 'macros-content', 'm' + String.fromCharCode(97 + i))))
let y = 110
const shelves = groups.flatMap(([id, title, keys], g) => {
  const order = String.fromCharCode(98 + g)
  const top = y + 84
  y = top + Math.ceil(keys.length / 3) * 256 + 24
  return [
    ...text('macros-' + id, 'macros', order, rect(0, top - 84, 1260, 74), title),
    ...keys.map((key, i) => wish(key, 'macros', order + String.fromCharCode(97 + i), rect((i % 3) * 430, top + Math.floor(i / 3) * 256, 410, 236))),
  ]
})
add(
  '布置设备与授权',
  text('macros-nav', 'macros', 'a', rect(0, 0, 1260, 84), '[版本主画布](#main)　[工作区配置](#settings)\n每个操作由工作区所有者发布一次，选好允许使用的设备，再开放给成员。发布时能看到它会执行的全部命令。'),
  shelves,
)
if (groups.flatMap(([, , keys]) => keys).sort().join() !== Object.keys(macros).sort().join()) throw Error('Every macro needs a place on the devices page')

const gone = [...wires.map(([wire]) => wire), ...samples.notes.flatMap(([id]) => [id, id + '-data'])]
export const workspace = { assets, controls: [control(gone)], commits }
