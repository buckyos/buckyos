import { useContext } from 'react'
import { recordAt } from '@controls/stops'
import { useStore, useWorkspaceUi, useReadOnlyReason, type AnnotationMark } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useSurfaceConfig } from '../canvas/surfaceManage'
import { useRecords } from '../controls/data/records'
import { ShellContext } from '../shell/shellContext'
import { change, tripOf } from './pages'

function Selection({ note, surfaceId }: { note: AnnotationMark; surfaceId: string }) {
  const store = useStore()
  const ui = useWorkspaceUi()
  const blocked = useReadOnlyReason()
  const { t } = useAiwsText()
  const trip = tripOf(useSurfaceConfig(surfaceId).config.trip)
  const { snapshot: plan } = useRecords(trip?.stops.entity_id)
  const { snapshot: groups } = useRecords(trip?.choices.entity_id)
  if (!trip || blocked || plan.error || groups.error || !ui.byId.get(trip.choices.entity_id)?.capabilities.includes('update')) return null
  const origin = recordAt(note.payload.target, trip.stops.entity_id)
  const target = recordAt(note.payload.resolution?.ref, trip.places.entity_id)
  const groupId = recordAt(plan.rows.find(r => r.record_id === origin)?.values.choice, trip.choices.entity_id)
  const group = groups.rows.find(g => g.record_id === groupId)
  if (!group || !target) return null
  return plan.rows.filter(row => recordAt(row.values.choice, trip.choices.entity_id) === groupId && recordAt(row.values.place, trip.places.entity_id) === target)
    .map(row => <button type="button" key={row.record_id} disabled={recordAt(group.values.selected, trip.stops.entity_id) === row.record_id}
      data-testid={'trip-adopt-' + row.record_id} onClick={async () => {
        const selected = { ...trip.stops, version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id: row.record_id } }
        const result = await store.submit({ editId: 'choice:' + groupId, label: String(row.values.title), operations: [change(trip.choices, group, { selected })] })
        if (result.status === 'accepted') store.notify('info', t('aiworkspace.scene.trip.adopted'))
        else store.notify('error', t('aiworkspace.scene.trip.notAdopted'))
      }}>{t('aiworkspace.scene.trip.adopt')} · {String(row.values.title)}</button>)
}

export function AdoptChoice({ note }: { note: AnnotationMark }) {
  const id = useContext(ShellContext)?.activeSurface?.entity_id
  return id && note.payload.resolution?.ref && note.payload.target?.selector?.kind === 'table_record' ? <Selection note={note} surfaceId={id}/> : null
}
