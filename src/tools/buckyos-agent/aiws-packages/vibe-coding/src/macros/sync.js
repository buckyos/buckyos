async function run(aiws) {
  const scheduled = Boolean(aiws.request.trigger?.schedule)
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const inboxFields = ['仓库 ID', '编号', '标题', 'Issue 地址', '仓库', '正文', 'GitHub 状态', '作者', '更新时间']
  const syncFields = ['仓库 ID', '仓库', '已同步到', '上次结果', '问题', '时间']
  const nothing = () => {
    aiws.result.rows('inbox', 'inbox', [], { key: ['仓库 ID', '编号'], fields: inboxFields })
    aiws.result.rows('sync', 'sync', [], { key: ['仓库 ID'], fields: syncFields })
  }
  if (scheduled && !config.auto) return nothing()
  const byName = new Map(aiws.input('sync').rows().map((row) => [row.仓库, row]))
  const known = new Map(aiws.input('inbox').rows().map((row) => [row['仓库 ID'] + '#' + row.编号, row]))
  const issues = []
  const progress = []
  for (const repo of config.repos) {
    const failed = (problem) => {
      const old = byName.get(repo.alias)
      if (old && old.问题 === problem && scheduled) return
      progress.push({ '仓库 ID': old?.['仓库 ID'] || repo.path, 仓库: repo.alias, 已同步到: old?.已同步到 ?? '', 上次结果: '失败，已保留上次内容', 问题: problem, 时间: aiws.request.now })
    }
    const cursor = byName.get(repo.alias)
    const since = cursor?.已同步到 || ''
    let got
    try {
      const params = { resource: 'github', repo: repo.path }
      got = await aiws.buckyos.command('github.issues', since ? { ...params, since: new Date(Date.parse(since) - 60000).toISOString().slice(0, 19) + 'Z' } : params)
      if (since && got.id !== cursor['仓库 ID']) got = await aiws.buckyos.command('github.issues', params)
    } catch (error) {
      failed(clip(error.message, 400))
      continue
    }
    let added = 0
    let changed = 0
    let last = got.id === cursor?.['仓库 ID'] ? since : ''
    for (const issue of got.items) {
      if (issue.updated_at > last) last = issue.updated_at
      if (issue.pull || issue.body.includes(MARK)) continue
      const old = known.get(got.id + '#' + issue.number)
      const row = {
        '仓库 ID': got.id,
        编号: issue.number,
        标题: line(issue.title),
        'Issue 地址': issue.html_url,
        仓库: repo.alias,
        正文: clip(issue.body, 6000),
        'GitHub 状态': issue.state,
        作者: issue.author ?? '',
        更新时间: issue.updated_at,
      }
      if (old && ['标题', '正文', 'GitHub 状态', 'Issue 地址', '仓库'].every((name) => (old[name] ?? '') === row[name])) continue
      if (old) changed++
      else added++
      known.set(got.id + '#' + issue.number, row)
      issues.push(row)
    }
    const problem = got.truncated ? '这次没有读完，下次从断点继续。' : ''
    if (!last && !got.truncated) last = aiws.request.now.slice(0, 19) + 'Z'
    if (scheduled && !added && !changed && last === since && problem === (cursor?.问题 ?? '')) continue
    progress.push({
      '仓库 ID': got.id,
      仓库: repo.alias,
      已同步到: last,
      上次结果: '新增 ' + added + ' · 更新 ' + changed,
      问题: problem,
      时间: aiws.request.now,
    })
  }
  aiws.result.rows('inbox', 'inbox', dedupe(issues), { key: ['仓库 ID', '编号'], fields: inboxFields })
  aiws.result.rows('sync', 'sync', progress, { key: ['仓库 ID'], fields: syncFields })
}

function dedupe(rows) {
  return [...new Map(rows.map((row) => [row['仓库 ID'] + '#' + row.编号, row])).values()]
}
