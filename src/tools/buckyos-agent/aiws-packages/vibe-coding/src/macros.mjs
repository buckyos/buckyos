import { Buffer } from 'node:buffer'
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { fieldsOf, sourceId, stepTemplate, tables } from './schema.mjs'
import { commands } from './actions.mjs'

export const assets = []

const sha = (s) => createHash('sha256').update(s).digest('hex')
export const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8')
export const shared = read('./workflow.mjs').replaceAll(/^export /gm, '')
const library = read('./macros/lib.js')
const tools = read('./macros/tool.js')
const canonical = (value) =>
  Array.isArray(value)
    ? value.map(canonical)
    : value && typeof value === 'object'
      ? Object.fromEntries(
          Object.keys(value)
            .sort()
            .map((key) => [key, canonical(value[key])]),
        )
      : value

const config = {
  repos: ['仓库', 'GitHub URL', '目标分支', '主 Issue', '样例'],
  policy: ['工作区', '自动同步 Issue', '草稿 PR', '版本'],
}
const item = ['标题', '编号', '类型', '阶段', '仓库', '来源', '文档', 'PR 号', '仓库 ID', '标识', '关闭', '样例']
const plan = ['任务', '状态', '顺序', '需求', '仓库', '分支', '开发环境', '命令提示词', '验证方法', '基线', '提交', '执行状态', '设备', '未提交', '待决问题']
const taskFields = [...plan, '任务英文名', '仓库清单', '项目基线', '任务目录']
const taskConfig = { ...config, policy: [...config.policy, '工作树脚本', '产品主仓', '版本ID', '项目预览', '版本目录', '版本记录', '目录摘要'] }
const reviewConfig = { ...taskConfig, pulls: ['仓库', 'PR 地址'] }
const taskNames = read('./task.mjs').replaceAll(/^export /gm, '') + '\n'
const projectLib = read('./macros/project-lib.js') + '\n'
const tasks = projectLib + taskNames + read('./macros/worktree.js') + '\n'
const logs = ['运行', '操作', '对象', '结果', '报告', '设备', '执行器', '提示词', '提示词版本', '宏版本', '关联', '时间']
const candidate = ['标识', '标题', '类型', '来源', '正文', '验收条件', '待决问题', '差异', '需求', '原文摘要', '运行', '时间']
const pullItem = ['标识', '编号', '标题', '类型', '阶段', '仓库', '仓库 ID', '分支', '目标分支', '提交', '检查', '作者', '来源', 'PR 号', '关闭', '更新时间']
const delivery = ['需求标题', '验收', '交付状态', '验收时间', '主仓库', '草稿 PR', '交付清单', '正文', '验证记录', '版本摘要', '主 Issue', '需求', '交付标识']
const release = ['版本', '平台', '仓库', 'Actions 运行', '产物', '结论', '提交', '校验', 'CI', '签名', '依赖', '安装', '升级', '回归', '环境', '样例']

const tool = { type: 'enum', editable: true, title: '执行器', values: ['codex', 'claude'], default: 'codex' }
const prompt = (title = '提示词') => ({ type: 'text', title, editable: true, max: 60000 })
const need = { type: 'record', input: 'items', title: '需求', show: ['编号', '标题', '阶段'] }

const project = { type: 'record', input: 'policy', title: '版本目录', optional: true, show: ['产品主仓', '版本ID', '目录摘要'] }
const todo = { type: 'record', input: 'plan', title: 'TODO', show: ['任务', '任务英文名', '仓库', '分支', '开发环境', '基线', '提交', '执行状态', '任务目录'] }
export const macros = {
  project: {
    title: '准备项目版本',
    about: '使用开发机上获准的本地仓库，核对入口提交和授权后准备只读目录。同步成功后才替换上一组基线。',
    params: { mode: { type: 'enum', title: '操作', values: ['preview', 'approve', 'sync'] }, entry: { type: 'text', title: '核准的产品主仓提交', optional: true, max: 64 } },
    confirm: true,
    commands: commands.project,
    inputs: taskConfig,
    results: { policy: ['项目预览', '版本目录', '目录摘要', '版本记录'] },
    before: projectLib,
  },
  lifecycle: {
    title: '管理任务目录',
    about: '在原设备检查目录、交接干净工作树或注销已完成的工作树。保留共用对象库。',
    params: { todo, mode: { type: 'enum', title: '操作', values: ['inspect', 'handoff', 'reclaim'] } },
    confirm: true,
    exclusive: 'todo',
    commands: commands.lifecycle,
    inputs: { ...taskConfig, plan: taskFields },
    results: { plan: ['项目基线', '任务目录'] },
    before: projectLib,
  },
  config: {
    title: '检查配置',
    about: '检查仓库地址、目标分支和主 Issue 仓库的填写，不访问网络。',
    inputs: taskConfig,
  },
  'gh-status': {
    title: '检查 OOD1 GitHub CLI',
    about: '只读检查 GitHub 账号状态、仓库权限和目标分支。',
    commands: commands.status,
    inputs: { ...config, checks: ['仓库'] },
    results: { checks: tables.checks.fields.map((f) => f.name) },
  },
  sync: {
    title: '同步 Issue',
    about: '首次按页读取获准仓库中未关闭的 Issue，之后增量同步状态。可以定时运行。',
    commands: commands.sync,
    inputs: { ...config, sync: ['仓库 ID', '仓库', '已同步到', '续读位置', '问题', '时间'], inbox: ['仓库 ID', '编号', '标题', 'Issue 地址', '仓库', '正文', 'GitHub 状态', '作者'] },
    results: { inbox: ['仓库 ID', '编号', '标题', 'Issue 地址', '仓库', '正文', 'GitHub 状态', '作者', '更新时间'], sync: ['仓库 ID', '仓库', '已同步到', '续读位置', '上次结果', '问题', '时间'] },
    log: false,
  },
  'scan-pr': {
    title: '扫描 PR',
    about: '读取获准仓库中打开的 PR，更新待 Review 的卡片。可以定时运行。',
    commands: commands.scan,
    inputs: { ...reviewConfig, items: [...item, '分支', '目标分支', '提交', '检查', '作者', '已审提交'] },
    results: { items: pullItem },
    log: false,
  },
  draft: {
    title: '整理意图',
    about: '把未跟踪的便签和 Issue 整理成候选需求，由人决定接受、合并或退回。',
    commands: commands.read,
    before: projectLib,
    params: { project, tool, prompt: prompt(), picked: { type: 'text', title: '只整理这些来源', optional: true, editable: true, max: 8000 } },
    confirm: true,
    inputs: { ...taskConfig, ideas: 'main-content', items: item, inbox: ['标题', '正文', '仓库', '编号', '处理', '人工补充', 'GitHub 状态', '样例'], candidates: ['来源', '决定', '标识'] },
    results: { candidates: candidate },
  },
  plan: {
    title: '更新需求',
    about: '按补充意图修订需求文档，修订稿由人确认后才合入。',
    commands: commands.read,
    before: projectLib,
    params: { project, need, tool, hint: { type: 'text', title: '补充意图', optional: true, editable: true, max: 12000 }, prompt: prompt() },
    confirm: true,
    exclusive: 'need',
    inputs: { ...taskConfig, items: item, docs: 'req-docs', candidates: ['标识'] },
    results: { candidates: candidate },
  },
  develop: {
    title: '拆分开发计划',
    about: '在主仓库的只读工作树里分析需求和同级仓库。每个任务使用独立的英文名和分支。',
    commands: commands.split,
    params: { project, need, tool, prompt: prompt() },
    confirm: true,
    exclusive: 'need',
    inputs: { ...taskConfig, items: item, docs: 'req-docs', plan: taskFields, templates: ['操作', '提示词'] },
    results: { plan: ['需求', '任务', '任务英文名', '仓库', '分支', '开发环境', '验证方法', '命令提示词', '顺序', '状态', '执行状态', '仓库清单', '项目基线', '任务目录'] },
    before: tasks + 'const STEP = ' + JSON.stringify(stepTemplate) + '\n',
  },
  start: {
    title: '批准开发计划',
    about: '核对主仓入口和每个任务的仓库范围，冻结基线、启动目录和开发分支。不推送到 GitHub。',
    commands: commands.start,
    params: { project, need, keep: { type: 'enum', title: '沿用分析时的原基线', optional: true, values: ['original'] } },
    confirm: true,
    exclusive: 'need',
    inputs: { ...taskConfig, items: item, plan: taskFields },
    before: tasks,
    results: { plan: ['基线', '提交', '执行状态', '任务英文名', '仓库清单', '项目基线', '任务目录'], items: ['阶段'] },
  },
  step: {
    title: '执行下一项',
    about: '在选定的开发机上执行一条 TODO，提交保留在该设备。完成后由人确认。',
    commands: commands.step,
    params: {
      todo,
      os: { type: 'enum', values: ['linux', 'macos', 'windows'], title: '开发环境', default: 'linux' },
      tool,
      prompt: { ...prompt('命令提示词，仅本次生效'), from: 'todo.命令提示词' },
      hint: { type: 'text', title: '补充指示', optional: true, editable: true, max: 12000 },
    },
    confirm: true,
    exclusive: 'todo',
    inputs: { ...taskConfig, items: item, plan: taskFields },
    before: tasks,
    results: { plan: ['状态', '设备', '执行器', '运行', '摘要', '待决问题', '未提交', '执行状态', '验证', '提交', '仓库清单', '项目基线', '任务目录'] },
  },
  verify: {
    title: '运行 DV',
    about: '在已隔离的开发设备上组合本地提交，运行各仓库自带的验证。',
    commands: commands.verify,
    params: { need },
    confirm: true,
    exclusive: 'need',
    inputs: { ...config, items: item, docs: 'req-docs', plan: taskFields, verify: ['运行'] },
    results: { verify: tables.verify.fields.map((f) => f.name), items: ['阶段'] },
  },
  pr: {
    title: '创建主 Issue 和 PR',
    about: '按验收清单推送分支，创建一个主 Issue 和每个分支的 PR。再次运行只补缺少的部分。',
    commands: commands.deliver,
    params: { delivery: { type: 'record', input: 'deliveries', title: '验收记录', show: ['需求标题', '主仓库', '草稿 PR', '交付清单', '验证记录', '正文'] } },
    confirm: true,
    exclusive: 'delivery',
    inputs: { ...config, items: item, docs: 'req-docs', plan: taskFields, verify: ['需求', '结论', '最终组合', '版本', '版本摘要', '运行', '时间', '环境'], deliveries: delivery, pulls: ['交付标识', '仓库', '分支', 'PR 地址', '编号'] },
    results: { deliveries: ['交付状态', '主 Issue', '问题'], pulls: tables.pulls.fields.map((f) => f.name), items: ['阶段'] },
  },
  audit: {
    title: '执行 Review',
    about: '核对 PR 的最新提交，在开发机直接拉取该 PR 并只读审查。不写 GitHub。',
    commands: commands.audit,
    params: { pull: { type: 'record', input: 'items', title: 'PR', show: ['编号', '标题', '提交', '检查'] }, tool, prompt: prompt() },
    confirm: true,
    exclusive: 'pull',
    inputs: { ...reviewConfig, items: [...item, '提交', '检查'], reviews: ['PR', '轮次'] },
    results: { reviews: tables.reviews.fields.map((f) => f.name).filter((name) => name !== '已发送'), items: ['阶段', '提交', '已审提交', '检查'] },
  },
  return: {
    title: '发送审查意见',
    about: '把确认过的意见发到 GitHub 的 PR。不会合并。',
    commands: commands.back,
    params: {
      review: { type: 'record', input: 'reviews', title: '审查记录', show: ['编号', '轮次', '结论', '提交'] },
      kind: { type: 'enum', title: '方式', values: ['comment', 'request'], default: 'comment', editable: true },
      body: { type: 'text', title: '发送的内容', from: 'review.报告', editable: true, max: 20000 },
    },
    confirm: true,
    exclusive: 'review',
    inputs: { ...reviewConfig, items: item, reviews: ['编号', '轮次', '结论', '提交', '报告', 'PR'] },
    results: { reviews: ['已发送'] },
  },
  test: {
    title: '运行发布测试',
    about: '核验 CI 产物的版本、校验和与签名，显式复制单个文件到测试机，再检查依赖、安装、升级和回归。',
    commands: commands.test,
    params: {
      release: { type: 'record', input: 'releases', title: '候选构建', show: ['版本', '平台', '仓库', 'Actions 运行', '产物'] },
      os: { type: 'enum', values: ['linux', 'macos', 'windows'], title: '平台', default: 'linux' },
    },
    confirm: true,
    exclusive: 'release',
    inputs: { ...config, releases: release },
    results: { releases: ['CI', '提交', '校验', '签名', '依赖', '安装', '升级', '回归', '问题', '环境', '时间', '结论'] },
  },
  pack: {
    title: '生成交付清单',
    about: '汇总这个版本的产物、测试、主 Issue 和 PR，列出还缺什么。不部署。',
    inputs: { ...config, releases: release, deliveries: delivery, pulls: ['交付标识', 'PR 地址'], items: item },
  },
}

export function macroOps(key, parent_id, order_key) {
  const spec = macros[key]
  const id = 'macro-' + key
  const folder = (name) => typeof spec.inputs[name] === 'string'
  const inputs = { ...spec.inputs, ...(spec.log === false ? {} : { log: ['运行'] }) }
  const written = { ...spec.results, ...(spec.log === false ? {} : { log: logs }) }
  const names = Object.keys(inputs)
  for (const name of Object.keys(written)) if (!names.includes(name)) throw Error(id + ' writes ' + name + ' without declaring it as an input')
  const entity = (name) => (folder(name) ? spec.inputs[name] : sourceId(name))
  const declaration = {
    inputs: Object.fromEntries(names.map((name) => [name, folder(name) ? [] : inputs[name]])),
    commands: spec.commands ?? [],
    ...(spec.params ? { params: spec.params } : {}),
    ...(spec.confirm ? { confirm: true } : {}),
    ...(spec.exclusive ? { exclusive: spec.exclusive } : {}),
  }
  const source = [
    'const TITLE = ' + JSON.stringify(spec.title),
    'const DECLARATION = ' + JSON.stringify(declaration, null, 2),
    'export default async function main(aiws) {\n  aiws.declare(DECLARATION)\n  await run(aiws)\n}',
    (spec.before ?? '') + read('./macros/' + key + '.js'),
    ...(spec.commands?.some((c) => c.id === 'external.run') ? [tools] : []),
    library,
    shared,
  ].join('\n\n')
  const manifest = canonical({
    ...declaration,
    inputs: Object.fromEntries(
      names.map((name) => [
        name,
        folder(name)
          ? { entity_id: entity(name), type_id: 'buckyos.container' }
          : { entity_id: entity(name), type_id: 'buckyos.table-source', fields: fieldsOf(name, inputs[name]) },
      ]),
    ),
    results: Object.fromEntries(Object.entries(written).map(([name, fields]) => [name, { type: 'table_rows', input: name, fields: fieldsOf(name, fields) }])),
  })
  const digest = sha(JSON.stringify({ manifest, source: sha(source) }))
  const placeholder = '__macro_src_' + digest + '__'
  if (!assets.some((a) => a.placeholder === placeholder)) assets.push({ placeholder, key, base64: Buffer.from(source).toString('base64') })
  return {
    op: 'entity.create',
    entity_id: id,
    type_id: 'buckyos.wish',
    parent_id,
    order_key,
    name: spec.title,
    payload: {
      title: spec.title,
      prompt: spec.about,
      executor: 'xllm',
      inputs: names.map((name) => ({ name, entity_id: entity(name), selector: { kind: 'entity' }, version: { mode: 'follow' } })),
      output_mode: 'overwrite',
      output: { container_id: parent_id, surface_id: parent_id.replace(/-content$/, ''), name: spec.title },
      analysis: {
        schema_version: 'wish.analysis.v3',
        status: 'ready',
        prompt: spec.about,
        context_prompt: spec.about,
        summary: spec.about,
        output_contract: { results: Object.keys(written).map((name) => ({ name, type: 'table_rows', target: name })), placement: 'below_wish' },
        checks: [],
        blockers: [],
        warnings: [],
      },
      program: {
        language: 'js',
        api_version: 4,
        source: placeholder,
        digest,
        manifest,
        produces: Object.keys(written),
        size: Buffer.byteLength(source),
      },
    },
  }
}
