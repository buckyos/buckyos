async function run(aiws) {
  const [policy] = aiws.input('policy').rows()
  const version = line(policy?.版本)
  const builds = aiws.input('releases').rows().filter((row) => row.样例 !== true && line(row.版本) === version)
  const missing = []
  if (!version) missing.push('「同步与交付」没有填写版本。')
  for (const os of Object.values(SYSTEMS)) {
    const rows = builds.filter((row) => SYSTEMS[platform(row.平台)] === os && row.平台)
    if (!rows.length) missing.push('缺少 ' + os + ' 的候选构建。')
    for (const row of rows) if (row.结论 !== '通过') missing.push(os + '　' + (row.产物 || '未填写产物') + '　' + (row.结论 ? '发布测试' + row.结论 : '还没有运行发布测试') + '。')
  }
  const shas = new Map()
  for (const row of builds.filter((b) => b.提交)) shas.set(row.仓库, new Set([...(shas.get(row.仓库) ?? []), row.提交]))
  for (const [repo, set] of shas) if (set.size > 1) missing.push(repo + ' 的各平台产物来自不同的提交。')
  const deliveries = aiws.input('deliveries').rows().filter((row) => row.验收 === '通过')
  const pulls = aiws.input('pulls').rows()
  for (const row of deliveries) if (row.交付状态 !== '已交付') missing.push('「' + row.需求标题 + '」还没有完成交付。')
  const open = aiws.input('items').rows().filter((row) => row.类型 === '需求' && row.样例 !== true && row.关闭 !== true && row.阶段 !== '已交付')
  const report = [
    '## ' + (version || '未命名版本') + ' 交付清单',
    ...(missing.length ? ['### 阻断', bullets(missing)] : ['各项齐备。由人决定是否交给运维工作区，这里没有部署。']),
    '### 产物',
    builds.length ? bullets(builds.map((row) => row.平台 + '　' + row.产物 + '　CI ' + (row.CI || '未知') + '　校验' + (row.校验 || '未知') + '　签名' + (row.签名 || '未知') + '　' + String(row.提交 ?? '').slice(0, 12))) : '没有。',
    '### 测试',
    builds.length ? bullets(builds.map((row) => row.平台 + '　依赖' + (row.依赖 || '未测') + '　安装' + (row.安装 || '未测') + '　升级' + (row.升级 || '未测') + '　回归' + (row.回归 || '未测') + '　' + (row.环境 ?? ''))) : '没有。',
    '### 已交付的需求',
    deliveries.length ? deliveries.map((row) => '- ' + row.需求标题 + '　' + (row['主 Issue'] || '没有主 Issue') + pulls.filter((p) => p.交付标识 === row.交付标识).map((p) => '\n  - ' + p['PR 地址']).join('')).join('\n') : '没有。',
    ...(open.length ? ['### 遗留', bullets(open.map((row) => row.编号 + '　' + row.标题 + '　' + row.阶段))] : []),
  ].join('\n\n')
  record(aiws, { subject: version || '未命名版本', result: missing.length ? missing.length + ' 项阻断' : '齐备', report })
}
