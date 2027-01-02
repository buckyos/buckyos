export const contract = {
  blocks: { task: { kind: 'record', title: '任务信息', shown: true } },
  backends: { push: { title: '推送分支' } },
  tables: { ops: { title: '操作记录表' } },
}

export default async function main(ui) {
  const task = await ui.block('task').selectedRecord()
  if (!task) return ui.notice('这一页没有对应的任务，请从版本工作台创建。')
  const f = task.fields
  if (notReady(f)) return ui.notice(notReady(f))
  if (!f.分支) return ui.notice('这个任务检出的是要检查的提交，没有开发分支。')
  await logged(ui, 'push', { task: task.record_id }, { 操作: '推送分支', 对象: f.分支, 任务: f.标识, 版本: f.版本 })
}
