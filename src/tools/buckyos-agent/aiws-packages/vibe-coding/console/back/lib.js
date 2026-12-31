const clip = (value, max) => { const text = String(value ?? '').trim(); return text.length > max ? text.slice(0, max - 1) + '…' : text }
const line = (value, max = 200) => clip(String(value ?? '').replace(/\s+/g, ' '), max)
const rowsOf = (aiws, name) => aiws.input(name).rows()

function byId(aiws, name, id, what) {
  const row = rowsOf(aiws, name).find((one) => one._id === id)
  if (!row) throw Error('找不到' + what + '，请刷新后重试。')
  return row
}

/** What a device is asked with: whose directory it is, the system the chosen Runtime is said to have, the files it needs. */
const SYSTEMS = { Linux: 'linux', macOS: 'macos', Windows: 'windows' }
const chosen = (aiws) => rowsOf(aiws, 'runtimes').find((one) => one.资源别名 === aiws.request.params.runtime)
const deviceName = (aiws) => chosen(aiws)?.名称 || aiws.request.params.runtime
function common(aiws, task) {
  const os = chosen(aiws)?.系统
  if (os && task.平台 && task.平台 !== '不限' && task.平台 !== os) throw Error('任务想用 ' + task.平台 + '，「' + deviceName(aiws) + '」是 ' + os + '。请换一台，或用「调整目标」换平台。')
  return {
    owner: aiws.request.workspace_id + '/' + task.标识, ...(os ? { os: SYSTEMS[os] } : {}),
    files: rowsOf(aiws, 'files').filter((file) => file.清单名).map((file) => ({ name: file.清单名, repo: file.仓库, path: file.放到, required: Boolean(file.必需) })),
  }
}

/** The project tool on the device chosen for this run: it answers one JSON object, or says why not. One that does not say
 * which it is does not make the checks asked for here. */
const TOOL = 2
async function onDevice(aiws, action, args) {
  const receipt = await aiws.buckyos.command('external.run', { resource: aiws.request.params.runtime, request: { action, args, run_id: aiws.request.run_id } })
  if (receipt.state !== 'exited' || receipt.exit_code !== 0) {
    throw Error([receipt.exit_code == null ? receipt.state : '退出码 ' + receipt.exit_code, receipt.error?.detail, clip(receipt.stderr, 2000), receipt.op_id].filter(Boolean).join('　'))
  }
  if (receipt.stdout_truncated) throw Error('设备的回执被截断，请核对原操作 ' + receipt.op_id)
  const done = JSON.parse(receipt.stdout)
  if (!(done.tool >= TOOL)) throw Error('「' + deviceName(aiws) + '」上的 workspace.py 太旧，不会核对归属、提交和候选包。请设备管理员换成控制台说明里的版本。')
  return done
}

/** A task with its directory on the chosen device, ready to be worked in: the request the device checks it by. */
function prepared(aiws, task) {
  const { runtime } = aiws.request.params
  if (!task.目录) throw Error('请先准备开发环境。')
  if (task.所在设备 !== runtime) throw Error('这个任务的目录在「' + task.所在设备 + '」上，请选它，或先在另一台设备上准备开发环境。')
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

/** What was worked on, as the device found it. */
function evidence(aiws, task, done) {
  return [
    '设备：' + deviceName(aiws) + '（' + done.system + '）', '目录：' + task.目录,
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
  // the device puts the place of the package in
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
