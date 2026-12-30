async function projectTool(aiws, action, args, resource = 'dev') {
  const receipt = await aiws.buckyos.command('external.run', { resource, request: { action, args, run_id: aiws.request.run_id } })
  if (receipt.state !== 'exited' || receipt.exit_code !== 0) {
    throw Error([receipt.state, receipt.exit_code == null ? '' : '退出码 ' + receipt.exit_code, receipt.error?.detail, receipt.stderr, receipt.op_id].filter(Boolean).join('　'))
  }
  if (receipt.stdout_truncated) throw Error('项目工具的回执被截断，请核对原操作 ' + receipt.op_id)
  const result = JSON.parse(receipt.stdout)
  if (!result || typeof result !== 'object' || Array.isArray(result)) throw Error('项目工具回执无效，请核对原操作 ' + receipt.op_id)
  return result
}

async function consult(aiws, tool, prompt, pull) {
  const { text, device } = await projectTool(aiws, pull ? 'review' : 'analyze', { tool, prompt, ...pull })
  return { text, device, answer: answerOf(text) }
}
