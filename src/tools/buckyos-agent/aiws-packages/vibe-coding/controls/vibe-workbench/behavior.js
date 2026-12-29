const FIELDS = {"repos":{"仓库":{"id":"alias"},"GitHub URL":{"id":"url"},"目标分支":{"id":"base"},"主 Issue":{"id":"primary"},"样例":{"id":"sample"}},"policy":{"工作区":{"id":"title"},"自动同步 Issue":{"id":"auto"},"草稿 PR":{"id":"draft"},"版本":{"id":"version"}},"templates":{"操作":{"id":"title"},"提示词":{"id":"prompt"}},"checks":{"仓库":{"id":"repo"},"状态":{"id":"state"},"问题":{"id":"problem"},"地址":{"id":"path"},"仓库 ID":{"id":"repo_id"},"目标分支":{"id":"base"},"目标分支提交":{"id":"sha"},"仓库权限":{"id":"permission"},"写权限":{"id":"write"},"账号":{"id":"account"},"设备":{"id":"device"},"gh 版本":{"id":"version"},"发布版本":{"id":"release"},"检查时间":{"id":"at"}},"sync":{"仓库 ID":{"id":"repo_id"},"仓库":{"id":"repo"},"已同步到":{"id":"since"},"上次结果":{"id":"result"},"问题":{"id":"problem"},"时间":{"id":"at"}},"inbox":{"标题":{"id":"title"},"Issue 地址":{"id":"url"},"仓库":{"id":"repo"},"编号":{"id":"number"},"GitHub 状态":{"id":"state"},"正文":{"id":"body"},"人工补充":{"id":"note"},"处理":{"id":"handled","options":{"待整理":"o1","o1":"o1","已规划":"o2","o2":"o2","不处理":"o3","o3":"o3"}},"作者":{"id":"author"},"更新时间":{"id":"updated"},"仓库 ID":{"id":"repo_id"},"样例":{"id":"sample"}},"candidates":{"标题":{"id":"title"},"决定":{"id":"decision","options":{"待决定":"o1","o1":"o1","已接受":"o2","o2":"o2","已退回":"o3","o3":"o3","已合并":"o4","o4":"o4"}},"类型":{"id":"kind"},"来源":{"id":"sources"},"正文":{"id":"body"},"验收条件":{"id":"accept"},"待决问题":{"id":"questions"},"差异":{"id":"diff"},"需求":{"id":"need"},"原文摘要":{"id":"base"},"运行":{"id":"run"},"标识":{"id":"key"},"时间":{"id":"at"},"样例":{"id":"sample"}},"items":{"标题":{"id":"title"},"编号":{"id":"code"},"类型":{"id":"kind"},"阶段":{"id":"stage"},"负责人":{"id":"owner"},"仓库":{"id":"repo"},"分支":{"id":"branch"},"目标分支":{"id":"base"},"提交":{"id":"head"},"检查":{"id":"checks"},"已审提交":{"id":"reviewed"},"作者":{"id":"author"},"来源":{"id":"source"},"文档":{"id":"doc"},"画布":{"id":"canvas"},"PR 号":{"id":"number"},"仓库 ID":{"id":"repo_id"},"标识":{"id":"key"},"关闭":{"id":"closed"},"更新时间":{"id":"at"},"样例":{"id":"sample"}},"plan":{"任务":{"id":"title"},"状态":{"id":"status","options":{"待办":"todo","todo":"todo","进行中":"doing","doing":"doing","已完成":"done","done":"done"}},"截止日期":{"id":"due"},"顺序":{"id":"order"},"完成时间":{"id":"done_at"},"扩展":{"id":"ext"},"需求":{"id":"need"},"仓库":{"id":"repo"},"分支":{"id":"branch"},"开发环境":{"id":"environment"},"命令提示词":{"id":"prompt"},"验证方法":{"id":"checks"},"基线":{"id":"base"},"提交":{"id":"head"},"执行状态":{"id":"run_state"},"设备":{"id":"device"},"执行器":{"id":"executor"},"摘要":{"id":"report"},"验证":{"id":"verified"},"待决问题":{"id":"questions"},"未提交":{"id":"dirty"},"运行":{"id":"run"},"样例":{"id":"sample"}},"verify":{"运行":{"id":"run"},"需求":{"id":"need"},"结论":{"id":"result"},"最终组合":{"id":"final"},"版本":{"id":"versions"},"版本摘要":{"id":"digest"},"环境":{"id":"device"},"报告":{"id":"report"},"时间":{"id":"at"}},"deliveries":{"需求标题":{"id":"title"},"验收":{"id":"decision"},"交付状态":{"id":"state"},"验收人":{"id":"by"},"验收时间":{"id":"at"},"说明":{"id":"reason"},"主仓库":{"id":"repo"},"草稿 PR":{"id":"draft"},"交付清单":{"id":"manifest"},"正文":{"id":"body"},"验证记录":{"id":"verify"},"版本摘要":{"id":"digest"},"主 Issue":{"id":"issue"},"问题":{"id":"problem"},"需求":{"id":"need"},"交付标识":{"id":"key"}},"pulls":{"仓库":{"id":"repo"},"分支":{"id":"branch"},"状态":{"id":"state"},"PR 地址":{"id":"url"},"编号":{"id":"number"},"目标分支":{"id":"base"},"提交":{"id":"head"},"问题":{"id":"problem"},"交付标识":{"id":"key"}},"reviews":{"编号":{"id":"code"},"轮次":{"id":"round"},"结论":{"id":"result"},"提交":{"id":"head"},"检查":{"id":"checks"},"报告":{"id":"report"},"已发送":{"id":"sent"},"PR":{"id":"pull"},"运行":{"id":"run"},"时间":{"id":"at"}},"releases":{"版本":{"id":"version"},"平台":{"id":"platform"},"仓库":{"id":"repo"},"Actions 运行":{"id":"build"},"产物":{"id":"artifact"},"结论":{"id":"result"},"提交":{"id":"sha"},"校验":{"id":"digest"},"CI":{"id":"ci"},"签名":{"id":"signature"},"依赖":{"id":"depends"},"安装":{"id":"install"},"升级":{"id":"upgrade"},"回归":{"id":"regress"},"问题":{"id":"notes"},"环境":{"id":"device"},"时间":{"id":"at"},"样例":{"id":"sample"}},"log":{"操作":{"id":"title"},"对象":{"id":"subject"},"结果":{"id":"result"},"报告":{"id":"report"},"设备":{"id":"device"},"执行器":{"id":"executor"},"提示词":{"id":"prompt"},"提示词版本":{"id":"prompt_id"},"宏版本":{"id":"release"},"关联":{"id":"need"},"运行":{"id":"run"},"时间":{"id":"at"}}}
const ASKS = ["draft","plan","develop","step","audit"]
const PLAN_COLUMNS = [["title",200],["repo",76],["branch",160],["status",84],["environment",96],["run_state",100],["checks",170],["prompt",170]]
const SYSTEMS = { linux: 'Linux', windows: 'Windows', macos: 'macOS' }
const MARK = 'aiws:delivery'

function clip(value, max) {
  const text = String(value ?? '').trim()
  return text.length > max ? text.slice(0, max - 1) + '…' : text
}

function line(value, max = 200) {
  return clip(String(value ?? '').replace(/[\s\u0000-\u001f]+/g, ' '), max)
}

function stamp(value, exact = false) {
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

function platform(value) {
  const key = String(value ?? '')
    .trim()
    .toLowerCase()
    .replace(/[\s/]+/g, '')
  if (key === '' || key === 'linux') return 'linux'
  if (['windows', 'win', 'win32', 'win64', 'windows10', 'windows11'].includes(key)) return 'windows'
  if (['macos', 'macosx', 'mac', 'osx', 'osxmacos', 'darwin'].includes(key)) return 'macos'
  return null
}

function validRef(ref) {
  return (
    typeof ref === 'string' &&
    ref.length <= 200 &&
    /^[A-Za-z0-9_][A-Za-z0-9._/-]*$/.test(ref) &&
    !/\.\.|\/\/|\/\.|[./]$/.test(ref) &&
    !ref.split('/').some((part) => part.endsWith('.lock'))
  )
}

const validSha = (value) => /^([0-9a-f]{40}|[0-9a-f]{64})$/.test(String(value ?? ''))

function repoPath(value, name = '仓库') {
  const text = String(value ?? '').trim()
  if (/^https?:\/\/[^/]*@/i.test(text)) throw Error(name + ' 的地址里不能带账号或令牌。')
  const match = text.match(/^https:\/\/github\.com\/([A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?)\/([A-Za-z0-9_][A-Za-z0-9._-]{0,99}?)(?:\.git)?\/?$/i)
  if (!match || match[2].includes('..')) throw Error(name + ' 的地址无效。请填写 https://github.com/组织/仓库。')
  return match[1] + '/' + match[2]
}

function configuration(repos, policy, own = false) {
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

const isDone = (row) => ['done', '已完成'].includes(row.状态)
const planOrder = (rows) =>
  [...rows].sort((a, b) => {
    const left = [a.顺序 || '\uffff', a._id]
    const right = [b.顺序 || '\uffff', b._id]
    return left[0] < right[0] ? -1 : left[0] > right[0] ? 1 : left[1] < right[1] ? -1 : 1
  })
const planOf = (rows, need) => planOrder(rows.filter((row) => row.需求 === need))
const orderKeys = (last, count) =>
  Array.from({ length: count }, (_, i) => (last ? last + 'n' : 'a') + String(i + 1).padStart(4, '0') + 'a')

function readPlan(config, rows, all = rows) {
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

function nextTodo(items) {
  const next = items.find((item) => !item.done)
  if (!next) throw Error('已完成 ' + items.length + ' / ' + items.length + ' 项。请运行 DV 或进行需求验收。')
  return next
}

const expand = (template, vars) =>
  String(template ?? '').replace(/\{\{\s*([^{}]+?)\s*\}\}/g, (whole, name) => (Object.hasOwn(vars, name) ? String(vars[name] ?? '') : whole))

const todoVars = (need, item) => ({
  需求: need,
  任务: item.title,
  仓库: item.repo.path,
  分支: item.branch,
  目标分支: item.repo.base,
  开发环境: SYSTEMS[item.system],
  验证方法: item.checks || '仓库自带的测试',
})

const planLines = (items) =>
  items.map((item) => item.title + '　' + item.repo.path + ' · ' + item.branch + ' → ' + item.repo.base).join('\n')

const versions = (items, bases) =>
  items.map(({ repo, branch, head }) => [repo.alias, repo.path, repo.base, bases.get(repo.path), branch, head].join(' ')).sort().join('\n')

const accepted = (items, doc, bases) => stamp(versions(items, bases) + '\n' + stamp(doc), true)

function finalCheck(items, checks, doc) {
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

function deliveryList(items, bases) {
  return items.map(({ repo, branch, head, title }) => ({ repo: repo.path, alias: repo.alias, branch, base: repo.base, base_sha: bases.get(repo.path), head, title }))
}

function pullChecks(rollup) {
  const states = (rollup ?? []).map((item) => String(item.conclusion || item.state || item.status || '').toUpperCase())
  if (!states.length) return '无检查'
  if (states.some((s) => ['FAILURE', 'ERROR', 'CANCELLED', 'TIMED_OUT', 'ACTION_REQUIRED', 'STARTUP_FAILURE'].includes(s))) return '未通过'
  if (states.some((s) => !['SUCCESS', 'NEUTRAL', 'SKIPPED'].includes(s))) return '进行中'
  return '通过'
}

function issueText({ item, doc, sources, check, todos }) {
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

function answerOf(text) {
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

const texts = (value, max = 20, size = 600) =>
  (Array.isArray(value) ? value : value ? [value] : [])
    .slice(0, max)
    .map((item) => clip(typeof item === 'string' ? item : JSON.stringify(item), size))
    .filter(Boolean)

const spots = {
  n: [0.5, 0],
  nne: [0.75, 0],
  ne: [1, 0],
  ene: [1, 0.25],
  e: [1, 0.5],
  ese: [1, 0.75],
  se: [1, 1],
  sse: [0.75, 1],
  s: [0.5, 1],
  ssw: [0.25, 1],
  sw: [0, 1],
  wsw: [0, 0.75],
  w: [0, 0.5],
  wnw: [0, 0.25],
  nw: [0, 0],
  nnw: [0.25, 0],
}

function endpoint(block, anchor) {
  const entity_id = block.entity_id ?? block.id
  const { x, y, w, h } = block.placement ?? block
  if (!entity_id || ![x, y, w, h].every(Number.isFinite))
    throw new Error('A connector needs a block id and placement')
  if (!Object.hasOwn(spots, anchor)) throw new Error('Unknown rectangular anchor ' + anchor)
  const [u, v] = spots[anchor]
  return { x: x + u * w, y: y + v * h, binding: { entity_id, anchor: { kind: 'named', id: anchor } } }
}

function edge(id, parent, order, from, to, end = 'w', start = 'e') {
  const a = endpoint(from, start)
  const b = endpoint(to, end)
  const flip = { ...(a.x > b.x && { h: true }), ...(a.y > b.y && { v: true }) }
  return [
    {
      op: 'entity.create',
      type_id: 'buckyos.cell',
      entity_id: id,
      parent_id: parent,
      order_key: order,
      placement: {
        x: Math.min(a.x, b.x),
        y: Math.min(a.y, b.y),
        w: Math.abs(a.x - b.x),
        h: Math.abs(a.y - b.y),
      },
      payload: {
        view: { type: 'connector', version: 1 },
        route: 'curve',
        start: a.binding,
        end: b.binding,
        ...(flip.h || flip.v ? { flip } : {}),
        config: { stroke: '#819bb6', width: 2, dash: 'dashed', start_cap: 'none', end_cap: 'none' },
      },
    },
  ]
}

function reference(entity_id, label) {
  return { type: 'object_link', attrs: { ref: { entity_id }, label } }
}
function inline(line) {
  const tokens = line.split(/(\*\*[^*]+\*\*|`[^`]+`|\[[^\]]+\]\((?:#[a-z0-9_-]+|https?:\/\/[^\s)]+)\))/g)
  return tokens.filter(Boolean).map((token) => {
    const link = token.match(/^\[([^\]]+)\]\(([^)]+)\)$/)
    if (link) {
      if (link[2].startsWith('#')) return reference(link[2].slice(1), link[1])
      return { type: 'text', text: link[1], marks: [{ type: 'link', attrs: { href: link[2] } }] }
    }
    if (token.startsWith('**') && token.endsWith('**') && token.length > 4)
      return { type: 'text', text: token.slice(2, -2), marks: [{ type: 'strong' }] }
    if (token.startsWith('`') && token.endsWith('`') && token.length > 2)
      return { type: 'text', text: token.slice(1, -1), marks: [{ type: 'code' }] }
    return { type: 'text', text: token }
  })
}
function richtext(markdown) {
  let seq = 0
  const block = (type, content, attrs = {}) => ({ type, attrs: { block_id: 'p' + ++seq, ...attrs }, content })
  const paragraph = (value) => block('paragraph', inline(value))
  const content = []
  let list = null
  for (const line of markdown.split(/\r?\n/)) {
    const title = line.match(/^(#{1,3})\s+(.+)$/)
    const li = line.match(/^\s*(?:[-*+]|(\d+)[.)])\s+(.+)$/)
    if (li) {
      const kind = li[1] ? 'ordered_list' : 'bullet_list'
      if (list?.type !== kind) {
        list = block(kind, [], li[1] ? { start: Math.max(1, Number(li[1])) } : {})
        content.push(list)
      }
      list.content.push(block('list_item', [paragraph(li[2])]))
    } else {
      list = null
      if (title) content.push(block('heading', inline(title[2]), { level: title[1].length }))
      else if (line.trim()) content.push(paragraph(line))
    }
  }
  if (!content.length) content.push(paragraph(''))
  return { type: 'doc', content }
}
function needPage({ need, title, order, panel }) {
  const id = 'req-' + need
  const create = (entity_id, type_id, parent_id, order_key, payload) => ({ op: 'entity.create', entity_id, type_id, parent_id, order_key, payload })
  return [
    create(id + '-content', 'buckyos.container', 'canvas-content', order, { kind: 'folder', title, system: 'surface_content', surface_id: id }),
    create(id, 'buckyos.container', 'current', order, {
      kind: 'surface',
      title,
      layout: { mode: 'flow' },
      content_folder_id: id + '-content',
      config: { interactive: true, instance: { seed: id, definition: panel.def_ref } },
    }),
    create(id + '-work', 'buckyos.cell', id, 'a', { ...panel, title: '需求进展', view: { type: 'html' } }),
    create(id + '-doc', 'buckyos.cell', id, 'b', { title: '需求文档', view: { type: 'richtext' }, source_ref: { entity_id: 'doc-' + need } }),
    create(id + '-plan', 'buckyos.cell', id, 'c', {
      title: '开发计划',
      view: { type: 'table' },
      source_ref: { entity_id: 'plan-data' },
      fields: PLAN_COLUMNS.map(([field_id, width]) => ({ field_id, width })),
      filter: { op: 'and', args: [{ op: 'cmp', field_id: 'need', operator: 'eq', value: need }] },
    }),
  ]
}
function needDoc({ need, title, body, sources = [], order }) {
  const doc = richtext(body)
  if (sources.length) {
    doc.content.push({
      type: 'paragraph',
      attrs: { block_id: 'sources' },
      content: [{ type: 'text', text: '来源　', marks: [{ type: 'strong' }] }, ...sources.flatMap(([id, label], i) => [...(i ? [{ type: 'text', text: '　' }] : []), reference(id, label)])],
    })
  }
  return { op: 'entity.create', entity_id: 'doc-' + need, type_id: 'buckyos.richtext', parent_id: 'req-docs', order_key: order, name: title, payload: { content: doc } }
}
const el = (id) => document.getElementById(id)
const PAGE = aiws.context.surface_id
const SVG = 'http://www.w3.org/2000/svg'
const PATHS = {
  draft: 'M5 3h9l5 5v13H5zM14 3v6h5M9 13h6M9 17h4',
  active: 'M6 7v9m0 0c0-6 12-1 12-9M3 4a3 3 0 1 0 6 0a3 3 0 1 0-6 0M3 19a3 3 0 1 0 6 0a3 3 0 1 0-6 0M15 4a3 3 0 1 0 6 0a3 3 0 1 0-6 0',
  review: 'M6 7v10M13 5h2q4 0 4 4v8M16 2l-3 3 3 3M3 4a3 3 0 1 0 6 0a3 3 0 1 0-6 0M3 20a3 3 0 1 0 6 0a3 3 0 1 0-6 0M16 20a3 3 0 1 0 6 0a3 3 0 1 0-6 0',
  scan: 'M20 10a8 8 0 0 0-14-4L3 9m0-6v6h6m-5 5a8 8 0 0 0 14 4l3-3m0 6v-6h-6',
}
const rows = (name) => aiws.input(name).rows()
const uid = () => Array.from(crypto.getRandomValues(new Uint8Array(12)), (n) => 'abcdefghijkmnpqrstuvwxyz23456789'[n % 32]).join('')
const when = (value) => (value ? new Date(value).toLocaleString(aiws.locale, { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' }) : '')
let noticeTimer

function notice(text, error = false) {
  clearTimeout(noticeTimer)
  const box = el('notice')
  box.hidden = false
  box.className = error ? 'error' : ''
  box.textContent = text
  noticeTimer = setTimeout(() => (box.hidden = true), error ? 9000 : 3500)
}

const guard = (fn) => async (event) => {
  event?.stopPropagation?.()
  event?.preventDefault?.()
  const button = event?.currentTarget instanceof HTMLButtonElement ? event.currentTarget : null
  if (button?.disabled) return
  if (button) button.disabled = true
  try {
    await fn(event)
  } catch (error) {
    notice(error.message || String(error), true)
  } finally {
    if (button) button.disabled = false
  }
}

function h(tag, props = {}, ...children) {
  const node = document.createElement(tag)
  for (const [key, value] of Object.entries(props)) {
    if (value === undefined || value === null || value === false) continue
    if (key.startsWith('on')) node.addEventListener(key.slice(2), guard(value))
    else if (key === 'class') node.className = value
    else if (key in node && key !== 'list') node[key] = value
    else node.setAttribute(key, value)
  }
  node.append(...children.flat(9).filter((child) => child !== null && child !== undefined && child !== false))
  return node
}

const act = (label, fn, primary) => h('button', { type: 'button', class: primary ? 'primary' : '', onclick: fn }, label)

function icon(name) {
  const svg = document.createElementNS(SVG, 'svg')
  svg.setAttribute('viewBox', '0 0 24 24')
  svg.setAttribute('class', 'icon')
  const path = document.createElementNS(SVG, 'path')
  path.setAttribute('d', PATHS[name])
  svg.append(path)
  return svg
}

function stored(table, values) {
  const out = {}
  for (const [name, value] of Object.entries(values)) {
    const field = FIELDS[table][name]
    if (!field) throw Error(table + ' 没有字段 ' + name)
    if (value === undefined || value === null) continue
    out[field.id] = field.options ? field.options[value] : value
  }
  return out
}

const source = (table) => table + '-data'
const insert = (table, record_id, values) => ({ op: 'table.insert_records', source_id: source(table), records: [{ record_id, values: stored(table, values) }] })

async function revise(table, changes) {
  const records = new Map((await aiws.input(table).records()).map((row) => [row.record_id, row]))
  const values = []
  for (const [record_id, patch] of Object.entries(changes)) {
    const row = records.get(record_id)
    if (!row) throw Error('这一行已经不在了，请刷新后重试。')
    for (const [field_id, value] of Object.entries(stored(table, patch)))
      if (JSON.stringify(row.values[field_id]) !== JSON.stringify(value)) values.push({ record_id, field_id, value, expect: { rev: row.revs[field_id] ?? 0 } })
  }
  return values.length ? [{ op: 'table.set_values', source_id: source(table), values }] : []
}

async function seen(table, list, names = Object.keys(FIELDS[table])) {
  const now = await rows(table)
  if (list.every((row) => now.some((one) => one._id === row._id && names.every((name) => JSON.stringify(one[name] ?? null) === JSON.stringify(row[name] ?? null))))) return
  document.activeElement?.blur()
  await refresh()
  throw Error('这条内容刚刚变了，已经重新显示，请核对后再操作。')
}

async function commit(operations, label) {
  if (!operations.length) return
  const outcome = await aiws.submit(operations, label)
  if (!['accepted', 'saved_locally'].includes(outcome?.status)) throw Error('没有保存。内容可能刚被别人改过，请刷新后重试。')
}

const save = async (table, id, patch, label) => commit(await revise(table, { [id]: patch }), label)

async function go(page) {
  await aiws.emit('go', { page })
}

async function launch(key, params = {}, vars = {}, template = key) {
  for (const [name, table] of [['need', 'items'], ['pull', 'items'], ['todo', 'plan'], ['release', 'releases']])
    if (params[name] && (await rows(table)).find((row) => row._id === params[name])?.样例) throw Error('这是样例，不会在设备上执行。添加自己的仓库和需求后再运行。')
  const setting = (await rows('templates')).find((row) => row._id === template)
  const event = { ...params }
  if (ASKS.includes(key) && event.prompt === undefined) {
    if (!setting?.提示词?.trim()) throw Error('请先在「工作区配置」填写「' + (setting?.操作 ?? template) + '」的提示词。')
    event.prompt = expand(setting.提示词, vars)
  }
  const result = await aiws.emit('run_' + key.replaceAll('-', '_'), event)
  if (!result?.handled) throw Error('现在是编辑模式。切换到使用模式后再运行。')
}

const own = async () => (await aiws.read(aiws.context.cell_id)).content.payload

async function settings() {
  const [repos, policy] = await Promise.all([rows('repos'), rows('policy')])
  try {
    if (!repos.some((row) => !row.样例)) return { repos, policy, config: null, problem: '还没有自己的仓库。可以先记录需求，自动开发前请在「工作区配置」添加仓库。' }
    return { repos, policy, config: configuration(repos, policy, true), problem: '' }
  } catch (error) {
    return { repos, policy, config: null, problem: error.message }
  }
}

function avatar(name, tag = 'span', props = {}) {
  const colors = [
    ['#e5e6ff', '#4c3ca6'],
    ['#ffe7d8', '#98401d'],
    ['#deefe9', '#0f6654'],
    ['#dfeaff', '#24539a'],
    ['#f6e1f0', '#96306a'],
  ]
  const [bg, ink] = colors[[...name].reduce((sum, c) => sum + c.charCodeAt(0), 0) % colors.length]
  const node = h(tag, { ...props, class: 'owner' }, name === '待认领' ? '+' : /^[a-z]+$/i.test(name) ? name.slice(0, 2).toUpperCase() : [...name][0])
  node.style.background = bg
  node.style.color = ink
  return node
}

function owner(item) {
  const name = item.负责人 || '待认领'
  const node = avatar(name, 'button', { type: 'button', title: '负责人　' + name, 'aria-label': '更换负责人，现在是' + name })
  node.onclick = guard(() => chooseOwner(item, node))
  return node
}

async function chooseOwner(item, anchor) {
  const menu = el('ownerMenu')
  const names = new Set([...(await rows('items')).map((row) => row.负责人).filter(Boolean), '待认领'])
  const assign = async (name) => {
    if (!name) return
    menu.hidden = true
    await save('items', item._id, { 负责人: name === '待认领' ? '' : name }, '更换负责人')
  }
  el('people').replaceChildren(...[...names].map((name) => h('button', { type: 'button', onclick: () => assign(name) }, avatar(name), name)))
  menu.querySelector('form').onsubmit = guard(() => assign(el('ownerName').value.trim()))
  el('ownerName').value = ''
  menu.hidden = false
  if (PAGE !== 'main') aiws.expand(Math.max(document.body.scrollHeight, 420))
  const r = anchor.getBoundingClientRect()
  menu.style.left = Math.max(4, Math.min(r.right - menu.offsetWidth, innerWidth - menu.offsetWidth - 4)) + 'px'
  menu.style.top = Math.max(4, Math.min(r.bottom + 5, innerHeight - menu.offsetHeight - 4)) + 'px'
}

document.addEventListener('pointerdown', (event) => {
  if (!event.target.closest('#ownerMenu')) el('ownerMenu').hidden = true
})
document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape') el('ownerMenu').hidden = true
})

function openDialog(title, content, buttons) {
  const dialog = el('dialog')
  const close = () => {
    dialog.close()
    fit()
  }
  dialog.replaceChildren(
    h('form', { onsubmit: () => {} }, h('h2', {}, title), content, h('div', { class: 'actions' }, buttons(close), act('取消', close))),
  )
  if (!dialog.open) dialog.showModal()
  if (PAGE !== 'main') aiws.expand(Math.max(420, dialog.firstElementChild.offsetHeight + 40))
}

function fit() {
  if (PAGE === 'main') return
  requestAnimationFrame(() => {
    if (el('dialog').open) return
    const height = [...el('panel').children].reduce((sum, node) => sum + node.offsetHeight + 14, 24)
    aiws.expand(Math.max(90, Math.min(height, 2400)))
  })
}

const badge = (text) =>
  h('span', { class: 'badge' + (/^(通过|正常|待确认|已完成|已交付|可以合入|已打开|已合并)$/.test(text) ? ' good' : /失败|未通过|冲突|不|缺|只读|未登录|阻断|需要修改/.test(text) ? ' bad' : /等待|待|部分|草稿|过期/.test(text) ? ' wait' : '') }, text)

const field = (label, control) => h('label', { class: 'field' }, label, control)
function reading(text) {
  const parts = []
  let list = null
  let code = null
  for (const one of String(text ?? '').split('\n')) {
    if (/^\s*```/.test(one)) {
      if (code) code = null
      else parts.push((code = h('pre', {})))
      list = null
      continue
    }
    if (code) {
      code.append(one + '\n')
      continue
    }
    const head = one.match(/^#{1,6}\s+(.*)$/)
    const item = one.match(/^\s*[-*]\s+(.*)$/)
    if (item) {
      if (!list) parts.push((list = h('ul', {})))
      list.append(h('li', {}, item[1]))
      continue
    }
    list = null
    if (head) parts.push(h('h4', {}, head[1]))
    else if (one.trim()) parts.push(h('p', {}, one))
  }
  return h('div', { class: 'report text' }, parts)
}
const report = (title, text, open = false) => (text ? h('details', { open, ontoggle: fit }, h('summary', {}, title), reading(text)) : null)
const copyLink = (url, label) => h('button', { type: 'button', class: 'link', title: url, onclick: async () => { await aiws.copy(url); notice('链接已复制，在浏览器里打开。') } }, label)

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

async function paintReview() {
  const items = await rows('items')
  const item = items.find((row) => row.类型 === 'PR' && pageOf(row) === PAGE)
  if (!item) return [h('div', { class: 'blank' }, '这张 PR 卡片已移除。'), act('版本主画布', () => go('main'))]
  const rounds = (await rows('reviews')).filter((row) => row.PR === item.标识).sort((a, b) => b.轮次 - a.轮次)
  const stale = item.提交 !== item.已审提交
  const [latest, ...older] = rounds
  const again = () => launch('audit', { pull: item._id }, { 需求: item.标题, PR: item.编号, 分支: item.分支, 目标分支: item.目标分支 })
  return [
    h('div', { class: 'row wrap' }, h('button', { type: 'button', class: 'link', onclick: () => go('main') }, '← 版本主画布'), h('span', { class: 'grow' }), badge(stageOf(item)), owner(item)),
    h('div', { class: 'box' }, h('h2', {}, item.编号 + '　' + item.标题), h('p', { class: 'quiet' }, item.作者 + '　' + item.分支 + ' → ' + item.目标分支 + '　PR 检查' + item.检查), h('p', { class: 'mono text' }, item.提交), h('div', { class: 'actions' }, item.来源 ? copyLink(item.来源, '复制 PR 链接') : null)),
    item.关闭 === true
      ? h('div', { class: 'box' }, 'PR 已' + (stageOf(item) === '已合并' ? '合并' : '关闭') + '，保留审查记录。')
      : !latest
        ? h('div', { class: 'box next' }, h('p', {}, '还没有审查。会在选定的设备上只读检查这个提交。'), h('div', { class: 'actions' }, act('执行 Review', again, true)))
        : stale
          ? h('div', { class: 'box alert' }, h('p', {}, 'PR 有新的提交，下面的结论只对应旧提交。'), h('div', { class: 'actions' }, act('重新 Review', again, true)))
          : null,
    latest ? round(latest, item, !stale) : null,
    older.length ? h('div', { class: 'box' }, h('h3', {}, '更早的审查'), older.map((row) => report('第 ' + row.轮次 + ' 轮　' + row.结论 + '　' + String(row.提交).slice(0, 12), row.报告))) : null,
  ]
}

function round(row, item, current) {
  return h(
    'div',
    { class: 'box' },
    h('div', { class: 'row wrap' }, h('h3', {}, '第 ' + row.轮次 + ' 轮'), badge(row.结论), current ? null : badge('旧提交'), h('span', { class: 'quiet' }, String(row.提交).slice(0, 12) + '　' + when(row.时间))),
    reading(row.报告),
    h(
      'div',
      { class: 'actions' },
      current ? act('重新 Review', () => launch('audit', { pull: item._id }, { 需求: item.标题, PR: item.编号, 分支: item.分支, 目标分支: item.目标分支 })) : null,
      act('转成补充意图', () => toIntent(item.编号 + ' 第 ' + row.轮次 + ' 轮审查', row.报告, '来自 ' + item.来源 + '，提交 ' + row.提交)),
      current && !row.已发送 ? act('发送到 GitHub', () => launch('return', { review: row._id, body: row.报告 })) : null,
      row.已发送 ? copyLink(row.已发送, '已发送，复制链接') : null,
    ),
  )
}

async function toIntent(title, text, origin, need = '') {
  const body = h('textarea', { rows: 9, maxLength: 6000 })
  body.value = title + '\n' + text
  openDialog('转成补充意图', [h('p', { class: 'quiet' }, '保留要处理的条目。保存后成为版本主画布上的一张便签，可以再次整理。'), field('内容', body)], (close) =>
    act('贴到主画布', async () => {
      if (!body.value.trim()) throw Error('请写下要处理的内容。')
      const id = 'note-' + uid()
      const count = (await aiws.outline('main-content', 1)).filter((entry) => entry.type_id === 'buckyos.annotation').length
      await commit(
        [
          { op: 'entity.create', entity_id: id + '-data', type_id: 'buckyos.annotation', parent_id: 'main-content', order_key: 'z' + uid(), payload: { kind: 'note', body: body.value.trim() + '\n\n' + origin + (need ? '\n关联需求 ' + need : ''), style: { look: 'tape', color: '#ffddca' } } },
          { op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: 'main', order_key: 'z' + uid(), placement: { x: 14 + (count % 5) * 215, y: 800 + Math.floor(count / 5) * 175, w: 201, h: 160 }, payload: { view: { type: 'note', version: 2 }, source_ref: { entity_id: id + '-data' } } },
        ],
        '转成补充意图',
      )
      close()
      notice('已贴到版本主画布。')
    }, true),
  )
}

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

async function paintSettings() {
  const { repos, policy, config, problem } = await settings()
  const checks = await rows('checks')
  const progress = await rows('sync')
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
              const cursor = progress.find((one) => one.仓库 === repo.alias)
              return h(
                'li',
                {},
                h('div', { class: 'row wrap' }, h('strong', {}, repo.alias), h('span', { class: 'mono cut quiet' }, repo.path), h('span', { class: 'grow' }), repo === config.primary ? badge('主 Issue') : null, badge(name)),
                h('p', { class: 'quiet text' }, text + (row ? '\n' + row.设备 + '　' + (row.账号 || '未知账号') + '　权限 ' + (row.仓库权限 || '未知') + '　写入' + (row.写权限 || '未知') + '　' + when(row.检查时间) : '') + (cursor ? '\nIssue 同步　' + (cursor.问题 || cursor.上次结果) + '　' + when(cursor.时间) : '')),
              )
            }),
          ),
        )
      : null,
    h(
      'div',
      { class: 'actions' },
      real.length && canConfigure ? act('设置自动化', () => automation(config), true) : null,
      real.length ? act('检查配置', () => launch('config')) : null,
      real.length ? act('检查 OOD1 GitHub CLI', () => launch('gh-status')) : null,
      real.length ? act('同步 Issue', () => launch('sync')) : null,
      act('宏与授权', () => go('macros')),
      act('查看原始意图', () => go('intents')),
      samples ? act('清除样例', clearSamples) : null,
    ),
    policy.length === 1 && policy[0]['自动同步 Issue'] === true ? h('p', { class: 'quiet' }, '自动同步已打开。还需要工作区所有者在「宏与授权」里为「同步 Issue」设定周期，关掉画布后才会继续运行。') : null,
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

async function sourcesOf() {
  const notes = await aiws.outline('main-content', 1)
  const inbox = await rows('inbox')
  const names = new Map(inbox.map((row) => [row._id, { label: row.仓库 + '#' + row.编号 + '　' + row.标题, issue: row }]))
  for (const entry of notes) if (entry.type_id === 'buckyos.annotation') names.set(entry.entity_id, { label: line(entry.title || entry.name || '便签', 40), note: true })
  return names
}

const refs = (text) => String(text ?? '').split(/[\s,]+/).filter(Boolean)
const picked = new Set()

async function paintIntents() {
  const [candidates, inbox] = await Promise.all([rows('candidates'), rows('inbox')])
  const names = await sourcesOf()
  const open = candidates.filter((row) => row.类型 !== '修订' && row.决定 === '待决定')
  for (const id of picked) if (!open.some((row) => row._id === id)) picked.delete(id)
  const waiting = inbox.filter((row) => row.处理 === '待整理' && row['GitHub 状态'] !== 'closed').length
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

function candidateBox(row, names) {
  const title = h('input', { value: row.标题, maxLength: 120, 'aria-label': '标题' })
  const body = h('textarea', { rows: 6, maxLength: 12000, value: row.正文 ?? '', 'aria-label': '正文' })
  const checks = h('textarea', { rows: 3, maxLength: 6000, value: row.验收条件 ?? '', 'aria-label': '验收条件' })
  const box = h('input', { type: 'checkbox', checked: picked.has(row._id), onchange: (event) => (event.target.checked ? picked.add(row._id) : picked.delete(row._id)) })
  const edited = () => ({ 标题: line(title.value, 120), 正文: body.value.trim(), 验收条件: checks.value.trim() })
  const keep = async () => {
    await seen('candidates', [row])
    await save('candidates', row._id, edited(), '修改候选需求')
  }
  return h(
    'div',
    { class: 'box', 'data-candidate': row._id },
    h('label', { class: 'pick' }, box, '选中后可以合并', row.样例 ? badge('样例') : null),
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
      }),
      act('退回', () => save('candidates', row._id, { 决定: '已退回' }, '退回候选需求')),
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
  const page = needPage({ need, title: edited.标题, order, panel: { def_ref, bindings: { ...bindings, doc: { entity_id: 'doc-' + need } }, on } })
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
  const loose = plan.filter((row) => !row.需求 || !items.some((item) => item._id === row.需求))
  return [
    h('p', { class: 'quiet' }, '所有需求的 TODO 都在这里。执行从各自的需求画布开始。'),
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
    return paintBoard(state.config)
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
    if (state.config) return automation(state.config)
    if (state.repos.some((row) => !row.样例)) return go('settings')
    await aiws.userState.set('manual', false)
    manual = false
    await refresh()
  }) : '',
  h('span', { class: 'grow' }),
  ...[['intents', '候选需求'], ['branch', '开发计划'], ['release', '发布准备'], ['records', '交付记录'], ['backlog', '未规划'], ['settings', '工作区配置']].map(([page, label]) => h('button', { type: 'button', class: 'link', onclick: () => go(page) }, label)),
)
el('scan').append(icon('scan'), '扫描 PR')
el('scan').onclick = guard(() => launch('scan-pr'))
for (const box of document.querySelectorAll('.stack')) box.addEventListener('scroll', wires)
addEventListener('resize', () => (paint ? fit() : wires()))
for (const name of aiws.inputs()) aiws.watch(name, again)
aiws.watch('templates', () => keepPrompts().catch(() => {}))
keepPrompts().catch(() => {})
async function startWorkbench() {
  if (!paint && canConfigure) manual = await aiws.userState.get('manual') === true
  await again()
  aiws.ready()
}
startWorkbench()
