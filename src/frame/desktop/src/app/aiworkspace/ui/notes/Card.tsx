import { useCallback, useContext, useState, type ReactNode } from 'react'
import { Check, Heart, MessageCircle, Pin } from 'lucide-react'
import { navigateHere } from '@controls/navigation'
import { placeItem, PLACE_SCHEMA_ID } from '@controls/map'
import type { AnnotationPayload, AssetContent, NoteRef, QueryRow } from '../../api/types'
import { useEntity, useLoad, useStore, useVersion, useWorkspaceUi, type AnnotationMark } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { readGuestName } from '../../state/guest'
import { commentsIn } from '../annotationInfo'
import { annotationOp } from '../creators'
import { sessionAssetReader } from '../media/previewGrant'
import { useAssetStill } from '../media/rendition'
import { hueStyle } from '../framework/faces'
import { FaceImage, usePeople } from '../people'
import { useRecordTitle } from '../table/recordRefs'
import { requestRecordFocus } from '../controls/data/focus'
import { ShellContext } from '../shell/shellContext'
import { Paper } from './Looks'
import { atTarget, authorName, recordTarget, tally, who } from './model'

export function Stamp({ at }: { at?: number | null }) {
  const { t, date, time, dateTime } = useAiwsText()
  if (at == null) return null
  const now = new Date()
  const day = new Date(at).toDateString()
  const today = day === now.toDateString()
  now.setDate(now.getDate() - 1)
  return <time title={dateTime(at)}>{today ? time(at) : day === now.toDateString() ? t('aiworkspace.blocks.note.yesterday') : date(at)}</time>
}

export function Participants({ notes, count }: { notes: AnnotationMark[]; count?: number }) {
  const people = usePeople()
  const { t } = useAiwsText()
  const unique = [...new Map(notes.map((n) => [who(n), n])).values()]
  if (!unique.length) return null
  const name = (n: AnnotationMark) => authorName(people, n)
  return <span className="aiws-participants" title={unique.map(name).join(', ')} data-count={unique.length}>
    {unique.slice(0, 5).map((n, i) => <span key={who(n)} className="aiws-note-face" style={hueStyle(who(n))} aria-label={name(n)}>
      {i === 4 && unique.length > 5 ? '…' : <FaceImage id={who(n)} people={people} name={name(n)} />}
    </span>)}
    {count !== undefined && <span className="aiws-message-count" aria-label={t('aiworkspace.blocks.note.replies', { count })}>{count}</span>}
  </span>
}

export function Signature({ note, full }: { note: AnnotationMark; full?: boolean }) {
  const [show, setShow] = useState(false)
  const people = usePeople()
  return <span className="aiws-note-sig" onClick={full ? undefined : (e) => { e.stopPropagation(); setShow(!show) }}>
    <Participants notes={[note]} />{(full || show) && <span>{authorName(people, note)}</span>}<Stamp at={note.envelope.created_at} />
  </span>
}

export function RecordLink({ target, about }: { target: NoteRef; about?: boolean }) {
  const { t } = useAiwsText()
  const store = useStore()
  const ui = useWorkspaceUi()
  const table = target.entity_id
  const id = target.selector.record_id
  const title = useRecordTitle(table, id)
  const place = !about && ui.byId.get(table)?.schema_id === PLACE_SCHEMA_ID
  const version = useVersion('e:' + table)
  const load = useCallback(async () => {
    if (!place) return null
    const result = await store.session.read<QueryRow>(table, { kind: 'table_record', record_id: id })
    const p = placeItem(id, result.content.values)
    return navigateHere({ ...p, address: [p.title, p.address].filter(Boolean).join(' ') })
  }, [store, place, table, id])
  const link = useLoad(load, version)
  if (title === null) return <span>{t('aiworkspace.blocks.note.deleted')}</span>
  if (place) return link.data && !link.error ? <a className="aiws-navigate" href={link.data} target="_blank" rel="noreferrer" onPointerDown={(e) => e.stopPropagation()} onClick={(e) => e.stopPropagation()}>{t('aiworkspace.blocks.note.navigate')}</a> : null
  return <button type="button" className="aiws-link" onPointerDown={(e) => e.stopPropagation()} onClick={(e) => {
    e.stopPropagation()
    const cell = ui.entities.find((b) => b.source_id === table || Object.values(b.bindings ?? {}).flat().includes(table))
    if (ui.annotationFilter) ui.showAnnotations(null)
    requestRecordFocus(store, cell?.entity_id ?? table, id)
    ui.openEntity(cell?.entity_id ?? table)
  }}>{about ? t('aiworkspace.blocks.note.about', { name: title ?? '…' }) : title}</button>
}

export function Result({ note, full, print }: { note: AnnotationMark; full?: boolean; print?: boolean }) {
  const result = note.payload.resolution
  const { t } = useAiwsText()
  if (!result) return null
  return <div className="aiws-note-result"><strong>{t('aiworkspace.blocks.note.result')}</strong>
    <span>{result.text}</span>{result.ref && !print && <RecordLink target={result.ref} />}
    {full && <small>{note.envelope.resolution_by} <Stamp at={note.envelope.resolution_at} /></small>}
  </div>
}

export function NoteCard({ note, free, print, rotated, children, onEdit, attached }: {
  note: AnnotationMark; free?: boolean; print?: boolean; rotated?: boolean; children?: ReactNode; onEdit?: () => void; attached?: boolean
}) {
  const ui = useWorkspaceUi()
  const shell = useContext(ShellContext)
  const store = useStore()
  const { t } = useAiwsText()
  const { entityId: id, payload: p } = note
  const replies = atTarget(ui.annotations, id)
  const scores = tally(p.poll, replies)
  const { people, messages, options, votes, voters } = scores
  const totals = print ? (p as { print_counts?: Record<string, number> }).print_counts : undefined
  const results = options.map((o) => ({ ...o, count: totals?.[o.id] ?? o.voters.length }))
  if (results.length > 4) results.sort((a, b) => b.count - a.count)
  const open = () => { if (!print) ui.showAnnotations(id) }
  const target = p.target?.selector?.kind === 'table_record' ? recordTarget(p.target.entity_id, String(p.target.selector.record_id)) : null
  return <Paper free={free} rotated={rotated} id={id} style={p.style}>
    <div className="aiws-paper-main" onClick={shell?.phone || attached ? open : undefined} onDoubleClick={onEdit}>
      <div className="aiws-note-head"><Signature note={note} />{target && !print && <RecordLink target={target} about />}</div>
      {(p.body || !p.image_ref) && <div className="aiws-note-body">{p.body || t('aiworkspace.blocks.note.empty')}</div>}
      {p.image_ref && <NotePhoto id={p.image_ref.entity_id} />}
      {p.checklist && <Checklist note={note} scores={scores} print={print} compact />}
      {results.length > 0 && <div className="aiws-note-results">
        {results.slice(0, print ? undefined : 4).map((o) => <div key={o.id}>
          <i style={{ width: `${o.count * 100 / Math.max(1, (p as { print_voters?: number }).print_voters ?? voters)}%` }} />
          <span>{votes.get(store.session.principal ?? '')?.includes(o.id) && '✓ '}{o.text}</span><b>{o.count}</b>
        </div>)}
      </div>}
      <Result note={note} print={print} />
    </div>
    {!print && <div className="aiws-note-controls"><Like note={note} scores={scores}/><button type="button" className="aiws-note-more" data-testid={'aiws-note-replies-' + id}
      onPointerDown={(e) => { if (!free || !shell?.phone || e.pointerType !== 'touch') e.stopPropagation() }}
      onClick={(e) => { e.stopPropagation(); ui.showAnnotations(id, undefined, 'reply') }}>
      {t('aiworkspace.blocks.note.details')}<Participants notes={people} count={messages} />
    </button></div>}
    {children}
  </Paper>
}

export function NotePhoto({ id, full }: { id: string; full?: boolean }) {
  const { t } = useAiwsText()
  const store = useStore()
  const entity = useEntity(id)
  const allowed = entity?.type_id === 'buckyos.asset-ref' && !entity.deleted && entity.capabilities.includes('read')
  const read = useCallback(async () => allowed ? store.readBatched<AssetContent>(id) : null, [store, id, allowed])
  const { data, error, loading } = useLoad(read, useVersion('e:' + id))
  const photo = allowed && !error && data?.entity_id === id && data.content_rev === entity.content_rev &&
    data.content.availability !== 'missing' && data.content.availability !== 'corrupt' ? data.content.payload : null
  const file = photo?.media_type?.startsWith('image/') ? photo : null
  const name = file?.file_name ?? t('aiworkspace.blocks.note.image')
  const still = useAssetStill(sessionAssetReader(store.session), file, name, full ? { width: 560, height: 540 } : { width: 240, height: 180 })
  const [failed, markFailed] = useState<string>()
  const pending = loading || (!!file && still.status === 'loading')
  return <div className="aiws-note-photo" data-testid="aiws-note-photo" data-print-pending={pending || undefined}>
    {file && still.status === 'ready' && failed !== still.url
      ? <img src={still.url} draggable={false} onError={() => markFailed(still.url)} alt={name} />
      : <span>{t(pending ? 'aiworkspace.extension.loadingImage' : 'aiworkspace.blocks.note.imageUnavailable')}</span>}
  </div>
}

type Scores = ReturnType<typeof tally>
type Printed = { print_checked?: string[]; print_likes?: number; print_messages?: number }

function useReaction(note: AnnotationMark) {
  const ui = useWorkspaceUi()
  const store = useStore()
  const { t } = useAiwsText()
  const shell = useContext(ShellContext)
  const [pending, setPending] = useState(false)
  const folder = note.envelope.parent_id
  const allowed = !pending && !!ui.annotate && !!folder && commentsIn(store, folder) && note.envelope.capabilities.includes('comment')
  const react = async (action: Pick<AnnotationPayload, 'like' | 'check'>) => {
    if (!allowed || !folder) return
    setPending(true)
    try {
      const op = annotationOp(store.core, store.outline.childrenOf(folder), folder, { target: { entity_id: note.entityId }, label: '' },
        '', shell?.identity.guest ? readGuestName() : undefined)
      Object.assign(op.payload as object, action)
      const label = t(action.check ? 'aiworkspace.blocks.note.title' : action.like ? 'aiworkspace.blocks.note.like' : 'aiworkspace.blocks.note.unlike')
      await store.submit({ editId: 'reaction:' + note.entityId + ':' + (action.check?.id ?? 'like'), label, operations: [op] })
    } finally {
      setPending(false)
    }
  }
  return { react, allowed }
}

export function Like({ note, scores }: { note: AnnotationMark; scores: Scores }) {
  const { t } = useAiwsText()
  const store = useStore()
  const { react, allowed } = useReaction(note)
  const liked = scores.likes.has(store.session.principal ?? '')
  const label = t(liked ? 'aiworkspace.blocks.note.unlike' : 'aiworkspace.blocks.note.like')
  return <button type="button" className="aiws-note-like" aria-label={label} title={label} aria-pressed={liked}
    disabled={!allowed} onPointerDown={e => e.stopPropagation()} onClick={e => { e.stopPropagation(); void react({ like: !liked }) }}>
    <Heart size={16} />{scores.likes.size}
  </button>
}

export function Checklist({ note, scores, print, compact }: { note: AnnotationMark; scores: Scores; print?: boolean; compact?: boolean }) {
  const { react, allowed } = useReaction(note)
  const saved = print ? (note.payload as Printed).print_checked : undefined
  return <div className="aiws-note-checks">{note.payload.checklist?.slice(0, compact ? 3 : undefined).map(({ id, text }) => {
    const checked = saved?.includes(id) ?? scores.checks.get(id) ?? false
    const content = <><i>{checked && <Check size={16}/>}</i><span>{text}</span></>
    return print || !allowed ? <span key={id} aria-disabled="true" data-checked={checked}>{content}</span>
      : <button key={id} type="button" role="checkbox" aria-checked={checked} onPointerDown={e => e.stopPropagation()}
        onClick={e => { e.stopPropagation(); void react({ check: { id, checked: !checked } }) }}>{content}</button>
  })}</div>
}

export function WallNoteCard({ note, replies, pinned, print, onOpen }: {
  note: AnnotationMark; replies: AnnotationMark[]; pinned?: boolean; print?: boolean; onOpen: (reply?: boolean) => void
}) {
  const { t } = useAiwsText()
  const people = usePeople()
  const { payload: p, entityId: id } = note
  const scores = tally(p.poll, replies)
  const [line, ...rest] = (p.body ?? '').trim().split('\n')
  const title = (rest.length && [...line].length <= 10) || p.image_ref ? line : ''
  const body = title ? rest.join('\n').trim() : p.body
  const totals = print ? p as Printed : undefined
  return <Paper id={id} style={p.style} wall free onClick={print ? undefined : () => onOpen()}>
    {pinned && <span className="aiws-note-pinned" aria-label={t('aiworkspace.blocks.note.fixed')}><Pin size={15} /></span>}
    <div className="aiws-note-summary">
      {title && <strong>{title}</strong>}
      {p.image_ref ? <NotePhoto id={p.image_ref.entity_id}/> : <>
        {body && <div className="aiws-note-body">{body}</div>}
        {p.checklist && <Checklist note={note} scores={scores} print={print} compact />}
        {p.resolution && <Result note={note} print />}
      </>}
    </div>
    <footer className="aiws-note-footer">
      <Participants notes={[note]}/><span>{authorName(people, note)}</span>
      {print ? <><Heart size={16}/>{totals?.print_likes ?? scores.likes.size}<MessageCircle size={16}/>{totals?.print_messages ?? scores.messages}</> : <>
        <Like note={note} scores={scores}/>
        <button type="button" data-testid={'aiws-note-replies-' + id} aria-label={t('aiworkspace.blocks.note.replies', { count: scores.messages })}
          onPointerDown={e => e.stopPropagation()} onClick={e => { e.stopPropagation(); onOpen(true) }}>
          <MessageCircle size={16}/>{scores.messages}
        </button>
      </>}
    </footer>
  </Paper>
}
