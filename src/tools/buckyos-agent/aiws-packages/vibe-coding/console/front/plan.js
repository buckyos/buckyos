export const contract = {
  blocks: { task: { kind: 'record', title: '任务信息', shown: true } },
  dialogs: { ask: { title: '生成或调整计划', submit: '下一步', description: '已有的 TODO 不会被删除，已完成的保持原样。', fields: [
    { name: 'goal', type: 'text', title: '目标', readonly: true, optional: true },
    { name: 'hint', type: 'text', title: '附加意图', optional: true, max: 4000, placeholder: '例如：先补测试，再改接口' },
    { name: 'agent', type: 'enum', title: '执行者', values: ['codex', 'claude'] },
    { name: 'model', type: 'line', title: '模型', optional: true, placeholder: '不填时用执行者自己的默认模型', description: '填执行者认识的模型名，例如 Claude Code 的 opus、sonnet。' },
    { name: 'effort', type: 'enum', title: '推理强度', values: ['默认', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max'], description: '选「默认」时不指定。Claude Code 用 low 到 max，Codex 用 minimal 到 xhigh。' },
    { name: 'command', type: 'text', title: '执行命令', readonly: true, optional: true, description: '这台机器启动执行者的命令，<模型> 和 <推理强度> 换成上面选的，不选就没有这两段。要改它，改机器上的 .aiws-workspace.json。' },
  ] } },
  backends: { plan: { title: '生成计划' } },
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
  if (!f.目标) return ui.notice('请先填写目标。')
  if (notReady(f)) return ui.notice('计划要对照代码来写。' + notReady(f) + '也可以直接在 TODO 里手工添加。')
  const answer = await ui.dialog('ask', { goal: f.目标, ...whoOf(ui, f) })
  if (answer.cancelled) return
  const { hint } = answer.values
  await logged(ui, 'plan', { task: task.record_id, hint: hint ?? '', ...who(answer.values) }, { 操作: '生成计划', 对象: f.名称, 目标: f.目标, 附加意图: hint, 任务: f.标识, 版本: f.版本 }, remembered(task, answer.values))
}
