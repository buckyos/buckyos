const CONTRACT = `

---
只读审查。不要修改文件，不要提交，不要访问 GitHub。当前目录是这个 PR 的最新代码。
最后只输出一个 JSON 对象，不加其它文字：
{"verdict":"可以合入 或 需要修改 或 有疑问","scope":"改动范围","findings":[{"file":"路径","line":1,"severity":"高 或 中 或 低","text":"问题和依据"}],"tests":["还缺的测试"],"suggestions":["建议"]}`

async function run(aiws) {
  const { pull: id, tool, prompt } = aiws.request.params
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const item = theItem(aiws, id, 'PR')
  const repo = config.byName.get(String(item.仓库).toLowerCase())
  if (!repo) throw Error('请先在工作区配置仓库 ' + item.仓库 + '。')
  const { slug } = repo
  const number = item['PR 号']
  const gh = aiws.runtime('github')
  const dev = aiws.runtime('dev')
  if (!(await ok(gh, 'login', {}))) throw Error('OOD1 上的 gh 未登录或登录已失效，请管理员处理。')
  const pull = JSON.parse(await must(gh, 'pull', { repo: repo.path, number }, '读取 PR'))
  if (pull.state !== 'OPEN') throw Error(item.编号 + ' 已经' + (pull.state === 'MERGED' ? '合并' : '关闭') + '，请重新扫描 PR。')
  const head = pull.headRefOid
  const diff = await gh.exec('diff', { repo: repo.path, number })
  if (diff.exit_code !== 0) throw Error('读取改动失败。' + why(diff))
  const seen = await gh.exec('pull_checks', { repo: repo.path, number })
  const checks = seen.stdout.split('\n').map((row) => row.split('\t')).filter((row) => row.length > 2)
  await must(gh, 'init', { slug }, '准备受管仓库')
  await must(gh, 'fetch_pull', { slug, repo: repo.path, number }, '读取 PR 的提交')
  if (!(await ok(gh, 'has', { slug, sha: head }))) throw Error('PR 刚有新的提交，请重新审查。')
  await carry(aiws, gh, dev, 'dev', { slug, ref: 'refs/aiws/pull/' + number, branch: 'pull-' + number, sha: head })
  await must(dev, 'open', { slug, sha: head }, '打开只读工作树')
  const asked = [
    expand(prompt, { 需求: item.标题, PR: item.编号, 分支: pull.headRefName, 目标分支: pull.baseRefName, 仓库: repo.path }),
    '## ' + item.编号 + '　' + pull.title + '\n' + clip(pull.body, 6000),
    '## 检查\n' + (checks.length ? bullets(checks.map(([name, state]) => name + '　' + state)) : '没有检查'),
    '## 改动' + (diff.truncated || diff.stdout.length > 300000 ? '（太长，只附前面一部分，其余请直接看代码）' : '') + '\n```diff\n' + diff.stdout.slice(0, 300000) + '\n```',
  ].join('\n\n')
  const answer = await consult(dev, tool, asked + CONTRACT)
  await dev.exec('close', { slug })
  if (!answer.ok) throw Error('执行器没有完成审查。' + answer.problem)
  const said = answer.answer ?? {}
  const verdict = ['可以合入', '需要修改', '有疑问'].includes(said.verdict) ? said.verdict : '有疑问'
  const findings = (Array.isArray(said.findings) ? said.findings : []).slice(0, 60)
  const report = [
    said.scope ? '### 范围\n' + clip(said.scope, 2000) : clip(answer.text, 6000),
    findings.length ? '### 问题\n' + bullets(findings.map((f) => '【' + line(f?.severity, 10) + '】`' + line(f?.file, 200) + (f?.line ? ':' + f.line : '') + '`　' + clip(f?.text, 1200))) : '### 问题\n没有发现问题。',
    ...(texts(said.tests).length ? ['### 还缺的测试\n' + bullets(texts(said.tests))] : []),
    ...(texts(said.suggestions).length ? ['### 建议\n' + bullets(texts(said.suggestions))] : []),
  ].join('\n\n')
  const state = pullChecks(pull.statusCheckRollup)
  const round = aiws.input('reviews').rows().filter((row) => row.PR === item.标识).length + 1
  aiws.result.rows(
    'reviews',
    'reviews',
    [{ 运行: aiws.request.run_id, PR: item.标识, 编号: item.编号, 提交: head, 轮次: round, 结论: verdict, 检查: state, 报告: clip(report, 20000), 时间: aiws.request.now }],
    { key: ['运行'] },
  )
  aiws.result.rows('items', 'items', [{ _id: item._id, 阶段: 'Review 中', 提交: head, 已审提交: head, 检查: state }], { fields: ['阶段', '提交', '已审提交', '检查'] })
  record(aiws, {
    subject: item.编号 + ' · ' + item.标题,
    need: item._id,
    result: '第 ' + round + ' 轮 · ' + verdict,
    device: dev.info.name + ' · ' + SYSTEMS[dev.info.os],
    tool,
    prompt: expand(prompt, { 需求: item.标题 }),
    report: '审查的提交 ' + head + '\n\n' + report,
  })
}
