export const contract = {
  blocks: { task: { kind: 'record', title: '任务信息', shown: true } },
  backends: { setup: { title: '准备开发环境' } },
  tables: { ops: { title: '操作记录表' } },
}

export default async function main(ui) {
  const task = await ui.block('task').selectedRecord()
  if (!task) return ui.notice('这一页没有对应的任务，请从版本工作台创建。')
  const run = await ui.callBackend('setup', { task: task.record_id, ...(task.fields.Runtime ? { runtime: task.fields.Runtime } : {}) })
  if (run.cancelled) return
  const line = { key: run.run_id, fields: { 运行: run.run_id, 操作: '准备环境', 对象: task.fields.名称, 任务: task.fields.标识, 版本: task.fields.版本, 时间: new Date().toISOString() } }
  await ui.save({ ops: [line] })
  const end = await ui.waitRun(run.run_id)
  if (end.state !== 'succeeded') await ui.save({ ops: [{ key: run.run_id, fields: { 结果: end.state === 'cancelled' ? '已取消' : '失败', 报告: end.error?.detail ?? '' } }] })
}
