import { footprintActionKey } from '../../table/appearance'
import { FOOTPRINT_SCHEMA_ID, isTimeZone, recordRefId } from 'buckyos'
import { useAiwsText } from '../../../useAiwsText'
import { useRecords } from './records'

export function LinkedFootprints({ source, field, target, id }: {
  source?: string; field: 'place' | 'item'; target: string; id: string
}) {
  const { snapshot } = useRecords(source)
  const { t, intl } = useAiwsText()
  if (snapshot.schemaId !== FOOTPRINT_SCHEMA_ID || snapshot.loading || snapshot.error ||
    !snapshot.fields.some(f => f.field_id === field && f.ref_table === target)) return null
  const rows = snapshot.rows.filter(({ values }) =>
    (values.attribution === 'self' || values.attribution === 'signed') && recordRefId(values[field],target) === id)
    .sort((a,b) => String(a.values.occurred_at).localeCompare(String(b.values.occurred_at)))
  if (!rows.length) return null
  return <div className="aiws-linked-footprints">
    <b>{t('aiworkspace.foot.linked')}</b>
    {rows.map(({ record_id, values }) => {
      const timeZone = typeof values.tz === 'string' && isTimeZone(values.tz) ? values.tz : 'UTC'
      const time = new Date(String(values.occurred_at)).toLocaleString(intl, { timeZone, dateStyle: 'medium', timeStyle: 'short' })
      return <div key={record_id}><time>{time} {timeZone}</time> · {t('aiworkspace.foot.event', {
        people: String(values.attribution === 'signed' ? values.actor : values.added_by), action: t(footprintActionKey(values.kind)), place: String(values.place_name),
      })}</div>
    })}
  </div>
}
