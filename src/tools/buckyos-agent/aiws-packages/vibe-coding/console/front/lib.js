/* What several of the front-end macros share; `macros.mjs` puts it after each of them. */

/** Start a background macro and keep its line in the record of operations: what was asked is written here, what came of it
 * by the macro, and by this page when it did not get that far. */
async function logged(ui, backend, params, fields, more = {}) {
  const run = await ui.callBackend(backend, params)
  if (run.cancelled) return
  await ui.save({ ops: [{ key: run.run_id, fields: { ...fields, 运行: run.run_id, 时间: new Date().toISOString() } }], ...more })
  const end = await ui.waitRun(run.run_id)
  if (end.state !== 'succeeded') await ui.save({ ops: [{ key: run.run_id, fields: ending(end) }] })
}

/** Why the directory cannot be used now, if it cannot. */
const notReady = (f) => (!f.目录 ? '请先点「准备开发环境」。' : /^(缺少|要重新准备)/.test(f.环境 ?? '') ? '环境还不能用：' + f.环境 + '。请处理后再点一次「准备开发环境」。' : '')

/** Who is offered to do it: what the task was last done by, else what the button is set to; and how this machine starts them. */
const whoOf = (ui, f) => ({
  agent: ['codex', 'claude'].includes(f.执行者) ? f.执行者 : ui.config.agent, model: f.模型 || ui.config.model || '', effort: f.推理强度 || ui.config.effort || '默认',
  command: f.执行命令 || '再点一次「准备开发环境」后，这里显示这台机器启动执行者的命令。',
})
const who = ({ agent, model, effort }) => ({ agent, ...(model ? { model } : {}), effort })
/** The task keeps what it was done by, for the next time. */
const remembered = (task, { agent, model, effort }) => ({ tasks: [{ id: task.record_id, fields: { 执行者: agent, 模型: model, 推理强度: effort } }] })

/** What people wrote in the notes of a record, oldest first, as the executor reads it. */
const said = (record) => (record?.notes ?? []).map((note) => '[' + String(note.at ?? '').slice(0, 16).replace('T', ' ') + '] ' + (note.by || '有人') + '：' + note.text).join('\n\n').slice(-12000)

const ending = ({ state, error }) => ({ 结果: { cancelled: '已取消', interrupted: '已中断' }[state] ?? '失败', 报告: error?.detail ?? '' })
