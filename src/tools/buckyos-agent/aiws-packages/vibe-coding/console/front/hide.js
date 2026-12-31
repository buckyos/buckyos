export const contract = {
  blocks: { picked: { kind: 'record', title: '选中的版本' } },
  tables: { versions: { title: '版本表' } },
  config: { hide: { type: 'boolean', title: '收起', description: '关闭时是恢复。', default: true } },
}

export default async function main(ui) {
  const picked = await ui.block('picked').selectedRecord()
  if (!picked) return ui.notice('请先在版本列表里选择一行。')
  const { hide } = ui.config
  const page = picked.fields.工作台
  await ui.save({ versions: [{ id: picked.record_id, fields: { 隐藏: hide } }] }, page ? { pages: [{ page, folder: true, listed: !hide }] } : {})
  return ui.notice(hide ? '「' + picked.fields.名称 + '」已收起。它的画布、任务和记录都在，链接和搜索仍能打开。' : '「' + picked.fields.名称 + '」已恢复。')
}
