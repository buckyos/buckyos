const NEED = PAGE?.startsWith('req-') ? PAGE.slice(4) : ''

async function paintNeed() {
  const [items, all, checks, deliveries, pulls, candidates] = await Promise.all([rows('items'), rows('plan'), rows('verify'), rows('deliveries'), rows('pulls'), rows('candidates')])
  const item = items.find((row) => row._id === NEED)
  if (!item) return [h('div', { class: 'blank' }, '这条需求已移除。'), act('版本主画布', () => go('main'))]
  const { config, problem, repos } = await settings()
  const noRepository = !repos.some((row) => !row.样例)
  const plan = planOf(all, NEED)
  const doc = aiws.bindings.doc ? await aiws.input('doc').markdown() : ''
  let todos = []
  let wrong = problem
  if (config && plan.length) {
    try {
      todos = readPlan(config, plan, all)
    } catch (error) {
      wrong = error.message
    }
  }
  const history = checks.filter((row) => row.需求 === NEED).sort((a, b) => (a.时间 < b.时间 ? 1 : -1))
  const delivery = deliveries.filter((row) => row.需求 === NEED).sort((a, b) => (a.验收时间 < b.验收时间 ? 1 : -1))[0]
  const drafts = candidates.filter((row) => row.类型 === '修订' && row.需求 === NEED && row.决定 === '待决定')
  const revise = () => launch('plan', { need: NEED }, { 需求: item.标题 })
  return [
    h('div', { class: 'row wrap' }, h('button', { type: 'button', class: 'link', onclick: () => go('main') }, '← 版本主画布'), h('span', { class: 'code quiet' }, item.编号), h('span', { class: 'grow' }), badge(stageOf(item)), owner(item)),
    item.样例 ? h('div', { class: 'box alert' }, '这是样例，用来了解流程，不会在设备上执行。添加自己的仓库和需求后再运行。') : null,
    drafts.map((row) => revision(row, doc)),
    wrong && !item.样例 ? h('div', { class: noRepository ? 'box' : 'box bad' }, h('p', {}, wrong), h('div', { class: 'actions' }, act('工作区配置', () => go('settings')))) : null,
    nextMove({ item, plan, todos, config, doc, history, delivery, revise }),
    plan.length ? h('div', { class: 'box' }, h('div', { class: 'row' }, h('h3', { class: 'grow' }, '开发计划　' + plan.filter(isDone).length + ' / ' + plan.length), act('添加 TODO', () => editTodo(item, null, plan))), h('ul', { class: 'list' }, plan.map((row) => h('li', {}, todoRow(row, item, plan))))) : null,
    history.length ? verified(history, todos, doc, item) : null,
    delivery ? delivered(delivery, pulls, item) : null,
  ]
}

function revision(row, doc) {
  const stale = row.原文摘要 !== stamp(doc)
  return h(
    'div',
    { class: 'box alert' },
    h('div', { class: 'row wrap' }, h('h3', {}, '修订稿待确认'), stale ? badge('文档已变，过期') : null, h('span', { class: 'quiet' }, when(row.时间))),
    row.差异 ? h('div', { class: 'text' }, row.差异) : null,
    row.待决问题 ? h('div', {}, h('h3', {}, '待决问题'), h('div', { class: 'text' }, row.待决问题)) : null,
    report('查看修订后的全文', row.正文),
    h(
      'div',
      { class: 'actions' },
      act('接受修订', async () => {
        if ((await aiws.input('doc').markdown()) !== doc || stale) throw Error('文档在整理之后改过，请重新更新需求。')
        await aiws.batch(async () => {
          await aiws.text('doc').setMarkdown(row.正文)
          await aiws.table('candidates').upsert([{ _id: row._id, 决定: '已接受' }])
        }, '接受需求修订')
      }, true),
      act('退回', () => save('candidates', row._id, { 决定: '已退回' }, '退回需求修订')),
    ),
  )
}

function nextMove({ item, plan, todos, config, doc, history, delivery, revise }) {
  const box = (text, ...buttons) => h('div', { class: 'box next' }, h('p', {}, text), h('div', { class: 'actions' }, buttons))
  const split = () => launch('develop', { need: NEED }, { 需求: item.标题 })
  if (!config && !item.样例) return plan.length ? null : box('可以先写计划，准备自动开发时再配置仓库和设备。', act('自己写计划', () => editTodo(item, null, plan), true))
  if (!plan.length)
    return box('确认需求后开始开发，会按各仓库的现状拆出计划，由你批准。', act('开始开发', split, true), act('更新需求', revise), act('自己写计划', () => editTodo(item, null, plan)))
  if (!todos.length) return null
  if (todos.some((todo) => !todo.base))
    return box(
      '检查每一项的仓库、分支、系统和验证方法。批准后在 OOD1 的受管仓库建立分支并固定基线。',
      act('批准开发计划', () => launch('start', { need: NEED }), true),
      todos.every((todo) => !todo.base) ? act('重新拆分', split) : null,
      act('更新需求', revise),
    )
  const next = todos.find((todo) => !todo.done)
  if (next) return upNext(next, item, plan)
  const final = finalCheck(todos, history, doc)
  if (!final.ok) return box('全部任务已确认。' + final.why, act('运行 DV', () => launch('verify', { need: NEED }), true))
  if (!delivery || delivery.版本摘要 !== final.digest || delivery.验证记录 !== final.check.运行 || delivery.验收 !== '通过')
    return box('联合验证通过。请人工验收，再决定是否交付到 GitHub。', act('验收', () => accept(item, todos, config, final), true), act('重新运行 DV', () => launch('verify', { need: NEED })))
  return null
}

function upNext(todo, item, plan) {
  const { row } = todo
  const state = todo.state || '已准备'
  const again = state !== '已准备'
  const run = () => launch('step', { todo: todo.id, os: todo.system, prompt: expand(todo.prompt, todoVars(item.标题, todo)) })
  return h(
    'div',
    { class: 'box next' },
    h('div', { class: 'row wrap' }, h('span', { class: 'quiet' }, '下一项'), h('h3', { class: 'grow' }, todo.title), badge(state)),
    h('p', { class: 'mono text' }, todo.repo.path + '　' + todo.branch + ' → ' + todo.repo.base),
    h('p', { class: 'quiet' }, '开发环境　' + SYSTEMS[todo.system] + (row.开发环境?.trim() ? '' : '（默认）') + (row.设备 ? '　上次在 ' + row.设备 + ' · ' + row.执行器 : '')),
    row.待决问题 ? h('div', {}, h('h3', {}, '等你回答'), h('div', { class: 'text' }, row.待决问题)) : null,
    row.摘要 ? h('div', { class: 'report text' }, row.摘要) : null,
    row.验证 ? h('p', { class: 'quiet' }, row.验证 + (todo.head ? '　提交 ' + todo.head.slice(0, 12) : '')) : null,
    row.未提交 ? h('p', { class: 'quiet' }, row.设备 + ' 上有 ' + row.未提交 + '没有提交，请在同一台设备继续。') : null,
    h(
      'div',
      { class: 'actions' },
      state === '待确认' ? act('确认完成', () => finish(todo), true) : null,
      act(again ? '继续执行' : '执行下一项', run, state !== '待确认'),
      act('TODO 设置', () => editTodo(item, row, plan)),
      todo.head ? act('试跑 DV', () => launch('verify', { need: NEED })) : null,
    ),
  )
}

async function finish(todo) {
  await seen('plan', [todo.row], ['执行状态', '提交'])
  await save('plan', todo.id, { 状态: 'done', 执行状态: '已确认' }, '确认 TODO 完成')
}

function todoRow(row, item, plan) {
  return h(
    'div',
    { class: 'row' },
    h('span', { class: 'tick' + (isDone(row) ? ' on' : ''), 'aria-label': isDone(row) ? '已完成' : '未完成' }),
    h('div', { class: 'grow' }, h('div', { class: 'cut' }, row.任务), h('div', { class: 'cut quiet mono' }, [row.仓库, row.分支, SYSTEMS[platform(row.开发环境)] ?? row.开发环境].filter(Boolean).join(' · '))),
    row.执行状态 ? badge(isDone(row) ? '已完成' : row.执行状态) : null,
    act('设置', () => editTodo(item, row, plan)),
  )
}

async function editTodo(item, row, plan) {
  const { repos } = await settings()
  const template = (await rows('templates')).find((one) => one._id === 'step')?.提示词 ?? ''
  const inputs = {
    任务: h('input', { value: row?.任务 ?? '', maxLength: 160 }),
    仓库: h('select', {}, repos.filter((r) => Boolean(r.样例) === Boolean(item.样例) || r.仓库 === row?.仓库).map((r) => h('option', { value: r.仓库 }, r.仓库))),
    分支: h('input', { value: row?.分支 ?? '', placeholder: 'feat/…', maxLength: 200 }),
    开发环境: h('select', {}, h('option', { value: '' }, '未指定（用 Linux）'), Object.values(SYSTEMS).map((name) => h('option', { value: name }, name))),
    验证方法: h('input', { value: row?.验证方法 ?? '', placeholder: '例如检查导出的 CSV 内容', maxLength: 400 }),
    命令提示词: h('textarea', { rows: 8, maxLength: 12000, value: row ? (row.命令提示词 ?? '') : template }),
  }
  if (row) {
    inputs.仓库.value = row.仓库
    inputs.开发环境.value = row.开发环境?.trim() ? (SYSTEMS[platform(row.开发环境)] ?? '') : ''
  }
  const fixed = Boolean(row?.基线)
  const unbound = !fixed && !inputs.仓库.options.length
  if (unbound) inputs.仓库.append(h('option', { value: '' }, '稍后配置'))
  inputs.仓库.disabled = fixed || unbound
  inputs.分支.disabled = fixed
  openDialog(
    row ? 'TODO 设置' : '添加 TODO',
    [
      field('任务', inputs.任务),
      h('div', { class: 'pair' }, field('仓库', inputs.仓库), field('开发分支', inputs.分支), field('开发环境', inputs.开发环境)),
      fixed ? h('p', { class: 'quiet' }, '计划批准后仓库和分支不能改。需要换的话，请另加一条 TODO。') : null,
      field('验证方法', inputs.验证方法),
      field('命令提示词', inputs.命令提示词),
      h('p', { class: 'quiet' }, '只保存到这条 TODO。执行时会填入 {{任务}}、{{仓库}}、{{分支}}、{{开发环境}} 等变量。'),
      act('从工作区重新复制', () => (inputs.命令提示词.value = template)),
    ],
    (close) =>
      act('保存', async () => {
        const values = Object.fromEntries(Object.entries(inputs).map(([name, input]) => [name, input.value.trim()]))
        if (!values.任务) throw Error('请填写任务。')
        if ((!unbound || values.分支) && !validRef(values.分支)) throw Error('请填写开发分支，只用字母、数字、/ . _ -。')
        if (!values.命令提示词) throw Error('请填写命令提示词。')
        const all = await rows('plan')
        const others = all.filter((one) => one._id !== row?._id)
        if (values.仓库 && others.some((one) => one.仓库 === values.仓库 && one.分支 === values.分支)) throw Error(values.仓库 + ' 的 ' + values.分支 + ' 已被占用。')
        if (row) await seen('plan', [row], Object.keys(values))
        if (row) await save('plan', row._id, values, '修改 TODO')
        else await commit([insert('plan', 't' + uid(), { ...values, 需求: item._id, 状态: 'todo', 顺序: orderKeys(planOrder(all).at(-1)?.顺序, 1)[0], 执行状态: '待批准', ...(item.样例 ? { 样例: true } : {}) })], '添加 TODO')
        close()
      }, true),
  )
}

function verified(history, todos, doc, item) {
  const [latest, ...older] = history
  const current = todos.length && todos.every((todo) => todo.head) && Boolean(finalCheck(todos, [latest], doc).digest)
  return h(
    'div',
    { class: 'box' },
    h('div', { class: 'row wrap' }, h('h3', {}, '联合验证'), badge(latest.结论), latest.最终组合 === true ? null : badge('部分组合'), current || latest.最终组合 !== true ? null : badge('已过期'), h('span', { class: 'quiet' }, latest.环境 + '　' + when(latest.时间))),
    h('div', { class: 'mono text quiet' }, latest.版本),
    report('查看记录', latest.报告, latest.结论 !== '通过'),
    latest.结论 === '通过' ? null : h('div', { class: 'actions' }, act('转成补充意图', () => toIntent('联合验证' + latest.结论, clip(latest.报告, 3000), '来自 ' + item.编号 + ' 的联合验证 ' + latest.运行, item.编号))),
    older.length ? h('details', { ontoggle: fit }, h('summary', {}, '更早的 ' + older.length + ' 次'), older.map((row) => report(when(row.时间) + '　' + row.结论, row.报告))) : null,
  )
}

function delivered(row, pulls, item) {
  const mine = pulls.filter((one) => one.交付标识 === row.交付标识)
  return h(
    'div',
    { class: 'box' + (row.问题 ? ' alert' : '') },
    h('div', { class: 'row wrap' }, h('h3', {}, '验收与交付'), badge(row.验收 === '通过' ? '验收通过' : '验收退回'), row.验收 === '通过' ? badge(row.交付状态) : null, h('span', { class: 'quiet' }, when(row.验收时间))),
    row.说明 ? h('p', { class: 'text' }, row.说明) : null,
    row['主 Issue'] ? h('div', { class: 'row' }, h('span', { class: 'cut grow mono' }, row['主 Issue']), copyLink(row['主 Issue'], '复制')) : null,
    mine.length
      ? h('ul', { class: 'list' }, mine.map((one) => h('li', { class: 'row wrap' }, h('span', { class: 'mono grow cut' }, one['PR 地址'] || one.仓库 + ' · ' + one.分支), badge(one.状态), one['PR 地址'] ? copyLink(one['PR 地址'], '复制') : null, one.问题 ? h('p', { class: 'text quiet whole' }, one.问题) : null)))
      : null,
    row.问题 && !mine.some((one) => one.问题) ? h('p', { class: 'text' }, row.问题) : null,
    row.验收 === '通过' && row.交付状态 !== '已交付' ? h('div', { class: 'actions' }, act(mine.length ? '继续交付' : '创建主 Issue 和 PR', () => launch('pr', { delivery: row._id }), true)) : null,
  )
}

async function accept(item, todos, config, final) {
  if (item.样例) throw Error('这是样例，不能交付。')
  const names = await sourcesOf()
  const sources = refs(item.来源).map((id) => names.get(id)).filter(Boolean)
  const text = issueText({ item, doc: await aiws.input('doc').markdown(), sources, check: final.check, todos })
  const body = h('textarea', { rows: 14, maxLength: 40000, value: text })
  const reason = h('textarea', { rows: 3, maxLength: 2000, placeholder: '退回时写明原因' })
  const decide = async (pass, close) => {
    const [all, checks, doc] = await Promise.all([rows('plan'), rows('verify'), aiws.input('doc').markdown()])
    const current = (await settings()).config
    if (!current || current.primary.path !== config.primary.path || current.draft !== config.draft) throw Error('仓库设置刚变过，请重新验收。')
    const now = finalCheck(readPlan(current, planOf(all, NEED), all), checks.filter((row) => row.需求 === NEED), doc)
    if (!now.ok || now.digest !== final.digest || now.check.运行 !== final.check.运行) throw Error('提交、文档或验证结果刚变过，请重新验收。')
    if (!pass && !reason.value.trim()) throw Error('请写明退回的原因。')
    const id = 'd' + uid()
    await commit(
      [
        insert('deliveries', id, {
          交付标识: uid() + uid(),
          需求: NEED,
          需求标题: line(item.标题, 180),
          验收: pass ? '通过' : '退回',
          交付状态: pass ? '待创建' : '',
          验收人: aiws.context.principal ?? '',
          验收时间: new Date(aiws.serverNow()).toISOString(),
          说明: reason.value.trim(),
          主仓库: config.primary.path,
          '草稿 PR': config.draft,
          交付清单: JSON.stringify(deliveryList(todos, final.bases)),
          正文: body.value,
          验证记录: final.check.运行,
          版本摘要: final.digest,
        }),
        ...(await revise('items', { [NEED]: { 阶段: pass ? '已验收' : '开发中' } })),
      ],
      pass ? '人工验收通过' : '人工验收退回',
    )
    close()
    if (pass) await launch('pr', { delivery: id })
  }
  openDialog(
    '人工验收',
    [
      h('ul', { class: 'list' }, todos.map((todo) => h('li', {}, h('div', {}, todo.title), h('div', { class: 'mono text quiet' }, todo.repo.path + '　' + todo.branch + ' → ' + todo.repo.base + '　' + final.bases.get(todo.repo.path) + '\n' + todo.head)))),
      h('p', {}, '主 Issue 建在 ' + config.primary.path + '，另有 ' + todos.length + ' 个' + (config.draft ? '草稿 PR' : 'PR') + '。验收后还会再确认一次才写 GitHub。'),
      report('联合验证记录', final.check.报告),
      field('主 Issue 正文', body),
      field('验收说明', reason),
    ],
    (close) => [act('验收通过', () => decide(true, close), true), act('退回', () => decide(false, close))],
  )
}
