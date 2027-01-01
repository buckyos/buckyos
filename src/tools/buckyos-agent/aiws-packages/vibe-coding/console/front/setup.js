export const contract = {
  blocks: { task: { kind: 'record', title: '任务信息', shown: true } },
  backends: { setup: { title: '准备开发环境' } },
  tables: { ops: { title: '操作记录表' } },
}

export default async function main(ui) {
  const task = await ui.block('task').selectedRecord()
  if (!task) return ui.notice('这一页没有对应的任务，请从版本工作台创建。')
  const f = task.fields
  await logged(ui, 'setup', { task: task.record_id }, { 操作: '准备环境', 对象: f.名称, 任务: f.标识, 版本: f.版本 })
}
