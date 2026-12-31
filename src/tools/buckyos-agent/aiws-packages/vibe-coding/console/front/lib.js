/* What several of the front-end macros share; `macros.mjs` puts it after each of them. */

/** The rows of the Runtime table that name a device. It is a table of names: the workspace's owner approves devices. */
const devicesOf = async (ui) => ((await ui.block('runtimes').records()) ?? []).filter((one) => one.fields.资源别名)
const preferred = (devices, task) => devices.find((one) => one.record_id === task.fields['首选 Runtime']?.selector?.record_id)
const suits = (os) => (one) => !os || os === '不限' || one.fields.系统 === os
const nameOf = (one) => one.fields.名称 || one.fields.资源别名

/** Start a background macro and keep its line in the record of operations: what was asked is written here, what came of it
 * by the macro, and by this page when it did not get that far. */
async function logged(ui, backend, params, fields) {
  const run = await ui.callBackend(backend, params)
  if (run.cancelled) return
  await ui.save({ ops: [{ key: run.run_id, fields: { ...fields, 运行: run.run_id, 时间: new Date().toISOString() } }] })
  const end = await ui.waitRun(run.run_id)
  if (end.state !== 'succeeded') await ui.save({ ops: [{ key: run.run_id, fields: ending(end) }] })
}

/** Why the directory cannot be used now, if it cannot. */
const notReady = (f) => (!f.目录 ? '请先点「准备开发环境」。' : /^(缺少|要重新准备)/.test(f.环境 ?? '') ? '环境还不能用：' + f.环境 + '。请处理后再点一次「准备开发环境」。' : '')

const ending = ({ state, error }) => ({ 结果: { cancelled: '已取消', interrupted: '已中断' }[state] ?? '失败', 报告: error?.detail ?? '' })
