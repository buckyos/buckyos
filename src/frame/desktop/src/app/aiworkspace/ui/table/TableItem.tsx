import { MapPin } from 'lucide-react'
import { PlaceLink } from './recordRefs'
import { ndn } from 'buckyos'
import type { QueryRow } from '../../api/types'
import type { AiwsUiText } from '../../useAiwsText'
import type { Column } from './model'
import { footprintActionKey, type ItemStyle } from './appearance'
import { FootprintMedia } from './FootprintMedia'

export function styledItem(style: ItemStyle, row: QueryRow, columns: Column[], duration: number | undefined, text: AiwsUiText, zoom = false) {
  const { t, intl } = text
  const visible = new Map(columns.map(c => [c.field.field_id, c.field]))
  const get = (k: string, type = 'text') => visible.get(k)?.type === type ? row.values[k] : undefined
  const str = (k: string, type?: string) => typeof get(k,type) === 'string' ? String(get(k,type)) : ''
  const title = str('title')
  if (style.id === 'place.compact') {
    if (!title) return null
    const lat = get('lat','number'), lon = get('lon','number')
    const category = visible.get('category')?.options?.find(o => o.option_id === get('category','select'))?.label
    return <div className="aiws-foot" data-style={style.id}>
      <strong>{title}</strong><span>{[category, str('address')].filter(Boolean).join(' · ')}</span>
      <PlaceLink text={t('aiworkspace.foot.map')} place={{
        title, address: str('address'), lat: typeof lat === 'number' && Math.abs(lat) <= 90 ? lat : undefined,
        lon: typeof lon === 'number' && Math.abs(lon) <= 180 ? lon : undefined,
      }} />
    </div>
  }
  const place = str('place_name'), actor = str('actor'), kind = str('kind','select'), attr = str('attribution','select')
  const date = Date.parse(str('occurred_at','datetime'))
  if (!place || !actor || !Number.isFinite(date) || !['arrive','leave','checkin'].includes(kind) || !['self','signed','unverified'].includes(attr)) return null
  const tz = str('tz') || 'UTC'
  let time: string
  try {
    time = new Intl.DateTimeFormat(intl, { timeZone: tz, year: 'numeric', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' }).format(date) + ' ' + tz
  } catch { return null }
  const stamp = str('stamp'), attachments = get('attachments','json')
  const timeline = style.id === 'footprint.timeline'
  const who = attr === 'unverified' ? actor + ' · ' + t('aiworkspace.foot.unverified') : attr === 'signed' ? actor : str('added_by') || actor
  const withNames = str('with_names')
  const action = t(footprintActionKey(kind))
  const people = withNames ? t('aiworkspace.foot.people', { who, names: withNames }) : who
  const stay = duration === undefined ? '' : t('aiworkspace.foot.stay', { hours: Math.floor(duration/3600000), minutes: Math.floor(duration/60000)%60 })
  return <div className="aiws-foot" data-style={style.id}>
    {(!timeline || (stamp && !zoom)) && <span className="aiws-foot-stamp">{stamp ? <FootprintMedia key={stamp} stamp id={stamp} /> : <MapPin size={30} />}</span>}
    <strong>{timeline ? t('aiworkspace.foot.event', { people, action, place }) : place}</strong>
    <time>{time}{!timeline && ' · ' + action}</time>
    {stay && <span>{stay}</span>}
    {!timeline && <span>{people}</span>}
    {title && title !== place && <span>{title}</span>}
    {str('note') && <span className="aiws-foot-note">{str('note')}</span>}
    {Array.isArray(attachments) && <div className="aiws-foot-files">{attachments.filter((v): v is string => typeof v === 'string' && ndn.isFileRef(v)).slice(0,9).map(id => <FootprintMedia zoom={zoom} key={id} id={id} />)}</div>}
  </div>
}
