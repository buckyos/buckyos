export const contract = {
  blocks: { versions: { kind: 'records', shown: true, title: '版本列表' }, hidden: { kind: 'records', shown: true, title: '收起的版本', optional: true }, picked: { kind: 'record', title: '选中的版本' } },
  tables: { versions: { title: '版本表' } },
}

export default async function main(ui) {
  const picked = await ui.block('picked').selectedRecord()
  if (!picked) return ui.notice('请先在版本列表里选择一行。')
  const rows = [...await ui.block('versions').records(), ...(await ui.block('hidden').records()) ?? []]
    .filter((one) => Boolean(one.fields.默认) !== (one.record_id === picked.record_id))
    .map((one) => ({ id: one.record_id, fields: { 默认: one.record_id === picked.record_id } }))
  if (rows.length) await ui.save({ versions: rows })
  return ui.notice('默认版本是「' + picked.fields.名称 + '」。')
}
