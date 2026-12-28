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
  const gh = aiws.runtime('github')
  const cursors = new Map(aiws.input('sync').rows().map((row) => [row['仓库 ID'], row]))
  const byName = new Map([...cursors.values()].map((row) => [row.仓库, row]))
  const known = new Map(aiws.input('inbox').rows().map((row) => [row['仓库 ID'] + '#' + row.编号, row]))
  const issues = []
  const progress = []
  const signed = await ok(gh, 'login', {})
  for (const repo of config.repos) {
    const failed = (problem, id) => {
      const old = id ? cursors.get(id) : byName.get(repo.alias)
      if (old && old.问题 === problem && scheduled) return
      progress.push({ '仓库 ID': id || old?.['仓库 ID'] || repo.path, 仓库: repo.alias, 已同步到: old?.已同步到 ?? '', 上次结果: '失败，已保留上次内容', 问题: problem, 时间: aiws.request.now })
    }
    if (!signed) {
      failed('OOD1 上的 gh 未登录或登录已失效，请管理员处理。')
      continue
    }
    const seen = await gh.exec('repo', { repo: repo.path })
    if (seen.exit_code !== 0) {
      failed(why(seen))
      continue
    }
    const info = JSON.parse(seen.stdout)
    if (!info.hasIssuesEnabled) {
      failed('仓库关闭了 Issues。', info.id)
      continue
    }
    const cursor = cursors.get(info.id)
    const since = cursor?.已同步到 || ''
    const got = since ? await gh.exec('issues_since', { repo: repo.path, since: new Date(Date.parse(since) - 60000).toISOString().slice(0, 19) + 'Z' }) : await gh.exec('issues_open', { repo: repo.path })
    const read = jsonLines(got.stdout)
    let added = 0
    let changed = 0
    let last = since
    for (const issue of read) {
      if (issue.updated_at > last) last = issue.updated_at
      if (issue.pull || issue.body.includes(MARK)) continue
      const old = known.get(info.id + '#' + issue.number)
      const row = {
        '仓库 ID': info.id,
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
      known.set(info.id + '#' + issue.number, row)
      issues.push(row)
    }
    const incomplete = got.exit_code !== 0 || got.truncated
    const problem = got.exit_code !== 0 ? why(got) : got.truncated ? '这次没有读完，下次从断点继续。' : ''
    if (!last && !incomplete) last = aiws.request.now.slice(0, 19) + 'Z'
    if (scheduled && !added && !changed && last === since && problem === (cursor?.问题 ?? '')) continue
    progress.push({
      '仓库 ID': info.id,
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
