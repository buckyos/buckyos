export const contract = {
  blocks: { picked: { kind: 'records', title: '要做的主题或 PR', description: '创建时写进任务的来源，按钮按下前选中的行。', optional: true } },
  dialogs: { ask: { title: '创建任务', submit: '创建', fields: [
    { name: 'name', type: 'line', title: '名称' },
    { name: 'kind', type: 'enum', title: '类型', values: ['开发', 'Review', '测试', '其他'] },
    { name: 'goal', type: 'text', title: '目标', max: 8000 },
    { name: 'from', type: 'text', title: '来源', optional: true, max: 8000 },
    { name: 'slug', type: 'line', title: '英文名', optional: true, placeholder: '例如 login-retry', description: '用于目录和分支，不填时自动生成。' },
  ] } },
  samples: { task: { title: '任务样板' } },
  tables: { tasks: { title: '任务表' } },
  config: {
    kind: { type: 'enum', title: '类型', values: ['开发', 'Review', '测试', '其他'], default: '开发' },
    name: { type: 'line', title: '默认名称' },
    goal: { type: 'text', title: '默认目标', max: 8000 },
  },
}

const short = (text) => { let n = 5381; for (const c of text) n = (Math.imul(n, 33) ^ c.codePointAt(0)) >>> 0; return 'task-' + n.toString(36) }
const describe = ({ fields: f }) => '- ' + [f.主题 ?? f.标题 ?? f.名称, f.说明, f.来源, f.地址].filter(Boolean).join('　')

export default async function main(ui) {
  const version = ui.page.params?.version
  if (!version) return ui.notice('请在版本工作台里使用这个按钮。')
  const picked = (await ui.block('picked').records()) ?? []
  const first = picked[0]?.fields
  const answer = await ui.dialog('ask', {
    name: ui.config.name || (first?.主题 ?? first?.标题 ?? ''), kind: ui.config.kind, goal: ui.config.goal ?? '', from: picked.map(describe).join('\n').slice(0, 8000), slug: '',
  })
  if (answer.cancelled) return
  const { name, kind, goal, from, slug } = answer.values
  if (slug && !/^[a-z0-9][a-z0-9-]{0,59}$/.test(slug)) throw Error('英文名只能用小写英文、数字和横线。')
  const key = version + '/' + name
  const page = await ui.createPage('task', {
    key, title: name, params: { version, task: key }, open: true,
    rows: { tasks: [{ key, fields: { 标识: key, 名称: name, 任务页: ui.newPage, 类型: kind, 状态: '未开始', 目标: goal, 来源: from, 英文名: slug || short(key), 版本: version, 创建时间: new Date().toISOString() } }] },
  })
  return ui.notice(page.created ? '已创建任务「' + name + '」。' : '这个版本里已有「' + name + '」，已打开原来的任务页。')
}
