export default async function main(aiws) {
  aiws.declare({
    inputs: {},
    params: { task: 'id' },
    commands: ['task.get'],
  })
  const { task, children, simulated } = await aiws.buckyos.command('task.get', { task_id: aiws.request.params.task })
  if (simulated) return aiws.result.text('progress', '预览')
  aiws.result.text('progress', [task, ...children.items].map(({ task_id, phase, progress }) => {
    const percent = progress?.percent
    return [task_id, phase, percent == null ? '' : percent + '%'].join(' ').trim()
  }).join('\n'))
}
