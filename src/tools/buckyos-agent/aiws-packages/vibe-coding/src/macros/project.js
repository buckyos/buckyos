async function run(aiws) {
  const policies = aiws.input('policy').rows()
  const [policy] = policies
  const config = configuration(aiws.input('repos').rows(), policies, true)
  if (!config.product) throw Error('请先保存产品主仓和入口分支。')
  const { mode, entry } = aiws.request.params
  const { alias: primary, path: repo, base } = config.product
  const version = config.versionId
  const prior = policy.项目预览 && JSON.parse(policy.项目预览)
  if (mode !== 'preview' && (!prior || prior.primary !== primary || prior.source !== repo || prior.base !== base ||
      prior.version !== version || prior.entry !== entry || !validSha(entry))) throw Error('产品主仓、分支或入口已变化，请重新预览。')
  const patch = { _id: policy._id }
  let project, status
  if (mode === 'sync') {
    if (!prior.repos?.length || prior.missing?.length) throw Error('请核对入口和仓库授权后重新预览。')
    const repos = prior.repos.filter((r) => r.role !== 'skip' || r.name === primary)
    const job = await projectTool(aiws, 'project', projectArgs(prior, 'sync', repos))
    if (!job.directory || job.runtime !== prior.runtime || job.missing?.length || job.repos.length !== repos.length ||
      repos.some((r) => !job.repos.some((a) => a.repo === r.repo && a.base === r.base && a.name === r.name && validSha(a.sha) && (!r.sha || a.sha === r.sha) && a.role === r.role)))
      throw Error('版本同步回执不完整，请核对设备上的目录。')
    project = { version, primary, entry, device: job.device, runtime: job.runtime, directory: job.directory, cwd: job.cwd, repos: job.repos, at: aiws.request.now }
    patch.版本目录 = JSON.stringify(project)
    patch.目录摘要 = projectSummary(project)
    patch.版本记录 = JSON.stringify([...config.history.filter((p) => p.version !== version), project])
    patch.项目预览 = ''
    status = '版本已同步'
  } else {
    const approved = mode === 'approve'
    if (approved && !prior.runtime) throw Error('请重新预览主仓入口并核对开发设备。')
    if (approved && prior.repos.length && !prior.missing?.length) throw Error('已核对准备入口，请直接同步版本。')
    const job = await projectTool(aiws, 'project', {
      mode: 'preview', primary, version, repos: [{ name: primary, repo, base, ...(approved ? { sha: entry } : {}) }], ...(approved ? { entry, resume: prior.runtime } : {}),
    })
    const source = job.repos?.find((r) => r.name === primary && r.repo === repo && r.base === base)
    if (!validSha(source?.sha) || (approved && source.sha !== entry)) throw Error('项目工具返回的主仓或入口提交不符。')
    if (approved && job.runtime !== prior.runtime) throw Error('开发设备已更换，请重新预览主仓入口。')
    if (job.approval && job.approval !== source.sha) throw Error('请重新核对入口来源。')
    project = {
      version, primary, source: repo, base, entry: source.sha, device: job.device, runtime: job.runtime,
      directory: job.directory, cwd: job.cwd, report: job.report, missing: job.missing || [], repos: job.approval ? [] : job.repos,
    }
    status = job.approval ? '待核准准备入口' : project.missing.length ? '缺少授权' : '已预览项目布局'
    patch.项目预览 = JSON.stringify(project)
  }
  aiws.result.rows('policy', 'policy', [patch], { fields: Object.keys(patch).filter((k) => k !== '_id') })
  record(aiws, { subject: repo + ' · ' + base, result: status, device: project.device,
    report: [projectSummary(project), project.report, project.missing?.length ? '缺少授权\n' + bullets(project.missing) : ''].filter(Boolean).join('\n\n') })
}
