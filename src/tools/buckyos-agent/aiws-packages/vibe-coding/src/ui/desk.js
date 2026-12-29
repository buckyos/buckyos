function worktreeSettings(policy, available) {
  if (!available) return h('p', { class: 'quiet' }, '升级工作区的表和宏后，可在这里配置工作树脚本。')
  const editable = aiws.bindings.policy?.capabilities?.includes('update')
  const input = h('input', { id: 'worktree-hook', value: policy.工作树脚本 ?? '', placeholder: '留空使用内置 git worktree', readOnly: !editable, autoComplete: 'off', spellcheck: false })
  const apply = async () => {
    const hook = validateHook(input.value.trim())
    await seen('policy', [policy], ['工作树脚本'])
    await save('policy', policy._id, { 工作树脚本: hook }, '设置工作树脚本')
    notice(hook ? '已保存工作树脚本。' : '已切换到内置 git worktree。')
  }
  return h(
    'section',
    { class: 'box' },
    h('h3', {}, h('label', { htmlFor: input.id }, '工作树脚本')),
    h('div', { class: 'row' }, h('div', { class: 'grow' }, input), editable ? act('保存脚本', apply) : null),
    h('p', { class: 'quiet text' }, '留空使用内置 git worktree。自定义时只填短名，如 buckyos，对应开发设备上预装的 ', h('code', {}, '~/.buckyos-aiws/hooks/worktrees/buckyos.sh'), '。'),
    h('p', { class: 'quiet' }, '脚本接收一个英文任务名，按仓库清单创建同级工作树。拆分计划时只读源码，开发时只改当前 TODO 的仓库。'),
  )
}

async function paintSettings() {
  const { repos, policy, config, problem } = await settings()
  const [checks, progress, hasHook, hasProject] = await Promise.all([rows('checks'), issueSyncByRepo(), hasTextField('policy', '工作树脚本'), hasTextField('policy', '产品主仓')])
  const samples = repos.some((row) => row.样例 === true)
  const real = config?.repos.filter((repo) => !repo.sample) ?? []
  const state = (repo) => {
    const row = checks.find((one) => one.仓库 === repo.alias)
    if (!row) return { text: '还没有检查', name: '待检查' }
    if (row.地址 !== repo.path || row.目标分支 !== repo.base) return { text: '配置在检查之后改过', name: '已过期', row }
    if (Date.now() - Date.parse(row.检查时间) > 86400000) return { text: '检查已超过一天', name: '已过期', row }
    return { text: row.问题 || row.目标分支 + '　' + String(row.目标分支提交).slice(0, 12), name: row.状态, row }
  }
  return [
    !repos.some((row) => !row.样例)
      ? h('div', { class: 'box next' }, h('h3', {}, '还没有自己的仓库'), h('p', {}, '在下表填写 GitHub 地址和目标分支，勾选一个主 Issue 仓库。也可以在主画布点「设置自动化」，按向导设置。'), act('返回主画布', () => go('main')))
      : problem ? h('div', { class: 'box bad' }, problem) : null,
    hasProject && policy.length === 1 ? projectSettings(repos, policy[0], config) : null,
    real.length
      ? h(
          'div',
          { class: 'box' },
          h('h3', {}, 'OOD1 上的 GitHub CLI'),
          h(
            'ul',
            { class: 'list' },
            real.map((repo) => {
              const { text, name, row } = state(repo)
              const cursor = progress.get(repo.alias)
              return h(
                'li',
                {},
                h('div', { class: 'row wrap' }, h('strong', {}, repo.alias), h('span', { class: 'mono cut quiet' }, repo.path), h('span', { class: 'grow' }), repo === config.product ? badge('产品主仓') : null, repo === config.primary ? badge('主 Issue') : null, badge(name)),
                h('p', { class: 'quiet text' }, text + (row ? '\n' + row.设备 + '　' + (row.账号 || '未知账号') + '　权限 ' + (row.仓库权限 || '未知') + '　写入' + (row.写权限 || '未知') + '　' + when(row.检查时间) : '')),
                cursor ? h('p', { class: 'quiet text' }, 'Issue 同步　', cursor.上次结果, '　', when(cursor.时间)) : null,
                cursor?.问题 ? h('p', { class: 'setup-error text' }, cursor.问题) : null,
              )
            }),
          ),
        )
      : null,
    h(
      'div',
      { class: 'actions' },
      real.length && canConfigure ? act('设置自动化', () => automation(config, matchingPreview(config, policy[0]) || config.project), true) : null,
      real.length ? act('检查配置', () => launch('config')) : null,
      real.length ? act('检查 OOD1 GitHub CLI', () => launch('gh-status')) : null,
      real.length ? act('同步 Issue', () => launch('sync')) : null,
      act('宏与授权', () => go('macros')),
      act('查看原始意图', () => go('intents')),
      samples ? act('清除样例', clearSamples) : null,
    ),
    policy.length === 1 && policy[0]['自动同步 Issue'] === true ? h('p', { class: 'quiet' }, '自动同步已打开。还需要工作区所有者在「宏与授权」里为「同步 Issue」设定周期，关掉画布后才会继续运行。') : null,
    policy.length === 1 && !policy[0].产品主仓 ? worktreeSettings(policy[0], hasHook) : null,
  ]
}

async function clearSamples() {
  if (!(await aiws.confirm('删除所有样例仓库、便签、需求和计划？自己添加的内容会保留。'))) return
  const operations = []
  const gone = ['wire-disconnect', 'wire-recover', 'wire-permission', ...['disconnect', 'recover', 'permission', 'more'].flatMap((id) => [id, id + '-data'])]
  for (const table of ['repos', 'inbox', 'candidates', 'items', 'plan', 'releases']) {
    const { id } = FIELDS[table].样例
    const records = (await aiws.input(table).records()).filter((row) => row.values[id] === true)
    if (table === 'items') for (const { record_id } of records) gone.push('req-' + record_id, 'req-' + record_id + '-content', 'doc-' + record_id)
    if (records.length) operations.push({ op: 'table.delete_records', source_id: source(table), records: records.map((row) => ({ record_id: row.record_id, expect: { rev: row.rev } })) })
  }
  const live = new Set()
  for (const folder of ['main', 'current', 'main-content', 'canvas-content', 'req-docs']) for (const entry of await aiws.outline(folder, 1)) live.add(entry.entity_id)
  const drop = []
  for (const id of gone) if (live.has(id)) drop.push({ op: 'entity.delete', entity_id: id, expect: { rev: (await aiws.read(id)).life_rev }, subtree: { delete: (await aiws.outline(id, 12)).map((entry) => entry.entity_id) } })
  await commit([...drop, ...operations], '清除样例')
  notice('样例已清除。')
}

async function sourcesOf(inbox) {
  const notes = await aiws.outline('main-content', 1)
  inbox ??= await rows('inbox')
  const names = new Map(inbox.map((row) => [row._id, { label: row.仓库 + '#' + row.编号 + '　' + row.标题, issue: row }]))
  for (const entry of notes) if (entry.type_id === 'buckyos.annotation') names.set(entry.entity_id, { label: line(entry.title || entry.name || '便签', 40), note: true })
  return names
}

const refs = (text) => String(text ?? '').split(/[\s,]+/).filter(Boolean)
const picked = new Set()
const pendingRequirements = (candidates) => candidates.filter((row) => row.类型 !== '修订' && row.决定 === '待决定')

async function paintIntents() {
  const [candidates, inbox] = await Promise.all([rows('candidates'), rows('inbox')])
  const names = await sourcesOf(inbox)
  const open = pendingRequirements(candidates)
  for (const id of picked) if (!open.some((row) => row._id === id)) picked.delete(id)
  const linked = new Set(open.flatMap((row) => refs(row.来源)))
  const waiting = inbox.filter((row) => row.处理 === '待整理' && !row.样例 && row['GitHub 状态'] !== 'closed' && !linked.has(row._id)).length
  return [
    h('div', { class: 'row wrap' }, h('span', { class: 'grow' }, open.length ? open.length + ' 条候选需求等你决定' : '没有等待决定的候选需求'), h('span', { class: 'quiet' }, waiting + ' 条 Issue 待整理')),
    h(
      'div',
      { class: 'actions' },
      act('整理意图', () => launch('draft'), !open.length),
      act('同步 Issue', () => launch('sync')),
      open.length > 1 ? act('合并所选', () => merge(open.filter((row) => picked.has(row._id)))) : null,
    ),
    open.map((row) => candidateBox(row, names)),
  ]
}

function candidateBox(row, names, done) {
  const title = h('input', { value: row.标题, maxLength: 120, 'aria-label': '标题' })
  const body = h('textarea', { rows: 6, maxLength: 12000, value: row.正文 ?? '', 'aria-label': '正文' })
  const checks = h('textarea', { rows: 3, maxLength: 6000, value: row.验收条件 ?? '', 'aria-label': '验收条件' })
  const box = h('input', { type: 'checkbox', checked: picked.has(row._id), onchange: (event) => (event.target.checked ? picked.add(row._id) : picked.delete(row._id)) })
  const edited = () => ({ 标题: line(title.value, 120), 正文: body.value.trim(), 验收条件: checks.value.trim() })
  const keep = async () => {
    await seen('candidates', [row])
    await save('candidates', row._id, edited(), '修改候选需求')
    done?.()
  }
  return h(
    'div',
    { class: 'box', 'data-candidate': row._id },
    done ? null : h('label', { class: 'pick' }, box, '选中后可以合并', row.样例 ? badge('样例') : null),
    field('标题', title),
    field('做什么', body),
    field('验收条件，每行一条', checks),
    row.待决问题 ? h('div', {}, h('h3', {}, '待决问题'), h('div', { class: 'text' }, row.待决问题)) : null,
    h('div', { class: 'quiet' }, '来源　' + refs(row.来源).map((id) => names.get(id)?.label ?? '已删除的来源').join('　')),
    h(
      'div',
      { class: 'actions' },
      act('接受', () => adopt(row, edited(), names), true),
      act('保存修改', keep),
      act('拆成两条', async () => {
        await seen('candidates', [row])
        await commit([...(await revise('candidates', { [row._id]: edited() })), insert('candidates', 'c' + uid(), { ...edited(), 标题: edited().标题 + '（2）', 标识: uid(), 类型: row.类型, 来源: row.来源, 决定: '待决定', 待决问题: row.待决问题, 运行: row.运行, 时间: new Date(aiws.serverNow()).toISOString(), 样例: row.样例 })], '拆分候选需求')
        done?.()
      }),
      act('退回', async () => {
        await seen('candidates', [row])
        await save('candidates', row._id, { 决定: '已退回' }, '退回候选需求')
        done?.()
      }),
    ),
  )
}

async function merge(list) {
  if (list.length < 2) throw Error('请先勾选要合并的两条或更多。')
  await seen('candidates', list)
  const [first, ...others] = list
  const join = (name) => list.map((row) => row[name]).filter(Boolean).join('\n\n')
  await commit(
    await revise('candidates', {
      [first._id]: { 来源: [...new Set(list.flatMap((row) => refs(row.来源)))].join(','), 正文: join('正文'), 验收条件: join('验收条件'), 待决问题: join('待决问题') },
      ...Object.fromEntries(others.map((row) => [row._id, { 决定: '已合并' }])),
    }),
    '合并候选需求',
  )
  picked.clear()
}

async function adopt(row, edited, names) {
  if (!edited.标题 || !edited.正文) throw Error('请填写标题和要做的事。')
  if (!aiws.context.create) throw Error('你没有新建画布的权限，请工作区管理者来接受。')
  if (row._id) await seen('candidates', [row])
  const items = await rows('items')
  const need = 'n' + uid()
  const ids = refs(row.来源).filter((id) => names.has(id))
  const number = Math.max(0, ...items.map((item) => Number(/^REQ-(\d+)$/.exec(item.编号)?.[1] ?? 0))) + 1
  const { def_ref, bindings, on } = await own()
  const order = 'm' + Date.now().toString(36) + 'a'
  const body = '# ' + edited.标题 + '\n' + edited.正文 + (edited.验收条件 ? '\n### 验收条件\n' + edited.验收条件.split('\n').filter((one) => one.trim()).map((one) => '- ' + one.replace(/^[-*]\s*/, '')).join('\n') : '') + (row.待决问题 ? '\n### 待决问题\n' + row.待决问题 : '')
  const doc = needDoc({ need, title: edited.标题, body, order, sources: ids.map((id) => [names.get(id).note ? id : 'inbox-data', names.get(id).label]) })
  const page = needPage({ need, title: edited.标题, order, panel: { def_ref, bindings: { ...bindings, doc: { entity_id: 'doc-' + need } }, on: directoryHandlers(on, 'req-' + need) } })
  const issues = ids.filter((id) => names.get(id).issue)
  await commit(
    [
      doc,
      ...page,
      insert('items', need, { 标识: need, 编号: 'REQ-' + number, 标题: edited.标题, 类型: '需求', 阶段: '需求文档', 文档: 'doc-' + need, 画布: 'req-' + need, 来源: ids.join(','), 更新时间: new Date(aiws.serverNow()).toISOString(), 样例: row.样例 }),
      ...(row._id ? await revise('candidates', { [row._id]: { ...edited, 决定: '已接受', 需求: need } }) : []),
      ...(issues.length ? await revise('inbox', Object.fromEntries(issues.map((id) => [id, { 处理: '已规划' }]))) : []),
      ...(await threads(need, ids.filter((id) => names.get(id).note))),
    ],
    (row._id ? '接受需求「' : '新建需求「') + edited.标题 + '」',
  )
  await go('req-' + need)
}

async function threads(need, notes) {
  const out = []
  const cells = await aiws.outline('main', 1)
  if (!cells.some((cell) => cell.entity_id === 'task-card')) return out
  const at = async (id) => ({ id, ...(await aiws.read(id)).placement })
  const board = await at('task-card')
  for (const id of notes) {
    const cell = cells.find((one) => one.source_id === id)
    if (!cell) continue
    out.push(...edge('wire-' + need + '-' + stamp(cell.entity_id), 'main', 'x' + uid(), await at(cell.entity_id), board, 'w'))
    const { payload, key_revs } = (await aiws.read(id)).content
    out.push({ op: 'entity.set_keys', entity_id: id, keys: [{ key: 'style', value: { ...payload.style, look: 'magnet', color: '#cceee5' }, expect: { rev: key_revs.style ?? 0 } }] })
  }
  return out
}

async function paintPlan() {
  const [plan, items] = await Promise.all([rows('plan'), rows('items')])
  const needs = items.filter((item) => item.类型 === '需求' && item.关闭 !== true)
  const ready = plan.filter((row) => {
    if (!isDone(row) || !row.基线 || !row.项目基线) return false
    try {
      const project = projectFrom(row)
      return project?.task && !project.reclaimed
    } catch { return false }
  })
  const loose = plan.filter((row) => !row.需求 || !items.some((item) => item._id === row.需求))
  return [
    h('p', { class: 'quiet' }, '所有需求的 TODO 都在这里。执行从各自的需求画布开始。'),
    ready.length ? h('section', { class: 'box' },
      h('h3', {}, '待回收目录'),
      h('ul', { class: 'list' }, ready.map((row) => h('li', {},
        h('strong', { class: 'text' }, row.任务),
        h('p', { class: 'quiet text mono' }, row.任务目录),
        row.未提交 ? badge('未提交 ' + row.未提交) : null,
        lifecycleActions(row),
      ))),
    ) : null,
    loose.length
      ? h(
          'div',
          { class: 'box alert' },
          h('h3', {}, '还没有关联需求的 TODO'),
          h('ul', { class: 'list' }, loose.map((row) => {
            const select = h('select', { 'aria-label': '所属需求' }, h('option', { value: '' }, '选择需求'), needs.map((item) => h('option', { value: item._id }, item.编号 + '　' + item.标题)))
            select.onchange = guard(() => select.value && save('plan', row._id, { 需求: select.value, 执行状态: row.执行状态 || '待批准' }, '关联需求'))
            return h('li', { class: 'row wrap' }, h('span', { class: 'grow cut' }, row.任务), h('div', { style: 'width:240px' }, select))
          })),
        )
      : null,
    needs.length ? h('div', { class: 'actions' }, needs.map((item) => act(item.编号 + '　' + clip(item.标题, 18), () => go('req-' + item._id)))) : null,
  ]
}

async function paintRelease() {
  const [releases, log, { policy }] = await Promise.all([rows('releases'), rows('log'), settings()])
  const version = policy[0]?.版本 ?? ''
  const mine = releases.filter((row) => row.版本 === version)
  const pack = log.filter((row) => row.操作 === '生成交付清单').sort((a, b) => (a.时间 < b.时间 ? 1 : -1))[0]
  return [
    h('div', { class: 'row wrap' }, h('h2', { class: 'grow' }, version ? '版本 ' + version : '请在「同步与交付」填写版本'), act('生成交付清单', async () => aiws.emit('run_pack', {}), true)),
    h('p', { class: 'quiet' }, '在下表登记每个平台的候选构建：Actions 运行编号和产物名称。测试会核对校验和、版本与签名，再到干净环境检查依赖、安装、升级和回归。'),
    Object.entries(SYSTEMS).map(([os, name]) => {
      const row = mine.find((one) => one.平台 && platform(one.平台) === os)
      return h(
        'div',
        { class: 'box' },
        h('div', { class: 'row wrap' }, h('h3', {}, name), row ? badge(row.结论 || '待测试') : badge('缺少构建'), row?.样例 ? badge('样例') : null, h('span', { class: 'grow' }), row ? act('运行发布测试', () => launch('test', { release: row._id, os })) : null),
        row ? h('p', { class: 'quiet text' }, row.仓库 + '　Actions ' + row['Actions 运行'] + '　' + row.产物 + (row.结论 ? '\n依赖' + (row.依赖 || '未测') + '　安装' + (row.安装 || '未测') + '　升级' + (row.升级 || '未测') + '　回归' + (row.回归 || '未测') + '　签名' + (row.签名 || '未知') : '')) : null,
        row?.问题 ? h('p', { class: 'text' }, row.问题) : null,
      )
    }),
    pack ? h('div', { class: 'box' }, h('div', { class: 'row wrap' }, h('h3', {}, '交付清单'), badge(pack.结果), h('span', { class: 'quiet' }, when(pack.时间))), h('div', { class: 'report text' }, pack.报告)) : null,
  ]
}
