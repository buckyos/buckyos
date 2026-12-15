import { useCallback, useContext, useState, type ReactNode } from 'react'
import { navigateHere } from '@controls/navigation'
import { placeItem, PLACE_SCHEMA_ID } from '@controls/map'
import type { NoteRef, QueryRow } from '../../api/types'
import { isGuestPrincipal } from '../../api/transport'
import { guestLabel } from '../../state/guest'
import { useLoad, useStore, useVersion, useWorkspaceUi, type AnnotationMark } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { hueStyle } from '../framework/faces'
import { FaceImage, usePeople, type People } from '../people'
import { useRecordTitle } from '../table/recordRefs'
import { requestRecordFocus } from '../controls/data/focus'
import { ShellContext } from '../shell/shellContext'
import { Paper } from './Looks'
import { atTarget, recordTarget, tally, who } from './model'

export function Stamp({ at }: { at?: number | null }) {
  const { t, date, time, dateTime } = useAiwsText()
  if (at == null) return null
  const now = new Date()
  const day = new Date(at).toDateString()
  const today = day === now.toDateString()
  now.setDate(now.getDate() - 1)
  return <time title={dateTime(at)}>{today ? time(at) : day === now.toDateString() ? t('aiworkspace.blocks.note.yesterday') : date(at)}</time>
}

function authorName(people: People, note: AnnotationMark) {
  const id = who(note)
  return people.nameOf(id, note.payload.author_name?.trim() || (isGuestPrincipal(id) ? guestLabel(id) : undefined))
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
    requestRecordFocus(cell?.entity_id ?? table, id)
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
  const { people, messages, options, votes, voters } = tally(p.poll, replies)
  const totals = print ? (p as { print_counts?: Record<string, number> }).print_counts : undefined
  const results = options.map((o) => ({ ...o, count: totals?.[o.id] ?? o.voters.length }))
  if (results.length > 4) results.sort((a, b) => b.count - a.count)
  const open = () => { if (!print) ui.showAnnotations(id) }
  const target = p.target?.selector?.kind === 'table_record' ? recordTarget(p.target.entity_id, String(p.target.selector.record_id)) : null
  return <Paper free={free} rotated={rotated} id={id} style={p.style}>
    <div className="aiws-paper-main" onClick={shell?.phone || attached ? open : undefined} onDoubleClick={onEdit}>
      <div className="aiws-note-head"><Signature note={note} />{target && !print && <RecordLink target={target} about />}</div>
      <div className="aiws-note-body">{p.body || t('aiworkspace.blocks.note.empty')}</div>
      {results.length > 0 && <div className="aiws-note-results">
        {results.slice(0, print ? undefined : 4).map((o) => <div key={o.id}>
          <i style={{ width: `${o.count * 100 / Math.max(1, (p as { print_voters?: number }).print_voters ?? voters)}%` }} />
          <span>{votes.get(store.session.principal ?? '')?.includes(o.id) && '✓ '}{o.text}</span><b>{o.count}</b>
        </div>)}
      </div>}
      <Result note={note} print={print} />
    </div>
    {!print && <button type="button" className="aiws-note-more" data-testid={'aiws-note-replies-' + id}
      onPointerDown={(e) => { if (!free || !shell?.phone || e.pointerType !== 'touch') e.stopPropagation() }}
      onClick={(e) => { e.stopPropagation(); open() }}>
      {t('aiworkspace.blocks.note.details')}<Participants notes={people} count={messages} />
    </button>}
    {children}
  </Paper>
}
