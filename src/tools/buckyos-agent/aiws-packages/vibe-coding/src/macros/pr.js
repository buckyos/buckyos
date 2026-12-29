async function run(aiws) {
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const row = aiws.input('deliveries').rows().find((r) => r._id === aiws.request.params.delivery)
  if (!row) throw Error('找不到这次验收记录，请刷新后重试。')
  if (row.验收 !== '通过') throw Error('这次验收没有通过，不能交付。')
  const item = theItem(aiws, row.需求, '需求')
  const all = aiws.input('plan').rows()
  const items = readPlan(config, planOf(all, item._id), all)
  const doc = docOf(aiws, item)
  const checks = aiws.input('verify').rows().filter((r) => r.需求 === item._id)
  const final = finalCheck(items, checks, doc)
  if (!final.ok) throw Error(final.why)
  if (final.digest !== row.版本摘要) throw Error('验收之后提交或需求文档改过，请重新验收。')
  if (row.主仓库.toLowerCase() !== config.primary.path.toLowerCase()) throw Error('主 Issue 仓库在验收之后改过，请重新验收。')
  if (final.check.运行 !== row.验证记录) throw Error('验收记录没有指向最新一次联合验证，请重新验收。')
  const work = deliveryList(items, final.bases)
  if (row.交付清单 !== JSON.stringify(work)) throw Error('验收清单与通过联合验证的提交不一致，请重新验收。')
  const key = row.交付标识
  if (!key) throw Error('缺少交付标识。')
  const selected = new Set([config.primary.path, ...work.map((entry) => entry.repo)])
  for (const repo of selected) {
    const base = work.find((entry) => entry.repo === repo)?.base ?? config.primary.base
    const seen = await aiws.buckyos.command('github.status', { resource: 'github', repo, base })
    if (!seen.info || seen.info.nameWithOwner.toLowerCase() !== repo.toLowerCase() || seen.info.isArchived) throw Error(repo + ' 不可写。')
    if (repo === config.primary.path && !seen.info.hasIssuesEnabled) throw Error(repo + ' 关闭了 Issues。')
    if (work.some((entry) => entry.repo === repo && entry.base_sha !== seen.base_sha)) throw Error(repo + ' 的目标分支已变化，请重新运行 DV 并验收。')
  }
  const pulls = new Map(aiws.input('pulls').rows().filter((r) => r.交付标识 === key).map((r) => [r.仓库 + ' ' + r.分支, r]))
  const lines = []
  let problem = ''
  let issue = null
  const done = []
  const failed = (entry, text) => {
    problem ||= text
    done.push({ entry, state: '失败', problem: text })
  }

  const target = ({ repo, base, base_sha, branch, head }) => ({ resource: 'github', repo, base, base_sha, branch, head })
  const mainIssue = (links) => aiws.buckyos.command('github.issue', { resource: 'github', repo: config.primary.path, key, title: line(row.需求标题, 200), body: row.正文, links })
  try {
    for (const entry of work) {
      const pushed = await aiws.buckyos.command('github.push', target(entry))
      if (pushed.head !== entry.head) throw Error(entry.repo + ' 推送后提交与清单不一致。')
      lines.push('推送　' + entry.repo + ' · ' + entry.branch + '　' + entry.head)
    }
    issue = await mainIssue([])
    lines.push('主 Issue　' + issue.html_url)
    for (const entry of work) {
      try {
        const body = [entry.title, 'Refs ' + config.primary.path + '#' + issue.number, '提交 ' + entry.head, '### 测试', '联合验证通过，环境 ' + final.check.环境 + '，记录 ' + final.check.运行].join('\n\n')
        const pull = await aiws.buckyos.command('github.propose', { ...target(entry), key, title: line(entry.title, 200), body, draft: Boolean(row['草稿 PR']) })
        done.push({ entry, url: pull.url, number: pull.number, state: pull.state === 'OPEN' ? (pull.isDraft ? '草稿' : '已打开') : pull.state === 'MERGED' ? '已合并' : '已关闭' })
        lines.push('PR　' + pull.url + '　' + entry.branch + ' → ' + entry.base)
      } catch (error) {
        failed(entry, entry.repo + '　' + clip(error.message, 600))
      }
    }
    const links = done.filter((d) => d.url).map((d) => d.url)
    if (links.length) await mainIssue(links)
  } catch (error) {
    problem ||= clip(error.message, 600)
  }
  const complete = !problem && done.length === work.length && done.every((d) => d.url)
  const state = complete ? '已交付' : issue || done.some((d) => d.url) ? '部分完成' : '待创建'
  aiws.result.rows(
    'deliveries',
    'deliveries',
    [{ _id: row._id, 交付状态: state, '主 Issue': issue?.html_url ?? row['主 Issue'] ?? '', 问题: problem }],
    { fields: ['交付状态', '主 Issue', '问题'] },
  )
  aiws.result.rows(
    'pulls',
    'pulls',
    done.map(({ entry, state: now, url, number, problem: text }) => ({
      交付标识: key,
      仓库: entry.alias,
      分支: entry.branch,
      状态: now,
      'PR 地址': url ?? pulls.get(entry.alias + ' ' + entry.branch)?.['PR 地址'] ?? '',
      编号: number ?? pulls.get(entry.alias + ' ' + entry.branch)?.编号 ?? null,
      目标分支: entry.base,
      提交: entry.head,
      问题: text ?? '',
    })),
    { key: ['交付标识', '仓库', '分支'], fields: ['状态', 'PR 地址', '编号', '目标分支', '提交', '问题'] },
  )
  aiws.result.rows('items', 'items', [{ _id: item._id, 阶段: state === '待创建' ? '已验收' : state }], { fields: ['阶段'] })
  record(aiws, {
    subject: item.编号 + ' · ' + item.标题,
    need: item._id,
    result: state + ' · ' + done.filter((d) => d.url).length + ' / ' + work.length + ' 个 PR',
    report: ['交付标识　' + key, ...lines, ...(problem ? ['### 未完成', problem, '再次运行只补缺少的部分。'] : [])].join('\n\n'),
  })
}
