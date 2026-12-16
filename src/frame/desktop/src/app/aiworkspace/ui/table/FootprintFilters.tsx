import { useProjectedRecords, useRecords } from '../controls/data/records'
import { useAiwsText } from '../../useAiwsText'
import type { FilterNode } from '../../api/types'
import { intersectFilters } from '../../api/tableQuery'
import { footprintActionKey } from './appearance'
import { conditionsOf, withoutCondition } from './model'

export function FootprintFilters({ source, view, roster, filter, set }: {
  source: string; view?: string; roster?: string; filter?: FilterNode | null; set: (value: FilterNode | null) => void
}) {
  const { t } = useAiwsText()
  const visits = useProjectedRecords(source, view)
  const { snapshot: members } = useRecords(roster)
  const people = new Map<string, string>()
  const places = new Map<string, string>()
  const kinds = new Map(['arrive','leave','checkin'].map(k => [k, t(footprintActionKey(k))]))
  const names = new Map(members.rows.filter(r => r.values.did).map(r => [r.values.did, r.values.title]))
  const users = new Map(members.rows.filter(r => r.values.user_id).map(r => [r.values.user_id, r.values.title]))
  for (const { values: v } of visits.rows) {
    if (typeof v.actor === 'string') people.set(v.actor, String(names.get(v.actor) || (v.attribution === 'self' && (users.get(v.added_by) || v.added_by)) || v.actor))
    if (typeof v.place_name === 'string') places.set(v.place_name, v.place_name)
  }
  const select = (field_id: string, label: string, options: Map<string, string>) => {
    const terms = conditionsOf(filter)
    const index = terms.findIndex(c => c?.field_id === field_id && c.operator === 'eq')
    const current = String(terms[index]?.value ?? '')
    const rest = filter && index >= 0 ? withoutCondition(filter, index) : filter ?? null
    if (current && !options.has(current)) options.set(current, current)
    return <select aria-label={label} value={current} data-testid={'foot-filter-' + field_id} onChange={e => {
      const value = e.target.value
      set(value ? intersectFilters(rest, { op: 'cmp', field_id, operator: 'eq', value }) : rest)
    }}>
      <option value="">{label}</option>
      {[...options].map(([id, name]) => <option key={id} value={id}>{name}</option>)}
    </select>
  }
  return <div className="aiws-foot-filters">
    {select('actor', t('aiworkspace.foot.allMembers'), people)}
    {select('place_name', t('aiworkspace.foot.allPlaces'), places)}
    {select('kind', t('aiworkspace.foot.allKinds'), kinds)}
  </div>
}
