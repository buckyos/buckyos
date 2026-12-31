export const contract = {
  blocks: { task: { kind: 'record', title: '任务信息', shown: true }, runtimes: { kind: 'records', shown: true, title: 'Runtime 表', optional: true } },
  dialogs: { ask: { title: '调整目标', submit: '保存', fields: [
    { name: 'goal', type: 'text', title: '目标', max: 8000 },
    { name: 'hint', type: 'text', title: '为什么调整', optional: true, max: 2000 },
    { name: 'os', type: 'enum', title: '想用的平台', values: ['不限', 'Linux', 'macOS', 'Windows'] },
    { name: 'runtime', type: 'record', title: '首选 Runtime', optional: true },
    { name: 'commit', type: 'line', title: '要检查的提交', optional: true, description: '改了以后要再准备一次环境。' },
    { name: 'package', type: 'line', title: '候选包', optional: true },
    { name: 'digest', type: 'line', title: '包摘要', optional: true, description: '候选包的 sha256。不填时在准备环境时记下，以后按它核对。' },
  ] } },
  tables: { tasks: { title: '任务表' }, ops: { title: '操作记录表' } },
}

const NAMES = { goal: '目标', os: '平台', runtime: '首选 Runtime', commit: '提交', package: '候选包', digest: '包摘要' }
const plain = (value) => (value && typeof value === 'object' ? value.record_id ?? value.selector?.record_id : value) || ''

export default async function main(ui) {
  const task = await ui.block('task').selectedRecord()
  if (!task) return ui.notice('这一页没有对应的任务，请从版本工作台创建。')
  const f = task.fields
  const devices = await devicesOf(ui)
  const liked = preferred(devices, task)
  const answer = await ui.dialog('ask', { goal: f.目标 ?? '', os: f.平台 ?? '不限', ...(liked ? { runtime: liked } : {}), commit: f.提交 ?? '', package: f.候选包 ?? '', digest: f.包摘要 ?? '' }, { choices: { runtime: devices } })
  if (answer.cancelled) return
  const v = answer.values
  if (v.commit && !/^[0-9a-f]{7,64}$/.test(v.commit)) throw Error('提交请填写提交号，例如 1a2b3c4。')
  if (v.digest && !/^[0-9a-f]{64}$/.test(v.digest)) throw Error('包摘要请填写 64 位的 sha256。')
  if (v.runtime && !suits(v.os)(v.runtime)) throw Error('「' + nameOf(v.runtime) + '」是 ' + v.runtime.fields.系统 + '，和想用的平台 ' + v.os + ' 不符。')
  if (v.package !== (f.候选包 || null) && v.digest === f.包摘要) v.digest = null
  const changed = Object.keys(NAMES).filter((name) => plain(v[name]) !== plain(f[NAMES[name]]))
  if (!changed.length) return ui.notice('没有变化。')
  const again = changed.some((name) => ['commit', 'package', 'digest'].includes(name)) && f.目录
  await ui.save({
    tasks: [{ id: task.record_id, fields: { ...Object.fromEntries(changed.map((name) => [NAMES[name], v[name]])), ...(again ? { 环境: '要重新准备' } : {}) } }],
    ops: [{ fields: { 操作: '调整目标', 对象: f.名称, 结果: '已改' + changed.map((name) => NAMES[name]).join('、'), 目标: v.goal, 附加意图: v.hint, 报告: changed.includes('goal') ? '原来的目标：' + (f.目标 || '（空）') : '', 任务: f.标识, 版本: f.版本, 时间: new Date().toISOString() } }],
  })
  return ui.notice(again ? '已保存。要检查的对象变了，请再点一次「准备开发环境」。' : '已保存。已有的 TODO 保持不变，需要时点「生成或调整计划」。')
}
