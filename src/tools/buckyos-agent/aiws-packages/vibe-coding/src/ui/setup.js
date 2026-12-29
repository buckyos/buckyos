const canConfigure = aiws.context.owner ?? aiws.context.manage
let manual = false
let saving = false

function automation(config) {
  if (!aiws.openCommandGrants) throw Error('请在新版桌面打开「系统命令与资源」，由工作区主人授权并发布宏。')
  if (config.repos.length > 50) throw Error('每个设备最多授权 50 个仓库。请先在「工作区配置」核对仓库清单。')
  return aiws.openCommandGrants(config.repos.map((repo) => repo.path))
}

async function enterBoard() {
  await aiws.userState.set('manual', true)
  manual = true
  await refresh()
}

function showSetup({ config, repos, policy, problem }) {
  const setup = el('setup')
  const board = el('board')
  const ownRepos = repos.filter((row) => !row.样例)
  const first = canConfigure && !manual && !ownRepos.length
  const second = canConfigure && !manual && config && setup.dataset.step === 'automation'
  setup.hidden = !(first || second)
  board.hidden = !setup.hidden
  if (setup.hidden) {
    setup.replaceChildren()
    delete setup.dataset.step
    return false
  }
  const step = second ? 'automation' : 'repo'
  if (step === 'repo' && setup.firstChild && (saving || setup.dataset.step === step)) return true
  setup.dataset.step = step
  const steps = h('div', { class: 'progress' }, h('span', { class: second ? '' : 'here' }, '1　主仓库'), h('span', { class: second ? 'here' : '' }, '2　自动化（可选）'))
  const title = h('h2', {}, '初始化工作台')
  if (second) {
    const { path, base } = config.primary
    setup.replaceChildren(h('div', { class: 'setup-body' }, steps, title, h('h3', {}, path + '　·　' + base),
      h('p', {}, '仓库已保存。你可以先手动写需求和计划，也可以选择要启用的自动化功能。'),
      h('p', { class: 'quiet' }, '建议从只读检查和同步开始。工作区主人确认权限后才会发布，开发、推送和测试可稍后单独开启。'),
      h('div', { class: 'actions' }, act('设置自动化', () => automation(config), true), act('进入工作台', enterBoard), act('管理仓库', () => go('settings')))))
    return true
  }
  const url = h('input', { placeholder: '组织/仓库 或 https://github.com/组织/仓库', required: true, maxLength: 200, autocomplete: 'off' })
  const alias = h('input', { placeholder: '默认使用仓库名', maxLength: 40 })
  const base = h('input', { value: 'main', required: true, maxLength: 200 })
  const error = h('p', { role: 'alert', class: 'setup-error' })
  const submit = act('保存并继续', () => saveRepo(), true)
  const skip = act('先手动使用', enterBoard)
  const saveRepo = async () => {
    if (saving) return
    saving = submit.disabled = skip.disabled = true
    try {
      const raw = url.value.trim()
      if (!raw) throw Error('请先填写 GitHub 仓库。')
      const path = repoPath(raw.includes('://') ? raw : 'https://github.com/' + raw)
      if (path.endsWith('.')) throw Error('仓库名不能以点结尾。')
      const values = { 仓库: alias.value.trim() || path.split('/')[1].replace(/^[^a-z0-9]/i, 'r-').replace(/[^a-z0-9_-]/gi, '-').slice(0, 40), 'GitHub URL': 'https://github.com/' + path, 目标分支: base.value.trim(), '主 Issue': true }
      configuration([values], policy, true)
      if ((await rows('repos')).some((row) => !row.样例)) throw Error('仓库列表已更新，请在「工作区配置」核对。')
      setup.dataset.step = 'automation'
      await commit([insert('repos', 'r' + uid(), values)], '设置主仓库')
      await refresh()
    } catch (e) {
      setup.dataset.step = 'repo'
      error.textContent = e.message
    } finally {
      saving = submit.disabled = skip.disabled = false
    }
  }
  for (const input of [url, alias, base]) input.addEventListener('keydown', (event) => {
    if (!event.isComposing && event.key === 'Enter') submit.click()
  })
  setup.replaceChildren(h('div', { class: 'setup-body' }, steps, title,
    h('p', { class: 'quiet' }, '主仓库用于接收需求的主 Issue。保存只会更新工作区，不会访问 GitHub。'),
    field('GitHub 仓库', url), h('div', { class: 'pair' }, field('仓库简称', alias), field('目标分支', base)),
    error, h('div', { class: 'actions' }, submit, skip),
    h('p', { class: 'quiet' }, '无需设备即可手动记录需求。更多仓库可在「工作区配置」中添加。')))
  if (policy.length !== 1) error.textContent = problem
  return true
}

function newRequirement() {
  const title = h('input', { maxLength: 120 })
  const body = h('textarea', { rows: 5, maxLength: 12000 })
  const checks = h('textarea', { rows: 3, maxLength: 6000 })
  const error = h('p', { role: 'alert', class: 'setup-error' })
  openDialog('新建需求', [field('标题', title), field('做什么', body), field('验收条件，每行一条', checks), error], (close) =>
    act('创建需求', async () => {
      try {
        await adopt({}, { 标题: line(title.value, 120), 正文: body.value.trim(), 验收条件: checks.value.trim() }, new Map())
        close()
      } catch (e) {
        error.textContent = e.message
      }
    }, true))
}
