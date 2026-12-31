export const contract = {
  blocks: { list: { kind: 'record', title: '任务列表' } },
  dialogs: {
    ask: {
      title: '执行任务',
      submit: '下一步',
      fields: [
        { name: 'todo', type: 'record', title: '任务', readonly: true },
        { name: 'hint', type: 'text', title: '附加说明', optional: true, max: 2000 },
      ],
    },
  },
  backends: { run: { title: '要运行的后台宏' } },
}

export default async function main(ui) {
  const todo = await ui.block('list').selectedRecord()
  if (!todo) return ui.notice('请先在列表里选一条')
  const answer = await ui.dialog('ask', { todo })
  if (answer.cancelled) return
  return ui.callBackend('run', { todo: todo.record_id, hint: answer.values.hint })
}
