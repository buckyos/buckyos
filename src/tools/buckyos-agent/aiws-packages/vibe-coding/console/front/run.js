const fields = [
  { name: 'goal', type: 'text', title: '目标', readonly: true, optional: true },
  { name: 'hint', type: 'text', title: '附加意图', optional: true, max: 4000, placeholder: '例如：只改登录页' },
  { name: 'mode', type: 'enum', title: '方式', values: ['修改代码', '只产出报告'] },
  { name: 'agent', type: 'enum', title: '执行者', values: ['codex', 'claude'] },
  { name: 'model', type: 'line', title: '模型', optional: true, placeholder: '不填时用执行者自己的默认模型', description: '填执行者认识的模型名，例如 Claude Code 的 opus、sonnet。' },
  { name: 'effort', type: 'enum', title: '推理强度', values: ['默认', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max'], description: '选「默认」时不指定。Claude Code 用 low 到 max，Codex 用 minimal 到 xhigh。' },
  { name: 'command', type: 'text', title: '执行命令', readonly: true, optional: true, description: '这台机器启动执行者的命令，<模型> 和 <推理强度> 换成上面选的，不选就没有这两段。要改它，改机器上的 .aiws-workspace.json。' },
]
export const contract = {
  blocks: {
    task: { kind: 'record', title: '任务信息', shown: true }, todo: { kind: 'record', title: 'TODO', description: '执行选中的一项，不选时按整个目标执行。', optional: true },
  },
  dialogs: {
    ask: { title: 'DO IT!', submit: '下一步', description: '执行者会拿到这一项的要求、以前的结果和讨论。做过的一项可以再做一次：先在它的讨论里写清楚哪里不对。', fields: [
      { name: 'todo', type: 'text', title: 'TODO', readonly: true }, { name: 'detail', type: 'text', title: '要求', readonly: true, optional: true },
      { name: 'result', type: 'text', title: '上次的结果', readonly: true, optional: true }, { name: 'discussion', type: 'text', title: '讨论', readonly: true, optional: true }, ...fields,
    ] },
    whole: { title: '按整个目标执行？', submit: '按整个目标执行', description: '没有选中 TODO。只想做其中一项时，请取消，在列表里选中它再点。', fields },
  },
  backends: { run: { title: '执行' } },
  tables: { ops: { title: '操作记录表' }, tasks: { title: '任务表' } },
  config: {
    agent: { type: 'enum', title: '默认执行者', values: ['codex', 'claude'], default: 'codex' },
    model: { type: 'line', title: '默认模型' },
    effort: { type: 'enum', title: '默认推理强度', values: ['默认', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max'], default: '默认' },
  },
}

export default async function main(ui) {
  const task = await ui.block('task').selectedRecord()
  if (!task) return ui.notice('这一页没有对应的任务，请从版本工作台创建。')
  const f = task.fields
  if (notReady(f)) return ui.notice(notReady(f))
  const todo = await ui.block('todo').selectedRecord()
  const discussion = said(todo)
  const answer = await ui.dialog(todo ? 'ask' : 'whole', {
    ...(todo ? { todo: todo.fields.任务项, detail: todo.fields.要求 ?? '', result: todo.fields.结果 ?? '', discussion } : {}),
    goal: f.目标 ?? '', mode: f.类型 === '开发' ? '修改代码' : '只产出报告', ...whoOf(ui, f),
  })
  if (answer.cancelled) return
  const { hint, mode } = answer.values
  await logged(ui, 'run', { task: task.record_id, ...(todo ? { todo: todo.record_id, ...(discussion ? { discussion } : {}) } : {}), hint: hint ?? '', mode, ...who(answer.values) }, {
    操作: mode === '修改代码' ? '执行' : '执行（只产出报告）', 对象: todo ? todo.fields.任务项 : f.名称, 目标: f.目标, 附加意图: hint, 任务: f.标识, 版本: f.版本, ...(todo ? { TODO: todo.record_id } : {}),
  }, remembered(task, answer.values))
}
