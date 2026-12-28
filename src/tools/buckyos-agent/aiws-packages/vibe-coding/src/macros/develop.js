const CONTRACT = `

---
只做计划，不要修改文件或运行命令。每个计划项只改一个仓库，用一个独立分支。先做被依赖的项。
每一项都在只有本仓库的目录里开发，看不到别的仓库，也看不到别的项改了什么。几个仓库要对上的约定（文件、命令、格式），在相关每一项的 prompt 里写成同样的确切内容。
checks 只写在本仓库里就能运行的检查。跨仓库的检查 .aiws/integration.sh 在全部完成后由联合验证运行，不要写进 checks。
分支名只用小写字母、数字、/ 和 -，不能用目标分支。os 只能是 linux、windows、macos，不确定就写 linux。
最后只输出一个 JSON 对象，不加其它文字：
{"plan":[{"title":"任务","repo":"仓库短名称","branch":"feat/…","os":"linux","prompt":"这一项要注意什么","checks":"怎么验证"}],"questions":["需要人决定的问题"]}`

async function run(aiws) {
  const { need, tool, prompt } = aiws.request.params
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const item = theItem(aiws, need, '需求')
  const all = aiws.input('plan').rows()
  const mine = planOf(all, item._id)
  if (mine.some((row) => row.基线)) throw Error('这份计划已经批准。请直接在画布上增加或修改 TODO。')
  const doc = docOf(aiws, item)
  const gh = aiws.runtime('github')
  const context = []
  for (const repo of config.repos) {
    await must(gh, 'init', { slug: repo.slug }, '准备受管仓库')
    await must(gh, 'fetch_base', { slug: repo.slug, repo: repo.path, branch: repo.base }, '读取 ' + repo.path)
    const sha = await must(gh, 'base_sha', { slug: repo.slug, branch: repo.base }, '读取基线')
    const tree = (await must(gh, 'tree', { slug: repo.slug, sha }, '读取文件列表')).split('\n')
    const readme = await gh.exec('readme', { slug: repo.slug, sha })
    context.push('### ' + repo.alias + '　' + repo.path + '　目标分支 ' + repo.base + '\n' + (readme.exit_code === 0 ? clip(readme.stdout, 3000) + '\n\n' : '') + '文件：\n' + tree.slice(0, 400).join('\n') + (tree.length > 400 ? '\n… 共 ' + tree.length + ' 个文件' : ''))
  }
  const asked = [expand(prompt, { 需求: item.标题 }), '## 需求文档\n' + doc, '## 仓库\n' + context.join('\n\n')].join('\n\n')
  const dev = aiws.runtime('dev')
  const answer = await consult(dev, tool, asked + CONTRACT)
  if (!answer.ok) throw Error('执行器没有完成计划。' + answer.problem)
  const list = answer.answer?.plan
  if (!Array.isArray(list) || !list.length) throw Error('执行器没有按约定返回计划，可以换一个执行器再试。\n' + clip(answer.text, 800))
  const template = aiws.input('templates').rows().find((row) => row._id === 'step')?.提示词?.trim() || STEP
  const keys = orderKeys(planOrder(all).at(-1)?.顺序, list.length)
  const kept = mine.map((row) => row.仓库 + ' ' + row.分支)
  const rows = list
    .slice(0, 40)
    .map((one, i) => ({
      _id: undefined,
      需求: item._id,
      任务: line(one?.title, 160),
      仓库: config.byName.get(String(one?.repo ?? '').trim().toLowerCase())?.alias ?? line(one?.repo, 60),
      分支: String(one?.branch ?? '').trim(),
      开发环境: SYSTEMS[platform(one?.os)] ?? line(one?.os, 40),
      验证方法: line(one?.checks, 400).replace(/。+$/, ''),
      命令提示词: template + (one?.prompt ? '\n\n要点：' + clip(one.prompt, 4000) : ''),
      顺序: keys[i],
      状态: '待办',
      执行状态: '待批准',
    }))
    .filter((row) => !kept.includes(row.仓库 + ' ' + row.分支))
  const next = rows.map((row, i) => ({ ...row, _id: 'new' + i }))
  if (next.length) readPlan(config, next, [...all, ...next])
  for (const row of rows) delete row._id
  aiws.result.rows('plan', 'plan', rows, { key: ['需求', '仓库', '分支'], fields: ['需求', '任务', '仓库', '分支', '开发环境', '验证方法', '命令提示词', '顺序', '状态', '执行状态'] })
  const questions = texts(answer.answer.questions)
  record(aiws, {
    subject: item.编号 + ' · ' + item.标题,
    need: item._id,
    result: rows.length + ' 项待批准',
    device: dev.info.name + ' · ' + SYSTEMS[dev.info.os],
    tool,
    prompt: asked,
    report: [bullets(rows.map((row) => row.任务 + '　' + row.仓库 + ' · ' + row.分支 + '　' + row.开发环境)), ...(questions.length ? ['### 待决问题', bullets(questions)] : [])].join('\n\n'),
  })
}
