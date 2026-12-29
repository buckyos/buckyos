async function keepPrompts() {
  const template = (await rows('templates')).find((row) => row._id === 'step')?.提示词
  if (!template?.trim()) return
  const table = (await aiws.read('plan-data')).content
  const prompt = table.fields.find((one) => one.field_id === FIELDS.plan.命令提示词.id)
  const operations = []
  if (prompt && prompt.default !== template) operations.push({ op: 'table.update_field', source_id: 'plan-data', field_id: prompt.field_id, changes: { default: template }, expect: { rev: prompt.def_rev } })
  const bare = (await aiws.input('plan').records()).filter((row) => !Object.hasOwn(row.values, prompt?.field_id ?? '')).map((row) => [row.record_id, { 命令提示词: template }])
  if (bare.length) operations.push(...(await revise('plan', Object.fromEntries(bare))))
  if (operations.length) await commit(operations, '更新新建 TODO 的提示词')
}

const paint = PAGE === 'settings' ? paintSettings : PAGE === 'intents' ? paintIntents : PAGE === 'branch' ? paintPlan : PAGE === 'release' ? paintRelease : NEED ? paintNeed : PAGE?.startsWith('pull-') ? paintReview : null
let version = 0

async function refresh() {
  const mine = ++version
  if (!paint) {
    const state = await settings()
    if (mine !== version) return
    if (showSetup(state)) return
    return paintBoard(state.config, mine)
  }
  const content = await paint()
  if (mine !== version || el('panel').contains(document.activeElement) && /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement.tagName)) return
  el('panel').replaceChildren(...content.flat(9).filter(Boolean))
  fit()
}

const again = guard(refresh)
el('panel').hidden = !paint
el('bar').append(
  aiws.context.create ? act('新建需求', newRequirement, true) : '',
  h('button', { id: 'organize', type: 'button', onclick: () => launch('draft') }, '整理意图'),
  h('button', { id: 'sync', type: 'button', onclick: () => launch('sync') }, '同步 Issue'),
  canConfigure ? act('设置自动化', async () => {
    const state = await settings()
    if (state.config) return automation(state.config, matchingPreview(state.config, state.policy[0]) || state.config.project)
    if (state.repos.some((row) => !row.样例)) return go('settings')
    await aiws.userState.set('manual', false)
    manual = false
    await refresh()
  }) : '',
  h('button', { id: 'prepare-project', type: 'button', hidden: true, title: '工作区配置 → 项目与版本目录', onclick: () => go('settings') }, '准备开发目录'),
  h('span', { class: 'grow' }),
  ...[['intents', '候选需求'], ['branch', '开发计划'], ['release', '发布准备'], ['records', '交付记录'], ['backlog', '未规划'], ['settings', '工作区配置']].map(([page, label]) => h('button', { type: 'button', class: 'link', onclick: () => go(page) }, label)),
  h('div', { id: 'sync-status', class: 'row', role: 'status', 'aria-label': 'Issue 同步进度', hidden: true }),
)
el('scan').append(icon('scan'), '扫描 PR')
el('scan').onclick = guard(() => launch('scan-pr'))
for (const box of document.querySelectorAll('.stack')) box.addEventListener('scroll', wires)
addEventListener('resize', () => (paint ? fit() : wires()))
for (const name of aiws.inputs()) aiws.watch(name, again)
if (PAGE === 'main') aiws.watch('$notes', again)
aiws.watch('templates', () => keepPrompts().catch(() => {}))
keepPrompts().catch(() => {})
async function startWorkbench() {
  if (!paint && canConfigure) manual = await aiws.userState.get('manual') === true
  await again()
  aiws.ready()
}
startWorkbench()
