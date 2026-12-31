async function run(aiws) {
  const now = aiws.request.now
  const known = new Map(rowsOf(aiws, 'issues').map((row) => [row.标识, row]))
  const issues = []
  const progress = []
  const repos = rowsOf(aiws, 'repos').filter((repo) => repo['同步 Issue'] && repo.地址)
  if (!repos.length) throw Error('没有勾选「同步 Issue」的仓库。')
  let calls = 60
  for (const [i, repo] of repos.entries()) {
    const since = repo.已同步到 || ''
    let offset = Number(repo.续读位置) || 0
    let latest = since
    let added = 0
    let changed = 0
    let problem = ''
    let more = true
    while (more && calls > repos.length - i - 1 && issues.length < 1500) {
      calls--
      let got
      try {
        got = await aiws.buckyos.command('github.issues', { resource: 'github', repo: pathOf(repo), offset, ...(since ? { since: new Date(Date.parse(since) - 60000).toISOString().slice(0, 19) + 'Z' } : {}) })
      } catch (error) {
        problem = clip(error.message, 400)
        break
      }
      for (const issue of got.items) {
        if (issue.updated_at > latest) latest = issue.updated_at
        if (issue.pull) continue
        const row = { 标识: got.id + '#' + issue.number, 标题: line(issue.title), 地址: issue.html_url, 仓库: repo.名称, 编号: issue.number, 状态: issue.state, 正文: clip(issue.body, 6000), 作者: issue.author ?? '', 更新时间: issue.updated_at }
        const old = known.get(row.标识)
        if (!old && issue.state !== 'open') continue
        if (old && ['标题', '状态', '正文'].every((name) => (old[name] ?? '') === row[name])) continue
        if (old) changed++
        else added++
        issues.push(row)
      }
      offset += got.items.length
      more = got.truncated && got.items.length > 0
    }
    const complete = !more && !problem
    progress.push({ _id: repo._id, 同步结果: problem ? '失败：' + problem : '新增 ' + added + '，更新 ' + changed + (complete ? '' : '，还没读完，请再同步一次'), 同步时间: now, 已同步到: complete ? latest || now : since, 续读位置: complete ? '' : String(offset) })
  }
  aiws.result.rows('issues', 'issues', issues, { key: ['标识'] })
  aiws.result.rows('repos', 'repos', progress, { fields: ['同步结果', '同步时间', '已同步到', '续读位置'] })
  record(aiws, { 操作: '同步 Issue', 结果: progress.some((repo) => repo.同步结果.startsWith('失败')) ? '有仓库失败' : issues.length + ' 条有变化', 报告: repos.map((repo, i) => repo.名称 + '：' + progress[i].同步结果).join('\n') })
}

function pathOf(repo) {
  const match = String(repo.地址).match(/^https:\/\/github\.com\/([^/\s@]+\/[^/\s@]+?)(?:\.git)?\/?$/)
  if (!match) throw Error(repo.名称 + ' 的地址应写成 https://github.com/组织/仓库。')
  return match[1]
}
