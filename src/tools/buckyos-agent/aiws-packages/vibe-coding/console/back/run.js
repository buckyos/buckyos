async function run(aiws) {
  const { task: id, todo: todoId, hint, agent, mode } = aiws.request.params
  const task = byId(aiws, 'tasks', id, '任务')
  if (!task.目录) throw Error('请先准备开发环境。')
  if (task.Runtime && task.Runtime !== aiws.request.params.runtime) throw Error('这个任务的目录在「' + task.Runtime + '」上，请选它，或先在另一台设备上准备开发环境。')
  const todo = todoId ? byId(aiws, 'todos', todoId, '这条 TODO') : null
  if (todo && todo.任务 !== task.标识) throw Error('这条 TODO 不属于这个任务。')
  const change = mode === '修改代码'
  const about = { 任务: task.名称, 目标: task.目标 ?? '', 来源: task.来源 ?? '', TODO: todo ? [todo.任务项, todo.说明].filter(Boolean).join('\n') : task.目标 ?? task.名称, 附加意图: hint || '（无）', 分支: task.分支 ?? '' }
  const prompt = promptFor(aiws, change ? '执行' : task.类型 === 'Review' ? '审查' : '测试', about)
  const done = await onDevice(aiws, 'run', { dir: task.目录.split(/[\\/]/).slice(-2).join('/'), agent, mode: change ? 'change' : 'report', prompt, repos: task.仓库清单 })
  if (!change && done.changed) throw Error('这次只应产出报告，但目录里的代码有变化，请先核对 ' + task.目录 + '。\n' + clip(done.report, 2000))
  const states = done.repos.map((repo) => '- ' + repo.name + '　' + repo.head.slice(0, 12) + (repo.commits ? '　新增 ' + repo.commits + ' 个提交' : '') + (repo.dirty ? '　有未提交的改动' : ''))
  const result = !change ? '已产出报告' : done.changed ? '有新改动，待确认' : '没有改动'
  aiws.result.rows('todos', 'todos', todo ? [{ _id: todo._id, 状态: change && !done.changed ? todo.状态 : '进行中', 结果: result + '\n' + clip(done.report, 4000) }] : [], { fields: ['状态', '结果'] })
  aiws.result.rows('tasks', 'tasks', [{ _id: task._id, 状态: '待确认' }], { fields: ['状态'] })
  record(aiws, task, { 操作: change ? '执行' : '执行（只产出报告）', 对象: todo?.任务项 ?? task.名称, 目标: task.目标, 附加意图: hint, 设备: aiws.request.params.runtime, 结果: result, 报告: [clip(done.report, 16000), ...states].join('\n') })
}
