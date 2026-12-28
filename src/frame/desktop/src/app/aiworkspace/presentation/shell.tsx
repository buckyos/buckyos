/* eslint-disable react-refresh/only-export-components -- the presentation's shell and the hooks that measure it */
/* The dark shell of a presentation (演示 UI 改版 B): a top bar, the stage with the steps under it, a panel at the side —
 * below the stage where there is no room beside it — and the controls at the bottom. Its colours are its own and stay
 * inside `.aiws-live`; the stage keeps the theme of the page it shows. */

import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode, type RefObject } from 'react'
import FocusTrap from '@mui/material/Unstable_TrapFocus'
import { Maximize, Minimize, X } from 'lucide-react'
import { AppIcon } from '../../../components/DesktopVisuals'
import type { StageSize } from '../api/types'
import { useAiwsText } from '../useAiwsText'
import type { Camera } from '../ui/canvas/render/camera'
import { MenuButton, type MenuItem } from '../ui/shell/popover'
import { fitStage, stageView, type Rect } from './model'
import './live.css'

const NARROW = 800
const PHONE = 640
const SHORT = 520
const REST_MS = 2000

export interface LiveLayout {
  w: number
  h: number
  /** The side panel goes below the stage. */
  stacked: boolean
  phone: boolean
  /** Too low for the filmstrip and a panel that is open from the start. */
  short: boolean
}

function layoutOf(w: number, h: number): LiveLayout {
  return { w, h, stacked: w <= NARROW && h >= SHORT, phone: w <= PHONE, short: h < SHORT }
}

export function useLiveLayout(ref: RefObject<HTMLElement | null>): LiveLayout {
  const [layout, setLayout] = useState(() => layoutOf(window.innerWidth, window.innerHeight))
  useLayoutEffect(() => {
    // what holds the shell: a soft keyboard makes the shell itself lower, and must not change its arrangement
    const el = ref.current?.parentElement
    if (!el) return
    const measure = () => setLayout((last) => (last.w === el.clientWidth && last.h === el.clientHeight ? last : layoutOf(el.clientWidth, el.clientHeight)))
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(el)
    return () => observer.disconnect()
  }, [ref])
  return layout
}

/** What a soft keyboard covers of the shell (on a touch device; elsewhere a smaller visual viewport is a zoom). */
function useKeyboard(ref: RefObject<HTMLElement | null>): number {
  const [covered, setCovered] = useState(0)
  useEffect(() => {
    const vv = window.visualViewport
    const el = ref.current?.parentElement
    if (!vv || !el) return
    const touch = window.matchMedia('(pointer: coarse)')
    const follow = () => {
      const under = Math.round(el.getBoundingClientRect().bottom - (vv.offsetTop + vv.height))
      setCovered(touch.matches && vv.scale <= 1.01 && under > 80 ? under : 0)
    }
    follow()
    vv.addEventListener('resize', follow)
    vv.addEventListener('scroll', follow)
    return () => { vv.removeEventListener('resize', follow); vv.removeEventListener('scroll', follow) }
  }, [ref])
  return covered
}

/** `full`: every bar; `over`: the stage fills the window, the bottom bar floats over it and leaves when the pointer
 * rests; `picture`: the stage alone. */
export type LiveChrome = 'full' | 'over' | 'picture'

export interface LiveShellProps {
  rootRef: RefObject<HTMLDivElement | null>
  layout: LiveLayout
  className?: string
  /** Attributes of the root (test id and state). */
  data?: Record<string, string | undefined>
  stage: StageSize
  chrome?: LiveChrome
  onChrome?: (chrome: LiveChrome) => void
  top: ReactNode
  /** The stage itself. */
  children: ReactNode
  /** What floats over the stage's area; with the class `is-for-picture` it is also there in the picture alone. */
  over?: ReactNode
  /** Dialogs, and what is laid out out of sight. */
  extra?: ReactNode
  film?: ReactNode
  side?: ReactNode
  sideOpen?: boolean
  sideLabel?: string
  bottom: ReactNode
  bottomLabel: string
  bottomTestId?: string
  topTestId?: string
  /** The arrangement outside fullscreen (default `full`). */
  rest?: LiveChrome
  /** Keep the controls shown (while drawing). */
  hold?: boolean
}

export function LiveShell({ rootRef, layout, className = '', data, stage, chrome = 'full', onChrome, top, children, over, extra, film, side, sideOpen = false, sideLabel, bottom, bottomLabel, bottomTestId, topTestId, rest = 'full', hold = false }: LiveShellProps) {
  const { t } = useAiwsText()
  const keyboard = useKeyboard(rootRef)
  const awake = useAwake(rootRef, chrome !== 'full' && !hold && !(sideOpen && chrome === 'over'))
  const fullscreen = useFullscreenState()
  const ratio = stage.w / stage.h
  const areaRef = useRef<HTMLDivElement>(null)
  const fitRef = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const area = areaRef.current
    const fit = fitRef.current
    if (!area || !fit) return
    const measure = () => {
      const w = Math.min(area.clientWidth, area.clientHeight * ratio)
      fit.style.width = chrome === 'full' ? `${Math.floor(w)}px` : ''
      fit.style.height = chrome === 'full' ? `${Math.floor(w / ratio)}px` : ''
    }
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(area)
    return () => observer.disconnect()
  }, [ratio, chrome])
  const stageHeight = layout.stacked && sideOpen && chrome === 'full' ? Math.round(Math.min((layout.w - 24) / ratio + 24, layout.h * 0.44)) : undefined
  useEffect(() => {
    if (!onChrome || chrome === rest) return
    const left = () => { if (!document.fullscreenElement) onChrome(rest) }
    document.addEventListener('fullscreenchange', left)
    return () => document.removeEventListener('fullscreenchange', left)
  }, [chrome, onChrome, rest])
  const away = chrome !== rest || fullscreen
  const cameFrom = useRef<HTMLElement | null>(null)
  useLayoutEffect(() => {
    const root = rootRef.current
    if (away) {
      cameFrom.current ??= root?.querySelector<HTMLElement>('button[data-live-full], [data-live-full] button') ?? null
      return
    }
    const back = cameFrom.current
    cameFrom.current = null
    const focus = document.activeElement
    if (back?.isConnected && (!focus || focus === document.body || !root?.contains(focus))) back.focus({ preventScroll: true })
  }, [away, rootRef])
  return (
    <div ref={rootRef} className={`aiws-live aiws-live-theme cp-theme-dark ${className}`} {...data} data-stacked={layout.stacked ? 'true' : undefined} data-phone={layout.phone ? 'true' : undefined} data-short={layout.short ? 'true' : undefined}
      data-chrome={chrome} data-awake={awake ? 'true' : undefined} data-side={side ? (sideOpen ? 'open' : 'closed') : undefined} data-keyboard={keyboard ? 'true' : undefined}
      style={keyboard ? { ['--aiws-live-keyboard' as string]: `${keyboard}px` } as CSSProperties : undefined}>
      <header className="aiws-live-top" data-testid={topTestId}>{top}</header>
      <div className="aiws-live-main">
        <div ref={areaRef} className="aiws-live-stage" style={stageHeight ? { flex: `0 0 ${stageHeight}px` } : undefined}>
          <div ref={fitRef} className="aiws-live-fit">{children}</div>
          {over && <div className="aiws-live-over">{over}</div>}
        </div>
        {film}
      </div>
      {side && <aside className="aiws-live-side" aria-label={sideLabel} aria-hidden={!sideOpen} inert={!sideOpen}>{side}</aside>}
      <footer className="aiws-live-bottom" role="toolbar" aria-label={bottomLabel} data-testid={bottomTestId}>{bottom}</footer>
      {(chrome !== rest || fullscreen) && onChrome && (
        <button type="button" className="aiws-live-leave-full" aria-label={t('aiworkspace.presentation.shell.exitFull')} title={t('aiworkspace.presentation.shell.exitFull')} data-testid="aiws-live-exit-full" onClick={() => { void leaveFullscreen(); onChrome(rest) }}>
          <X size={18} aria-hidden="true" />
        </button>
      )}
      {extra}
    </div>
  )
}

/** Whether the pointer or a key moved in the last two seconds, or the focus is in a control of `ref`. */
export function useAwake(ref: RefObject<HTMLElement | null>, active: boolean): boolean {
  const [awake, setAwake] = useState(true)
  useEffect(() => {
    if (!active) return
    let timer = 0
    const rest = () => {
      const focus = document.activeElement
      const held = focus instanceof HTMLElement && ref.current?.contains(focus) && focus.matches('input, textarea, select, [aria-expanded="true"], :focus-visible')
      if (held) { timer = window.setTimeout(rest, REST_MS); return }
      setAwake(false)
    }
    const wake = () => { setAwake(true); window.clearTimeout(timer); timer = window.setTimeout(rest, REST_MS) }
    wake()
    window.addEventListener('pointermove', wake)
    window.addEventListener('pointerdown', wake)
    window.addEventListener('keydown', wake)
    window.addEventListener('focusin', wake)
    return () => { window.clearTimeout(timer); window.removeEventListener('pointermove', wake); window.removeEventListener('pointerdown', wake); window.removeEventListener('keydown', wake); window.removeEventListener('focusin', wake) }
  }, [ref, active])
  return !active || awake
}

export async function enterFullscreen(el: HTMLElement | null): Promise<void> {
  try { await el?.requestFullscreen?.() } catch { /* not supported or refused: the page still fills its window */ }
}

export async function leaveFullscreen(): Promise<void> {
  try { if (document.fullscreenElement) await document.exitFullscreen() } catch { /* already left */ }
}

export function useFullscreenState(): boolean {
  const [on, setOn] = useState(() => !!document.fullscreenElement)
  useEffect(() => {
    const changed = () => setOn(!!document.fullscreenElement)
    document.addEventListener('fullscreenchange', changed)
    return () => document.removeEventListener('fullscreenchange', changed)
  }, [])
  return on
}

// ---- parts

/** Fullscreen: with `console`, the console or the picture alone; otherwise the stage with its controls floating over it.
 * `prefix` names its test ids. */
export function FullscreenMenu({ chrome, setChrome, root, console, prefix, rest = 'full', consoleChrome = 'full', pictureChrome = 'picture', onPicture }: {
  chrome: LiveChrome; setChrome: (c: LiveChrome) => void; root: () => HTMLElement | null; console: boolean; prefix: string; rest?: LiveChrome; consoleChrome?: LiveChrome; pictureChrome?: LiveChrome
  onPicture?: () => void
}) {
  const { t } = useAiwsText()
  const fullscreen = useFullscreenState()
  const on = chrome !== rest || fullscreen
  if (!console) {
    return <Tool label={on ? t('aiworkspace.presentation.shell.exitFull') : t('aiworkspace.presentation.shell.full')} icon={on ? <Minimize size={18} /> : <Maximize size={18} />} testId={`${prefix}-fullscreen`} full
      onClick={() => { if (on) { void leaveFullscreen(); setChrome(rest) } else { void enterFullscreen(root()); onPicture?.(); setChrome('over') } }} />
  }
  const items: MenuItem[] = on
    ? [{ id: 'leave', label: t('aiworkspace.presentation.shell.exitFull'), testId: `${prefix}-full-exit`, run: () => { void leaveFullscreen(); setChrome(rest) } }]
    : [{ id: 'console', label: t('aiworkspace.presentation.shell.fullConsole'), testId: `${prefix}-full-console`, run: () => { void enterFullscreen(root()); setChrome(consoleChrome) } },
       { id: 'picture', label: t('aiworkspace.presentation.shell.fullPicture'), testId: `${prefix}-full-picture`, run: () => { void enterFullscreen(root()); onPicture?.(); setChrome(pictureChrome) } }]
  return <span className="aiws-live-full-anchor" data-live-full=""><MenuButton items={items} label={t('aiworkspace.presentation.shell.full')} testId={`${prefix}-fullscreen`} align="end" floating>{on ? <Minimize size={18} /> : <Maximize size={18} />}</MenuButton></span>
}

export function LiveBrand() {
  return (
    <span className="aiws-live-brand" aria-hidden="true">
      <span className="aiws-live-logo"><AppIcon iconKey="aiworkspace" fill /></span><b>AIWS</b>
    </span>
  )
}

/** One control of a bar: an icon with its name, or with its text. */
export function Tool({ label, title, on, icon, text, testId, disabled, onClick, className = '', expanded, children, full }: {
  label: string; title?: string; on?: boolean; icon?: ReactNode; text?: boolean; testId?: string; disabled?: boolean; onClick: () => void; className?: string; expanded?: boolean; children?: ReactNode
  full?: boolean
}) {
  return (
    <button type="button" className={`aiws-tool${text ? ' aiws-tool-text' : ''} ${className}`} aria-label={text ? undefined : label} title={title ?? (text ? undefined : label)} aria-pressed={on} aria-expanded={expanded} data-testid={testId} disabled={disabled} onClick={onClick} data-live-full={full ? '' : undefined}>
      {icon}{text && <span>{label}</span>}{children}
    </button>
  )
}

/** Whether the focus is held in the dialog: not while a picker it opened is shown over it. */
const besideDialog = () => !document.querySelector('.aiws-perm-sheet-backdrop, .aiws-perm-dialog, .aiws-sheet-layer')

/** A modal of the presentation: the focus stays in it and goes back to what opened it; Escape closes it only. */
export function LiveDialog({ title, testId, onClose, children, actions, small = false }: { title: string; testId: string; onClose: () => void; children: ReactNode; actions?: ReactNode; small?: boolean }) {
  const { t } = useAiwsText()
  useEffect(() => {
    const lost = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.isComposing || (event.target !== document.body && event.target !== document.documentElement)) return
      event.preventDefault()
      onClose()
    }
    window.addEventListener('keydown', lost)
    return () => window.removeEventListener('keydown', lost)
  }, [onClose])
  return (
    <div className="aiws-modal-backdrop aiws-live-backdrop" onPointerDown={(event) => { event.stopPropagation(); if (event.target === event.currentTarget) onClose() }}
      onKeyDown={(event) => { event.stopPropagation(); if (event.key === 'Escape' && !event.nativeEvent.isComposing) { event.preventDefault(); event.nativeEvent.stopImmediatePropagation(); onClose() } else event.nativeEvent.stopImmediatePropagation() }}>
      <FocusTrap open isEnabled={besideDialog}>
        <div className={`aiws-dialog aiws-live-dialog${small ? ' is-small' : ''}`} role="dialog" aria-modal="true" aria-label={title} data-testid={testId} tabIndex={-1}>
          <div className="aiws-dialog-head">
            <b>{title}</b><span className="aiws-grow" />
            <button type="button" className="aiws-tool aiws-dialog-close" aria-label={t('aiworkspace.common.close')} title={t('aiworkspace.common.close')} onClick={onClose}><X size={18} aria-hidden="true" /></button>
          </div>
          <div className="aiws-live-dialog-body">{children}</div>
          {actions && <div className="aiws-dialog-actions aiws-live-dialog-actions">{actions}</div>}
        </div>
      </FocusTrap>
    </div>
  )
}

/** A question before something that cannot be taken back. `run` fails: the dialog stays and says why. */
export function ConfirmAction({ title, body, action, testId, onClose, run }: { title: string; body: ReactNode; action: string; testId: string; onClose: () => void; run: () => Promise<string | null> }) {
  const { t } = useAiwsText()
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const go = async () => {
    setBusy(true)
    setProblem(null)
    const failed = await run()
    setBusy(false)
    if (failed) setProblem(failed)
    else onClose()
  }
  return (
    <LiveDialog title={title} testId={testId} onClose={busy ? () => undefined : onClose} small actions={<>
      <button type="button" data-testid={`${testId}-cancel`} disabled={busy} onClick={onClose}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" className="is-stop" data-testid={`${testId}-ok`} disabled={busy} onClick={() => { void go() }}>{action}</button>
    </>}>
      <p>{body}</p>
      {problem && <div className="aiws-error" role="alert">{problem}</div>}
    </LiveDialog>
  )
}

export function Person({ name, small = false }: { name: string; small?: boolean }) {
  const hue = [...name].reduce((sum, c) => (sum * 31 + (c.codePointAt(0) ?? 0)) % 360, 7)
  return <span className={`aiws-avatar is-static is-other aiws-live-person${small ? ' is-small' : ''}`} aria-hidden="true" style={{ ['--aiws-avatar-hue' as string]: hue } as CSSProperties}>{[...name.trim()][0]?.toUpperCase() ?? '·'}</span>
}

/** The zoom that shows `rect` whole on a stage of `stage` in the box `camera` draws into. */
function fitZoom(camera: Camera, stage: StageSize, rect: Rect): number {
  const seen = camera.visibleRect
  return stageView(rect, fitStage({ x: 0, y: 0, w: seen.w * camera.zoom, h: seen.h * camera.zoom }, stage)).view.zoom
}

const STEP = 1.25

/** How large the stage shows its step against the whole of it, and the buttons that change it. */
export function useStageZoom(camera: Camera | null, stage: StageSize, rect: Rect | null): { percent: number; zoomBy: (direction: 1 | -1) => void } {
  const [percent, setPercent] = useState(100)
  const key = rect ? `${rect.x},${rect.y},${rect.w},${rect.h}` : ''
  useEffect(() => {
    if (!camera || !rect) return
    let raf = 0
    const read = () => { raf = 0; setPercent(Math.max(1, Math.round((camera.zoom / fitZoom(camera, stage, rect)) * 100))) }
    read()
    const off = camera.onChange(() => { raf ||= requestAnimationFrame(read) })
    const settle = camera.onSettle(read)
    return () => { off(); settle(); cancelAnimationFrame(raf) }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `key` is the rectangle
  }, [camera, stage, key])
  const zoomBy = useCallback((direction: 1 | -1) => { camera?.zoomTo(camera.zoom * (direction > 0 ? STEP : 1 / STEP)) }, [camera])
  return { percent, zoomBy }
}

/** A menu's or a panel's size of text on this device. */
export function useFontSize(key: string, fallback: number, min: number, max: number): { font: number; smaller: () => void; larger: () => void } {
  const clamp = (n: number) => Math.max(min, Math.min(max, n))
  const [font, setFont] = useState(() => { try { return clamp(Number(window.localStorage.getItem(key)) || fallback) } catch { return fallback } })
  useEffect(() => { try { window.localStorage.setItem(key, String(font)) } catch { /* this visit only */ } }, [key, font])
  return { font, smaller: () => setFont((n) => clamp(n - 2)), larger: () => setFont((n) => clamp(n + 2)) }
}

/** The reading position of each step's notes: kept while other things happen, back at the top for a new step. */
export function useReadingPlace(stepId: string | undefined) {
  const ref = useRef<HTMLDivElement>(null)
  const places = useRef(new Map<string, number>())
  useLayoutEffect(() => { if (ref.current) ref.current.scrollTop = places.current.get(stepId ?? '') ?? 0 }, [stepId])
  const onScroll = useCallback(() => { if (ref.current) places.current.set(stepId ?? '', ref.current.scrollTop) }, [stepId])
  return { ref, onScroll }
}
