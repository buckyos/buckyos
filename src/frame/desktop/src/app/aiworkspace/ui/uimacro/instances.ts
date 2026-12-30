/* What a person has picked or typed in one Block instance of this window, for the buttons that read it: the current or
 * ticked records of a table or to-do view, a form that was not submitted, the outputs of a running HTML control. Kept
 * by Block id, never by its data: two views of a table have their own. A view keeps its picked record while it is not
 * mounted and shows it again, so what a button reads is what the person sees. */

import { useCallback, useEffect, useRef, useSyncExternalStore } from 'react'
import type { FieldDef, Json } from '../../api/types'
import { Emitter, perWorkspace } from '../../state/emitter'
import { useStore } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import { plain } from '../extensions/bridge'

export interface InstancePick { sourceId: string; ids: readonly string[] }
export interface FormDraft { values: Record<string, Json>; invalid: Record<string, string> }
export type OutputReader = (name: string) => Promise<Json>

const instancesOf = perWorkspace(() => ({ picks: new Map<string, InstancePick>(), forms: new Map<string, () => FormDraft>(), outputs: new Map<string, OutputReader>(), emitter: new Emitter() }))

/** The records picked in the Block `cellId`; an empty list: none. */
export function publishPick(store: WorkspaceStore, cellId: string, sourceId: string, ids: readonly string[]) {
  const { picks, emitter } = instancesOf(store)
  const before = picks.get(cellId)
  if (before ? before.sourceId === sourceId && before.ids.length === ids.length && before.ids.every((id, i) => id === ids[i]) : ids.length === 0) return
  if (ids.length) picks.set(cellId, { sourceId, ids: [...ids] })
  else picks.delete(cellId)
  emitter.emit()
}

export function pickOf(store: WorkspaceStore, cellId: string): InstancePick | undefined {
  return instancesOf(store).picks.get(cellId)
}

export function usePick(cellId: string): InstancePick | undefined {
  const store = useStore()
  const { emitter } = instancesOf(store)
  return useSyncExternalStore(emitter.subscribe, useCallback(() => pickOf(store, cellId), [store, cellId]))
}

/** A mounted form of the Block `cellId`: `read` says what is typed in it now. Returns what takes it away. */
export function publishForm(store: WorkspaceStore, cellId: string, read: () => FormDraft): () => void {
  const { forms } = instancesOf(store)
  forms.set(cellId, read)
  return () => { if (forms.get(cellId) === read) forms.delete(cellId) }
}

/** Publish the form of `cellId` while the calling component shows it. */
export function usePublishedForm(cellId: string | null, read: () => FormDraft) {
  const store = useStore()
  const latest = useRef(read)
  useEffect(() => { latest.current = read })
  useEffect(() => (cellId ? publishForm(store, cellId, () => latest.current()) : undefined), [store, cellId])
}

/** A form's values and what is wrong with them, by field name. */
export function namedValues(fields: readonly FieldDef[], values: Record<string, Json>): Record<string, Json> {
  return Object.fromEntries(fields.filter((field) => !field.submitter && values[field.field_id] !== undefined).map((field) => [field.name, plain(field, values[field.field_id]) ?? null]))
}
export function namedReasons(fields: readonly FieldDef[], reasons: Record<string, string>): Record<string, string> {
  return Object.fromEntries(Object.entries(reasons).map(([id, reason]) => [fields.find((field) => field.field_id === id)?.name ?? id, reason]))
}

/** A running HTML control of the Block `cellId`: `read` asks it for an output. */
export function publishOutputs(store: WorkspaceStore, cellId: string, read: OutputReader): () => void {
  const { outputs } = instancesOf(store)
  outputs.set(cellId, read)
  return () => { if (outputs.get(cellId) === read) outputs.delete(cellId) }
}

export interface InstanceSnapshot {
  picks: ReadonlyMap<string, InstancePick>
  forms: ReadonlyMap<string, FormDraft>
  outputs: ReadonlyMap<string, Promise<Json>>
}

/** What these Blocks hold now: taken when the button is pressed, before the press takes the focus from them. */
export function snapshotInstances(store: WorkspaceStore, wanted: { cellId: string; output?: string }[]): InstanceSnapshot {
  const { picks, forms, outputs } = instancesOf(store)
  const out = { picks: new Map<string, InstancePick>(), forms: new Map<string, FormDraft>(), outputs: new Map<string, Promise<Json>>() }
  for (const { cellId, output } of wanted) {
    const pick = picks.get(cellId)
    if (pick) out.picks.set(cellId, pick)
    const form = forms.get(cellId)
    if (form) out.forms.set(cellId, structuredClone(form()))
    const read = output === undefined ? undefined : outputs.get(cellId)
    if (read && output !== undefined) {
      const value = read(output)
      value.catch(() => undefined)
      out.outputs.set(`${cellId}/${output}`, value)
    }
  }
  return out
}
