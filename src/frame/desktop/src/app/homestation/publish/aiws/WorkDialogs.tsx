import { ChevronLeft, ChevronRight, ExternalLink, FileText, Layers, LayoutDashboard, Loader2, Shapes } from 'lucide-react'
import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { usePreviewThumbnail } from '../../../../components/preview/thumbnail'
import type { WindowDialogControls } from '../../../../desktop/windows/dialogs'
import { useI18n } from '../../../../i18n/provider'
import { formatDateTime } from '../../datamodel/format'
import type { HomeStationStore } from '../../store/types'
import { EmptyState, ErrorState, ListSkeleton } from '../../ui/primitives'
import { connectAiws, makeWorkCard, NoWorkPage, type AiwsCanvas, type AiwsClient, type AiwsModule, type AiwsWorkCard, type AiwsWorkItem, type AiwsWorkRef, type MakePhase } from './source'

type Connected = { aiws: AiwsModule; client: AiwsClient }

type Listing =
  | { state: 'loading' }
  | { state: 'unavailable' }
  | { state: 'error' }
  | { state: 'ready'; source: Connected; items: AiwsWorkItem[] }

/** The caller's workspaces through the AI Workspace service; `attempt` reloads. */
function useWorkList(attempt: number): Listing {
  const [loaded, setLoaded] = useState<{ attempt: number; listing: Listing } | null>(null)
  useEffect(() => {
    let live = true
    connectAiws()
      .then(async (source): Promise<Listing> => (source ? { state: 'ready', source, items: await source.aiws.listWorks(source.client) } : { state: 'unavailable' }))
      .then((listing) => { if (live) setLoaded({ attempt, listing }) }, () => { if (live) setLoaded({ attempt, listing: { state: 'error' } }) })
    return () => { live = false }
  }, [attempt])
  return loaded?.attempt === attempt ? loaded.listing : { state: 'loading' }
}

/** The box of `.hs-aiws-thumb`, in CSS px. */
const THUMB_EDGE = 48

/** A workspace's cover in its row: the Pipeline's still of the icon's size (320), not the whole picture. */
function CoverThumb({ source, item }: { source: Connected; item: AiwsWorkItem }) {
  const cover = item.cover
  const ref = useMemo(() => (cover ? source.aiws.coverSource(source.client, item.workspaceId, cover) : null), [source, item.workspaceId, cover])
  const thumb = usePreviewThumbnail(ref, { width: THUMB_EDGE, height: THUMB_EDGE })
  return (
    <span className="hs-aiws-thumb" aria-hidden="true">
      {thumb.status === 'ready' ? <img src={thumb.thumbnail.url} alt="" draggable={false} data-thumb={thumb.thumbnail.via} /> : <LayoutDashboard size={20} />}
    </span>
  )
}

function Row({ icon, title, meta, onClick, testId, chevron = true }: { icon: ReactNode; title: string; meta?: string; onClick: () => void; testId: string; chevron?: boolean }) {
  return (
    <li>
      <button type="button" className="hs-aiws-row" onClick={onClick} data-testid={testId}>
        {icon}
        <span className="min-w-0 flex-1">
          <span className="block truncate text-[15px] font-semibold leading-[22px]">{title}</span>
          {meta ? <span className="block truncate text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>{meta}</span> : null}
        </span>
        {chevron ? <ChevronRight size={18} style={{ color: 'var(--cp-muted)' }} aria-hidden="true" /> : null}
      </button>
    </li>
  )
}

/** The list of workspaces with a search once there are many; `onPick` gets the one tapped. */
function WorkList({ listing, onRetry, onPick }: { listing: Listing; onRetry: () => void; onPick: (item: AiwsWorkItem, source: Connected) => void }) {
  const { t, locale } = useI18n()
  const [query, setQuery] = useState('')
  if (listing.state === 'loading') return <ListSkeleton rows={2} />
  if (listing.state === 'unavailable') return <p className="hs-aiws-note" role="status" data-testid="hs-aiws-unavailable">{t('homestation.aiws.unavailable', 'AI Workspace can’t be reached from here.')}</p>
  if (listing.state === 'error') return <ErrorState onRetry={onRetry} body={t('homestation.aiws.loadFailed', 'Your workspaces couldn’t be loaded. Nothing was changed.')} />
  if (listing.items.length === 0) return <EmptyState icon={<LayoutDashboard size={28} />} title={t('homestation.aiws.empty', 'You don’t have any AI workspaces yet.')} />
  const needle = query.trim().toLocaleLowerCase()
  const shown = needle ? listing.items.filter((item) => item.title.toLocaleLowerCase().includes(needle)) : listing.items
  return (
    <>
      {listing.items.length > 6 ? (
        <input className="hs-input mb-2" type="search" value={query} onChange={(event) => setQuery(event.target.value)} placeholder={t('homestation.aiws.search', 'Search workspaces')} aria-label={t('homestation.aiws.search', 'Search workspaces')} data-testid="hs-aiws-search" />
      ) : null}
      <ul className="hs-aiws-list" data-testid="hs-aiws-works">
        {shown.map((item) => (
          <Row key={item.workspaceId} icon={<CoverThumb source={listing.source} item={item} />} title={item.title}
            meta={item.updatedAt ? t('homestation.aiws.updated', 'Updated {{time}}', { time: formatDateTime(Date.parse(item.updatedAt), locale) }) : undefined}
            onClick={() => onPick(item, listing.source)} testId="hs-aiws-work" />
        ))}
      </ul>
      {shown.length === 0 ? <p className="hs-aiws-note">{t('homestation.aiws.noMatch', 'No workspace matches.')}</p> : null}
    </>
  )
}

function BackRow({ title, onBack }: { title: string; onBack: () => void }) {
  const { t } = useI18n()
  return (
    <div className="mb-2 flex min-w-0 items-center gap-1">
      <button type="button" className="hs-icon-btn" onClick={onBack} aria-label={t('common.back', 'Back')} title={t('common.back', 'Back')} data-testid="hs-aiws-back"><ChevronLeft size={20} /></button>
      <span className="min-w-0 truncate text-[15px] font-semibold">{title}</span>
    </div>
  )
}

const PHASE_TEXT: Record<MakePhase, [string, string]> = {
  meta: ['homestation.aiws.phase.meta', 'Reading the workspace…'],
  cover: ['homestation.aiws.phase.cover', 'Fetching the workspace cover…'],
  snapshot: ['homestation.aiws.phase.snapshot', 'Taking a picture of the canvas for the cover…'],
  upload: ['homestation.aiws.phase.upload', 'Saving the cover…'],
}

type Making = { state: 'working'; phase: MakePhase } | { state: 'noPage' } | { state: 'failed' }

/** Makes the card of `workRef` and hands it to `onDone`; the cover can be skipped while it is being made. */
export function MakeCard({ source, workRef, store, onDone, onBack }: { source: Connected | null; workRef: AiwsWorkRef; store: HomeStationStore; onDone: (card: AiwsWorkCard | null) => void; onBack?: () => void }) {
  const { t } = useI18n()
  const [attempt, setAttempt] = useState(0)
  const [made, setMade] = useState<{ attempt: number; making: Making } | null>(null)
  const making: Making = made?.attempt === attempt ? made.making : { state: 'working', phase: 'meta' }
  const skip = useRef<AbortController | null>(null)
  const done = useRef(onDone)
  useEffect(() => { done.current = onDone })
  useEffect(() => {
    let live = true
    const controller = new AbortController()
    skip.current = controller
    void (async () => {
      const connected = source ?? await connectAiws()
      if (!connected) throw new Error('unavailable')
      return makeWorkCard(connected, workRef, store, controller.signal, (phase) => { if (live) setMade({ attempt, making: { state: 'working', phase } }) })
    })().then((card) => { if (live) done.current(card) }, (error: unknown) => { if (live) setMade({ attempt, making: { state: error instanceof NoWorkPage ? 'noPage' : 'failed' } }) })
    return () => {
      live = false
      controller.abort()
    }
  }, [source, workRef, store, attempt])

  if (making.state !== 'working') {
    return (
      <div className="space-y-4" role="alert" data-testid="hs-aiws-make-failed">
        <p className="text-[15px] leading-[22px]">{making.state === 'noPage' ? t('homestation.aiws.noPage', 'This workspace has no address that can be shared.') : t('homestation.aiws.makeFailed', 'The card couldn’t be made: AI Workspace didn’t answer.')}</p>
        <div className="flex flex-wrap justify-end gap-2">
          {onBack ? <button type="button" className="hs-btn" onClick={onBack}>{t('common.back', 'Back')}</button> : <button type="button" className="hs-btn" onClick={() => done.current(null)}>{t('homestation.aiws.continueWithout', 'Continue without it')}</button>}
          {making.state === 'failed' ? <button type="button" className="hs-btn is-primary" onClick={() => setAttempt((n) => n + 1)}>{t('common.retry', 'Retry')}</button> : null}
        </div>
      </div>
    )
  }
  const [key, fallback] = PHASE_TEXT[making.phase]
  return (
    <div className="space-y-4" data-testid="hs-aiws-making" data-phase={making.phase}>
      <p className="flex items-center gap-3 text-[15px] leading-[22px]" role="status">
        <Loader2 size={18} className="flex-shrink-0 animate-spin" style={{ color: 'var(--cp-muted)' }} aria-hidden="true" />
        {t(key, fallback)}
      </p>
      {making.phase !== 'meta' ? (
        <div className="flex justify-end">
          <button type="button" className="hs-btn" onClick={() => skip.current?.abort()} data-testid="hs-aiws-skip-cover">{t('homestation.aiws.skipCover', 'Attach without a cover')}</button>
        </div>
      ) : null}
    </div>
  )
}

type PickStep = { kind: 'list' } | { kind: 'canvases'; item: AiwsWorkItem; source: Connected } | { kind: 'make'; title: string; source: Connected; workRef: AiwsWorkRef; back: PickStep }

function CanvasList({ item, source, onPick }: { item: AiwsWorkItem; source: Connected; onPick: (surface: AiwsCanvas | null) => void }) {
  const { t } = useI18n()
  const [attempt, setAttempt] = useState(0)
  const [loaded, setLoaded] = useState<{ attempt: number; canvases: AiwsCanvas[] | 'error' } | null>(null)
  const canvases = loaded?.attempt === attempt ? loaded.canvases : null
  useEffect(() => {
    let live = true
    source.aiws.openWork(source.client, item.workspaceId)
      .then((work) => { if (live) setLoaded({ attempt, canvases: source.aiws.workCanvases(work) }) }, () => { if (live) setLoaded({ attempt, canvases: 'error' }) })
    return () => { live = false }
  }, [source, item.workspaceId, attempt])
  if (canvases === null) return <ListSkeleton rows={2} />
  if (canvases === 'error') return <ErrorState onRetry={() => setAttempt((n) => n + 1)} body={t('homestation.aiws.loadFailed', 'Your workspaces couldn’t be loaded. Nothing was changed.')} />
  return (
    <ul className="hs-aiws-list" data-testid="hs-aiws-canvases">
      <Row icon={<span className="hs-aiws-thumb" aria-hidden="true"><Layers size={20} /></span>} title={t('homestation.aiws.whole', 'The whole workspace')}
        meta={t('homestation.aiws.canvasCount', '{{count}} canvases', { count: canvases.length })} onClick={() => onPick(null)} testId="hs-aiws-whole" />
      {canvases.map((canvas) => (
        <Row key={canvas.surfaceId} icon={<span className="hs-aiws-thumb" aria-hidden="true">{canvas.mode === 'flow' ? <FileText size={20} /> : <Shapes size={20} />}</span>}
          title={canvas.title} meta={canvas.mode === 'flow' ? t('homestation.aiws.flowPage', 'Page') : t('homestation.aiws.freeCanvas', 'Canvas')} onClick={() => onPick(canvas)} testId="hs-aiws-canvas" />
      ))}
    </ul>
  )
}

/** “Attach → AI workspace” (P8): a workspace, then the whole of it or one canvas, then its card. */
export function WorkPickerBody({ controls, store }: { controls: WindowDialogControls<AiwsWorkCard>; store: HomeStationStore }) {
  const { t } = useI18n()
  const [attempt, setAttempt] = useState(0)
  const listing = useWorkList(attempt)
  const [step, setStep] = useState<PickStep>({ kind: 'list' })
  return (
    <div className="hs-root" data-testid="hs-aiws-picker">
      {step.kind === 'list' ? (
        <WorkList listing={listing} onRetry={() => setAttempt((n) => n + 1)} onPick={(item, source) => setStep({ kind: 'canvases', item, source })} />
      ) : step.kind === 'canvases' ? (
        <>
          <BackRow title={step.item.title} onBack={() => setStep({ kind: 'list' })} />
          <CanvasList item={step.item} source={step.source} onPick={(canvas) => setStep({ kind: 'make', title: canvas?.title ?? step.item.title, source: step.source, workRef: { workspaceId: step.item.workspaceId, surfaceId: canvas?.surfaceId ?? null }, back: step })} />
        </>
      ) : (
        <>
          <BackRow title={step.title} onBack={() => setStep(step.back)} />
          <MakeCard source={step.source} workRef={step.workRef} store={store} onBack={() => setStep(step.back)} onDone={(card) => { if (card) controls.close(card) }} />
        </>
      )}
      {step.kind !== 'make' && listing.state === 'ready' ? <p className="hs-aiws-note mt-4">{t('homestation.aiws.privacy', 'Only the address and this card’s title, summary and cover are posted. Who can open the workspace is still decided in AI Workspace; readers without access see its no-access page.')}</p> : null}
    </div>
  )
}

/** P3: a new “long read” workspace, or one of the user's, opened in a new tab to write there. */
export function LongReadBody({ controls, onOpened }: { controls: WindowDialogControls<void>; onOpened: () => void }) {
  const { t } = useI18n()
  const [attempt, setAttempt] = useState(0)
  const listing = useWorkList(attempt)
  const [name, setName] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [blocked, setBlocked] = useState<string | null>(null)

  /** The tab is opened in answer to the tap (popup blockers), then sent to the workspace once its page is known. */
  const open = (source: Connected, workspaceId: () => Promise<string>) => {
    const tab = window.open('', '_blank')
    setBusy(true)
    setError(null)
    void (async () => {
      const id = await workspaceId()
      const address = await source.aiws.workspaceAddress(source.client, id)
      if (!address) throw new NoWorkPage()
      return source.aiws.workspaceLaunchUrl(address)
    })().then((destination) => {
      if (!tab) {
        setBlocked(destination)
        setBusy(false)
        return
      }
      tab.opener = null
      tab.location.replace(destination)
      onOpened()
      controls.close()
    }, (failure: unknown) => {
      tab?.close()
      setBusy(false)
      setError(failure instanceof NoWorkPage ? t('homestation.aiws.noPage', 'This workspace has no address that can be shared.') : t('homestation.aiws.longread.failed', 'AI Workspace didn’t create the workspace. Try again.'))
    })
  }
  const source = listing.state === 'ready' ? listing.source : null
  const title = name.trim() || t('homestation.aiws.longread.defaultName', 'Long read')
  return (
    <div className="hs-root space-y-4" data-testid="hs-aiws-longread">
      <p className="text-[15px] leading-[22px]">{t('homestation.aiws.longread.lead', 'Write and lay out a long read on an AI Workspace page, then post it here with “Publish to HomeStation…” in AI Workspace.')}</p>
      {listing.state === 'unavailable' || listing.state === 'loading' || listing.state === 'error' ? null : (
        <form className="flex flex-col gap-2 sm:flex-row" onSubmit={(event) => { event.preventDefault(); if (source && !busy) open(source, () => source.aiws.createLongRead(source.client, title)) }}>
          <input className="hs-input min-w-0 flex-1" value={name} maxLength={120} onChange={(event) => setName(event.target.value)} placeholder={t('homestation.aiws.longread.defaultName', 'Long read')} aria-label={t('homestation.aiws.longread.name', 'Name of the new workspace')} data-testid="hs-aiws-longread-name" />
          <button type="submit" className="hs-btn is-primary" disabled={!source || busy} data-testid="hs-aiws-longread-create">
            {busy ? <Loader2 size={16} className="animate-spin" aria-hidden="true" /> : null}
            {t('homestation.aiws.longread.create', 'New long read')}
          </button>
        </form>
      )}
      {error ? <p className="text-[13px] leading-5" role="alert" style={{ color: 'var(--hs-danger-ink)' }} data-testid="hs-aiws-longread-error">{error}</p> : null}
      {blocked ? (
        <a className="hs-btn is-block" href={blocked} target="_blank" rel="noreferrer" onClick={() => { onOpened(); controls.close() }} data-testid="hs-aiws-longread-open">
          <ExternalLink size={16} aria-hidden="true" />{t('homestation.aiws.longread.open', 'Open AI Workspace')}
        </a>
      ) : null}
      {listing.state === 'ready' && listing.items.length === 0 ? null : (
        <section>
          {listing.state === 'ready' ? <h3 className="hs-section-title mb-1">{t('homestation.aiws.longread.existing', 'Or continue in a workspace')}</h3> : null}
          <WorkList listing={listing} onRetry={() => setAttempt((n) => n + 1)} onPick={(item, picked) => { if (!busy) open(picked, async () => item.workspaceId) }} />
        </section>
      )}
    </div>
  )
}
