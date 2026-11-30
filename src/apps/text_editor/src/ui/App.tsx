import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { EditorView } from '@codemirror/view'
import { openSearchPanel, closeSearchPanel, gotoLine } from '@codemirror/search'
import { contentRefString, parentSource } from 'buckyos/content'
import { DocumentEditor } from '../editor/setup.ts'
import { languages } from '../editor/languages.ts'
import { extractOutline, type OutlineItem } from '../editor/outline/index.ts'
import { Workspace, dirty, type EditorDocument, type Group } from '../model/workspace.ts'
import { translate } from '../i18n/index.ts'
import { readTabDrag, TAB_DRAG_FORMAT, tabDragValue } from '../platform/transfer.ts'
import { ConversationEmbed, PreviewEmbed, type ConversationEmbedState, type HeaderEvent, type HeaderState, type PreviewEmbedState } from 'buckyos/app-frame'

export const controllers = new Map<string, DocumentEditor>()
export let activeView: EditorView | undefined
/** The editor's actions: the ☰ menu of a group, or the "more" menu of a phone host's title row. */
const MENU = ['new', 'open', 'save', 'saveAs', 'close', 'single', 'columns', 'rows', 'quick', 'find', 'goto', 'buffers', 'recovery', 'settings', 'files', 'reload', 'preview', 'discuss'] as const
type MenuKey = typeof MENU[number]
const LAYOUTS: Partial<Record<MenuKey, Workspace['layout']>> = { single: 'single', columns: 'columns-2', rows: 'rows-2' }
/** What the mounted App runs for each action; the title row's menu events arrive outside React. */
let menuActions: Partial<Record<MenuKey, () => void>> = {}
function tabLabel(w: Workspace, d: EditorDocument): string {
  const t = (key: string) => translate(w.locale, key)
  const duplicate = !d.preview?.of && [...w.documents.values()].some(other => other.id !== d.id && other.name === d.name && !other.preview?.of)
  return `${d.preview ? '👁 ' : d.readOnly ? '🔒 ' : ''}${d.name}${d.preview?.reason === 'explicit' ? ` — ${t(d.preview.draft ? 'previewDraftTab' : 'previewTab')}` : ''}${duplicate && d.source?.kind === 'cyfs-path' ? ` — ${parentSource(d.source)?.kind === 'cyfs-path' ? d.source.path.split('/').at(-2) : ''}` : ''}${dirty(d) ? ' ●' : ''}`
}
/**
 * The title row a phone host draws (`header.v2`) in place of the tab strip and the ☰ button: the file and its folder,
 * the actions, the sidebar as the list button, and the open files as tabs.
 */
export function mobileHeader(w: Workspace): HeaderState {
  const t = (key: string) => translate(w.locale, key)
  const doc = w.active
  const parent = doc?.source ? parentSource(doc.source) : undefined
  return {
    title: doc?.name ?? t('title'),
    subtitle: parent ? contentRefString(parent).replace(/^cyfs:\/\//, '') : null,
    list: { active: w.sidebar },
    menu: MENU.map(key => ({ id: key, label: t(key), ...(key === 'files' ? { active: w.sidebar } : key in LAYOUTS ? { active: w.layout === LAYOUTS[key] } : {}) })),
    second_row: w.group.tabs.length ? { kind: 'tabs', items: w.group.tabs.flatMap(tab => { const d = w.documents.get(tab.doc); return d ? [{ id: tab.doc, label: tabLabel(w, d), active: w.group.active === tab.doc }] : [] }) } : null,
  }
}
export function headerEvent(w: Workspace, event: HeaderEvent): void {
  if (event.kind === 'menu' && event.id && (MENU as readonly string[]).includes(event.id)) menuActions[event.id as MenuKey]?.()
  if (event.kind === 'list') { w.sidebar = !w.sidebar; w.emit() }
  if (event.kind === 'item' && event.id && w.group.tabs.some(tab => tab.doc === event.id)) { w.group.active = event.id; w.emit() }
}
function Editor({ workspace: w, doc, group, onCursor }: { workspace: Workspace; doc: EditorDocument; group: Group; onCursor: () => void }) {
  const parent = useRef<HTMLDivElement>(null)
  useEffect(() => {
    let controller = controllers.get(doc.id)
    if (!controller) { controller = new DocumentEditor(doc, w); controllers.set(doc.id, controller) }
    const view = controller.attach(parent.current!, v => { if (v.hasFocus) { activeView = v; onCursor() } })
    const focus = () => { activeView = view; w.activeGroup = group.id; onCursor(); w.emit() }
    view.contentDOM.addEventListener('focus', focus)
    view.focus()
    return () => { view.contentDOM.removeEventListener('focus', focus); controller.detach(view); if (activeView === view) activeView = undefined }
  }, [doc.id, group.id, w])
  useEffect(() => { controllers.get(doc.id)?.configure() })
  return <div className="editor" ref={parent} aria-label={doc.name} />
}
/** Content this editor does not edit as text, shown by the system Preview inside the editor area. */
function PreviewPane({ workspace: w, doc }: { workspace: Workspace; doc: EditorDocument }) {
  const frame = useRef<HTMLIFrameElement>(null)
  const [state, setState] = useState<PreviewEmbedState>({ status: 'loading' })
  const view = doc.preview!
  const t = (key: string) => translate(w.locale, key)
  const [embed] = useState(() => new PreviewEmbed({ systemOrigin: w.systemOrigin, frame: () => frame.current,
    init: { source: view.draft ? { kind: 'blob', blob: view.draft, name: doc.name } : (view.ref ?? doc.source)!, theme: w.theme, locale: w.locale },
    onState: setState,
    onOpenWith: open => { if (!w.onOpenWith?.(open)) w.notify('openWithUnavailable') },
    onExit: () => { if (view.reason === 'explicit') w.run(w.close(doc)) } }))
  useEffect(() => () => embed.dispose(), [embed])
  useEffect(() => { embed.update({ theme: w.theme, locale: w.locale }) }, [embed, w.theme, w.locale])
  const note = view.reason === 'explicit' ? (view.draft ? `${t('previewDraft')} · ${new Date(view.takenAt ?? 0).toLocaleTimeString(w.locale)}` : t('previewSaved')) : t(`preview-${view.reason}`)
  return <div className="preview-pane" data-status={state.status} data-error={state.error?.kind}>
    <p className="preview-note" role="note">{note}</p>
    <iframe ref={frame} src={embed.url} title={`${t('preview')}: ${doc.name}`} allow="fullscreen" />
  </div>
}
/**
 * "Discuss with Agent" (Q9): the system conversation with the user's Agent, embedded beside the editor
 * (`buckyos.conversation-embed`). The conversation is the one this App started; asking about a document sends a
 * message that names it, in the user's name.
 */
function AgentPanel({ workspace: w, ask, onClose }: { workspace: Workspace; ask: { serial: number; doc?: EditorDocument }; onClose: () => void }) {
  const frame = useRef<HTMLIFrameElement>(null)
  const [state, setState] = useState<ConversationEmbedState>({ status: 'loading' })
  const t = (key: string) => translate(w.locale, key)
  const [embed] = useState(() => new ConversationEmbed({ systemOrigin: w.systemOrigin, frame: () => frame.current,
    init: { target: { kind: 'agent' }, theme: w.theme === 'dark' ? 'dark' : 'light', locale: w.locale, placeholder: t('discussPlaceholder') },
    onState: setState }))
  useEffect(() => () => embed.dispose(), [embed])
  useEffect(() => { embed.update({ theme: w.theme === 'dark' ? 'dark' : 'light', locale: w.locale }) }, [embed, w.theme, w.locale])
  const asked = useRef(0)
  useEffect(() => {
    const doc = ask.doc
    if (!doc || asked.current === ask.serial) return
    asked.current = ask.serial
    embed.send({ text: translate(w.locale, 'discussIntro').replace('{{name}}', doc.name), ...(doc.source ? { attachments: [doc.source] } : {}) })
  }, [embed, ask, w.locale])
  return <aside className="agent-panel" aria-label={t('discussTitle')} data-status={state.status} data-session={state.sessionId}>
    <header><h2>{t('discussTitle')}</h2><button onClick={onClose} aria-label={t('discussClose')} title={t('discussClose')}>×</button></header>
    <iframe ref={frame} src={embed.url} title={t('discussTitle')} />
  </aside>
}
/** `onScroller`: the scroller of the active group (the editor's, or the welcome page's) whenever it changes. */
export function App({ workspace: w, onScroller }: { workspace: Workspace; onScroller?: (element: Element | undefined) => void }) {
  useSyncExternalStore(w.subscribe, w.getSnapshot)
  const [menu, setMenu] = useState(false)
  const [cursor, setCursor] = useState(0)
  const [outline, setOutline] = useState<OutlineItem[]>([])
  const [agent, setAgent] = useState<{ serial: number; doc?: EditorDocument } | null>(null)
  const discuss = (doc?: EditorDocument) => {
    if (!w.systemOrigin) { w.notify('discussUnavailable'); return }
    setAgent(previous => ({ serial: (previous?.serial ?? 0) + 1, doc: doc && !doc.preview?.draft ? doc : undefined }))
  }
  const t = (key: string) => translate(w.locale, key)
  const doc = w.active
  const refreshCursor = () => setCursor(v => v + 1)
  useEffect(() => {
    document.documentElement.dataset.theme = w.theme
    document.documentElement.lang = w.locale
    document.documentElement.dir = w.locale === 'ar' ? 'rtl' : 'ltr'
    for (const [id] of controllers) if (!w.documents.has(id)) controllers.delete(id)
    const timer = setTimeout(() => setOutline(doc && !doc.largeFile && controllers.has(doc.id) ? extractOutline(controllers.get(doc.id)!.state) : []), 250)
    return () => clearTimeout(timer)
  }, [w.revision, cursor, doc?.id, w.theme, w.locale])
  const openLocation = () => w.chooseOpen()
  const saveAs = () => w.chooseSaveLocation()
  const actions: Record<MenuKey, () => void> = {
    new: () => w.newDocument(), open: openLocation, save: () => w.run(w.save()), saveAs, close: () => doc && w.run(w.close(doc)),
    single: () => w.split('single'), columns: () => w.split('columns-2'), rows: () => w.split('rows-2'), quick: () => { w.panel = 'quick'; w.emit() },
    find: () => activeView && openSearchPanel(activeView), goto: () => activeView && gotoLine(activeView),
    buffers: () => { w.panel = 'buffers'; w.run(w.refreshRecords()) }, recovery: () => { w.panel = 'recovery'; w.run(w.refreshRecords()) }, settings: () => { w.panel = 'settings'; w.emit() },
    files: () => { w.sidebar = !w.sidebar; w.emit() }, reload: () => doc && w.run(w.reload(doc)), preview: () => w.previewOf(doc), discuss: () => discuss(doc),
  }
  useEffect(() => { menuActions = actions })
  const groups = useRef<HTMLElement>(null)
  const scroller = useRef<Element | undefined | null>(null)
  useEffect(() => {
    const element = groups.current?.querySelector('.active-group .cm-scroller, .active-group .welcome') ?? undefined
    if (element !== scroller.current) { scroller.current = element; onScroller?.(element) }
  })
  useEffect(() => {
    const listener = (event: KeyboardEvent) => {
      if (w.choice && event.key !== 'Escape') return
      if ((event.target as HTMLElement)?.closest('dialog,input,select') && !(event.target as HTMLElement)?.closest('.cm-editor')) return
      const mod = /Mac/.test(navigator.platform) ? event.metaKey : event.ctrlKey
      const alt = event.altKey && (!/Mac/.test(navigator.platform) || event.ctrlKey)
      const key = event.key.toLowerCase()
      let run: (() => void) | undefined
      if (mod && key === 's') run = event.shiftKey ? saveAs : () => w.run(w.save())
      if (mod && key === 'p') run = () => { w.panel = 'quick'; w.emit() }
      if (mod && key === 'b') run = () => { w.sidebar = !w.sidebar; w.emit() }
      if (mod && key === '\\') run = () => w.split('columns-2')
      if (mod && ['=', '+', '-', '0'].includes(key)) run = () => w.run(w.updateSettings({ ...w.settings, fontSize: key === '0' ? 14 : Math.max(8, Math.min(40, w.settings.fontSize + (key === '-' ? -1 : 1))) }))
      if (alt && key === 'n') run = () => { w.newDocument() }
      if (alt && key === 'w' && w.active) run = () => w.run(w.close(w.active!))
      if (alt && event.shiftKey && ['Digit1', 'Digit2', 'Digit8'].includes(event.code)) run = () => w.split(event.code === 'Digit1' ? 'single' : event.code === 'Digit2' ? 'columns-2' : 'rows-2')
      else if (alt && /^[1-9]$/.test(key)) run = () => { w.group.active = w.group.tabs[Number(key) - 1]?.doc ?? w.group.active; w.emit() }
      if (alt && ['[', ']'].includes(key)) run = () => { const i = w.group.tabs.findIndex(t => t.doc === w.group.active); w.group.active = w.group.tabs[(i + (key === '[' ? -1 : 1) + w.group.tabs.length) % w.group.tabs.length]?.doc; w.emit() }
      if (event.key === 'Escape') run = () => { if (w.choice) w.choice.resolve('cancel'); else if (w.panel) { w.panel = undefined; w.emit() }; setMenu(false) }
      if (run) { event.preventDefault(); run() }
    }
    window.addEventListener('keydown', listener)
    return () => window.removeEventListener('keydown', listener)
  })
  useEffect(() => {
    if (!w.choice && !w.panel) return
    const previous = document.activeElement as HTMLElement | null
    const container = document.querySelector<HTMLElement>(w.choice ? '[role="alertdialog"]' : '[role="dialog"]')
    const focusable = () => [...(container?.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled),select:not(:disabled),[tabindex="0"]') ?? [])]
    focusable()[0]?.focus()
    const trap = (event: KeyboardEvent) => {
      if (event.key !== 'Tab') return
      const nodes = focusable(); if (!nodes.length) return
      const at = nodes.indexOf(document.activeElement as HTMLElement)
      if (at < 0 || !event.shiftKey && at === nodes.length - 1 || event.shiftKey && at === 0) {
        event.preventDefault(); (event.shiftKey ? nodes.at(-1) : nodes[0])?.focus()
      }
    }
    document.addEventListener('keydown', trap, true)
    return () => { document.removeEventListener('keydown', trap, true); previous?.focus() }
  }, [w.choice, w.panel])
  const state = activeView?.state
  const position = state?.selection.main.head ?? 0
  const line = state?.doc.lineAt(position)
  const currentHeading = outline.filter(h => h.from <= position).at(-1)
  const moveDivider = (event: React.PointerEvent, kind: 'width' | 'ratio') => {
    const element = event.currentTarget as HTMLElement; element.setPointerCapture(event.pointerId)
    const rect = element.parentElement!.getBoundingClientRect()
    const move = (e: PointerEvent) => { if (kind === 'width') w.sidebarWidth = Math.max(150, Math.min(450, w.locale === 'ar' ? rect.right - e.clientX : e.clientX - rect.left)); else w.outlineRatio = Math.max(15, Math.min(85, (e.clientY - rect.top) / rect.height * 100)); w.emit() }
    element.addEventListener('pointermove', move)
    element.addEventListener('pointerup', () => element.removeEventListener('pointermove', move), { once: true })
  }
  return <main className={w.mobile ? 'workspace mobile' : 'workspace'}>
    {w.sessionLost && !w.sessionLostMuted && <div role="alert" className="session-banner"><span>{t('sessionLost')}</span><button className="primary" onClick={() => { if (w.onLogin) w.run(w.onLogin()) }}>{t('login')}</button><button onClick={() => { w.sessionLostMuted = true; w.emit() }}>{t('later')}</button></div>}
    <div className="body">
      {w.sidebar && <aside className="sidebar" style={{ width: w.sidebarWidth }}>
        <details open className="file-section" style={{ flexBasis: `${w.outlineRatio}%` }}><summary>{t('files')} <button onClick={openLocation} aria-label={t('open')}>＋</button></summary>
          <nav role="listbox" aria-label={t('files')}>{w.items.map(item => { const open = [...w.documents.values()].find(d => d.source && contentRefString(d.source) === contentRefString(item.source)); return <button key={contentRefString(item.source)} role="option" aria-selected={doc === open} onClick={() => w.run(w.open({ requestId: crypto.randomUUID(), source: item.source, session: w.session }, true))} onDoubleClick={() => w.run(w.open({ requestId: crypto.randomUUID(), source: item.source, session: w.session }))} title={contentRefString(item.source)}>{open && dirty(open) ? '● ' : ''}{item.title}</button> })}</nav>
        </details>
        <div role="separator" aria-orientation="horizontal" tabIndex={0} className="divider horizontal" onPointerDown={e => moveDivider(e, 'ratio')} onKeyDown={e => { if (e.key.startsWith('Arrow')) { w.outlineRatio = Math.max(15, Math.min(85, w.outlineRatio + (e.key === 'ArrowUp' ? -5 : 5))); w.emit() } }} />
        <details open className="outline-section"><summary>{t('outline')}</summary><nav aria-label={t('outline')}>{outline.length ? outline.map(h => <button key={h.from} aria-current={h === currentHeading ? 'location' : undefined} style={{ paddingInlineStart: 12 + (h.level - 1) * 13 }} onClick={() => { const view = activeView; if (view) { view.dispatch({ selection: { anchor: h.from }, effects: EditorView.scrollIntoView(h.from, { y: 'center' }) }); view.focus() } }}>{h.title}</button>) : <p className="muted">{t('noOutline')}</p>}</nav></details>
      </aside>}
      {w.sidebar && <div role="separator" aria-orientation="vertical" tabIndex={0} className="divider vertical" onPointerDown={e => moveDivider(e, 'width')} onKeyDown={e => { if (e.key.startsWith('Arrow')) { w.sidebarWidth = Math.max(150, Math.min(450, w.sidebarWidth + ((e.key === 'ArrowLeft') !== (w.locale === 'ar') ? -10 : 10))); w.emit() } }} />}
      <section ref={groups} className={`groups ${w.layout}`}>
        {w.groups.map(group => <section key={group.id} className={`group ${group.id === w.activeGroup ? 'active-group' : ''}`} onFocusCapture={() => { if (w.activeGroup !== group.id) { w.activeGroup = group.id; w.emit() } }}>
          {!w.mobile && <div className="tabbar"><div className="tabs" role="tablist" aria-label={t('files')} onDragOver={e => { if (e.dataTransfer.types.includes(TAB_DRAG_FORMAT)) e.preventDefault() }} onDrop={e => { const tab = readTabDrag(e.dataTransfer.getData(TAB_DRAG_FORMAT)); if (!tab) return; e.preventDefault(); w.moveTab(tab.doc, tab.group, group.id) }}>
            {group.tabs.map(tab => { const d = w.documents.get(tab.doc)!; return <div className={`tab ${tab.transient ? 'transient' : ''}`} key={tab.doc} draggable onDragStart={e => { e.dataTransfer.setData(TAB_DRAG_FORMAT, tabDragValue(tab.doc, group.id)); e.dataTransfer.effectAllowed = 'move' }} onDrop={e => { const drag = readTabDrag(e.dataTransfer.getData(TAB_DRAG_FORMAT)); if (!drag) return; e.stopPropagation(); e.preventDefault(); w.moveTab(drag.doc, drag.group, group.id, tab.doc) }}>
              <button role="tab" aria-selected={group.active === tab.doc} title={d.source ? contentRefString(d.source) : d.name} onClick={() => { w.activeGroup = group.id; group.active = tab.doc; w.emit() }} onDoubleClick={() => { tab.transient = false; w.emit() }} onAuxClick={e => { if (e.button === 1) w.run(w.close(d, group)) }}>{tabLabel(w, d)}</button><button className="close-tab" aria-label={`${t('close')} ${d.name}`} onClick={() => w.run(w.close(d, group))}>×</button>
            </div> })}
          </div><button aria-label={t('new')} title={t('new')} onClick={() => { w.activeGroup = group.id; w.newDocument() }}>＋</button><button aria-label={t('menu')} title={t('menu')} onClick={() => { w.activeGroup = group.id; setMenu(!menu) }}>☰</button></div>}
          {group.active && w.documents.get(group.active)?.preview ? <PreviewPane key={`${group.active}:${w.documents.get(group.active)!.preview!.serial}`} workspace={w} doc={w.documents.get(group.active)!} /> : group.active && w.documents.has(group.active) ? <Editor workspace={w} doc={w.documents.get(group.active)!} group={group} onCursor={refreshCursor} /> : <div className="welcome"><div className="wordmark">Aa<span>_</span></div><h1>{t('title')}</h1><p className="muted">{t('empty')}</p><div className="welcome-actions"><button onClick={() => w.newDocument()}>{t('new')} <kbd>Alt N</kbd></button><button onClick={openLocation}>{t('open')} <kbd>↗</kbd></button><button onClick={() => { w.panel = 'buffers'; w.run(w.refreshRecords()) }}>{t('buffers')} <span>{w.abandoned.length}</span></button><button onClick={() => { w.panel = 'recovery'; w.run(w.refreshRecords()) }}>{t('recovery')}</button></div>{w.recent.length > 0 && <><h2>{t('recent')}</h2>{w.recent.map(source => <button className="recent" key={contentRefString(source)} onClick={() => w.run(w.open({ requestId: crypto.randomUUID(), source }))}>{contentRefString(source)}</button>)}</>}</div>}
        </section>)}
      </section>
      {agent && <AgentPanel workspace={w} ask={agent} onClose={() => setAgent(null)} />}
    </div>
    {menu && !w.mobile && <div className="menu" role="menu">{MENU.map(key => <button role="menuitem" key={key} onClick={() => { actions[key](); setMenu(false) }}>{t(key)}</button>)}</div>}
    <footer><button aria-label={t('files')} onClick={() => { w.sidebar = !w.sidebar; w.emit() }}>▤</button><span>{t('line')} {line?.number ?? 1}, {t('column')} {position - (line?.from ?? 0) + 1}{state && !state.selection.main.empty ? ` · ${state.selection.main.to - state.selection.main.from} ${t('selected')}` : ''}</span>
      {doc && !doc.preview && <><select aria-label={t('encoding')} value={doc.encoding} onChange={e => { const encoding = e.target.value; if (['utf-8', 'utf-16le', 'utf-16be'].includes(encoding)) w.convertEncoding(doc, encoding); else w.run(w.reload(doc, encoding)) }}>{['utf-8', 'utf-16le', 'utf-16be', 'gb18030', 'big5', 'shift_jis', 'euc-kr', 'windows-1252'].map(c => <option key={c}>{c}</option>)}</select>
      <select aria-label={t('eol')} disabled={doc.readOnly || doc.mutating} value={doc.eol} onChange={e => { doc.eol = e.target.value as '\n'; w.changed(doc) }}><option value={'\n'}>LF</option><option value={'\r\n'}>CRLF</option><option value={'\r'}>CR</option></select>
      <select aria-label={t('language')} value={doc.language ?? ''} onChange={e => { doc.language = e.target.value || undefined; w.emit() }}><option value="">{t('auto')}</option><option value="plain">{t('plain')}</option>{languages.map(l => <option key={l.name}>{l.name}</option>)}</select>
      {doc.readOnly && doc.writable && <button onClick={() => w.convertEncoding(doc, 'utf-8')}>{t('utf8')}</button>}<span>{w.settings.insertSpaces ? '␠' : '⇥'}: {w.settings.tabSize}</span>{doc.largeFile && <span>{t('large')}</span>}{doc.mixedEol && <span title={t('mixed')}>⚠ {t('mixed')}</span>}
      <button className="disk-state" onClick={() => doc.readOnly ? saveAs() : w.run(w.save(doc))}>{t(doc.disk !== 'in-sync' ? doc.disk : doc.readOnly ? 'readonly' : dirty(doc) ? doc.syncedVersion === doc.version ? 'synced' : 'unsynced' : 'in-sync')}</button></>}
    </footer>
    {w.message && <div role="status" aria-live="polite" className="notice"><span>{t(w.message)}{w.failure && <small>{[w.failure.path, `${t('stage')}: ${t(`stage-${w.failure.stage}`)}`, t(`category-${w.failure.category}`), w.failure.draft && t(`draft-${w.failure.draft}`)].filter(Boolean).join(' · ')}</small>}</span>{w.retry && <button onClick={() => { const retry = w.retry!; w.notify(''); w.run(retry()) }}>{t('retry')}</button>}<button aria-label={t('cancel')} onClick={() => w.notify('')}>×</button></div>}
    {w.panel && <Panel workspace={w} />}
    {w.choice && <div className="overlay"><div role="alertdialog" aria-modal="true" aria-label={t(w.choice.title)} className="dialog"><h2>{t(w.choice.title)}</h2><div className="choices">{w.choice.options.map(option => <button key={option} autoFocus={option === w.choice!.options[0]} onClick={() => w.choice?.resolve(option)}>{t(option)}</button>)}</div></div></div>}
  </main>
}
function Panel({ workspace: w }: { workspace: Workspace }) {
  const t = (key: string) => translate(w.locale, key)
  const [query, setQuery] = useState('')
  const close = () => { w.panel = undefined; w.emit() }
  const fuzzy = (value: string) => { let i = 0; const q = query.toLowerCase(); for (const c of value.toLowerCase()) if (c === q[i]) i++; return i === q.length }
  return <div className="overlay" onMouseDown={e => { if (e.target === e.currentTarget) close() }}><section className="dialog panel" role="dialog" aria-modal="true" aria-label={t(w.panel!)}><header><h2>{t(w.panel!)}</h2><button onClick={close} aria-label={t('cancel')}>×</button></header>
    {w.panel === 'quick' && <><input autoFocus placeholder={t('quick')} value={query} onChange={e => setQuery(e.target.value)} />{w.items.filter(i => fuzzy(i.title)).map(i => <button className="record" key={contentRefString(i.source)} onClick={() => { w.run(w.open({ requestId: crypto.randomUUID(), source: i.source, session: w.session })); close() }}>{i.title}</button>)}</>}
    {w.panel === 'settings' && <><div className="settings-grid">{(['fontSize', 'tabSize'] as const).map(key => <label key={key}>{t(key)}<input type="number" min={key === 'fontSize' ? 8 : 1} max={key === 'fontSize' ? 40 : 8} value={w.settings[key]} onChange={e => w.run(w.updateSettings({ ...w.settings, [key]: Math.max(key === 'fontSize' ? 8 : 1, Math.min(key === 'fontSize' ? 40 : 8, Number(e.target.value))) }))} /></label>)}<label>{t('wordWrap')}<select value={w.settings.wordWrap} onChange={e => w.run(w.updateSettings({ ...w.settings, wordWrap: e.target.value as 'auto' }))}>{['auto', 'on', 'off'].map(v => <option key={v} value={v}>{t(v)}</option>)}</select></label>{(['insertSpaces', 'lineNumbers', 'renderWhitespace', 'autoReloadClean', 'restoreSession', 'closeKeepsChanges', 'trimTrailingWhitespaceOnSave', 'ensureFinalNewline'] as const).map(key => <label key={key}><input type="checkbox" checked={w.settings[key]} onChange={e => w.run(w.updateSettings({ ...w.settings, [key]: e.target.checked }))} />{t(key === 'renderWhitespace' ? 'whitespace' : key)}</label>)}{(['discarded', 'takenOver'] as const).map(key => <label key={key}>{t(`${key}Days`)}<input type="number" min="0" value={w.settings.recoveryRetentionDays[key]} onChange={e => w.run(w.updateSettings({ ...w.settings, recoveryRetentionDays: { ...w.settings.recoveryRetentionDays, [key]: Math.max(0, Number(e.target.value)) } }))} /></label>)}</div></>}
    {w.panel === 'buffers' && <>{!w.abandoned.length && <p>{t('emptyBuffers')}</p>}{w.abandoned.map(b => <div className="record" key={b.key}><strong>{b.header.displayName}</strong><small>{b.header.source ? contentRefString(b.header.source) : ''}<br />{b.header.origin.device} · {new Date(b.header.updatedAt).toLocaleString(w.locale)}</small><div><button disabled={b.active} title={b.active ? t('buffer-in-use') : undefined} onClick={() => w.run(w.restoreBuffer(b))}>{t('restore')}</button><button onClick={() => { if (b.header.source) w.run(w.open({ requestId: crypto.randomUUID(), source: b.header.source }, false, false)); close() }}>{t('disk')}</button><button disabled={b.active} onClick={() => w.run(w.discardBuffer(b))}>{t('deleteBuffer')}</button></div></div>)}</>}
    {w.panel === 'recovery' && <><p className="muted">{(w.recoveries.reduce((n, r) => n + r.size, 0) / 1024).toFixed(1)} KiB</p><button onClick={() => w.run((async () => { if (await w.ask('confirmDelete', ['clear', 'cancel']) === 'clear') { for (const r of w.recoveries) await w.recovery.remove(r); await w.refreshRecords() } })())}>{t('clear')}</button>{!w.recoveries.length && <p>{t('emptyRecovery')}</p>}{w.recoveries.map(r => <div className="record" key={r.id}><strong>{r.entry.displayName}</strong><small>{r.entry.source ? contentRefString(r.entry.source) : ''}<br />{t(r.entry.reason)} · {new Date(r.entry.createdAt).toLocaleString(w.locale)}</small><div><button onClick={() => w.run(w.openRecovery(r))}>{t('open')}</button><button onClick={() => w.run(w.openRecovery(r, true))}>{t('restore')}</button><button onClick={() => w.run((async () => { await w.openRecovery(r); w.chooseSaveLocation() })())}>{t('saveAs')}</button><button onClick={() => w.run((async () => { if (await w.ask('confirmDelete', ['remove', 'cancel']) === 'remove') { await w.recovery.remove(r); await w.refreshRecords() } })())}>{t('remove')}</button></div></div>)}</>}
  </section></div>
}
export function handleBack(w: Workspace): boolean {
  if (activeView && closeSearchPanel(activeView)) return true
  if (w.panel) { w.panel = undefined; w.emit(); return true }
  // The sidebar is a drawer over the editor on a phone, and in a narrow window.
  if (w.sidebar && (w.mobile || matchMedia('(max-width: 719px)').matches)) { w.sidebar = false; w.emit(); return true }
  return false
}
