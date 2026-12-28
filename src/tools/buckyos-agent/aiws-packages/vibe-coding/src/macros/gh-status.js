async function run(aiws) {
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const rows = []
  for (const repo of config.repos) {
    const { device, account, version, info, base_sha, missing, problem } = await aiws.buckyos.command('github.status', { resource: 'github', repo: repo.path, base: repo.base })
    const permission = info?.viewerPermission || 'NONE'
    const writable = ['WRITE', 'MAINTAIN', 'ADMIN'].includes(permission)
    function status() {
      if (problem === 'no_tools') return ['缺工具', 'OOD1 上缺少 GitHub 工具。']
      if (problem === 'login') return ['未登录', '请管理员在 OOD1 检查 GitHub 登录。']
      if (problem === 'account') return ['账号未知', '无法读取执行账号。']
      if (!info) return ['仓库不可见', '请核对仓库地址和执行账号的权限。']
      if (info.nameWithOwner.toLowerCase() !== repo.path.toLowerCase()) return ['地址已变', '仓库现在是 ' + info.nameWithOwner + '，请更新地址。']
      if (info.isArchived) return ['已归档', '归档的仓库不能写入。']
      if (!validSha(base_sha)) return ['分支不存在', '找不到目标分支 ' + repo.base + '。仓库的默认分支是 ' + (info.defaultBranchRef?.name ?? '未知') + '。']
      if (repo === config.primary && !info.hasIssuesEnabled) return ['不能交付', '主 Issue 仓库关闭了 Issues，请在 GitHub 打开或换一个主仓库。']
      if (missing.length) return ['读取受限', '读不到 ' + missing.join('、') + '。']
      return writable ? ['正常', ''] : ['只读', '账号没有写入权限，不能推送和创建 PR。']
    }
    const [状态, 问题] = status()
    rows.push({
      仓库: repo.alias, 地址: repo.path, 目标分支: repo.base, '仓库 ID': info?.id ?? '', 目标分支提交: base_sha ?? '',
      仓库权限: permission, 写权限: writable ? '待验证' : '无', 设备: device, 检查时间: aiws.request.now, 发布版本: String(aiws.request.release?.version ?? ''),
      账号: account, 'gh 版本': version, 状态, 问题,
    })
  }
  aiws.result.rows('checks', 'checks', rows, { key: ['仓库'] })
  const bad = rows.filter((row) => row.状态 !== '正常')
  record(aiws, {
    subject: config.repos.map((r) => r.alias).join('、'),
    result: bad.length ? bad.length + ' 个仓库有问题' : '全部正常',
    report: bullets(rows.map((row) => row.仓库 + '　' + row.状态 + (row.问题 ? '　' + row.问题 : '　' + row.目标分支 + ' ' + row.目标分支提交.slice(0, 12)))),
    device: rows[0].设备,
  })
}
