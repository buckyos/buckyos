async function run(aiws) {
  const repos = aiws.input('repos').rows()
  const policy = aiws.input('policy').rows()
  let result = '配置有效'
  let report
  try {
    const config = configuration(repos, policy)
    report = bullets([
      ...config.repos.map((r) => r.alias + '　' + r.url + ' → ' + r.base + (r === config.primary ? '　主 Issue' : '') + (r.sample ? '　样例，不会访问' : '')),
      ...(config.product ? ['产品主仓　' + config.product.path + ' → ' + config.product.base, '版本 ID　' + config.versionId,
        config.project ? projectSummary(config.project) : '请预览主仓入口并同步版本。'] : []),
      '自动同步 Issue　' + (config.auto ? '开启' : '关闭'),
      '交付　' + (config.draft ? '草稿 PR' : '普通 PR'),
    ])
    if (config.repos.every((r) => r.sample)) report += '\n\n现在只有样例仓库。添加自己的仓库后再检查 OOD1。'
  } catch (error) {
    result = '需要修改'
    report = error.message
  }
  record(aiws, { subject: '仓库和策略', result, report })
}
