const CONTRACT = `

---
只根据下面的来源整理，不要读取或修改文件，也不要运行命令。
每条候选需求必须写明它来自哪些来源 ID，不能编造来源。相关的意图合并成一条，不相关的不要硬凑。
最后只输出一个 JSON 对象，不加其它文字：
{"requirements":[{"title":"短标题","sources":["来源 ID"],"body":"要解决的问题和做法","acceptance":["可以检查的验收条件"],"questions":["需要人决定的问题"]}]}`

async function run(aiws) {
  const { tool, prompt, picked } = aiws.request.params
  const wanted = new Set(String(picked ?? '').split(/[\s,]+/).filter(Boolean))
  const used = new Set()
  const refs = (text) => String(text ?? '').split(/[\s,]+/).filter(Boolean)
  for (const row of aiws.input('items').rows()) if (row.类型 === '需求') refs(row.来源).forEach((id) => used.add(id))
  for (const row of aiws.input('candidates').rows()) if (row.决定 === '待决定') refs(row.来源).forEach((id) => used.add(id))
  const notes = new Map()
  const replies = []
  for (const member of aiws.input('ideas').members()) {
    if (member.kind !== 'annotation') continue
    const data = member.json() ?? {}
    const body = String(data.body ?? '').trim()
    if (!body) continue
    const to = data.target?.entity_id ?? member.meta().target_id
    if (to) replies.push([to, body])
    else notes.set(member.entity_id, { id: member.entity_id, kind: '便签', text: clip(body, 4000), more: [] })
  }
  for (const [to, body] of replies) notes.get(to)?.more.push(clip(body, 2000))
  const issues = aiws
    .input('inbox')
    .rows()
    .filter((row) => row.处理 === '待整理' && row.样例 !== true && row['GitHub 状态'] !== 'closed')
    .map((row) => ({ id: row._id, kind: 'Issue ' + row.仓库 + '#' + row.编号, text: row.标题 + '\n' + clip(row.正文, 4000), more: row.人工补充 ? [row.人工补充] : [] }))
  const sources = [...notes.values(), ...issues].filter((s) => !used.has(s.id) && (!wanted.size || wanted.has(s.id))).slice(0, 80)
  if (!sources.length) throw Error('没有待整理的便签或 Issue。先在版本主画布贴便签，或同步 GitHub Issue。')
  const existing = aiws.input('items').rows().filter((row) => row.类型 === '需求' && row.关闭 !== true).map((row) => row.标题)
  const asked = [
    prompt,
    '## 来源',
    ...sources.map((s) => '### ' + s.id + '　' + s.kind + '\n' + s.text + (s.more.length ? '\n回复和补充：\n' + bullets(s.more) : '')),
    ...(existing.length ? ['## 已有需求，不要重复\n' + bullets(existing)] : []),
  ].join('\n\n')
  const dev = aiws.runtime('dev')
  const answer = await consult(dev, tool, asked + CONTRACT)
  if (!answer.ok) throw Error('执行器没有完成整理。' + answer.problem)
  const list = answer.answer?.requirements
  if (!Array.isArray(list) || !list.length) throw Error('执行器没有按约定返回候选需求，可以换一个执行器再试。\n' + clip(answer.text, 800))
  const known = new Set(sources.map((s) => s.id))
  const rows = []
  const refused = []
  for (const [i, one] of list.slice(0, 40).entries()) {
    const ids = [...new Set(texts(one?.sources, 80, 200))]
    const title = line(one?.title, 120)
    const wrong = ids.filter((id) => !known.has(id))
    if (!title || !ids.length || wrong.length) {
      refused.push((title || '第 ' + (i + 1) + ' 条') + '　' + (wrong.length ? '来源不属于本批：' + wrong.join('、') : '缺少标题或来源'))
      continue
    }
    rows.push({
      标识: aiws.request.run_id + ':' + (i + 1),
      标题: title,
      类型: '新需求',
      来源: ids.join(','),
      正文: clip(one.body, 12000),
      验收条件: texts(one.acceptance).join('\n'),
      待决问题: texts(one.questions).join('\n'),
      运行: aiws.request.run_id,
      时间: aiws.request.now,
    })
  }
  if (!rows.length) throw Error('返回的候选都不能采用。\n' + refused.join('\n'))
  aiws.result.rows('candidates', 'candidates', rows, { key: ['标识'] })
  record(aiws, {
    subject: sources.length + ' 条意图',
    result: rows.length + ' 条候选需求',
    device: dev.info.name + ' · ' + SYSTEMS[dev.info.os],
    tool,
    prompt: asked,
    report: [bullets(rows.map((row) => row.标题 + '　' + row.来源.split(',').length + ' 个来源')), ...(refused.length ? ['### 没有采用', bullets(refused)] : [])].join('\n\n'),
  })
}
