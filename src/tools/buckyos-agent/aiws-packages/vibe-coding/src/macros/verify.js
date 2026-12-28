async function run(aiws) {
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const item = theItem(aiws, aiws.request.params.need, '需求')
  const all = aiws.input('plan').rows()
  const items = readPlan(config, planOf(all, item._id), all)
  const ready = items.filter((todo) => todo.head)
  if (!ready.length) throw Error('还没有收回的提交，先执行至少一项 TODO。')
  const doc = docOf(aiws, item)
  const complete = ready.length === items.length && items.every((todo) => todo.done)
  const repos = []
  const bases = new Map()
  let result = '失败'
  let report
  let device = ''
  try {
    for (const todos of Map.groupBy(ready, (todo) => todo.repo.alias).values()) {
      const { alias: name, path: repo, base } = todos[0].repo
      const branches = todos.map(({ branch, head }) => ({ branch, head }))
      const { sha, artifact } = await aiws.buckyos.command('github.bundle', { resource: 'github', repo, base, branches })
      if (!validSha(sha)) throw Error(repo + ' 缺少最新的目标分支提交。')
      bases.set(repo, sha)
      repos.push({ name, repo, base, sha, branches, artifact })
    }
    const primary = repos.find((repo) => repo.name === config.primary.alias)?.name ?? repos[0].name
    const job = await aiws.buckyos.command('coding.verify', { resource: 'dv', repos, primary })
    device = job.device
    result = job.status === 'passed' ? '通过' : job.status === 'conflict' ? '冲突' : '失败'
    report = job.report
  } catch (error) {
    report = '验证未完成。' + clip(error.message, 1000)
  }
  report += '\n### 验收条件\n' + clip(doc, 6000)
  aiws.result.rows(
    'verify',
    'verify',
    [{ 运行: aiws.request.run_id, 需求: item._id, 结论: result, 最终组合: complete, 版本: versions(ready, bases), 版本摘要: accepted(ready, doc, bases), 环境: device, 报告: clip(report, 20000), 时间: aiws.request.now }],
    { key: ['运行'] },
  )
  aiws.result.rows('items', 'items', [{ _id: item._id, 阶段: complete && result === '通过' ? '待验收' : '开发中' }], { fields: ['阶段'] })
  record(aiws, { subject: item.编号 + ' · ' + item.标题, need: item._id, result: result + (complete ? '' : ' · 试跑'), device, report })
}
