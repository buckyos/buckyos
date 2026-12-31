async function run(aiws) {
  const task = byId(aiws, 'tasks', aiws.request.params.task, '任务')
  if (!task.英文名) throw Error('请先给任务填写英文名，它用于目录和分支。')
  const repos = rowsOf(aiws, 'repos').filter((repo) => repo.布局 !== '不参与开发')
  const listed = repos.map((repo) => ({ name: repo.名称, role: repo.主仓 ? 'main' : repo.布局 === '子模块' ? 'submodule' : 'sibling', ...(repo.目标分支 && repo.布局 !== '子模块' ? { base: repo.目标分支 } : {}), ...(repo.目录 ? { path: repo.目录 } : {}) }))
  if (listed.filter((repo) => repo.role === 'main').length !== 1) throw Error('请在仓库表里勾选一个主仓。')
  const files = rowsOf(aiws, 'files').filter((file) => file.清单名).map((file) => ({ name: file.清单名, repo: file.仓库, path: file.放到, required: Boolean(file.必需) }))
  const branch = task.分支 || 'feature/' + slugOf(task.版本) + '/' + task.英文名
  const done = await onDevice(aiws, 'setup', { dir: slugOf(task.版本) + '/' + task.英文名, branch, repos: listed, files })
  const kept = done.repos.every((repo) => repo.reused)
  const guide = done.guide.map((one) => '### ' + one.path + '\n\n' + one.text).join('\n\n')
  const env = done.missing.length ? '缺少私有文件：' + done.missing.join('、') : kept ? '沿用原有目录' : '已准备'
  aiws.result.rows('tasks', 'tasks', [{ _id: task._id, Runtime: aiws.request.params.runtime, 目录: done.dir, 分支: done.branch, 环境: env, 'Agent 说明': clip(guide, 8000), 仓库清单: done.repos }], { fields: ['Runtime', '目录', '分支', '环境', 'Agent 说明', '仓库清单'] })
  record(aiws, task, { 操作: '准备环境', 对象: task.名称, 结果: env, 设备: aiws.request.params.runtime, 报告: [
    '目录：' + done.dir, '分支：' + done.branch,
    ...done.repos.map((repo) => '- ' + repo.name + '　' + repo.dir + '　' + repo.head.slice(0, 12) + (repo.reused ? '　沿用' : '')),
    ...done.files.map((file) => '- 私有文件 ' + file.name + '　' + file.repo + '/' + file.path + '　' + { placed: '已放好', kept: '保留原文件', missing: '设备上没有' }[file.state]),
  ].join('\n') })
}

function slugOf(text) {
  const slug = String(text).trim().toLowerCase().replace(/[^a-z0-9._-]+/g, '-').replace(/^[^a-z0-9]+|[^a-z0-9]+$/g, '')
  if (slug) return slug.slice(0, 60)
  let n = 5381
  for (const c of String(text)) n = (Math.imul(n, 33) ^ c.codePointAt(0)) >>> 0
  return 'version-' + n.toString(36)
}
