async function run(aiws) {
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const item = theItem(aiws, aiws.request.params.need, '需求')
  const all = aiws.input('plan').rows()
  const items = readPlan(config, planOf(all, item._id), all)
  const rows = []
  const lines = []
  for (const todo of items) {
    const { repo, branch } = todo
    if (todo.base) {
      lines.push(todo.title + '　已准备，沿用基线 ' + todo.base.slice(0, 12))
      continue
    }
    const { sha: base } = await aiws.buckyos.command('github.prepare', { resource: 'github', repo: repo.path, base: repo.base, branch })
    if (!validSha(base)) throw Error(repo.path + ' 没有返回有效基线。')
    rows.push({ _id: todo.id, 基线: base, 提交: '', 执行状态: '已准备' })
    lines.push(todo.title + '　' + repo.path + ' · ' + branch + ' → ' + repo.base + '　' + base)
  }
  aiws.result.rows('plan', 'plan', rows, { fields: ['基线', '提交', '执行状态'] })
  aiws.result.rows('items', 'items', [{ _id: item._id, 阶段: '开发中' }], { fields: ['阶段'] })
  record(aiws, { subject: item.标题, need: item._id, result: '已准备 ' + items.length + ' 项', report: bullets(lines) })
}
