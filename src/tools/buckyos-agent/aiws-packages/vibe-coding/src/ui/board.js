const stageOf = (item) => item.阶段 || (item.类型 === 'PR' ? '待 Review' : '需求文档')
const pageOf = (item) => (item.类型 === 'PR' ? item.画布 || 'pull-' + stamp(item.标识) : 'req-' + item._id)

let noted = new Set()
let hasRepositories = false

async function openItem(item) {
  if (item.类型 !== 'PR') return go(pageOf(item))
  const id = pageOf(item)
  if (await aiws.openPage(id)) return
  await aiws.page(
    {
      seed: id,
      title: 'Review · ' + item.编号,
      layout: 'flow',
      config: { interactive: true },
      blocks: [
        { id: 'work', payload: { title: '审查', view: { type: 'html' } } },
        { id: 'notes', text: '在这里补充讨论和结论。', payload: { view: { type: 'richtext' } } },
      ],
    },
    false,
  )
  await save('items', item._id, { 画布: id }, '记录审查画布')
  await aiws.openPage(id)
}

function ticket(item, lane, plan) {
  const mine = plan.filter((row) => row.需求 === item._id)
  const code = h('div', { class: 'row' }, icon(lane === 'review' || item.类型 === 'PR' ? 'review' : lane), h('span', { class: 'code' }, item.编号 || '需求'), item.样例 ? h('span', { class: 'badge' }, '样例') : null, lane === 'active' ? badge(stageOf(item)) : null, owner(item))
  let foot
  if (lane === 'draft' && !hasRepositories) {
    foot = h('div', { class: 'row' }, act(mine.length ? '查看计划' : '自己写计划', () => openItem(item)))
  } else if (lane === 'draft') {
    const split = mine.length
    foot = h('div', { class: 'row wrap' }, act('更新需求', () => launch('plan', { need: item._id }, { 需求: item.标题 })), split ? act('批准计划', () => openItem(item), true) : act('开始开发', () => splitPlan(item), true))
  } else if (item.类型 === 'PR') {
    foot = h('div', { class: 'row' }, h('span', { class: 'mono cut grow quiet', title: item.来源 }, item.分支), lane === 'review' ? act('开始 Review', () => audit(item), true) : badge('检查' + (item.检查 || '未知')))
  } else {
    const done = mine.filter(isDone).length
    const waiting = mine.find((row) => !isDone(row) && ['等待指令', '待确认', '失败', '验证未通过'].includes(row.执行状态))
    const fill = h('i')
    fill.style.width = (mine.length ? (100 * done) / mine.length : 0) + '%'
    foot = h('div', { class: 'row quiet' }, h('span', { class: 'meter' }, fill), h('span', {}, done + ' / ' + mine.length + ' 项'), h('span', { class: 'cut grow' }, waiting ? waiting.执行状态 + '　' + waiting.任务 : ''))
  }
  const open = () => openItem(item)
  return h(
    'article',
    {
      class: 'ticket',
      tabIndex: 0,
      'data-key': item._id,
      'data-code': item.编号,
      'data-note': refs(item.来源).some((id) => noted.has(id)) || null,
      'aria-label': item.编号 + ' ' + item.标题,
      onclick: open,
      onkeydown: (event) => event.target === event.currentTarget && event.key === 'Enter' && open(),
    },
    code,
    h('h3', { class: 'cut', title: item.标题 }, item.标题),
    foot,
  )
}

function lane(id, cards, empty) {
  const box = el(id)
  box.parentElement.querySelector('b').textContent = cards.length
  const top = box.scrollTop
  box.replaceChildren(...(cards.length ? cards : [h('div', { class: 'blank' }, empty)]))
  box.scrollTop = top
}

async function audit(item) {
  await launch('audit', { pull: item._id }, { 需求: item.标题, PR: item.编号, 分支: item.分支, 目标分支: item.目标分支 })
  await openItem(item)
}

const issueRef = (issue) => issue.仓库 + '#' + issue.编号
const inactive = (issue) => issue['GitHub 状态'] === 'closed' || issue.处理 === '不处理'

async function issueSyncByRepo() {
  const latest = new Map()
  if (!aiws.bindings.sync?.capabilities?.includes('read')) return latest
  const progress = await aiws.input('sync').rows({ fields: ['仓库', '上次结果', '问题', '时间'] })
  for (const row of progress) {
    const old = latest.get(row.仓库)
    if (old && Date.parse(old.时间) > Date.parse(row.时间)) continue
    latest.set(row.仓库, row)
  }
  return latest
}

function showIssueSync(config, progress, issues) {
  const box = el('sync-status')
  const warnings = (config?.repos ?? []).map((repo) => progress.get(repo.alias)).filter((row) => row?.问题)
  box.hidden = !warnings.length
  if (!warnings.length) return box.replaceChildren()
  const counts = new Map()
  for (const issue of issues) counts.set(issue.仓库, (counts.get(issue.仓库) || 0) + 1)
  box.replaceChildren(
    h('ul', { class: 'grow' }, warnings.map((row) => h('li', { class: 'text', 'data-repo': row.仓库 },
      h('strong', {}, row.仓库), '　已收录 ' + (counts.get(row.仓库) || 0) + ' 条 Issue　', row.上次结果, '　', row.问题,
    ))),
    warnings.some((row) => row.上次结果?.startsWith('失败'))
      ? act('核对同步设置', () => go('settings'))
      : act('继续同步', () => el('sync').click()),
  )
}

function sticky(props, heading, status, title, body) {
  return h('button', { type: 'button', class: 'sticky', ...props },
    h('span', { class: 'row' }, h('span', { class: 'grow cut', title: heading }, heading), h('span', { class: 'state' }, status)),
    h('strong', { title }, title),
    h('span', { class: 'excerpt' }, String(body ?? '').replace(/\s+/g, ' ').trim()),
  )
}

function issueNote(issue, linked) {
  const state = issue['GitHub 状态'] === 'closed' ? '已关闭' : issue.处理 === '待整理' && linked ? '已整理' : issue.处理
  const open = () => openDialog(
    issueRef(issue) + ' · 只读',
    [
      h('h3', {}, issue.标题),
      h('p', { class: 'quiet' }, [state, issue.作者, when(issue.更新时间)].filter(Boolean).join(' · ')),
      h('div', { class: 'text' }, issue.正文 || '暂无正文'),
      issue.人工补充 ? h('div', { class: 'text' }, h('h3', {}, '人工补充'), issue.人工补充) : null,
    ],
    () => issue['Issue 地址'] ? [copyLink(issue['Issue 地址'], '复制 Issue 链接')] : [],
    '关闭',
  )
  return sticky({ 'data-issue': issue._id, 'data-inactive': inactive(issue) || null, onclick: open }, issueRef(issue), state, issue.标题, issue.正文)
}

function candidateNote(row, names, doc) {
  const sources = refs(row.来源)
  const labels = sources.map((id) => {
    const entry = names.get(id)
    return entry?.issue ? issueRef(entry.issue) : entry?.note ? '手写便签' : '来源已删除'
  })
  const open = () => {
    if (doc) return openItem(doc)
    openDialog('确认候选需求', candidateBox(row, names, () => el('dialog').close()), () => [
      act('查看全部候选', () => go('intents')),
    ])
  }
  return sticky({
    'data-candidate': doc ? null : row._id,
    'data-accepted': doc?._id,
    'data-sources': sources.join(','),
    onclick: open,
  }, labels.join('、') || '候选需求', doc ? '已接受 · ' + doc.编号 : '待确认', row.标题, row.正文)
}

function wires() {
  const svg = el('wires')
  svg.replaceChildren()
  const origin = svg.getBoundingClientRect()
  const visible = (id, key) => {
    const stack = el(id)
    const box = stack.getBoundingClientRect()
    const cards = new Map()
    for (const node of stack.children) {
      const id = node.dataset[key] ?? node.dataset.accepted
      if (!id) continue
      const r = node.getBoundingClientRect()
      if (r.top >= box.bottom) break
      if (r.bottom <= box.top) continue
      const y = (Math.max(r.top, box.top) + Math.min(r.bottom, box.bottom)) / 2
      cards.set(id, { node, left: r.left - origin.left, right: r.right - origin.left, y: y - origin.top })
    }
    return cards
  }
  const connect = (a, b) => {
    const mid = (a.right + b.left) / 2
    const path = document.createElementNS(SVG, 'path')
    path.setAttribute('d', 'M' + a.right + ' ' + a.y + ' C' + mid + ' ' + a.y + ' ' + mid + ' ' + b.y + ' ' + b.left + ' ' + b.y)
    svg.append(path)
  }
  const issues = visible('issues', 'issue')
  const drafts = visible('drafts', 'key')
  const handwritten = { right: 0, y: innerHeight / 2 }
  const linked = new Set()
  for (const card of visible('candidates', 'candidate').values()) {
    for (const id of refs(card.node.dataset.sources)) {
      if (issues.has(id)) connect(issues.get(id), card)
      else if (noted.has(id)) connect(handwritten, card)
    }
    const need = card.node.dataset.accepted
    if (drafts.has(need)) {
      connect(card, drafts.get(need))
      linked.add(need)
    }
  }
  for (const [id, card] of [...drafts, ...visible('active', 'key')]) {
    if (card.node.dataset.note && !linked.has(id)) connect(handwritten, card)
  }
}

async function paintBoard(config, mine) {
  const [items, plan, inbox, candidates, progress] = await Promise.all([rows('items'), rows('plan'), rows('inbox'), rows('candidates'), issueSyncByRepo()])
  const names = await sourcesOf(inbox)
  if (mine !== version) return
  hasRepositories = Boolean(config)
  el('sync').hidden = el('scan').hidden = el('organize').hidden = !hasRepositories
  el('prepare-project').hidden = !canConfigure || !config || Boolean(config.project)
  noted = new Set([...names].filter(([, entry]) => entry.note).map(([id]) => id))
  const live = items.filter((item) => item.关闭 !== true)
  const needs = live.filter((item) => item.类型 !== 'PR')
  const pulls = live.filter((item) => item.类型 === 'PR')
  const reviewing = pulls.filter((item) => stageOf(item) === 'Review 中' && item.提交 === item.已审提交)
  const docs = new Map(needs.filter((item) => stageOf(item) === '需求文档').map((item) => [item._id, item]))
  const pending = pendingRequirements(candidates)
  const linked = new Set(pending.flatMap((row) => refs(row.来源)))
  const accepted = candidates.filter((row) => row.类型 !== '修订' && row.决定 === '已接受' && docs.has(row.需求))
  const proposals = [...accepted, ...pending]
  const order = new Map([...new Set(proposals.flatMap((row) => refs(row.来源)))].map((id, i) => [id, i]))
  const issues = inbox.filter((issue) => !issue.样例).sort((a, b) => Number(inactive(a)) - Number(inactive(b)) || (order.get(a._id) ?? -1) - (order.get(b._id) ?? -1))
  showIssueSync(config, progress, issues)
  lane('issues', issues.map((issue) => issueNote(issue, linked.has(issue._id))), hasRepositories ? '点「同步 Issue」收集仓库里的原始意图' : '连接 GitHub 后在这里查看 Issue')
  lane('candidates', proposals.map((row) => candidateNote(row, names, docs.get(row.需求))), '整理意图后，在这里审阅候选需求')
  lane('drafts', [...docs.values()].map((item) => ticket(item, 'draft', plan)), '接受候选需求，或直接新建需求')
  lane('active', [...needs.filter((item) => stageOf(item) !== '需求文档'), ...reviewing].map((item) => ticket(item, 'active', plan)), '批准开发计划后会出现在这里')
  lane('reviews', pulls.filter((item) => !reviewing.includes(item)).map((item) => ticket(item, 'review', plan)), hasRepositories ? '扫描 PR，查看待审查的改动' : '连接 GitHub 后可以扫描 PR')
  requestAnimationFrame(wires)
}
