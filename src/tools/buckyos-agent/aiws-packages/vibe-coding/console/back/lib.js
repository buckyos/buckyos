const clip = (value, max) => { const text = String(value ?? '').trim(); return text.length > max ? text.slice(0, max - 1) + '…' : text }
const line = (value, max = 200) => clip(String(value ?? '').replace(/\s+/g, ' '), max)
const rowsOf = (aiws, name) => aiws.input(name).rows()

function byId(aiws, name, id, what) {
  const row = rowsOf(aiws, name).find((one) => one._id === id)
  if (!row) throw Error('找不到' + what + '，请刷新后重试。')
  return row
}

/** The JSON a command of this workspace answered with, or why it has none. */
async function answered(aiws, name, argv, options, missing) {
  const done = await aiws.exec(name, argv, options)
  if (done.simulated) throw Error('预览不执行命令，请用试运行。')
  if (done.state !== 'exited' || done.exit_code !== 0) {
    throw Error([done.exit_code == null ? done.error?.detail || done.state : '退出码 ' + done.exit_code, done.state === 'start_failed' ? missing : '', clip(done.stderr, 2000)].filter(Boolean).join('　'))
  }
  if (done.stdout_truncated) throw Error(name + ' 的输出太长，没有读完整。')
  return JSON.parse(done.stdout)
}

/** One repository of the table on GitHub, read with the `gh` of the machine this runs on: its id and the fields asked for.
 * A variable is its GraphQL type and its value. */
async function github(aiws, repo, variables, fields, filter = '.') {
  const at = String(repo.地址).match(/^https:\/\/github\.com\/([^/\s@]+)\/([^/\s@]+?)(?:\.git)?\/?$/)
  if (!at) throw Error(repo.名称 + ' 的地址应写成 https://github.com/组织/仓库。')
  const all = Object.entries({ owner: ['String!', at[1]], name: ['String!', at[2]], ...variables })
  const query = 'query(' + all.map(([name, [type]]) => '$' + name + ': ' + type).join(', ') + ') { repository(owner: $owner, name: $name) { id ' + fields + ' } }'
  const values = all.filter(([, [, value]]) => value).flatMap(([name, [, value]]) => ['-f', name + '=' + value])
  const { data } = await answered(aiws, 'gh', ['api', 'graphql', '--hostname', 'github.com', '-f', 'query=' + query, ...values, '--jq', filter], {}, '请在这台机器上安装 GitHub 命令行 gh 并登录。')
  return data.repository
}

/** What a machine is asked with: whose directory it is, the system the task wants, the files it needs. */
const SYSTEMS = { Linux: 'linux', macOS: 'macos', Windows: 'windows' }
const common = (aiws, task) => ({
  owner: aiws.request.workspace_id + '/' + task.标识, ...(SYSTEMS[task.平台] ? { os: SYSTEMS[task.平台] } : {}),
  files: rowsOf(aiws, 'files').filter((file) => file.清单名).map((file) => ({ name: file.清单名, repo: file.仓库, path: file.放到, required: Boolean(file.必需) })),
})

/** The project tool on the machine chosen for this run: it answers one JSON object, or says why not. One that does not say
 * which it is does not make the checks asked for here. */
const TOOL = 3
async function onDevice(aiws, action, args) {
  const done = await answered(aiws, 'workspace', [JSON.stringify({ action, args, run_id: aiws.request.run_id })], { runtime: aiws.request.params.runtime }, '请先在这台机器上安装 aiws-workspace，命令见工作区配置。')
  if (!(done.tool >= TOOL)) throw Error('这台机器上的 aiws-workspace 太旧，不会核对归属、提交和候选包。请重新安装一次，命令见工作区配置。')
  return done
}

/** A task with its directory on its machine, ready to be worked in: the request the machine checks it by. */
function prepared(aiws, task) {
  if (!task.目录) throw Error('请先准备开发环境。')
  if (task.机器编号 !== aiws.request.params.runtime) throw Error('这个任务的目录在「' + task.所在设备 + '」上，请选它，或先在另一台机器上准备开发环境。')
  if (/^(缺少|要重新准备)/.test(task.环境 ?? '')) throw Error(task.环境 + '。请先处理，再准备一次开发环境。')
  const pull = task.PR ? rowsOf(aiws, 'pulls').find((one) => one.仓库 === task.对象仓库 && one.编号 === task.PR) : null
  if (pull?.提交 && task.提交 && !pull.提交.startsWith(task.提交)) throw Error(task.对象仓库 + ' #' + task.PR + ' 已有新提交 ' + pull.提交.slice(0, 12) + '，这个任务检查的是 ' + task.提交.slice(0, 12) + '。请用「调整目标」改成新的提交，再准备一次环境。')
  return {
    ...common(aiws, task), dir: task.目录.split(/[\\/]/).slice(-2).join('/'), repos: task.仓库清单,
    ...(task.分支 ? {} : { subject: { repo: subjectRepo(task), commit: task.当前提交 } }), ...(task.候选包 ? { package: { name: task.候选包, sha256: task.包摘要 } } : {}),
  }
}
const subjectRepo = (task) => task.对象仓库 || task.仓库清单.find((repo) => repo.role === 'main')?.name
const subjectOf = (task) => (task.PR ? '仓库 ' + task.对象仓库 + ' 的 PR #' + task.PR + '，提交 ' : '仓库 ' + (subjectRepo(task) ?? '') + ' 的提交 ') + (task.当前提交 ?? task.提交 ?? '')

/** What was worked on, as the machine found it. */
function evidence(task, done) {
  return [
    '设备：' + done.host + '（' + done.system + '）', '目录：' + task.目录,
    ...(task.分支 ? ['分支：' + task.分支] : ['检查的对象：' + subjectOf(task)]),
    ...(done.package ? ['候选包：' + done.package.name + '　sha256 ' + done.package.sha256] : []),
    ...done.repos.map((repo) => '- ' + repo.name + '　' + repo.head + (repo.commits ? '　新增 ' + repo.commits + ' 个提交' : '') + (repo.dirty ? '　有未提交的改动' : '')),
  ].join('\n')
}

/** The JSON object in what an Agent said, with or without words around it. */
function answerOf(text) {
  for (const candidate of [text, ...[...String(text).matchAll(/```(?:json)?\s*([\s\S]*?)```/g)].map((m) => m[1]).reverse(), String(text).slice(String(text).indexOf('{'), String(text).lastIndexOf('}') + 1)]) {
    try {
      const value = JSON.parse(candidate)
      if (value && typeof value === 'object' && !Array.isArray(value)) return value
    } catch { /* the next one */ }
  }
  return null
}

/** The prompt of the table with what is known filled in; what it is about is said even when the prompt leaves it out. */
function promptFor(aiws, name, task, values) {
  const own = rowsOf(aiws, 'prompts').find((one) => one.操作 === name)?.提示词?.trim()
  if (!own) throw Error('提示词表里没有「' + name + '」，请在工作区配置里补上。')
  // the machine puts the place of the package in
  const all = { 任务: task.名称, 目标: task.目标 ?? '', 来源: task.来源 ?? '', 分支: task.分支 ?? '（没有分支，检出的是指定的提交）', 对象: subjectOf(task), 候选包: task.候选包 ? '{{候选包}}' : '（没有指定）', ...values }
  const about = [...(task.分支 ? [] : ['对象']), ...(task.候选包 ? ['候选包'] : [])].filter((key) => !own.includes('{{' + key + '}}')).map((key) => key + '：' + all[key])
  return [own.replace(/\{\{([^{}]+)\}\}/g, (whole, key) => all[key.trim()] ?? whole), ...about].join('\n\n')
}

/** What came of a run, in its line of the record of operations. The button writes the rest of that line when it starts
 * the run, and neither writes a cell of the other: a run does not replace what was written since it started. */
function record(aiws, fields) {
  aiws.result.rows('ops', 'ops', [{ 运行: aiws.request.run_id, ...fields }], { key: ['运行'] })
}
const ofTask = (task) => ({ 任务: task.标识, 版本: task.版本, 目标: task.目标 })
