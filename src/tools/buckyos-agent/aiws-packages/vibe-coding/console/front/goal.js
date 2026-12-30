export const contract = {
  blocks: { task: { kind: 'record', title: '任务信息', shown: true } },
  dialogs: { ask: { title: '调整目标', submit: '保存', fields: [
    { name: 'goal', type: 'text', title: '目标', max: 8000 },
    { name: 'hint', type: 'text', title: '为什么调整', optional: true, max: 2000 },
  ] } },
  tables: { tasks: { title: '任务表' }, ops: { title: '操作记录表' } },
}

export default async function main(ui) {
  const task = await ui.block('task').selectedRecord()
  if (!task) return ui.notice('这一页没有对应的任务，请从版本工作台创建。')
  const answer = await ui.dialog('ask', { goal: task.fields.目标 ?? '' })
  if (answer.cancelled) return
  const { goal, hint } = answer.values
  if (goal === task.fields.目标) return ui.notice('目标没有变化。')
  await ui.save({
    tasks: [{ id: task.record_id, fields: { 目标: goal } }],
    ops: [{ fields: { 操作: '调整目标', 对象: task.fields.名称, 结果: '已保存', 目标: goal, 附加意图: hint, 报告: '原来的目标：' + (task.fields.目标 || '（空）'), 任务: task.fields.标识, 版本: task.fields.版本, 时间: new Date().toISOString() } }],
  })
  return ui.notice('目标已更新。已有的 TODO 保持不变，需要时点「生成或调整计划」。')
}
