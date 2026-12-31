export const contract = {
  blocks: { line: { kind: 'record', title: '操作记录' } },
  tables: { ops: { title: '操作记录表', optional: true } },
}

export default async function main(ui) {
  const line = await ui.block('line').selectedRecord()
  if (!line) return ui.notice('请先选中一条记录。')
  if (!line.fields.运行) return ui.notice('这一条只改了页面上的内容，没有启动运行。对象和变更都写在记录里。')
  const end = await ui.openRun(line.fields.运行)
  if (!line.fields.结果 && ['failed', 'cancelled', 'interrupted'].includes(end?.state)) await ui.save({ ops: [{ id: line.record_id, fields: ending(end) }] })
}
