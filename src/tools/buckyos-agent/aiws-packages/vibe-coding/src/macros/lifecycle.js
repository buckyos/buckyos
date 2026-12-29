async function run(aiws) {
  const { todo: id, mode } = aiws.request.params
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const rows = aiws.input('plan').rows()
  const row = rows.find((one) => one._id === id && !one.样例)
  if (!row) throw Error('请先选择一个开发任务。')
  const [todo] = readPlan(config, [row], rows)
  const p = todo.project
  if (!p?.task || p.reclaimed) throw Error('没有可管理的版本任务目录。')
  if (mode === 'reclaim' && (!todo.done || !p.inspected)) throw Error('只可回收已完成且检查过的目录。')
  if (mode !== 'inspect') {
    if (todo.row.未提交 || todo.writes.some((r) => r.pending)) throw Error('请先保留本机文件并收回所有提交。')
    for (const r of todo.writes) await getBundle(aiws, r, [{ branch: r.branch, head: r.head || r.sha }])
  }
  const job = await aiws.buckyos.command('coding.project', projectArgs({ ...p, handoff: false }, mode, todo.repos))
  if (job.runtime !== p.runtime) throw Error('请先在原设备核实本地状态。')
  const next = { ...p, inspected: true, handoff: p.handoff || mode === 'handoff', reclaimed: mode === 'reclaim' }
  const status = { inspect: '已检查', handoff: '已交接', reclaim: '已回收' }[mode]
  const report = [status, job.directory, job.bytes == null ? '' : job.bytes + ' 字节', job.report,
    ...job.repos.map((r) => [r.repo, r.head, r.dirty ? r.dirty + ' 个未提交文件' : '', r.report].filter(Boolean).join('　'))].filter(Boolean).join('\n')
  aiws.result.rows('plan', 'plan', [{ _id: id, 项目基线: JSON.stringify(next), 任务目录: report }], { fields: ['项目基线', '任务目录'] })
  record(aiws, { subject: todo.title, need: todo.need, result: status, device: job.device, report })
}
