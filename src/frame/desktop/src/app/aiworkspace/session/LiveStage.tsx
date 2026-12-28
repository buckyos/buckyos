/* The stage of a session (第四期规划 §5.1, §5.2, §6.1): the run Workspace's current step as the service confirmed it,
 * for every terminal. The terminal that controls the room browses, points and writes on it — the pointer and the free
 * camera are samples on the time line, a finished stroke is an ink Block of the run Workspace (so a late joiner and the
 * replay see it); a follower's camera goes where the presenter's goes; reactions fly over it. Nothing here decides the
 * stage. */

import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { randomId } from '../api/ids'
import type { CellPayload, Operation, ShowPathPayload } from '../api/types'
import { encodeStroke } from '../ink/model'
import { fitStage, worldOf, type ResolvedStep } from '../presentation/model'
import { InkLayer, PointerLayer, type InkStroke, type MarkTool } from '../presentation/overlays'
import { StageCanvas } from '../presentation/StageCanvas'
import { useTarget } from '../presentation/useTarget'
import { useAiwsText } from '../useAiwsText'
import type { WorkspaceStore } from '../state/store'
import type { Camera } from '../ui/canvas/render/camera'
import type { SessionChannel } from './channel'
import { useSession } from './context'
import type { FlyingReaction, RoomSnapshot } from './room'
import { stepOf } from './steps'

const POINTER_MS = 100
const CAMERA_MS = 200

export interface LiveStageProps {
  store: WorkspaceStore
  path: ShowPathPayload
  steps: ResolvedStep[]
  snap: RoomSnapshot
  channel: SessionChannel | null
  /** This terminal controls the room: its camera, pointer and pen are everyone's. */
  presenter: boolean
  /** Someone else browsing on their own. */
  free?: boolean
  onFree?: () => void
  /** Bumped to fly back to the presenter's view. */
  back?: number
  tool?: MarkTool
  inkColor?: string
  /** A click while giving position feedback: the world point of the Surface on stage. */
  onPick?: (p: { surfaceId: string; x: number; y: number }) => void
  editing?: string | null
  onEditingChange?: (id: string | null) => void
  /** The Surface on stage and its camera (feedback markers, the board). */
  onCamera?: (camera: Camera, surfaceId: string) => void
  pure?: boolean
  /** A public display: nobody moves the picture. */
  still?: boolean
}

export function LiveStage(props: LiveStageProps) {
  const { store, path, steps, snap, channel, presenter, free = false, back = 0, tool = 'none' } = props
  const index = stepOf(steps, snap.stage)
  const current = steps[index] ?? null
  const next = steps[index + 1] ?? null
  const rootRef = useRef<HTMLDivElement>(null)
  const [onStage, setOnStage] = useState<{ camera: Camera; surfaceId: string } | null>(null)
  const target = useTarget(store, current)
  // read ahead: the next step's page has its colour the moment it is on stage
  useTarget(store, next)
  const lastPointer = useRef(0)
  const lastWait = useRef(0)
  const lastCamera = useRef(0)
  const stageFree = snap.stage.free === true
  const drives = useRef(presenter)
  useLayoutEffect(() => { drives.current = presenter })
  // the presenter browsing: its camera is sampled while free, and once more when it comes to rest
  useEffect(() => {
    if (!presenter || !stageFree || !onStage || !channel) return
    const { camera, surfaceId } = onStage
    let sent = ''
    const sample = (rest: boolean) => {
      const now = performance.now()
      const el = rootRef.current
      if (!el || (!rest && now - lastCamera.current < CAMERA_MS)) return
      const s = fitStage({ x: 0, y: 0, w: el.clientWidth, h: el.clientHeight }, path.stage)
      const { x, y, w, h } = worldOf(s, camera.viewport)
      const key = `${x},${y},${w},${h}`
      if (key === sent) return
      sent = key
      lastCamera.current = now
      void channel.call('session.sample', { kind: 'camera', data: { surface_id: surfaceId, rect: { x, y, w, h } }, t_rel_ms: channel.tRel() }).catch(() => undefined)
    }
    const offChange = camera.onChange(() => sample(false))
    const offSettle = camera.onSettle(() => sample(true))
    return () => { offChange(); offSettle() }
  }, [presenter, stageFree, onStage, channel, path.stage])

  const sendPointer = (p: { x: number; y: number } | null) => {
    if (!channel) return
    lastPointer.current = performance.now()
    const el = rootRef.current
    let data: { x: number; y: number } | null = null
    if (p && el) {
      const s = fitStage({ x: 0, y: 0, w: el.clientWidth, h: el.clientHeight }, path.stage)
      data = { x: Math.max(0, Math.min(1, (p.x - s.x) / s.w)), y: Math.max(0, Math.min(1, (p.y - s.y) / s.h)) }
    }
    void channel.call('session.sample', { kind: 'pointer', data, t_rel_ms: channel.tRel() }).catch(() => undefined)
  }
  const onPointer = (p: { x: number; y: number } | null) => {
    if (!channel) return
    window.clearTimeout(lastWait.current)
    const wait = lastPointer.current + POINTER_MS - performance.now()
    if (p && wait > 0) { lastWait.current = window.setTimeout(() => sendPointer(p), wait); return }
    sendPointer(p)
  }
  // the pointer leaves everyone's stage with the tool; a terminal that lost the control sends nothing any more
  const pointing = presenter && tool === 'pointer'
  useEffect(() => {
    if (!pointing || !channel) return
    return () => {
      window.clearTimeout(lastWait.current)
      if (drives.current) void channel.call('session.sample', { kind: 'pointer', data: null }).catch(() => undefined)
    }
  }, [pointing, channel])

  const board = useBoard(store)

  // feedback: a click at a world point of the Surface on stage
  const pick = (event: React.PointerEvent) => {
    if (!props.onPick || !onStage) return
    const r = rootRef.current?.getBoundingClientRect()
    const p = onStage.camera.toWorld(event.clientX - (r?.left ?? 0), event.clientY - (r?.top ?? 0))
    props.onPick({ surfaceId: onStage.surfaceId, x: p.x, y: p.y })
  }

  const follow = !presenter && !free && stageFree ? snap.camera : null
  const nonce = (snap.stage.nonce ?? 0) * 1000 + back
  const black = snap.stage.black === true
  const pointer = presenter ? null : snap.pointer
  const { t } = useAiwsText()
  const reactions = props.pure ? [] : snap.reactions
  return (
    <div ref={rootRef} className="aiws-session-stage" data-testid="aiws-session-stage" data-step={current?.step.id} data-index={index} data-black={black ? 'true' : undefined}
      data-free={stageFree ? 'true' : undefined} data-following={!presenter && !free ? 'true' : undefined}>
      {current ? (
        <StageCanvas stage={path.stage} background={path.background} pageBackground={target?.background} current={current} next={next} transition={free ? 'fly' : snap.stage.transition ?? 'fade'} nonce={nonce}
          free={presenter ? stageFree : free || stageFree} black={black} onFree={props.onFree} still={props.still}
          follow={follow} editing={props.editing ?? null} onEditingChange={props.onEditingChange}
          onCamera={(camera, surfaceId) => { setOnStage((prev) => (prev?.camera === camera ? prev : { camera, surfaceId })); props.onCamera?.(camera, surfaceId) }}
          underMask={presenter || board.strokes.length > 0 ? <InkLayer camera={onStage?.camera ?? null} surfaceId={onStage?.surfaceId ?? null} tool={presenter && !black ? tool : 'none'} color={props.inkColor ?? '#ef4444'} width={4} strokes={board.strokes} onStrokes={board.onStrokes} /> : null}
          overMask={<>
            {presenter && <PointerLayer active={pointing && !black} onMove={onPointer} />}
            {pointer && <StagePointer pointer={pointer} stage={path.stage} />}
            {props.onPick && !black && <div className="aiws-session-pick" data-testid="aiws-session-pick" onPointerDown={pick} />}
            <ReactionLayer reactions={reactions} camera={onStage?.camera ?? null} surfaceId={onStage?.surfaceId ?? null} />
          </>} />
      ) : (
        <div className="aiws-session-empty aiws-muted" data-testid="aiws-session-empty">{t('aiworkspace.session.stage.noSteps')}</div>
      )}
      <SpeakingBadge speaking={snap.speaking} />
      {board.unsaved.length > 0 && (
        <div className="aiws-session-board-problem aiws-live-float" role="alert" data-testid="aiws-session-board-problem">
          <span>{t('aiworkspace.session.stage.inkNotSaved')}</span>
          <button type="button" data-testid="aiws-session-board-retry" onClick={board.retry}>{t('aiworkspace.common.retry')}</button>
          <button type="button" onClick={board.discard}>{t('aiworkspace.session.stage.inkDiscard')}</button>
        </div>
      )}
    </div>
  )
}

/** The board of a class: a finished stroke becomes ink Blocks of the run Workspace in one commit, and the copy drawn
 * here goes when they are in. One that was not accepted stays visible here and is named, until it is sent again. */
function useBoard(store: WorkspaceStore) {
  const [strokes, setStrokes] = useState<InkStroke[]>([])
  const [unsaved, setUnsaved] = useState<string[]>([])
  // what was sent for a stroke, and its key while nobody knows how that came out: sent again as it was, never twice
  const sent = useRef(new Map<string, { operations: Operation[]; unknownKey: string | null }>())
  const send = useCallback(async (stroke: InkStroke) => {
    let job = sent.current.get(stroke.id)
    if (!job) {
      const segments = encodeStroke(stroke.points, { color: stroke.color, width: stroke.width, pressure: stroke.points.some((p) => p.p !== undefined) }, randomId('k'))
      let after = store.outline.childrenOf(stroke.surfaceId).at(-1)?.order_key ?? undefined
      const operations: Operation[] = segments.map((s) => {
        after = store.core.order_key_between(after, undefined)
        const payload: CellPayload = { view: { type: 'ink', version: 1 }, config: s.config as unknown as CellPayload['config'] }
        return { op: 'entity.create', entity_id: randomId('c'), type_id: 'buckyos.cell', parent_id: stroke.surfaceId, order_key: after, placement: s.rect, payload: payload as unknown as Record<string, never> }
      })
      job = { operations, unknownKey: null }
      sent.current.set(stroke.id, job)
    }
    setUnsaved((ids) => ids.filter((id) => id !== stroke.id))
    const options = { editId: `board:${stroke.id}`, label: 'board', operations: job.operations, undoable: false }
    const outcome = await (job.unknownKey ? store.retry(options, job.unknownKey) : store.submit(options))
    if (outcome.status === 'accepted' || outcome.status === 'saved_locally') {
      sent.current.delete(stroke.id)
      setStrokes((list) => list.filter((s) => s.id !== stroke.id))
      return
    }
    job.unknownKey = outcome.status === 'unknown' && outcome.idempotency_key ? outcome.idempotency_key : null
    setUnsaved((ids) => [...ids, stroke.id])
  }, [store])
  const onStrokes = useCallback((next: InkStroke[]) => {
    setStrokes(next)
    for (const stroke of next) if (!strokes.some((o) => o.id === stroke.id)) void send(stroke)
  }, [strokes, send])
  const retry = () => { for (const stroke of strokes) if (unsaved.includes(stroke.id)) void send(stroke) }
  const discard = () => {
    for (const id of unsaved) sent.current.delete(id)
    setStrokes((list) => list.filter((s) => !unsaved.includes(s.id)))
    setUnsaved([])
  }
  return { strokes, unsaved, onStrokes, retry, discard }
}

/** Who is speaking (多人发言 §4.8, Q8): in a corner of the stage, not for the presenter's own voice; without names
 * where the room shows none. */
function SpeakingBadge({ speaking }: { speaking: Record<string, string> }) {
  const { t } = useAiwsText()
  const session = useSession()
  const others = Object.entries(speaking).filter(([who]) => who !== session?.info.presenter)
  if (others.length === 0) return null
  const named = session?.info.show_names !== false && others.every(([, name]) => name)
  return (
    <div className="aiws-session-speaking" role="status" data-testid="aiws-session-speaking" data-count={others.length}>
      <span className="aiws-session-speaking-dot" aria-hidden="true" />
      {named ? t('aiworkspace.session.voice.speakingNames', { names: others.map(([, name]) => name).join(', ') }) : t('aiworkspace.session.voice.speakingSomeone')}
    </div>
  )
}

/** The presenter's pointer on a follower's stage (stage coordinates, fitted into the box it is drawn in). */
function StagePointer({ pointer, stage }: { pointer: { x: number; y: number }; stage: { w: number; h: number } }) {
  const ref = useRef<HTMLDivElement>(null)
  const [size, setSize] = useState<{ w: number; h: number } | null>(null)
  useLayoutEffect(() => {
    const box = ref.current
    if (!box) return
    const observer = new ResizeObserver(() => setSize({ w: box.clientWidth, h: box.clientHeight }))
    observer.observe(box)
    return () => observer.disconnect()
  }, [])
  const s = size ? fitStage({ x: 0, y: 0, w: size.w, h: size.h }, stage) : null
  return (
    <div ref={ref} className="aiws-session-pointer-box" aria-hidden="true">
      {s && <div className="aiws-session-pointer" data-testid="aiws-session-pointer" style={{ left: s.x + pointer.x * s.w, top: s.y + pointer.y * s.h }} />}
    </div>
  )
}

/** Reactions over the stage (§5.2): comments fly across the top band, position feedback appears where it was given, or
 * in the corner when that place is not in view. */
function ReactionLayer({ reactions, camera, surfaceId }: { reactions: RoomSnapshot['reactions']; camera: Camera | null; surfaceId: string | null }) {
  const named = useSession()?.info.show_names !== false
  const [, setTick] = useState(0)
  useEffect(() => camera?.onChange(() => setTick((n) => n + 1)), [camera])
  return (
    <div className="aiws-session-reactions" aria-hidden="true">
      {reactions.map((r) => <Flying key={r.id} r={r} named={named} at={camera && r.surfaceId === surfaceId && r.x !== undefined && r.y !== undefined ? camera.toScreen(r.x, r.y) : null} />)}
    </div>
  )
}

function Flying({ r, named, at }: { r: FlyingReaction; named: boolean; at: { x: number; y: number } | null }) {
  // it has been in the air since it was given, not since it is shown here
  const [delay] = useState(() => `${-Math.max(0, Math.round(performance.now() - r.at))}ms`)
  if (r.kind === 'danmaku') {
    return <div className="aiws-session-danmaku" data-testid="aiws-session-danmaku" style={{ top: `${6 + (r.id % 6) * 7}%`, animationDelay: delay }}>{named && r.name ? <b>{r.name}</b> : null}<bdi>{r.text}</bdi></div>
  }
  if (at) return <div className="aiws-session-feedback" data-testid="aiws-session-feedback" style={{ left: at.x, top: at.y, animationDelay: delay }}>{r.symbol ?? '●'}</div>
  return <div className="aiws-session-feedback is-corner" data-testid="aiws-session-feedback" style={{ animationDelay: delay }}>{r.symbol ?? '●'}{r.text ? ` ${r.text}` : ''}</div>
}
