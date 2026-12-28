export default async function main(aiws) {
  aiws.declare({
    inputs: {},
    commands: [{ id: 'task.get', version: 1, resource: 'transcode', max_calls: 2 }],
  })
  const { buckyos } = aiws
  const root = await buckyos.command('task.get', { resource: 'transcode' })
  const child = await buckyos.command('task.get', { resource: 'transcode', child: 'transcode-720p' })
  function describe({ task, simulated }) {
    if (simulated) return '预览'
    const percent = task.progress?.percent
    return [task.task_id, task.phase, percent == null ? '' : percent + '%'].join(' ').trim()
  }
  aiws.result.text('progress', [root, child].map(describe).join('\n'))
}
