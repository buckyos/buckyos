export const contract = {
  blocks: { task: { kind: 'record', title: '任务信息', shown: true }, runtimes: { kind: 'records', shown: true, title: 'Runtime 表' } },
  dialogs: { ask: { title: '准备开发环境', submit: '下一步', description: '在选定的设备上建立任务目录。再次准备会沿用原目录，不覆盖没提交的改动。', fields: [
    { name: 'os', type: 'line', title: '想用的平台', readonly: true },
    { name: 'now', type: 'line', title: '现有目录', readonly: true },
    { name: 'about', type: 'line', title: '要检查的对象', readonly: true },
    { name: 'runtime', type: 'record', title: '在哪台设备准备' },
  ] } },
  backends: { setup: { title: '准备开发环境' } },
  tables: { ops: { title: '操作记录表' } },
}

export default async function main(ui) {
  const task = await ui.block('task').selectedRecord()
  if (!task) return ui.notice('这一页没有对应的任务，请从版本工作台创建。')
  const f = task.fields
  const devices = (await devicesOf(ui)).filter(suits(f.平台))
  if (!devices.length) return ui.notice('Runtime 表里没有 ' + (f.平台 && f.平台 !== '不限' ? f.平台 + ' 设备' : '填写了资源别名的设备') + '。请在工作区配置里补上并请主人批准，或者用「调整目标」换平台。')
  const here = devices.find((one) => one.fields.资源别名 === f.所在设备)
  const answer = await ui.dialog('ask', {
    os: f.平台 ?? '不限', now: f.目录 ? '在「' + f.所在设备 + '」上' : '还没有准备', about: [f.对象仓库 && f.PR ? f.对象仓库 + ' #' + f.PR : '', f.提交, f.候选包].filter(Boolean).join('　') || '目标分支',
    runtime: here ?? preferred(devices, task) ?? devices[0],
  }, { choices: { runtime: devices } })
  if (answer.cancelled) return
  const { runtime } = answer.values
  await logged(ui, 'setup', { task: task.record_id, runtime: runtime.fields.资源别名 }, { 操作: '准备环境', 对象: f.名称, 任务: f.标识, 版本: f.版本 })
}
