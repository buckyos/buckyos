/* Pieces of the directory editor (框架 PRD §7.4): its menus and dialogs — a panel beside the trigger on wide screens,
 * a sheet from the bottom on a phone, both drawn over the workspace (not inside a transformed canvas Block) — the row
 * pictures, the upload list and the preview. */

import { useWorkspaceEvent, useWorkspaceRoot } from '../window'
import { useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode, type SyntheticEvent } from 'react'
import { createPortal } from 'react-dom'
import { ObjectImage } from '../../../../presentation/ObjectIcon'
import { Check, ChevronRight, File as FileIcon, FileText, Film, Folder, FolderOpen, FolderSymlink, Image as ImageIcon, Music, Star, X, type LucideIcon } from 'lucide-react'
import { ContentPreview, type ContentPreviewHandle, type ContentPreviewProps } from '../../../../components/ContentPreview'
import { PhonePreview } from '../../../../components/PhonePreview'
import type { PreviewSessionContext } from '../../../../components/preview/types'
import { useLoad, useOutlineVersion, useStore, useVersion } from '../../state/hooks'
import { photoLabels } from './photos'
import { useAiwsText } from '../../useAiwsText'
import { ControlPanel, type AnchorRect } from '../controls/data/ControlPopover'
import { assetMediaType, mediaKindOf, type MediaKind } from '../media/kinds'
import { sessionAssetReader, type AssetReader } from '../media/previewGrant'
import { useAssetStill, useShownBox } from '../media/rendition'
import { assetSourceOf } from '../media/source'
import { hueStyle, initial } from '../framework/faces'
import { useOverlayMounted } from '../shell/popover'
import { usePhoneTitleRow } from '../phone/titleRow'
import { usePhone } from '../shell/shellContext'
import { entityLabel } from '../sources/dataOps'
import { formatBytes } from './format'
import { entriesAt, placeInside, placeOf, samePlace, type Crumb, type DirectoryContent, type Entry, type FileMember, type Place, type Rating } from './model'
import type { Resolution } from './ops'
import { uploadQueue, type UploadJob } from './uploads'

const stop = (event: SyntheticEvent) => event.stopPropagation()

// ---- menus

export interface DirMenuItem { id: string; label: string; icon?: LucideIcon; danger?: boolean; disabled?: string | false; testId: string; run: () => void }

/** A menu in the framework's panel (UI 框架 PRD §6.1): floating below its trigger with the menu's name and ✕ on a computer,
 * the window's bottom sheet on a phone. The first enabled entry takes the focus; the arrows move it. */
export function DirMenu({ anchor, label, items, onClose, testId }: { anchor: AnchorRect; label: string; items: DirMenuItem[]; onClose: () => void; testId: string }) {
  // once drawn where it goes (a phone's sheet draws its content a render later)
  const focusFirst = useCallback((el: HTMLDivElement | null) => {
    if (el) requestAnimationFrame(() => el.querySelector<HTMLButtonElement>('button:not(:disabled)')?.focus({ preventScroll: true }))
  }, [])
  return (
    <ControlPanel anchor={anchor} onClose={onClose} label={label} width={260} testId={testId} side="below">
      <div ref={focusFirst} className="aiws-dir-menu" role="menu" aria-label={label}
        onKeyDown={(event) => {
          if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return
          event.preventDefault()
          const buttons = [...event.currentTarget.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')]
          const i = buttons.indexOf(document.activeElement as HTMLButtonElement)
          buttons[(i + (event.key === 'ArrowDown' ? 1 : buttons.length - 1)) % buttons.length]?.focus()
        }}>
        {items.map((item) => {
          const Icon = item.icon
          return (
            <button key={item.id} type="button" role="menuitem" className={`aiws-dir-menu-item${item.danger ? ' is-danger' : ''}`} data-testid={item.testId}
              disabled={Boolean(item.disabled)} title={item.disabled || undefined} onClick={() => { onClose(); item.run() }}>
              <span className="aiws-dir-menu-icon" aria-hidden="true">{Icon && <Icon size={18} />}</span>
              <span className="aiws-dir-menu-label">{item.label}{item.disabled && <small>{item.disabled}</small>}</span>
            </button>
          )
        })}
      </div>
    </ControlPanel>
  )
}

// ---- dialogs

/** A dialog over the workspace; a sheet from the bottom on a phone. Events stay inside it (a canvas under it takes none). */
export function DirDialog({ label, testId, onClose, children, actions }: { label: string; testId: string; onClose: () => void; children: ReactNode; actions: ReactNode }) {
  const { t } = useAiwsText()
  const phone = usePhone()
  const close = useRef(onClose)
  useEffect(() => { close.current = onClose })
  useOverlayMounted()
  const ownsEvent = useWorkspaceEvent()
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => { if (ownsEvent(event) && event.key === 'Escape') { event.stopPropagation(); close.current() } }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [ownsEvent])
  return createPortal(
    <div className={`aiws-modal-backdrop aiws-dir-backdrop${phone ? ' is-sheet' : ''}`} onClick={stop} onDoubleClick={stop} onKeyDown={stop} onContextMenu={stop} onWheel={stop}
      onPointerDown={(event) => { event.stopPropagation(); if (event.target === event.currentTarget) onClose() }}>
      <div className="aiws-dialog aiws-dir-dialog" role="dialog" aria-modal="true" aria-label={label} data-testid={testId}>
        <div className="aiws-dir-dialog-head">
          <h3>{label}</h3>
          <button type="button" className="aiws-dir-icon" aria-label={t('aiworkspace.common.close')} title={t('aiworkspace.common.close')} onClick={onClose}><X size={18} aria-hidden="true" /></button>
        </div>
        <div className="aiws-dir-dialog-body">{children}</div>
        <div className="aiws-dialog-actions aiws-dir-dialog-actions">{actions}</div>
      </div>
    </div>,
    useWorkspaceRoot(),
  )
}

/** A name to give (rename, a new subdirectory): `check` says what is wrong with it, or null. */
export function NameDialog({ title, initial, confirm, check, onSubmit, onClose, testId = 'aiws-directory-name-dialog' }: {
  title: string; initial: string; confirm: string; check: (name: string) => string | null; onSubmit: (name: string) => Promise<void>; onClose: () => void; testId?: string
}) {
  const { t } = useAiwsText()
  const [name, setName] = useState(initial)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const input = useRef<HTMLInputElement>(null)
  useEffect(() => {
    const el = input.current
    if (!el) return
    el.focus()
    // the name before its extension, as a file manager selects it
    const dot = initial.lastIndexOf('.')
    el.setSelectionRange(0, dot > 0 ? dot : initial.length)
  }, [initial])
  const submit = async () => {
    const value = name.trim()
    const problem = check(value)
    if (problem) { setError(problem); return }
    setBusy(true)
    try { await onSubmit(value); onClose() } catch (failure) { setError(failure instanceof Error ? failure.message : String(failure)); setBusy(false) }
  }
  return (
    <DirDialog label={title} testId={testId} onClose={onClose} actions={<>
      <button type="button" onClick={onClose}>{t('aiworkspace.common.cancel')}</button>
      <button type="submit" form={`${testId}-form`} className="is-primary" data-testid="aiws-directory-save" disabled={busy}>{confirm}</button>
    </>}>
      <form id={`${testId}-form`} className="aiws-dir-form" onSubmit={(event) => { event.preventDefault(); void submit() }}>
        <label className="aiws-field">{t('aiworkspace.directory.name')}
          <input ref={input} data-testid="aiws-directory-name" aria-label={t('aiworkspace.directory.newName')} value={name} enterKeyHint="done" autoComplete="off" spellCheck={false}
            onChange={(event) => { setName(event.target.value); setError(null) }} aria-invalid={error ? true : undefined} />
        </label>
        {error && <div className="aiws-error" role="alert" data-testid="aiws-directory-name-error">{error}</div>}
      </form>
    </DirDialog>
  )
}

export function ConfirmDialog({ title, body, confirm, onConfirm, onClose }: { title: string; body: string; confirm: string; onConfirm: () => Promise<void>; onClose: () => void }) {
  const { t } = useAiwsText()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const go = async () => {
    setBusy(true)
    try { await onConfirm(); onClose() } catch (failure) { setError(failure instanceof Error ? failure.message : String(failure)); setBusy(false) }
  }
  return (
    <DirDialog label={title} testId="aiws-directory-confirm" onClose={onClose} actions={<>
      <button type="button" onClick={onClose}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" className="is-danger" data-testid="aiws-directory-confirm-ok" disabled={busy} autoFocus onClick={() => { void go() }}>{confirm}</button>
    </>}>
      <p className="aiws-muted">{body}</p>
      {error && <div className="aiws-error" role="alert">{error}</div>}
    </DirDialog>
  )
}

/** "There is already one of that name": replace, keep both or skip — for this one, or for the rest as well. */
export function ConflictDialog({ names, onDone }: { names: string[]; onDone: (resolutions: Record<string, Resolution> | null) => void }) {
  const { t } = useAiwsText()
  const [index, setIndex] = useState(0)
  const [all, setAll] = useState(false)
  const [chosen, setChosen] = useState<Record<string, Resolution>>({})
  const name = names[index]
  const rest = names.length - index - 1
  const pick = (resolution: Resolution) => {
    const next = { ...chosen }
    for (const n of all ? names.slice(index) : [name]) next[n] = resolution
    if (all || rest === 0) { onDone(next); return }
    setChosen(next)
    setIndex(index + 1)
  }
  return (
    <DirDialog label={t('aiworkspace.directory.conflict.title', { name })} testId="aiws-directory-conflict" onClose={() => onDone(null)} actions={<>
      <button type="button" data-testid="aiws-directory-conflict-skip" onClick={() => pick('skip')}>{t('aiworkspace.directory.conflict.skip')}</button>
      <button type="button" data-testid="aiws-directory-conflict-keep" onClick={() => pick('keep')}>{t('aiworkspace.directory.conflict.keep')}</button>
      <button type="button" className="is-primary" data-testid="aiws-directory-conflict-replace" onClick={() => pick('replace')}>{t('aiworkspace.directory.conflict.replace')}</button>
    </>}>
      <p className="aiws-muted">{t('aiworkspace.directory.conflict.body')}</p>
      {rest > 0 && <label className="aiws-dir-check"><input type="checkbox" data-testid="aiws-directory-conflict-all" checked={all} onChange={(event) => setAll(event.target.checked)} />{t('aiworkspace.directory.conflict.all', { count: rest })}</label>}
    </DirDialog>
  )
}

/** Where to move rows: a folder browser starting at the current place; other directories of the workspace at the top. */
export function MoveDialog({ rootId, rootName, crumbs: startCrumbs, from, moving, onPick, onClose }: {
  rootId: string; rootName: string; crumbs: Crumb[]; from: Place; moving: Entry[]; onPick: (target: Place) => Promise<void>; onClose: () => void
}) {
  const { t, compare } = useAiwsText()
  const store = useStore()
  useOutlineVersion()
  const [root, setRoot] = useState<{ id: string; name: string } | null>({ id: rootId, name: rootName })
  const [crumbs, setCrumbs] = useState<Crumb[]>(startCrumbs)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const place = root ? placeOf(root.id, crumbs) : null
  const version = useVersion(`e:${place?.entityId ?? ''}`)
  const load = useCallback(() => (place ? store.session.read<DirectoryContent>(place.entityId) : Promise.resolve(null)), [store, place?.entityId]) // eslint-disable-line react-hooks/exhaustive-deps
  const read = useLoad(load, version)
  const current = place && read.data?.entity_id === place.entityId ? read.data : undefined
  const movingDirs = new Set(moving.flatMap((entry) => (entry.kind === 'dir' ? [entry.member.entity_id] : [])))
  const movingIds = new Set(moving.map((entry) => entry.id))
  const folders = current && place ? entriesAt(current.content.payload.members ?? {}, place.prefix, compare)
    .filter((entry) => entry.kind !== 'file' && !(samePlace(place, from) && movingIds.has(entry.id)) && !(entry.kind === 'dir' && movingDirs.has(entry.member.entity_id))) : []
  const others = store.outline.all().filter((e) => e.type_id === 'buckyos.dir' && !e.deleted && !e.degraded && e.entity_id !== rootId && !movingDirs.has(e.entity_id) && e.capabilities.includes('read'))
  const target = place ? store.outline.get(place.entityId) : undefined
  const reason = !place ? t('aiworkspace.directory.move.choose')
    : samePlace(place, from) ? t('aiworkspace.directory.move.same')
      : !target?.capabilities.includes('update') || target.source ? t('aiworkspace.directory.move.noPermission') : null
  const go = async () => {
    if (!place || reason) return
    setBusy(true)
    try { await onPick(place); onClose() } catch (failure) { setError(failure instanceof Error ? failure.message : String(failure)); setBusy(false) }
  }
  return (
    <DirDialog label={t('aiworkspace.directory.move.title', { count: moving.length })} testId="aiws-directory-move-dialog" onClose={onClose} actions={<>
      <button type="button" onClick={onClose}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" className="is-primary" data-testid="aiws-directory-move-here" disabled={busy || Boolean(reason)} title={reason ?? undefined} onClick={() => { void go() }}>{t('aiworkspace.directory.move.here')}</button>
    </>}>
      <nav className="aiws-dir-crumbs is-dialog" aria-label={t('aiworkspace.directory.crumbs')}>
        <button type="button" className="aiws-dir-crumb" data-testid="aiws-directory-move-top" aria-current={root === null ? 'location' : undefined} onClick={() => { setRoot(null); setCrumbs([]) }}>{t('aiworkspace.directory.move.all')}</button>
        {root && <><ChevronRight size={14} aria-hidden="true" /><button type="button" className="aiws-dir-crumb" aria-current={crumbs.length === 0 ? 'location' : undefined} onClick={() => setCrumbs([])}>{root.name}</button></>}
        {crumbs.map((crumb, i) => <span key={i} className="aiws-dir-crumb-step"><ChevronRight size={14} aria-hidden="true" />
          <button type="button" className="aiws-dir-crumb" aria-current={i === crumbs.length - 1 ? 'location' : undefined} onClick={() => setCrumbs(crumbs.slice(0, i + 1))}>{crumb.name}</button></span>)}
      </nav>
      <div className="aiws-dir-picklist" role="list">
        {root === null && [{ id: rootId, name: rootName }, ...others.map((e) => ({ id: e.entity_id, name: entityLabel(e) }))].map((item) => (
          <button key={item.id} type="button" role="listitem" className="aiws-dir-pick" data-testid="aiws-directory-move-root" data-entity-id={item.id} onClick={() => { setRoot(item); setCrumbs([]) }}>
            <FolderOpen size={20} aria-hidden="true" /><span>{item.name}</span><ChevronRight size={16} aria-hidden="true" />
          </button>
        ))}
        {root !== null && folders.map((entry) => (
          <button key={entry.id} type="button" role="listitem" className="aiws-dir-pick" data-testid="aiws-directory-move-folder" data-name={entry.name}
            onClick={() => { if (placeInside(place!, entry)) setCrumbs([...crumbs, entry.kind === 'dir' ? { kind: 'dir', name: entry.name, entityId: entry.member.entity_id } : { kind: 'folder', name: entry.name }]) }}>
            <Folder size={20} aria-hidden="true" /><span>{entry.name}</span><ChevronRight size={16} aria-hidden="true" />
          </button>
        ))}
        {root !== null && current && folders.length === 0 && <div className="aiws-muted aiws-dir-pick-empty">{t('aiworkspace.directory.move.noFolders')}</div>}
        {root !== null && read.error && <div className="aiws-error" role="alert">{read.error}</div>}
      </div>
      {reason && root !== null && <div className="aiws-muted" data-testid="aiws-directory-move-reason">{reason}</div>}
      {error && <div className="aiws-error" role="alert">{error}</div>}
    </DirDialog>
  )
}

/** An existing directory linked as a member: choose it, then its name here (its own name by default). */
export function ExistingDialog({ exclude, check, onAdd, onClose }: { exclude: ReadonlySet<string>; check: (name: string) => string | null; onAdd: (directoryId: string, name: string) => Promise<void>; onClose: () => void }) {
  const { t, compare } = useAiwsText()
  const store = useStore()
  useOutlineVersion()
  const [chosen, setChosen] = useState<string | null>(null)
  const [name, setName] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const directories = store.outline.all().filter((e) => e.type_id === 'buckyos.dir' && !e.deleted && !e.degraded && !exclude.has(e.entity_id) && e.capabilities.includes('read'))
    .sort((a, b) => compare(entityLabel(a), entityLabel(b)))
  const add = async () => {
    if (!chosen) return
    const problem = check(name.trim())
    if (problem) { setError(problem); return }
    setBusy(true)
    try { await onAdd(chosen, name.trim()); onClose() } catch (failure) { setError(failure instanceof Error ? failure.message : String(failure)); setBusy(false) }
  }
  return (
    <DirDialog label={t('aiworkspace.directory.existing.title')} testId="aiws-directory-add-dir" onClose={onClose} actions={<>
      <button type="button" onClick={onClose}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" className="is-primary" data-testid="aiws-directory-add" disabled={busy || !chosen} onClick={() => { void add() }}>{t('aiworkspace.directory.add')}</button>
    </>}>
      <p className="aiws-muted" data-testid="aiws-directory-existing-hint">{t('aiworkspace.directory.existing.hint')}</p>
      <div className="aiws-dir-picklist" role="listbox" aria-label={t('aiworkspace.directory.selectDirectory')}>
        {directories.map((e) => (
          <button key={e.entity_id} type="button" role="option" aria-selected={chosen === e.entity_id} className="aiws-dir-pick" data-testid="aiws-directory-dir-target" data-entity-id={e.entity_id}
            onClick={() => { setChosen(e.entity_id); setName(entityLabel(e)); setError(null) }}>
            <FolderOpen size={20} aria-hidden="true" /><span>{entityLabel(e)}</span>{chosen === e.entity_id && <Check size={16} aria-hidden="true" />}
          </button>
        ))}
        {directories.length === 0 && <div className="aiws-muted aiws-dir-pick-empty">{t('aiworkspace.directory.existing.none')}</div>}
      </div>
      {chosen && <label className="aiws-field">{t('aiworkspace.directory.memberName')}
        <input data-testid="aiws-directory-dir-name" value={name} onChange={(event) => { setName(event.target.value); setError(null) }} />
      </label>}
      {error && <div className="aiws-error" role="alert">{error}</div>}
    </DirDialog>
  )
}

// ---- row pictures

const KIND_ICON: Record<MediaKind, LucideIcon> = { image: ImageIcon, video: Film, audio: Music, pdf: FileText, file: FileIcon }

/** The picture of a row: once it is on screen, the Pipeline's still of a picture, a video or a PDF for the thumb's box
 * (Preview 用途档 TODO 第二期: the 320 step), cached by the Preview client; its kind's icon until then, or when there is
 * none; a folder icon (a linked directory has its own). */
/** A row's picture: a still of a picture, a video or a PDF (a picture this browser cannot decode, a HEIC photo, too: the
 * still is the service's), else its kind's icon; `by` (who added it) in its corner. `reader`: how its files are read
 * (a mounted directory's are not Workspace assets). */
export function Thumb({ kind, member, name, reader, by,display,avatar,stillOnly }: { stillOnly?: boolean; display?: string; avatar?:string; kind: Entry['kind']; member?: FileMember; name: string; reader?: AssetReader; by?: string | null }) {
  const store = useStore()
  const { t } = useAiwsText()
  const ref = useRef<HTMLSpanElement>(null)
  const media = member ? mediaKindOf(member.media_type, name) : 'file'
  const picture = Boolean(member) && assetMediaType(member?.media_type, name).startsWith('image/')
  const wanted = kind === 'file' && Boolean(member?.object_id) && (media === 'image' || picture || media === 'video' || media === 'pdf')
  const [seen, setSeen] = useState(false)
  useEffect(() => {
    const el = ref.current
    if (!wanted || seen || !el) return
    const observer = new IntersectionObserver((records) => {
      if (!records.some((r) => r.isIntersecting)) return
      observer.disconnect()
      setSeen(true)
    })
    observer.observe(el)
    return () => observer.disconnect()
  }, [wanted, seen])
  const measured = useShownBox(ref)
  const facts = wanted && member ? { object_id: member.object_id, media_type: member.media_type, file_name: name, size: member.size } : null
  // a video's frame drawn here would read the whole file: without the Pipeline's, the icon stays
  const still = useAssetStill(reader ?? sessionAssetReader(store.session), facts, name, seen ? measured : null, media === 'image' && !stillOnly ? undefined : { allowOriginal: false, serviceFirst: stillOnly })
  const Icon = kind === 'file' ? (picture ? ImageIcon : KIND_ICON[media]) : kind === 'dir' ? FolderSymlink : Folder
  return (
    <span ref={ref} className={`aiws-dir-thumb is-${kind === 'file' ? (picture ? 'image' : media) : 'folder'}`} aria-hidden="true" data-thumb={wanted ? still.status : undefined} data-via={still.status === 'ready' ? still.via : undefined}>
      {still.status === 'ready' ? <img src={still.url} alt="" draggable={false} decoding="async" /> : <Icon size={22} aria-hidden="true" />}
      {by && <span className="aiws-dir-by" style={hueStyle(by)} title={t('aiworkspace.directory.addedBy', { name: display ?? by })} data-testid="aiws-directory-added-by" data-by={by}>{avatar ? <ObjectImage icons={[avatar]} className="aiws-avatar-img" fallback={initial(display ?? by)}/> : initial(display ?? by)}</span>}
    </span>
  )
}

// ---- uploads

/** The uploads started from this editor: progress, cancel, and why one failed (a size limit says which). */
export function UploadList({ rootId, locate }: { rootId: string; locate?: (job: UploadJob) => void }) {
  const { t } = useAiwsText()
  const store = useStore()
  const queue = uploadQueue(store)
  useSyncExternalStore(queue.subscribe, queue.snapshot)
  const jobs = queue.list(rootId)
  if (jobs.length === 0) return null
  const status = (job: UploadJob) => {
    switch (job.state) {
      case 'paused':
      case 'persisting':
      case 'waiting': return t('aiworkspace.directory.photo.waiting')
      case 'sending': return job.sent > 0 && job.total > 0 ? t('aiworkspace.directory.upload.sending', { percent: Math.min(99, Math.floor((job.sent / job.total) * 100)), sent: formatBytes(job.sent), total: formatBytes(job.total) }) : t('aiworkspace.directory.upload.preparing')
      case 'saving': return t('aiworkspace.directory.upload.saving')
      case 'done': return t(job.already ? 'aiworkspace.directory.photo.already' : 'aiworkspace.directory.photo.saved')
      case 'cancelled': return t('aiworkspace.directory.upload.cancelled')
      case 'failed': return job.error ?? ''
    }
  }
  return (
    <details className="aiws-photo-jobs">
    <summary>{jobs[0].preview && <img src={jobs[0].preview} alt=""/>}
      {jobs.length === 1 ? status(jobs[0]) : t('aiworkspace.directory.photo.saved')+' '+jobs.filter((j)=>j.state==='done').length+' / '+jobs.length+' · '+t('aiworkspace.directory.photo.failed')+' '+jobs.filter((j)=>j.state==='failed').length}
    </summary>
    <ul className="aiws-dir-uploads" data-testid="aiws-directory-uploads" aria-label={t('aiworkspace.directory.upload.list')}>
      {jobs.map((job) => {
        const running = job.state === 'persisting' || job.state === 'waiting' || job.state === 'sending' || job.state === 'saving'
        return (
          <li key={job.id} className={`aiws-dir-upload is-${job.state}`} data-testid="aiws-directory-upload-job" data-name={job.name} data-state={job.state}>
            {job.preview && <img src={job.preview} alt=""/>}
            {(job.state === 'paused' || job.state === 'failed') && <button onClick={()=>queue.retry(job.id)}>{t(job.state === 'paused'?'aiworkspace.directory.photo.resume':'aiworkspace.common.retry')}</button>}
            {job.state === 'done' && locate && <button type="button" data-testid="aiws-album-locate" onClick={event => {
              const list = event.currentTarget.closest('details')
              if (list) list.open = false
              locate(job)
            }}>{t('aiworkspace.directory.album.locate')}</button>}
            <span className="aiws-dir-upload-text">
              <span className="aiws-dir-upload-name">{job.name}</span>
              <span className={job.state === 'failed' ? 'aiws-dir-upload-error' : 'aiws-muted'} role={job.state === 'failed' ? 'alert' : undefined} data-testid="aiws-directory-upload-status">{status(job)}</span>
              {running && <progress max={job.total || 1} value={job.state === 'saving' ? job.total || 1 : job.sent} aria-label={t('aiworkspace.directory.upload.progress', { name: job.name })} />}
            </span>
            <button type="button" className="aiws-dir-icon" data-testid={running ? 'aiws-directory-upload-cancel' : 'aiws-directory-upload-dismiss'}
              aria-label={running ? t('aiworkspace.directory.upload.cancel', { name: job.name }) : t('aiworkspace.directory.upload.dismiss')} title={running ? t('aiworkspace.directory.upload.cancel', { name: job.name }) : t('aiworkspace.directory.upload.dismiss')}
              disabled={job.state === 'saving'} onClick={() => (running ? queue.cancel(job.id) : queue.dismiss(job.id))}><X size={16} aria-hidden="true" /></button>
          </li>
        )
      })}
    </ul></details>
  )
}

// ---- preview

export interface PreviewFile { key: string; name: string; member: FileMember }

/** A file's rating (目录控件 TODO §3.4): the caller's own stars — the same one again takes it back — and how many
 * people rated it. Without `onRate` (a guest) it is only shown. */
export function Stars({ rating, name, onRate, compact }: { rating: Rating; name: string; onRate: ((value: number | null) => void) | null; compact?: boolean }) {
  const { t } = useAiwsText()
  const mine = rating.mine ?? 0
  return (
    <span className={`aiws-dir-stars${compact ? ' is-compact' : ''}`} role="group" aria-label={t('aiworkspace.directory.rating.of', { name })} data-testid="aiws-directory-stars"
      data-name={name} data-mine={rating.mine ?? ''} data-total={rating.total}>
      {[1, 2, 3, 4, 5].map((value) => (
        <button key={value} type="button" className={`aiws-dir-star${value <= mine ? ' is-on' : ''}`} disabled={!onRate} aria-pressed={value <= mine} data-testid="aiws-directory-star" data-value={value}
          aria-label={t('aiworkspace.directory.rating.give', { count: value })} title={t('aiworkspace.directory.rating.give', { count: value })}
          onPointerDown={(event) => event.stopPropagation()} onClick={(event) => { event.stopPropagation(); onRate?.(value === rating.mine ? null : value) }}>
          <Star size={compact ? 14 : 18} aria-hidden="true" />
        </button>
      ))}

    </span>
  )
}

/** The preview of the files at a place: beside or under the list on a wide screen, the whole screen on a phone, where it
 * takes the title row over (`PhonePreview`: the file's name, Back closes it); previous / next go through the same files. `start` is the file opened from the list; `onShown` follows the preview's own paging. */
export function PreviewPane({ className, autoFocus, album, immersive, files, start, allowExport, reader, onRate, onShown, onClose,actions,error,raters,displayName }: { className?:string; autoFocus?:boolean; album?:boolean; immersive:boolean; error:string|null; raters:number; displayName:(id?:string)=>string; actions:(file:PreviewFile)=>ReactNode; files: PreviewFile[]; start: string; allowExport: boolean; reader: AssetReader; onRate: ((key: string, value: number | null) => void) | null; onShown: (key: string) => void; onClose: () => void }) {
  const { t } = useAiwsText()
  const portal = useWorkspaceRoot()
  const store = useStore()
  const phone = usePhone()
  const row = usePhoneTitleRow()
  const full = phone || immersive
  const [shown, setShown] = useState(start)
  const [info,setInfo] = useState(!phone)
  const touch = useRef<{x:number; y:number} | null>(null)
  const viewer = useRef<ContentPreviewHandle>(null)
  const host = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    if (!autoFocus) return
    const trigger = document.activeElement
    return () => { if (trigger instanceof HTMLElement) trigger.focus({ preventScroll: true }) }
  }, [autoFocus])
  useEffect(() => {
    const el = host.current
    if (!album || !el) return
    const preventFling = (e: TouchEvent) => {
      if (touch.current && e.cancelable) e.preventDefault()
    }
    el.addEventListener('touchmove', preventFling, { passive: false, capture: true })
    return () => el.removeEventListener('touchmove', preventFling, true)
  }, [album])
  const label = (k:string) => t(photoLabels[k])
  const startIndex = Math.max(0, files.findIndex((file) => file.key === start))
  // the list is fixed while this preview is open (its key remounts it): paging must not reset it
  const [session] = useState<PreviewSessionContext & { kind: 'list' }>(() => ({
    kind: 'list', sessionId: `aiws-dir:${store.session.workspaceId}:${start}`, currentIndex: startIndex,
    items: files.map((file) => ({ id: file.key, title: file.name, source: assetSourceOf(reader, { object_id: file.member.object_id, media_type: file.member.media_type, file_name: file.name }, file.name) })),
  }))
  const file = files.find((item) => item.key === shown) ?? files[startIndex]
  if (!file) return null
  const m = file.member
  const rating = m.rating
  const viewerProps: ContentPreviewProps = {
    ref: viewer, autoFocus, source: session.items[session.currentIndex].source, session, uiMode: 'visible', allowExport, prefetchAdjacent: false,
    onItemChanged: (item) => { setShown(item.id); onShown(item.id) }, className: 'aiws-dir-preview-body',
  }
  const body = (
    <div ref={host} className={`aiws-dir-preview aiws-preview-host${full ? ' is-full' : ''}${album ? ' is-album' : ''} ${className ?? ''}`} onTouchStartCapture={e => {
        touch.current = e.touches.length === 1 ? { x:e.touches[0].clientX, y:e.touches[0].clientY } : null
        if (album && e.target instanceof Element && (e.target.closest('button, [role=toolbar], [role=menu]')
          || (e.target instanceof HTMLVideoElement && e.touches[0].clientY > e.target.getBoundingClientRect().bottom - 50))) touch.current = null
      }}
      onTouchCancelCapture={() => { touch.current = null }}
      onTouchEndCapture={e => {
        const start = touch.current
        touch.current = null
        if (!start || e.touches.length) return
        const dx = e.changedTouches[0].clientX - start.x, dy = e.changedTouches[0].clientY - start.y
        if (!album && dy < -48) setInfo(true)
        if (!album) return
        const picture = e.currentTarget.querySelector('.aiws-dir-preview-body img')
        if (picture?.parentElement) {
          const rect = picture.getBoundingClientRect()
          if (rect.height > picture.parentElement.clientHeight + 2 || rect.width > picture.parentElement.clientWidth + 2) return
        }
        if (dy > 65 && dy > Math.abs(dx) * 1.5) onClose()
        if (mediaKindOf(m.media_type, file.name) === 'video' && Math.abs(dx) > 60 && Math.abs(dx) > Math.abs(dy) * 1.5) {
          if (dx < 0) viewer.current?.next()
          else viewer.current?.previous()
        }
      }} data-testid="aiws-directory-preview" data-name={file.name} role={full ? 'dialog' : 'region'} aria-modal={full ? true : undefined}
      aria-label={t('aiworkspace.directory.previewOf', { name: file.name })} onPointerDown={full ? stop : undefined} onKeyDown={full ? stop : undefined}>
      {/* a phone's title row names the file and closes it; elsewhere the preview's own bar does (its exit) */}
      {row ? <PhonePreview {...viewerProps} title={file.name} onClose={onClose} /> : <ContentPreview {...viewerProps} onRequestExit={onClose} />}
      {album ? actions(file) : <div className="aiws-photo-detail">
        <div className="aiws-wall-tools"><button onClick={() => setInfo(!info)} aria-expanded={info}>ⓘ</button>{actions(file)}</div>
        {info && <div>{[m.added_by && displayName(m.added_by), m.captured_local ? label('captured')+' '+m.captured_local+(m.timezone_inferred?' ('+label('inferred')+')':'') : m.captured_date,
          m.place_title,m.geo && [m.geo.lat,m.geo.lon].join(', '),m.camera?.make,m.camera?.model,m.added_at && label('added')+' '+new Date(m.added_at).toLocaleString()].filter(Boolean).join(' · ')}</div>}
        {rating && onRate && <div className="aiws-dir-preview-rating"><Stars rating={rating} name={file.name} onRate={(value) => onRate(file.key,value)}/></div>}
        {rating && <div>{rating.avg == null ? label('unrated') : <>{label('everyone')} ★ {rating.avg.toFixed(1)}
          {raters>1 && ' · '+t('aiworkspace.directory.rating.count',{count:rating.count ?? 0})}</>}
          {info && Object.entries(rating.by).map(([who,value]) => <span key={who}> · {displayName(who)} {value}</span>)}</div>}
        {error && <div role="alert" className="aiws-error">{error}</div>}
      </div>}
    </div>
  )
  return full ? createPortal(body, portal) : body
}
