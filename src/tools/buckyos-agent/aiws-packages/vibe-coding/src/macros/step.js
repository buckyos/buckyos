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
  const gh = aiws.runtime('github')
  const dev = aiws.runtime('dev')
  if (todo.row.未提交 && todo.row.设备 && todo.row.设备 !== dev.info.name)
    throw Error('『' + todo.row.设备 + '』上还有没提交的改动（' + todo.row.未提交 + '）。请在那台设备上继续，或先清空「未提交」再换设备。')

  const { slug } = todo.repo
  const { branch } = todo
  const from = await must(gh, 'head_sha', { slug, branch }, '读取受管仓库里的 ' + branch)
  if (todo.head && todo.head !== from) throw Error('计划记录的提交与受管仓库不一致，请核对后再执行。')
  if (!(await ok(gh, 'ancestor', { slug, old: todo.base, sha: from }))) throw Error(branch + ' 不再包含核准的基线。')
  await carry(aiws, gh, dev, 'dev', { slug, ref: 'refs/heads/' + branch, branch, sha: from })
  const trees = await must(dev, 'trees', { slug }, '查看设备上的工作树')
  const opened = trees.split('\n').some((row) => row.startsWith('worktree ') && row.trim().replaceAll('\\', '/').endsWith('/work/' + id))
  const alive = opened && (await dev.exec('status', { todo: id }).catch(() => null))
  if (!alive || alive.exit_code !== 0) await must(dev, 'open', { slug, branch, todo: id, sha: from }, '建立工作树')
  else {
    if ((await must(dev, 'on', { todo: id }, '核对工作树分支')) !== branch) throw Error('设备上的工作树不在 ' + branch + ' 分支，请先处理。')
    if (alive.stdout.trim() && !todo.row.未提交) throw Error('设备上的工作树有来历不明的改动，请先处理：\n' + clip(alive.stdout, 600))
    if (!alive.stdout.trim()) await must(dev, 'forward', { todo: id, sha: from }, '更新工作树')
  }

  const asked = prompt + (hint?.trim() ? '\n\n## 补充指示\n' + hint.trim() : '') + (todo.row.待决问题 ? '\n\n## 上次留下的问题\n' + todo.row.待决问题 : '')
  const answer = await consult(dev, tool, asked + CONTRACT, { todo: id })
  const said = answer.answer ?? {}
  const questions = texts(said.questions)
  const summary = clip(said.summary || answer.text, 6000)
  const tests = texts(said.tests?.map?.((t) => (typeof t === 'object' ? '`' + line(t.command) + '`　' + line(t.result, 400) : t)))
  const after = { _id: id, 状态: '进行中', 设备: dev.info.name, 执行器: TOOL[tool], 运行: aiws.request.run_id, 摘要: summary, 待决问题: questions.join('\n'), 未提交: '' }
  let head = from
  const notes = []
  const waiting = answer.ok && (said.status === 'needs_input' || (said.status !== 'done' && said.status !== 'failed'))
  const dirty = await must(dev, 'status', { todo: id }, '查看改动')
  if (!answer.ok || said.status === 'failed') {
    after.执行状态 = '失败'
    after.摘要 = clip(answer.problem || summary || '执行器没有说明原因。', 6000)
  } else if (waiting) {
    after.执行状态 = '等待指令'
    if (!questions.length) after.待决问题 = '执行器没有按约定给出结果，请查看摘要后补充指示。'
  } else {
    if (dirty) {
      await dev.write('message', todo.title + '\n\n' + clip(summary, 2000) + '\n')
      await must(dev, 'add', { todo: id }, '暂存改动')
      await must(dev, 'commit', { todo: id, author: config.author, email: config.email }, '提交改动')
    }
    if ((await must(dev, 'on', { todo: id }, '核对分支')) !== branch) throw Error('执行器切换了分支，改动没有收回。请在设备上处理工作树 work/' + id + '。')
    head = await must(dev, 'head', { todo: id }, '读取提交')
    if (head === from) {
      after.执行状态 = from === todo.base ? '等待指令' : '待确认'
      if (from === todo.base) after.待决问题 = '执行器没有改动任何文件，请补充指示。'
    } else {
      const checked = (await ok(dev, 'has_check', { todo: id })) ? await dev.exec('check', { todo: id }) : null
      after.验证 = checked ? (checked.exit_code === 0 ? '.aiws/verify.sh 通过' : '.aiws/verify.sh 退出码 ' + checked.exit_code) : '仓库没有 .aiws/verify.sh，以执行器报告的命令为准'
      if (checked) notes.push('### ' + after.验证, '```\n' + clip((checked.stdout + '\n' + checked.stderr).trim().slice(-3000), 3000) + '\n```')
      after.执行状态 = checked && checked.exit_code !== 0 ? '验证未通过' : '待确认'
      await must(dev, 'give', { slug, branch, old: from }, '打包提交')
      await aiws.copy('dev:out', 'github:in')
      await must(gh, 'receive', { slug, branch }, '收回提交')
      if ((await must(gh, 'got', { slug }, '核对提交')) !== head) throw Error('收回的提交与设备上的不一致，没有采用。')
      if (!(await ok(gh, 'ancestor', { slug, old: from, sha: head }))) throw Error('执行器改写了已有提交，没有采用。')
      await must(gh, 'advance', { slug, branch, sha: head, old: from }, '更新开发分支')
      notes.push('### 改动', '```\n' + clip(await must(gh, 'stat', { slug, old: todo.base, sha: head }, '统计改动'), 4000) + '\n```')
    }
  }
  if (['失败', '等待指令'].includes(after.执行状态) && dirty) after.未提交 = dirty.split('\n').length + ' 个文件'
  if (head !== todo.base) after.提交 = head
  const fields = ['状态', '设备', '执行器', '运行', '摘要', '待决问题', '未提交', '执行状态', '验证', '提交']
  aiws.result.rows('plan', 'plan', [after], { fields })
  record(aiws, {
    subject: item.编号 + ' · ' + todo.title,
    need: item._id,
    result: after.执行状态,
    device: dev.info.name + ' · ' + SYSTEMS[dev.info.os],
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
