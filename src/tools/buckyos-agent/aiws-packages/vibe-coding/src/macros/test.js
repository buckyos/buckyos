async function run(aiws) {
  const { release: id, os } = aiws.request.params
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const row = aiws.input('releases').rows().find((r) => r._id === id)
  if (!row) throw Error('找不到这个候选构建，请刷新后重试。')
  if (row.样例 === true) throw Error('这是样例。请先填写自己的候选构建。')
  if (!row.平台 || platform(row.平台) !== os) throw Error('这个产物要在 ' + (SYSTEMS[platform(row.平台)] ?? row.平台) + ' 上测试，请重新选择设备。')
  const repo = config.byName.get(String(row.仓库 ?? '').toLowerCase())
  if (!repo) throw Error('请先在工作区配置仓库 ' + row.仓库 + '。')
  const build = row['Actions 运行']
  if (!Number.isInteger(build) || !row.产物) throw Error('请填写 Actions 运行编号和产物名称。')
  const after = { _id: id, CI: '', 提交: '', 校验: '', 签名: '', 依赖: '', 安装: '', 升级: '', 回归: '', 问题: '', 环境: '', 时间: aiws.request.now }
  const notes = []
  const problems = []
  const candidate = await aiws.buckyos.command('github.candidate', { resource: 'github', repo: repo.path, build, artifact: row.产物, version: line(row.版本) })
  after.CI = candidate.ci
  after.提交 = candidate.sha
  after.校验 = candidate.checksum ? '一致' : '不一致'
  after.签名 = candidate.signed ? '通过' : '未通过'
  notes.push(candidate.report)
  if (candidate.ci !== 'success' || !candidate.checksum || !candidate.signed || !candidate.artifact || !validSha(candidate.sha)) {
    problems.push(candidate.report || '候选构建未通过检查。')
  } else {
    const copied = await aiws.buckyos.command('file.copy', { resource: 'candidate', sha256: candidate.artifact.sha256 })
    if (copied.state !== 'completed' || copied.sha256 !== candidate.artifact.sha256) throw Error('候选构建复制尚未核实，不能开始测试。')
    notes.push('已复制 ' + copied.size + ' 字节　SHA-256 ' + copied.sha256)
    const job = await projectTool(aiws, 'test', { os, artifact: candidate.artifact }, 'box')
    after.环境 = job.device + ' · ' + SYSTEMS[os]
    notes.push(job.report)
    for (const [part, name] of [['depends', '依赖'], ['install', '安装'], ['upgrade', '升级'], ['regress', '回归']]) {
      after[name] = job[part] === true ? '通过' : job[part] === false ? '失败' : ''
      if (job[part] !== true) problems.push(name + '测试没有通过。')
    }
    if (problems.length) problems.push(clip(job.report, 2000))
  }
  after.问题 = problems.join('\n')
  after.结论 = problems.length ? '阻断' : '通过'
  aiws.result.rows('releases', 'releases', [after], { fields: ['CI', '提交', '校验', '签名', '依赖', '安装', '升级', '回归', '问题', '环境', '时间', '结论'] })
  record(aiws, { subject: line(row.版本) + ' · ' + row.平台, result: after.结论, device: after.环境, report: [...(problems.length ? ['### 问题', bullets(problems)] : []), ...notes].join('\n\n') || '安装、升级和回归均通过。' })
}
