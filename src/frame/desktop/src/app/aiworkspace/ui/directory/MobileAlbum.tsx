import { useCallback, useContext, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from 'react'
import { Check, ChevronRight, Clapperboard, Grid2X2, Heart, Images, MapPin, MessageCircle, Play, Plus, Users, X } from 'lucide-react'
import { useCurrentUser } from '../../../../presentation/currentUser'
import { useMobileBackHandler } from '../../../../desktop/windows/MobileNavContext'
import { describeError } from '../../api/session'
import { useStore, useUserState } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { CanvasOutlineContext, type OutlineControls } from '../canvas/canvasOutline'
import { FullscreenInsets } from '../canvas/fullscreen'
import { artId, ThemeContext } from '../canvas/theme'
import { anchorOf, type AnchorRect } from '../controls/data/ControlPopover'
import { useProjectedRecords } from '../controls/data/records'
import { hueStyle, initial } from '../framework/faces'
import { assetMediaType, formatDuration } from '../media/kinds'
import type { AssetReader } from '../media/previewGrant'
import { usePicture } from '../notes/usePicture'
import { roleOf } from '../video/start'
import { AlbumDetail } from './AlbumDetail'
import type { DirectoryListing } from './listing'
import { DirMenu, Thumb, UploadList } from './parts'
import { usePhotoComments } from './photoComments'
import { album, albumPhotos, photoLabels, tilt, wallPicks, type AlbumPreferences, type Photo, type PhotoConfig } from './photos'
import { changeWall, setOnWall, type useAlbumWall } from './wall'
import './mobileAlbum.css'

type Props = {
  directory: string
  cellId: string
  config: PhotoConfig
  wall: ReturnType<typeof useAlbumWall>
  reader: AssetReader
  listing: DirectoryListing
  photos: Photo[]
  displayName: (id?: string) => string
  canExport: boolean
  rate: ((photo: Photo, rating: number | null) => void) | null
  upload: (() => void) | null
  download: (photo: Photo) => void
  more: (photo: Photo, anchor: AnchorRect) => void
  /** The videos chosen here become the footage of a new video. */
  makeVideo: ((photos: readonly Photo[]) => void) | null
  openKey?: string
  clearKey: () => void
  covered: boolean
  error: string | null
  onError: (message: string | null) => void
}

const emptyView: AlbumPreferences = {}
const emptyHearts: string[] = []
const isVideo = (p: Photo) => assetMediaType(p.member.media_type, p.name).startsWith('video/')
const isFootage = (p: Photo) => roleOf(p.member.media_type ?? '', p.name) === 'footage'
const groupId = (key: string) => 'group-' + key
type Position = { id: string; offset: number }

function useAlbumScroll(view: string, top: number, layout: string) {
  const store = useStore()
  const box = useRef<HTMLDivElement>(null)
  const [active, setActive] = useState('')
  const scroll = useCallback(() => {
    const el = box.current
    if (!el) return
    const sections = el.querySelectorAll<HTMLElement>('[data-album-section]')
    let current = sections[0]
    for (const section of sections) {
      if (section.offsetTop > el.scrollTop + top + 3) break
      current = section
    }
    const id = current?.dataset.albumSection ?? ''
    setActive(id)
    if (!current) return
    const saved = store.userState.get<Position>(view)
    const next = el.scrollTop < 1 ? null : { id, offset: el.scrollTop + top - current.offsetTop }
    if (next?.id !== saved?.id || next?.offset !== saved?.offset) store.userState.set(view, next)
  }, [store, top, view])
  const jump = useCallback((id: string, offset = 0) => {
    const el = box.current
    if (!el) return
    const section = el.querySelector<HTMLElement>('[data-album-section="' + CSS.escape(id) + '"]')
    el.scrollTop = section ? section.offsetTop - top + offset : 0
    scroll()
  }, [top, scroll])
  useLayoutEffect(() => {
    const saved = store.userState.get<Position>(view)
    jump(saved?.id ?? '', saved?.offset)
  }, [store, jump, layout, view])
  return { box, scroll, active, jump }
}

export function MobileAlbum({ directory, cellId, config, wall, reader, listing, photos, displayName, canExport, rate,
  upload, download, more, makeVideo, openKey, clearKey, covered, error, onError }: Props) {
  const store = useStore()
  const { t } = useAiwsText()
  const person = useCurrentUser()
  const canvas = useContext(CanvasOutlineContext)
  const insets = useContext(FullscreenInsets)
  const { left, bottom, width } = insets.bottomLeft
  const viewer = store.session.principal
  const mobile = config.mobile_album!
  const prefKey = 'block:' + wall.id + '/album'
  const view = useUserState<AlbumPreferences>(prefKey) ?? emptyView
  const save = useCallback((patch: AlbumPreferences) => {
    store.userState.set(prefKey, { ...store.userState.get<AlbumPreferences>(prefKey), ...patch })
    void store.userState.flush(prefKey)
  }, [prefKey, store])
  const favoriteKey = 'directory:' + directory + '/favorites'
  const hearts = useUserState<string[]>(favoriteKey) ?? emptyHearts
  const favorites = useMemo(() => new Set(hearts), [hearts])
  const [alternateMode, setAlternateMode] = useState<'wall' | 'all'>('all')
  const [station, setStation] = useState<string>()
  const atStation = station !== undefined
  const isWall = wall.enabled && !atStation && (wall.id !== cellId ? alternateMode : view.mode ?? config.mode) === 'wall'
  const mode = isWall ? 'wall' : 'all'
  const group = isWall || view.group === 'place' ? 'place' : 'day'
  const [people, setPeople] = useState<AnchorRect | null>(null)
  /** Keys of the videos being chosen for a new video, in the order they were tapped; null when nothing is being chosen. */
  const [footage, setFootage] = useState<readonly string[] | null>(null)
  const [selection, select] = useState<{ key: string; id: string }>()
  const [locating, locate] = useState<string>()
  const [expanded, expand] = useState(false)
  const comments = usePhotoComments(listing.photo_comments ? directory : '')
  const theme = useContext(ThemeContext)
  const hero = usePicture(mobile.hero ? artId(theme, mobile.hero) : undefined)
  const banner = isWall && hero && view.banner !== false
  const base = config.base_date as { entity_id?: string; record_id?: string; field_id?: string } | undefined
  const records = useProjectedRecords(hero ? base?.entity_id : undefined)
  const summary = !records.error && records.rows.find(r => r.record_id === base?.record_id)?.values
  const field = (id?: string) => id && summary && typeof summary[id] === 'string' ? String(summary[id]) : ''
  const title = field(mobile.title_field)
  const dates = [field(base?.field_id), field(mobile.end_field)].filter(Boolean).join(' – ')
  const background = view.background ?? wall.config.background ?? 'cork'
  const media = useMemo(() => photos.filter(p => /^(image|video)\//.test(assetMediaType(p.member.media_type, p.name))), [photos])
  const uploaders = [...new Set(media.flatMap(p => p.member.added_by || []))]
  const picks = useMemo(() => wallPicks(media, wall.config, listing.matches), [media, wall.config, listing.matches])
  const chosen = new Map(picks.map(p => [p.object_id, p]))
  const notes = new Map((Array.isArray(wall.config.picks) ? wall.config.picks : []).map(p => [p.object_id, p.note]))
  const order = new Map(picks.map((p, i) => [p.object_id, i]))
  const visible = isWall ? media : albumPhotos(media, atStation ? {} : view, favorites, station)
  const count = (n: number) => t('aiworkspace.directory.album.count', { count: n })
  const groups = album(visible, {layout:'photos', group}, false, listing.places ?? []).map(([key, items]) => {
    const first = items[0].member
    const label = group === 'place' ? first.place_title || key || t('aiworkspace.directory.album.noPlace')
      : !key ? t(photoLabels.noDate) : first.day == null ? key : t('aiworkspace.directory.photo.dayN', { n: first.day }) + ' · ' + key
    const date = first.captured_date?.slice(5).replace('-', '.') ?? ''
    const shown = isWall ? [...new Map(items.filter(e => chosen.get(e.member.object_id)?.group === key)
      .map(e => [e.member.object_id, e])).values()]
      .sort((a,b) => order.get(a.member.object_id)! - order.get(b.member.object_id)!) : items
    return { id: groupId(key), key, label, date, shown, items }
  })
  const files = groups.flatMap(g => g.shown)
  const selected = selection && files.find(p => p.member.object_id === selection.id && p.key === selection.key)
  if (selection && !selected) {
    select(undefined)
    expand(false)
  }
  const open = (photo: Photo) => select({ key: photo.key, id: photo.member.object_id })
  const close = () => { if (expanded) expand(false); else select(undefined) }
  const switchMode = useCallback((mode: 'wall' | 'all', patch?: AlbumPreferences) => {
    setStation(undefined)
    if (wall.id !== cellId) {
      setAlternateMode(mode)
      if (patch) save(patch)
    } else save({ mode, ...patch })
  }, [cellId, wall.id, save])
  useMobileBackHandler(covered ? null : people ? () => setPeople(null) : footage ? () => setFootage(null) : selected ? close : atStation ? () => switchMode('wall') : null)

  const scrollKey = prefKey + '/' + (isWall ? 'wall' : atStation ? 'station/' + station : group)
  const layout = JSON.stringify([banner, groups.map(g => [g.key,g.shown.length])])
  const { box, scroll, active, jump } = useAlbumScroll(scrollKey, insets.top, layout)
  const clear = useCallback(() => { setStation(undefined); save({ uploader: '', favorites: false }) }, [save])
  const reveal = useCallback((key: string) => {
    const hidden = !albumPhotos(media, view, favorites).some(p => p.key === key)
    if (isWall || atStation || hidden) switchMode('all', hidden ? {uploader:'', favorites:false} : undefined)
    locate(key)
  }, [isWall, atStation, switchMode, media, view, favorites])
  useLayoutEffect(() => {
    if (!openKey && !locating) return
    const frame = requestAnimationFrame(() => {
      if (openKey) { reveal(openKey); clearKey(); return }
      const file = files.find(p => p.key === locating)
      if (!file) return
      const element = box.current?.querySelector<HTMLElement>('[data-member="' + CSS.escape(file.key) + '"]')
      element?.scrollIntoView({ block: 'center' })
      open(file)
      locate(undefined)
    })
    return () => cancelAnimationFrame(frame)
  }, [openKey, locating, files, box, reveal, clearKey])
  const outline = {
    title: t(isWall ? 'aiworkspace.directory.album.wallOutline' : 'aiworkspace.directory.album.outline'),
    empty: t(media.length ? photoLabels.noMatch : 'aiworkspace.directory.emptyTitle'),
    nodes: groups.map(g => ({ id:g.id, title:g.label, subtitle:isWall ? g.date : '', badge:count(g.items.length),
      image:{binding:'photos', member:(g.shown[0] ?? g.items[0]).key}, selected:active === g.id })),
  }
  const total = t('aiworkspace.directory.album.items', { count:visible.length })
  const byDate = t('aiworkspace.directory.album.date'), byPlace = t('aiworkspace.directory.album.place')
  const wallLabel = t('aiworkspace.directory.album.wall'), allLabel = t(photoLabels.all)
  const scope = atStation ? visible[0]?.member.place_title || station || t('aiworkspace.directory.album.noPlace')
    : view.uploader ? (view.uploader === viewer ? t(photoLabels.mine) : displayName(view.uploader)) : ''
  const favoriteLabel = t('aiworkspace.directory.album.favorites')
  const filtered = !atStation && view.favorites ? [scope, favoriteLabel].filter(Boolean).join(' · ') : scope
  const header = isWall ? { title:wallLabel, subtitle:title || total }
    : { title:filtered || allLabel, subtitle:(group === 'day' ? byDate : byPlace) + ' · ' + total }
  const controls: OutlineControls = isWall ? {
    header, search:t('aiworkspace.directory.album.search'),
    menu: [
      { id:'album-background', label:t(photoLabels.background), items:['cork','linen','slate'].map(id => ({
        id:'album-' + id, label:t(photoLabels[id]), checked:id === background, run:() => save({background:id}),
      })) },
      ...(hero ? [{ id:'album-banner', label:t('aiworkspace.directory.album.banner'), checked:!!banner, run:() => save({ banner:!banner }) }] : []),
    ],
  } : {
    header,
    group:{ value:group, options:[{ id:'day', title:byDate, icon:'calendar' },{ id:'place', title:byPlace, icon:'place' }],
      change:id => { setStation(undefined); save({group:id === 'day' ? 'day' : 'place'}) } },
    filters:[
      ...(viewer ? [{ id:'mine', title:t('aiworkspace.directory.album.mine'), icon:'user' as const, active:!atStation && view.uploader === viewer,
        toggle:() => { setStation(undefined); save({ uploader:!atStation && view.uploader === viewer ? '' : viewer }) } }] : []),
      { id:'favorites', title:favoriteLabel, icon:'heart', active:!atStation && !!view.favorites,
        toggle:() => { setStation(undefined); save({ favorites:atStation || !view.favorites }) } },
    ],
    summary:t('aiworkspace.directory.album.groups', { count:groups.length }) + ' · ' + total,
    clear:{ title:t('aiworkspace.map.clearFilters'), run:clear },
  }
  const registration = JSON.stringify([outline, controls, directory, view, station])
  const actions = useRef({outline,controls})
  useLayoutEffect(() => { actions.current = {outline,controls} })
  useLayoutEffect(() => {
    if (!canvas) return
    return canvas.set(actions.current.outline, jump, () => directory, actions.current.controls)
  }, [canvas, registration, jump, directory])

  const changePick = async (photo: Photo, add: boolean) => {
    if (!wall.editable) return
    try {
      await changeWall(store, wall.id, c => {
        if (!c.wall || store.outline.get(wall.id)?.source_id !== directory) throw new Error(t(photoLabels.bind))
        return setOnWall(c, photo.member.object_id, photo.member.place ?? '', add)
      })
    } catch (e) { onError(describeError(e)) }
  }
  const face = (id: string) => <i key={id} style={hueStyle(id)}>{person?.userId === id && person.avatarUrl
    ? <img src={person.avatarUrl} alt="" /> : initial(displayName(id))}</i>
  const caption = (p: Photo) => notes.get(p.member.object_id) || p.name.replace(/\.[^.]+$/, '')
  const image = (p: Photo) => {
    const m = p.member
    return <>
      <Thumb kind="file" name={p.name} member={m} reader={reader} stillOnly by={!isWall ? m.added_by : undefined}
        display={displayName(m.added_by)} avatar={person?.userId === m.added_by ? person?.avatarUrl : undefined} />
      {isVideo(p) && <span className="aiws-album-video"><Play size={12} fill="currentColor" />
        {m.duration_ms != null && m.duration_ms > 0 && formatDuration(m.duration_ms)}</span>}
    </>
  }
  const style = {
    '--album-top':insets.top + 'px', '--album-bottom':Math.max(insets.bottom, bottom + (upload ? 104 : 54)) + 'px',
    '--album-left':insets.left + 'px', '--album-right':insets.right + 'px',
  } as CSSProperties
  return <div className="aiws-album" style={style} data-testid="aiws-mobile-album" data-mode={mode}>
    <div ref={box} className={'aiws-album-scroll ' + (isWall ? 'is-wall is-' + background : 'is-grid')} onScroll={scroll}
      data-testid={isWall ? 'aiws-wall' : 'aiws-album-grid'}>
      {banner && <header style={{backgroundImage:hero}}><strong>{title}</strong><span>{dates}</span></header>}
      {listing.truncated && <div role="status">{t('aiworkspace.directory.album.partial')}</div>}
      {!groups.length && <div className="aiws-album-empty" data-testid="aiws-directory-empty"><Images size={36}/>{outline.empty}
        {!isWall && <button onClick={clear}>{t('aiworkspace.map.clearFilters')}</button>}</div>}
      {groups.map(({ id,key,label,date,items,shown }, index) => <section key={id} data-group={key} data-album-section={id} data-reverse={index % 2 === 1}>
        <h3>
          <strong>{isWall && <MapPin size={17}/>}<span>{label}</span></strong>
          {isWall && <time>{date}</time>}
          {isWall ? <button data-testid="aiws-album-station" onClick={() => setStation(key)}>{count(items.length)}<ChevronRight size={16}/></button>
            : <small>{count(items.length)}</small>}
        </h3>
        {isWall ? <div className="aiws-album-frames" data-length={shown.length}>
          {shown.map((p,i) => {
            const object = p.member.object_id
            const pick = chosen.get(object)!
            const n = comments.get(object)?.length ?? 0
            return <button type="button" key={p.key} className={'aiws-album-frame is-' + (pick.frame || wall.config.frame || 'instant')}
              style={{rotate: (tilt(object) * .48 + (i % 2 ? 2 : -2)) + 'deg'}} aria-label={p.name} data-manual={pick.manual} onClick={() => open(p)}>
              {image(p)}
              <span className="aiws-album-caption"><b>{caption(p)}</b>{n > 0 && <><MessageCircle size={14}/>{n}</>}</span>
            </button>
          })}
        </div> : <div className="aiws-album-tiles">
          {shown.map(p => <button type="button" key={p.key} data-name={p.name} data-member={p.key} data-testid="aiws-directory-member"
            aria-label={p.name} aria-pressed={footage ? footage.includes(p.key) : undefined} disabled={!!footage && !isFootage(p)}
            onClick={() => footage ? setFootage(footage.includes(p.key) ? footage.filter(k => k !== p.key) : [...footage, p.key]) : open(p)}>{image(p)}
            {footage?.includes(p.key) && <b className="aiws-album-tick">{footage.indexOf(p.key) + 1}</b>}
            {favorites.has(p.member.object_id) && <Heart className="aiws-album-hearted" size={15} fill="currentColor"/>}
          </button>)}
        </div>}
      </section>)}
    </div>
    <div className="aiws-album-status">
      {error && <div role="alert">{error}<button onClick={() => onError(null)} aria-label={t('aiworkspace.common.close')}><X size={18}/></button></div>}
      <UploadList rootId={directory} locate={job => reveal(media.find(p => p.member.object_id === job.objectId)?.key ?? job.added ?? job.name)}/>
    </div>
    <div className="aiws-album-pill" style={{ left, bottom, maxWidth:width }} data-narrow={width < 144}>
      <button className="aiws-album-people" data-testid="aiws-album-people" aria-label={t('aiworkspace.directory.album.uploader')}
        onClick={e => setPeople(anchorOf(e.currentTarget))}>
        {!isWall && !atStation && view.uploader ? face(view.uploader) : uploaders.length ? uploaders.slice(0,4).map(face) : <Users size={19}/>}
      </button>
      {wall.enabled && <button data-testid="aiws-album-switch" aria-label={isWall ? allLabel : wallLabel}
        onClick={() => switchMode(isWall ? 'all' : 'wall')}>
        {isWall ? <Grid2X2 size={17}/> : <Images size={17}/>}<span>{isWall ? allLabel : wallLabel}</span>
      </button>}
    </div>
    {makeVideo && !footage && !isWall && files.some(isFootage) && <button type="button" className="aiws-album-upload is-video" data-testid="aiws-album-video"
      aria-label={t('aiworkspace.video.startTitle')} title={t('aiworkspace.video.startTitle')} onClick={() => setFootage([])}><Clapperboard size={22} aria-hidden="true"/></button>}
    {footage && <div className="aiws-album-choosing" role="toolbar" aria-label={t('aiworkspace.video.startTitle')} data-testid="aiws-album-choosing">
      <button type="button" onClick={() => setFootage(null)}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" className="is-primary" disabled={!footage.length} data-testid="aiws-album-make-video" onClick={() => {
        makeVideo?.(footage.flatMap(k => files.find(p => p.key === k) ?? [])); setFootage(null)
      }}>{t('aiworkspace.video.makeOne')}{footage.length > 0 && ` (${footage.length})`}</button>
    </div>}
    {upload && !footage && <button type="button" className="aiws-album-upload" data-testid="aiws-directory-device"
      aria-label={t(photoLabels.upload)} onClick={upload}><Plus size={24} aria-hidden="true"/></button>}
    {people && <DirMenu anchor={people} label={t('aiworkspace.directory.album.uploader')} testId="aiws-album-uploaders" onClose={() => setPeople(null)}
      items={['', ...uploaders].map((id,i) => ({ id, label:id ? displayName(id) : t('aiworkspace.directory.album.everyone'),
        icon:(view.uploader || '') === id ? Check : undefined, testId:'aiws-album-uploader-' + i,
        run:() => switchMode('all', {uploader:id}) }))}/>}
    {selected && <AlbumDetail directory={directory} file={selected} files={files} reader={reader} canExport={canExport} displayName={displayName}
      comments={listing.photo_comments ? comments : undefined} rate={rate} caption={caption(selected)} close={close} download={download} more={more} error={error}
      expanded={expanded} expand={() => expand(true)} covered={covered} onShown={open}
      pinned={chosen.get(selected.member.object_id)} curate={wall.editable ? add => void changePick(selected, add) : undefined}
      favorite={favorites.has(selected.member.object_id)} toggle={() => {
        const next = new Set(favorites)
        const id = selected.member.object_id
        if (!next.delete(id)) next.add(id)
        store.userState.set(favoriteKey, [...next])
        void store.userState.flush(favoriteKey)
      }} />}
  </div>
}
