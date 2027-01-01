const fields = [
  { name: 'goal', type: 'text', title: '目标', readonly: true, optional: true },
  { name: 'hint', type: 'text', title: '附加意图', optional: true, max: 4000, placeholder: '例如：只改登录页' },
  { name: 'mode', type: 'enum', title: '方式', values: ['修改代码', '只产出报告'] },
  { name: 'agent', type: 'enum', title: '执行者', values: ['codex', 'claude'] },
]
export const contract = {
  blocks: {
    task: { kind: 'record', title: '任务信息', shown: true }, todo: { kind: 'record', title: 'TODO', description: '执行选中的一项，不选时按整个目标执行。', optional: true },
  },
  dialogs: {
    ask: { title: 'DO IT!', submit: '下一步', fields: [{ name: 'todo', type: 'text', title: 'TODO', readonly: true }, { name: 'detail', type: 'text', title: '说明', readonly: true, optional: true }, ...fields] },
    whole: { title: '按整个目标执行？', submit: '按整个目标执行', description: '没有选中 TODO。只想做其中一项时，请取消，在列表里选中它再点。', fields },
  },
  backends: { run: { title: '执行' } },
  tables: { ops: { title: '操作记录表' } },
  config: { agent: { type: 'enum', title: '默认执行者', values: ['codex', 'claude'], default: 'codex' } },
}

export default async function main(ui) {
  const task = await ui.block('task').selectedRecord()
  if (!task) return ui.notice('这一页没有对应的任务，请从版本工作台创建。')
  const f = task.fields
  if (notReady(f)) return ui.notice(notReady(f))
  const todo = await ui.block('todo').selectedRecord()
  const answer = await ui.dialog(todo ? 'ask' : 'whole', { ...(todo ? { todo: todo.fields.任务项, detail: todo.fields.说明 ?? '' } : {}), goal: f.目标 ?? '', mode: f.类型 === '开发' ? '修改代码' : '只产出报告', agent: ui.config.agent })
  if (answer.cancelled) return
  const { hint, mode, agent } = answer.values
  await logged(ui, 'run', { task: task.record_id, ...(todo ? { todo: todo.record_id } : {}), hint: hint ?? '', mode, agent }, {
    操作: mode === '修改代码' ? '执行' : '执行（只产出报告）', 对象: todo ? todo.fields.任务项 : f.名称, 目标: f.目标, 附加意图: hint, 任务: f.标识, 版本: f.版本,
  })
}
