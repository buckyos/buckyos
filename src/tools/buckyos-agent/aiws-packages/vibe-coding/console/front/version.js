export const contract = {
  blocks: { versions: { kind: 'records', shown: true, title: '版本列表', optional: true }, hidden: { kind: 'records', shown: true, title: '收起的版本', optional: true } },
  dialogs: { ask: { title: '新建版本', submit: '新建', description: '建立版本文件夹、自由工作台和操作记录。任务页在创建任务时再建。', fields: [
    { name: 'name', type: 'line', title: '名称', placeholder: '例如 0.8.0' },
    { name: 'base', type: 'line', title: '目标分支', optional: true, placeholder: '例如 release/0.8', description: '主仓从它开始。不填时用仓库表里的目标分支。' },
    { name: 'note', type: 'text', title: '说明', optional: true, max: 2000 },
    { name: 'current', type: 'boolean', title: '设为默认版本', optional: true },
  ] } },
  samples: { version: { title: '版本样板' } },
  tables: { versions: { title: '版本表' } },
}

export default async function main(ui) {
  const known = [...(await ui.block('versions').records()) ?? [], ...(await ui.block('hidden').records()) ?? []]
  const answer = await ui.dialog('ask', { current: known.length === 0 })
  if (answer.cancelled) return
  const { name, base, note, current } = answer.values
  const others = current ? known.filter((one) => one.fields.默认).map((one) => ({ id: one.record_id, fields: { 默认: false } })) : []
  const page = await ui.createPage('version', {
    key: name, title: name, params: { version: name }, open: true,
    rows: { versions: [{ key: name, fields: { 标识: name, 名称: name, 工作台: ui.newPage, 状态: '进行中', 默认: Boolean(current), 目标分支: base, 说明: note, 创建时间: new Date().toISOString() } }, ...others] },
  })
  return ui.notice(page.created ? '已新建「' + name + '」。' : '已有名为「' + name + '」的版本，已打开它。')
}
