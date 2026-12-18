/* eslint-disable react-refresh/only-export-components -- the pictures' cache and the components that show them */
/* Pictures of a path's steps (演示 UI 改版 B5) for the filmstrip, the step lists and the next-step preview: one step at a
 * time is laid out out of sight in print mode — nothing in it plays, runs or writes — and kept as a static copy of its
 * DOM. Only steps some picture on the page asks for are drawn, one that changed is drawn again, and the copies go with
 * the room. */

import { Component, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type CSSProperties, type ReactNode } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import { StillPictureContext } from '../print/renderer/context'
import { settled } from '../print/renderer/ready'
import { SessionContext } from '../session/context'
import { useOutlineVersion, WorkspaceUiContext, type WorkspaceUi } from '../state/hooks'
import { RunModeContext } from '../state/runMode'
import type { WorkspaceStore } from '../state/store'
import type { ShowPathPayload, StageSize } from '../api/types'
import { useAiwsText } from '../useAiwsText'
import { BlockHost } from '../ui/blocks/BlockHost'
import type { Laid } from '../ui/canvas/layout'
import { Camera } from '../ui/canvas/render/camera'
import { RenderHost } from '../ui/canvas/render/RenderHost'
import { useSurfaceLayout } from '../ui/canvas/useSurfaceLayout'
import { DEFAULT_BACKGROUND, intersects, stageTheme, stageView, worldRectOf, type Rect, type ResolvedStep } from './model'
import { readTarget } from './useTarget'

const WIDTH = 640
const MAX_BLOCKS = 300
const RECHECK_MS = 1500
const AFTER_STEP_MS = 900
const SHOT_MAX_MS = 6000
const NONE = new Set<string>()
const NO_LAYOUT = () => false
const NO_RUN = { interactive: false }

interface Shot { digest: string; picture: HTMLElement | null; w: number; h: number }

export class StepPictures {
  private readonly shots = new Map<string, Shot>()
  private readonly asked = new Map<string, number>()
  private readonly listeners = new Set<() => void>()
  private version = 0
  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => { this.listeners.delete(listener) }
  }
  snapshot = () => this.version
  private changed() { this.version += 1; for (const l of [...this.listeners]) l() }
  shot(stepId: string): Shot | undefined { return this.shots.get(stepId) }
  put(stepId: string, shot: Shot) { this.shots.set(stepId, shot); this.changed() }
  wants(stepId: string): boolean { return (this.asked.get(stepId) ?? 0) > 0 }
  want(stepId: string): () => void {
    this.asked.set(stepId, (this.asked.get(stepId) ?? 0) + 1)
    this.changed()
    return () => { this.asked.set(stepId, (this.asked.get(stepId) ?? 1) - 1) }
  }
  clear() { this.shots.clear(); this.changed() }
}

interface Placed { id: string; rect: Rect | null; stamp: string }

function placedOn(store: WorkspaceStore, surfaceId: string): Placed[] {
  return store.outline.descendants(surfaceId).filter((e) => !e.deleted).map((e) => {
    const rect = worldRectOf(store.outline, e.entity_id)?.rect ?? null
    return { id: e.entity_id, rect, stamp: `${e.entity_id}:${store.versions.get(`e:${e.entity_id}`)}:${e.source_id ? store.versions.get(`e:${e.source_id}`) : ''}:${rect ? `${rect.x},${rect.y},${rect.w},${rect.h}` : ''}` }
  })
}

function digestOf(store: WorkspaceStore, path: ShowPathPayload, step: ResolvedStep, placed: Placed[]): { digest: string; blocks: number } {
  const r = step.rect!
  const here = placed.filter((p) => !p.rect || intersects(p.rect, r))
  const head = `${step.surfaceId}|${r.x},${r.y},${r.w},${r.h}|${path.stage.w}x${path.stage.h}|${path.background ?? ''}|${(step.step.hide ?? []).join(',')}|${store.versions.get(`e:${step.targetId}`)}`
  return { digest: [head, ...here.map((p) => p.stamp)].join('|'), blocks: here.filter((p) => p.rect).length }
}

/** The copy keeps what is drawn and nothing else: pictures and canvases as bitmaps of their own, no frames, players,
 * test ids or focusable parts. */
function copyOf(root: HTMLElement): HTMLElement {
  const copy = root.cloneNode(true) as HTMLElement
  const live = [...root.querySelectorAll<HTMLImageElement | HTMLCanvasElement>('img, canvas')]
  const still = [...copy.querySelectorAll<HTMLImageElement | HTMLCanvasElement>('img, canvas')]
  live.forEach((el, i) => {
    const to = still[i]
    const w = el instanceof HTMLImageElement ? el.naturalWidth : el.width
    const h = el instanceof HTMLImageElement ? el.naturalHeight : el.height
    const scale = Math.min(1, (WIDTH * 1.5) / Math.max(1, w))
    if (!w || !h) return
    try {
      const canvas = document.createElement('canvas')
      canvas.width = Math.max(1, Math.round(w * scale))
      canvas.height = Math.max(1, Math.round(h * scale))
      canvas.getContext('2d')?.drawImage(el, 0, 0, canvas.width, canvas.height)
      const url = canvas.toDataURL('image/webp', 0.85)
      const picture = to instanceof HTMLImageElement ? to : document.createElement('img')
      if (picture !== to) { picture.className = to.className; picture.style.cssText = to.style.cssText; picture.style.width ||= `${el.clientWidth}px`; picture.style.height ||= `${el.clientHeight}px`; to.replaceWith(picture) }
      picture.removeAttribute('srcset')
      picture.loading = 'eager'
      picture.src = url
      picture.alt = ''
    } catch {
      if (to instanceof HTMLCanvasElement) to.remove()
    }
  })
  for (const el of copy.querySelectorAll('iframe, video, audio, script')) el.remove()
  for (const el of [copy, ...copy.querySelectorAll<HTMLElement>('*')]) {
    for (const name of ['data-testid', 'data-still-testid', 'contenteditable', 'tabindex', 'autofocus']) el.removeAttribute(name)
  }
  return copy
}

class Guard extends Component<{ onError: () => void; children: ReactNode }, { failed: boolean }> {
  state = { failed: false }
  static getDerivedStateFromError() { return { failed: true } }
  componentDidCatch() { this.props.onError() }
  render() { return this.state.failed ? null : this.props.children }
}

function hiddenOn(laid: Map<string, Laid>, hide: string[]): Set<string> {
  const out = new Set(hide)
  for (const [id, l] of laid) if (l.entity.view_type === 'frame') out.add(id)
  return out
}

interface Job { step: ResolvedStep; digest: string; background: string; page: string }

function Still({ job, stage, onDone }: { job: Job; stage: StageSize; onDone: (picture: HTMLElement | null, w: number, h: number) => void }) {
  const ref = useRef<HTMLDivElement>(null)
  const rect = job.step.rect!
  const surfaceId = job.step.surfaceId!
  const { laid, index } = useSurfaceLayout(surfaceId)
  const w = Math.max(WIDTH, Math.ceil(rect.w * 0.05), Math.ceil((rect.h * 0.05 * stage.w) / stage.h))
  const h = Math.round((w * stage.h) / stage.w)
  const { view, hole } = stageView(rect, { x: 0, y: 0, w, h })
  const [camera] = useState(() => { const c = new Camera(); c.set(view); return c })
  const [shown] = useState(() => new Set(index.query(rect).map((item) => item.id)))
  const [hidden] = useState(() => hiddenOn(laid, job.step.step.hide ?? []))
  const doneRef = useRef(onDone)
  useLayoutEffect(() => { doneRef.current = onDone })
  useLayoutEffect(() => {
    const root = ref.current
    if (!root) return
    const unname = () => {
      for (const el of root.querySelectorAll('[data-testid]')) { el.setAttribute('data-still-testid', el.getAttribute('data-testid') ?? ''); el.removeAttribute('data-testid') }
    }
    unname()
    const observer = new MutationObserver(unname)
    observer.observe(root, { subtree: true, childList: true, attributes: true, attributeFilter: ['data-testid'] })
    let live = true
    void settled(root, performance.now() + SHOT_MAX_MS).then((ok) => {
      if (!live) return
      doneRef.current(ok || !root.querySelector('.aiws-block-loading, .aiws-media-loading') ? copyOf(root) : null, w, h)
    })
    return () => { live = false; observer.disconnect() }
  }, [w, h])
  return (
    <div ref={ref} className={`aiws-still cp-theme-${stageTheme(job.page)}`} style={{ width: w, height: h, ['--aiws-stage-bg' as string]: job.page, ['--aiws-stage-letterbox' as string]: job.background } as CSSProperties}>
      <RenderHost surfaceId={surfaceId} mode="print" camera={camera} laid={laid} index={index} selection={NONE} onSelectionChange={() => undefined}
        editing={null} onEditingChange={() => undefined} canLayout={NO_LAYOUT} onCommitLayout={() => undefined}
        onContextMenu={() => undefined} onOpenEntity={() => undefined} gesturesPaused prefetch={shown} hidden={hidden} />
      <svg className="aiws-stage-mask" width={w} height={h} viewBox={`0 0 ${w} ${h}`}>
        <path fillRule="evenodd" d={`M0 0H${w}V${h}H0Z M${hole.x} ${hole.y}H${hole.x + hole.w}V${hole.y + hole.h}H${hole.x}Z`} />
      </svg>
    </div>
  )
}

/** Where the pictures are drawn, one at a time and only while the stage is at rest. `nonce`: the last navigation; `busy`:
 * someone writes on the stage, a picture there is already stays as it is until they stop. */
export function Darkroom({ pictures, store, path, steps, index, nonce, busy = false }: { pictures: StepPictures; store: WorkspaceStore; path: ShowPathPayload; steps: ResolvedStep[]; index: number; nonce: number; busy?: boolean }) {
  const ui = useContext(WorkspaceUiContext)
  useOutlineVersion()
  const asked = useSyncExternalStore(pictures.subscribe, pictures.snapshot)
  const [job, setJob] = useState<Job | null>(null)
  const restAt = useRef(0)
  const latest = useRef({ path, steps, index, busy })
  useLayoutEffect(() => { latest.current = { path, steps, index, busy } })
  useEffect(() => { restAt.current = performance.now() + AFTER_STEP_MS }, [nonce])
  useEffect(() => {
    if (job) return
    let live = true
    let timer = 0
    let due = 0
    const at = (ms: number) => {
      const when = performance.now() + ms
      if (timer && when >= due) return
      window.clearTimeout(timer)
      due = when
      timer = window.setTimeout(pick, ms)
    }
    const pick = () => {
      timer = 0
      const rest = restAt.current - performance.now()
      if (rest > 0 || document.hidden) { at(Math.max(rest, 300)); return }
      const { path: p, steps: all, index: now, busy: writing } = latest.current
      const surfaces = new Map<string, Placed[]>()
      const asked = [all[now], all[now + 1], ...all].filter((s): s is ResolvedStep => !!s && pictures.wants(s.step.id))
      const order = [...asked.filter((s) => !pictures.shot(s.step.id)), ...(writing ? [] : asked.filter((s) => pictures.shot(s.step.id)))]
      for (const step of order) {
        let placed = surfaces.get(step.surfaceId!)
        if (!placed) { placed = placedOn(store, step.surfaceId!); surfaces.set(step.surfaceId!, placed) }
        const { digest, blocks } = digestOf(store, p, step, placed)
        if (pictures.shot(step.step.id)?.digest === digest) continue
        if (blocks > MAX_BLOCKS) { pictures.put(step.step.id, { digest, picture: null, w: 0, h: 0 }); return }
        const background = p.background ?? DEFAULT_BACKGROUND
        readTarget(store, step).then((target) => { if (live) setJob({ step, digest, background, page: target.background ?? background }) },
          () => { if (live) pictures.put(step.step.id, { digest, picture: null, w: 0, h: 0 }) })
        return
      }
    }
    at(latest.current.steps.some((s) => pictures.wants(s.step.id) && !pictures.shot(s.step.id)) ? 120 : RECHECK_MS)
    const off = store.versions.subscribe(() => at(RECHECK_MS))
    return () => { live = false; off(); window.clearTimeout(timer) }
  }, [job, asked, pictures, store, steps, busy])
  const still = useMemo<WorkspaceUi | null>(() => (ui ? { ...ui, renderCell: (cellId, depth) => <div className="aiws-embedded"><BlockHost cellId={cellId} mode="print" view="source" depth={depth} /></div> } : null), [ui])
  if (!job) return null
  const done = (picture: HTMLElement | null, w: number, h: number) => { pictures.put(job.step.step.id, { digest: job.digest, picture, w, h }); setJob(null) }
  return (
    <div className="aiws-darkroom" aria-hidden="true" inert>
      <SessionContext.Provider value={null}>
        <RunModeContext.Provider value={NO_RUN}>
          <StillPictureContext.Provider value>
            <WorkspaceUiContext.Provider value={still}>
              <Guard key={`${job.step.step.id}:${job.digest}`} onError={() => done(null, 0, 0)}><Still job={job} stage={path.stage} onDone={done} /></Guard>
            </WorkspaceUiContext.Provider>
          </StillPictureContext.Provider>
        </RunModeContext.Provider>
      </SessionContext.Provider>
    </div>
  )
}

export function useStepKind(): (step: ResolvedStep) => string {
  const { t } = useAiwsText()
  return (step) => (step.kind === 'frame' ? t('aiworkspace.presentation.thumb.frame') : t('aiworkspace.presentation.thumb.viewport'))
}

/** One step's picture, as wide as its place; until there is one, its title and kind. */
export function StepPicture({ pictures, step, stage }: { pictures: StepPictures; step: ResolvedStep; stage: StageSize }) {
  useSyncExternalStore(pictures.subscribe, pictures.snapshot)
  const kind = useStepKind()
  const id = step.step.id
  useEffect(() => pictures.want(id), [pictures, id])
  const ref = useRef<HTMLSpanElement>(null)
  const shot = pictures.shot(id)
  const picture = shot?.picture ?? null
  useLayoutEffect(() => {
    const box = ref.current
    if (!box || !picture || !shot) return
    const copy = picture.cloneNode(true) as HTMLElement
    box.replaceChildren(copy)
    const fit = () => { copy.style.transform = `scale(${box.clientWidth / shot.w})` }
    fit()
    const observer = new ResizeObserver(fit)
    observer.observe(box)
    return () => { observer.disconnect(); box.replaceChildren() }
  }, [picture, shot])
  return (
    <span className="aiws-step-picture" data-ready={picture ? 'true' : undefined} style={{ aspectRatio: `${stage.w} / ${stage.h}` }}>
      <span ref={ref} className="aiws-step-picture-box" aria-hidden="true" inert />
      {!picture && <span className="aiws-step-picture-text" aria-hidden="true"><span>{step.title}</span><small>{kind(step)}</small></span>}
    </span>
  )
}

const FILM_GAP = 12

/** The steps under the stage (B5): the one on stage is in view; a long path mounts only what is near. */
export function Filmstrip({ pictures, steps, index, stage, height, disabled, onPick, testId }: {
  pictures: StepPictures; steps: ResolvedStep[]; index: number; stage: StageSize; height: number; disabled: boolean; onPick: (step: ResolvedStep) => void; testId: string
}) {
  const { t } = useAiwsText()
  const kind = useStepKind()
  const listRef = useRef<HTMLDivElement>(null)
  const width = Math.round((height * stage.w) / stage.h)
  const rtl = typeof document !== 'undefined' && document.documentElement.dir === 'rtl'
  // eslint-disable-next-line react-hooks/incompatible-library -- TanStack Virtual returns unstable functions by design; nothing here is memoised on them.
  const virtualizer = useVirtualizer({ count: steps.length, horizontal: true, isRtl: rtl, getScrollElement: () => listRef.current, estimateSize: () => width + FILM_GAP, getItemKey: (i) => steps[i]?.step.id ?? i, overscan: 2, paddingStart: 4, paddingEnd: 4 })
  useEffect(() => { virtualizer.measure() }, [virtualizer, width])
  useEffect(() => { if (index >= 0 && index < steps.length) virtualizer.scrollToIndex(index, { align: 'center' }) }, [virtualizer, index, steps.length, width])
  return (
    <div ref={listRef} className="aiws-film" role="listbox" aria-orientation="horizontal" aria-label={t('aiworkspace.presentation.thumb.list')} data-testid={testId} style={{ height: height + 12 }}>
      <div className="aiws-film-track" style={{ width: virtualizer.getTotalSize() }}>
        {virtualizer.getVirtualItems().map((item) => {
          const step = steps[item.index]
          if (!step) return null
          const on = item.index === index
          const label = t('aiworkspace.presentation.thumb.step', { n: item.index + 1, title: step.title, kind: kind(step) })
          return (
            <button key={item.key} type="button" role="option" aria-selected={on} aria-label={label} title={step.title} tabIndex={on ? 0 : -1} disabled={disabled} className={`aiws-film-item${on ? ' is-on' : ''}`}
              data-testid={`${testId}-${step.step.id}`} style={{ width, insetInlineStart: item.start }} onClick={() => onPick(step)}>
              <StepPicture pictures={pictures} step={step} stage={stage} />
              <span className="aiws-film-n" aria-hidden="true">{item.index + 1}</span>
            </button>
          )
        })}
      </div>
    </div>
  )
}

/** Every step of the path as a list to jump from (B5: usable without any picture). */
export function StepList({ pictures, steps, index, stage, disabled, onPick, itemTestId, testId, className }: {
  pictures: StepPictures; steps: ResolvedStep[]; index: number; stage: StageSize; disabled: boolean; onPick: (step: ResolvedStep) => void; itemTestId: (id: string) => string; testId: string; className: string
}) {
  const { t } = useAiwsText()
  const kind = useStepKind()
  const listRef = useRef<HTMLDivElement>(null)
  // eslint-disable-next-line react-hooks/incompatible-library -- TanStack Virtual returns unstable functions by design; nothing here is memoised on them.
  const virtualizer = useVirtualizer({ count: steps.length, getScrollElement: () => listRef.current, estimateSize: () => 60, getItemKey: (i) => steps[i]?.step.id ?? i, overscan: 4 })
  useEffect(() => { if (index >= 0 && index < steps.length) virtualizer.scrollToIndex(index, { align: 'auto' }) }, [virtualizer, index, steps.length])
  const onKey = (event: React.KeyboardEvent<HTMLDivElement>) => {
    const items = [...event.currentTarget.querySelectorAll<HTMLButtonElement>('button')]
    const at = items.indexOf(document.activeElement as HTMLButtonElement)
    const to = event.key === 'ArrowDown' ? at + 1 : event.key === 'ArrowUp' ? at - 1 : null
    if (to === null || at < 0) return
    event.preventDefault()
    items[Math.max(0, Math.min(items.length - 1, to))]?.focus()
  }
  return (
    <div ref={listRef} className={className} role="listbox" aria-label={t('aiworkspace.presentation.thumb.list')} data-testid={testId} onKeyDown={onKey}>
      <div className="aiws-step-list" style={{ height: virtualizer.getTotalSize() }}>
        {virtualizer.getVirtualItems().map((item) => {
          const step = steps[item.index]
          if (!step) return null
          const on = item.index === index
          return (
            <button key={item.key} type="button" role="option" aria-selected={on} autoFocus={on} disabled={disabled} className={`aiws-show-step${on ? ' is-current' : ''}`} data-testid={itemTestId(step.step.id)}
              style={{ top: item.start }} onClick={() => onPick(step)}>
              <span className="aiws-show-step-n">{item.index + 1}</span>
              <StepPicture pictures={pictures} step={step} stage={stage} />
              <span className="aiws-show-step-title"><bdi>{step.title}</bdi><small className="aiws-muted">{kind(step)}</small></span>
            </button>
          )
        })}
      </div>
    </div>
  )
}
