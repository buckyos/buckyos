async function taskRepositories(aiws, config, todo) {
  const legacy = todo?.project?.legacy && todo.project
  const siblings = legacy ? legacy.siblings : config.repos
  if (siblings.length > 40) throw Error('一次准备工作树最多支持 40 个仓库。')
  const hook = validateHook(legacy ? legacy.hook : aiws.input('policy').rows()[0].工作树脚本)
  const repos = []
  for (const { alias: name, path: repo, base } of siblings) {
    const branches = repo === todo?.repo.path ? [{ branch: todo.branch, head: todo.head || todo.base }] : []
    const { sha, artifact } = await aiws.buckyos.command('github.bundle', { resource: 'github', repo, base, branches })
    if (!validSha(sha) || !artifact) throw Error(repo + ' 未返回可用的提交包。')
    repos.push({ name, repo, base, sha, artifact })
  }
  return { repos, primary: (todo?.repo || config.primary).alias, ...(hook ? { hook } : {}) }
}
