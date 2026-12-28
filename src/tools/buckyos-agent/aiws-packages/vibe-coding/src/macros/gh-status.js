async function run(aiws) {
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const gh = aiws.runtime('github')
  const common = { 设备: gh.info.name, 检查时间: aiws.request.now, 发布版本: String(aiws.request.release?.version ?? ''), 账号: '', 'gh 版本': '' }
  const rows = config.repos.map((r) => ({ 仓库: r.alias, 地址: r.path, 目标分支: r.base, '仓库 ID': '', 目标分支提交: '', 仓库权限: '', 写权限: '', ...common }))
  const all = (状态, 问题) => rows.forEach((row) => Object.assign(row, { 状态, 问题 }))
  const version = await gh.exec('gh_version')
  const git = await gh.exec('git_version')
  common['gh 版本'] = line(version.stdout.split('\n')[0].replace(/^gh version /, ''), 60)
  rows.forEach((row) => (row['gh 版本'] = common['gh 版本']))
  if (version.exit_code !== 0 || git.exit_code !== 0) all('缺工具', 'OOD1 上缺少 ' + (version.exit_code !== 0 ? 'gh' : 'git') + '，请管理员安装。')
  else if (!(await ok(gh, 'login', {}))) all('未登录', '请管理员在 OOD1 的执行账号下运行 gh auth login。')
  else {
    const who = await gh.exec('account')
    const account = who.exit_code === 0 ? who.stdout.trim() : ''
    rows.forEach((row) => (row.账号 = account))
    if (!account) all('账号未知', why(who))
    else if (config.account && config.account.toLowerCase() !== account.toLowerCase()) all('账号不符', 'OOD1 登录的是 ' + account + '，配置要求 ' + config.account + '。')
    else for (const [i, repo] of config.repos.entries()) await inspect(gh, repo, rows[i], repo === config.primary)
  }
  aiws.result.rows('checks', 'checks', rows, { key: ['仓库'] })
  const bad = rows.filter((row) => row.状态 !== '正常')
  record(aiws, {
    subject: config.repos.map((r) => r.alias).join('、'),
    result: bad.length ? bad.length + ' 个仓库有问题' : '全部正常',
    report: bullets(rows.map((row) => row.仓库 + '　' + row.状态 + (row.问题 ? '　' + row.问题 : '　' + row.目标分支 + ' ' + row.目标分支提交.slice(0, 12)))),
    device: gh.info.name,
  })
}

async function inspect(gh, repo, row, primary) {
  const seen = await gh.exec('repo', { repo: repo.path })
  if (seen.exit_code !== 0) return Object.assign(row, { 状态: '仓库不可见', 问题: why(seen) })
  const info = JSON.parse(seen.stdout)
  row['仓库 ID'] = info.id
  row.仓库权限 = info.viewerPermission || 'NONE'
  const writable = ['WRITE', 'MAINTAIN', 'ADMIN'].includes(row.仓库权限)
  row.写权限 = writable ? '待验证' : '无'
  if (info.nameWithOwner.toLowerCase() !== repo.path.toLowerCase()) return Object.assign(row, { 状态: '地址已变', 问题: '仓库现在是 ' + info.nameWithOwner + '，请更新地址。' })
  if (info.isArchived) return Object.assign(row, { 状态: '已归档', 问题: '归档的仓库不能写入。' })
  const head = await gh.exec('branch', { repo: repo.path, branch: repo.base })
  if (head.exit_code !== 0 || !validSha(head.stdout.trim()))
    return Object.assign(row, { 状态: '分支不存在', 问题: '找不到目标分支 ' + repo.base + '。仓库的默认分支是 ' + (info.defaultBranchRef?.name ?? '未知') + '。' })
  row.目标分支提交 = head.stdout.trim()
  if (primary && !info.hasIssuesEnabled) return Object.assign(row, { 状态: '不能交付', 问题: '主 Issue 仓库关闭了 Issues，请在 GitHub 打开或换一个主仓库。' })
  const missing = []
  for (const [action, name] of [['can_issues', 'Issue'], ['can_pulls', 'PR'], ['can_actions', 'Actions']]) {
    if (action === 'can_issues' && !info.hasIssuesEnabled) continue
    if (!(await ok(gh, action, { repo: repo.path }))) missing.push(name)
  }
  if (missing.length) return Object.assign(row, { 状态: '读取受限', 问题: '读不到 ' + missing.join('、') + '。' })
  Object.assign(row, writable ? { 状态: '正常', 问题: '' } : { 状态: '只读', 问题: '账号没有写入权限，不能推送和创建 PR。' })
}
