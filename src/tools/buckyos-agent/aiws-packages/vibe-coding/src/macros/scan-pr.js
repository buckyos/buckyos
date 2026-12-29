async function run(aiws) {
  const scheduled = Boolean(aiws.request.trigger?.schedule)
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const fields = ['标识', '编号', '标题', '类型', '阶段', '仓库', '仓库 ID', '分支', '目标分支', '提交', '检查', '作者', '来源', 'PR 号', '关闭', '更新时间']
  const items = aiws.input('items').rows().filter((row) => row.类型 === 'PR' && row.样例 !== true)
  const byKey = new Map(items.map((row) => [row.标识, row]))
  const out = []
  if (!(scheduled && !config.auto)) {
    const problems = []
    for (const repo of reviewRepositories(aiws, config).values()) {
      let got
      try {
        got = await aiws.buckyos.command('github.pulls', { resource: 'github', repo: repo.path })
        if (got.truncated) throw Error('打开的 PR 太多，没有读完。')
      } catch (error) {
        problems.push(repo.alias + '　' + clip(error.message, 400))
        continue
      }
      const { id } = got
      const open = new Map(got.items.map((pull) => [pull.number, pull]))
      for (const pull of open.values()) {
        const row = pullRow(repo, id, pull)
        const old = byKey.get(row.标识)
        if (pull.isDraft && !old) continue
        push(row, old)
      }
      for (const old of items) {
        if (old['仓库 ID'] !== id || old.关闭 === true || open.has(old['PR 号'])) continue
        try {
          const { pull } = await aiws.buckyos.command('github.pull', { resource: 'github', repo: repo.path, number: old['PR 号'] })
          push(pullRow(repo, id, pull), old)
        } catch (error) {
          problems.push(old.编号 + '　' + clip(error.message, 400))
        }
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
