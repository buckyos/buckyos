function resumeAt(cursor, repo) {
  if (!cursor?.续读位置) return
  try {
    const next = JSON.parse(cursor.续读位置)
    if (next.path === repo.path && Number.isSafeInteger(next.offset) && next.offset > 0 && Number.isFinite(Date.parse(next.latest))) return next
  } catch {
    return undefined
  }
}

async function run(aiws) {
  const scheduled = Boolean(aiws.request.trigger?.schedule)
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const inboxFields = ['仓库 ID', '编号', '标题', 'Issue 地址', '仓库', '正文', 'GitHub 状态', '作者', '更新时间']
  const syncFields = ['仓库 ID', '仓库', '已同步到', '续读位置', '上次结果', '问题', '时间']
  const byName = new Map()
  for (const row of aiws.input('sync').rows()) {
    if (Date.parse(byName.get(row.仓库)?.时间) > Date.parse(row.时间)) continue
    byName.set(row.仓库, row)
  }
  const known = new Map(aiws.input('inbox').rows().map((row) => [row['仓库 ID'] + '#' + row.编号, row]))
  const issues = new Map()
  const progress = []
  const encoder = new TextEncoder()
  let bytes = 0
  const full = () => bytes >= 4 * 1024 * 1024 || issues.size >= 2000
  let calls = 100
  const repos = scheduled && !config.auto ? [] : config.repos
  for (const [index, repo] of repos.entries()) {
    const cursor = byName.get(repo.alias)
    const resume = resumeAt(cursor, repo)
    let id = cursor?.['仓库 ID'] || repo.path
    let since = cursor?.问题 === '这次没有读完，下次从断点继续。' ? '' : cursor?.已同步到 || ''
    let offset = resume?.offset ?? 0
    let latest = resume?.latest || since
    let added = 0
    let changed = 0
    let problem = ''
    let complete = false
    const reserve = repos.length - index - 1
    while (calls > reserve && !full()) {
      let got
      try {
        const args = { resource: 'github', repo: repo.path, offset }
        if (since) args.since = new Date(Date.parse(since) - 60000).toISOString().slice(0, 19) + 'Z'
        calls--
        got = await aiws.buckyos.command('github.issues', args)
        if (got.truncated && !got.items.length) throw Error('GitHub 未返回可续读的条目。')
      } catch (error) {
        problem = clip(error.message, 400)
        break
      }
      if (got.id !== id && (offset || since)) {
        if (added || changed) throw Error(repo.alias + ' 在同步期间更换了仓库，请重新同步。')
        id = got.id
        since = latest = ''
        offset = 0
        continue
      }
      id = got.id
      const end = offset + got.items.length
      for (const issue of got.items) {
        if (issue.updated_at > latest) latest = issue.updated_at
        offset++
        if (issue.pull || issue.body.includes(MARK)) continue
        const key = id + '#' + issue.number
        const old = known.get(key)
        const row = {
          '仓库 ID': id,
          编号: issue.number,
          标题: line(issue.title),
          'Issue 地址': issue.html_url,
          仓库: repo.alias,
          正文: clip(issue.body, 6000),
          'GitHub 状态': issue.state,
          作者: issue.author ?? '',
          更新时间: issue.updated_at,
        }
        if (old && ['标题', '正文', 'GitHub 状态', 'Issue 地址', '仓库', '作者'].every((name) => (old[name] ?? '') === row[name])) continue
        if (!issues.has(key)) {
          if (old) changed++
          else added++
        }
        known.set(key, row)
        issues.set(key, row)
        bytes += encoder.encode(JSON.stringify(row)).length
        if (full()) break
      }
      if (!got.truncated && offset === end) {
        complete = true
        break
      }
    }
    const last = complete ? latest || aiws.request.now.slice(0, 19) + 'Z' : since
    const next = !complete && offset ? JSON.stringify({ path: repo.path, offset, latest }) : ''
    const result = problem && !added && !changed ? '失败，已保留上次内容' : '新增 ' + added + ' · 更新 ' + changed
    if (!complete && !problem) problem = '尚未读完，请再次同步 Issue 继续。'
    if (scheduled && cursor && id === cursor['仓库 ID'] && !added && !changed && last === cursor.已同步到 && next === (cursor.续读位置 || '') && problem === (cursor.问题 || '')) continue
    progress.push({ '仓库 ID': id, 仓库: repo.alias, 已同步到: last, 续读位置: next, 上次结果: result, 问题: problem, 时间: aiws.request.now })
  }
  aiws.result.rows('inbox', 'inbox', [...issues.values()], { key: ['仓库 ID', '编号'], fields: inboxFields })
  aiws.result.rows('sync', 'sync', progress, { key: ['仓库 ID'], fields: syncFields })
}
