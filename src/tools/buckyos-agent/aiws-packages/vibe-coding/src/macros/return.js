async function run(aiws) {
  const { review: id, body, kind } = aiws.request.params
  const config = configuration(aiws.input('repos').rows(), aiws.input('policy').rows(), true)
  const review = aiws.input('reviews').rows().find((row) => row._id === id)
  if (!review) throw Error('找不到这份审查记录，请刷新后重试。')
  const item = aiws.input('items').rows().find((row) => row.标识 === review.PR)
  const repo = item && config.byName.get(String(item.仓库).toLowerCase())
  if (!repo) throw Error('这个 PR 的仓库不在配置里。')
  if (!body.trim()) throw Error('请填写要发送的意见。')
  const gh = aiws.runtime('github')
  const at = { repo: repo.path, number: item['PR 号'] }
  if (!(await ok(gh, 'login', {}))) throw Error('OOD1 上的 gh 未登录或登录已失效，请管理员处理。')
  const pull = JSON.parse(await must(gh, 'pull', at, '读取 PR'))
  if (pull.state !== 'OPEN') throw Error(item.编号 + ' 已经不是打开状态。')
  if (pull.headRefOid !== review.提交) throw Error('PR 有新的提交，这份审查已经过期。请重新 Review。')
  const mark = '<!-- aiws:review ' + review._id + ' ' + stamp(body) + ' -->'
  const find = async () => jsonLines(await must(gh, 'reviews', at, '核对已发送的意见')).find((r) => r.body.includes(mark))
  let sent = await find()
  if (!sent) {
    await gh.write('body', body.trim() + '\n\n审查的提交 ' + review.提交 + '\n\n' + mark + '\n')
    const made = await gh.exec(kind === 'request' ? 'request' : 'comment', at)
    if (!refused(made)) sent = await settle(find)
    if (!sent) throw Error(made.exit_code === 0 ? '意见已发送，但没有读回，请再次运行以核对。' : '发送审查意见失败。' + why(made))
  }
  aiws.result.rows('reviews', 'reviews', [{ _id: review._id, 已发送: sent.html_url }], { fields: ['已发送'] })
  record(aiws, { subject: item.编号 + ' · ' + item.标题, need: item._id, result: kind === 'request' ? '已要求修改' : '已发送意见', device: gh.info.name, report: sent.html_url + '\n\n' + body })
}
