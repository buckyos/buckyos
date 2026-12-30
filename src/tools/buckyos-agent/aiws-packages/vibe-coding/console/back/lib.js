const clip = (value, max) => { const text = String(value ?? '').trim(); return text.length > max ? text.slice(0, max - 1) + '…' : text }
const line = (value, max = 200) => clip(String(value ?? '').replace(/\s+/g, ' '), max)
const rowsOf = (aiws, name) => aiws.input(name).rows()

function byId(aiws, name, id, what) {
  const row = rowsOf(aiws, name).find((one) => one._id === id)
  if (!row) throw Error('找不到' + what + '，请刷新后重试。')
  return row
}

/** The project tool on the device chosen for this run: it answers one JSON object, or says why not. */
async function onDevice(aiws, action, args) {
  const receipt = await aiws.buckyos.command('external.run', { resource: aiws.request.params.runtime, request: { action, args, run_id: aiws.request.run_id } })
  if (receipt.state !== 'exited' || receipt.exit_code !== 0) {
    throw Error([receipt.exit_code == null ? receipt.state : '退出码 ' + receipt.exit_code, receipt.error?.detail, clip(receipt.stderr, 2000), receipt.op_id].filter(Boolean).join('　'))
  }
  if (receipt.stdout_truncated) throw Error('设备的回执被截断，请核对原操作 ' + receipt.op_id)
  return JSON.parse(receipt.stdout)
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

function promptFor(aiws, name, values) {
  const own = rowsOf(aiws, 'prompts').find((one) => one.操作 === name)?.提示词?.trim()
  if (!own) throw Error('提示词表里没有「' + name + '」，请在工作区配置里补上。')
  return own.replace(/\{\{([^{}]+)\}\}/g, (all, key) => values[key.trim()] ?? all)
}

/** What came of a run, in its line of the record of operations. The button writes the rest of that line when it starts
 * the run, and neither writes a cell of the other: a run does not replace what was written since it started. */
function record(aiws, task, fields) {
  aiws.result.rows('ops', 'ops', [{ 运行: aiws.request.run_id, 任务: task.标识, 版本: task.版本, ...fields }], { key: ['运行'] })
}
