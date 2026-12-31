export const contract = {
  dialogs: {
    ask: { title: '记一句话', fields: [{ name: 'note', type: 'line', title: '内容' }] },
  },
}

export default async function main(ui) {
  const answer = await ui.dialog('ask')
  if (answer.cancelled) return
  return ui.notice(`你写的是：${answer.values.note}`)
}
