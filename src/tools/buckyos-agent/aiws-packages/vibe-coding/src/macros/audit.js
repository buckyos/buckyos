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
  const { pull, diff, artifact } = await aiws.buckyos.command('github.pull', { resource: 'github', repo: repo.path, number: item['PR 号'], detail: true })
  if (pull.state !== 'OPEN') throw Error(item.编号 + ' 已经' + (pull.state === 'MERGED' ? '合并' : '关闭') + '，请重新扫描 PR。')
  const head = pull.headRefOid
  if (!artifact || !validSha(head)) throw Error('缺少 PR 的受管提交包，请重新审查。')
  const asked = [
    expand(prompt, { 需求: item.标题, PR: item.编号, 分支: pull.headRefName, 目标分支: pull.baseRefName, 仓库: repo.path }),
    '## ' + item.编号 + '　' + pull.title + '\n' + clip(pull.body, 6000),
    '## 检查\n' + pullChecks(pull.statusCheckRollup),
    '## 改动' + (diff.length > 300000 ? '（太长，只附前面一部分，其余请直接看代码）' : '') + '\n```diff\n' + diff.slice(0, 300000) + '\n```',
  ].join('\n\n')
  const answer = await consult(aiws, tool, asked + CONTRACT, artifact)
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
    device: answer.device,
    tool,
    prompt: expand(prompt, { 需求: item.标题 }),
    report: '审查的提交 ' + head + '\n\n' + report,
  })
}
