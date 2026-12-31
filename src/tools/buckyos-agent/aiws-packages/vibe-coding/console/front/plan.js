export const contract = {
  blocks: { task: { kind: 'record', title: '任务信息', shown: true } },
  dialogs: { ask: { title: '生成或调整计划', submit: '下一步', description: '已有的 TODO 不会被删除，已完成的保持原样。', fields: [
    { name: 'goal', type: 'text', title: '目标', readonly: true, optional: true },
    { name: 'hint', type: 'text', title: '附加意图', optional: true, max: 4000, placeholder: '例如：先补测试，再改接口' },
    { name: 'agent', type: 'enum', title: '执行者', values: ['codex', 'claude'] },
  ] } },
  backends: { plan: { title: '生成计划' } },
  tables: { ops: { title: '操作记录表' } },
  config: { agent: { type: 'enum', title: '默认执行者', values: ['codex', 'claude'], default: 'codex' } },
}

export default async function main(ui) {
  const task = await ui.block('task').selectedRecord()
  if (!task) return ui.notice('这一页没有对应的任务，请从版本工作台创建。')
  if (!task.fields.目标) return ui.notice('请先填写目标。')
  const answer = await ui.dialog('ask', { goal: task.fields.目标, agent: ui.config.agent })
  if (answer.cancelled) return
  const { hint, agent } = answer.values
  const run = await ui.callBackend('plan', { task: task.record_id, hint: hint ?? '', agent, ...(task.fields.Runtime ? { runtime: task.fields.Runtime } : {}) })
  if (run.cancelled) return
  const line = { key: run.run_id, fields: { 运行: run.run_id, 操作: '生成计划', 对象: task.fields.名称, 目标: task.fields.目标, 附加意图: hint, 任务: task.fields.标识, 版本: task.fields.版本, 时间: new Date().toISOString() } }
  await ui.save({ ops: [line] })
  const end = await ui.waitRun(run.run_id)
  if (end.state !== 'succeeded') await ui.save({ ops: [{ key: run.run_id, fields: { 结果: end.state === 'cancelled' ? '已取消' : '失败', 报告: end.error?.detail ?? '' } }] })
}
