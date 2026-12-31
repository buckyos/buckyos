import { note, surface, text } from '../src/blocks.mjs'
import { assets, backOp, backs, frontOp, fronts, tidyOp } from './macros.mjs'
import { tables } from './schema.mjs'

const letters = 'abcdefghijklmnopqrstuvwxyz'
const commits = []
const add = (message, ...parts) => commits.push({ message, operations: parts.flat() })
const rect = (x, y, w, h) => ({ x, y, w, h })
const folder = (entity_id, parent_id, order_key, title) => ({ op: 'entity.create', entity_id, type_id: 'buckyos.container', parent_id, order_key, name: title, payload: { kind: 'folder', title } })
const cell = (entity_id, parent_id, order_key, payload, placement) => ({ op: 'entity.create', entity_id, type_id: 'buckyos.cell', parent_id, order_key, ...(placement ? { placement } : {}), payload })
const column = (table, name) => tables[table].fields.find((f) => f.name === name)?.field_id ?? (() => { throw Error(`${table} has no field ${name}`) })()
const optionOf = (table, name, label) => tables[table].fields.find((f) => f.name === name).options.find((o) => o.label === label).option_id
const table = (name, parent_id, order_key) => ({
  op: 'entity.create', entity_id: name, type_id: 'buckyos.table-source', parent_id, order_key, name: tables[name].title,
  ...(tables[name].schema ? { schema_id: tables[name].schema } : {}),
  payload: { title_field_id: tables[name].fields[0].field_id, fields: tables[name].fields },
})
const cmp = (source, name, operator, value) => ({ op: 'cmp', field_id: column(source, name), operator, ...(value === undefined ? {} : { value }) })
const view = (id, page, order, source, title, columns, more = {}, placement) => cell(id, page, order, {
  title, view: { type: 'table' }, source_ref: { entity_id: source }, fields: columns.map(([name, width]) => ({ field_id: column(source, name), width })), ...more,
}, placement)
const press = (id, page, order, title, on, placement) => cell(id, page, order, { title, view: { type: 'button' }, on: { click: { kind: 'wish', ...on } } }, placement)
const cells = (names) => Object.fromEntries(Object.entries(names).map(([name, cell_id]) => [name, { cell_id }]))
const entities = (names) => Object.fromEntries(Object.entries(names).map(([name, entity_id]) => [name, { entity_id }]))
const front = (key, { blocks, backends, samples, tables: written, config } = {}) => ({ wish_id: 'front-' + key, ui: {
  ...(blocks ? { blocks: cells(blocks) } : {}), ...(samples ? { samples: entities(samples) } : {}), ...(written ? { tables: entities(written) } : {}),
  ...(backends ? { backends: Object.fromEntries(backends.map((name) => [name, { wish_id: 'back-' + name }])) } : {}), ...(config ? { config } : {}),
} })
const macro = (key, page, order, title) => cell('macro-' + key, page, order, { title, view: { type: 'wish' }, source_ref: { entity_id: 'back-' + key }, config: { show_links: false } })
const params = (...ids) => ({ interactive: true, params: { embedded: true, definitions: ids.map((id) => ({ id, type: 'text', default: '样板' })) } })
const records = (source, rows) => ({ op: 'table.insert_records', source_id: source, records: rows.map(([record_id, values]) => ({ record_id, values: Object.fromEntries(Object.entries(values).map(([name, value]) => {
  const f = tables[source].fields.find((one) => one.name === name)
  return [f.field_id, f.options?.find((o) => o.label === value)?.option_id ?? value]
})) })) })

add('建立画布和样板',
  surface('config', '工作区配置', 'flow', 'a', { interactive: true }),
  surface('backlog', '未规划意图', 'free', 'b', { interactive: true }),
  folder('samples', 'surfaces', 'c', '样板'),
  folder('s-version', 'samples', 'a', '版本样板'),
  surface('bench', '工作台', 'free', 'd', params('version'), 's-version'),
  surface('oplog', '操作记录', 'flow', 'e', params('version'), 's-version'),
  surface('s-task', '任务样板', 'flow', 'f', params('version', 'task'), 'samples'),
  folder('records', 'data', 'v', '共享数据'),
  folder('macros', 'data', 'w', '宏'),
)

const shared = ['versions', 'tasks', 'todos', 'ops', 'issues', 'pulls', 'repos', 'runtimes', 'files', 'prompts']
add('建立数据表', ...shared.map((name, i) => table(name, 'records', letters[i])), table('topics', 'bench-content', 'a'))

add('填入提示词和 Runtime 说明',
  records('prompts', [
    ['plan', { 操作: '生成计划', 提示词: '为任务「{{任务}}」制定开发计划。\n\n目标：{{目标}}\n来源：{{来源}}\n附加意图：{{附加意图}}\n\n现有计划：\n{{现有计划}}\n\n先看清仓库里的说明和现有实现，再拆成能独立完成、独立验证的小项。' }],
    ['run', { 操作: '执行', 提示词: '在当前任务目录里完成下面这一项，任务是「{{任务}}」。\n\n{{TODO}}\n\n任务目标：{{目标}}\n附加意图：{{附加意图}}\n\n遵循仓库里的 AGENTS.md。工作分支是 {{分支}}，不要切换分支，不要推送。补齐测试并运行，完成后提交，再用几句话说明改了什么、验证了什么、还有什么没做。' }],
    ['review', { 操作: '审查', 提示词: '审查任务「{{任务}}」。只读，不修改文件。\n\n目标：{{目标}}\n来源：{{来源}}\n附加意图：{{附加意图}}\n\n检查正确性、改动范围、回归风险和测试覆盖，结论写清文件和行。' }],
    ['test', { 操作: '测试', 提示词: '为任务「{{任务}}」做测试并写报告。不修改受版本管理的文件。\n\n{{TODO}}\n\n目标：{{目标}}\n附加意图：{{附加意图}}\n\n逐项写出环境、命令、结果和没有验证的部分。' }],
  ]),
  records('runtimes', [
    ['linux', { 名称: 'Linux 开发机', 系统: 'Linux', 资源别名: 'linux', 说明: '没有批准的设备不会出现在执行窗口里。' }],
    ['macos', { 名称: 'Mac 开发机', 系统: 'macOS', 资源别名: 'macos' }],
    ['windows', { 名称: 'Windows 开发机', 系统: 'Windows', 资源别名: 'windows' }],
  ]),
)

add('放置宏', ...backs.map((key, i) => backOp(key, 'b' + letters[i])), ...(await Promise.all(Object.keys(fronts).map((key, i) => frontOp(key, 'f' + letters[i])))), tidyOp('bench-content', 'b'))

const hidden = { op: 'or', args: [cmp('versions', '状态', 'is_empty'), cmp('versions', '状态', 'ne', optionOf('versions', '状态', '已隐藏'))] }
add('布置工作区配置',
  text('config-intro', 'config', 'a', null, '# VibeCoding 控制台\n1. 添加仓库，勾选主仓。\n2. 工作区主人在右上角菜单的「系统命令与资源」里批准设备和 GitHub，再发布下面的宏。\n3. 新建版本，在它的工作台里创建任务。\n\n[未规划意图](#backlog)　[版本样板](#bench)　[任务样板](#s-task)'),
  text('config-versions', 'config', 'b', null, '## 版本\n版本完成后可把状态改成「已完成」或「已隐藏」。隐藏的版本不在这张表里显示，去掉表的筛选就能找回。'),
  view('versions-view', 'config', 'c', 'versions', '版本', [['名称', 140], ['工作台', 150], ['状态', 90], ['默认', 80], ['目标分支', 120], ['说明', 240]], { filter: hidden }),
  press('new-version', 'config', 'd', '新建版本', front('version', { blocks: { versions: 'versions-view' }, samples: { version: 's-version' }, tables: { versions: 'versions' } })),
  press('default-version', 'config', 'e', '设为默认版本', front('default', { blocks: { versions: 'versions-view', picked: 'versions-view' }, tables: { versions: 'versions' } })),
  text('config-repos', 'config', 'f', null, '## 仓库\n「名称」要与设备配置里的授权仓库一致。填写地址不会授予访问权限。'),
  view('repos-view', 'config', 'g', 'repos', '仓库', [['名称', 110], ['地址', 260], ['目标分支', 100], ['主仓', 80], ['布局', 100], ['目录', 120], ['同步 Issue', 110], ['同步 PR', 100], ['同步结果', 200], ['同步时间', 150]]),
  press('add-repo', 'config', 'h', '添加仓库', front('repo', { tables: { repos: 'repos' } })),
  text('config-runtime', 'config', 'i', null, '## Runtime 和私有文件\n执行窗口只列出已批准的设备。私有文件只写清单名和要放的位置，文件内容和它在设备上的路径留在设备配置里，不进入工作区。'),
  view('runtimes-view', 'config', 'j', 'runtimes', 'Runtime', [['名称', 160], ['系统', 90], ['资源别名', 100], ['说明', 320]]),
  view('files-view', 'config', 'k', 'files', '私有文件', [['清单名', 160], ['仓库', 110], ['放到', 200], ['必需', 80], ['说明', 240]]),
  text('config-prompts', 'config', 'l', null, '## 提示词\n可用 {{任务}}、{{目标}}、{{来源}}、{{TODO}}、{{附加意图}}、{{分支}}、{{现有计划}}。改动从下一次执行起生效。'),
  view('prompts-view', 'config', 'm', 'prompts', '提示词', [['操作', 110], ['提示词', 640]]),
  text('config-macros', 'config', 'n', null, '## 宏\n每个宏都可以打开修改，也可以换成输入输出相同的另一个。按钮用到的收参宏在数据模式的「宏」文件夹里。'),
  ...backs.map((key, i) => macro(key, 'config', 'o' + letters[i])),
)

add('布置未规划意图',
  text('backlog-head', 'backlog', 'a', rect(40, 24, 640, 90), '# 未规划意图\n先收集，再在版本工作台里整理。[工作区配置](#config)'),
  press('sync-issues', 'backlog', 'b', '同步 Issue', { wish_id: 'back-issues' }, rect(720, 40, 180, 56)),
  view('issues-view', 'backlog', 'c', 'issues', 'Issue', [['标题', 300], ['仓库', 90], ['编号', 70], ['状态', 80], ['处理', 100], ['人工补充', 200], ['地址', 220]], { filter: { op: 'or', args: [cmp('issues', '处理', 'is_empty'), cmp('issues', '处理', 'eq', optionOf('issues', '处理', '待整理'))] } }, rect(40, 136, 860, 420)),
  note('idea-1', 'backlog', 'd', rect(940, 136, 220, 180), '把想法写成便签，随意摆放。'),
  note('idea-2', 'backlog', 'e', rect(940, 340, 220, 180), '整理 Topic 时会一起读这里的便签。', 'sticky', '#d9f0ff'),
)

const forVersion = (source) => ({ filter: cmp(source, '版本', 'eq', { $param: 'version' }) })
const newTask = (id, order, title, picked, config, placement) => press(id, 'bench', order, title, front('task', { ...(picked ? { blocks: { picked } } : {}), samples: { task: 's-task' }, tables: { tasks: 'tasks' }, config }), placement)
const taskColumns = [['名称', 180], ['任务页', 130], ['类型', 80], ['状态', 90], ['分支', 200]]
add('布置版本样板',
  text('bench-head', 'bench', 'a', rect(40, 24, 700, 90), '## 版本工作台\n先点左侧的「设计」就能移动、复制、删除和连线，点「运行」再使用按钮。[操作记录](#oplog)　[工作区配置](#config)'),
  cell('tidy-view', 'bench', 'b', { title: '整理 Topic', view: { type: 'wish' }, source_ref: { entity_id: 'tidy' }, config: { show_links: false } }, rect(40, 136, 420, 300)),
  view('topics-view', 'bench', 'c', 'topics', '主题', [['主题', 150], ['说明', 190], ['来源', 170], ['状态', 80], ['备注', 90]], { data_ownership: 'fresh' }, rect(500, 136, 700, 300)),
  newTask('start-dev', 'd', '启动开发', 'topics-view', { kind: '开发' }, rect(1230, 136, 180, 56)),
  view('tasks-view', 'bench', 'e', 'tasks', '任务', taskColumns, { ...forVersion('tasks'), sorts: [{ field_id: 'at', direction: 'desc' }] }, rect(500, 480, 700, 300)),
  newTask('start-test', 'f', '集成测试', null, { kind: '测试', name: '集成测试', goal: '在干净环境里按这个版本的改动跑一遍集成测试，产出报告。' }, rect(1230, 480, 180, 56)),
  newTask('start-release', 'g', '发布测试', null, { kind: '测试', name: '发布测试', goal: '安装候选包，检查全新安装、升级和回滚，产出报告。' }, rect(1230, 556, 180, 56)),
  press('sync-pulls', 'bench', 'h', '同步 PR', { wish_id: 'back-pulls' }, rect(40, 824, 180, 56)),
  view('pulls-view', 'bench', 'i', 'pulls', 'PR', [['标题', 210], ['状态', 90], ['仓库', 70], ['编号', 70], ['分支', 160], ['作者', 80], ['地址', 220]], forVersion('pulls'), rect(500, 824, 700, 260)),
  newTask('start-review', 'j', 'Review', 'pulls-view', { kind: 'Review', goal: '审查选中的 PR，产出报告。' }, rect(1230, 824, 180, 56)),
  view('bench-issues', 'bench', 'k', 'issues', 'Issue 来源', [['标题', 200], ['仓库', 70], ['编号', 70], ['处理', 80]], {}, rect(40, 480, 420, 300)),
  text('oplog-head', 'oplog', 'a', null, '# 操作记录\n这个版本的每次操作，新的在上面。[工作台](#bench)'),
  view('oplog-view', 'oplog', 'b', 'ops', '操作记录', [['时间', 150], ['操作', 120], ['对象', 170], ['结果', 150], ['附加意图', 160], ['目标', 200], ['设备', 90], ['报告', 320], ['运行', 150]], { ...forVersion('ops'), sorts: [{ field_id: 'at', direction: 'desc' }] }),
)

const mine = (source, name) => ({ filter: cmp(source, name, 'eq', { $param: 'task' }) })
const onTask = { task: 'task-view' }
add('布置任务样板',
  view('task-view', 's-task', 'a', 'tasks', '任务信息', [['名称', 200], ['状态', 90], ['目标', 320], ['来源', 220]], { ...mine('tasks', '标识'), config: { layout: 'cards' } }),
  press('do-goal', 's-task', 'b', '调整目标', front('goal', { blocks: onTask, tables: { tasks: 'tasks', ops: 'ops' } })),
  press('do-setup', 's-task', 'c', '准备开发环境', front('setup', { blocks: onTask, backends: ['setup'], tables: { ops: 'ops' } })),
  view('env-view', 's-task', 'ca', 'tasks', '开发环境', [['环境', 130], ['Runtime', 90], ['分支', 210], ['目录', 260], ['Agent 说明', 300], ['英文名', 120]], mine('tasks', '标识')),
  press('do-plan', 's-task', 'd', '生成或调整计划', front('plan', { blocks: onTask, backends: ['plan'], tables: { ops: 'ops' } })),
  view('todos-view', 's-task', 'e', 'todos', 'TODO', [['任务项', 280], ['状态', 90], ['说明', 320], ['结果', 280]], { ...mine('todos', '任务'), sorts: [{ field_id: 'order', direction: 'asc' }], config: { create_defaults: { task: { $param: 'task' } } } }),
  press('do-run', 's-task', 'f', '执行 TODO', front('run', { blocks: { ...onTask, todo: 'todos-view' }, backends: ['run'], tables: { ops: 'ops' } })),
  press('do-state', 's-task', 'g', '设状态', front('state', { blocks: onTask, tables: { tasks: 'tasks', ops: 'ops' } })),
  view('ops-view', 's-task', 'h', 'ops', '执行记录', [['时间', 150], ['操作', 120], ['对象', 170], ['结果', 150], ['附加意图', 160], ['目标', 200], ['设备', 90], ['报告', 320], ['运行', 150]], { ...mine('ops', '任务'), sorts: [{ field_id: 'at', direction: 'desc' }] }),
  text('task-notes', 's-task', 'i', null, '## 笔记\n这里的内容每个任务各有一份。想让以后的任务多一份清单或图表，就加到「任务样板」里。'),
)

export const workspace = { assets, controls: [], commits }
