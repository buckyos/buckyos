async function run(aiws) {
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const item = theItem(aiws, aiws.request.params.need, '需求')
  const all = aiws.input('plan').rows()
  const items = readPlan(config, planOf(all, item._id), all)
  const ready = items.filter((todo) => todo.head)
  if (!ready.length) throw Error('还没有收回的提交，先执行至少一项 TODO。')
  const doc = docOf(aiws, item)
  const complete = items.every((todo) => todo.done && todo.head)
  const gh = aiws.runtime('github')
  const dv = aiws.runtime('dv')
  const groups = Map.groupBy(ready, (todo) => todo.repo.alias)
  const lines = []
  const problems = []
  const rooms = []
  let conflict = false
  await must(dv, 'claim', {}, '领取 DV 环境')
  for (const todos of groups.values()) {
    const { repo } = todos[0]
    const { slug, alias: name } = repo
    const base = await must(gh, 'base_sha', { slug, branch: repo.base }, '读取 ' + repo.alias + ' 的基线')
    await carry(aiws, gh, dv, 'dv', { slug, ref: 'refs/aiws/base/' + repo.base, branch: repo.base, sha: base })
    await must(dv, 'open', { slug, name, sha: base }, '建立临时集成分支')
    rooms.push({ slug, name })
    lines.push('### ' + repo.path, '- ' + repo.base + '　' + base)
    for (const todo of todos) {
      const head = await must(gh, 'head_sha', { slug, branch: todo.branch }, '读取 ' + todo.branch)
      if (head !== todo.head) throw Error('「' + todo.title + '」的提交与受管仓库不一致，请核对后再验证。')
      await carry(aiws, gh, dv, 'dv', { slug, ref: 'refs/heads/' + todo.branch, branch: todo.branch, sha: head })
      lines.push('- ' + todo.branch + '　' + head)
      const merged = await dv.exec('merge', { name, sha: head, author: config.author, email: config.email })
      if (merged.exit_code === 0) continue
      const files = (await dv.exec('conflicts', { name })).stdout.trim()
      problems.push(repo.alias + ' · ' + todo.branch + ' 合并冲突' + (files ? '\n' + bullets(files.split('\n').slice(0, 20)) : '。' + clip(merged.stderr || merged.stdout, 400)))
      conflict = true
      break
    }
    if (!conflict) lines.push('- 组合后　' + (await must(dv, 'head', { name }, '读取组合版本')))
  }
  let ran = 0
  const execute = async (has, action, name, title) => {
    if (!(await ok(dv, has, { name }))) return
    ran++
    const r = await dv.exec(action, { name })
    lines.push('### ' + title + '　' + (r.exit_code === 0 ? '通过' : '退出码 ' + r.exit_code), '```\n' + clip((r.stdout + '\n' + r.stderr).trim().slice(-4000), 4000) + '\n```')
    if (r.exit_code !== 0) problems.push(title + ' 没有通过，退出码 ' + r.exit_code + '。')
  }
  if (!conflict) {
    for (const { name } of rooms) await execute('has_check', 'check', name, name + ' · .aiws/verify.sh')
    const joint = rooms.find(({ name }) => name === config.primary.alias) ?? rooms[0]
    await execute('has_joint', 'joint', joint.name, joint.name + ' · .aiws/integration.sh')
    if (!ran) problems.push('各仓库都没有 .aiws/verify.sh 或 .aiws/integration.sh，没有可运行的验证。')
  }
  for (const { slug, name } of rooms) await dv.exec('close', { slug, name })
  const released = await dv.exec('release', {})
  if (released.exit_code !== 0) lines.push('DV 环境没有正常释放，请检查 hooks/release.sh。' + clip(released.stderr, 400))
  const result = conflict ? '冲突' : problems.length ? '失败' : '通过'
  const report = [...(problems.length ? ['### 问题', problems.join('\n')] : []), ...lines, '### 验收条件', clip(doc, 6000)].join('\n')
  const device = dv.info.name + ' · ' + SYSTEMS[dv.info.os]
  aiws.result.rows(
    'verify',
    'verify',
    [{ 运行: aiws.request.run_id, 需求: item._id, 结论: result, 最终组合: complete, 版本: versions(items), 版本摘要: accepted(items, doc), 环境: device, 报告: clip(report, 20000), 时间: aiws.request.now }],
    { key: ['运行'] },
  )
  aiws.result.rows('items', 'items', [{ _id: item._id, 阶段: complete && result === '通过' ? '待验收' : '开发中' }], { fields: ['阶段'] })
  record(aiws, { subject: item.编号 + ' · ' + item.标题, need: item._id, result: result + (complete ? '' : ' · 试跑'), device, report })
}
