const roleLabels = { write: '修改', read: '只读依赖', skip: '不参与' }
const shortSha = (sha) => validSha(sha) ? h('code', { title: sha }, sha.slice(0, 12)) : null
const directoryOf = (project) => project.directory || ['versions', project.version, project.task ? 'tasks/' + project.task : 'base', project.cwd === '.' ? '' : project.cwd].filter(Boolean).join('/')

function repositoryList(repos) {
  return h('ul', { class: 'list project-repos' }, repos.map((repo) => {
    const at = repo.directory || repo.path || repo.name
    const check = repo.verified === true ? '验证通过' : repo.verified === false ? '验证失败' : ''
    return h('li', {},
      h('div', { class: 'row wrap' },
        h('strong', { class: 'text grow' }, repo.repo),
        repo.role && roleLabels[repo.role] ? h('span', { class: 'badge role-' + repo.role }, roleLabels[repo.role]) : null,
        repo.dirty ? badge('未提交 ' + repo.dirty) : null,
        repo.pending ? badge('待收回') : null,
        check ? badge(check) : null,
      ),
      h('div', { class: 'row wrap quiet' },
        h('code', { class: 'text' }, repo.base), shortSha(repo.sha),
        repo.branch ? [' → ', h('code', { class: 'text' }, repo.branch), shortSha(repo.head)] : null,
      ),
      repo.role !== 'skip' ? h('div', { class: 'mono text' }, at) : null,
      repo.cache ? h('div', { class: 'mono quiet text' }, '对象库　' + repo.cache) : null,
    )
  }))
}

function layoutDetails(project, title, open = false) {
  return h('details', { class: 'project-details', open, ontoggle: fit },
    h('summary', {}, title + '　·　' + project.version + '　·　' + project.repos.length + ' 仓'),
    h('p', { class: 'text quiet' }, [project.device, project.runtime, project.at && '上次同步 ' + when(project.at)].filter(Boolean).join(' · ')),
    h('p', { class: 'text' }, '启动目录　', h('code', {}, directoryOf(project))),
    h('p', { class: 'text quiet' }, '主仓入口　', h('code', {}, project.entry)),
    repositoryList(project.repos),
  )
}

function matchingPreview(config, policy) {
  if (!config?.product || !policy?.项目预览) return null
  try {
    const preview = JSON.parse(policy.项目预览)
    if (preview.version === config.versionId && preview.primary === config.product.alias && preview.source === config.product.path &&
        preview.base === config.product.base && Array.isArray(preview.repos) && validSha(preview.entry)) return preview
  } catch {}
  return null
}

function projectSettings(repos, policy, config) {
  const own = repos.filter((row) => !row.样例)
  if (!own.length) return null
  const editable = canConfigure && aiws.bindings.policy?.capabilities?.includes('update')
  const history = config?.history ?? []
  const product = h('select', { disabled: !editable }, own.map((row) => h('option', { value: row._id }, row.仓库)))
  const current = own.find((row) => row.仓库 === policy.产品主仓) ?? own.find((row) => row['主 Issue']) ?? own[0]
  product.value = current._id
  const entry = h('input', { maxLength: 200, value: current.目标分支 ?? '', disabled: !editable, spellcheck: false })
  const id = h('input', { maxLength: 48, value: policy.版本ID || 'main', disabled: !editable, spellcheck: false })
  product.onchange = () => { entry.value = own.find((row) => row._id === product.value)?.目标分支 ?? '' }
  const saveSettings = async () => {
    const row = own.find((r) => r._id === product.value)
    const base = entry.value.trim()
    const patch = { 产品主仓: row.仓库, 版本ID: id.value.trim() }
    if (!patch.版本ID) throw Error('请填写版本 ID。')
    if (!validRef(base)) throw Error('请填写有效的入口分支。')
    const newConfig = configuration(own.map((r) => r === row ? { ...r, 目标分支: base } : r), [{ ...policy, ...patch }], true)
    if (policy.产品主仓 !== patch.产品主仓 || policy.版本ID !== patch.版本ID || base !== row.目标分支) {
      patch.项目预览 = ''
      patch.版本目录 = newConfig.project ? JSON.stringify(newConfig.project) : ''
      patch.目录摘要 = newConfig.project ? projectSummary(newConfig.project) : ''
    }
    await seen('policy', [policy])
    await seen('repos', own)
    const ops = await revise('policy', { [policy._id]: patch })
    if (base !== row.目标分支) ops.push(...await revise('repos', { [row._id]: { 目标分支: base } }))
    await commit(ops, '设置版本入口')
    await refresh()
    notice('已保存版本入口。')
  }
  const prepared = config?.project
  const preview = matchingPreview(config, policy)
  const missing = preview?.missing ?? []
  const trust = preview?.entry && !preview.repos.length
  const run = async (mode) => {
    if (current._id !== product.value || id.value.trim() !== config.versionId || entry.value.trim() !== config.product.base) throw Error('请先保存版本入口。')
    await seen('policy', [policy])
    await seen('repos', own)
    await launch('project', { mode, ...(mode === 'preview' ? {} : { entry: preview.entry }) })
  }
  const chooseVersion = (record) => {
    const source = record.repos.find((r) => r.name === record.primary)
    const match = own.find((r) => r.仓库 === record.primary)
    if (!match || !source || repoPath(match['GitHub URL']) !== source.repo) throw Error('产品主仓已改变，请核对原仓库配置。')
    id.value = record.version
    product.value = match._id
    entry.value = source.base
    return saveSettings()
  }
  return h('section', { class: 'box', id: 'project' },
    h('div', { class: 'row wrap' }, h('h3', { class: 'grow' }, '项目与版本目录'), prepared ? badge('已同步') : badge('待准备')),
    !prepared && !preview ? h('p', { class: 'quiet text' }, '开发机上的项目工具从设备管理员指定的本地仓库读取版本，按主仓的 ', h('code', {}, '.aiws/prepare'), ' 布置仓库。单仓项目可使用项目工具的 Git 流程。') : null,
    h('div', { class: 'pair' }, field('产品主仓', product), field('入口分支', entry), field('版本 ID', id)),
    h('p', { class: 'quiet text' }, '入口分支与产品主仓的目标分支一致。版本 ID 决定目录，发布版本号可单独修改。', config?.primary ? '主 Issue 仓库为 ' + config.primary.path + '。' : ''),
    h('div', { class: 'actions' },
      editable ? act('保存版本入口', saveSettings, !config?.product) : null,
      config?.product ? act('预览主仓入口', () => run('preview'), !preview) : null,
      editable ? history.filter((record) => record.version !== config?.versionId).map((record) => act('切换到 ' + record.version, () => chooseVersion(record))) : null,
    ),
    preview ? h('div', { class: 'box next' },
      h('h3', { class: 'text' }, config.product.path + ' · ' + config.product.base),
      trust ? h('p', { class: 'text' }, [preview.device, preview.runtime].filter(Boolean).join(' · '), '\n入口提交　', h('code', {}, preview.entry)) : layoutDetails(preview, '待同步布局', true),
      preview.report ? report('主仓说明和准备入口', preview.report, Boolean(trust)) : null,
      trust ? h('p', { class: 'text' }, '核对该提交的 .aiws/prepare 和项目说明。只允许信任的代码在开发设备上运行。', copyLink(config.product.url + '/blob/' + preview.entry + '/.aiws/prepare', '复制入口链接')) : null,
      missing.length ? h('p', { class: 'text setup-error' }, '上次预览时，开发设备缺少以下仓库的授权　' + missing.join('、') + '。请在开发机核对项目工具的仓库清单。绑定变化后重新授权并发布「准备项目版本」，再点「重新预览布局」。')
        : !trust ? h('p', { class: 'text quiet' }, '同步前请核对开发机本地仓库、目标分支和已批准的项目入口。') : null,
      h('div', { class: 'actions' },
        !trust && canConfigure ? act('核对设备与授权', () => automation(config, preview, DIRECTORY_EVENTS.project), missing.length > 0) : null,
        trust ? act('信任此提交并预览布局', () => run('approve'), true)
          : missing.length ? act('重新预览布局', () => run('approve'))
          : act('同步当前版本', () => run('sync'), true),
      ),
    ) : null,
    prepared ? layoutDetails(prepared, '已同步的只读版本', !preview) : null,
  )
}

function baselineChanges(plan, current) {
  const changes = new Set()
  for (const row of plan) {
    if (row.基线 || !row.项目基线) continue
    const original = projectFrom(row)
    if (!original || projectSummary(original) === projectSummary(current)) continue
    if (original.directory !== current?.directory || original.device !== current?.device)
      changes.add([original.device, original.directory].join(' · ') + ' → ' + (current ? [current.device, current.directory].join(' · ') : '未同步'))
    if (original.version !== current?.version) changes.add('版本　' + original.version + ' → ' + (current?.version || '未同步'))
    if (original.entry !== current?.entry) changes.add('主仓入口　' + original.entry.slice(0, 12) + ' → ' + (current?.entry.slice(0, 12) || '未同步'))
    const byRepo = new Map((current?.repos ?? []).map((repo) => [repo.repo, repo]))
    for (const repo of original.repos) {
      const other = byRepo.get(repo.repo)
      if (repo.role !== other?.role || repo.name !== other?.name) changes.add(repo.repo + '　' + repo.name + ' ' + roleLabels[repo.role] + ' → ' + (other ? other.name + ' ' + roleLabels[other.role] : '未参与'))
      if (repo.sha !== other?.sha || repo.base !== other?.base) changes.add(repo.repo + '　' + repo.base + ' ' + repo.sha.slice(0, 12) + ' → ' + (other ? other.base + ' ' + other.sha.slice(0, 12) : '未参与'))
      byRepo.delete(repo.repo)
    }
    for (const repo of byRepo.values()) changes.add(repo.repo + '　新增 ' + repo.base + ' ' + repo.sha.slice(0, 12))
    if (!changes.size) changes.add('仓库顺序或启动配置已变化，请核对原计划。')
  }
  return [...changes]
}

function repositoryEditor(project, row, fixed) {
  const selected = JSON.parse(row?.仓库清单 || '[]')
  const choices = project.repos.map((repo) => {
    const prior = selected.find((one) => one.repo === repo.repo)
    const old = !prior && row?.仓库 === repo.name
    const role = h('select', { 'aria-label': repo.name + ' 角色', disabled: fixed || repo.role === 'skip' },
      Object.entries(roleLabels).map(([value, label]) => h('option', { value }, label)))
    role.value = prior?.role || (old ? 'write' : row?.仓库 ? 'skip' : repo.role || 'read')
    const branch = h('input', { 'aria-label': repo.name + ' 开发分支', placeholder: '开发分支，如 feat/…', maxLength: 200, disabled: fixed, value: prior?.branch || (old ? row.分支 : '') })
    const label = h('div', {}, h('strong', { class: 'text' }, repo.repo), h('p', { class: 'quiet text' }, repo.name + ' · ' + repo.base + ' ', shortSha(repo.sha)))
    const toggle = () => { branch.hidden = role.value !== 'write' }
    toggle()
    role.addEventListener('change', toggle)
    return { repo, role, branch, node: h('li', { class: 'repo-choice' }, label, role, branch) }
  })
  const values = (name) => {
    const fallback = name ? 'feature/' + project.version + '/' + name : ''
    for (const choice of choices) choice.branch.placeholder = fallback || '开发分支，如 feat/…'
    const list = choices.map(({ repo, role, branch }) => ({
      name: repo.name, repo: repo.repo, base: repo.base, sha: repo.sha, role: role.value,
      ...(role.value === 'write' ? { branch: branch.value.trim() || fallback } : {}),
    }))
    const first = list.find((one) => one.role === 'write')
    return { 仓库: first?.name, 分支: first?.branch, 仓库清单: JSON.stringify(list), 项目基线: JSON.stringify(project), 任务目录: projectSummary({ ...project, repos: list }) }
  }
  const node = h('section', { class: 'box' },
    h('h3', {}, '任务仓库　·　版本 ' + project.version),
    h('ul', { class: 'list' }, choices.map((choice) => choice.node)),
    h('p', { class: 'quiet' }, '每个修改仓使用独立开发分支。只读依赖固定到此版本提交，不参与的仓库不会检出。'),
  )
  return { node, values }
}

function lifecycleActions(row) {
  if (!row.基线 || !row.项目基线 || row.样例) return null
  const project = projectFrom(row)
  if (project?.legacy) return h('p', { class: 'quiet text' }, '沿用原设备的任务目录' + (project.hook ? '和工作树脚本 ' + project.hook : '') + '。')
  if (!project?.task) return null
  if (project.reclaimed) return badge('已回收')
  const run = async (mode) => {
    if (mode === 'reclaim' && !await aiws.confirm('确认归档「' + row.任务 + '」并注销工作树？运行中、有本地独有改动或提交时将停止。')) return
    await seen('plan', [row])
    await launch('lifecycle', { todo: row._id, mode })
  }
  return h('div', { class: 'actions' },
    act('检查任务目录', () => run('inspect')),
    project.handoff ? badge('原目录已冻结，需单独交接文件') : act('准备换机', () => run('handoff')),
    isDone(row) ? project.inspected ? act('归档并回收', () => run('reclaim')) : h('span', { class: 'quiet' }, '检查后可以归档并回收。') : null,
  )
}
