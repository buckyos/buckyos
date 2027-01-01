/* Floating parts of the rich text editor (流式页交互改进 §3): the `/` command menu at the caret, the format
 * bubble over a text selection, and the Markdown source editor of the "notepad" input mode (§4). Nothing of
 * this sits permanently over the text: the page reads like a document until the user asks for a tool. */

import { useEffect, useImperativeHandle, useLayoutEffect, useRef, useState, type ReactNode, type Ref, type RefObject } from 'react'
import type { LucideIcon } from 'lucide-react'
import type { Selection } from 'prosemirror-state'
import type { EditorView } from 'prosemirror-view'
import type { ToolbarItem } from '../ui/blocks/registry'
import { InlineTools } from '../ui/canvas/tools'
import { useOverlayMounted } from '../ui/shell/popover'
import { useAiwsText } from '../useAiwsText'
import type { RichTextCollab } from './collab'
import { applyEdit, buildSource, changedRange, offsetAt, rebase, selectionFrom, sourceText, type MdCodec } from './markdownSource'
import { moveOffset } from './merge'
import type { SlashKey, SlashState } from './slash'

// ---- position helpers: the floating parts are drawn in the application root (absolute), so a canvas Block or a
// scrolling page never clips them; they are placed again when anything scrolls.

/** Re-render on any scroll or resize (the caret moved on screen). */
function useFollowScroll() {
  const [, setTick] = useState(0)
  useEffect(() => {
    const bump = () => setTick((tick) => tick + 1)
    window.addEventListener('scroll', bump, true)
    window.addEventListener('resize', bump)
    return () => { window.removeEventListener('scroll', bump, true); window.removeEventListener('resize', bump) }
  }, [])
}

function caretBox(view: EditorView, pos: number, container: HTMLElement): { left: number; top: number; bottom: number } | null {
  try {
    const at = view.coordsAtPos(pos)
    const box = container.getBoundingClientRect()
    return { left: at.left - box.left, top: at.top - box.top, bottom: at.bottom - box.top }
  } catch {
    return null
  }
}

// ---- `/` menu

export interface SlashItem {
  id: string
  label: string
  icon: LucideIcon
  /** Words the query matches besides the label (pinyin initials, English, Markdown syntax). */
  keywords: string
  group: string
  hint?: string
  /** It does not apply where the caret is: shown, not chosen. */
  disabled?: boolean
  run: () => void
}

function matches(item: SlashItem, query: string): boolean {
  const q = query.trim().toLowerCase()
  if (!q) return true
  return `${item.label} ${item.keywords}`.toLowerCase().split(/\s+/).some((word) => word.startsWith(q)) || item.label.toLowerCase().includes(q)
}

export function SlashMenu({ view, state, items, container, bindKeys }: {
  view: EditorView
  state: SlashState
  items: SlashItem[]
  container: HTMLElement
  /** Hands the menu's key handler to the editor plugin (↑ ↓ Enter while the caret stays in the text). */
  bindKeys: (handler: ((key: SlashKey) => boolean) | null) => void
}) {
  const { t } = useAiwsText()
  const shown = items.filter((item) => matches(item, state.query))
  const usable = shown.map((item, i) => (item.disabled ? -1 : i)).filter((i) => i >= 0)
  /** Which of the usable ones. */
  const [active, setActive] = useState(0)
  const [query, setQuery] = useState(state.query)
  if (query !== state.query) { setQuery(state.query); setActive(0) }
  const index = usable[Math.min(active, usable.length - 1)] ?? -1
  const listRef = useRef<HTMLDivElement>(null)
  useFollowScroll()
  useOverlayMounted()
  useEffect(() => {
    bindKeys((key) => {
      const count = usable.length
      if (key === 'down') { setActive((value) => (count ? (Math.min(value, count - 1) + 1) % count : 0)); return true }
      if (key === 'up') { setActive((value) => (count ? (Math.min(value, count - 1) - 1 + count) % count : 0)); return true }
      if (key === 'enter') {
        // a command that cannot run here leaves what was typed, Enter does not break the line either
        if (!shown[index]) return shown.length > 0
        shown[index].run()
        return true
      }
      return false
    })
    return () => bindKeys(null)
  })
  useLayoutEffect(() => {
    listRef.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' })
  }, [index])
  const box = caretBox(view, state.from, container)
  if (!box) return null
  let group = ''
  const rows: ReactNode[] = []
  shown.forEach((item, i) => {
    if (item.group !== group) {
      group = item.group
      rows.push(<div key={`g-${group}`} className="aiws-slash-group">{group}</div>)
    }
    rows.push(
      <button key={item.id} type="button" role="option" aria-selected={i === index} aria-disabled={item.disabled || undefined} className="aiws-slash-item" data-testid={`aiws-slash-${item.id}`}
        title={item.disabled ? t('aiworkspace.richtext.format.notHere') : undefined}
        onMouseDown={(event) => event.preventDefault()} onMouseEnter={() => { if (!item.disabled) setActive(usable.indexOf(i)) }} onClick={() => { if (!item.disabled) item.run() }}>
        <span className="aiws-slash-icon"><item.icon size={16} aria-hidden="true" /></span>
        <span className="aiws-slash-label">{item.label}</span>
        {item.hint && <span className="aiws-slash-hint">{item.hint}</span>}
      </button>,
    )
  })
  // near the bottom of the window the menu opens above the line
  const above = box.bottom + 330 > container.clientHeight && box.top > 330
  const left = Math.max(4, Math.min(box.left - 4, container.clientWidth - 264))
  return (
    <div ref={listRef} className="aiws-slash" role="listbox" aria-label={t('aiworkspace.richtext.slash.menu')} data-testid="aiws-slash-menu" style={above ? { left, bottom: container.clientHeight - box.top + 4 } : { left, top: box.bottom + 4 }}
      onPointerDown={(event) => event.stopPropagation()}>
      {rows.length > 0 ? rows : <div className="aiws-slash-empty">{t('aiworkspace.richtext.slash.empty')}</div>}
    </div>
  )
}

// ---- a panel at the caret (a link, a picture), opened from the `/` menu or by its key

export function CaretPanel({ view, container, onClose, onLeave, children }: { view: EditorView; container: HTMLElement; /** Closed by the user: back to the text. */ onClose: () => void; onLeave: () => void; children: ReactNode }) {
  const { t } = useAiwsText()
  useFollowScroll()
  useOverlayMounted()
  // a press elsewhere closes it; the focus goes where that press puts it
  const [panel, setPanel] = useState<HTMLElement | null>(null)
  useEffect(() => {
    if (!panel) return
    const onDown = (event: PointerEvent) => { if (!panel.contains(event.target as Node)) onLeave() }
    window.addEventListener('pointerdown', onDown, true)
    return () => window.removeEventListener('pointerdown', onDown, true)
  }, [panel, onLeave])
  const box = caretBox(view, view.state.selection.head, container)
  if (!box) return null
  const above = box.bottom + 330 > container.clientHeight && box.top > 330
  const left = Math.max(4, Math.min(box.left - 4, container.clientWidth - 344))
  return (
    <div ref={setPanel} className="aiws-link-float" style={above ? { left, bottom: container.clientHeight - box.top + 4 } : { left, top: box.bottom + 4 }}
      onPointerDown={(event) => event.stopPropagation()} onKeyDown={(event) => { if (event.key === 'Escape') { event.stopPropagation(); onClose() } }}>
      {children}
      <button type="button" className="aiws-link" onClick={onClose}>{t('aiworkspace.common.cancel')}</button>
    </div>
  )
}

// ---- format bubble over a selection

/** The toolbars the bubble keeps clear of: a canvas's near toolbar (over the Block), the tools of a document's page. */
const TOOLBARS = '.aiws-near[role="toolbar"], .aiws-doc-tools'

/** Stays while one of its menus or fields has the focus (`onFocusMoved`: look again where it is). When a menu closes — an
 * item picked, Esc — the focus is back in the text, on the same selection. Over the selection; below it where a toolbar
 * stands there (the first line of a Block on a canvas) or the window ends. */
export function FormatBubble({ ref, view, items, container, version, onFocusMoved }: { ref: RefObject<HTMLDivElement | null>; view: EditorView; items: ToolbarItem[]; container: HTMLElement; version: string; onFocusMoved: () => void }) {
  const { t } = useAiwsText()
  const [size, setSize] = useState({ w: 0, h: 0 })
  const moved = useRef(onFocusMoved)
  useEffect(() => { moved.current = onFocusMoved })
  const shown = caretBox(view, view.state.selection.from, container) !== null
  useEffect(() => {
    const bubble = ref.current
    if (!bubble) return
    const look = () => moved.current()
    const watch = new MutationObserver((records) => {
      const closed = records.some((record) => record.oldValue === 'true' && (record.target as Element).getAttribute('aria-expanded') !== 'true')
      const at = document.activeElement
      if (closed && !view.isDestroyed && (at === document.body || bubble.contains(at)) && !bubble.querySelector('[aria-expanded="true"]')) view.focus()
      look()
    })
    watch.observe(bubble, { subtree: true, attributes: true, attributeFilter: ['aria-expanded'], attributeOldValue: true })
    document.addEventListener('focusin', look)
    document.addEventListener('pointerup', look)
    return () => { watch.disconnect(); document.removeEventListener('focusin', look); document.removeEventListener('pointerup', look) }
  }, [ref, view, shown])
  useFollowScroll()
  useLayoutEffect(() => {
    const el = ref.current
    if (el) setSize((now) => (now.w === el.offsetWidth && now.h === el.offsetHeight ? now : { w: el.offsetWidth, h: el.offsetHeight }))
  }, [ref, version, items.length])
  const { from, to } = view.state.selection
  const start = caretBox(view, from, container)
  const end = caretBox(view, to, container)
  if (!start || !end || items.length === 0) return null
  const top = Math.min(start.top, end.top) - 44
  const center = start.top === end.top ? (start.left + end.left) / 2 : start.left + 80
  const left = Math.max(4, Math.min(center - size.w / 2, container.clientWidth - size.w - 4))
  const area = container.getBoundingClientRect()
  const covered = [...container.querySelectorAll(TOOLBARS)].some((bar) => {
    const box = bar.getBoundingClientRect()
    return box.width > 0 && left < box.right - area.left && left + size.w > box.left - area.left && top < box.bottom - area.top && top + (size.h || 36) > box.top - area.top
  })
  return (
    <div ref={ref} className="aiws-bubble" data-testid="aiws-format-bubble" data-side={top < 4 || covered ? 'below' : 'above'} style={{ left, top: top < 4 || covered ? Math.max(start.bottom, end.bottom) + 8 : top }} onPointerDown={(event) => event.stopPropagation()}>
      <InlineTools items={items} label={t('aiworkspace.richtext.format.bubble')} />
    </div>
  )
}

// ---- Markdown source ("notepad") mode

/** Take one level of indentation (a tab, or up to four spaces) off the selected lines, by the browser's own editing (its undo stays). */
function outdent(area: HTMLTextAreaElement) {
  const { value, selectionStart, selectionEnd, selectionDirection } = area
  const from = value.lastIndexOf('\n', selectionStart - 1) + 1
  const next = value.indexOf('\n', Math.max(selectionStart, selectionEnd - 1))
  const to = next < 0 ? value.length : next
  const lines = value.slice(from, to).split('\n')
  const kept = lines.map((line) => line.replace(/^(\t| {1,4})/, ''))
  if (kept.join('\n') === lines.join('\n')) return
  area.setSelectionRange(from, to)
  if (!document.execCommand('insertText', false, kept.join('\n'))) {
    area.setRangeText(kept.join('\n'), from, to, 'end')
    area.dispatchEvent(new Event('input', { bubbles: true }))
  }
  const first = lines[0].length - kept[0].length
  const all = lines.join('\n').length - kept.join('\n').length
  const start = Math.max(from, selectionStart - first)
  area.setSelectionRange(start, Math.max(start, selectionEnd - all), selectionDirection)
}

/** A plain text area holding the Markdown of the document. What is typed reaches the rich text a moment later
 * (or on leaving); changes from elsewhere come in without rewriting the text being typed. */
export function MarkdownSourceEditor({ view, codec, editable, selection, onExit, onEscape, requestExit, collab, subscribeDoc }: {
  view: EditorView
  codec: MdCodec
  editable: boolean
  /** What was selected when the user switched over; null when the text opens in this mode by itself (then it does not
   * take the focus from whatever the user is doing). */
  selection: Selection | null
  /** Leave source mode; what was selected in the text is selected in the editor. */
  onExit: (selection: Selection) => void
  /** Leave the text, as Esc does in the editor; false where there is nothing to go back to. */
  onEscape: () => boolean
  requestExit: Ref<() => void>
  collab: RichTextCollab
  subscribeDoc: (listener: () => void) => () => void
}) {
  const { t } = useAiwsText()
  const [initial] = useState(() => {
    const source = buildSource(view.state.doc, codec)
    const { doc } = view.state
    const at = (pos: number) => offsetAt(doc, source, Math.min(pos, doc.content.size), codec)
    return { source, text: sourceText(source), range: selection && { start: at(selection.from), end: at(selection.to), backward: selection.anchor > selection.head } }
  })
  const areaRef = useRef<HTMLTextAreaElement>(null)
  const savePlain = useRef<(() => void) | null>(null)
  const leave = useRef<(() => void) | null>(null)
  useImperativeHandle(requestExit, () => () => leave.current?.(), [])
  const [failed, setFailed] = useState(false)
  // what may change while the text area stays (the lock taken, names of linked objects): read when used
  const options = useRef({ codec, editable, onExit })
  useLayoutEffect(() => { options.current = { codec, editable, onExit } })

  // Flush on layout cleanup, while the parent's ProseMirror view and collaborative document are still open.
  useLayoutEffect(() => {
    const area = areaRef.current
    if (!area) return
    const working = collab.working
    const state = { source: initial.source, text: initial.text, timer: 0, composing: false, ownDoc: view.state.doc, remote: false, failed: false }
    const fit = () => { area.style.height = 'auto'; area.style.height = `${area.scrollHeight + 2}px` }
    area.value = initial.text
    fit()
    if (initial.range) {
      const { start, end, backward } = initial.range
      area.setSelectionRange(start, end, backward ? 'backward' : 'forward')
      area.focus()
    }
    const rebaseNow = () => {
      if (state.composing) { state.remote = true; return }
      const next = rebase(view.state.doc, state.source, options.current.codec)
      const text = sourceText(next)
      state.source = next
      state.ownDoc = view.state.doc
      if (text !== area.value) {
        const { selectionStart, selectionEnd, selectionDirection } = area
        const [start, end] = [selectionStart, selectionEnd].map((offset) => moveOffset(area.value, text, offset))
        const range = changedRange(area.value, text)
        area.setRangeText(text.slice(range.from, range.newTo), range.from, range.oldTo, 'preserve')
        area.setSelectionRange(start, end, selectionDirection)
        fit()
      }
      state.text = text
    }
    const sync = (mode: 'markdown' | 'plain' = 'markdown') => {
      if (state.timer) { window.clearTimeout(state.timer); state.timer = 0 }
      if (view.isDestroyed || collab.working !== working || state.composing) return
      const next = area.value
      const current = options.current
      if (next !== state.text) {
        if (!current.editable) return
        const before = view.state.doc
        const applied = applyEdit(view, state.source, state.text, next, current.codec, mode)
        if (!applied) {
          if (!state.failed) { state.failed = true; setFailed(true) }
          return // A deferred remote update must not overwrite the unconverted source.
        }
        state.source = applied.source
        collab.keepConflicts(applied.conflicts.map((item) => item.mine))
        if (view.state.doc !== before) state.remote = state.remote || applied.conflicts.length > 0
        state.text = mode === 'plain' ? sourceText(applied.source) : next
        if (area.value !== state.text) { area.value = state.text; fit() }
        collab.noteMarkdown(next, false)
        state.ownDoc = view.state.doc
      }
      if (state.failed) { state.failed = false; setFailed(false) }
      if (state.remote) { state.remote = false; rebaseNow() }
    }
    const schedule = () => {
      if (state.timer) window.clearTimeout(state.timer)
      state.timer = window.setTimeout(sync, 350)
    }
    const onInput = () => { collab.noteMarkdown(area.value, area.value !== state.text); fit(); schedule() }
    const onCompositionStart = () => { state.composing = true }
    const onCompositionEnd = () => { state.composing = false; schedule() }
    const onBlur = () => sync()
    savePlain.current = () => { sync('plain'); area.focus({ preventScroll: true }) }
    leave.current = () => {
      state.composing = false
      sync()
      if (area.value !== state.text && options.current.editable) { area.focus({ preventScroll: true }); return }
      const range = { start: area.selectionStart, end: area.selectionEnd, backward: area.selectionDirection === 'backward' }
      options.current.onExit(selectionFrom(view.state.doc, state.source, range, options.current.codec))
    }
    area.addEventListener('input', onInput)
    area.addEventListener('compositionstart', onCompositionStart)
    area.addEventListener('compositionend', onCompositionEnd)
    area.addEventListener('blur', onBlur)
    const off = subscribeDoc(() => {
      if (view.state.doc === state.ownDoc) return
      // typed text not handed over yet: it goes first, the outside change is merged right after
      if (state.timer || area.value !== state.text) { state.remote = true; return }
      rebaseNow()
    })
    const onFit = () => fit()
    window.addEventListener('resize', onFit)
    return () => {
      off()
      window.removeEventListener('resize', onFit)
      area.removeEventListener('input', onInput)
      area.removeEventListener('compositionstart', onCompositionStart)
      area.removeEventListener('compositionend', onCompositionEnd)
      area.removeEventListener('blur', onBlur)
      state.composing = false
      sync()
      if (area.value !== state.text) collab.leaveMarkdown(area.value)
      savePlain.current = null
      leave.current = null
    }
  }, [view, initial, collab, subscribeDoc])

  return (
    <div className="aiws-md-source-wrap">
      <textarea
        ref={areaRef}
        className="aiws-md-source"
        data-testid="aiws-md-source"
        aria-label={t('aiworkspace.richtext.source.label')}
        spellCheck={false}
        readOnly={!editable}
        placeholder={t('aiworkspace.richtext.source.placeholder')}
        onKeyDown={(event) => {
          const mod = event.ctrlKey || event.metaKey
          if (mod && event.key === '/') { event.preventDefault(); leave.current?.(); return }
          if (event.key === 'Escape' && !event.nativeEvent.isComposing && onEscape()) { event.preventDefault(); event.stopPropagation(); return }
          if (event.key === 'Tab' && !mod && !event.altKey && editable) {
            event.preventDefault()
            if (event.shiftKey) { outdent(event.currentTarget); return }
            // keeps the browser's own undo for the text area
            if (!document.execCommand('insertText', false, '\t')) {
              event.currentTarget.setRangeText('\t', event.currentTarget.selectionStart, event.currentTarget.selectionEnd, 'end')
              event.currentTarget.dispatchEvent(new Event('input', { bubbles: true }))
            }
          }
        }}
      />
      {editable && <div className="aiws-md-keys aiws-muted">{t('aiworkspace.richtext.source.keys')}</div>}
      {failed && <div className="aiws-warning" role="status">
        {t('aiworkspace.richtext.source.failed')}{' '}
        {editable && <button type="button" data-testid="aiws-md-save-plain" onClick={() => savePlain.current?.()}>{t('aiworkspace.richtext.source.savePlain')}</button>}
      </div>}
    </div>
  )
}
