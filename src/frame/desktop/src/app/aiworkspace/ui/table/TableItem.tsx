import { useEffect, useRef, useState } from 'react'
import { ImageOff, MapPin, Play, X } from 'lucide-react'
import { ndn } from 'buckyos'
import type { QueryRow } from '../../api/types'
import { useStore } from '../../state/hooks'
import { useAiwsText, type AiwsUiText } from '../../useAiwsText'
import { sessionAssetReader } from '../media/previewGrant'
import { useAssetStill } from '../media/rendition'
import type { Column } from './model'
import type { ItemStyle } from './appearance'

type Stream = { url: string; media_type: string; size: number }

export function FootprintMedia({ id, stamp = false }: { id: string; stamp?: boolean }) {
  const { session } = useStore()
  const { t } = useAiwsText()
  const [stream, setStream] = useState<Stream>()
  const dialog = useRef<HTMLDialogElement>(null)
  const [playing, setPlaying] = useState('')
  useEffect(() => {
    let active = true
    if (ndn.isFileRef(id)) void session.call<Stream>('asset.stream_url', { workspace_id: session.workspaceId, object_id: id })
      .then(s => { if (active && s.url && s.media_type) setStream(s) }).catch(() => {})
    return () => { active = false }
  }, [session, id])
  const video = stream?.media_type.startsWith('video/')
  const audio = stream?.media_type.startsWith('audio/')
  const still = useAssetStill(sessionAssetReader(session), stream && !audio ? { object_id: id, media_type: stream.media_type, size: stream.size } : null,
    '', { width: stamp ? 76 : 42, height: stamp ? 76 : 42 }, video ? { allowOriginal: false } : undefined)
  const image = still.status === 'ready' ? <img alt="" src={still.url} /> : null
  if (!stream || (!video && !audio)) return <span className="aiws-foot-media">{image ?? <ImageOff size={16} aria-label={t('aiworkspace.foot.unavailable')} />}</span>
  return <span className="aiws-foot-media" onPointerDown={e => e.stopPropagation()} onClick={e => e.stopPropagation()}>
    <button type="button" aria-label={t('aiworkspace.foot.play')} onClick={async () => {
      const url = await session.assetStreamUrl(id)
      if (url) { setPlaying(url); dialog.current?.showModal() }
    }}>{image}<Play size={16} /></button>
    <dialog ref={dialog} onClose={() => setPlaying('')}>
      <button type="button" onClick={() => dialog.current?.close()} aria-label={t('aiworkspace.common.close')}><X /></button>
      {playing && (audio ? <audio controls autoPlay src={playing} /> : <video controls autoPlay src={playing} />)}
    </dialog>
  </span>
}

export function styledItem(style: ItemStyle, row: QueryRow, columns: Column[], duration: number | undefined, text: AiwsUiText) {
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
      {typeof lat === 'number' && Math.abs(lat) <= 90 && typeof lon === 'number' && Math.abs(lon) <= 180 &&
        <a onPointerDown={e => e.stopPropagation()} onClick={e => e.stopPropagation()} target="_blank" rel="noreferrer"
          href={'https://www.openstreetmap.org/?mlat=' + lat + '&mlon=' + lon}><MapPin size={14} />{t('aiworkspace.foot.map')}</a>}
    </div>
  }
  const place = str('place_name'), actor = str('actor'), kind = str('kind','select'), attr = str('attribution','select')
  const date = Date.parse(str('occurred_at','datetime'))
  if (!place || !actor || !Number.isFinite(date) || !['arrive','leave','checkin'].includes(kind) || !['self','signed','unverified'].includes(attr)) return null
  const tz = str('tz') || 'UTC'
  let time: string
  try {
    time = new Intl.DateTimeFormat(intl, { timeZone: tz, year: 'numeric', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }).format(date) + ' ' + tz
  } catch { return null }
  const stamp = str('stamp'), attachments = get('attachments','json')
  const timeline = style.id === 'footprint.timeline'
  const who = attr === 'unverified' ? actor + ' · ' + t('aiworkspace.foot.unverified') : attr === 'signed' ? actor : str('added_by') || actor
  const withNames = str('with_names')
  const action = t('aiworkspace.foot.' + kind)
  const people = withNames ? t('aiworkspace.foot.people', { who, names: withNames }) : who
  const stay = duration === undefined ? '' : t('aiworkspace.foot.stay', { hours: Math.floor(duration/3600000), minutes: Math.floor(duration/60000)%60 })
  return <div className="aiws-foot" data-style={style.id}>
    {!timeline && <span className="aiws-foot-stamp">{stamp ? <FootprintMedia key={stamp} stamp id={stamp} /> : <MapPin size={30} />}</span>}
    <strong>{timeline ? t('aiworkspace.foot.event', { people, action, place }) : place}</strong>
    <time>{time}{!timeline && ' · ' + action}</time>
    {timeline && stay && <span>{stay}</span>}
    {!timeline && <span>{people}</span>}
    {title && title !== place && <span>{title}</span>}
    {Array.isArray(attachments) && <div className="aiws-foot-files">{attachments.filter((v): v is string => typeof v === 'string' && ndn.isFileRef(v)).slice(0,9).map(id => <FootprintMedia key={id} id={id} />)}</div>}
  </div>
}
