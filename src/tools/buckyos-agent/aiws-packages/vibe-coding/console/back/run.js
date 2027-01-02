async function run(aiws) {
  const { task: id, todo: todoId, hint, mode, discussion } = aiws.request.params
  const task = byId(aiws, 'tasks', id, '任务')
  const request = prepared(aiws, task)
  const todo = todoId ? byId(aiws, 'todos', todoId, '这条 TODO') : null
  if (todo && todo.任务 !== task.标识) throw Error('这条 TODO 不属于这个任务。')
  const change = mode === '修改代码'
  if (change && !task.分支) throw Error('这个任务检出的是要检查的提交，没有开发分支。要改代码请建一个类型为「开发」的任务。')
  const what = todo ? [todo.任务项, todo.要求, pastOf(aiws, todo, discussion)].filter(Boolean).join('\n') : task.目标 ?? task.名称
  const prompt = promptFor(aiws, change ? '执行' : task.类型 === 'Review' ? '审查' : '测试', task, { TODO: what, 附加意图: hint || '（无）' })
  const done = await onDevice(aiws, 'run', withIssues(aiws, { ...request, ...chosen(aiws), mode: change ? 'change' : 'report', prompt }, task, [todo?.任务项, todo?.要求, hint, discussion].filter(Boolean).join('\n')))
  if (!change && done.changed) throw Error('这次只应产出报告，但目录里的代码有变化，请先核对 ' + task.目录 + '。\n' + clip(done.report, 2000))
  const commits = done.repos.flatMap((repo) => (repo.commits ?? []).map((one) => '- ' + repo.name + '　' + one))
  const left = done.repos.some((repo) => repo.dirty)
  const result = (!change ? '已产出报告' : commits.length ? '有 ' + commits.length + ' 个新提交' + (left ? '，还有改动没有提交' : '') + '，待确认' : done.changed ? '有改动，但没有提交，待确认' : '没有改动')
    + (done.denied?.length ? '，' + done.denied.length + ' 个命令没有授权' : '')
  aiws.result.rows('todos', 'todos', todo ? [{ _id: todo._id, 状态: change && !done.changed ? todo.状态 : '待确认', 结果: [result, ...commits, clip(done.report, 4000)].join('\n') }] : [], { fields: ['状态', '结果'] })
  aiws.result.rows('tasks', 'tasks', [{ _id: task._id, 状态: '待确认', 当前提交: done.repos.find((repo) => repo.name === subjectRepo(task))?.head ?? task.当前提交, ...branchOf(task, done.repos) }], { fields: ['状态', '当前提交', '提交数', '推送'] })
  record(aiws, { ...ofTask(task), 操作: change ? '执行' : '执行（只产出报告）', 对象: todo?.任务项 ?? task.名称, 附加意图: hint, 设备: done.host, 执行者: byWhom(aiws), 结果: result, 报告: clip(done.report, 16000) + deniedOf(done) + '\n\n' + evidence(task, done) })
}

/** What was done about a TODO before, and what people said of it in its notes: the executor goes on from there. The
 * newest stays when it is too much. */
function pastOf(aiws, todo, discussion) {
  const runs = rowsOf(aiws, 'ops').filter((one) => one.TODO === todo._id && one.运行 !== aiws.request.run_id && (one.结果 || one.报告))
    .sort((a, b) => String(a.时间 ?? '').localeCompare(String(b.时间 ?? '')))
    .map((one) => '[' + String(one.时间 ?? '').slice(0, 16).replace('T', ' ') + '] ' + [one.执行者, one.附加意图 && '附加意图：' + line(one.附加意图, 400), one.结果].filter(Boolean).join('　') + (one.报告 ? '\n' + clip(one.报告, 1500) : ''))
  const kept = []
  for (let room = 6000; runs.length && room > 0; room -= kept[0].length) kept.unshift(runs.pop())
  const before = kept.length ? kept.join('\n\n') : todo.结果 ? clip(todo.结果, 2000) : ''
  if (!before && !discussion) return ''
  return ['', '这一项以前做过。下面是以前的结果和大家在这一项里的讨论，时间是 UTC。请在已有的改动上接着做，先回应最新的讨论。',
    ...(before ? ['以前的结果：', before] : []), ...(discussion ? ['讨论：', last(discussion, 8000)] : [])].join('\n\n')
}
