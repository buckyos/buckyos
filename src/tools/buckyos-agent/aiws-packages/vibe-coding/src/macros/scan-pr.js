async function run(aiws) {
  const scheduled = Boolean(aiws.request.trigger?.schedule)
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const fields = ['标识', '编号', '标题', '类型', '阶段', '仓库', '仓库 ID', '分支', '目标分支', '提交', '检查', '作者', '来源', 'PR 号', '关闭', '更新时间']
  const items = aiws.input('items').rows().filter((row) => row.类型 === 'PR' && row.样例 !== true)
  const byKey = new Map(items.map((row) => [row.标识, row]))
  const out = []
  if (!(scheduled && !config.auto)) {
    const gh = aiws.runtime('github')
    if (!(await ok(gh, 'login', {}))) throw Error('OOD1 上的 gh 未登录或登录已失效，请管理员处理。已保留上次的 PR。')
    const problems = []
    for (const repo of config.repos) {
      const seen = await gh.exec('repo', { repo: repo.path })
      const got = seen.exit_code === 0 ? await gh.exec('pulls', { repo: repo.path }) : seen
      if (got.exit_code !== 0 || got.truncated) {
        problems.push(repo.alias + '　' + (got.truncated ? '打开的 PR 太多，没有读完。' : why(got)))
        continue
      }
      const id = JSON.parse(seen.stdout).id
      const open = new Map(JSON.parse(got.stdout).map((pull) => [pull.number, pull]))
      for (const pull of open.values()) {
        const row = pullRow(repo, id, pull)
        const old = byKey.get(row.标识)
        if (pull.isDraft && !old) continue
        push(row, old)
      }
      for (const old of items) {
        if (old['仓库 ID'] !== id || old.关闭 === true || open.has(old['PR 号'])) continue
        const now = await gh.exec('pull', { repo: repo.path, number: old['PR 号'] })
        if (now.exit_code !== 0) problems.push(old.编号 + '　' + why(now))
        else push(pullRow(repo, id, JSON.parse(now.stdout)), old)
      }
    }
    if (problems.length && !out.length && !scheduled) throw Error(problems.join('\n'))
  }
  aiws.result.rows('items', 'items', out, { key: ['标识'], fields })

  function pullRow(repo, id, pull) {
    const over = pull.state !== 'OPEN'
    return {
      标识: 'pull:' + id + ':' + pull.number,
      编号: repo.alias + '#' + pull.number,
      标题: line(pull.title),
      类型: 'PR',
      阶段: pull.state === 'MERGED' ? '已合并' : over ? '已关闭' : pull.isDraft ? '草稿' : '待 Review',
      仓库: repo.alias,
      '仓库 ID': id,
      分支: pull.headRefName,
      目标分支: pull.baseRefName,
      提交: pull.headRefOid,
      检查: pullChecks(pull.statusCheckRollup),
      作者: pull.author?.login ?? '',
      来源: pull.url,
      'PR 号': pull.number,
      关闭: over,
      更新时间: pull.updatedAt,
    }
  }

  function push(row, old) {
    if (old && row.阶段 === '待 Review' && old.已审提交 && old.已审提交 === row.提交) row.阶段 = 'Review 中'
    if (old && fields.every((name) => name === '更新时间' || (old[name] ?? (name === '关闭' ? false : '')) === row[name])) return
    out.push(row)
  }
}
