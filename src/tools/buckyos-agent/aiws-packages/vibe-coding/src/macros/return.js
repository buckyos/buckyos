async function run(aiws) {
  const { review: id, body, kind } = aiws.request.params
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const review = aiws.input('reviews').rows().find((row) => row._id === id)
  if (!review) throw Error('找不到这份审查记录，请刷新后重试。')
  const item = aiws.input('items').rows().find((row) => row.标识 === review.PR)
  const repo = item && config.byName.get(String(item.仓库).toLowerCase())
  if (!repo) throw Error('这个 PR 的仓库不在配置里。')
  if (!body.trim()) throw Error('请填写要发送的意见。')
  const at = { resource: 'github', repo: repo.path, number: item['PR 号'] }
  const { pull } = await aiws.buckyos.command('github.pull', at)
  if (pull.state !== 'OPEN') throw Error(item.编号 + ' 已经不是打开状态。')
  if (pull.headRefOid !== review.提交) throw Error('PR 有新的提交，这份审查已经过期。请重新 Review。')
  const key = review._id + '-' + stamp(kind + body)
  const sent = await aiws.buckyos.command('github.review', { ...at, key, head: review.提交, kind, body: body.trim() })
  aiws.result.rows('reviews', 'reviews', [{ _id: review._id, 已发送: sent.html_url }], { fields: ['已发送'] })
  record(aiws, { subject: item.编号 + ' · ' + item.标题, need: item._id, result: kind === 'request' ? '已要求修改' : '已发送意见', report: sent.html_url + '\n\n' + body })
}
