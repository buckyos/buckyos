/* eslint-disable react-refresh/only-export-components -- the panel and its menu helper */
/* Pop-overs of a data control (控件机制 TODO G5) and of the table and directory editors: anchored on a projected Block or
 * on the button that opened them — an event's details, a quick new event, a day's "+N more", the repeat settings, a
 * date, an item's menu, a confirmation — drawn in screen space (the canvas zoom does not scale them) and kept inside
 * the window. The content is the host's record form, standard field editors or a menu, not Blocks. Outside presses and
 * Esc close them; while one is open the canvas takes no gestures.
 *
 * `ControlPanel` is the framework's form of them (UI 框架 PRD §6.1, §7.5, §10.1): on a computer a floating panel beside
 * (or below) its anchor with a title and ✕, as the properties panel; on a phone the window's bottom sheet, the one every
 * pop-over of the workspace becomes (`shell/popover.tsx`). */

import { useWorkspaceEvent, useWorkspaceRoot } from '../../window'
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from 'react'
import { createPortal } from 'react-dom'
import { ChevronDown, ChevronLeft, ChevronUp, X } from 'lucide-react'
import { useAiwsText } from '../../../useAiwsText'
import { EditorToolbarContext } from '../../blocks/editorToolbar'
import { OverlayContext, WorkspaceOverlays, Sheet, useOverlayMounted, usePhoneSheets } from '../../shell/popover'
import './controlPanel.css'

export interface AnchorRect { left: number; top: number; width: number; height: number }

/** The client rectangle of an element, or of a rectangle inside it given in its own coordinates. */
export function anchorOf(el: HTMLElement | null, local?: { x: number; y: number; w: number; h: number }): AnchorRect {
  if (!el) return { left: window.innerWidth / 2, top: window.innerHeight / 3, width: 0, height: 0 }
  const r = el.getBoundingClientRect()
  if (!local) return { left: r.left, top: r.top, width: r.width, height: r.height }
  const sx = el.offsetWidth ? r.width / el.offsetWidth : 1
  const sy = el.offsetHeight ? r.height / el.offsetHeight : 1
  return { left: r.left + (local.x - el.scrollLeft) * sx, top: r.top + (local.y - el.scrollTop) * sy, width: local.w * sx, height: local.h * sy }
}

export interface ControlPanelProps {
  anchor: AnchorRect
  disclosure?: {
    expanded: boolean
    toggle: () => void
    expandLabel: string
    collapseLabel: string
    back?: () => void
    suspended?: boolean
    aboveSheet?: ReactNode
    leading?: ReactNode
  }
  onClose: () => void
  /** The panel's title (on a phone the sheet's). */
  label: string
  children: ReactNode
  width?: number
  testId?: string
  /** Prefer the side of the anchor (default: right of it on wide screens, below it otherwise). */
  side?: 'right' | 'below'
}

/** Where a panel beside `anchor` goes: right of it (else left) on wide screens, else below (or above), inside the window. */
function useBeside(ref: RefObject<HTMLDivElement | null>, anchor: AnchorRect, side: 'right' | 'below') {
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null)
  useLayoutEffect(() => {
    const element = ref.current
    if (!element) return
    const position = () => {
      const panel = element.getBoundingClientRect()
      const bounds = (element.closest('.aiws-root') ?? document.body).getBoundingClientRect()
      const vw = Math.min(window.innerWidth, bounds.right), vh = window.innerHeight
      const margin = 8
      let left: number, top: number
      if (side === 'right' && anchor.left + anchor.width + 8 + panel.width <= vw - margin) {
        left = anchor.left + anchor.width + 8
        top = anchor.top
      } else if (side === 'right' && anchor.left - 8 - panel.width >= margin) {
        left = anchor.left - 8 - panel.width
        top = anchor.top
      } else {
        left = anchor.left
        top = anchor.top + anchor.height + 6
        if (top + panel.height > vh - margin) top = anchor.top - 6 - panel.height
      }
      left = Math.min(Math.max(margin, left), vw - margin - panel.width)
      top = Math.min(Math.max(margin, top), vh - margin - panel.height)
      setPos(previous => previous?.left === left && previous.top === top ? previous : { left, top })
    }
    position()
    const observer = new ResizeObserver(position)
    observer.observe(element)
    window.addEventListener('resize', position)
    return () => {
      observer.disconnect()
      window.removeEventListener('resize', position)
    }
  }, [ref, anchor.left, anchor.top, anchor.width, anchor.height, side])
  return pos
}

/** Outside presses and Esc close it (the press that opened it is over before these listen). */
function useDismiss(ref: RefObject<HTMLDivElement | null>, onClose: () => void, overlays?: WorkspaceOverlays, suspended = false) {
  // armed once per panel, Esc before the first paint: re-arming on every new `onClose` or a late arming loses an Esc
  const close = useRef(onClose)
  useLayoutEffect(() => { close.current = onClose })
  const ownsEvent = useWorkspaceEvent()
  useLayoutEffect(() => {
    if (suspended) return
    const onDown = (event: PointerEvent) => { if (!overlays?.count && ownsEvent(event) && !ref.current?.contains(event.target as Node)) close.current() }
    const onKey = (event: KeyboardEvent) => { if (!overlays?.count && ownsEvent(event) && event.key === 'Escape') { event.stopPropagation(); close.current() } }
    window.addEventListener('keydown', onKey, true)
    // the press that opened it is over before this listens
    const timer = window.setTimeout(() => window.addEventListener('pointerdown', onDown, true), 0)
    return () => { window.clearTimeout(timer); window.removeEventListener('pointerdown', onDown, true); window.removeEventListener('keydown', onKey, true) }
  }, [ownsEvent, ref, overlays, suspended])
}

/** A data control's or an editor's details, forms and menus in the framework's panel: beside the anchor on a computer, the
 * bottom sheet on a phone. */
export function ControlPanel(props: ControlPanelProps) {
  const Panel = usePhoneSheets() ? SheetPanel : FloatingPanel
  return <EditorToolbarContext.Provider value={null}><Panel {...props} /></EditorToolbarContext.Provider>
}

function Disclosure({ disclosure, onClose, phone = false }: Pick<ControlPanelProps, 'disclosure' | 'onClose'> & { phone?: boolean }) {
  const { t } = useAiwsText()
  const drag = useRef<number | null>(null)
  const moved = useRef(false)
  if (!disclosure) return null
  const { expanded, toggle, back, expandLabel, collapseLabel } = disclosure
  const label = expanded ? collapseLabel : expandLabel
  const Icon = expanded ? ChevronDown : ChevronUp
  return <div className="aiws-ctl-disclosure"
    onPointerDown={event => {
      if (!phone || !event.isPrimary || event.button !== 0) return
      moved.current = false
      drag.current = event.clientY
      ;(event.target as Element).setPointerCapture(event.pointerId)
    }}
    onPointerCancel={() => { drag.current = null }}
    onPointerUp={event => {
      if (drag.current === null || !event.isPrimary) return
      const delta = event.clientY - drag.current
      drag.current = null
      if (Math.abs(delta) < 24) return
      moved.current = true
      if (delta > 0) (back ?? (expanded ? toggle : onClose))()
      else if (!expanded && !back) toggle()
    }}
    onClickCapture={event => {
      if (moved.current && event.detail) { event.stopPropagation(); event.preventDefault() }
      moved.current = false
    }}>
    {!back && disclosure.leading}
    {back && <button type="button" className="aiws-tool" onClick={back} aria-label={t('aiworkspace.phone.back')} data-testid="aiws-panel-back"><ChevronLeft size={20} /></button>}
    <button type="button" className="aiws-tool aiws-ctl-toggle" aria-label={label} title={label} aria-expanded={expanded}
      data-testid="aiws-panel-expand" onClick={toggle} disabled={!!back}>
      {phone ? <span className="aiws-sheet-grip" /> : <><Icon size={18} />{label}</>}
    </button>
    <button type="button" className="aiws-tool" aria-label={t('aiworkspace.common.close')} title={t('aiworkspace.common.close')}
      data-testid={phone ? 'aiws-sheet-close' : 'aiws-ctl-panel-close'} onClick={onClose}><X size={18} /></button>
  </div>
}

function dismiss(onClose: () => void, disclosure: ControlPanelProps['disclosure']) {
  if (disclosure?.suspended) return
  if (disclosure?.back) disclosure.back()
  else if (disclosure?.expanded) disclosure.toggle()
  else onClose()
}

function FloatingPanel({ anchor, onClose, disclosure, label, children, width = 340, testId, side = 'right' }: ControlPanelProps) {
  const { t } = useAiwsText()
  const ref = useRef<HTMLDivElement>(null)
  useOverlayMounted(true)
  const pos = useBeside(ref, anchor, side)
  const withDisclosure = !!disclosure
  useLayoutEffect(() => {
    if (!withDisclosure) return
    const trigger = document.activeElement
    const panel = ref.current
    panel?.querySelector<HTMLButtonElement>('.aiws-ctl-toggle')?.focus({ preventScroll: true })
    return () => {
      if (trigger instanceof HTMLElement && trigger.isConnected && panel?.contains(document.activeElement)) trigger.focus({ preventScroll: true })
    }
  }, [withDisclosure])
  const [overlays] = useState(() => new WorkspaceOverlays())
  useDismiss(ref, () => dismiss(onClose, disclosure), disclosure ? overlays : undefined, disclosure?.suspended)
  // placed before the first paint (a layout effect) and never hidden, so what it opens with can take the focus (autoFocus)
  return createPortal(
    <div ref={ref} className="aiws-panel aiws-ctl-panel" data-expanded={disclosure?.expanded} data-suspended={disclosure?.suspended || undefined} role="dialog" aria-label={label} data-testid={testId}
      style={{ width, left: pos?.left ?? anchor.left, top: pos?.top ?? anchor.top + anchor.height }}
      onPointerDown={(event) => event.stopPropagation()} onKeyDown={(event) => event.stopPropagation()}>
      {disclosure ? <Disclosure disclosure={disclosure} onClose={onClose} /> : <div className="aiws-ctl-panel-head">
        <b>{label}</b>
        <button type="button" className="aiws-tool aiws-tool-small" aria-label={t('aiworkspace.common.close')} title={t('aiworkspace.common.close')} data-testid="aiws-ctl-panel-close" onClick={onClose}><X size={16} aria-hidden="true" /></button>
      </div>}
      <div className="aiws-ctl-panel-body">{disclosure ? <OverlayContext.Provider value={overlays}>{children}</OverlayContext.Provider> : children}</div>
    </div>,
    useWorkspaceRoot(),
  )
}

function SheetPanel({ onClose, disclosure, label, children, testId }: ControlPanelProps) {
  const { t } = useAiwsText()
  useOverlayMounted(true)
  const ownsEvent = useWorkspaceEvent()
  const [overlays] = useState(() => new WorkspaceOverlays())
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => { if (!overlays.count && !disclosure?.suspended && ownsEvent(event) && event.key === 'Escape') { event.stopPropagation(); dismiss(onClose, disclosure) } }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [ownsEvent, onClose, overlays, disclosure])
  return (
    <Sheet label={label} testId={testId} className={'aiws-sheet-panel aiws-ctl-sheet' + (disclosure ? ' has-disclosure' + (disclosure.expanded ? ' is-expanded' : '') + (disclosure.suspended ? ' is-suspended' : '') : '')} onClose={() => dismiss(onClose, disclosure)}
      title={disclosure ? <>{disclosure.aboveSheet}<Disclosure disclosure={disclosure} onClose={onClose} phone /></> : (close) => <div className="aiws-sheet-head"><b>{label}</b><span className="aiws-grow" /><button type="button" className="aiws-tool" aria-label={t('aiworkspace.common.close')} title={t('aiworkspace.common.close')} data-testid="aiws-sheet-close" onClick={close}><X size={20} /></button></div>}>
      <div className="aiws-sheet-body" onKeyDown={(event) => event.stopPropagation()}>{disclosure ? <OverlayContext.Provider value={overlays}>{children}</OverlayContext.Provider> : children}</div>
    </Sheet>
  )
}

export interface MenuItem { id: string; label: string; icon?: ReactNode; danger?: boolean; disabled?: string | false; checked?: boolean; run: () => void }

/** A small action menu in a pop-over (a card's "Move to…", a day's actions). */
export function ControlMenu({ items, onClose, label, id }: { items: (MenuItem | 'separator')[]; onClose: () => void; label: string; id?: string }) {
  const ref = useRef<HTMLDivElement>(null)
  // the first entry takes the keyboard once the panel is in place (a phone's sheet draws its content a render later)
  useEffect(() => {
    const frame = requestAnimationFrame(() => ref.current?.querySelector<HTMLButtonElement>('button:not(:disabled)')?.focus({ preventScroll: true }))
    return () => cancelAnimationFrame(frame)
  }, [])
  return (
    <div ref={ref} id={id} className="aiws-ctl-menu" role="menu" aria-label={label}
      onKeyDown={(event) => {
        if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return
        event.preventDefault()
        const buttons = [...(ref.current?.querySelectorAll('button:not(:disabled)') ?? [])] as HTMLButtonElement[]
        const i = buttons.indexOf(document.activeElement as HTMLButtonElement)
        buttons[(i + (event.key === 'ArrowDown' ? 1 : buttons.length - 1)) % buttons.length]?.focus()
      }}>
      {items.map((item, i) => item === 'separator'
        ? <div key={`sep${i}`} className="aiws-ctl-menu-sep" role="separator" />
        : (
          <button key={item.id} type="button" role="menuitemcheckbox" aria-checked={item.checked} className={`aiws-ctl-menu-item${item.danger ? ' is-danger' : ''}`} data-testid={`aiws-ctl-menu-${item.id}`}
            disabled={Boolean(item.disabled)} title={item.disabled || undefined} onClick={() => { onClose(); item.run() }}>
            <span className="aiws-ctl-menu-icon" aria-hidden="true">{item.icon}</span>
            <span className="aiws-ctl-menu-label">{item.label}</span>
          </button>
        ))}
    </div>
  )
}
