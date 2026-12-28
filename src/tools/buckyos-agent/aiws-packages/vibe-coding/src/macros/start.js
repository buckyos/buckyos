async function run(aiws) {
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const item = theItem(aiws, aiws.request.params.need, '需求')
  const all = aiws.input('plan').rows()
  const items = readPlan(config, planOf(all, item._id), all)
  const gh = aiws.runtime('github')
  if (!(await ok(gh, 'login', {}))) throw Error('OOD1 上的 gh 未登录或登录已失效，请管理员处理。')
  const bases = new Map()
  const rows = []
  const lines = []
  for (const todo of items) {
    const { repo, branch } = todo
    if (todo.base) {
      lines.push(todo.title + '　已准备，沿用基线 ' + todo.base.slice(0, 12))
      continue
    }
    if (!bases.has(repo.slug)) {
      await must(gh, 'init', { slug: repo.slug }, '准备受管仓库')
      await must(gh, 'fetch_base', { slug: repo.slug, repo: repo.path, branch: repo.base }, '读取 ' + repo.path + ' 的 ' + repo.base)
      bases.set(repo.slug, await must(gh, 'base_sha', { slug: repo.slug, branch: repo.base }, '核对基线'))
    }
    const base = bases.get(repo.slug)
    const there = await must(gh, 'remote_head', { slug: repo.slug, repo: repo.path, branch }, '检查远程分支')
    if (there) throw Error(repo.path + ' 上已经有分支 ' + branch + '。请为「' + todo.title + '」换一个分支名。')
    const mine = await gh.exec('head_sha', { slug: repo.slug, branch })
    const kept = mine.exit_code === 0 ? mine.stdout.trim() : ''
    if (kept && kept !== base) {
      const from = await gh.exec('ancestor', { slug: repo.slug, old: base, sha: kept })
      throw Error('OOD1 上的 ' + branch + ' 已有' + (from.exit_code === 0 ? '未交付的提交' : '别的提交') + '，请换一个分支名。')
    }
    if (!kept) await must(gh, 'open_branch', { slug: repo.slug, branch, sha: base }, '建立开发分支')
    rows.push({ _id: todo.id, 基线: base, 提交: '', 执行状态: '已准备' })
    lines.push(todo.title + '　' + repo.path + ' · ' + branch + ' → ' + repo.base + '　' + base)
  }
  aiws.result.rows('plan', 'plan', rows, { fields: ['基线', '提交', '执行状态'] })
  aiws.result.rows('items', 'items', [{ _id: item._id, 阶段: '开发中' }], { fields: ['阶段'] })
  record(aiws, { subject: item.标题, need: item._id, result: '已准备 ' + items.length + ' 项', report: bullets(lines), device: gh.info.name })
}
