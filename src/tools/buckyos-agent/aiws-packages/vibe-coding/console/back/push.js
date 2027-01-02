async function run(aiws) {
  const task = byId(aiws, 'tasks', aiws.request.params.task, '任务')
  if (!task.分支) throw Error('这个任务检出的是要检查的提交，没有开发分支，没有可推送的。')
  const done = await onDevice(aiws, 'push', prepared(aiws, task))
  const state = branchOf(task, done.repos)
  aiws.result.rows('tasks', 'tasks', [{ _id: task._id, ...state }], { fields: ['提交数', '推送'] })
  record(aiws, { ...ofTask(task), 操作: '推送分支', 对象: task.分支, 设备: done.host, 结果: state.推送, 报告: [
    '已推送到 origin：' + done.pushed.join('、'), ...(task['在 GitHub 上对比'] ? ['在 GitHub 上对比：' + task['在 GitHub 上对比']] : []), '', evidence(task, done),
  ].join('\n') })
}
