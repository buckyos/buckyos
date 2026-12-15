import { useCallback } from 'react'
import { useEntity, useLoad, useStore, useVersion } from '../../state/hooks'
import { useCanvasOutline, type OutlineImageRef } from '../canvas/canvasOutline'
import { readable } from '../canvas/reading'
import { useRecords } from '../controls/data/records'
import type { DirectoryContent } from '../directory/model'
import { Thumb } from '../directory/parts'
import { assetMediaType } from '../media/kinds'
import { CardPicture } from '../table/CardContent'

function MemberImage({ id, name, stillOnly }: { id: string; name: string; stillOnly: boolean }) {
  const store = useStore()
  const version = useVersion('e:' + id)
  const load = useCallback(() => store.readBatched<DirectoryContent>(id), [store, id])
  const { data, error } = useLoad(load, version)
  const file = !error && data?.entity_id === id && data.content.payload.members?.[name]
  if (!file || file.kind !== 'file') return null
  const mime = assetMediaType(file.media_type, name)
  return mime.startsWith('image/') || stillOnly && mime.startsWith('video/')
    ? <Thumb kind="file" name={name} member={file} stillOnly={stillOnly} /> : null
}

function FieldImage({ id, record, field }: { id: string; record: string; field: string }) {
  const { snapshot } = useRecords(id)
  if (snapshot.error || !snapshot.fields.some(f => f.field_id === field && f.ref_purpose === 'image')) return null
  const value = snapshot.rows.find(r => r.record_id === record)?.values[field]
  return value ? <CardPicture value={value} /> : null
}

const palettes = [
  ['#92c4d0', '#ffebad', '#649392', '#28565a'],
  ['#f3b784', '#fff2c3', '#c7745d', '#714263'],
  ['#a8b8dd', '#fcdef0', '#7d84ba', '#414f82'],
  ['#f8d9a1', '#fa8d49', '#90aa89', '#316563'],
  ['#6089ae', '#fff6d9', '#466284', '#25365b'],
]

function Backdrop({ seed }: { seed: string }) {
  let hash = 0
  for (const c of seed) hash = (Math.imul(hash, 31) + c.charCodeAt(0)) >>> 0
  const [sky, sun, distant, near] = palettes[hash % palettes.length]
  const peak = 50 + hash % 108
  return (
    <svg viewBox="0 0 300 100" preserveAspectRatio="xMidYMid slice" aria-hidden="true">
      <rect width="300" height="100" fill={sky} />
      <circle cx={130 + hash % 122} cy={24 + hash % 15} r="18" fill={sun} />
      <path fill="#fff" opacity=".65" d="M38 23h48q-4-6-12-5a10 10 0 0 0-18-2q-10-2-18 7m172-5h30q-9-4-12-3-7-8-18 3" />
      <path fill={distant} d={`M0 52 L${peak} 18 l46 29 35-17 40 20L300 32V100H0Z`} />
      <path fill={near} d="M0 34Q50 39 99 60T236 48T300 45V100H0Z" />
      {hash % 2 ? <g transform={`translate(${165 + hash % 70} 0)`}>
        <path fill={near} d="M0 60V35h4v-5h4v5h4v10h5V25h11v14h11v-8h5v8h5v17z" />
        <path fill={sun} d="M4 39h3v3H4zm16-9h5v2h-5zm0 6h5v2h-5zm13 7h3v3h-3z" />
      </g> : <path fill={near} d="m199 59 10-30 10 30zm17 0 7-21 8 21zm18 0 12-36 12 36z" />}
      <path fill={sky} opacity=".55" d="M0 65H300V100H0z" />
      <path fill={near} d="M0 60q48 4 87 21l60 3 153-20v36H0Z" />
    </svg>
  )
}

export function OutlineImage({ image }: { image: OutlineImageRef }) {
  const outline = useCanvasOutline()
  const id = outline?.imageSource?.(image.binding)
  const source = useEntity(id ?? '')
  return <>
    <Backdrop seed={'member' in image ? image.member : image.record} />
    {readable(source) && ('member' in image
      ? source.type_id === 'buckyos.dir' && <MemberImage id={source.entity_id} name={image.member} stillOnly={!!outline?.controls} />
      : source.type_id === 'buckyos.table-source' && <FieldImage id={source.entity_id} record={image.record} field={image.field} />)}
  </>
}
