import { surface, text } from './blocks.mjs'
import { assets, backOp, backs, commands, frontOp, fronts, tidyOp, toolOp } from './macros.mjs'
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
/** A second card of a request: the runs it has, without a copy of it. */
const card = (id, page, order, source, title, placement) => cell(id, page, order, { title, view: { type: 'wish' }, source_ref: { entity_id: source }, config: { show_links: false } }, placement)
/** The standard to-do list over the lines of a table a page shows. */
const todoList = (entity_id, parent_id, order_key, title, filter, defaults) => ({
  op: 'entity.create', entity_id, type_id: 'buckyos.container', parent_id, order_key,
  payload: { kind: 'todo', layout: { mode: 'data' }, title, config: { mode: 'list', create_defaults: defaults }, bindings: { items: { entity_id: 'todos', selector: { kind: 'table_query', filter } } } },
})
const press = (id, page, order, title, on, placement) => cell(id, page, order, { title, view: { type: 'button' }, on: { click: { kind: 'wish', ...on } } }, placement)
const cells = (names) => Object.fromEntries(Object.entries(names).map(([name, cell_id]) => [name, { cell_id }]))
const entities = (names) => Object.fromEntries(Object.entries(names).map(([name, entity_id]) => [name, { entity_id }]))
const front = (key, { blocks, backends, samples, tables: written, config } = {}) => ({ wish_id: 'front-' + key, ui: {
  ...(blocks ? { blocks: cells(blocks) } : {}), ...(samples ? { samples: entities(samples) } : {}), ...(written ? { tables: entities(written) } : {}),
  ...(backends ? { backends: Object.fromEntries(Object.entries(backends).map(([name, key]) => [name, { wish_id: 'back-' + key }])) } : {}), ...(config ? { config } : {}),
} })
const listed = (kind, macros) => Object.entries(macros).map(([key, title]) => '[' + title + '](#' + kind + '-' + key + ')').join('　')
const macro = (key, page, order) => card('macro-' + key, page, order, 'back-' + key)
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

const shared = ['versions', 'tasks', 'todos', 'ops', 'issues', 'pulls', 'repos', 'files', 'prompts']
add('建立数据表', ...shared.map((name, i) => table(name, 'records', letters[i])), table('topics', 'bench-content', 'a'), toolOp('records', 'x'))

add('填入提示词',
  records('prompts', [
    ['plan', { 操作: '生成计划', 提示词: '为任务「{{任务}}」制定开发计划。\n\n目标：{{目标}}\n来源：{{来源}}\n附加意图：{{附加意图}}\n\n现有计划：\n{{现有计划}}\n\n先看清仓库里的说明和现有实现，再拆成能独立完成、独立验证的小项。' }],
    ['run', { 操作: '执行', 提示词: '在当前任务目录里完成下面这一项，任务是「{{任务}}」。\n\n{{TODO}}\n\n任务目标：{{目标}}\n来源：{{来源}}\n附加意图：{{附加意图}}\n\n遵循仓库里的 AGENTS.md。工作分支是 {{分支}}，不要切换分支，不要推送。补齐测试并运行。这一项做完要提交一次：git add 后 git commit，提交说明写清这一项做了什么，不要留下没提交的改动。最后用几句话说明改了什么、验证了什么、还有什么没做。' }],
    ['review', { 操作: '审查', 提示词: '审查任务「{{任务}}」。只读，不修改文件。\n\n审查对象：{{对象}}\n目标：{{目标}}\n来源：{{来源}}\n附加意图：{{附加意图}}\n\n检查正确性、改动范围、回归风险和测试覆盖，结论写清文件和行。' }],
    ['test', { 操作: '测试', 提示词: '为任务「{{任务}}」做测试并写报告。不修改受版本管理的文件。\n\n{{TODO}}\n\n检查对象：{{对象}}\n候选包：{{候选包}}\n目标：{{目标}}\n来源：{{来源}}\n附加意图：{{附加意图}}\n\n逐项写出环境、命令、结果和没有验证的部分。' }],
  ]),
)

add('放置宏', ...Object.keys(backs).map((key, i) => backOp(key, 'b' + letters[i])), ...(await Promise.all(Object.keys(fronts).map((key, i) => frontOp(key, 'f' + letters[i])))), tidyOp('bench-content', 'b'))

const showing = { op: 'or', args: [cmp('versions', '隐藏', 'is_empty'), cmp('versions', '隐藏', 'eq', false)] }
const versionViews = { versions: 'versions-view', hidden: 'hidden-view' }
const versionTable = { tables: { versions: 'versions' } }
add('布置工作区配置',
  text('config-intro', 'config', 'a', null, '# VibeCoding 控制台\n1. 添加仓库，勾选主仓。\n2. 新建版本，在它的工作台里整理意图、创建任务。\n3. 要同步 GitHub，或让开发机干活时，请工作区主人在右上角菜单打开「命令授权」，点「允许」。\n\n只整理意图、建版本和任务，用不到开发机，也不用授权。\n\n[未规划意图](#backlog)　[版本样板](#bench)　[任务样板](#s-task)'),
  text('config-versions', 'config', 'b', null, '## 版本\n没有指明版本的操作归到默认版本。做完的版本可以收起，它的画布、任务和记录都留着。'),
  view('versions-view', 'config', 'c', 'versions', '版本', [['名称', 140], ['工作台', 150], ['状态', 90], ['默认', 80], ['目标分支', 120], ['说明', 240]], { filter: showing }),
  press('new-version', 'config', 'd', '新建版本', front('version', { blocks: versionViews, samples: { version: 's-version' }, ...versionTable })),
  press('default-version', 'config', 'e', '设为默认版本', front('default', { blocks: { ...versionViews, picked: 'versions-view' }, ...versionTable })),
  press('hide-version', 'config', 'ea', '收起选中的版本', front('hide', { blocks: { picked: 'versions-view' }, ...versionTable, config: { hide: true } })),
  view('hidden-view', 'config', 'eb', 'versions', '收起的版本', [['名称', 140], ['工作台', 150], ['状态', 90], ['默认', 80], ['说明', 240]], { filter: cmp('versions', '隐藏', 'eq', true) }),
  press('show-version', 'config', 'ec', '恢复选中的版本', front('hide', { blocks: { picked: 'hidden-view' }, ...versionTable, config: { hide: false } })),
  text('config-repos', 'config', 'f', null, '## 仓库\n「名称」要与开发机配置里的仓库名一致。Issue 和 PR 用机器上 `gh` 登录的账号读取，它能看到哪些仓库由 GitHub 决定。版本没有写目标分支时，用这里的目标分支。'),
  view('repos-view', 'config', 'g', 'repos', '仓库', [['名称', 110], ['地址', 260], ['目标分支', 100], ['主仓', 80], ['布局', 100], ['目录', 120], ['同步 Issue', 110], ['同步 PR', 100], ['同步结果', 200], ['同步时间', 150]]),
  press('add-repo', 'config', 'h', '添加仓库', front('repo', { tables: { repos: 'repos' } })),
  text('config-machine', 'config', 'i', null, '## 开发机和私有文件\n准备环境、生成计划和执行，用的是分配给 Agent 的机器。工作区主人点「准备机器」，自己的 Agent 就会检查每台机器，装好项目工具，再在对话里问仓库放在哪、允许执行哪些命令、开工前要装哪些依赖，然后写好机器的配置。加了仓库、换了机器，或宏提示缺东西时，再点一次。\n\n每台机器要有 Python 3.9 以上版本、Git，以及登录好的 Codex 或 Claude Code。下面的文件是项目工具 `aiws-workspace` 的源码。配置是用户目录下的 `.aiws-workspace.json`，想自己写时见[控制台说明](https://github.com/buckyos/buckyos/blob/main/src/tools/buckyos-agent/aiws-packages/vibe-coding/console/README.md)。\n\n在哪台机器准备的环境，后面的计划和执行就在哪台。私有文件只写清单名和要放的位置，文件内容和它在机器上的路径留在机器的配置里，不进入工作区。'),
  press('prepare-machine', 'config', 'ia', '准备机器', front('machine', { blocks: { repos: 'repos-view' } })),
  cell('tool-view', 'config', 'j', { title: '项目工具', view: { type: 'asset' }, source_ref: { entity_id: 'project-tool' } }),
  view('files-view', 'config', 'k', 'files', '私有文件', [['清单名', 160], ['仓库', 110], ['放到', 200], ['必需', 80], ['说明', 240]]),
  text('config-prompts', 'config', 'l', null, '## 提示词\n可用 {{任务}}、{{目标}}、{{来源}}、{{TODO}}、{{附加意图}}、{{分支}}、{{对象}}、{{候选包}}、{{现有计划}}。改动从下一次执行起生效。'),
  view('prompts-view', 'config', 'm', 'prompts', '提示词', [['操作', 110], ['提示词', 640]]),
  text('config-macros', 'config', 'n', null, '## 宏\n按钮做的事都写在宏里，可以打开修改，也可以换成输入输出相同的另一个。\n\n按钮用的前端宏：' + listed('front', fronts) + '\n\n同步 GitHub 和在开发机上执行的宏：' + listed('back', backs) + '\n\n点名称打开代码。后面这几个在主人点「允许」时发布，改过代码以后由主人在下面的卡片里再发布一次。'),
  ...Object.keys(backs).map((key, i) => macro(key, 'config', 'o' + letters[i])),
)

const syncing = (id, page, order, key, title, placement) => press(id, page, order, title, front('sync', { backends: { sync: key }, tables: { ops: 'ops' }, config: { what: title } }), placement)
const unsorted = { filter: { op: 'or', args: [cmp('issues', '处理', 'is_empty'), cmp('issues', '处理', 'eq', optionOf('issues', '处理', '待整理'))] } }
add('布置未规划意图',
  // 「整理 Topic」 reads everything in this page's own folder as an idea, so what the page says about itself is kept elsewhere
  text('backlog-head', 'backlog', 'a', rect(40, 24, 640, 90), '# 未规划意图\n把想法写成便签，随意摆放。在版本工作台整理 Topic 时会读这里的 Issue 和便签。[工作区配置](#config)')
    .map((op) => op.entity_id === 'backlog-head-data' ? { ...op, parent_id: 'records', order_key: 'y', name: '未规划意图说明' } : op),
  syncing('sync-issues', 'backlog', 'b', 'issues', '同步 Issue', rect(720, 40, 180, 56)),
  view('issues-view', 'backlog', 'c', 'issues', 'Issue', [['标题', 300], ['仓库', 90], ['编号', 70], ['状态', 80], ['处理', 100], ['人工补充', 200], ['地址', 220]], unsorted, rect(40, 136, 860, 420)),
)

const forVersion = (source) => ({ filter: cmp(source, '版本', 'eq', { $param: 'version' }) })
const newTask = (id, order, title, picked, config, placement) => press(id, 'bench', order, title, front('task', { blocks: { picked }, samples: { task: 's-task' }, tables: { tasks: 'tasks', ops: 'ops' }, config }), placement)
const past = (id, page, order, line) => press(id, page, order, '查看运行', front('history', { blocks: { line }, tables: { ops: 'ops' } }))
const lines = [['时间', 180], ['操作', 150], ['对象', 170], ['结果', 150], ['执行者', 150], ['附加意图', 160], ['目标', 200], ['设备', 110], ['报告', 320], ['运行', 150]]
const newestFirst = { sorts: [{ field_id: 'at', direction: 'desc' }] }
add('布置版本样板',
  text('bench-head', 'bench', 'a', rect(40, 24, 1160, 90), '## 版本工作台\n点左侧的「设计」就能移动、复制、删除和连线，点「运行」再使用按钮。新任务的入口会放在按钮下面，可以随意移动。[操作记录](#oplog)　[工作区配置](#config)'),
  card('tidy-view', 'bench', 'b', 'tidy', '整理 Topic', rect(40, 136, 420, 300)),
  view('topics-view', 'bench', 'c', 'topics', '主题', [['主题', 150], ['说明', 190], ['来源', 170], ['状态', 80], ['备注', 90]], { data_ownership: 'fresh' }, rect(500, 136, 700, 300)),
  view('bench-issues', 'bench', 'd', 'issues', 'Issue 来源', [['标题', 170], ['仓库', 70], ['编号', 60], ['处理', 80], ['地址', 220]], {}, rect(40, 460, 420, 300)),
  syncing('bench-sync-issues', 'bench', 'e', 'issues', '同步 Issue', rect(40, 780, 200, 56)),
  text('bench-ideas', 'bench', 'ea', rect(260, 780, 200, 56), '[未规划意图](#backlog)'),
  newTask('start-dev', 'f', '开始开发', 'topics-view', { kind: '开发' }, rect(500, 460, 220, 56)),
  newTask('start-test', 'g', '集成测试', 'tasks-view', { kind: '测试', name: '集成测试', goal: '在干净环境里按这个版本的改动跑一遍集成测试，产出报告。' }, rect(740, 460, 220, 56)),
  newTask('start-release', 'h', '发布测试', 'tasks-view', { kind: '测试', name: '发布测试', goal: '安装候选包，检查全新安装、升级和回滚，产出报告。' }, rect(980, 460, 220, 56)),
  view('tasks-view', 'bench', 'i', 'tasks', '任务', [['名称', 140], ['任务页', 110], ['类型', 70], ['状态', 80], ['平台', 80], ['所在设备', 90], ['分支', 180]], { ...forVersion('tasks'), ...newestFirst }, rect(40, 860, 420, 300)),
  view('pulls-view', 'bench', 'j', 'pulls', 'PR', [['标题', 210], ['状态', 90], ['仓库', 70], ['编号', 70], ['分支', 160], ['作者', 80], ['地址', 220]], forVersion('pulls'), rect(500, 860, 700, 300)),
  newTask('start-review', 'k', 'Review', 'pulls-view', { kind: 'Review', goal: '审查选中的 PR，产出报告。' }, rect(500, 1180, 220, 56)),
  syncing('sync-pulls', 'bench', 'l', 'pulls', '同步 PR', rect(1000, 1180, 200, 56)),
  text('oplog-head', 'oplog', 'a', null, '# 操作记录\n这个版本的每次操作，新的在上面。选中一条，点「查看运行」能看到当时的输入、设备、命令和输出，还在执行的能看到执行者正在做什么。[工作台](#bench)　[工作区配置](#config)'),
  view('oplog-view', 'oplog', 'b', 'ops', '操作记录', lines, { ...forVersion('ops'), ...newestFirst }),
  past('oplog-open', 'oplog', 'c', 'oplog-view'),
  text('oplog-tidy', 'oplog', 'd', null, '## 整理记录\n「整理 Topic」由 Agent 完成，每次的过程和结果在下面。'),
  card('oplog-tidy-view', 'oplog', 'e', 'tidy', '整理 Topic'),
)

const mine = (source, name) => ({ filter: cmp(source, name, 'eq', { $param: 'task' }) })
const onTask = { task: 'task-view' }
add('布置任务样板',
  view('task-view', 's-task', 'a', 'tasks', '任务信息', [['名称', 200], ['状态', 90], ['目标', 320], ['来源', 220]], { ...mine('tasks', '标识'), config: { layout: 'cards', card: { mode: 'summary', title: 'name', status: 'state', summary: 'goal' } } }),
  press('do-goal', 's-task', 'b', '调整目标', front('goal', { blocks: onTask, tables: { tasks: 'tasks', ops: 'ops' } })),
  press('do-plan', 's-task', 'c', '生成或调整计划', front('plan', { blocks: onTask, backends: { plan: 'plan' }, tables: { ops: 'ops', tasks: 'tasks' } })),
  text('todos-head', 's-task', 'ca', null, '## TODO\n点一项选中它。右键选「打开详情」（或双击标题右边的空白），要求、结果和讨论都在里面。对结果不满意时，在讨论里写清楚哪里不对，再选中这一项点「DO IT!」，执行者会带着以前的结果和讨论接着做。每做完一项提交一次。'),
  todoList('todos-view', 's-task', 'd', 'TODO', mine('todos', '任务').filter, { task: { $param: 'task' } }),
  press('do-run', 's-task', 'e', 'DO IT!', front('run', { blocks: { ...onTask, todo: 'todos-view' }, backends: { run: 'run' }, tables: { ops: 'ops', tasks: 'tasks' } })),
  press('do-state', 's-task', 'f', '设状态', front('state', { blocks: onTask, tables: { tasks: 'tasks', ops: 'ops' } })),
  text('branch-head', 's-task', 'fa', null, '## 分支\n这个任务的改动都在它自己的分支上，每做完一项 TODO 有一次提交。「提交数」是它比基线多出的提交。推送以后，「在 GitHub 上对比」的地址能看到全部改动，也能从那里建 PR。'),
  view('branch-view', 's-task', 'fb', 'tasks', '分支', [['分支', 230], ['基线', 110], ['提交数', 80], ['推送', 190], ['当前提交', 130], ['在 GitHub 上对比', 420]], mine('tasks', '标识')),
  press('do-push', 's-task', 'fc', '推送分支', front('push', { blocks: onTask, backends: { push: 'push' }, tables: { ops: 'ops' } })),
  press('do-setup', 's-task', 'g', '准备开发环境', front('setup', { blocks: onTask, backends: { setup: 'setup' }, tables: { ops: 'ops' } })),
  view('env-view', 's-task', 'h', 'tasks', '开发环境', [['环境', 130], ['平台', 80], ['所在设备', 110], ['目录', 260], ['提交', 130], ['候选包', 150], ['包摘要', 130], ['来源', 240], ['Agent 说明', 300], ['英文名', 120], ['机器编号', 160], ['执行者', 90], ['模型', 110], ['推理强度', 90], ['执行命令', 520]], mine('tasks', '标识')),
  view('ops-view', 's-task', 'i', 'ops', '执行记录', lines, { ...mine('ops', '任务'), ...newestFirst }),
  past('ops-open', 's-task', 'j', 'ops-view'),
  text('task-notes', 's-task', 'k', null, '## 笔记\n这里的内容每个任务各有一份。想让以后的任务多一份清单或图表，就加到「任务样板」里。'),
  view('task-version', 's-task', 'l', 'versions', '所属版本', [['名称', 160], ['工作台', 180], ['目标分支', 140]], { filter: cmp('versions', '标识', 'eq', { $param: 'version' }) }),
)

export const workspace = { assets, commands, commits }
