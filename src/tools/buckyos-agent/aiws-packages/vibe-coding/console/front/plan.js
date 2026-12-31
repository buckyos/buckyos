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
  const f = task.fields
  if (!f.目标) return ui.notice('请先填写目标。')
  if (notReady(f)) return ui.notice('计划要对照代码来写。' + notReady(f) + '也可以直接在 TODO 里手工添加。')
  const answer = await ui.dialog('ask', { goal: f.目标, agent: ui.config.agent })
  if (answer.cancelled) return
  const { hint, agent } = answer.values
  await logged(ui, 'plan', { task: task.record_id, hint: hint ?? '', agent, runtime: f.所在设备 }, { 操作: '生成计划', 对象: f.名称, 目标: f.目标, 附加意图: hint, 任务: f.标识, 版本: f.版本 })
}
