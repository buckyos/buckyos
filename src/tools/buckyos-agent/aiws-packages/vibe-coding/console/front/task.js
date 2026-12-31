export const contract = {
  blocks: {
    picked: { kind: 'records', title: '要做的主题、PR 或任务', description: '创建时写进任务的来源，按钮按下前选中的行。', optional: true },
    runtimes: { kind: 'records', shown: true, title: 'Runtime 表', optional: true },
  },
  dialogs: { ask: { title: '创建任务', submit: '创建', fields: [
    { name: 'name', type: 'line', title: '名称' },
    { name: 'kind', type: 'enum', title: '类型', values: ['开发', 'Review', '测试', '其他'] },
    { name: 'goal', type: 'text', title: '目标', max: 8000 },
    { name: 'from', type: 'text', title: '来源', optional: true, max: 8000 },
    { name: 'os', type: 'enum', title: '想用的平台', values: ['不限', 'Linux', 'macOS', 'Windows'] },
    { name: 'runtime', type: 'record', title: '首选 Runtime', optional: true, description: '准备环境时默认选它。设备能不能用由工作区主人批准。' },
    { name: 'commit', type: 'line', title: '要检查的提交', optional: true, placeholder: '不填时用目标分支', description: '选了 PR 时是它的最新提交。' },
    { name: 'package', type: 'line', title: '候选包', optional: true, placeholder: '例如 buckyos-0.8.0.pkg', description: '填设备的候选包目录里的文件名。' },
    { name: 'slug', type: 'line', title: '英文名', optional: true, placeholder: '例如 login-retry', description: '用于目录和分支，不填时自动生成。' },
  ] } },
  samples: { task: { title: '任务样板' } },
  tables: { tasks: { title: '任务表' }, ops: { title: '操作记录表' } },
  config: {
    kind: { type: 'enum', title: '类型', values: ['开发', 'Review', '测试', '其他'], default: '开发' },
    name: { type: 'line', title: '默认名称' },
    goal: { type: 'text', title: '默认目标', max: 8000 },
    os: { type: 'enum', title: '默认平台', values: ['不限', 'Linux', 'macOS', 'Windows'], default: '不限' },
    runtime: { type: 'line', title: '默认 Runtime', description: '填 Runtime 表里的名称。' },
  },
}

const describe = ({ fields: f }) => '- ' + [f.主题 ?? f.标题 ?? f.名称, f.仓库 && f.编号 ? f.仓库 + ' #' + f.编号 : '', f.说明, f.来源, f.地址, f.分支].filter(Boolean).join('　')

export default async function main(ui) {
  const version = ui.page.params?.version
  if (!version) return ui.notice('请在版本工作台里使用这个按钮。')
  const picked = (await ui.block('picked').records()) ?? []
  const devices = await devicesOf(ui)
  const first = picked[0]?.fields
  const pull = picked.length === 1 && first.编号 && first.提交 ? first : null
  const usual = ui.config.runtime ? devices.find((one) => one.fields.名称 === ui.config.runtime) : null
  const answer = await ui.dialog('ask', {
    name: ui.config.name || (first?.主题 ?? first?.标题 ?? first?.名称 ?? ''), kind: ui.config.kind, goal: ui.config.goal ?? '', from: picked.map(describe).join('\n').slice(0, 8000),
    os: ui.config.os, ...(usual ? { runtime: usual } : {}), commit: pull?.提交 ?? (picked.length === 1 ? first.当前提交 : '') ?? '', package: '', slug: '',
  }, { choices: { runtime: devices } })
  if (answer.cancelled) return
  const { name, kind, goal, from, os, runtime, commit, slug } = answer.values
  if (slug && !/^[a-z0-9][a-z0-9-]{0,59}$/.test(slug)) throw Error('英文名只能用小写英文、数字和横线。')
  if (commit && !/^[0-9a-f]{7,64}$/.test(commit)) throw Error('提交请填写提交号，例如 1a2b3c4。')
  if (runtime && !suits(os)(runtime)) throw Error('「' + nameOf(runtime) + '」是 ' + runtime.fields.系统 + '，和想用的平台 ' + os + ' 不符。')
  const key = version + '/' + name
  const at = new Date().toISOString()
  const page = await ui.createPage('task', {
    key, title: name, params: { version, task: key }, open: true, link: true,
    rows: {
      tasks: [{ key, fields: {
        标识: key, 名称: name, 任务页: ui.newPage, 类型: kind, 状态: '未开始', 目标: goal, 来源: from, 平台: os, '首选 Runtime': runtime,
        对象仓库: pull?.仓库 ?? null, PR: pull?.编号 ?? null, 提交: commit, 候选包: answer.values.package, 英文名: slug || 'task-' + Math.random().toString(36).slice(2, 10), 版本: version, 创建时间: at,
      } }],
      ops: [{ key: 'new/' + key, fields: { 操作: '创建任务', 对象: name, 结果: '已创建', 目标: goal, 任务: key, 版本: version, 时间: at } }],
    },
  })
  const missing = ui.config.runtime && !usual ? '按钮预设的 Runtime「' + ui.config.runtime + '」不在 Runtime 表里，准备环境时请另选。' : ''
  return ui.notice((page.created ? '已创建任务「' + name + '」。' : '这个版本里已有「' + name + '」，已打开原来的任务页。') + missing)
}
