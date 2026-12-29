async function run(aiws) {
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const item = theItem(aiws, aiws.request.params.need, '需求')
  const all = aiws.input('plan').rows()
  const items = readPlan(config, planOf(all, item._id), all)
  checkTaskNames(items.map((todo) => todo.row), all)
  const rows = []
  const lines = []
  const prepare = []
  const sources = new Map()
  for (const todo of items) {
    const { repo, branch } = todo
    if (todo.base) {
      lines.push(todo.title + '　已准备，沿用基线 ' + todo.base.slice(0, 12))
      continue
    }
    const task = taskName(todo.row)
    if (!config.product && !todo.project && !todo.repos.length) {
      const { sha: base } = await aiws.buckyos.command('github.prepare', { resource: 'github', repo: repo.path, base: repo.base, branch })
      if (!validSha(base)) throw Error(repo.path + ' 没有返回有效基线。')
      rows.push({ _id: todo.id, 任务英文名: task, 基线: base, 提交: '', 执行状态: '已准备' })
      lines.push(todo.title + '　' + repo.path + ' · ' + branch + ' → ' + repo.base + '　' + base)
      continue
    }
    const current = selectedVersion(aiws, config)
    const p = todo.project || current
    if (p.task || (projectSummary(p) !== projectSummary(current) && aiws.request.params.keep !== 'original'))
      throw Error('项目基线已变化，请重新分析或明确选择沿用原基线。\n原计划\n' + projectSummary(p) + '\n当前版本\n' + projectSummary(current))
    const frozen = { ...p, task, worktree: todo.id, description: JSON.stringify({ title: todo.title, prompt: todo.prompt, checks: todo.checks }) }
    const repos = todo.repos.length ? [...todo.repos] : p.repos.map(({ name, repo: path, base, sha, role }) =>
      ({ name, repo: path, base, sha, ...(path === repo.path ? { role: 'write', branch } : { role: role === 'skip' ? 'skip' : 'read' }) }))
    const index = repos.findIndex((r) => r.name === p.primary)
    if (index < 0 || !repos.some((r) => r.role === 'write')) throw Error('请按版本布局选择本任务要修改的仓库。')
    const source = repos[index]
    const sourceKey = (r) => [r.repo, r.base, r.sha].join(' ')
    for (const r of repos) {
      if (r !== source && r.role === 'skip') continue
      const key = sourceKey(r)
      if (sources.has(key)) continue
      if (sources.size >= 40) throw Error('一次批准最多核对 40 个仓库版本。')
      sources.set(key, (await getBundle(aiws, r)).artifact)
    }
    repos[index] = { ...source, artifact: sources.get(sourceKey(source)) }
    const job = await aiws.buckyos.command('coding.project', projectArgs(frozen, 'plan', repos))
    if (job.missing?.length) throw Error('缺少授权：' + job.missing.join('、'))
    if (!job.directory || job.runtime !== p.runtime || repos.length !== job.repos.length ||
        repos.some((r) => !job.repos.some((j) => j.name === r.name && j.repo === r.repo && j.base === r.base && j.role === r.role && j.sha === r.sha && j.branch === r.branch)))
      throw Error('主仓计算的任务目录或仓库范围与待批准清单不符。\n' + projectSummary({ ...p, ...job }))
    const layout = repos.map((r) => job.repos.find((j) => j.name === r.name))
    const approved = { ...frozen, cwd: job.cwd, directory: job.directory, device: job.device, repos: layout }
    const writes = layout.filter((r) => r.role === 'write')
    for (const r of writes) prepare.push({ resource: 'github', repo: r.repo, base: r.base, branch: r.branch, sha: r.sha, key: todo.id })
    rows.push({ _id: todo.id, 任务英文名: task, 基线: writes[0].sha, 提交: '', 执行状态: '已准备',
      项目基线: JSON.stringify(approved), 仓库清单: JSON.stringify(layout), 任务目录: projectSummary(approved) })
    lines.push(todo.title + '\n' + projectSummary(approved))
  }
  if (prepare.length > 40) throw Error('一次批准最多支持 40 个开发分支。')
  for (const probe of [true, false]) {
    for (const target of prepare) {
      const result = await aiws.buckyos.command('github.prepare', { ...target, probe })
      if (result.sha !== target.sha) throw Error(target.repo + ' 的批准基线不符。')
    }
  }
  aiws.result.rows('plan', 'plan', rows, { fields: ['基线', '提交', '执行状态', '任务英文名', ...(prepare.length ? ['项目基线', '仓库清单', '任务目录'] : [])] })
  aiws.result.rows('items', 'items', [{ _id: item._id, 阶段: '开发中' }], { fields: ['阶段'] })
  record(aiws, { subject: item.标题, need: item._id, result: '已准备 ' + items.length + ' 项', report: bullets(lines) })
}
