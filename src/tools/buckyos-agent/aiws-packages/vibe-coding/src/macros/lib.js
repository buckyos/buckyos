async function consult(aiws, tool, prompt, artifact) {
  const { text, device } = await aiws.buckyos.command('coding.analyze', { resource: 'dev', tool, prompt, ...(artifact ? { artifact } : {}) })
  return { text, device, answer: answerOf(text) }
}

const TOOL = { codex: 'Codex', claude: 'Claude Code' }

function record(aiws, { subject, result, report, need = '', device = '', tool = '', prompt = '' }) {
  aiws.result.rows(
    'log',
    'log',
    [
      {
        运行: aiws.request.run_id,
        操作: TITLE,
        对象: line(subject),
        结果: line(result),
        报告: clip(report, 20000),
        设备: device,
        执行器: TOOL[tool] ?? '',
        提示词: clip(prompt, 20000),
        提示词版本: prompt ? stamp(prompt) : '',
        宏版本: String(aiws.request.release?.version ?? ''),
        关联: need,
        时间: aiws.request.now ?? new Date().toISOString(),
      },
    ],
    { key: ['运行'] },
  )
}

function docOf(aiws, item) {
  const doc = aiws.input('docs').members().find((member) => member.entity_id === item.文档)
  if (!doc) throw Error('找不到「' + item.标题 + '」的需求文档。')
  return doc.markdown()
}

function theItem(aiws, id, kind) {
  const item = aiws.input('items').rows().find((row) => row._id === id)
  if (!item) throw Error('找不到这张卡片，请刷新后重试。')
  if (item.样例 === true) throw Error('这是样例。请先添加自己的仓库和需求，再运行。')
  if (kind && item.类型 !== kind) throw Error('这张卡片不是' + kind + '。')
  if (item.关闭 === true) throw Error('这张卡片已关闭。')
  return item
}

const bullets = (list) => list.map((item) => '- ' + item).join('\n')
