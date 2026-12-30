export const contract = {
  blocks: { task: { kind: 'record', title: '任务信息', shown: true } },
  dialogs: { ask: { title: '设置状态', submit: '保存', fields: [
    { name: 'state', type: 'enum', title: '状态', values: ['未开始', '进行中', '待确认', '已完成', '已取消'] },
    { name: 'hint', type: 'text', title: '说明', optional: true, max: 2000 },
  ] } },
  tables: { tasks: { title: '任务表' }, ops: { title: '操作记录表' } },
}

export default async function main(ui) {
  const task = await ui.block('task').selectedRecord()
  if (!task) return ui.notice('这一页没有对应的任务，请从版本工作台创建。')
  const answer = await ui.dialog('ask', { state: task.fields.状态 })
  if (answer.cancelled) return
  const { state, hint } = answer.values
  if (state === task.fields.状态 && !hint) return ui.notice('状态没有变化。')
  await ui.save({
    tasks: [{ id: task.record_id, fields: { 状态: state } }],
    ops: [{ fields: { 操作: '设状态', 对象: task.fields.名称, 结果: (task.fields.状态 ?? '') + ' → ' + state, 附加意图: hint, 任务: task.fields.标识, 版本: task.fields.版本, 时间: new Date().toISOString() } }],
  })
  return ui.notice('状态已设为「' + state + '」。')
}
