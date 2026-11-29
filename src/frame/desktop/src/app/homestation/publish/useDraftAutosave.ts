/* Drafts are kept by the HomeStation service (P4): the composer saves about two seconds after typing stops, when the
 * page is hidden and when it goes away. One draft per composer session; publishing or discarding ends it. */

import { useCallback, useEffect, useRef } from 'react'
import type { DraftInput, DraftView } from '../datamodel/types'
import { useHomeStationStore } from '../store/context'

const PAUSE_MS = 2000

interface AutosaveState {
  id: string | null
  saved: string
  timer: number
  chain: Promise<void>
  stopped: boolean
  /** The draft was opened, not created, here: discarding puts it back as it was. */
  original: DraftView | null
  createdHere: boolean
}

const keyOf = (draft: DraftInput) => JSON.stringify(draft)

export function useDraftAutosave({ enabled, initial, snapshot }: { enabled: boolean; initial: DraftView | null; snapshot: () => DraftInput | null }) {
  const store = useHomeStationStore()
  const state = useRef<AutosaveState>({
    id: initial?.id ?? null,
    saved: initial ? keyOf({ mode: initial.mode, input: initial.input, ...(initial.scheduleAt ? { scheduleAt: initial.scheduleAt } : {}) }) : '',
    timer: 0,
    chain: Promise.resolve(),
    stopped: false,
    original: initial,
    createdHere: false,
  })
  const latest = useRef(snapshot)
  useEffect(() => {
    latest.current = snapshot
  })

  const saveNow = useCallback((override?: DraftInput): Promise<void> => {
    const current = state.current
    window.clearTimeout(current.timer)
    if (!enabled || current.stopped) return current.chain
    current.chain = current.chain.then(async () => {
      if (current.stopped) return
      const draft = override ?? latest.current()
      if (!draft) return
      const key = keyOf(draft)
      if (key === current.saved) return
      const view = await store.saveDraft(draft, current.id ?? undefined)
      if (!current.id) current.createdHere = true
      current.id = view.id
      current.saved = key
    }).catch(() => undefined)
    return current.chain
  }, [enabled, store])

  const schedule = useCallback(() => {
    const current = state.current
    if (!enabled || current.stopped) return
    window.clearTimeout(current.timer)
    current.timer = window.setTimeout(() => void saveNow(), PAUSE_MS)
  }, [enabled, saveNow])

  /** No more saves (publishing): waits for one in flight. */
  const stop = useCallback(async () => {
    const current = state.current
    current.stopped = true
    window.clearTimeout(current.timer)
    await current.chain
  }, [])

  /** Throws away what this session saved: a new draft is deleted, an opened one goes back to how it was. */
  const discard = useCallback(async () => {
    await stop()
    const current = state.current
    if (!current.id) return
    if (current.createdHere) await store.deleteDraft(current.id)
    else if (current.original && current.saved !== keyOf({ mode: current.original.mode, input: current.original.input, ...(current.original.scheduleAt ? { scheduleAt: current.original.scheduleAt } : {}) })) {
      await store.saveDraft({ mode: current.original.mode, input: current.original.input, scheduleAt: current.original.scheduleAt ?? null }, current.id)
    }
  }, [stop, store])

  /** A fresh session after publishing: the next post is a new draft. */
  const restart = useCallback(() => {
    state.current = { id: null, saved: '', timer: 0, chain: Promise.resolve(), stopped: false, original: null, createdHere: false }
  }, [])

  const draftId = useCallback(() => state.current.id, [])

  useEffect(() => {
    const flush = () => void saveNow()
    const onVisibility = () => { if (document.visibilityState === 'hidden') flush() }
    window.addEventListener('pagehide', flush)
    document.addEventListener('visibilitychange', onVisibility)
    return () => {
      window.removeEventListener('pagehide', flush)
      document.removeEventListener('visibilitychange', onVisibility)
      void saveNow()
    }
  }, [saveNow])

  return { schedule, saveNow, stop, discard, restart, draftId }
}

export type DraftAutosave = ReturnType<typeof useDraftAutosave>
