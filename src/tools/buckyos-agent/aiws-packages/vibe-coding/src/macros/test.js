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
  const gh = aiws.runtime('github')
  const box = aiws.runtime('box')
  const after = { _id: id, CI: '', 提交: '', 校验: '', 签名: '', 依赖: '', 安装: '', 升级: '', 回归: '', 问题: '', 环境: box.info.name + ' · ' + SYSTEMS[box.info.os], 时间: aiws.request.now }
  const notes = []
  const problems = []
  await examine()
  after.问题 = problems.join('\n')
  after.结论 = problems.length ? '阻断' : '通过'
  aiws.result.rows('releases', 'releases', [after], { fields: ['CI', '提交', '校验', '签名', '依赖', '安装', '升级', '回归', '问题', '环境', '时间', '结论'] })
  record(aiws, { subject: line(row.版本) + ' · ' + row.平台, result: after.结论, device: after.环境, report: [...(problems.length ? ['### 问题', bullets(problems)] : []), ...notes].join('\n\n') || '安装、升级和回归均通过。' })

  async function examine() {
    if (!(await ok(gh, 'login', {}))) return problems.push('OOD1 上的 gh 未登录或登录已失效。')
    const seen = await gh.exec('build', { repo: repo.path, build })
    if (seen.exit_code !== 0) return problems.push('读不到 Actions 运行 ' + build + '。' + why(seen))
    const info = JSON.parse(seen.stdout)
    after.提交 = info.headSha
    after.CI = info.status === 'completed' ? info.conclusion : info.status
    notes.push(info.workflowName + '　' + info.url + '　' + info.headSha)
    if (after.CI !== 'success') return problems.push('CI 没有通过，结论是 ' + after.CI + '。')
    const got = await gh.exec('download', { repo: repo.path, build, artifact: row.产物 })
    if (got.exit_code !== 0) return problems.push('缺少产物 ' + row.产物 + '。' + why(got))
    const sums = await gh.exec('sums')
    after.校验 = sums.exit_code === 0 ? '一致' : '不一致'
    if (sums.exit_code !== 0) return problems.push('SHA256SUMS 核对失败。' + clip(sums.stderr || sums.stdout, 400))
    const files = (await must(gh, 'listed', {}, '读取校验清单')).split('\n').map((l) => l.replace(/^[0-9a-f]+\s+\*?/, '').trim())
    notes.push('```\n' + clip(sums.stdout, 2000) + '\n```')
    const version = await gh.exec('version')
    if (version.stdout.trim() !== line(row.版本)) return problems.push('产物版本是 ' + (version.stdout.trim() || '未知') + '，与 ' + row.版本 + ' 不一致。')
    const signed = []
    for (const name of files.filter((f) => /^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(f) && !/^(VERSION|release-test\.sh)$/.test(f)).slice(0, 20)) signed.push([name, await gh.exec('attest', { repo: repo.path, name })])
    const unsigned = signed.filter(([, r]) => r.exit_code !== 0)
    after.签名 = !signed.length ? '没有产物' : unsigned.length ? '未通过' : '通过'
    if (after.签名 !== '通过') problems.push('签名核验' + after.签名 + (unsigned.length ? '：' + unsigned.map(([name]) => name).join('、') : '') + '。')
    if (problems.length) return
    await must(gh, 'pack', {}, '打包产物')
    await must(box, 'claim', {}, '领取测试环境')
    await must(box, 'space', {}, '准备测试目录')
    await aiws.copy('github:out', 'box:in')
    await must(box, 'unpack', {}, '展开产物')
    for (const [part, name] of [['depends', '依赖'], ['install', '安装'], ['upgrade', '升级'], ['regress', '回归']]) {
      const r = await box.exec('try', { part })
      after[name] = r.exit_code === 0 ? '通过' : '失败'
      notes.push('### ' + name + '　' + after[name], '```\n' + clip((r.stdout + '\n' + r.stderr).trim().slice(-3000), 3000) + '\n```')
      if (r.exit_code === 0) continue
      problems.push(part === 'depends' ? '测试环境不满足产物的依赖。' + why(r) : name + '测试失败，退出码 ' + r.exit_code + '。')
      if (part === 'depends') break
    }
    const freed = await box.exec('release')
    if (freed.exit_code !== 0) problems.push('测试环境没有正常释放，请检查 hooks/release.sh。')
  }
}
