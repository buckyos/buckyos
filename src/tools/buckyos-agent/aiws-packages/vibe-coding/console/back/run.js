async function run(aiws) {
  const { task: id, todo: todoId, hint, agent, mode } = aiws.request.params
  const task = byId(aiws, 'tasks', id, '任务')
  const request = prepared(aiws, task)
  const todo = todoId ? byId(aiws, 'todos', todoId, '这条 TODO') : null
  if (todo && todo.任务 !== task.标识) throw Error('这条 TODO 不属于这个任务。')
  const change = mode === '修改代码'
  if (change && !task.分支) throw Error('这个任务检出的是要检查的提交，没有开发分支。要改代码请建一个类型为「开发」的任务。')
  const prompt = promptFor(aiws, change ? '执行' : task.类型 === 'Review' ? '审查' : '测试', task, { TODO: todo ? [todo.任务项, todo.说明].filter(Boolean).join('\n') : task.目标 ?? task.名称, 附加意图: hint || '（无）' })
  const done = await onDevice(aiws, 'run', { ...request, agent, mode: change ? 'change' : 'report', prompt })
  if (!change && done.changed) throw Error('这次只应产出报告，但目录里的代码有变化，请先核对 ' + task.目录 + '。\n' + clip(done.report, 2000))
  const result = !change ? '已产出报告' : done.changed ? '有新改动，待确认' : '没有改动'
  aiws.result.rows('todos', 'todos', todo ? [{ _id: todo._id, 状态: change && !done.changed ? todo.状态 : '进行中', 结果: result + '\n' + clip(done.report, 4000) }] : [], { fields: ['状态', '结果'] })
  aiws.result.rows('tasks', 'tasks', [{ _id: task._id, 状态: '待确认', 当前提交: done.repos.find((repo) => repo.name === subjectRepo(task))?.head ?? task.当前提交 }], { fields: ['状态', '当前提交'] })
  record(aiws, { ...ofTask(task), 操作: change ? '执行' : '执行（只产出报告）', 对象: todo?.任务项 ?? task.名称, 附加意图: hint, 设备: deviceName(aiws), 结果: result, 报告: clip(done.report, 16000) + '\n\n' + evidence(aiws, task, done) })
}
