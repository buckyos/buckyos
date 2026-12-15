import { parsePoint } from '@controls/tabledefs'
import type { useAiwsText } from '../../useAiwsText'
import type { DraftFieldDef, useDraftRecord } from './RecordForm'

type T = ReturnType<typeof useAiwsText>['t']

export function pointMessage(t: T, reason: 'both' | 'number' | 'range'): string {
  return t(reason === 'both' ? 'aiworkspace.table.form.pointBoth' : 'aiworkspace.table.form.pointRange')
}

/** Why the pair a draft holds cannot be added, or null. */
export function pointDraftProblem(t: T, lat: DraftFieldDef, lon: DraftFieldDef, draft: ReturnType<typeof useDraftRecord>): string | null {
  const parsed = parsePoint(String(draft.rawFor(lat)), String(draft.rawFor(lon)))
  return parsed.ok ? null : pointMessage(t, parsed.reason)
}
