/* eslint-disable react-refresh/only-export-components -- Block definitions bundle their renderers */
/* The `html` Block (phase two §10.4): a Block whose definition entity carries HTML / CSS / JS. In
 * edit mode it shows its last static snapshot (or a placeholder) and runs only after explicit
 * activation; in view mode it runs by itself while the canvas runs (Q27, owner 11-12: a click elsewhere
 * does not stop it), within the `html` budget. While mounted, the extension talks to the host through
 * `window.aiws`. Crashes and silence fall back to the snapshot; other Blocks are unaffected. */

import { useContext, useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { FileCode2, Play } from 'lucide-react'
import { useMobileBackHandler } from '../../../../desktop/windows/MobileNavContext'
import type { Json } from '../../api/types'
import { aiwsT } from '../../i18n'
import { useEntity, useStore, useWriteAccess, WorkspaceUiContext } from '../../state/hooks'
import { serverClock } from '../../state/serverClock'
import { useAiwsText } from '../../useAiwsText'
import { AssetBlobImage } from './AssetBlobImage'
import { useBudgetSlot } from '../blocks/budget'
import { useBlockContext } from '../blocks/useBlockContext'
import { useParamConfig } from '../controls/schedule/params'
import { blockRegistry, type BlockDefinition, type RenderContext } from '../blocks/registry'
import { cellOp } from '../blocks/ops'
import { publishOutputs } from '../uimacro/instances'
import { makeBridge, type HtmlPanel } from './bridge'
import { PreviewPane } from '../directory/parts'
import { sessionAssetReader } from '../media/previewGrant'
import { useOverlayMounted } from '../shell/popover'
import { Modal } from '../shell/dialogs'
import { AnnotationDraft } from '../notes/Composer'
import { useWorkspaceRoot } from '../window'
import { Visits } from '../table/FootprintActions'
import { EventNote } from './EventNote'
import { raiseEvent } from './events'
import { useShell } from '../shell/shellContext'
import { canChatWithAgent } from '../jarvis/open'
import { readable, ReadingContext } from '../canvas/reading'
import { CanvasOutlineContext } from '../canvas/canvasOutline'
import { FullscreenInsets, useFullscreen } from '../canvas/fullscreen'
import { onRecordFocus } from '../controls/data/focus'
import { HtmlRuntime } from './htmlRuntime'
import { onForwardedAction } from './actions'
import { PrintFragmentContext, StillPictureContext } from '../../print/renderer/context'
import { holdPrint } from '../../print/renderer/ready'

/** How long a printed page waits for an HTML Block to say it is ready, and then for its document to stop changing. */
const PRINT_READY_MS = 15_000
const PRINT_QUIET_MS = 300
const PRINT_QUIET_MAX_MS = 4000

function Snapshot(context: RenderContext & { label?: string }) {
  const { t } = useAiwsText()
  const snapshot = context.payload.config?.snapshot
  return (
    <div className="aiws-html-static" data-testid={`aiws-html-static-${context.cell.entity_id}`}>
      {snapshot?.object_id
        ? <AssetBlobImage objectId={snapshot.object_id} mediaType={snapshot.media_type} size={snapshot.size} alt={context.payload.title ?? t('aiworkspace.extension.snapshotAlt')} />
        : <div className="aiws-html-placeholder">{context.label ?? t('aiworkspace.extension.html.title')}<div className="aiws-muted">{t('aiworkspace.extension.html.noSnapshot')}</div></div>}
    </div>
  )
}

function HtmlStatic(context: RenderContext) {
  const { t } = useAiwsText()
  const [confirming, setConfirming] = useState(false)
  const name = context.documentDefinition?.title ?? context.payload.title ?? t('aiworkspace.extension.html.title')
  // code no manager vouched for (权限需求 R37): it runs with the viewer's rights, so the viewer is told before it starts
  const untrusted = Boolean(context.documentDefinition) && !context.documentDefinition?.trusted
  const cellId = context.cell.entity_id
  return (
    <>
      <Snapshot {...context} label={name} />
      {/* run mode (Q27): a click on the Block mounts it (within the `html` budget); design mode selects it */}
      {context.interactive && context.depth === 0 && !confirming && <button type="button" className="aiws-html-start" data-testid={`aiws-html-start-${cellId}`} data-untrusted={untrusted ? 'true' : undefined} aria-label={t('aiworkspace.extension.html.start', { name })} onClick={untrusted ? () => setConfirming(true) : context.activateEditor} />}
      {confirming && (
        <div className="aiws-html-untrusted" role="alertdialog" data-testid={`aiws-html-untrusted-${cellId}`}>
          <p>{t('aiworkspace.extension.html.untrusted')}</p>
          <div className="aiws-html-untrusted-actions">
            <button type="button" data-testid={`aiws-html-run-untrusted-${cellId}`} onClick={() => { setConfirming(false); context.activateEditor() }}>{t('aiworkspace.extension.html.runUntrusted')}</button>
            <button type="button" onClick={() => setConfirming(false)}>{t('aiworkspace.common.cancel')}</button>
          </div>
        </div>
      )}
      <EventNote cellId={cellId} />
    </>
  )
}

/** The iframe's document has drawn: its pictures loaded and nothing changed for a moment (a cross-origin document: a
 * short wait). */
function frameQuiet(frame: HTMLIFrameElement | null): Promise<void> {
  let doc: Document | null = null
  try { doc = frame?.contentDocument ?? null } catch { doc = null }
  if (!doc?.body) return new Promise((resolve) => window.setTimeout(resolve, 500))
  const body = doc.body
  return new Promise((resolve) => {
    const start = performance.now()
    let last = start
    const observer = new MutationObserver(() => { last = performance.now() })
    observer.observe(body, { subtree: true, childList: true, attributes: true, characterData: true })
    const check = () => {
      const now = performance.now()
      const loading = [...body.querySelectorAll('img')].some((img) => !img.complete)
      if (now - start > PRINT_QUIET_MAX_MS || (!loading && now - last >= PRINT_QUIET_MS)) { observer.disconnect(); resolve(); return }
      window.setTimeout(check, 50)
    }
    check()
  })
}

/** A printed page (打印 TODO T8): the definition's HTML runs as on a canvas — its reads come from the printed copy, its
 * writes are refused (`modePolicy('print')`) — and the page waits until it said it is ready and stopped drawing. One
 * that does not get there in time, or fails, prints its snapshot; without one, a placeholder. The pass that measures a
 * flow page keeps the snapshot (the Block's box is the same either way). */
function HtmlPrint(context: RenderContext) {
  const store = useStore()
  const { t } = useAiwsText()
  const fragment = useContext(PrintFragmentContext)
  const hostRef = useRef<HTMLDivElement>(null)
  const [failed, setFailed] = useState(false)
  const source = context.documentDefinition
  const html = source?.kind === 'html' ? source.html : undefined
  const htmlKey = html ? JSON.stringify(html) : ''
  const measure = fragment?.measure ?? false
  const cellId = context.cell.entity_id
  useEffect(() => {
    const host = hostRef.current
    if (!host || !htmlKey || measure) return
    const cell = store.outline.get(cellId)
    if (!cell) return
    const release = holdPrint()
    const runtime = new HtmlRuntime(JSON.parse(htmlKey) as { html: string; css?: string; js?: string }, makeBridge(store, { cell, payload: context.payload, keyRevs: context.keyRevs, source: context.source, mode: 'print', interactive: false }))
    let done = false
    const finish = (ok: boolean) => {
      if (done) return
      done = true
      window.clearTimeout(timer)
      if (!ok) { runtime.dispose(); setFailed(true) }
      release()
    }
    const timer = window.setTimeout(() => finish(false), PRINT_READY_MS)
    // an extension that fails after it was ready prints its snapshot all the same
    runtime.onCrash = () => { finish(false); runtime.dispose(); setFailed(true) }
    runtime.mount(host).then(() => frameQuiet(host.querySelector('iframe'))).then(() => finish(true), () => finish(false))
    return () => { finish(true); runtime.dispose() }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- one run per definition on a printed page
  }, [store, htmlKey, cellId, measure])
  const box = fragment ? { height: context.size.h } : undefined
  if (!html || measure || failed) {
    const snapshot = context.payload.config?.snapshot
    return (
      <div className="aiws-html-print" style={box}>
        {snapshot?.object_id
          ? <div className="aiws-html-static"><AssetBlobImage objectId={snapshot.object_id} mediaType={snapshot.media_type} size={snapshot.size} alt={context.payload.title ?? ''} /></div>
          : <div className="aiws-html-placeholder">{source?.title ?? context.payload.title ?? t('aiworkspace.extension.html.title')}<div className="aiws-muted">{t('aiworkspace.printrender.unprintable')}</div></div>}
      </div>
    )
  }
  return <div className="aiws-html-active aiws-html-print" style={box} data-testid={`aiws-html-print-${cellId}`}><div ref={hostRef} className="aiws-html-host" /></div>
}

function HtmlStaticOrPrint(context: RenderContext) {
  const allowed = context.documentDefinition?.html?.api_version !== 8 || context.documentDefinition.trusted
  const still = useContext(StillPictureContext)
  return context.mode === 'print' && allowed && !still ? <HtmlPrint {...context} /> : <HtmlStatic {...context} />
}

/** View mode: running while the canvas runs, as long as a slot of the `html` budget is free — not tied to what is
 * selected or edited; otherwise its snapshot. Only code a manager vouched for runs by itself (权限需求 R37): an
 * untrusted definition shows its snapshot, and starts on a click like in design mode. */
function HtmlView(context: RenderContext) {
  const trusted = Boolean(context.documentDefinition?.trusted)
  const live = context.interactive && (context.mode === 'view' || context.mode === 'edit' && context.documentDefinition?.html?.api_version === 8) && trusted
  const slot = useBudgetSlot(live ? 'html' : null)
  return live && slot ? <HtmlActive {...context} live /> : <HtmlStatic {...context} />
}

/** Mounted after activation (or by itself in view mode, `live`: nothing to stop or go back to): the real runtime. */
/** How long a running control has to say what a button's macro reads from it. */
const OUTPUT_TIMEOUT_MS = 5000

function HtmlActive(context: RenderContext & { live?: boolean; action?: Json; detailFor?: string }) {
  const { phone, identity } = useShell()
  const root = useWorkspaceRoot()
  const ui = useContext(WorkspaceUiContext)
  const reading = useContext(ReadingContext)
  const selected = useFullscreen(useStore(), context.cell.parent_id ?? '')
  const fullscreen = context.detailFor ?? selected
  const insets = useContext(FullscreenInsets)
  const canvas = useContext(CanvasOutlineContext)
  const [height, setHeight] = useState(0)
  const [width, setWidth] = useState<number>()
  const bindingKey = JSON.stringify([context.payload.source_ref, context.payload.bindings, context.payload.on, context.action, context.payload.config, context.cell.capabilities])
  const store = useStore()
  const { t } = useAiwsText()
  const hostRef = useRef<HTMLDivElement>(null)
  const [failure, setFailure] = useState<string | null>(null)
  const [attempt, setAttempt] = useState(0)
  const runtimeRef = useRef<HtmlRuntime | null>(null)
  const [panel, showPanel] = useState<HtmlPanel>()
  const close = () => showPanel(undefined)
  const preview = panel?.kind === 'preview' ? panel : null
  const directory = useEntity(preview?.dir ?? '')
  const photos = useEntity(context.payload.source_ref ? context.payload.bindings?.photos?.entity_id ?? '' : '')
  const picker = useRef<HTMLInputElement>(null)
  const upload = useWriteAccess(photos, 'append')
  const previewOpen = !!preview && readable(directory)
  useMobileBackHandler(previewOpen ? close : null)
  useOverlayMounted(!failure && (previewOpen || panel?.kind === 'visit'))
  const source = context.documentDefinition
  const html = source?.kind === 'html' ? source.html : undefined
  const htmlKey = html ? JSON.stringify(html) : ''
  const isolated = html?.api_version === 8
  useEffect(() => {
    if (isolated) return store.session.subscribeAcl(() => { runtimeRef.current?.dispose(); showPanel(undefined); setAttempt(n => n + 1) })
  }, [store, isolated])
  const cellId = context.cell.entity_id
  const mode = context.mode
  const interactive = context.interactive
  const agentTasks = !!(source?.trusted && !context.action && !context.detailFor && context.payload.config?.agent_tasks === true && canChatWithAgent(identity))
  const openEntity = context.openEntity
  const deactivate = context.deactivateEditor
  useEffect(() => {
    const host = hostRef.current
    if (!host || !htmlKey) return
    const src = JSON.parse(htmlKey) as { html: string; css?: string; js?: string }
    const cell = store.outline.get(cellId)
    if (!cell) return
    // `emit` of this runtime only: a rebuild remounts with the new `html`, the old runtime's late events are dropped
    const onEmit = (name: string, params: Record<string, Json>) => (runtime.alive ? raiseEvent({ store, instanceId: cellId, event: name, params, mode, interactive, openEntity, phone, reading, alive: () => runtime.alive }) : Promise.resolve({ handled: false, event_id: null }))
    const runtime: HtmlRuntime = new HtmlRuntime(src, makeBridge(store, { cell, payload: context.payload, keyRevs: context.keyRevs, source: context.source, mode, interactive, onEmit, openEntity, expand: (h, w) => { setHeight(h); setWidth(w) }, openNote: ui?.showAnnotations,
      agentTasks, showPanel, alive: () => runtime.alive, canvas: context.live && source?.trusted ? canvas : null,
      placeDetails: context.live && source?.trusted && (context.detailFor ?? true),
      pickPhotos: () => new Promise<File[]>(resolve => {
        const input = picker.current
        if (!input || input.disabled) throw new Error(t('aiworkspace.table.readOnly.noAppend'))
        input.oncancel = () => resolve([])
        input.onchange = () => {
          resolve(input.disabled ? [] : Array.from(input.files ?? []))
          input.value = ''
        }
        input.click()
      }),
      extra: { phone, reading, fullscreen, action: context.action ?? null, agent: canChatWithAgent(identity) } }))
    runtimeRef.current = runtime
    let cancelled = false
    runtime.onCrash = (message) => { if (!cancelled) { runtime.dispose(); setFailure(message) } }
    // the service's clock (H5): its offset now and whenever it is measured again
    const clock = serverClock(store.session)
    const offClock = clock.subscribe(() => runtime.pushClock(clock.now() - Date.now()))
    // declared actions forwarded to the running HTML (H2): the request `action:<id>`
    let offForward: () => void = () => undefined
    let offRecord: () => void = () => undefined
    let offOutputs: () => void = () => undefined
    runtime.mount(host, insets, phone).then(() => {
      if (cancelled) return
      runtime.pushClock(clock.now() - Date.now())
      if (context.detailFor) return
      if (interactive && !context.action && source?.outputs) {
        offOutputs = publishOutputs(store, cellId, (name) => runtime.request('output', { name }, OUTPUT_TIMEOUT_MS, AbortSignal.timeout(OUTPUT_TIMEOUT_MS + 1000)))
      }
      if (isolated && !context.action && context.source?.type_id === 'buckyos.table-source') {
        offRecord = onRecordFocus(store, cellId, focus => { void runtime.request('record', { ...focus }).catch(() => undefined) })
      }
      offForward = onForwardedAction(cellId, (id) => { void runtime.request(`action:${id}`, null).catch((error: unknown) => store.notify('error', error instanceof Error ? error.message : String(error))) })
    }).catch((error: unknown) => { if (!cancelled && runtime.alive) setFailure(error instanceof Error ? error.message : String(error)) })
    return () => { cancelled = true; offClock(); offForward(); offRecord(); offOutputs(); runtime.dispose(); showPanel(undefined); if (runtimeRef.current === runtime) runtimeRef.current = null }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [store, htmlKey, cellId, mode, interactive, attempt, phone, reading, bindingKey, fullscreen, canvas, context.detailFor, agentTasks])
  useEffect(() => { runtimeRef.current?.pushInsets(insets) }, [insets])
  // the instance's properties as they change reach the running extension (H1)
  const configKey = JSON.stringify(context.payload.config ?? {})
  useEffect(() => { runtimeRef.current?.pushConfig(JSON.parse(configKey) as Json) }, [configKey])
  if (!html) return <div className="aiws-warning">{t('aiworkspace.extension.html.unavailable')}</div>
  if (failure) {
    return (
      <div className="aiws-block-fallback" data-testid={`aiws-html-failed-${context.cell.entity_id}`} data-reason="html_failed">
        <div className="aiws-error" role="alert">{t('aiworkspace.extension.html.failed', { error: failure })}</div>
        <Snapshot {...context} />
        <button type="button" className="aiws-link" onClick={() => { setFailure(null); setAttempt((n) => n + 1) }}>{t('aiworkspace.extension.html.runAgain')}</button>
        {!context.live && <button type="button" className="aiws-link" onClick={deactivate}>{t('aiworkspace.extension.html.backToStatic')}</button>}
      </div>
    )
  }
  return (
    <div className="aiws-html-active" data-api={html.api_version} data-expanded={height > 0 || undefined} data-wide={height && width || undefined}
      style={height ? { height: Math.min(height, window.innerHeight * .8), width: width && `min(${width}px, var(--aiws-expand-width, 100%))` } : undefined} data-testid={`aiws-html-active-${context.cell.entity_id}`}>
      <div ref={hostRef} className="aiws-html-host" />
      {isolated && !context.action && readable(photos) && <input ref={picker} hidden type="file" multiple accept="image/*,video/*" disabled={!upload.editable} data-testid="aiws-html-photos" />}
      {panel?.kind === 'visit' && context.payload.bindings?.footprints && <Visits key={panel.item ?? 'mine'} source={panel.source} item={panel.item}
        fields={panel.fields} bindings={context.payload.bindings} cellId={cellId} close={close} />}
      {panel?.kind === 'comment' && createPortal(
        <Modal testId="aiws-html-comment" label={panel.pending.label} onClose={close}>
          <AnnotationDraft pending={panel.pending} target={panel.parent} done={close} />
        </Modal>, root)}
      {previewOpen && <PreviewPane immersive files={preview.files} start={preview.start}
        allowExport={directory.capabilities.includes('export')} reader={sessionAssetReader(store.session)} onRate={null}
        onShown={() => {}} onClose={close} actions={() => null} error={null} raters={0} displayName={id => id ?? ''} />}
      <EventNote cellId={cellId} />
      {!context.live && <div className="aiws-html-bar"><span className="aiws-muted">{t('aiworkspace.extension.html.mounted', { name: source?.title ?? context.payload.def_ref?.entity_id ?? '' })}</span><button type="button" className="aiws-link" onClick={deactivate}>{t('aiworkspace.extension.html.stop')}</button></div>}
    </div>
  )
}

export function ContextHtml({ context, action }: { context: RenderContext; action: Json }) {
  return context.interactive && context.documentDefinition?.trusted && context.documentDefinition.html?.api_version === 8
    ? <HtmlActive {...context} action={action} live/> : null
}

/** This page has no visible HTML block. Run only trusted presenters that support the detail contract. */
export function PlaceDetailHtml({ mapId, cellId }: { mapId: string; cellId: string }) {
  const { context, resolution } = useBlockContext({ cellId, mode: 'view', view: 'canvas' })
  const config = useParamConfig(cellId, context?.payload.config)
  const definition = context?.documentDefinition
  const live = resolution?.ok && context?.interactive && definition?.trusted && definition.html?.api_version === 8
  const slot = useBudgetSlot(live ? 'html' : null)
  return live && slot ? <HtmlActive {...context} payload={{ ...context.payload, config }} detailFor={mapId} live /> : null
}

export const htmlBlock: BlockDefinition = {
  type: 'html', version: 1, definitionKind: 'html', get title() { return aiwsT('aiworkspace.extension.html.title') }, accepts: ['buckyos.table-source', 'buckyos.richtext', 'buckyos.record', 'buckyos.asset-ref', 'buckyos.wish', 'buckyos.annotation'], allowNoSource: true,
  defaultSize: { w: 480, h: 320 }, cost: { editor: true, html: true },
  Static: HtmlStaticOrPrint, View: HtmlView, Editor: HtmlActive,
  catalog: { group: 'extension', get description() { return aiwsT('aiworkspace.extension.html.description') }, needs: 'definition' },
  actions: [
    // primary (UI 框架 PRD §10.1): buttons of its toolbar, and in its menu
    { id: 'run', icon: Play, primary: true, get label() { return aiwsT('aiworkspace.extension.html.run') }, modes: ['edit'], run: (context) => context.activateEditor(), key: 'Enter' },
    { id: 'open-def', icon: FileCode2, primary: true, get label() { return aiwsT('aiworkspace.extension.html.openDefinition') }, modes: ['edit', 'view'], when: (context) => Boolean(context.payload.def_ref), run: (context) => { if (context.payload.def_ref) context.openEntity(context.payload.def_ref.entity_id) } },
  ],
  create: (args) => {
    // the definition reference is the Cell's `def_ref`, never part of its configuration
    const { def_id: defId, ...config } = args.config ?? {}
    return [cellOp({ ...args, config: Object.keys(config).length > 0 ? config : undefined }, 'html', args.existingSourceId, { def_ref: { entity_id: String(defId ?? '') } as unknown as Json })]
  },
}

export function registerHtmlBlock() {
  blockRegistry.register(htmlBlock)
}
