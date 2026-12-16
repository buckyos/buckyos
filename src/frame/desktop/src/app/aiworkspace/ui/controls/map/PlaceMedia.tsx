import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { boundIds } from 'buckyos'
import { ChevronRight, Download, FileText, Images } from 'lucide-react'
import { placeDetailConfig, type PlaceDetailConfig, type PlacePresentation } from '@controls/placeDetail'
import { useMobileBackHandler } from '../../../../../desktop/windows/MobileNavContext'
import type { CellPayload, FieldDef, KeyedContent } from '../../../api/types'
import { useEntity, useLoad, useOutlineVersion, useSessionStatus, useStore, useVersion } from '../../../state/hooks'
import { useAiwsText } from '../../../useAiwsText'
import { DirectoryEditor } from '../../directory/DirectoryEditor'
import { formatBytes } from '../../directory/format'
import { PreviewPane } from '../../directory/parts'
import { sessionAssetReader } from '../../media/previewGrant'
import { useAssetStill } from '../../media/rendition'
import { useAclRev } from '../../permissions/aclData'
import { useOverlayMounted } from '../../shell/popover'
import { useWorkspaceEvent, useWorkspaceRoot } from '../../window'
import { useProjectedRecords } from '../data/records'
import { usePhotoDirectory } from '../schedule/photos'
import type { Place } from './PlaceDetail'
import { assetRefs, footprintBinding, ownStamp, placePhotos, readable, readAsset, type PlaceFile } from './placeFiles'
import './placeMedia.css'

type Props = { place: Place; mapId: string; data?: PlacePresentation; fields?: readonly FieldDef[] }
type Album = { directory: string; place: Place; target?: PlaceDetailConfig['album'] }
const noop = () => {}

function usePlaceFiles({ place, fields }: Props, names: string[], images: boolean) {
  const store = useStore()
  const acl = useAclRev()
  const live = useSessionStatus().kind === 'live'
  useOutlineVersion()
  const refs = !live ? [] : assetRefs(place, fields, names, images).flatMap(id => {
    const e = store.outline.get(id)
    return readable(e) && e?.type_id === 'buckyos.asset-ref' ? [[id, e.content_rev]] : []
  })
  const scope = JSON.stringify([acl, live, refs])
  const load = useCallback(async () => {
    const ids = JSON.parse(scope)[2] as [string, number][]
    const files = await Promise.all(ids.map(([id]) => readAsset(store, id, images).catch(() => undefined)))
    return { scope, files: files.filter((f): f is PlaceFile => !!f) }
  }, [store, scope, images])
  const { data, error } = useLoad(load)
  return live && !error && data?.scope === scope ? data.files : []
}

function Stamp({ mapId, place, angle }: Props & { angle?: number }) {
  const { session } = useStore()
  const { t } = useAiwsText()
  const map = useEntity(mapId)
  const footprints = useEntity(boundIds(map?.bindings?.footprints)[0] ?? '')
  const actor = session.info().did
  const source = useSessionStatus().kind === 'live' && actor ? footprintBinding(footprints) : undefined
  const snapshot = useProjectedRecords(source, undefined, { op: 'cmp', field_id: 'actor', operator: 'eq', value: actor ?? '' }, map)
  const acl = useAclRev()
  const [image, setImage] = useState<{ scope: string; url: string }>()
  const scope = JSON.stringify([source, actor, place.sourceId, place.id, place.row.rev, acl, snapshot.version])
  useEffect(() => {
    if (!source || snapshot.loading || snapshot.error || !snapshot.fields.some(f => f.field_id === 'place' && f.ref_table === place.sourceId)) return
    let active = true
    void ownStamp(session, source, snapshot.rows, place, () => active).then(url => {
      if (active && url) setImage({ scope, url })
    })
    return () => { active = false }
  }, [scope, session, source, snapshot, place])
  if (!source || snapshot.loading || snapshot.error || image?.scope !== scope) return null
  return <img className="aiws-map-place-corner" data-testid="aiws-map-place-corner" style={{ rotate: (angle ?? 0) + 'deg' }}
    alt={t('aiworkspace.foot.stamp')} src={image.url} draggable={false} />
}

function CornerField(props: Props & { field: string; angle?: number }) {
  const { session } = useStore()
  const file = usePlaceFiles(props, [props.field], true)[0]
  const still = useAssetStill(sessionAssetReader(session), file?.member ?? null, file?.name ?? '', { width: 136, height: 136 })
  return file && still.status === 'ready' ? <img className="aiws-map-place-corner" data-testid="aiws-map-place-corner"
    style={{ rotate: (props.angle ?? 0) + 'deg' }} alt="" src={still.url} draggable={false} /> : null
}

export function PlaceCornerImage(props: Props) {
  const image = props.data?.cornerImage
  if (!image) return null
  return 'stamp' in image ? <Stamp {...props} angle={image.angle} /> : <CornerField {...props} {...image} />
}

function AlbumView({ album, files, open, close }: { album: Album; files: PlaceFile[]; open: (key: string) => void; close: () => void }) {
  const { directory, place, target } = album
  const store = useStore()
  const root = useWorkspaceRoot()
  const { t } = useAiwsText()
  const ref = useRef<HTMLDivElement>(null)
  const page = useEntity(target?.page.entity_id ?? '')
  const cell = useEntity(target?.cell.entity_id ?? '')
  const valid = readable(page) && page?.kind === 'surface' && readable(cell) && cell?.parent_id === page.entity_id &&
    cell?.view_type === 'directory' && cell.source_id === directory
  const id = valid ? cell.entity_id : ''
  const version = useVersion('e:' + id)
  const load = useCallback(async () => id ? store.session.read<KeyedContent<CellPayload>>(id) : undefined, [store, id])
  const { data, error } = useLoad(load, version)
  const view = valid && !error && data?.entity_id === id && data.content.payload.source_ref?.entity_id === directory
    ? data.content.payload : undefined
  const payload = view && (!view.bindings?.places || view.bindings.places.entity_id === place.sourceId) ? view : undefined
  const title = [place.title, payload?.title ?? t('aiworkspace.directory.photo.photos')].filter(Boolean).join(' · ')
  useLayoutEffect(() => {
    const trigger = document.activeElement
    ref.current?.querySelector('button')?.focus({ preventScroll: true })
    return () => { if (trigger instanceof HTMLElement) trigger.focus({ preventScroll: true }) }
  }, [])
  return createPortal(<div ref={ref} className="aiws-map-place-album" role="dialog" aria-modal="true" aria-label={title}
    data-testid="aiws-map-place-album" data-page-id={payload && page?.entity_id} data-cell-id={payload && id}
    onPointerDown={event => event.stopPropagation()} onKeyDown={event => event.stopPropagation()}>
    <DirectoryEditor entityId={directory} variant="browse" size="full" cellId={payload && id} payload={payload} onClose={close}
      placeFilter={{
        title, place: { entity_id: place.sourceId, selector: { kind: 'table_record', record_id: place.id } }, open,
        files: files.map(f => ({ ...f, kind: 'file', id: f.key })),
      }} />
  </div>, root)
}

function Browser({ files, start, album, close }: {
  files: PlaceFile[]; start?: string; album?: Album; close: () => void
}) {
  const { session } = useStore()
  const [selected, select] = useState(start)
  const hasPreview = selected !== undefined && files.some(f => f.key === selected)
  const owns = useWorkspaceEvent()
  const back = () => { if (hasPreview && album) select(undefined); else close() }
  useMobileBackHandler(back)
  useOverlayMounted()
  useLayoutEffect(() => {
    const keydown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && owns(e)) { e.preventDefault(); e.stopImmediatePropagation(); back() }
    }
    window.addEventListener('keydown', keydown, true)
    return () => window.removeEventListener('keydown', keydown, true)
  })
  useEffect(() => {
    if (!files.length || (!album && !hasPreview)) close()
  }, [files.length, album, hasPreview, close])
  return <>
    {album && <AlbumView album={album} files={files} open={select} close={close} />}
    {hasPreview && <PreviewPane className="aiws-map-place-preview" autoFocus album={!!album} key={JSON.stringify(files.map(f => [f.key, f.member.object_id]))}
      files={files} start={selected} immersive reader={sessionAssetReader(session)} allowExport={files.every(f => f.canExport)}
      onRate={null} actions={() => null} onShown={noop} onClose={back} error={null} raters={0} displayName={id => id ?? ''} />}
  </>
}

function PhotoButton({ file, more, open, fail }: {
  file?: PlaceFile; more: boolean; open: () => void; fail: (id: string) => void
}) {
  const { t } = useAiwsText()
  const reader = sessionAssetReader(useStore().session)
  const still = useAssetStill(reader, file?.member ?? null, file?.name ?? '', { width: 240, height: 240 })
  const error = still.status === 'error' && file?.member.object_id
  useEffect(() => { if (error) fail(error) }, [error, fail])
  return <button type="button" onClick={open} data-testid={more ? 'aiws-map-place-more' : 'aiws-map-place-photo'}
    aria-label={more ? t('aiworkspace.framework.more') : file?.name} data-name={file?.name}>
    {still.status === 'ready' && file && <img src={still.url} alt="" draggable={false} onError={() => fail(file.member.object_id)} />}
    {more && <span>{!file && <Images size={16}/>} {t('aiworkspace.framework.more')} <ChevronRight size={16}/></span>}
  </button>
}

function Strip({ files, album }: { files: PlaceFile[]; album?: Album }) {
  const [failed, setFailed] = useState<string[]>([])
  const [target, setTarget] = useState<{ start?: string }>()
  const fail = useCallback((id: string) => setFailed(old => old.includes(id) ? old : [...old, id]), [])
  const available = files.filter(f => !failed.includes(f.member.object_id))
  if (!available.length) return null
  const visible = available.slice(0, album ? 4 : 8)
  const more = album && visible.length > 1 ? visible.pop() : undefined
  return <div className="aiws-map-place-photos" data-single={available.length === 1 || undefined} data-testid="aiws-map-place-photos">
    {visible.map(f => <PhotoButton key={f.member.object_id} file={f} more={false} open={() => setTarget({ start: f.key })} fail={fail} />)}
    {album && <PhotoButton key="more" file={more} more open={() => setTarget({})} fail={fail} />}
    {target && <Browser files={available} start={target.start} album={target.start ? undefined : album} close={() => setTarget(undefined)} />}
  </div>
}

export function PlacePhotos(props: Props) {
  const { place, mapId, data } = props
  const map = useEntity(mapId)
  const config = placeDetailConfig(map?.config?.place_detail)
  const covers = usePlaceFiles(props, [config.cover ?? 'cover'], true)
  const directory = useEntity(boundIds(map?.bindings?.photos)[0] ?? '')
  const live = useSessionStatus().kind === 'live'
  const photos = live && readable(directory) ? directory?.entity_id : undefined
  const listing = usePhotoDirectory(undefined, photos, place.sourceId, boundIds(map?.bindings?.footprints)[0])
  const files = placePhotos(place, covers, listing?.members ?? {}, data?.photos,
    !!directory?.capabilities.includes('export'), boundIds(map?.bindings?.places).length === 1)
  const album = listing && photos ? { directory: photos, place, target: !config.presenter || data?.onMore ? config.album : undefined } : undefined
  const acl = useAclRev()
  return live && files.length ? <Strip key={acl} files={files} album={album} /> : null
}

export function PlaceAttachments(props: Props) {
  const { t } = useAiwsText()
  const store = useStore()
  const config = placeDetailConfig(useEntity(props.mapId)?.config?.place_detail)
  const files = usePlaceFiles(props, config.overview?.attachments ?? [], false)
  const [selected, select] = useState<string>()
  if (!files.length) return null
  const download = async (file: PlaceFile) => {
    const fresh = await readAsset(store, file.key, false).catch(() => undefined)
    if (!fresh?.canExport || fresh.member.object_id !== file.member.object_id) return store.notify('error', t('aiworkspace.directory.needsExport'))
    const url = await store.session.assetStreamUrl(file.member.object_id)
    if (!url || !store.outline.get(file.key)?.capabilities.includes('export')) return store.notify('error', t('aiworkspace.directory.needsExport'))
    const link = document.createElement('a')
    link.href = url
    link.download = file.name
    link.click()
  }
  return <section className="aiws-map-place-attachments" data-testid="aiws-map-place-attachments">
    <h3>{t('aiworkspace.map.attachments')}</h3>
    {files.map(f => <div key={f.key}>
      <button type="button" onClick={() => select(f.key)}>
        <FileText size={18} aria-hidden="true"/><span>{f.name}</span>
        {f.member.size !== undefined && <small>{formatBytes(f.member.size)}</small>}
      </button>
      {f.canExport && <button type="button" aria-label={t('aiworkspace.directory.download')} title={t('aiworkspace.directory.download')}
        onClick={() => void download(f)}><Download size={16} aria-hidden="true" /></button>}
    </div>)}
    {selected && <Browser files={files} start={selected} close={() => select(undefined)} />}
  </section>
}
