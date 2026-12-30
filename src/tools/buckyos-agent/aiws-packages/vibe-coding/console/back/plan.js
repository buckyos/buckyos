async function run(aiws) {
  const { task: id, hint, agent } = aiws.request.params
  const task = byId(aiws, 'tasks', id, '任务')
  if (!task.目录) throw Error('请先准备开发环境，计划要对照代码来写。')
  const old = rowsOf(aiws, 'todos').filter((todo) => todo.任务 === task.标识)
  const prompt = promptFor(aiws, '生成计划', {
    任务: task.名称, 目标: task.目标 ?? '', 来源: task.来源 ?? '', 附加意图: hint || '（无）',
    现有计划: old.map((todo) => JSON.stringify({ id: todo.标识 || todo._id, title: todo.任务项, detail: todo.说明 ?? '', status: todo.状态 })).join('\n') || '（无）',
  }) + '\n\n---\n只读查看代码，不要修改文件。最后只输出一个 JSON 对象：\n{"summary":"计划说明","todos":[{"id":"沿用的编号，新的一项留空","title":"一句话","detail":"做什么、怎么验证"}],"drop":["建议去掉的编号"]}'
  const done = await onDevice(aiws, 'run', { dir: dirOf(task), agent, mode: 'report', prompt, repos: task.仓库清单 })
  const answer = answerOf(done.report)
  if (!Array.isArray(answer?.todos) || !answer.todos.length) throw Error('没有得到计划：' + clip(done.report, 1000))
  const byKey = new Map(old.map((todo) => [todo.标识 || todo._id, todo]))
  const rows = answer.todos.slice(0, 100).flatMap((todo, i) => {
    const title = line(todo.title)
    const before = byKey.get(todo.id)
    if (!title || before?.状态 === '已完成') return []
    const order = 'p' + String(i).padStart(4, '0') + 'a'
    return before ? [{ _id: before._id, 任务项: title, 说明: clip(todo.detail, 4000), 顺序: order }] : [{ 标识: task.标识 + '/' + aiws.request.run_id + '/' + i, 任务: task.标识, 任务项: title, 说明: clip(todo.detail, 4000), 状态: '待办', 顺序: order }]
  })
  const dropped = (Array.isArray(answer.drop) ? answer.drop : []).flatMap((key) => (byKey.has(key) ? ['- ' + byKey.get(key).任务项] : []))
  aiws.result.rows('todos', 'todos', rows, { key: ['标识'] })
  record(aiws, task, { 操作: '生成计划', 对象: task.名称, 目标: task.目标, 附加意图: hint, 设备: aiws.request.params.runtime, 结果: '新增 ' + rows.filter((row) => !row._id).length + '，调整 ' + rows.filter((row) => row._id).length,
    报告: [clip(answer.summary, 6000), ...(dropped.length ? ['建议去掉，由你决定：', ...dropped] : [])].join('\n') })
}

const dirOf = (task) => task.目录.split(/[\\/]/).slice(-2).join('/')
