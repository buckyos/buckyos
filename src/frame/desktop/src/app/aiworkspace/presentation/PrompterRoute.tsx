/* The prompter (第三期规划 §11.1, §11.2): the page a prompter link opens — `/workspace/<id>/show/<show>#k=<token>` — in any
 * browser, before and without the Desktop's login. It shows the current step's title and notes (large, adjustable),
 * the next step, the step list and the elapsed time, and sends commands (previous, next, jump, black, back to the
 * step). It only shows what the stage published; it never computes the show itself. On a large screen that can read
 * the workspace (signed in on this machine), the current step's picture is rendered read-only behind the panel; a
 * phone gets the panel only. The token is the only credential: it can command, watch and read notes of this show,
 * and dies with it. */

import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useParams } from 'react-router-dom'
import '../aiworkspace.css'
import { AiwsClient, ServiceFailure } from '../api/client'
import { OnlineWorkspaceSession } from '../api/session'
import { prompterCall, resolveTransport, TransportError } from '../api/transport'
import type { KeyedContent, Result, ShowCommand, ShowNotes, ShowPathPayload, ShowState, ShowWatch } from '../api/types'
import { loadCore } from '../api/wasm'
import { aiwsT } from '../i18n'
import { StoreContext, useOutlineVersion, WorkspaceUiContext, type WorkspaceUi } from '../state/hooks'
import { WorkspaceStore } from '../state/store'
import { BlockHost } from '../ui/blocks/BlockHost'
import { registerDefaultBlocks } from '../ui/blocks/registerAll'
import { useAiwsText } from '../useAiwsText'
import { clockText } from './clock'
import { command } from './controller'
import { playable, resolveSteps, fitStage } from './model'
import { PrompterPanel, type PrompterAction } from './PrompterPanel'
import { StageCanvas } from './StageCanvas'
import './presentation.css'
import './live.css'

const WATCH_MS = 25_000
/** A screen at least this wide (CSS px) may show the picture behind the panel. */
const LARGE_SCREEN = 1100

function tokenOf(hash: string): string | null {
  const k = new URLSearchParams(hash.replace(/^#/, '')).get('k')
  return k && /^pt_[a-z2-7]{26}$/.test(k) ? k : null
}

async function call<T>(method: string, params: Record<string, unknown>, token: string, signal?: AbortSignal): Promise<T> {
  const result = await prompterCall<Result<T>>(method, params, token, signal)
  if (result && result.ok) return result as T
  throw new ServiceFailure(result?.error ?? { code: 'UNKNOWN', detail: 'malformed response' })
}

function ended(error: unknown): boolean {
  return error instanceof ServiceFailure && error.code === 'NOT_FOUND'
}

export function PrompterRoute() {
  const { workspaceId = '', showId = '' } = useParams()
  const { t } = useAiwsText()
  const [token] = useState(() => tokenOf(window.location.hash))
  if (!token) {
    return (
      <div className="aiws-root aiws-prompter aiws-live-theme cp-theme-dark" data-testid="aiws-prompter">
        <div className="aiws-prompter-ended" data-testid="aiws-prompter-invalid"><b>{t('aiworkspace.presentation.prompter.invalidTitle')}</b><span className="aiws-muted">{t('aiworkspace.presentation.prompter.invalidDetail')}</span></div>
      </div>
    )
  }
  return <Prompter workspaceId={workspaceId} showId={showId} token={token} />
}

function Prompter({ workspaceId, showId, token }: { workspaceId: string; showId: string; token: string }) {
  const { t } = useAiwsText()
  const params = useMemo(() => ({ workspace_id: workspaceId, show_id: showId }), [workspaceId, showId])
  const [notes, setNotes] = useState<ShowNotes | null>(null)
  const [state, setState] = useState<ShowState | null>(null)
  const [over, setOver] = useState(false)
  const [trouble, setTrouble] = useState<string | null>(null)
  const [now, setNow] = useState(() => Date.now())
  const seq = useRef(0)

  useEffect(() => {
    let live = true
    call<ShowNotes>('show.notes', params, token).then((n) => { if (live) setNotes(n) }, (error: unknown) => { if (live) { if (ended(error)) setOver(true); else setTrouble(String(error instanceof Error ? error.message : error)) } })
    return () => { live = false }
  }, [params, token])

  // the newest state, by long polling
  useEffect(() => {
    let live = true
    const abort = new AbortController()
    void (async () => {
      let backoff = 500
      while (live) {
        try {
          const page = await call<ShowWatch>('show.watch', { ...params, after_seq: seq.current, timeout_ms: WATCH_MS }, token, abort.signal)
          backoff = 500
          setTrouble(null)
          if (page.seq > seq.current && 'step_id' in page.state) { seq.current = page.seq; setState(page.state as ShowState) }
        } catch (error) {
          if (!live) return
          if (ended(error)) { setOver(true); return }
          if (!(error instanceof TransportError) && !(error instanceof ServiceFailure)) throw error
          setTrouble(aiwsT('aiworkspace.presentation.prompter.reconnecting'))
          await new Promise((resolve) => window.setTimeout(resolve, backoff))
          backoff = Math.min(backoff * 2, 8000)
        }
      }
    })()
    return () => { live = false; abort.abort() }
  }, [params, token])

  useEffect(() => { const t = window.setInterval(() => setNow(Date.now()), 1000); return () => window.clearInterval(t) }, [])

  const send = useCallback((cmd: ShowCommand) => {
    void call<{ cursor: number }>('show.command', { ...params, command: cmd }, token).catch((error: unknown) => { if (ended(error)) setOver(true); else setTrouble(t('aiworkspace.presentation.prompter.commandFailed')) })
  }, [params, token, t])

  const act = useCallback((action: PrompterAction) => send(command(action)), [send])
  const goto = useCallback((stepId: string) => send(command('goto', { step_id: stepId })), [send])

  const large = typeof window !== 'undefined' && Math.min(window.innerWidth, window.screen?.width ?? window.innerWidth) >= LARGE_SCREEN
  if (over) {
    return (
      <div className="aiws-root aiws-prompter aiws-live-theme cp-theme-dark" data-testid="aiws-prompter">
        <div className="aiws-prompter-ended" data-testid="aiws-prompter-ended"><b>{t('aiworkspace.presentation.prompter.endedTitle')}</b><span className="aiws-muted">{t('aiworkspace.presentation.prompter.endedDetail')}</span></div>
      </div>
    )
  }
  const steps = (notes?.steps ?? []).filter((s) => s.enabled && !s.missing)
  const currentId = state?.step_id ?? null
  const current = notes?.steps.find((s) => s.id === currentId) ?? null
  const position = state ? state.index : -1
  const next = position >= 0 ? steps[position + 1] ?? null : null
  const started = state ? Date.parse(state.started_at) : NaN
  return (
    <div className={`aiws-root aiws-prompter aiws-live-theme cp-theme-dark${large ? ' has-stage' : ''}`} data-testid="aiws-prompter" data-step={currentId ?? undefined} data-index={position}>
      {large && state && <PrompterStage workspaceId={workspaceId} state={state} />}
      <PrompterPanel onAction={act} onGoto={goto} view={{
        stepId: currentId, title: current?.title ?? (state ? '' : t('aiworkspace.presentation.prompter.waiting')), index: position, count: state?.count ?? 0,
        clock: Number.isFinite(started) ? clockText(now - started) : '', notes: notes ? current?.notes ?? null : undefined,
        next: next ? t('aiworkspace.presentation.show.nextStep', { title: next.title ?? '' }) : state ? t('aiworkspace.presentation.prompter.lastStep') : '',
        black: state?.black ?? false, free: state?.free ?? false, idle: !state, notices: trouble ? [trouble] : [], steps: steps.map((s) => ({ id: s.id, title: s.title ?? '' })),
      }} />
    </div>
  )
}

/** The current step's picture behind the panel, when this browser may read the workspace (§11.2). */
function PrompterStage({ workspaceId, state }: { workspaceId: string; state: ShowState }) {
  const [store, setStore] = useState<WorkspaceStore | null>(null)
  useEffect(() => {
    let live = true
    let opened: WorkspaceStore | null = null
    const availability = resolveTransport()
    if (!availability.ok) return
    void (async () => {
      try {
        registerDefaultBlocks()
        const client = new AiwsClient(availability.transport)
        const [core, session] = await Promise.all([loadCore(), OnlineWorkspaceSession.open(client, workspaceId)])
        opened = new WorkspaceStore(session, core)
        await opened.outline.reload()
        if (live) setStore(opened)
        else void opened.dispose()
      } catch {
        // not signed in here, or no access: the panel alone
      }
    })()
    return () => { live = false; if (opened) void opened.dispose() }
  }, [workspaceId])
  if (!store) return null
  return (
    <StoreContext.Provider value={store}>
      <PrompterUi store={store}><PassiveStage store={store} state={state} /></PrompterUi>
    </StoreContext.Provider>
  )
}

function PrompterUi({ store, children }: { store: WorkspaceStore; children: React.ReactNode }) {
  const outlineVersion = useOutlineVersion()
  const ui = useMemo<WorkspaceUi>(() => {
    const entities = store.outline.all()
    return {
      entities, byId: new Map(entities.map((e) => [e.entity_id, e])), annotations: [], openEntity: () => undefined, annotate: null,
      activeAnnotation: null, setActiveAnnotation: () => undefined, annotationFilter: null, showAnnotations: () => undefined,
      renderCell: (cellId, depth) => <BlockHost cellId={cellId} mode="view" view="source" depth={depth} />,
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- outlineVersion is the invalidation signal
  }, [store, outlineVersion])
  return <WorkspaceUiContext.Provider value={ui}>{children}</WorkspaceUiContext.Provider>
}

function PassiveStage({ store, state }: { store: WorkspaceStore; state: ShowState }) {
  const outlineVersion = useOutlineVersion()
  const [path, setPath] = useState<ShowPathPayload | null>(null)
  useEffect(() => {
    let live = true
    store.session.read<KeyedContent<ShowPathPayload>>(state.path_id).then((r) => { if (live) setPath(r.content.payload) }, () => undefined)
    return () => { live = false }
  }, [store, state.path_id])
  const steps = useMemo(() => (path ? playable(resolveSteps(store.outline, path)) : []),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- outlineVersion is the invalidation signal
    [path, store, outlineVersion])
  const index = steps.findIndex((s) => s.step.id === state.step_id)
  const current = steps[index] ?? null
  const ref = useRef<HTMLDivElement>(null)
  const [nonce, setNonce] = useState(0)
  const [seen, setSeen] = useState<string | null>(null)
  if (current && seen !== current.step.id) { setSeen(current.step.id); setNonce(nonce + 1) }
  if (!path || !current) return null
  const pointer = state.pointer
  return (
    <div ref={ref} className="aiws-prompter-stage" data-testid="aiws-prompter-stage">
      <StageCanvas passive stage={path.stage} background={path.background} current={current} next={steps[index + 1] ?? null} transition="cut" nonce={nonce} free={false} black={state.black}
        overMask={pointer ? <PrompterPointer pointer={pointer} stage={path.stage} /> : null} />
    </div>
  )
}

function PrompterPointer({ pointer, stage }: { pointer: { x: number; y: number }; stage: { w: number; h: number } }) {
  const [size, setSize] = useState({ w: window.innerWidth, h: window.innerHeight })
  useEffect(() => {
    const onResize = () => setSize({ w: window.innerWidth, h: window.innerHeight })
    window.addEventListener('resize', onResize)
    return () => window.removeEventListener('resize', onResize)
  }, [])
  const s = fitStage({ x: 0, y: 0, w: size.w, h: size.h }, stage)
  return <div className="aiws-prompter-pointer" style={{ left: s.x + pointer.x * s.w, top: s.y + pointer.y * s.h }} />
}
