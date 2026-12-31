/* A pull request belongs to the version of the task that works on its branch of its repository. One without a task keeps its
 * version, a new one gets the version the button is on, or the default one. */
async function run(aiws) {
  const known = new Map(rowsOf(aiws, 'pulls').map((row) => [row.标识, row]))
  const branches = new Map(rowsOf(aiws, 'tasks').flatMap((task) => (task.仓库清单 ?? []).filter((repo) => repo.branch).map((repo) => [repo.name + '\n' + repo.branch, task.版本])))
  const usual = aiws.request.params?.version || rowsOf(aiws, 'versions').find((version) => version.默认 && !version.隐藏)?.标识 || ''
  const repos = rowsOf(aiws, 'repos').filter((repo) => repo['同步 PR'] && repo.地址)
  if (!repos.length) throw Error('没有勾选「同步 PR」的仓库。')
  const out = []
  const problems = []
  let details = 50
  for (const repo of repos) {
    const path = String(repo.地址).replace(/^https:\/\/github\.com\//, '').replace(/(?:\.git)?\/?$/, '')
    try {
      const got = await aiws.buckyos.command('github.pulls', { resource: 'github', repo: path })
      const open = new Set(got.items.map((pull) => pull.number))
      for (const pull of got.items) push(repo, got.id, pull)
      for (const old of known.values()) {
        if (old.仓库 !== repo.名称 || open.has(old.编号) || ['已合并', '已关闭'].includes(old.状态) || details-- <= 0) continue
        const { pull } = await aiws.buckyos.command('github.pull', { resource: 'github', repo: path, number: old.编号 })
        push(repo, got.id, pull)
      }
    } catch (error) {
      problems.push(repo.名称 + '：' + clip(error.message, 400))
    }
  }
  if (problems.length === repos.length) throw Error(problems.join('\n'))
  aiws.result.rows('pulls', 'pulls', out, { key: ['标识'] })
  record(aiws, { 操作: '同步 PR', 结果: problems.length ? '有仓库失败' : out.length + ' 条有变化', 报告: [...out.map((row) => '- ' + row.仓库 + ' #' + row.编号 + '　' + row.状态 + '　' + row.标题), ...problems].join('\n') })

  function push(repo, id, pull) {
    const 标识 = id + '#' + pull.number
    const old = known.get(标识)
    const row = {
      标识, 标题: line(pull.title), 仓库: repo.名称, 编号: pull.number, 分支: pull.headRefName, 目标分支: pull.baseRefName, 提交: pull.headRefOid, 作者: pull.author?.login ?? '', 地址: pull.url,
      状态: pull.state === 'MERGED' ? '已合并' : pull.state !== 'OPEN' ? '已关闭' : pull.isDraft ? '草稿' : '待 Review', 更新时间: pull.updatedAt,
      版本: branches.get(repo.名称 + '\n' + pull.headRefName) ?? (old?.版本 || usual),
    }
    if (old && ['标题', '状态', '提交', '版本'].every((name) => (old[name] ?? '') === row[name])) return
    out.push(row)
  }
}
