import { control, directoryHandlers, panel } from './app.mjs'
import { surface, text } from './blocks.mjs'
import { assets, macroOps, macros } from './macros.mjs'
import { PLAN_COLUMNS } from './need.mjs'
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
const records = (table, rows) => ({ op: 'table.insert_records', source_id: sourceId(table), records: rows.map(([record_id, values]) => ({ record_id, values: stored(table, values) })) })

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
  payload: { ...panel, on: directoryHandlers(panel.on, parent), title },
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
  page('macros', '宏与授权', 'r', 'free'),
  page('records', '交付记录', 's'),
  page('history', '操作记录', 't'),
  page('backlog', '未规划版本', 'u', 'free'),
  { op: 'entity.create', entity_id: 'req-docs', type_id: 'buckyos.container', parent_id: 'data', order_key: 'v', name: '需求文档', payload: { kind: 'folder', title: '需求文档' } },
)

const home = { repos: 'settings', policy: 'settings', templates: 'settings', checks: 'settings', sync: 'settings', inbox: 'intents', candidates: 'intents', items: 'records', plan: 'branch', verify: 'records', deliveries: 'records', pulls: 'records', reviews: 'records', releases: 'release', log: 'history' }
add('建立业务数据表', ...Object.entries(home).map(([name, parent], i) => source(name, parent + '-content', 'b' + String.fromCharCode(97 + i))))

const prompts = [
  ['draft', '整理意图', '把下面的便签和 Issue 按用户目标归纳成需求。只读查看当前版本源码，核对实现现状。同一目标合并，保留每条来源，写清验收条件，拿不准的列为待决问题。'],
  ['plan', '更新需求', '只读查看当前版本源码，根据补充意图修订《{{需求}}》。列出有变化的验收标准和边界条件，不要删掉仍然有效的内容。'],
  ['develop', '开始开发', '只读查看当前版本源码，把《{{需求}}》拆成开发任务。一个任务可以联调多个仓库。列出修改仓及各自的分支、只读依赖和不参与的仓库，写明开发环境和验证方法。'],
  ['step', '执行下一项', stepTemplate],
  ['audit', '执行 Review', '审查 {{PR}}《{{需求}}》从 {{分支}} 到 {{目标分支}} 的改动。检查正确性、改动范围、回归风险和测试覆盖，结论写清文件和行。'],
  ['project', '准备项目版本'],
  ['lifecycle', '管理任务目录'],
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
  '填入默认策略和提示词',
  records('policy', [['policy', { 工作区: '我的项目', 版本ID: 'main', '自动同步 Issue': false, '草稿 PR': true }]]),
  records('templates', prompts),
)

add(
  '布置版本主画布',
  text('product', 'main', 'a', rect(6, 0, 420, 62), '# 我的项目'),
  text('ideas', 'main', 'b', rect(6, 65, 218, 49), '## 手写便签'),
  work('task-card', 'main', 'g', '开发任务', rect(259, 8, 900, 690)),
)

add(
  '布置计划、配置和记录',
  text('branch-nav', 'branch', 'a', null, '[版本主画布](#main)　[工作区配置](#settings)'),
  work('branch-work', 'branch', 'b', '计划总览'),
  grid('plan-grid', 'branch', 'c', 'plan', PLAN_COLUMNS),
  text('settings-nav', 'settings', 'a', null, '[版本主画布](#main)　[原始意图](#intents)　[操作记录](#history)'),
  work('settings-work', 'settings', 'b', '配置检查'),
  grid('repos-grid', 'settings', 'c', 'repos', [['alias', 95], ['url', 340], ['base', 118], ['primary', 90]]),
  grid('policy-grid', 'settings', 'd', 'policy', [['title', 130], ['version', 90], ['auto', 120], ['draft', 84]]),
  text('settings-tip', 'settings', 'e', null, '工作区主人在设置的「系统命令与资源」里绑定仓库、设备和执行身份。这里的仓库列表用于收集 Issue 和 PR。产品主仓的目标分支同时用作版本入口。项目依赖由主仓提供，填写地址不会授予访问权限。\n### 提示词\n修改「执行下一项」的提示词只影响之后新建的 TODO。可用 {{需求}}、{{任务}}、{{仓库}}、{{分支}}、{{目标分支}}、{{开发环境}} 和 {{验证方法}}。'),
  grid('templates-grid', 'settings', 'f', 'templates', [['title', 150], ['prompt', 430]]),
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
  ['github', '## OOD1 上的 GitHub 操作\n选择已获授权的仓库。「同步 Issue」和「扫描 PR」可以设定周期。', ['gh-status', 'sync', 'scan-pr', 'pr', 'return']],
  ['dev', '## 开发机上的 Agent\n先授权 dev 的项目工具。核对本地主仓的准备入口和仓库范围，再同步版本。', ['project', 'draft', 'plan', 'develop', 'start', 'step', 'lifecycle', 'audit']],
  ['dv', '## DV 和发布测试\n联合验证使用隔离开发机的本地提交。发布测试需要单独授权文件复制和测试机。', ['verify', 'test']],
  ['local', '## 不需要设备\n这两项只读取工作区里的内容。', ['config', 'pack']],
]
add('放置业务宏', ...Object.keys(macros).map((key, i) => macroOps(key, 'macros-content', 'm' + String.fromCharCode(97 + i))))
let y = 86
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
  '布置宏与授权',
  text('macros-nav', 'macros', 'a', rect(0, 0, 1260, 80), '工作区主人先在[版本主画布](#main)或[工作区配置](#settings)点击「设置自动化」，按需授权并发布宏。\n在这里可以单独管理每个宏的成员权限、定时运行和重新发布。'),
  shelves,
)
if (groups.flatMap(([, , keys]) => keys).sort().join() !== Object.keys(macros).sort().join()) throw Error('Every macro needs a place on the devices page')

export const workspace = { assets, controls: [control()], commits }
