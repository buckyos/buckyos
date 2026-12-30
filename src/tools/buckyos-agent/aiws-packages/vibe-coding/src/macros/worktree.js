function taskRepositories(aiws, config, todo) {
  const legacy = todo?.project?.legacy && todo.project
  const siblings = legacy ? legacy.siblings : config.repos
  if (siblings.length > 40) throw Error('一次准备工作树最多支持 40 个仓库。')
  const hook = validateHook(legacy ? legacy.hook : aiws.input('policy').rows()[0].工作树脚本)
  const repos = siblings.map(({ alias: name, path: repo, base }) => ({ name, repo, base }))
  return { repos, primary: (todo?.repo || config.primary).alias, ...(hook ? { hook } : {}) }
}
