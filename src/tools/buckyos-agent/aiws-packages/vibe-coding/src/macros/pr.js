async function run(aiws) {
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const row = aiws.input('deliveries').rows().find((r) => r._id === aiws.request.params.delivery)
  if (!row) throw Error('找不到这次验收记录，请刷新后重试。')
  if (row.验收 !== '通过') throw Error('这次验收没有通过，不能交付。')
  const item = theItem(aiws, row.需求, '需求')
  const all = aiws.input('plan').rows()
  const items = readPlan(config, planOf(all, item._id), all)
  const doc = docOf(aiws, item)
  const list = JSON.parse(row.交付清单)
  const checks = aiws.input('verify').rows().filter((r) => r.需求 === item._id)
  const final = finalCheck(items, checks, doc)
  if (!final.ok) throw Error(final.why)
  if (final.digest !== row.版本摘要) throw Error('验收之后提交或需求文档改过，请重新验收。')
  if (row.主仓库.toLowerCase() !== config.primary.path.toLowerCase()) throw Error('主 Issue 仓库在验收之后改过，请重新验收。')
  const work = list.map((entry) => {
    const todo = items.find((t) => t.repo.path === entry.repo && t.branch === entry.branch && t.head === entry.head && t.repo.base === entry.base)
    if (!todo) throw Error(entry.repo + ' · ' + entry.branch + ' 与验收清单不一致，请重新验收。')
    return { ...entry, todo }
  })

  const key = row.交付标识
  const since = new Date(Date.parse(row.验收时间) - 3600000).toISOString().slice(0, 19) + 'Z'
  const gh = aiws.runtime('github')
  const pulls = new Map(aiws.input('pulls').rows().filter((r) => r.交付标识 === key).map((r) => [r.仓库 + ' ' + r.分支, r]))
  const lines = []
  let problem = ''
  let issue = null
  const done = []
  const failed = (entry, text) => {
    problem ||= text
    done.push({ entry, state: '失败', problem: text })
  }

  problem = await reachable()
  if (!problem) {
    for (const entry of work) {
      const text = await push(entry)
      if (text) failed(entry, text)
      else lines.push('推送　' + entry.repo + ' · ' + entry.branch + '　' + entry.head)
    }
  }
  if (!problem) {
    issue = await mainIssue()
    if (issue) {
      lines.push('主 Issue　' + issue.html_url)
      for (const entry of work) await openPull(entry)
      if (done.some((d) => d.url)) await link()
    }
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
    device: gh.info.name,
    report: ['交付标识　' + key, ...lines, ...(problem ? ['### 未完成', problem, '再次运行只补缺少的部分。'] : [])].join('\n\n'),
  })

  async function reachable() {
    if (!(await ok(gh, 'login', {}))) return 'OOD1 上的 gh 未登录或登录已失效，请管理员处理。'
    const who = await gh.exec('account')
    if (who.exit_code !== 0) return why(who)
    if (config.account && config.account.toLowerCase() !== who.stdout.trim().toLowerCase()) return 'OOD1 登录的是 ' + who.stdout.trim() + '，配置要求 ' + config.account + '。'
    for (const path of new Set([config.primary.path, ...work.map((entry) => entry.repo)])) {
      const seen = await gh.exec('repo', { repo: path })
      if (seen.exit_code !== 0) return path + '　' + why(seen)
      const info = JSON.parse(seen.stdout)
      if (path === config.primary.path && !info.hasIssuesEnabled) return path + ' 关闭了 Issues，不能创建主 Issue。'
    }
    return ''
  }

  async function push(entry) {
    const { slug } = entry.todo.repo
    const params = { slug, repo: entry.repo, branch: entry.branch }
    const mine = await gh.exec('head_sha', { slug, branch: entry.branch })
    if (mine.stdout.trim() !== entry.head) return entry.repo + ' · ' + entry.branch + ' 的受管提交与清单不一致。'
    const based = await gh.exec('fetch_base', { slug, repo: entry.repo, branch: entry.base })
    if (based.exit_code !== 0) return entry.repo + ' · ' + entry.base + '　' + why(based)
    if (!(await ok(gh, 'ancestor', { slug, old: entry.todo.base, sha: entry.head }))) return entry.branch + ' 不包含核准的基线。'
    const seen = await gh.exec('remote_head', params)
    if (seen.exit_code !== 0) return entry.repo + '　' + why(seen)
    const there = seen.stdout.trim().split(/\s/)[0]
    if (there === entry.head) return ''
    if (there && !(await ok(gh, 'has', { slug, sha: there }))) return entry.repo + ' · ' + entry.branch + ' 在 GitHub 上有别人的提交，没有覆盖。'
    const r = await gh.exec('push', { ...params, sha: entry.head })
    return r.exit_code === 0 ? '' : entry.repo + ' · ' + entry.branch + ' 推送失败。' + why(r)
  }

  async function mainIssue() {
    const repo = config.primary.path
    const mark = deliveryMark(key)
    let trouble = ''
    const marked = async () => {
      const found = await gh.exec('issues_marked', { repo, since })
      const mine = found.exit_code === 0 ? jsonLines(found.stdout).filter((i) => i.body.includes(mark)) : []
      trouble = found.exit_code !== 0 || found.truncated ? '核对主 Issue 失败。' + why(found) : mine.length > 1 ? '找到 ' + mine.length + ' 个带同一交付标识的主 Issue，请人工核对：' + mine.map((i) => i.html_url).join(' ') : ''
      return trouble ? null : mine[0]
    }
    const old = await marked()
    if (trouble) return stop(trouble)
    if (old) return old
    await gh.write('body', withPulls(row.正文.trimEnd() + '\n\n' + mark, ['PR 创建后列在这里。']))
    const made = await gh.exec('issue_create', { repo, title: line(row.需求标题, 200) })
    if (refused(made)) return stop('创建主 Issue 失败。' + why(made))
    const number = made.exit_code === 0 && Number(made.stdout.trim().match(/\/issues\/(\d+)$/)?.[1])
    if (number) {
      const read = await gh.exec('issue', { repo, number })
      if (read.exit_code === 0) return JSON.parse(read.stdout)
    }
    const found = await settle(marked)
    return found ?? stop(trouble || (made.exit_code === 0 ? '主 Issue 已创建，但没有读回，请再次运行以核对。' : '创建主 Issue 失败。' + why(made)))
  }

  function stop(text) {
    problem = text
    return null
  }

  async function openPull(entry) {
    const mark = pullMark(key, entry.alias, entry.branch)
    const params = { repo: entry.repo, branch: entry.branch }
    const listed = await gh.exec('pulls_of', params)
    if (listed.exit_code !== 0) return failed(entry, entry.repo + '　' + why(listed))
    const found = JSON.parse(listed.stdout)
    const mine = found.filter((p) => p.body.includes(mark))
    if (mine.length > 1) return failed(entry, entry.repo + ' · ' + entry.branch + ' 有多个带同一标识的 PR，请人工核对。')
    if (!mine.length && found.some((p) => p.state === 'OPEN')) return failed(entry, entry.repo + ' · ' + entry.branch + ' 已有别的 PR：' + found.find((p) => p.state === 'OPEN').url)
    let pull = mine[0]
    if (!pull) {
      await gh.write('body', [entry.title, 'Refs ' + config.primary.path + '#' + issue.number, '提交 ' + entry.head, '### 测试', '仓库检查和联合验证均通过，环境 ' + final.check.环境 + '，记录 ' + final.check.运行, mark].join('\n\n') + '\n')
      const made = await gh.exec(row['草稿 PR'] ? 'pull_draft' : 'pull_create', { ...params, base: entry.base, title: line(entry.title, 200) })
      if (!refused(made))
        pull = await settle(async () => {
          const again = await gh.exec('pulls_of', params)
          return again.exit_code === 0 && JSON.parse(again.stdout).find((p) => p.body.includes(mark))
        })
      if (!pull) return failed(entry, entry.repo + ' · ' + entry.branch + (made.exit_code === 0 ? ' 的 PR 已创建，但没有读回，请再次运行以核对。' : ' 创建 PR 失败。' + why(made)))
    }
    if (pull.baseRefName !== entry.base || pull.headRefOid !== entry.head) return failed(entry, pull.url + ' 的目标分支或提交与清单不一致，请人工核对。')
    if (!pull.body.includes('Refs ' + config.primary.path + '#' + issue.number)) return failed(entry, pull.url + ' 没有引用主 Issue，请人工核对。')
    done.push({ entry, url: pull.url, number: pull.number, state: pull.state === 'OPEN' ? (pull.isDraft ? '草稿' : '已打开') : pull.state === 'MERGED' ? '已合并' : '已关闭' })
    lines.push('PR　' + pull.url + '　' + entry.branch + ' → ' + entry.base)
  }

  async function link() {
    const read = await gh.exec('issue', { repo: config.primary.path, number: issue.number })
    if (read.exit_code !== 0) return (problem ||= '更新主 Issue 前读取失败。' + why(read))
    const now = JSON.parse(read.stdout)
    const links = done.filter((d) => d.url).map((d) => '- ' + d.url + '　' + d.entry.branch + ' → ' + d.entry.base)
    const body = withPulls(now.body, links)
    if (body !== now.body) {
      await gh.write('body', body)
      const saved = await gh.exec('issue_edit', { repo: config.primary.path, number: issue.number })
      if (saved.exit_code !== 0) return (problem ||= '更新主 Issue 的 PR 清单失败。' + why(saved))
    }
    const listed = await settle(async () => {
      const checked = await gh.exec('issue', { repo: config.primary.path, number: issue.number })
      return checked.exit_code === 0 && links.every((link) => JSON.parse(checked.stdout).body.includes(link))
    })
    if (!listed) problem ||= '主 Issue 里的 PR 清单没有核对成功，请再次运行。'
  }
}
