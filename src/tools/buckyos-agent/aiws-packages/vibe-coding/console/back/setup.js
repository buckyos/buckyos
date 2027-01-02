async function run(aiws) {
  const task = byId(aiws, 'tasks', aiws.request.params.task, '任务')
  if (!task.英文名) throw Error('请先给任务填写英文名，它用于目录和分支。')
  const own = rowsOf(aiws, 'versions').find((version) => version.标识 === task.版本)?.目标分支
  const repos = rowsOf(aiws, 'repos').filter((repo) => repo.布局 !== '不参与开发').map((repo) => {
    const base = (repo.主仓 && own) || repo.目标分支
    return { name: repo.名称, role: repo.主仓 ? 'main' : repo.布局 === '子模块' ? 'submodule' : 'sibling', ...(base && repo.布局 !== '子模块' ? { base } : {}), ...(repo.目录 ? { path: repo.目录 } : {}) }
  })
  const main = repos.filter((repo) => repo.role === 'main')
  if (main.length !== 1) throw Error('请在仓库表里勾选一个主仓。')
  const subject = task.PR || task.提交 ? { repo: task.对象仓库 || main[0].name, ...(task.提交 ? { commit: task.提交 } : {}), ...(task.PR ? { pull: task.PR } : {}) } : null
  if (subject && !repos.some((repo) => repo.name === subject.repo && repo.role !== 'submodule')) throw Error('要检查的仓库 ' + subject.repo + ' 没有参与开发，请在仓库表里改它的布局。')
  // a review and a test look at one commit; the others work on a branch of their own
  const branch = ['Review', '测试'].includes(task.类型) ? null : task.分支 || 'feature/' + slugOf(task.版本) + '/' + task.英文名
  const done = await onDevice(aiws, 'setup', {
    ...common(aiws, task), dir: slugOf(task.版本) + '/' + task.英文名, branch, adopt: Boolean(task.分支), repos,
    ...(subject ? { subject } : {}), ...(task.候选包 ? { package: { name: task.候选包, ...(task.包摘要 ? { sha256: task.包摘要 } : {}) } } : {}),
  })
  const guide = done.guide.map((one) => '### ' + one.path + '\n\n' + one.text).join('\n\n')
  const failed = done.prepared.find((step) => !step.ok)
  const env = done.missing.length ? '缺少私有文件：' + done.missing.join('、') : failed ? '要重新准备，' + failed.repo + ' 的 ' + line(failed.command, 80) + ' 没有成功' : done.repos.some((repo) => repo.moved) ? '已换到新的提交' : done.repos.every((repo) => repo.reused) ? '沿用原有目录' : '已准备'
  const looked = done.repos.find((repo) => repo.name === (subject?.repo ?? main[0].name))
  // where the branch started, and where GitHub shows what it changed once it is pushed
  const base = String(looked.base ?? '').replace(/^origin\//, '')
  const home = rowsOf(aiws, 'repos').find((repo) => repo.名称 === looked.name)?.地址?.replace(/(\.git)?\/?$/, '')
  const modes = { change: '修改代码', report: '只产出报告' }
  aiws.result.rows('tasks', 'tasks', [{
    _id: task._id, 所在设备: done.host, 机器编号: aiws.request.params.runtime, 目录: done.dir, 分支: done.branch ?? '', 当前提交: looked.head, 包摘要: done.package?.sha256 ?? '', 环境: env, 'Agent 说明': clip(guide, 8000), 仓库清单: done.repos,
    基线: done.branch ? base : '', '在 GitHub 上对比': done.branch && home && base && base !== 'HEAD' ? home + '/compare/' + base + '...' + done.branch : '',
    执行命令: Object.entries(done.agents ?? {}).flatMap(([name, lines]) => Object.entries(lines).map(([mode, text]) => name + '（' + (modes[mode] ?? mode) + '）：' + text)).join('\n'),
    ...branchOf({ ...task, 分支: done.branch, 仓库清单: done.repos }, done.repos),
  }], { fields: ['所在设备', '机器编号', '目录', '分支', '当前提交', '包摘要', '环境', 'Agent 说明', '仓库清单', '基线', '在 GitHub 上对比', '执行命令', '提交数', '推送'] })
  record(aiws, { ...ofTask(task), 操作: '准备环境', 对象: task.名称, 结果: env, 设备: done.host, 报告: [
    '设备：' + done.host + '（' + done.system + '）', '目录：' + done.dir, done.branch ? '分支：' + done.branch : '检查的对象：' + subjectOf({ ...task, 仓库清单: done.repos, 当前提交: looked.head }),
    ...(done.package ? ['候选包：' + done.package.name + '　sha256 ' + done.package.sha256] : []),
    ...done.repos.map((repo) => '- ' + repo.name + '　' + repo.dir + '　' + repo.head.slice(0, 12) + '　基线 ' + repo.base + (repo.base_commit ? ' ' + repo.base_commit.slice(0, 12) : '') + (repo.reused ? '　沿用' : '') + (repo.note ? '　' + repo.note : '')),
    ...done.files.map((file) => '- 私有文件 ' + file.name + '　' + file.repo + '/' + file.path + '　' + { placed: '已放好', kept: '保留原文件', missing: '这台机器上没有' }[file.state]),
    ...done.prepared.map((step) => '- ' + step.repo + '　' + step.command + '　' + (step.ok ? '已完成' : '没有成功\n' + step.output)),
  ].join('\n') })
}

function slugOf(text) {
  const slug = String(text).trim().toLowerCase().replace(/[^a-z0-9._-]+/g, '-').replace(/^[^a-z0-9]+|[^a-z0-9]+$/g, '')
  if (slug) return slug.slice(0, 60)
  let n = 5381
  for (const c of String(text)) n = (Math.imul(n, 33) ^ c.codePointAt(0)) >>> 0
  return 'version-' + n.toString(36)
}
