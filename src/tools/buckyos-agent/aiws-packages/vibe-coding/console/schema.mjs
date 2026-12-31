/* The tables of the console. Tasks, their TODO and the record of operations are shared by every version: a page shows its
 * own by the `标识` (a key that stays when a name changes) its page parameters carry. A version's topics are its page's own.
 * A task keeps what it would like to run on (`平台`, `首选 Runtime`) apart from the device its directory is on (`所在设备`),
 * and what it is about (`对象仓库`, `PR`, `提交`, `候选包`) apart from its goal, which anybody may reword. */

const field = (field_id, name, type = 'text', more = {}) => ({ field_id, name, type, nullable: true, ...more })
const choice = (field_id, name, options, fallback) => field(field_id, name, 'select', {
  options: Object.entries(options).map(([option_id, label]) => ({ option_id, label })),
  ...(fallback ? { default: fallback } : {}),
})
const page = (field_id, name) => field(field_id, name, 'object_ref', { ref_purpose: 'canvas' })
const key = field('key', '标识')

export const KINDS = { dev: '开发', review: 'Review', test: '测试', other: '其他' }
const SYSTEMS = { linux: 'Linux', macos: 'macOS', windows: 'Windows' }

export const tables = {
  versions: { title: '版本', fields: [
    { ...field('name', '名称'), required: true, nullable: false }, page('page', '工作台'),
    choice('state', '状态', { active: '进行中', done: '已完成' }, 'active'), field('hidden', '隐藏', 'boolean'),
    field('current', '默认', 'boolean'), field('base', '目标分支'), field('note', '说明'), field('at', '创建时间', 'datetime'), key,
  ] },
  repos: { title: '仓库', fields: [
    { ...field('name', '名称'), required: true, nullable: false }, field('url', '地址'), field('base', '目标分支'), field('main', '主仓', 'boolean'),
    field('issues', '同步 Issue', 'boolean'), field('pulls', '同步 PR', 'boolean'),
    choice('place', '布局', { sibling: '同级目录', submodule: '子模块', none: '不参与开发' }, 'sibling'), field('path', '目录'),
    field('result', '同步结果'), field('at', '同步时间', 'datetime'), field('since', '已同步到'), field('resume', '续读位置'),
  ] },
  runtimes: { title: 'Runtime', fields: [
    field('name', '名称'), choice('os', '系统', SYSTEMS), field('alias', '资源别名'), field('note', '说明'),
  ] },
  files: { title: '私有文件', fields: [
    field('name', '清单名'), field('repo', '仓库'), field('path', '放到'), field('required', '必需', 'boolean'), field('note', '说明'),
  ] },
  prompts: { title: '提示词', fields: [field('name', '操作'), field('text', '提示词')] },
  issues: { title: 'Issue', fields: [
    field('title', '标题'), field('url', '地址'), field('repo', '仓库'), field('number', '编号', 'number'), field('state', '状态'),
    choice('handled', '处理', { open: '待整理', taken: '已归入主题', dropped: '不处理' }, 'open'), field('note', '人工补充'),
    field('body', '正文'), field('author', '作者'), field('updated', '更新时间', 'datetime'), key,
  ] },
  pulls: { title: 'PR', fields: [
    field('title', '标题'), field('state', '状态'), field('repo', '仓库'), field('number', '编号', 'number'), field('branch', '分支'), field('base', '目标分支'),
    field('author', '作者'), field('url', '地址'), field('head', '提交'), field('version', '版本'), field('updated', '更新时间', 'datetime'), key,
  ] },
  tasks: { title: '任务', fields: [
    { ...field('name', '名称'), required: true, nullable: false }, page('page', '任务页'), choice('kind', '类型', KINDS, 'dev'),
    choice('state', '状态', { new: '未开始', doing: '进行中', check: '待确认', done: '已完成', off: '已取消' }, 'new'),
    field('goal', '目标'), field('from', '来源'),
    choice('os', '平台', { any: '不限', ...SYSTEMS }, 'any'), field('runtime', '首选 Runtime', 'object_ref', { ref_purpose: 'record', ref_table: 'runtimes' }),
    field('repo', '对象仓库'), field('pull', 'PR', 'number'), field('commit', '提交'), field('package', '候选包'), field('digest', '包摘要'),
    field('slug', '英文名'), field('branch', '分支'), field('device', '所在设备'), field('dir', '目录'), field('head', '当前提交'),
    field('env', '环境'), field('guide', 'Agent 说明'), field('repos', '仓库清单', 'json'), field('version', '版本'), field('at', '创建时间', 'datetime'), key,
  ] },
  todos: { title: 'TODO', schema: 'buckyos.todo@1', fields: [
    { field_id: 'title', name: '任务项', type: 'text', required: true },
    { field_id: 'status', name: '状态', type: 'select', required: true, default: 'todo', options: [{ option_id: 'todo', label: '待办' }, { option_id: 'doing', label: '进行中' }, { option_id: 'done', label: '已完成' }] },
    { field_id: 'due', name: '截止日期', type: 'date', nullable: true }, { field_id: 'order', name: '顺序', type: 'text', nullable: true },
    { field_id: 'done_at', name: '完成时间', type: 'datetime', nullable: true }, { field_id: 'ext', name: '扩展', type: 'json', nullable: true },
    field('detail', '说明'), field('result', '结果'), field('task', '任务'), key,
  ] },
  ops: { title: '操作记录', fields: [
    field('kind', '操作'), field('subject', '对象'), field('result', '结果'), field('goal', '目标'), field('hint', '附加意图'), field('report', '报告'),
    field('device', '设备'), field('at', '时间', 'datetime'), field('run', '运行'), field('task', '任务'), field('version', '版本'),
  ] },
  topics: { title: '主题', fields: [
    field('name', '主题'), field('detail', '说明'), field('from', '来源'),
    choice('state', '状态', { open: '待开发', doing: '进行中', done: '已完成' }, 'open'), field('note', '备注'),
  ] },
}

export const fieldsOf = (name, names) => names.map((label) => {
  const found = tables[name].fields.find((f) => f.name === label)
  if (!found) throw Error(`${name} has no field ${label}`)
  return { field_id: found.field_id, name: found.name, type: found.type }
})
