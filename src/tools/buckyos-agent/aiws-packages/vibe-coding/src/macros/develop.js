const CONTRACT = `

---
只读检索版本目录中的源码、说明和测试，禁止修改文件、访问网络、运行构建或项目脚本。按用户意图分任务，先做被依赖的项。同一项可以联调多个仓库。按清单中的短名逐仓填写 repos，role 取 write（修改）、read（只读依赖）、skip（不参与）。每项至少一个 write，只有 write 仓填写独立分支。checks 写明验证方法。
task 是工作区唯一的英文短名，例如 fix-wslc-timeout，只用小写字母、数字和中划线，小写字母开头，不以中划线结尾，最多 48 字符。分支名只用小写字母、数字、/ 和 -，不能用目标分支。os 只能是 linux、windows、macos，不确定就写 linux。
最后只输出一个 JSON 对象，不加其它文字：
{"plan":[{"title":"任务","task":"fix-wslc-timeout","repos":[{"name":"仓库短名称","role":"write","branch":"feat/…"}],"os":"linux","prompt":"这一项要注意什么","checks":"怎么验证"}],"questions":["需要人决定的问题"]}`

function suggested(project, one) {
  const entries = Array.isArray(one.repos) ? one.repos : [{ name: one.repo, role: 'write', branch: one.branch }]
  if (!entries.length || new Set(entries.map((e) => e.name)).size !== entries.length ||
    entries.some((e) => !project.repos.some((r) => r.name === e.name) || !['write', 'read', 'skip'].includes(e.role)))
    throw Error('计划中存在重复或未知的仓库、角色，请核对项目布局。')
  const repos = project.repos.map(({ name, repo, base, sha, role }) => {
    const choice = entries.find((e) => e.name === name)
    const selected = choice?.role ?? 'skip'
    if (role === 'skip' && selected !== 'skip') throw Error(name + ' 未包含在版本目录。')
    return { name, repo, base, sha, role: selected, ...(selected === 'write' ? { branch: choice.branch || 'feature/' + project.version + '/' + validateTaskName(one.task) } : {}) }
  })
  const first = repos.find((r) => r.role === 'write')
  if (!first) throw Error('每项任务至少选择一个修改仓。')
  return { 仓库: first.name, 分支: first.branch, 仓库清单: JSON.stringify(repos), 项目基线: JSON.stringify(project), 任务目录: projectSummary({ ...project, repos }) }
}

async function run(aiws) {
  const { need, tool, prompt } = aiws.request.params
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const item = theItem(aiws, need, '需求')
  const all = aiws.input('plan').rows()
  const mine = planOf(all, item._id)
  if (mine.some((row) => row.基线)) throw Error('这份计划已经批准。请直接在画布上增加或修改 TODO。')
  const doc = docOf(aiws, item)
  const task = config.product ? '' : validateTaskName(aiws.request.params.task?.trim() || planName(item))
  let asked = [expand(prompt, { 需求: item.标题 }), '## 需求文档\n' + doc].join('\n\n')
  let job
  if (config.product) {
    job = await versionAnalysis(aiws, tool, asked + CONTRACT)
  } else {
    if (all.some((row) => !row.样例 && existingTaskName(row) === task)) throw Error('规划目录与开发任务重名，请更换规划任务英文名。')
    const project = await taskRepositories(aiws, config)
    const context = project.repos.map(({ name, repo, base, sha }) => [name === project.primary ? '.' : '../' + name, name, repo, base, sha].join('　'))
    asked += '\n\n## 工作树\n' + context.join('\n')
    job = await aiws.buckyos.command('coding.worktree', { resource: 'dev', mode: 'plan', task, ...project, tool, prompt: asked + CONTRACT + '\n当前为旧工作区，每项只填写一个 write 仓。' })
  }
  const answer = answerOf(job.text)
  const list = answer?.plan
  if (!Array.isArray(list) || !list.length) throw Error('执行器没有按约定返回计划，可以换一个执行器再试。\n' + clip(job.text, 800))
  const template = aiws.input('templates').rows().find((row) => row._id === 'step')?.提示词?.trim() || STEP
  const keys = orderKeys(planOrder(all).at(-1)?.顺序, list.length)
  const kept = mine.map((row) => row.仓库 + ' ' + row.分支)
  const rows = list
    .slice(0, 40)
    .map((one, i) => ({
      _id: undefined,
      需求: item._id,
      任务: line(one?.title, 160),
      任务英文名: String(one?.task ?? '').trim(),
      ...(config.project ? suggested(config.project, one) : {
        仓库: line(one?.repo ?? one?.repos?.[0]?.name, 60),
        分支: String(one?.branch ?? one?.repos?.[0]?.branch ?? '').trim(),
      }),
      开发环境: SYSTEMS[platform(one?.os)] ?? line(one?.os, 40),
      验证方法: line(one?.checks, 400).replace(/。+$/, ''),
      命令提示词: template + (one?.prompt ? '\n\n要点：' + clip(one.prompt, 4000) : ''),
      顺序: keys[i],
      状态: '待办',
      执行状态: '待批准',
    }))
    .filter((row) => config.project || !kept.includes(row.仓库 + ' ' + row.分支))
  for (const row of rows) {
    row.任务英文名 = taskName(row)
    if (row.任务英文名 === task) throw Error('开发任务不能与本次规划目录重名。')
  }
  const next = rows.map((row, i) => ({ ...row, _id: 'new' + i }))
  const preserved = all.filter((old) => !next.some((row) => row.需求 === old.需求 && row.仓库 === old.仓库 && row.分支 === old.分支))
  if (next.length) readPlan(config, next, [...preserved, ...next])
  checkTaskNames(next, [...preserved, ...next])
  for (const row of rows) delete row._id
  aiws.result.rows('plan', 'plan', rows, { key: ['需求', '仓库', '分支'], fields: ['需求', '任务', '任务英文名', '仓库', '分支', '开发环境', '验证方法', '命令提示词', '顺序', '状态', '执行状态', ...(config.project ? ['仓库清单', '项目基线', '任务目录'] : [])] })
  const questions = texts(answer.questions)
  record(aiws, {
    subject: item.编号 + ' · ' + item.标题,
    need: item._id,
    result: rows.length + ' 项待批准',
    device: job.device,
    tool,
    prompt: asked,
    report: [job.context || '规划目录　' + job.directory, bullets(rows.map((row) => row.任务 + '　' + row.仓库 + ' · ' + row.分支 + '　' + row.开发环境)), ...(questions.length ? ['### 待决问题', bullets(questions)] : [])].join('\n\n'),
  })
}
