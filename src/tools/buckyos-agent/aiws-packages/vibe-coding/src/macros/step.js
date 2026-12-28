const CONTRACT = `

---
只修改当前目录所在的仓库。不要切换分支，不要提交、推送，也不要访问 GitHub。遇到必须由人决定的问题就停下来说明，保留已改的内容。
这里只有这一个仓库，别的仓库以上面的说明为准。要用到别的仓库的检查留给之后的联合验证，在 tests 里注明没有运行，不要因此停下。
最后只输出一个 JSON 对象，不加其它文字：
{"status":"done 或 needs_input 或 failed","summary":"改了什么","tests":[{"command":"运行过的命令","result":"结果"}],"questions":["需要人回答的问题"]}`

async function run(aiws) {
  const { todo: id, tool, os, hint } = aiws.request.params
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const all = aiws.input('plan').rows()
  const wanted = all.find((row) => row._id === id)
  if (!wanted) throw Error('找不到这条 TODO，请刷新后重试。')
  if (!wanted.需求) throw Error('这条 TODO 还没有关联需求。请在需求画布的计划里添加，或在「TODO 设置」里选择需求。')
  const item = theItem(aiws, wanted.需求, '需求')
  const items = readPlan(config, planOf(all, item._id), all)
  const todo = nextTodo(items)
  if (todo.id !== id) throw Error('下一项是「' + todo.title + '」，请先完成它。')
  if (!todo.base) throw Error('计划还没有批准。请先运行「批准开发计划」，准备分支和基线。')
  if (todo.system !== os) throw Error('「' + todo.title + '」要在 ' + SYSTEMS[todo.system] + ' 上执行，请重新选择设备。')
  const prompt = expand(aiws.request.params.prompt, todoVars(item.标题, todo))
  if (!prompt.trim()) throw Error('请先为这条 TODO 填写命令提示词。')
  const { branch } = todo
  const repo = todo.repo.path
  const from = todo.head || todo.base
  const { artifact } = await aiws.buckyos.command('github.bundle', { resource: 'github', repo, base: todo.repo.base, branches: [{ branch, head: from }] })
  const asked = prompt + (hint?.trim() ? '\n\n## 补充指示\n' + hint.trim() : '') + (todo.row.待决问题 ? '\n\n## 上次留下的问题\n' + todo.row.待决问题 : '')
  const job = await aiws.buckyos.command('coding.develop', {
    resource: 'dev', tool, os, repo, branch, head: from, artifact, worktree: id, prompt: asked + CONTRACT,
    ...(todo.row.未提交 ? { resume: todo.row.设备 } : {}),
  })
  const said = answerOf(job.text) ?? {}
  const questions = texts(said.questions)
  const summary = clip(said.summary || job.text, 6000)
  const tests = texts(said.tests?.map?.((t) => (typeof t === 'object' ? '`' + line(t.command) + '`　' + line(t.result, 400) : t)))
  const after = { _id: id, 状态: '进行中', 设备: job.device, 执行器: TOOL[tool], 运行: aiws.request.run_id, 摘要: summary, 待决问题: questions.join('\n'), 未提交: job.dirty ? job.dirty + ' 个文件' : '' }
  const { head } = job
  const notes = [clip(job.report, 4000)]
  if (head !== from) {
    if (!validSha(head) || !job.artifact || said.status !== 'done' || job.dirty) throw Error('开发作业返回的提交或验证回执不完整。')
    const saved = await aiws.buckyos.command('github.accept', { resource: 'github', repo, branch, old: from, head, artifact: job.artifact })
    if (saved.head !== head) throw Error('收回的提交与开发作业返回的不一致。')
    after.验证 = job.verified === true ? '单仓验证通过' : job.verified === false ? '单仓验证未通过' : '未配置单仓验证'
    after.执行状态 = job.verified === false ? '验证未通过' : '待确认'
    notes.push('### 改动', '```\n' + clip(saved.stat, 4000) + '\n```')
  } else if (said.status === 'failed') {
    after.执行状态 = '失败'
  } else if (said.status === 'done' && from !== todo.base && !job.dirty) {
    after.执行状态 = todo.state === '验证未通过' ? '验证未通过' : '待确认'
  } else {
    after.执行状态 = '等待指令'
    if (!questions.length) after.待决问题 = '执行器没有产生新提交，请查看摘要后补充指示。'
  }
  if (head !== todo.base) after.提交 = head
  const fields = ['状态', '设备', '执行器', '运行', '摘要', '待决问题', '未提交', '执行状态', '验证', '提交']
  aiws.result.rows('plan', 'plan', [after], { fields })
  record(aiws, {
    subject: item.编号 + ' · ' + todo.title,
    need: item._id,
    result: after.执行状态,
    device: job.device,
    tool,
    prompt: asked,
    report: [
      '**' + todo.repo.path + '**　' + branch + ' → ' + todo.repo.base,
      '基线 ' + todo.base,
      '执行前 ' + from,
      '执行后 ' + head,
      after.摘要,
      ...(tests.length ? ['### 执行器运行过的命令', bullets(tests)] : []),
      ...(after.待决问题 ? ['### 待决问题', after.待决问题] : []),
      ...notes,
    ].join('\n\n'),
  })
}
