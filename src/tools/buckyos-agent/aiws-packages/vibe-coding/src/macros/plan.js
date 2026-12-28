const CONTRACT = `

---
只修订下面这份需求文档，不要读取或修改文件，也不要运行命令。没有把握的写进待决问题，不要替人做决定。
最后只输出一个 JSON 对象，不加其它文字：
{"document":"修订后的完整 Markdown 文档","changes":["改了什么，为什么"],"acceptance":["修订后的验收条件"],"questions":["需要人决定的问题"]}`

async function run(aiws) {
  const { need, tool, prompt, hint } = aiws.request.params
  const item = theItem(aiws, need, '需求')
  const doc = docOf(aiws, item)
  const asked = [expand(prompt, { 需求: item.标题 }), '## 补充意图\n' + (hint?.trim() || '没有补充。检查边界条件和验收标准是否完整。'), '## 当前文档\n' + doc].join('\n\n')
  const dev = aiws.runtime('dev')
  const answer = await consult(dev, tool, asked + CONTRACT)
  if (!answer.ok) throw Error('执行器没有完成修订。' + answer.problem)
  const body = clip(answer.answer?.document, 60000)
  if (!body) throw Error('执行器没有按约定返回修订稿，可以换一个执行器再试。\n' + clip(answer.text, 800))
  const changes = texts(answer.answer.changes)
  aiws.result.rows(
    'candidates',
    'candidates',
    [
      {
        标识: aiws.request.run_id,
        标题: item.标题,
        类型: '修订',
        需求: item._id,
        来源: '',
        正文: body,
        差异: changes.join('\n'),
        验收条件: texts(answer.answer.acceptance).join('\n'),
        待决问题: texts(answer.answer.questions).join('\n'),
        原文摘要: stamp(doc),
        运行: aiws.request.run_id,
        时间: aiws.request.now,
      },
    ],
    { key: ['标识'] },
  )
  record(aiws, {
    subject: item.编号 + ' · ' + item.标题,
    need: item._id,
    result: '修订稿待确认',
    device: dev.info.name + ' · ' + SYSTEMS[dev.info.os],
    tool,
    prompt: asked,
    report: changes.length ? bullets(changes) : '没有列出改动，请对照原文查看。',
  })
}
