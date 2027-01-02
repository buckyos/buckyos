/* The macros of the console: `front/` runs in the page of the person who presses a button and makes pages, writes rows and
 * asks (its source exports the contract), `back/` runs as the Agent of the workspace, on the Agent's machines, `tidy` is a request the Agent carries
 * out itself. Each can be replaced by another one that takes and writes the same. */

import { Buffer } from 'node:buffer'
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { fieldsOf } from './schema.mjs'

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8')
const sha = (text) => createHash('sha256').update(text).digest('hex')
const canonical = (v) => Array.isArray(v) ? v.map(canonical) : v && typeof v === 'object' ? Object.fromEntries(Object.keys(v).sort().map((k) => [k, canonical(v[k])])) : v
export const assets = []

/** The project tool, as the file of the workspace its Agent installs it from. */
const TOOL = '__console_tool__'
assets.push({ placeholder: TOOL, key: 'tool', base64: Buffer.from(read('./device/workspace.py')).toString('base64') })
export const toolOp = (parent_id, order_key) => ({
  op: 'entity.create', entity_id: 'project-tool', type_id: 'buckyos.asset-ref', parent_id, order_key, name: 'aiws-workspace.py', payload: { object_id: TOOL, file_name: 'aiws-workspace.py' },
})

/** The custom commands of the console. The owner of a new workspace reads them with the macros that use them, and allows them. */
export const commands = [{ name: 'gh', line: 'gh' }, { name: 'workspace', line: 'aiws-workspace' }]

const task = ['标识', '名称', '类型', '状态', '目标', '来源', '平台', '对象仓库', 'PR', '提交', '候选包', '包摘要', '英文名', '分支', '所在设备', '机器编号', '目录', '当前提交', '环境', '仓库清单', '版本', '在 GitHub 上对比']
const ops = ['运行', '操作', '对象', '结果', '目标', '附加意图', '报告', '设备', '任务', '版本', '执行者']
const runtime = { type: 'runtime', title: '机器', from: 'task.机器编号' }
const agent = { type: 'enum', title: '执行者', values: ['codex', 'claude'], default: 'codex' }
const hint = { type: 'text', title: '附加意图', optional: true, max: 4000 }
const model = { type: 'line', title: '模型', optional: true }
export const EFFORTS = ['默认', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max']
const effort = { type: 'enum', title: '推理强度', values: EFFORTS, default: '默认' }
const branch = ['提交数', '推送']
const theTask = { type: 'record', input: 'tasks', title: '任务', show: ['名称', '类型', '平台', '所在设备', '目录', '分支', '对象仓库', 'PR', '提交', '候选包'] }
const repos = ['名称', '目标分支', '主仓', '布局', '目录']
const files = ['清单名', '仓库', '放到', '必需']
const pulls = ['仓库', '编号', '提交']
const issues = ['仓库', '编号', '标题', '地址', '状态', '正文']

const back = {
  issues: {
    title: '同步 Issue', about: '读取勾选了「同步 Issue」的仓库，首次收录打开的 Issue，之后增量更新。只读 GitHub，保留人工补充和处理结果。',
    commands: ['gh'], confirm: false,
    inputs: { repos: ['名称', '地址', '同步 Issue', '已同步到', '续读位置'], issues: ['标识', '标题', '状态', '正文'] },
    results: { issues: ['标识', '标题', '地址', '仓库', '编号', '状态', '正文', '作者', '更新时间'], repos: ['同步结果', '同步时间', '已同步到', '续读位置'] }, log: true,
  },
  pulls: {
    title: '同步 PR', about: '读取勾选了「同步 PR」的仓库。PR 按仓库和分支归到对应任务的版本。新的 PR 找不到任务时，归到按下按钮的那个版本，没有指定时归到默认版本。只读 GitHub。',
    commands: ['gh'], confirm: false, params: { version: { type: 'text', title: '版本', optional: true, max: 256 } },
    inputs: { repos: ['名称', '地址', '同步 PR'], versions: ['标识', '默认', '隐藏'], tasks: ['仓库清单', '版本'], pulls: ['标识', '标题', '状态', '仓库', '编号', '提交', '版本'] },
    results: { pulls: ['标识', '标题', '状态', '仓库', '编号', '分支', '目标分支', '作者', '地址', '提交', '版本', '更新时间'] }, log: true,
  },
  setup: {
    title: '准备开发环境', about: '在选定的机器上为任务建立目录。开发任务从版本的目标分支建立开发分支，审查和测试直接检出要检查的提交。按清单放好私有文件，核对候选包，再按机器的配置装好依赖。再次运行沿用原目录，不覆盖已有内容。',
    commands: ['workspace'], confirm: true, exclusive: 'task', params: { task: theTask, runtime: { ...runtime, editable: true } },
    inputs: { tasks: task, versions: ['标识', '目标分支'], repos: [...repos, '地址'], files },
    results: { tasks: ['所在设备', '机器编号', '目录', '分支', '当前提交', '包摘要', '环境', 'Agent 说明', '仓库清单', '基线', '在 GitHub 上对比', '执行命令', ...branch] }, log: true,
  },
  plan: {
    title: '生成或调整计划', about: '让执行者只读查看任务目录，按目标、来源里的 Issue 和附加意图拆出或调整 TODO。不删除已有的 TODO，已完成的保持原样。',
    commands: ['workspace'], confirm: true, exclusive: 'task', params: { task: theTask, hint, agent, model, effort, runtime },
    inputs: { tasks: task, files, pulls, issues, prompts: ['操作', '提示词'], todos: ['标识', '任务', '任务项', '要求', '状态'] },
    results: { todos: ['标识', '任务', '任务项', '要求', '状态', '顺序'] }, log: true,
  },
  run: {
    title: '执行任务', about: '在任务目录里启动执行者，一并给它来源里的 Issue 内容，以及这条 TODO 以前的结果和讨论。「修改代码」会留下改动和提交，不推送。「只产出报告」用于审查和测试，代码有变化时报错。执行前核对目录里的提交和候选包，报告写明实际检查的对象和启动执行者的命令。',
    commands: ['workspace'], confirm: true, exclusive: 'task',
    params: { task: theTask, todo: { type: 'record', input: 'todos', title: 'TODO', optional: true, show: ['任务项', '要求', '状态'] }, mode: { type: 'enum', title: '方式', values: ['修改代码', '只产出报告'] }, hint, discussion: { type: 'text', title: '讨论', optional: true, max: 20000 }, agent, model, effort, runtime },
    inputs: { tasks: task, files, pulls, issues, prompts: ['操作', '提示词'], todos: ['标识', '任务', '任务项', '要求', '状态', '结果'], ops: ['运行', 'TODO', '时间', '结果', '报告', '附加意图', '执行者'] },
    results: { todos: ['状态', '结果'], tasks: ['状态', '当前提交', ...branch] }, log: true,
  },
  push: {
    title: '推送分支', about: '把任务的开发分支推送到机器上仓库的 origin，之后就能在 GitHub 上看改动、建 PR。只推送这个任务自己的分支，不建 PR，不合并，不改别的分支。',
    commands: ['workspace'], confirm: true, exclusive: 'task', params: { task: theTask, runtime },
    inputs: { tasks: task, files, pulls },
    results: { tasks: branch }, log: true,
  },
}
export const backs = Object.fromEntries(Object.entries(back).map(([key, { title }]) => [key, title]))

export const fronts = {
  repo: '添加仓库', version: '新建版本', default: '设为默认版本', task: '创建任务',
  goal: '调整目标', plan: '生成或调整计划', setup: '准备开发环境', run: 'DO IT!', push: '推送分支', state: '设状态',
  sync: '同步', hide: '收起或恢复版本', history: '查看运行', machine: '准备机器',
}

const program = (key, source, manifest, api_version, produces) => {
  const digest = sha(JSON.stringify(canonical({ source: sha(source), manifest })))
  const placeholder = '__console_src_' + digest + '__'
  assets.push({ placeholder, key, base64: Buffer.from(source).toString('base64') })
  return { language: 'js', api_version, source: placeholder, digest, manifest, produces, size: Buffer.byteLength(source) }
}
const wish = (entity_id, order_key, title, about, more) => ({
  op: 'entity.create', entity_id, type_id: 'buckyos.wish', parent_id: 'macros', order_key, name: title,
  payload: {
    title, prompt: about, executor: 'xllm', output_mode: 'overwrite',
    analysis: { schema_version: 'wish.analysis.v3', status: 'ready', prompt: about, context_prompt: about, summary: about, output_contract: { results: [], dynamic: true }, checks: [], blockers: [], warnings: [] },
    ...more,
  },
})
const input = (name, entity_id) => ({ name, entity_id, selector: { kind: 'entity' }, version: { mode: 'follow' } })

export function backOp(key, order) {
  const spec = back[key]
  const inputs = { ...(spec.log ? { ops: ['运行'] } : {}), ...spec.inputs }
  const results = { ...spec.results, ...(spec.log ? { ops } : {}) }
  const declaration = { inputs, commands: spec.commands, confirm: spec.confirm, ...(spec.params ? { params: spec.params } : {}), ...(spec.exclusive ? { exclusive: spec.exclusive } : {}) }
  const source = [
    'const DECLARATION = ' + JSON.stringify(declaration, null, 2),
    'export default async function main(aiws) {\n  aiws.declare(DECLARATION)\n  await run(aiws)\n}',
    read('./back/' + key + '.js'), read('./back/lib.js'),
  ].join('\n\n')
  const manifest = canonical({
    ...declaration,
    inputs: Object.fromEntries(Object.entries(inputs).map(([name, fields]) => [name, { entity_id: name, type_id: 'buckyos.table-source', fields: fieldsOf(name, fields) }])),
    results: Object.fromEntries(Object.entries(results).map(([name, fields]) => [name, { type: 'table_rows', input: name, fields: fieldsOf(name, fields) }])),
  })
  const names = Object.keys(manifest.results)
  const op = wish('back-' + key, order, spec.title, spec.about, {
    inputs: Object.keys(inputs).map((name) => input(name, name)), output: { container_id: 'macros', surface_id: 'config', name: spec.title }, program: program(key, source, manifest, 6, names),
  })
  op.payload.analysis.output_contract = { results: names.map((name) => ({ name, type: 'table_rows', target: name })), placement: 'below_wish' }
  return op
}

export async function frontOp(key, order) {
  const { contract } = await import(new URL('./front/' + key + '.js', import.meta.url).href)
  return wish('front-' + key, order, fronts[key], fronts[key], { inputs: [], program: program('front-' + key, read('./front/' + key + '.js') + '\n' + read('./front/lib.js'), canonical({ inputs: {}, results: {}, ui: contract }), 5, []) })
}

/** The request each workbench has a copy of, with its version's own topics. */
export function tidyOp(parent_id, order_key) {
  const manifest = { inputs: { topics: { entity_id: 'topics', type_id: 'buckyos.table-source', fields: fieldsOf('topics', ['主题', '说明', '来源', '状态']) } }, results: { topics: { type: 'table_rows', input: 'topics', fields: fieldsOf('topics', ['主题', '说明', '来源', '状态']), key: ['主题'] } } }
  return {
    op: 'entity.create', entity_id: 'tidy', type_id: 'buckyos.wish', parent_id, order_key, name: '整理 Topic',
    payload: {
      title: '整理 Topic', executor: 'xllm', output_mode: 'overwrite', output: { container_id: parent_id, surface_id: 'bench', name: '整理 Topic' },
      prompt: '把 Issue 表里「待整理」的条目和未规划意图里的便签，按用户目标归纳成主题。同一目标只留一个主题，已有的主题沿用原来的名称。「来源」逐条写清 Issue 的仓库、编号和地址，或便签的原话。已有主题的来源只增加不删除。拿不准归属的写在「说明」里。',
      inputs: [input('issues', 'issues'), input('notes', 'backlog-content'), input('topics', 'topics')],
      program: { language: 'agent', api_version: 3, manifest, digest: sha(JSON.stringify(canonical({ source: sha(''), manifest }))), produces: ['topics'] },
    },
  }
}
