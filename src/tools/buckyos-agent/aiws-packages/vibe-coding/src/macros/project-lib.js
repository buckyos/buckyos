function projectArgs(project, mode, repos = project.repos) {
  const { version, primary, entry, task, worktree, description, runtime } = project
  return {
    resource: 'dev', mode, version, primary, entry,
    ...(project.cwd && mode !== 'plan' ? { start: project.cwd } : {}),
    ...(task ? { task, worktree, description } : {}),
    ...(runtime && !project.handoff ? { resume: runtime } : {}),
    repos: repos.map(({ name, repo, base, sha, role, branch, head, artifact }) => ({
      name, repo, base, sha, role,
      ...(role === 'write' && branch ? { branch, head: head || sha } : {}),
      ...(artifact ? { artifact } : {}),
    })),
  }
}

async function getBundle(aiws, r, branches = []) {
  const { repo, base } = r
  const result = await aiws.buckyos.command('github.bundle', {
    resource: 'github', repo, base, branches, ...(r.sha ? { sha: r.sha } : {}),
  })
  if (!validSha(result.sha) || (r.sha && result.sha !== r.sha) || !result.artifact)
    throw Error(repo + ' 的提交包与所选版本不一致。')
  return { ...r, sha: result.sha, artifact: result.artifact }
}

function selectedVersion(aiws, config) {
  const [policy] = aiws.input('policy').rows()
  if (aiws.request.params.project !== policy._id || !config.project || projectSummary(config.project) !== policy.目录摘要)
    throw Error('请先在「工作区配置」准备当前版本并确认启动目录。')
  return config.project
}

async function versionAnalysis(aiws, tool, prompt) {
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  if (!config.product) return consult(aiws, tool, prompt)
  const project = selectedVersion(aiws, config)
  const context = projectSummary(project)
  const job = await aiws.buckyos.command('coding.project', {
    ...projectArgs(project, 'analyze'), tool, prompt: prompt + '\n\n## 只读版本目录\n' + context,
  })
  if (job.runtime !== project.runtime || job.directory !== project.directory) throw Error('版本目录或执行设备已更换，请重新确认。')
  return { ...job, answer: answerOf(job.text), context }
}
