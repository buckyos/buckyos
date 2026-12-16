import { useCallback, useContext, useState } from 'react'
import type { CellPayload, EntityEnvelope } from '../../api/types'
import { useLoad, useStore, useWorkspaceUi, type AnnotationMark } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { blockRegistry } from '../blocks/registry'
import { recordAnchor } from '../controls/data/focus'
import { ShellContext } from '../shell/shellContext'
import { PlaceStamp } from '../table/PlaceStamp'
import { AnnotationDraft } from './Composer'
import { Paper } from './Looks'
import { useNoteLook } from './scope'
import { NoteCard, Participants, Signature } from './Card'
import { atTarget, getNotes, who } from './model'

export function ExistingNotes({ pick, cancel, structure }: { pick: (id: string) => void; cancel: () => void; structure: boolean }) {
  const store = useStore()
  const ui = useWorkspaceUi()
  const { t } = useAiwsText()
  const [q, search] = useState('')
  const load = useCallback(async () => {
    const all = await getNotes(store, ui.entities.filter((e) => e.type_id === 'buckyos.annotation' && e.scope !== 'personal').map((e) => e.entity_id))
    const latest = new Map<string, number>()
    for (const n of all) {
      const id = n.payload.target?.entity_id
      if (id) latest.set(id, Math.max(latest.get(id) ?? 0, n.envelope.content_rev))
    }
    const score = (n: AnnotationMark) => Math.max(n.envelope.content_rev, latest.get(n.entityId) ?? 0)
    return all.filter((n) => n.payload.kind === 'note' && !n.payload.range && !n.payload.vote && n.payload.like === undefined && !n.payload.check && ui.byId.get(n.payload.target?.entity_id ?? '')?.type_id !== 'buckyos.annotation'
      && (structure || who(n) === store.session.principal)).sort((a, b) => score(b) - score(a))
  }, [store, ui.entities, ui.byId, structure])
  const { data, error } = useLoad(load)
  return <div className="aiws-note-fields">
    <input autoFocus type="search" placeholder={t('aiworkspace.blocks.note.existing')} value={q} onChange={(e) => search(e.target.value)} />
    {error && <div role="alert">{error}</div>}
    {data?.map((n) => {
      const surface = ui.byId.get(ui.byId.get(n.envelope.parent_id ?? '')?.surface_id ?? '')
      const label = surface?.title ?? surface?.name ?? ''
      if (![n.payload.body, who(n), label, n.payload.author_name].join(' ').toLowerCase().includes(q.toLowerCase())) return null
      return <button type="button" key={n.entityId} onClick={() => pick(n.entityId)}><b>{n.payload.body?.split('\n')[0] || (n.payload.image_ref && t('aiworkspace.blocks.note.image'))}</b><Signature note={n} full /> {label}</button>
    })}
    <button type="button" onClick={cancel}>{t('aiworkspace.common.cancel')}</button>
  </div>
}

export function Attached({ block, flow }: { block: EntityEnvelope; flow?: boolean }) {
  const ui = useWorkspaceUi()
  const store = useStore()
  const shell = useContext(ShellContext)
  const id = block.entity_id
  const spot = blockRegistry.get(block.view_type ?? '')?.noteSpot
  const load = useCallback(async () => {
    if (typeof spot !== 'function') return spot
    return spot((await store.readBatched<{ payload: CellPayload }>(id)).content.payload)
  }, [spot, store, id])
  const { data } = useLoad(load, block.content_rev)
  if (block.view_type === 'note') return null
  const notes = atTarget(ui.annotations, id).filter((n) => !shell?.activeSurface || !store.outline.descendants(shell.activeSurface.entity_id).some((e) => e.source_id === n.entityId))
  if (!notes.length) return null
  const compact = flow || shell?.phone
  const open = () => ui.showAnnotations(id)
  return <aside className={'aiws-attached' + (compact ? ' is-compact' : '')} data-testid={'aiws-attached-' + id}
    style={compact ? undefined : data ?? { right: -35, top: -15 }}
    onPointerDown={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()} onClick={(e) => e.stopPropagation()}>
    {compact ? <button type="button" onClick={open}><Participants notes={notes} count={notes.length} /></button> : <>
      {notes.slice(0, 3).map((n, i) => <div key={n.entityId} style={{ top: i * 14, right: i * 16 }}><NoteCard note={n} attached free /></div>)}
      {notes.length > 3 && <button type="button" onClick={open}>+{notes.length - 3}</button>}
    </>}
  </aside>
}

export function RecordNotes({ table, record, mode = 'detail' }: { table: string; record: string; mode?: 'row' | 'card' | 'detail' }) {
  const ui = useWorkspaceUi()
  const notes = atTarget(ui.annotations, table, record)
  const newest = notes.at(-1)
  const replies = notes.flatMap((note) => atTarget(ui.annotations, note.entityId))
  if (mode !== 'detail') return newest ? <button className={'aiws-record-notes is-' + mode} type="button" onPointerDown={(e) => e.stopPropagation()} onClick={(e) => { e.stopPropagation(); ui.showAnnotations(table, record) }}>
    {mode === 'card' && <span>{newest.payload.body?.split('\n')[0]} {newest.payload.resolution?.text}</span>}
    <Participants notes={[...notes, ...replies]} count={replies.filter((n) => n.payload.body?.trim()).length} />
  </button> : null
  return <RecordDiscussion key={JSON.stringify([table, record])} table={table} record={record} notes={notes} />
}

function RecordDiscussion({ table, record, notes }: { table: string; record: string; notes: AnnotationMark[] }) {
  const ui = useWorkspaceUi()
  const { t } = useAiwsText()
  const shell = useContext(ShellContext)
  const suggestion = useNoteLook(table)
  const parent = shell?.topMode === 'canvas' ? shell.activeSurface?.content_folder_id : ui.byId.get(table)?.parent_id
  const [draft, compose] = useState<ReturnType<typeof recordAnchor>>()
  const title = suggestion?.title ?? t('aiworkspace.blocks.note.discussion')
  return <div className="aiws-note-fields aiws-record-discussions">
    <b>{title}</b>
    {notes.map(n => <button type="button" key={n.entityId} onClick={() => ui.showAnnotations(n.entityId)}>
      {n.payload.style?.look || suggestion ? <Paper preview id={n.entityId} style={{ look: suggestion?.id ?? 'sticky', ...n.payload.style }}>
        <Signature note={n} /><span>{n.payload.body || (n.payload.image_ref && t('aiworkspace.blocks.note.image'))}</span>{n.payload.resolution?.text}
      </Paper> : <><Signature note={n} /> {n.payload.body?.split('\n')[0] || (n.payload.image_ref && t('aiworkspace.blocks.note.image'))} {n.payload.resolution?.text}</>}
    </button>)}
    {ui.annotate && (draft && parent ? <AnnotationDraft pending={draft} target={parent} done={() => compose(undefined)} /> :
      <button type="button" className="aiws-link" onClick={() => {
        const target = recordAnchor(table, record, title)
        if (suggestion && parent) compose(target)
        else ui.annotate?.(target)
      }}>+ {t('aiworkspace.blocks.note.start')}</button>)}
    <PlaceStamp table={table} record={record} />
  </div>
}
