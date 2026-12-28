export const SYSTEMS = { linux: 'Linux', windows: 'Windows', macos: 'macOS' }
export const MARK = 'aiws:delivery'

export function clip(value, max) {
  const text = String(value ?? '').trim()
  return text.length > max ? text.slice(0, max - 1) + '…' : text
}

export function line(value, max = 200) {
  return clip(String(value ?? '').replace(/[\s\u0000-\u001f]+/g, ' '), max)
}

export function stamp(value, exact = false) {
  let a = 0xdeadbeef
  let b = 0x41c6ce57
  for (const c of exact ? String(value) : String(value ?? '').replace(/[\s*_#>`~\-\\[\]()|]/g, '')) {
    const n = c.codePointAt(0)
    a = Math.imul(a ^ n, 2654435761)
    b = Math.imul(b ^ n, 1597334677)
  }
  a = Math.imul(a ^ (a >>> 16), 2246822507) ^ Math.imul(b ^ (b >>> 13), 3266489909)
  b = Math.imul(b ^ (b >>> 16), 2246822507) ^ Math.imul(a ^ (a >>> 13), 3266489909)
  return (4294967296 * (2097151 & b) + (a >>> 0)).toString(16).padStart(14, '0')
}

export function platform(value) {
  const key = String(value ?? '')
    .trim()
    .toLowerCase()
    .replace(/[\s/]+/g, '')
  if (key === '' || key === 'linux') return 'linux'
  if (['windows', 'win', 'win32', 'win64', 'windows10', 'windows11'].includes(key)) return 'windows'
  if (['macos', 'macosx', 'mac', 'osx', 'osxmacos', 'darwin'].includes(key)) return 'macos'
  return null
}

export function validRef(ref) {
  return (
    typeof ref === 'string' &&
    ref.length <= 200 &&
    /^[A-Za-z0-9_][A-Za-z0-9._/-]*$/.test(ref) &&
    !/\.\.|\/\/|\/\.|[./]$/.test(ref) &&
    !ref.split('/').some((part) => part.endsWith('.lock'))
  )
}

export const validSha = (value) => /^([0-9a-f]{40}|[0-9a-f]{64})$/.test(String(value ?? ''))

export function repoPath(value, name = '仓库') {
  const text = String(value ?? '').trim()
  if (/^https?:\/\/[^/]*@/i.test(text)) throw Error(name + ' 的地址里不能带账号或令牌。')
  const match = text.match(/^https:\/\/github\.com\/([A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?)\/([A-Za-z0-9_][A-Za-z0-9._-]{0,99}?)(?:\.git)?\/?$/i)
  if (!match || match[2].includes('..')) throw Error(name + ' 的地址无效。请填写 https://github.com/组织/仓库。')
  return match[1] + '/' + match[2]
}

export function configuration(repos, policy, own = false) {
  if (policy.length !== 1) throw Error('「同步与交付」应保留一行。')
  const byName = new Map()
  const byPath = new Map()
  const rows = own ? repos.filter((row) => row.样例 !== true) : repos
  let primary
  if (!rows.length) throw Error('还没有自己的仓库。请在「工作区配置」添加仓库，样例仓库不会被访问。')
  for (const row of rows) {
    const alias = String(row.仓库 ?? '').trim()
    if (!/^[A-Za-z0-9][A-Za-z0-9_-]{0,39}$/.test(alias)) throw Error('请给每个仓库填写唯一的短名称，只用字母、数字、- 和 _。')
    const path = repoPath(row['GitHub URL'], alias)
    const base = String(row.目标分支 ?? '').trim()
    if (byName.has(alias.toLowerCase()) || byPath.has(path.toLowerCase())) throw Error(alias + ' 的名称或 GitHub 地址重复。')
    if (!validRef(base)) throw Error(alias + ' 的目标分支无效。')
    const repo = { alias, path, base, url: 'https://github.com/' + path, record: row._id, sample: row.样例 === true }
    byName.set(alias.toLowerCase(), repo)
    byPath.set(path.toLowerCase(), repo)
    if (row['主 Issue'] === true) {
      if (primary) throw Error('只能指定一个主 Issue 仓库，请取消多余的勾选。')
      primary = repo
    }
  }
  if (!primary) throw Error('请在仓库列表勾选一个主 Issue 仓库。')
  const [row] = policy
  return {
    byName,
    byPath,
    primary,
    repos: [...byName.values()],
    auto: row['自动同步 Issue'] === true,
    draft: row['草稿 PR'] === true,
    version: line(row.版本, 40),
  }
}

export const isDone = (row) => ['done', '已完成'].includes(row.状态)
export const planOrder = (rows) =>
  [...rows].sort((a, b) => {
    const left = [a.顺序 || '\uffff', a._id]
    const right = [b.顺序 || '\uffff', b._id]
    return left[0] < right[0] ? -1 : left[0] > right[0] ? 1 : left[1] < right[1] ? -1 : 1
  })
export const planOf = (rows, need) => planOrder(rows.filter((row) => row.需求 === need))
export const orderKeys = (last, count) =>
  Array.from({ length: count }, (_, i) => (last ? last + 'n' : 'a') + String(i + 1).padStart(4, '0') + 'a')

export function readPlan(config, rows, all = rows) {
  if (!rows.length) throw Error('计划为空，请先添加任务。')
  const used = new Map()
  for (const row of all) {
    const key = String(row.仓库 ?? '').trim().toLowerCase() + ' ' + String(row.分支 ?? '').trim()
    used.set(key, (used.get(key) ?? 0) + 1)
  }
  return planOrder(rows).map((row, index) => {
    const title = line(row.任务)
    if (!title) throw Error('第 ' + (index + 1) + ' 项缺少任务名称。')
    const repo = config.byName.get(String(row.仓库 ?? '').trim().toLowerCase())
    if (!repo) throw Error('「' + title + '」要填写一个已配置的仓库短名称。跨仓任务请拆成多行。')
    const branch = String(row.分支 ?? '').trim()
    if (!validRef(branch) || branch === repo.base)
      throw Error('请为「' + title + '」填写独立开发分支，只用字母、数字、/ . _ -，不能使用目标分支。')
    if (used.get(repo.alias.toLowerCase() + ' ' + branch) > 1)
      throw Error(repo.alias + ' 的 ' + branch + ' 已被占用。每项工作使用一个独立分支。')
    const system = platform(row.开发环境)
    if (!system) throw Error('「' + title + '」的开发环境「' + line(row.开发环境, 40) + '」无法识别。请填写 Linux、Windows 或 macOS。')
    return {
      id: row._id,
      need: row.需求,
      repo,
      title,
      branch,
      system,
      prompt: String(row.命令提示词 ?? ''),
      checks: line(row.验证方法, 400),
      base: validSha(row.基线) ? row.基线 : '',
      head: validSha(row.提交) ? row.提交 : '',
      state: String(row.执行状态 ?? ''),
      done: isDone(row),
      row,
    }
  })
}

export function nextTodo(items) {
  const next = items.find((item) => !item.done)
  if (!next) throw Error('已完成 ' + items.length + ' / ' + items.length + ' 项。请运行 DV 或进行需求验收。')
  return next
}

export const expand = (template, vars) =>
  String(template ?? '').replace(/\{\{\s*([^{}]+?)\s*\}\}/g, (whole, name) => (Object.hasOwn(vars, name) ? String(vars[name] ?? '') : whole))

export const todoVars = (need, item) => ({
  需求: need,
  任务: item.title,
  仓库: item.repo.path,
  分支: item.branch,
  目标分支: item.repo.base,
  开发环境: SYSTEMS[item.system],
  验证方法: item.checks || '仓库自带的测试',
})

export const planLines = (items) =>
  items.map((item) => item.title + '　' + item.repo.path + ' · ' + item.branch + ' → ' + item.repo.base).join('\n')

export const versions = (items, bases) =>
  items.map(({ repo, branch, head }) => [repo.alias, repo.path, repo.base, bases.get(repo.path), branch, head].join(' ')).sort().join('\n')

export const accepted = (items, doc, bases) => stamp(versions(items, bases) + '\n' + stamp(doc), true)

export function finalCheck(items, checks, doc) {
  if (items.some((item) => !item.done)) return { ok: false, why: '还有 ' + items.filter((item) => !item.done).length + ' 项任务没有完成。' }
  if (items.some((item) => !item.head)) return { ok: false, why: '「' + items.find((item) => !item.head).title + '」还没有收回的提交。' }
  const finals = checks.filter((row) => row.最终组合 === true)
  if (finals.some((row) => !Number.isFinite(Date.parse(row.时间)))) return { ok: false, why: '联合验证记录缺少时间，请核对记录。' }
  const check = finals.sort((a, b) => Date.parse(a.时间) - Date.parse(b.时间) || Number(b.结论 === '通过') - Number(a.结论 === '通过')).at(-1)
  if (!check) return { ok: false, why: '还没有通过联合验证，请先运行 DV。' }
  const bases = new Map(String(check.版本 ?? '').split('\n').map((row) => {
    const [, path, , sha] = row.split(' ')
    return [path, sha]
  }))
  const digest = accepted(items, doc, bases)
  if (!check.运行 || items.some(({ repo }) => !validSha(bases.get(repo.path))) || check.版本 !== versions(items, bases) || check.版本摘要 !== digest)
    return { ok: false, why: '仓库、分支、提交或需求文档在上次联合验证之后改过，请重新运行 DV。' }
  if (check.结论 !== '通过') return { ok: false, digest, why: '最新一次最终组合验证没有通过，请重新运行 DV。' }
  return { ok: true, digest, check, bases }
}

export function deliveryList(items, bases) {
  return items.map(({ repo, branch, head, title }) => ({ repo: repo.path, alias: repo.alias, branch, base: repo.base, base_sha: bases.get(repo.path), head, title }))
}

export function pullChecks(rollup) {
  const states = (rollup ?? []).map((item) => String(item.conclusion || item.state || item.status || '').toUpperCase())
  if (!states.length) return '无检查'
  if (states.some((s) => ['FAILURE', 'ERROR', 'CANCELLED', 'TIMED_OUT', 'ACTION_REQUIRED', 'STARTUP_FAILURE'].includes(s))) return '未通过'
  if (states.some((s) => !['SUCCESS', 'NEUTRAL', 'SKIPPED'].includes(s))) return '进行中'
  return '通过'
}

export function issueText({ item, doc, sources, check, todos }) {
  const lines = String(doc ?? '').replace(/\[([^\]]*)\]\(entity:[^)]*\)/g, '$1').trim().split('\n').filter((text) => !/^\*\*来源[\s　]*\*\*/.test(text))
  if (lines[0]?.replace(/^#+\s*/, '').trim() === item.标题.trim()) lines.shift()
  let code = false
  const heads = lines.map((text) => {
    if (/^\s*(```|~~~)/.test(text)) code = !code
    return code ? 0 : (text.match(/^(#{1,6})\s/)?.[1].length ?? 0)
  })
  const top = Math.min(...heads.filter(Boolean))
  const text = lines.map((one, i) => (heads[i] ? '#'.repeat(Math.min(6, heads[i] - top + 3)) + one.slice(heads[i]) : one)).join('\n').trim()
  const notes = sources.filter((one) => one.note).length
  const from = [...sources.filter((one) => !one.note).map((one) => (one.issue ? (one.issue['Issue 地址'] || one.label) + '　' + one.issue.标题 : one.label)), ...(notes ? ['工作区里的 ' + notes + ' 条便签'] : [])]
  return [
    '## 需求\n\n' + item.编号 + '　' + item.标题 + '\n\n' + clip(text, 12000),
    ...(from.length ? ['## 来源\n\n' + from.map((one) => '- ' + one).join('\n')] : []),
    '## 联合验证\n\n通过，环境 ' + check.环境 + '，记录 ' + check.运行,
    '## 提交\n\n' + todos.map((todo) => '- ' + todo.repo.path + ' `' + todo.branch + '` ' + todo.head).join('\n'),
  ].join('\n\n')
}

export function answerOf(text) {
  const source = String(text ?? '')
  for (let i = source.lastIndexOf('}'); i >= 0; i = source.lastIndexOf('}', i - 1)) {
    let depth = 0
    let quoted = false
    for (let j = i; j >= 0; j--) {
      const c = source[j]
      if (c === '"') {
        let slashes = 0
        while (source[j - 1 - slashes] === '\\') slashes++
        if (slashes % 2 === 0) quoted = !quoted
      }
      if (quoted) continue
      if (c === '}') depth++
      if (c === '{' && --depth === 0) {
        try {
          return JSON.parse(source.slice(j, i + 1))
        } catch {
          break
        }
      }
    }
  }
  return null
}

export const texts = (value, max = 20, size = 600) =>
  (Array.isArray(value) ? value : value ? [value] : [])
    .slice(0, max)
    .map((item) => clip(typeof item === 'string' ? item : JSON.stringify(item), size))
    .filter(Boolean)
