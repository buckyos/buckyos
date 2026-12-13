import { useState } from 'react'
import { recordAt } from '@controls/stops'
import type { CellPayload, KeyedContent } from '../../api/types'
import { useReadOnlyReason, useStore, useWorkspaceUi } from '../../state/hooks'
import { setConfigOp } from '../../state/settings'
import { useAiwsText } from '../../useAiwsText'
import { useRecords } from '../controls/data/records'
import { listDirectory } from '../directory/listing'
import { DirDialog } from '../directory/parts'
import { fill, type PhotoConfig, type Picked } from '../directory/photos'
import type { Trip } from './pages'

type Candidate = { object_id: string; group: string; name: string; score: number }
type Review = {
  revs: Record<string, number>
  original: Picked[]
  choices: Candidate[]
  titles: Map<string, string>
  selected: Set<string>
}

export function SelectMemories({ trip }: { trip: Trip }) {
  const store = useStore()
  const ui = useWorkspaceUi()
  const readOnly = useReadOnlyReason()
  const { t } = useAiwsText()
  const { snapshot: visits } = useRecords(trip.footprints.entity_id)
  const { snapshot: plan } = useRecords(trip.stops.entity_id)
  const [review, setReview] = useState<Review>()
  const [busy, setBusy] = useState(false)
  const cellId = trip.memory.entity_id + '-highlights'
  const cell = ui.byId.get(cellId)
  if (readOnly || !cell?.capabilities.includes('update') || cell.source_id !== trip.photos.entity_id ||
    cell.parent_id !== trip.memory.entity_id) return null
  const prepare = async () => {
    const { content } = await store.session.read<KeyedContent<CellPayload>>(cellId)
    const original = (content.payload.config as PhotoConfig)?.picks ?? []
    const listing = await listDirectory(store, trip.photos.entity_id, {
      places: trip.places.entity_id, items: trip.stops.entity_id, footprints: trip.footprints.entity_id,
      base_date: { ...trip.summary, field_id: 'start_date' }, ...(plan.base?.tz ? { timezone: plan.base.tz } : {}),
    })
    if (!listing || listing.truncated) throw new Error(t('aiworkspace.scene.trip.incomplete'))
    const selected = new Set<string>()
    for (const row of visits.rows) {
      const group = recordAt(row.values.place, trip.places.entity_id)
      if (group && ['signed', 'self'].includes(String(row.values.attribution))) selected.add(group)
    }
    const titles = new Map<string, string>()
    const choices: Candidate[] = []
    for (const [name, file] of Object.entries(listing.members)) {
      if (file.kind !== 'file' || !/^(image|video)(\/|$)/.test(file.media || file.media_type || '')) continue
      const group = file.place ?? ''
      titles.set(group, file.place_title || group || t('aiworkspace.scene.trip.noPlace'))
      choices.push({ name, group, object_id: file.object_id, score: file.rating?.total ?? 0 })
    }
    choices.sort((a, b) => b.score - a.score || a.name.localeCompare(b.name))
    setReview({ revs: content.key_revs, original, choices, titles, selected })
  }
  const run = async (task: () => Promise<void>) => {
    setBusy(true)
    try { await task() } catch (e) { store.notify('error', String(e)) } finally { setBusy(false) }
  }
  const additions = review ? fill(review.original.map(p => ({ ...p, manual: true })),
    review.choices.filter(c => review.selected.has(c.group)), 5).slice(review.original.length) : []
  const save = async () => {
    if (!review || !additions.length) return
    const picks = [...review.original, ...additions.map(p => ({ ...p, manual: true }))]
    const outcome = await store.submit({ editId: 'memories:' + cellId, label: t('aiworkspace.scene.trip.addHighlights'),
      operations: [setConfigOp(cellId, { picks }, review.revs)] })
    if (outcome.status !== 'accepted') throw new Error(t('aiworkspace.scene.trip.reviewPicks'))
    setReview(undefined)
  }
  return <>
    <button data-testid="trip-suggest" disabled={busy || visits.loading || plan.loading} onClick={() => void run(prepare)}>{t('aiworkspace.scene.trip.suggestHighlights')}</button>
    {review && <DirDialog label={t('aiworkspace.scene.trip.reviewAdditions')} testId="trip-review" onClose={() => setReview(undefined)}
      actions={<button className="is-primary" data-testid="trip-add-picks" disabled={!additions.length || busy} onClick={() => void run(save)}>{t('aiworkspace.scene.trip.confirmAdditions')} +{additions.length}</button>}>
      <p>{t('aiworkspace.scene.trip.pickHelp')}</p>
      {!review.titles.size && <p>{t('aiworkspace.directory.photo.noMatch')}</p>}
      {[...review.titles].map(([group, title]) => <div key={group}>
        <label><input type="checkbox" checked={review.selected.has(group)} onChange={e => {
          const selected = new Set(review.selected)
          if (e.target.checked) selected.add(group)
          else selected.delete(group)
          setReview({ ...review, selected })
        }}/>{title}</label>
        {additions.filter(p => p.group === group).map(p => <p key={p.object_id}>+ {review.choices.find(c => c.object_id === p.object_id)?.name}</p>)}
      </div>)}
    </DirDialog>}
  </>
}
