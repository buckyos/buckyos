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
    foot = h('div', { class: 'row wrap' }, act('更新需求', () => launch('plan', { need: item._id }, { 需求: item.标题 })), split ? act('批准计划', () => openItem(item), true) : act('开始开发', () => launch('develop', { need: item._id }, { 需求: item.标题 }), true))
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

function lane(id, items, name, plan, empty) {
  const box = el(id)
  box.parentElement.querySelector('b').textContent = items.length
  const top = box.scrollTop
  box.replaceChildren(...(items.length ? items.map((item) => ticket(item, name, plan)) : [h('div', { class: 'blank' }, empty)]))
  box.scrollTop = top
}

async function audit(item) {
  await launch('audit', { pull: item._id }, { 需求: item.标题, PR: item.编号, 分支: item.分支, 目标分支: item.目标分支 })
  await openItem(item)
}

function wires() {
  const svg = el('wires')
  svg.replaceChildren()
  const from = innerHeight / 2
  for (const card of [...document.querySelectorAll('#drafts .ticket[data-note], #active .ticket[data-note]')].slice(0, 8)) {
    const b = card.getBoundingClientRect()
    const box = card.parentElement.getBoundingClientRect()
    if (b.bottom <= box.top || b.top >= box.bottom) continue
    const to = Math.max(box.top + 6, Math.min(box.bottom - 6, b.top + b.height / 2))
    const path = document.createElementNS(SVG, 'path')
    path.setAttribute('d', 'M0 ' + from + ' C10 ' + from + ' 6 ' + to + ' ' + b.left + ' ' + to)
    svg.append(path)
  }
}

async function paintBoard(config) {
  hasRepositories = Boolean(config)
  el('sync').hidden = el('scan').hidden = el('organize').hidden = !hasRepositories
  const [items, plan, notes] = await Promise.all([rows('items'), rows('plan'), aiws.outline('main-content', 1)])
  noted = new Set(notes.filter((entry) => entry.type_id === 'buckyos.annotation').map((entry) => entry.entity_id))
  const live = items.filter((item) => item.关闭 !== true)
  const needs = live.filter((item) => item.类型 !== 'PR')
  const pulls = live.filter((item) => item.类型 === 'PR')
  const reviewing = pulls.filter((item) => stageOf(item) === 'Review 中' && item.提交 === item.已审提交)
  lane('drafts', needs.filter((item) => stageOf(item) === '需求文档'), 'draft', plan, hasRepositories ? '可直接新建需求，也可以用「整理意图」汇总便签和 Issue' : '点「新建需求」记录第一条需求')
  lane('active', [...needs.filter((item) => stageOf(item) !== '需求文档'), ...reviewing], 'active', plan, '批准开发计划后会出现在这里')
  lane('reviews', pulls.filter((item) => !reviewing.includes(item)), 'review', plan, hasRepositories ? '扫描 PR，查看待审查的改动' : '连接 GitHub 后可以扫描 PR')
  requestAnimationFrame(wires)
}
