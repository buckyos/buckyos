import type { ClipboardEvent } from 'react'
import type { LatLon } from '@controls/map'
import { parsePoint, parsePointPaste } from '@controls/tabledefs'
import type { useAiwsText } from '../../useAiwsText'
import type { DraftFieldDef, useDraftRecord } from './RecordForm'

type T = ReturnType<typeof useAiwsText>['t']

export function pastePoint(event: ClipboardEvent<HTMLInputElement>, apply: (point: LatLon | null) => void) {
  if (event.currentTarget.disabled) return
  const point = parsePointPaste(event.clipboardData.getData('text/plain'))
  if (point === undefined) return
  event.preventDefault()
  event.stopPropagation()
  apply(point)
}

export function pointMessage(t: T, reason: 'both' | 'number' | 'range'): string {
  return t(reason === 'both' ? 'aiworkspace.table.form.pointBoth' : 'aiworkspace.table.form.pointRange')
}

/** Why the pair a draft holds cannot be added, or null. */
export function pointDraftProblem(t: T, lat: DraftFieldDef, lon: DraftFieldDef, draft: ReturnType<typeof useDraftRecord>): string | null {
  const parsed = parsePoint(String(draft.rawFor(lat)), String(draft.rawFor(lon)))
  return parsed.ok ? null : pointMessage(t, parsed.reason)
}
