import { ago, has, setLanguage, t, today } from './i18n.js'
import { isOwner, renew, token } from './session.js'

// The read API of this garden (README.md): `home` of garden.json, or the Zone's `/home/<user>/garden/<app>/`.
export const app = { garden: null, base: '', text: 't' }
const at = (path) => `${app.base}${path}`
const sourcesUrl = () => at('sources.json')
export const eventsUrl = () => at('events.json')
const feedUrl = (id) => at(`feed/${id}.json`)
export const articleUrl = (id) => at(`a/${id}.json`)

const ROUTE = /^(?:([ase])=([a-z0-9_-]{1,64}))?$/
const IMAGE = /^img\/[0-9a-f]{64}\.[a-z0-9]{1,5}$/
const FRESH_MS = 60000
const SIGN_IN_AGAIN_MS = 30000
const ICONS = {
  back: 'M15 5l-7 7 7 7',
  fold: 'M6 9l6 6 6-6',
  next: 'M9 5l7 7-7 7',
  out: 'M8 7h9v9M17 7L7 17',
  gone: 'M4 5h16v14H4zM4 15l4.5-4.5L13 15l2.5-2.5L20 17M3 3l18 18',
}
const TONE = { ok: 'good', failed: 'bad', needs_login: 'warn', needs_upgrade: 'info' }

const store = new Map()
const flights = new Set()
const again = new Set()
const columns = { wanted: new Set(), folds: new Map() }
const images = new Map()
const broken = new Set()

let root = null
let view = null
let reader = null
let seen = {}
let queued = false
let warming = null
let refreshedAt = 0
let saving = 0
let lastY = 0
let away = false
let watcher = null

function recall(area, key) {
  try { return window[area].getItem(`garden.${key}`) } catch { return null }
}

function keep(area, key, value) {
  try { window[area].setItem(`garden.${key}`, value) } catch { /* the page works without storage */ }
}

export const str = (value) => (typeof value === 'string' ? value : '')
export const arr = (value) => (Array.isArray(value) ? value : [])

export function h(tag, props, ...kids) {
  const el = document.createElement(tag)
  for (const [name, value] of Object.entries(props ?? {})) {
    if (value == null || value === false) continue
    if (name.startsWith('on')) el.addEventListener(name.slice(2), value)
    else el.setAttribute(name, value === true ? '' : value)
  }
  el.append(...kids.flat(2).filter((kid) => kid != null && kid !== false && kid !== ''))
  return el
}

export function icon(name) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg')
  const path = document.createElementNS('http://www.w3.org/2000/svg', 'path')
  svg.setAttribute('viewBox', '0 0 24 24')
  svg.setAttribute('class', 'icon')
  svg.setAttribute('aria-hidden', 'true')
  path.setAttribute('d', ICONS[name])
  svg.append(path)
  return svg
}

export function web(url) {
  try {
    const parsed = new URL(url)
    return parsed.protocol === 'http:' || parsed.protocol === 'https:' ? parsed.href : null
  } catch {
    return null
  }
}

export function host(url) {
  try { return new URL(url).hostname.replace(/^www\./, '') } catch { return '' }
}

const href = (route) => (route ? `?${route}` : location.pathname)

export const inside = (route, props, ...kids) => h('a', { ...props, href: href(route) }, ...kids)

export function outside(url, props, ...kids) {
  const target = web(url)
  return target && h('a', { ...props, href: target, target: '_blank', rel: 'noopener noreferrer' }, ...kids)
}

// ── Data: what is in the browser's cache shows first, the network's answer replaces it ──

function signIn() {
  // Without a session the App's host takes the visitor to sign in: a reload asks it, at most once in a while.
  const last = Number(recall('sessionStorage', 'signin')) || 0
  if (Date.now() - last < SIGN_IN_AGAIN_MS) return
  keep('sessionStorage', 'signin', String(Date.now()))
  location.reload()
}

// An answer that is not read keeps its request open.
const drain = (response) => response.arrayBuffer().catch(() => {})

export async function request(url, init) {
  const ask = () => {
    const bearer = token()
    return fetch(url, { ...init, credentials: 'omit', headers: bearer ? { Authorization: `Bearer ${bearer}` } : {} })
  }
  let response = await ask()
  if (response.status === 401) {
    // a token the API no longer takes: renewed, or else the garden is read anonymously
    await drain(response)
    await renew()
    response = await ask()
  }
  if ((response.status === 401 || response.status === 403) && !token()) signIn()
  return response
}

async function read(url, init) {
  const response = await request(url, init)
  const text = await response.text()
  if (response.status === 404) return { state: 'missing', text: '' }
  if (!response.ok) throw new Error(`${url}: ${response.status}`)
  return { state: 'ok', text, data: JSON.parse(text) }
}

// Whether the last answer for this address came out of the browser's cache without asking the host. Not knowing counts as yes.
const unasked = (url) => !performance.getEntriesByName?.(new URL(url, location.href).href).at(-1)?.transferSize

function put(url, next) {
  const was = store.get(url)
  store.set(url, { ...next, at: Date.now() })
  if (!was || was.text !== next.text || was.state !== next.state || !was.late !== !next.late) invalidate()
}

async function load(url, first) {
  try {
    if (first) {
      const kept = await read(url, { cache: 'force-cache' })
      const live = !unasked(url)
      put(url, { ...kept, live })
      if (live) return
    }
    put(url, { ...await read(url), live: true })
  } catch {
    put(url, { ...(store.get(url) ?? { state: 'error', text: '' }), live: false, late: true })
  }
}

function sync(url, force) {
  const had = store.get(url)
  if (flights.has(url)) {
    if (force) again.add(url)
    return
  }
  if (!force && (had?.live || had?.late) && Date.now() - had.at < FRESH_MS) return
  flights.add(url)
  load(url, !had).finally(() => {
    flights.delete(url)
    if (again.delete(url)) sync(url, true)
    invalidate()
  })
}

export function use(url) {
  view.urls.add(url)
  sync(url)
  return store.get(url)
}

function refresh() {
  if (!view) return
  refreshedAt = Date.now()
  if (reader === false) reader = null
  for (const url of view.urls) sync(url, true)
  invalidate()
}

// ── Pictures: asked for with the session when they come near the screen ──

export const picture = (key) => (IMAGE.test(str(key)) && !broken.has(key) ? key : null)

function fetchImage(key) {
  let entry = images.get(key)
  if (entry) return entry
  entry = { url: null, waiting: new Set() }
  images.set(key, entry)
  request(at(key), { cache: 'force-cache' })
    .then(async (response) => {
      if (!response.ok) {
        await drain(response)
        throw Object.assign(new Error(`${key}: ${response.status}`), { status: response.status })
      }
      entry.url = URL.createObjectURL(await response.blob())
      for (const el of entry.waiting) el.src = entry.url
      entry.waiting.clear()
    })
    .catch((error) => {
      images.delete(key)
      // a picture the API does not have is gone; one that could not be fetched is asked for again on the next drawing
      if (error.status >= 400 && error.status < 500) broken.add(key)
      invalidate()
    })
  return entry
}

function watch(el) {
  watcher ??= new IntersectionObserver((seen) => {
    for (const one of seen) {
      if (!one.isIntersecting) continue
      watcher.unobserve(one.target)
      const entry = fetchImage(one.target.dataset.img)
      if (entry.url) one.target.src = entry.url
      else entry.waiting.add(one.target)
    }
  }, { rootMargin: '800px 0px' })
  watcher.observe(el)
}

/** An image of the API (`img/<sha256>.<ext>`), loaded when it is about to be seen. */
export function image(key, props) {
  const el = h('img', { ...props, loading: 'lazy', decoding: 'async', 'data-img': key })
  const known = images.get(key)
  if (known?.url) el.src = known.url
  else watch(el)
  return el
}

// ── What this device opened ──

export function see(id) {
  seen[id] = Date.now()
  const ids = Object.keys(seen)
  if (ids.length > 400) for (const old of ids.sort((a, b) => seen[a] - seen[b]).slice(0, 100)) delete seen[old]
  keep('localStorage', 'seen', JSON.stringify(seen))
}

export const readAt = (id) => seen[id] ?? 0

export function setText(mode) {
  app.text = mode
  keep('sessionStorage', 'text', mode)
  invalidate()
}

// ── The garden and its sources ──

export const title = () => str(app.garden.title) || str(store.get(sourcesUrl())?.data?.title)
/** The language of the translations: the Spider library's. */
export const language = () => str(store.get(sourcesUrl())?.data?.language) || str(app.garden.language)
const listing = () => arr(store.get(sourcesUrl())?.data?.sources).filter((source) => ROUTE.test(`s=${source?.id}`))
export const sourceOf = (id) => listing().find((source) => source.id === id)
const tagsOf = (item) => arr(item.tags).filter((tag) => typeof tag === 'string')
// The articles of a feed; its products and events (records) have no page here yet.
const articles = (feed) => arr(feed?.data?.items).filter((item) => item?.type === 'article' && ROUTE.test(`a=${item.id}`))
const params = () => (app.garden.params && typeof app.garden.params === 'object' ? app.garden.params : {})

export function find(id) {
  for (const source of listing()) {
    const item = articles(store.get(feedUrl(source.id))).find((one) => one.id === id)
    if (item) return { ...item, source: source.id }
  }
  return null
}

const when = (one) => (Number.isFinite(one?.at) ? one.at : null)

export function stories() {
  return arr(store.get(eventsUrl())?.data?.events).filter((event) => ROUTE.test(`e=${event?.id}`)).map((event) => ({
    event,
    parts: arr(event.articles).map((one) => ({ id: one?.id, adds: str(one?.adds), title: str(one?.title), at: when(one), source: one?.source }))
      .filter((part) => ROUTE.test(`a=${part.id}`)),
  }))
}

function news() {
  const out = []
  for (const story of stories()) {
    if (story.parts.length < 2) continue
    let anchor = null
    for (const part of story.parts) {
      part.read = readAt(part.id)
      if (part.read > (anchor?.read ?? 0)) anchor = part
    }
    const unread = story.parts.filter((part) => !part.read)
    if (anchor && unread.length && story.event.updated_at > Math.max(anchor.read, seen[story.event.id] ?? 0)) out.push({ ...story, anchor, latest: unread.at(-1) })
  }
  return out.sort((a, b) => b.event.updated_at - a.event.updated_at).slice(0, 5)
}

// ── Pieces ──

export function memo(key, mark, make) {
  const had = view.nodes.get(key)
  const node = had?.mark === mark ? had : { mark, el: make() }
  view.next.set(key, node)
  return node.el
}

export function bar(up, label, ...tools) {
  return h('nav', { class: away ? 'bar away' : 'bar' },
    h('button', { class: 'tool', type: 'button', 'aria-label': t('back'), onclick: () => back(up) }, icon('back')),
    label && inside(up, { class: 'bar-up' }, label),
    h('span', { class: 'gap' }),
    tools)
}

export function skeleton() {
  return h('div', { class: 'wait', 'aria-hidden': 'true' }, [70, 100, 85, 40].map((width) => h('span', { style: `width:${width}%` })))
}

export function failure() {
  return h('div', { class: 'empty' }, h('p', null, t('failed')), h('button', { class: 'btn', type: 'button', onclick: refresh }, t('retry')))
}

export function lost(key) {
  return h('div', { class: 'empty' }, h('p', null, t(key)), inside('', { class: 'btn' }, title()))
}

export function thread(event, adds) {
  return inside(`e=${event.id}`, { class: 'thread', 'data-k': `e/${event.id}` },
    h('span', { class: 'tag' }, t('story')), h('b', { dir: 'auto' }, str(event.title)), adds && h('span', { class: 'adds', dir: 'auto' }, adds))
}

function row(item, scope, sourceId) {
  const read = readAt(item.id) > 0
  const at = item.published_at ?? item.fetched_at
  const meta = [sourceId && sourceOf(sourceId)?.title, at && ago(at), ...tagsOf(item)].filter(Boolean).join(' · ')
  const key = `${scope}/${item.id}`
  const thumb = picture(item.image)
  return memo(key, JSON.stringify([item.title, item.summary, thumb, meta, read]), () =>
    h('article', { class: read ? 'row read' : 'row', 'data-k': key },
      h('div', { class: 'row-text' },
        h('h3', { dir: 'auto' }, inside(`a=${item.id}`, { class: 'row-link' }, str(item.title))),
        str(item.summary) && h('p', { class: 'row-sum', dir: 'auto' }, item.summary),
        h('p', { class: 'meta' }, meta)),
      thumb && image(thumb, { class: 'thumb', alt: '', width: 96, height: 72 })))
}

function notes(source, feed, onHome) {
  const state = str(source.state)
  const status = feed?.data?.status
  const checked = status?.checked_at ?? source.checked_at
  const line = (tone, text) => h('p', { class: 'note' }, h('span', { class: `dot ${tone ?? ''}` }),
    onHome ? inside(`s=${source.id}`, { class: 'note-text' }, h('b', null, str(source.title)), text) : h('span', { class: 'note-text' }, text))
  const out = []
  if (state && (state !== 'ok' || !onHome)) {
    let text = has(`st.${state}`) ? t(`st.${state}`) : state
    if (state === 'failed' && status?.error) text = t(has(`err.${status.error.kind}`) ? `err.${status.error.kind}` : 'err.program')
    if (!onHome) text = `${text} · ${checked ? t('lastSync', { time: ago(checked) }) : t('neverSynced')}`
    out.push(line(Object.hasOwn(TONE, state) ? TONE[state] : '', text))
  }
  if (status?.pending?.count > 0) {
    const why = `why.${status.pending.reason}`
    out.push(line('', [t('pending', { n: status.pending.count }), has(why) ? t(why) : str(status.pending.message)].filter(Boolean).join(' · ')))
  }
  if (!onHome && status?.error?.message && state !== 'paused') out.push(h('p', { class: 'meta detail' }, status.error.message))
  return out
}

// ── Home ──

function sections() {
  const placed = new Set()
  const out = []
  for (const column of arr(app.garden.columns)) {
    if (!column || typeof column !== 'object') continue
    const sources = arr(column.sources).map((id) => sourceOf(id)).filter(Boolean)
    for (const source of sources) placed.add(source.id)
    if (sources.length) out.push({ id: `c-${column.id}`, title: str(column.title), sources, folded: arr(params().collapsed).includes(column.id) })
  }
  for (const source of listing()) if (!placed.has(source.id)) out.push({ id: `s-${source.id}`, title: str(source.title), sources: [source] })
  return out
}

const timeOf = (item) => item.published_at ?? item.fetched_at ?? 0

function lines(section) {
  const { home_order: order, per_column: perColumn, hide_topics: hide } = params()
  const hidden = new Set(arr(hide))
  const per = Math.min(100, Math.max(1, Math.trunc(perColumn) || 20))
  const items = section.sources.flatMap((source) => articles(store.get(feedUrl(source.id)))
    .filter((item) => !(tagsOf(item).length && tagsOf(item).every((tag) => hidden.has(tag))))
    .map((item) => ({ ...item, source: source.id })))
    .sort((a, b) => timeOf(b) - timeOf(a))
  if (order === 'source') {
    const share = Math.max(1, Math.ceil(per / section.sources.length))
    return section.sources.flatMap((source) => {
      const own = items.filter((item) => item.source === source.id).slice(0, share)
      return own.length ? [inside(`s=${source.id}`, { class: 'group' }, str(source.title)), ...own.map((item) => row(item, section.id))] : []
    })
  }
  if (order !== 'events') return items.slice(0, per).map((item) => row(item, section.id, item.source))
  const told = stories().filter((story) => story.parts.length > 1)
  const out = []
  const used = new Set()
  for (const item of items) {
    if (used.size >= per) break
    if (used.has(item.id)) continue
    const story = told.find((one) => one.parts.some((part) => part.id === item.id))
    const group = story ? items.filter((other) => !used.has(other.id) && story.parts.some((part) => part.id === other.id)) : [item]
    for (const member of group.slice(0, per - used.size)) {
      used.add(member.id)
      out.push(row(member, section.id, member.source))
    }
    if (story) out.push(thread(story.event))
  }
  return out
}

function fold(id, folded) {
  columns.folds.set(id, folded)
  invalidate()
}

function home() {
  say({})
  const list = use(sourcesUrl())
  if (!list) return [masthead(), skeleton()]
  if (list.state === 'error') return [masthead(), failure()]
  const shown = sections()
  if (!shown.length) return [masthead(), vacant('empty.text')]
  use(eventsUrl())
  const bare = listing().every((source) => {
    const feed = store.get(feedUrl(source.id))
    return feed && feed.state !== 'error' && !articles(feed).length
  })
  const parts = shown.map((section) => {
    const folded = columns.folds.get(section.id) ?? !!section.folded
    const urls = section.sources.map((source) => feedUrl(source.id))
    if (!folded && urls.every((url) => store.has(url))) columns.wanted.add(section.id)
    const wanted = !folded && columns.wanted.has(section.id)
    const feeds = wanted ? urls.map(use) : []
    const done = wanted && feeds.every(Boolean)
    const rows = done ? lines(section) : []
    return h('section', { class: 'sec', 'data-s': section.id, 'data-done': done, 'data-folded': folded },
      h('h2', { class: 'sec-h' },
        h('button', { class: 'fold', type: 'button', 'aria-expanded': String(!folded), onclick: () => fold(section.id, !folded) }, h('span', null, section.title), icon('fold'))),
      !folded && section.sources.map((source, i) => notes(source, wanted ? feeds[i] : undefined, true)),
      !folded && (!done ? skeleton()
        : feeds.every((feed) => feed.state === 'error') ? failure()
          : rows.length ? rows
            : !bare && h('p', { class: 'meta none' }, t('none'))),
      done && rows.length > 0 && params().home_order !== 'source' && h('p', { class: 'more' }, section.sources.map((source) => inside(`s=${source.id}`, { class: 'act' }, str(source.title), icon('next')))))
  })
  const fresh = news().map(({ event, anchor, latest }) => {
    const heading = anchor.title || str(find(anchor.id)?.title)
    return [
      heading && h('article', { class: 'row read', 'data-k': `news/${anchor.id}` }, h('div', { class: 'row-text' },
        h('h3', { dir: 'auto' }, inside(`a=${anchor.id}`, { class: 'row-link' }, heading)),
        h('p', { class: 'meta' }, t('readEarlier', { time: ago(anchor.read) })))),
      thread(event, latest.adds),
    ]
  })
  return [
    masthead(),
    bare && vacant('empty.wait'),
    fresh.length > 0 && h('section', { class: 'sec' }, h('h2', { class: 'sec-h plain' }, t('followups')), fresh),
    parts,
  ]
}

function masthead() {
  const checked = Math.max(0, ...listing().map((source) => store.get(feedUrl(source.id))?.data?.status?.checked_at ?? source.checked_at ?? 0))
  const busy = [...view.urls].some((url) => flights.has(url) && store.has(url))
  const late = [...view.urls].some((url) => store.get(url)?.late)
  return [
    h('header', { class: 'mast' },
      h('h1', null, title()),
      h('p', { class: 'meta' }, [today(), busy ? t('updating') : checked ? t('synced', { time: ago(checked) }) : ''].filter(Boolean).join(' · '))),
    late && !busy && h('p', { class: 'note' }, h('span', { class: 'dot warn' }), h('span', { class: 'note-text' }, t('offline')),
      h('button', { class: 'act', type: 'button', onclick: refresh }, t('retry'))),
  ]
}

function vacant(text) {
  // where sources come from is the owner's to know
  const owner = isOwner(app.garden.user)
  return h('div', { class: 'empty' }, h('h2', null, t('empty.title')),
    owner && h('p', null, t(text)), owner && h('p', { class: 'meta' }, t('empty.where')))
}

function more() {
  if (view?.kind !== 'home') return
  for (const el of root.querySelectorAll('[data-s]:not([data-done], [data-folded])')) {
    // a place to return to further down needs the columns above it first
    if (!columns.wanted.has(el.dataset.s) && (view.y || el.getBoundingClientRect().top < window.innerHeight * 1.5)) {
      columns.wanted.add(el.dataset.s)
      invalidate()
    }
    return
  }
  view.y = 0
}

// ── Source ──

function source() {
  const list = use(sourcesUrl())
  const one = sourceOf(view.id)
  if (!one) {
    say({})
    return [bar('', title()), !list ? skeleton() : list.state === 'error' ? failure() : lost('gone.source')]
  }
  say({ title: str(one.title) })
  const feed = use(feedUrl(one.id))
  const items = articles(feed)
  return [
    bar('', title()),
    h('header', { class: 'head' }, h('h1', null, str(one.title)), outside(one.home_url, { class: 'act ext' }, host(one.home_url), icon('out'))),
    notes(one, feed, false),
    h('section', { class: 'list' }, !feed ? skeleton()
      : feed.state === 'error' ? failure()
        : items.length ? items.map((item) => row(item, 's'))
          : h('p', { class: 'meta none' }, t('none'))),
  ]
}

// ── Article and story pages live in article.js: the home needs none of it ──

function warm() {
  // A module that failed to load may stay failed under its address: the second try asks under another one.
  warming ??= import('./article.js')
    .catch(() => import(`./article.js?again=${Date.now()}`))
    .then((module) => { reader = module }, () => { reader = false; warming = null })
  return warming
}

function reading() {
  use(sourcesUrl())
  if (reader) return view.kind === 'a' ? reader.article(view) : reader.story(view)
  if (reader === false) return [bar('', title()), failure()]
  warm().finally(invalidate)
  return [bar('', title()), skeleton()]
}

const pages = { home, s: source, a: reading, e: reading }

// ── Drawing: a page is drawn again from what is loaded, and what the reader was looking at stays where it was ──

export function invalidate() {
  if (queued || !view) return
  queued = true
  queueMicrotask(() => {
    queued = false
    draw()
  })
}

function draw() {
  // Measured before the new tree is built: building it takes the pieces that stay out of the page.
  let held = null
  if (view.drawn && window.scrollY > 8) {
    for (const el of root.querySelectorAll('[data-k]')) {
      const box = el.getBoundingClientRect()
      if (box.bottom > 0) {
        held = { key: el.dataset.k, top: box.top }
        break
      }
    }
  }
  let tree
  view.next = new Map()
  view.said = false
  try {
    tree = pages[view.kind]()
  } catch (error) {
    console.error(error)
    tree = [bar('', title()), failure()]
  }
  root.replaceChildren(...[tree].flat(4).filter((node) => node != null && node !== false && node !== ''))
  view.nodes = view.next
  view.drawn = true
  const same = held && [...root.querySelectorAll('[data-k]')].find((el) => el.dataset.k === held.key)
  if (same) window.scrollBy(0, same.getBoundingClientRect().top - held.top)
  if (view.y && document.documentElement.scrollHeight - window.innerHeight >= view.y) {
    window.scrollTo(0, view.y)
    view.y = 0
  }
  // the page moved itself: the top bar slides only when the reader scrolls
  lastY = window.scrollY
  more()
}

/** The document's title: the page's, then the garden's. */
export function say({ title: heading }) {
  if (view.said) return
  view.said = true
  const name = title()
  document.title = heading && heading !== name ? `${heading} · ${name}` : name
}

// ── Reading records (Personal Site Protocol §3.6, §6.1): only the owner's, to the API's `_read` ──

/** Whether this visitor's reading is recorded, as the API says (only the owner's, and only while records are on); undefined until it has said. */
export function reporting() {
  const listed = store.get(sourcesUrl())?.data
  return listed ? listed.reading === true && isOwner(app.garden.user) : undefined
}

export function report(record) {
  const bearer = token()
  if (!bearer || !reporting()) return
  try {
    // keepalive outlives the page; the body is a Blob of application/json, never a string
    fetch(at('_read'), {
      method: 'POST',
      body: new Blob([JSON.stringify([record])], { type: 'application/json' }),
      keepalive: true,
      credentials: 'omit',
      headers: { Authorization: `Bearer ${bearer}` },
    }).catch(() => {})
  } catch { /* a record that cannot be sent is dropped */ }
}


// ── Routes ──

const parse = (route) => {
  const match = ROUTE.exec(route)
  return match && { route, kind: match[1] ?? 'home', id: match[2] }
}

function current() {
  const query = new URLSearchParams(location.search)
  for (const name of ['a', 's', 'e']) {
    const to = parse(`${name}=${query.get(name)}`)
    if (query.has(name) && to) return to
  }
  return parse('')
}

function enter(to, y) {
  clearTimeout(saving)
  view?.stop?.()
  view = { ...to, urls: new Set(), nodes: new Map(), y }
  away = false
  lastY = y
  draw()
  if (!y) window.scrollTo(0, 0)
}

function go(route, replace) {
  const to = parse(route)
  if (!to || !view || to.route === view.route) return
  const n = history.state?.n ?? 0
  if (replace) {
    history.replaceState({ n }, '', href(to.route))
  } else {
    history.replaceState({ n, y: window.scrollY }, '')
    history.pushState({ n: n + 1 }, '', href(to.route))
  }
  enter(to, 0)
}

function back(up) {
  if (history.state?.n > 0) history.back()
  else go(up, true)
}

function onClick(event) {
  const link = event.target.closest?.('a[href]')
  if (!link || event.defaultPrevented || event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
  if (link.target !== '_blank' && link.origin === location.origin && link.pathname === location.pathname) {
    event.preventDefault()
    go(link.search.slice(1))
  }
}

function onScroll() {
  clearTimeout(saving)
  saving = setTimeout(() => history.replaceState({ ...history.state, y: window.scrollY }, ''), 200)
  const y = window.scrollY
  if (Math.abs(y - lastY) >= 6) {
    away = y > lastY && y > 80
    lastY = y
    root.querySelector('.bar')?.classList.toggle('away', away)
  }
  more()
}

function baseOf(garden) {
  if (typeof garden.home === 'string' && garden.home) return new URL(garden.home.replace(/\/?$/, '/'), location.href).href
  // the Zone's gateway gives /home/* on every host to HomeStation: the App's own origin reads it without a preflight
  return `${location.origin}/home/${encodeURIComponent(str(garden.user))}/garden/${encodeURIComponent(str(garden.app))}/`
}

export default async function start({ garden, mount }) {
  app.garden = garden && typeof garden === 'object' ? garden : {}
  app.base = baseOf(app.garden)
  app.text = recall('sessionStorage', 'text') === 'o' ? 'o' : 't'
  try { seen = JSON.parse(recall('localStorage', 'seen')) } catch { /* nothing kept */ }
  if (!seen || typeof seen !== 'object') seen = {}
  root = mount
  const { lang, dir } = await setLanguage(str(app.garden.language) || navigator.language)
  document.documentElement.lang = lang
  document.documentElement.dir = dir
  history.scrollRestoration = 'manual'
  if (history.state?.n == null) history.replaceState({ n: 0 }, '')
  root.addEventListener('click', onClick)
  window.addEventListener('popstate', () => enter(current(), history.state?.y ?? 0))
  window.addEventListener('scroll', onScroll, { passive: true })
  window.addEventListener('pointerdown', warm, { once: true, passive: true })
  performance.addEventListener?.('resourcetimingbufferfull', () => performance.clearResourceTimings())
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible' && Date.now() - refreshedAt > FRESH_MS) refresh()
  })
  refreshedAt = Date.now()
  enter(current(), history.state?.y ?? 0)
}
