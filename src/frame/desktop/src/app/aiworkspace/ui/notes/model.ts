import { randomId } from '../../api/ids'
import { isGuestPrincipal } from '../../api/transport'
import type { AnnotationRead, NoteItem, NotePoll, NoteRef, Operation } from '../../api/types'
import { guestLabel } from '../../state/guest'
import type { AnnotationMark } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import type { People } from '../people'

export function markOf(read: AnnotationRead): AnnotationMark {
  return { entityId: read.entity_id, envelope: read, payload: read.content.payload, anchor: read.content.anchor }
}

export const who = (a: AnnotationMark) => a.payload.author ?? a.envelope.created_by ?? ''
export function authorName(people: People, note: AnnotationMark) {
  const id = who(note)
  return people.nameOf(id, note.payload.author_name?.trim() || (isGuestPrincipal(id) ? guestLabel(id) : undefined))
}

export const when = (a: AnnotationMark) => a.envelope.created_seq ?? a.envelope.life_rev
export function atTarget(all: AnnotationMark[], id: string, record?: string) {
  return all.filter(({ payload: p }) => p.kind === 'note' && p.target?.entity_id === id &&
    (record ? p.target.selector?.kind === 'table_record' && p.target.selector.record_id === record : !p.target.selector || p.target.selector.kind === 'entity'))
    .sort((a, b) => when(a) - when(b) || (a.payload.reaction_order ?? 0) - (b.payload.reaction_order ?? 0) ||
      (a.entityId < b.entityId ? -1 : a.entityId > b.entityId ? 1 : 0))
}

export function tally(poll: NotePoll | undefined, replies: AnnotationMark[]) {
  const votes = new Map<string, string[]>()
  const people = new Map<string, AnnotationMark>()
  const likes = new Set<string>()
  const checks = new Map<string, boolean>()
  let messages = 0
  for (const reply of replies) {
    const id = who(reply)
    const { body, vote, like, check } = reply.payload
    if (like === true) likes.add(id)
    if (like === false) likes.delete(id)
    if (check) checks.set(check.id, check.checked)
    if (body?.trim()) messages++
    if (body?.trim() || vote) people.set(id, reply)
    if (vote) votes.set(id, vote.filter((v) => poll?.options.some((o) => o.id === v)))
  }
  const options = (poll?.options ?? []).map((o) => ({ ...o, voters: [...people.values()].filter((p) => votes.get(who(p))?.includes(o.id)) }))
  return { votes, options, messages, likes, checks, people: [...people.values()], voters: [...votes.values()].filter((ids) => ids.length).length }
}

export function recordTarget(table: string, record: string): NoteRef {
  return { entity_id: table, selector: { kind: 'table_record', record_id: record } }
}

export const setNoteKey = (note: AnnotationMark, key: string, value: unknown, rev = note.envelope.content.key_revs[key] ?? 0): Operation =>
  ({ op: value === undefined ? 'entity.unset_keys' : 'entity.set_keys', entity_id: note.entityId,
    keys: [{ key, ...(value === undefined ? {} : { value }), expect: { rev } }] } as Operation)

export function moveNote(note: AnnotationMark, target?: string): Operation {
  const keys = ['target', ...['range', 'context'].filter((k) => k in note.payload)]
  return { op: 'entity.set_keys', entity_id: note.entityId, keys: keys.map((key) => ({
    key, value: key === 'target' && target ? { entity_id: target } : null, expect: { rev: note.envelope.content.key_revs[key] ?? 0 },
  })) } as Operation
}

export async function getNotes(store: WorkspaceStore, ids: string[]) {
  const notes: AnnotationMark[] = []
  for (let i = 0; i < ids.length; i += 100) {
    const rows = await store.session.readMany(ids.slice(i, i + 100).map((entity_id) => ({ entity_id })))
    for (const row of rows) if (!('error' in row) && row.type_id === 'buckyos.annotation') notes.push(markOf(row as AnnotationRead))
  }
  return notes
}

export function newPoll(): NotePoll {
  return { options: Array.from({ length: 2 }, () => ({ id: randomId('o'), text: '' })) }
}

export type StartNote = { wall?: string; surface?: string; mirrorId?: string; after?: string; at?: 'top' | 'bottom'; about?: NoteRef }
export type NotePost = {
  body: string; poll?: NotePoll; look: string; target?: NoteRef; color?: string
  image?: { object_id: string; file_name: string }; notify_all?: boolean; checklist?: NoteItem[]
}

