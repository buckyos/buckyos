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
const hasTextField = async (table, name) => (await aiws.input(table).fields()).some((f) => f.id === FIELDS[table][name].id && f.name === name && f.type === 'text')
const uid = () => Array.from(crypto.getRandomValues(new Uint8Array(12)), (n) => 'abcdefghijkmnpqrstuvwxyz23456789'[n % 32]).join('')
const when = (value) => (value ? new Date(value).toLocaleString(aiws.locale, { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' }) : '')
let noticeTimer

function notice(text, error = false) {
  clearTimeout(noticeTimer)
  const box = el('dialog').open ? el('dialog').querySelector('[role="status"]') : el('notice')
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
  if (['draft', 'plan', 'develop', 'start'].includes(key)) {
    const { policy, config, problem } = await settings()
    if (!config) throw Error(problem)
    if (config.product && !config.project) {
      openDialog('请先准备版本目录', [h('p', {}, '核对产品主仓 ' + config.product.path + ' 的入口和授权范围，再同步版本 ' + config.versionId + '。')], (close) => act('工作区配置', () => { close(); return go('settings') }, true))
      return
    }
    event.project = policy[0]._id
  }
  if (ASKS.includes(key) && event.prompt === undefined) {
    if (!setting?.提示词?.trim()) throw Error('请先在「工作区配置」填写「' + (setting?.操作 ?? template) + '」的提示词。')
    event.prompt = expand(setting.提示词, vars)
  }
  const action = DIRECTORY_EVENTS[key]
  if (action && (await own()).on?.[action]?.wish_id !== 'macro-' + key) throw Error('工作区尚未绑定目录操作。请由主人升级工作区并核对授权。')
  const result = await aiws.emit(action || 'run_' + key.replaceAll('-', '_'), event)
  if (!result?.handled) throw Error('现在是编辑模式。切换到使用模式后再运行。')
}

const own = async () => (await aiws.read(aiws.context.cell_id)).content.payload
const splitPlan = (item) => launch('develop', { need: item._id }, { 需求: item.标题 })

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

function openDialog(title, content, buttons, cancel = '取消') {
  const dialog = el('dialog')
  const close = () => {
    dialog.close()
    fit()
  }
  dialog.replaceChildren(
    h('form', { onsubmit: () => {} }, h('h2', {}, title), content, h('div', { class: 'actions' }, buttons(close), act(cancel, close)), h('p', { role: 'status', hidden: true })),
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
