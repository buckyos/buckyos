export const contract = {
  blocks: { task: { kind: 'record', title: '任务信息', shown: true }, todo: { kind: 'record', title: 'TODO', description: '执行选中的一项，不选时按整个目标执行。', optional: true } },
  dialogs: { ask: { title: '执行', submit: '下一步', fields: [
    { name: 'todo', type: 'record', title: 'TODO', readonly: true, optional: true },
    { name: 'goal', type: 'text', title: '目标', readonly: true, optional: true },
    { name: 'hint', type: 'text', title: '附加意图', optional: true, max: 4000, placeholder: '例如：只改登录页' },
    { name: 'mode', type: 'enum', title: '方式', values: ['修改代码', '只产出报告'] },
    { name: 'agent', type: 'enum', title: '执行者', values: ['codex', 'claude'] },
  ] } },
  backends: { run: { title: '执行' } },
  tables: { ops: { title: '操作记录表' } },
  config: { agent: { type: 'enum', title: '默认执行者', values: ['codex', 'claude'], default: 'codex' } },
}

export default async function main(ui) {
  const task = await ui.block('task').selectedRecord()
  if (!task) return ui.notice('这一页没有对应的任务，请从版本工作台创建。')
  if (!task.fields.目录) return ui.notice('请先点「准备开发环境」。')
  const todo = await ui.block('todo').selectedRecord()
  const answer = await ui.dialog('ask', { todo, goal: task.fields.目标 ?? '', mode: task.fields.类型 === '开发' ? '修改代码' : '只产出报告', agent: ui.config.agent })
  if (answer.cancelled) return
  const { hint, mode, agent } = answer.values
  const run = await ui.callBackend('run', { task: task.record_id, ...(todo ? { todo: todo.record_id } : {}), hint: hint ?? '', mode, agent, runtime: task.fields.Runtime })
  if (run.cancelled) return
  const line = { key: run.run_id, fields: { 运行: run.run_id, 操作: mode === '修改代码' ? '执行' : '执行（只产出报告）', 对象: todo ? todo.fields.任务项 : task.fields.名称, 目标: task.fields.目标, 附加意图: hint, 任务: task.fields.标识, 版本: task.fields.版本, 时间: new Date().toISOString() } }
  await ui.save({ ops: [line] })
  const end = await ui.waitRun(run.run_id)
  if (end.state !== 'succeeded') await ui.save({ ops: [{ key: run.run_id, fields: { 结果: end.state === 'cancelled' ? '已取消' : '失败', 报告: end.error?.detail ?? '' } }] })
}
