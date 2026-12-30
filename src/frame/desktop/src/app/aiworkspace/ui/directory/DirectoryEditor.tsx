/* The standard editor of a directory (框架 PRD §7.1, §7.2, §7.4): one component in three sizes — a Block on a canvas or
 * a flow page (`embedded`), a tab of the data mode (`tab`), the phone's full screen (`full`). A breadcrumb on top (a
 * folder of the directory or a linked directory opens in the same editor), the rows (picture or kind icon, name, size;
 * folders first) as a list or a thumbnail grid, "＋ Add" (from the Zone first, this device, a new subdirectory — a
 * folder of this directory, Q25 —, linking an existing directory), a ⋯ on every row, long press for several rows, the
 * preview and the uploads. Everything works by tapping:
 * no hover, right click, keyboard or exact dragging is needed; on a desktop files can also be dropped in and rows
 * dragged onto a folder or a breadcrumb step. Writes go through ./ops (existing directory operations). */

import { FullscreenInsets, noFullscreenInsets } from '../canvas/fullscreen'
import { MobileAlbum } from './MobileAlbum'
import { ThemeContext } from '../canvas/theme'
import { useCallback, useContext, useEffect, useMemo, useRef, useState, type DragEvent, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent, type ReactNode } from 'react'
import { ArrowLeft, ChevronRight, Clapperboard, Copy, Download, ExternalLink, Eye, FolderDown, FolderInput, FolderOpen, FolderPlus, FolderSync, Link2, Pin, ListChecks, MoreHorizontal, Pencil, Plus, Replace, Send, Trash2, Unlink, Upload, X } from 'lucide-react'
import { canSendCopy, offersDownload, prepareSendCopy, sendPreparedCopy, useSendCopyState } from '../../../../components/delivery'
import type { ReadOk } from '../../api/session'
import { describeError } from '../../api/session'
import { useEntity, useLoad, useOutlineVersion, useReadOnlyReason, useStore, useUserState, useWorkspaceUi, useWriteAccess } from '../../state/hooks'
import { aiwsT } from '../../i18n'
import { useAiwsText } from '../../useAiwsText'
import { LockScope } from '../blocks/editors'
import { consumeIntent, useIntent } from '../blocks/editorToolbar'
import { anchorOf, type AnchorRect } from '../controls/data/ControlPopover'
import { copyRecordLink, requestRecordFocus, useRecordFocus } from '../controls/data/focus'
import { useTableBase } from '../baseDate'
import { paramExpression, useViewParams } from '../controls/schedule/params'
import { useProjectedRecords } from '../controls/data/records'
import { canStart, roleOf, startWith } from '../video/start'
import { useDirectorySaveToZone } from './saveToZone'
import { useFilePicker } from '../shell/filePicker'
import { usePhone, useShell } from '../shell/shellContext'
import { sessionAssetReader } from '../media/previewGrant'
import { useSelectContent } from '../../../../sysdlg'
import { desktopUIStore } from '../../../../models/DesktopUIDataModel'
import { filesOpenLaunch } from '../../../filebrowser/launch'
import { mountedId, mountReader, rateFile, setMount, useDirectoryListing } from './listing'
import { entityLabel } from '../sources/dataOps'
import { formatBytes } from './format'
import { addedBy, contributors, entriesAt, folderExists, keepBothName, nameTaken, pathOf, placeInside, placeOf, removalOf, resolvePath, samePlace, type Crumb, type DirectoryContent, type DirectoryMember, type Entry, type Place } from './model'
import { addExistingDirectory, createSubdirectory, mkdirMounted, moveConflicts, moveEntries, moveMounted, nameError, readDirectory, removeEntries, removeMounted, renameEntry, renameMounted, type Resolution } from './ops'
import { ConfirmDialog, ConflictDialog, DirDialog, DirMenu, ExistingDialog, MoveDialog, NameDialog, PreviewPane, Thumb, UploadList, type DirMenuItem } from './parts'
import { uploadQueue } from './uploads'
import type { ZoneContent } from 'buckyos/content'
import { CONTENT_REFS_FORMAT, transferTypes } from 'buckyos/transfer'
import { desktopTransfers, readTransferEvent } from '../../../../transfer'
import { readZoneItems } from '../import/zoneItems'
import type { CellPayload, Json, Result } from '../../api/types'
import { unwrap } from '../../api/client'
import { usePresence, presenceName } from '../../state/presence'
import { useCurrentUser } from '../../../../presentation/currentUser'
import { Badge, PhotoLinks, Highlights } from './PhotoTools'
import { photoLabels, album, fill, groupOf, targetOf, summary, photoFilter, type PhotoFilters, type Photo, type PhotoConfig, type Picked, type Preset } from './photos'
import type { PhotoLink, PhotoRef, FileMember, Rating } from './model'
import { changeWall, setOnWall, useAlbumWall } from './wall'
import { copyPhoto, dragPhotos, insertPhotos } from './transfer'
import './directory.css'

export interface DirectoryEditorProps {
  /** The directory (`buckyos.dir`) at the root of the breadcrumb. */
  entityId: string
  /** `embedded`: inside a Block (canvas, flow page); `tab`: a data mode tab; `full`: a phone's full screen. */
  size: 'embedded' | 'tab' | 'full'
  /** `edit`: the editor (writes when allowed); `browse`: open folders and preview, no writes (view mode); `static`: a
   * compact listing that takes no input (a canvas Block that is not being edited). Default `edit`. */
  variant?: 'edit' | 'browse' | 'static'
  /** Why writes are refused here (mode, capability, offline…), or null. The directory's own capabilities, source and
   * lock are checked as well. */
  readOnlyReason?: string | null
  /** The Block showing the directory: a member's link names it, and a link to a member opens it here. */
  cellId?: string
  payload?: CellPayload
  standalone?: string
  placeFilter?: { place: PhotoRef; title: string; files: Photo[]; open: (key: string) => void }
  printing?: boolean
  /** `full`: the back button of the top bar. */
  onClose?: () => void
}

type MenuState = { kind: 'add' | 'more'; anchor: AnchorRect } | { kind: 'row'; anchor: AnchorRect; entry: Entry }
/** A file this size or smaller is read for the share sheet as its menu opens; a larger one is downloaded instead. */
const SEND_COPY_PREPARE_BYTES = 50 * 1024 * 1024
type DialogState =
  | { kind: 'rename'; entry: Entry }
  | { kind: 'mkdir' }
  | { kind: 'existing' }
  | { kind: 'remove'; entries: Entry[] }
  | { kind: 'move'; entries: Entry[] }
  | { kind: 'conflict'; names: string[]; done: (resolutions: Record<string, Resolution> | null) => void }
  | { kind: 'linkless' }
  | { kind: 'unmount' }

/** The rows being dragged inside this editor (an App-internal format: no text for other targets). */
const MOVE_MIME = 'application/vnd.buckyos-aiws.directory-rows+json'
/** Tells a preview opened again from the list from the one already open (its key remounts it). */
let previewNonce = 0
const nextPreviewNonce = () => { previewNonce += 1; return previewNonce }
/** A link to a member waiting for its Block's editor (Block id → path below the directory). */
const linkRequests = new Map<string, string>()
const LONG_PRESS_MS = 500

export function DirectoryEditor({ entityId: rootId, size, variant = 'edit', readOnlyReason = null, cellId, payload, standalone, printing, onClose, placeFilter }: DirectoryEditorProps) {
  const { t, compare, list } = useAiwsText()
  const store = useStore()
  const phone = usePhone()
  useOutlineVersion()
  const root = useEntity(rootId)
  const [crumbs, setCrumbs] = useState<Crumb[]>([])
  const place = placeOf(rootId, crumbs)
  const current = useEntity(place.entityId)
  const label = (key: string) => t(photoLabels[key])
  const ui = useWorkspaceUi()
  const saved = (payload?.config ?? {}) as PhotoConfig
  const insets = useContext(FullscreenInsets)
  const mobile = !placeFilter && phone && size === 'full' && insets !== noFullscreenInsets && !printing && !standalone && !crumbs.length && !!cellId &&
    saved.layout === 'photos' && saved.fixed_day == null && !saved.curated && !!saved.mobile_album && typeof saved.mobile_album === 'object'
  const albumWall = useAlbumWall(rootId, mobile ? cellId : undefined, saved)
  const variantName = useContext(ThemeContext).variant
  const grouping = !saved.curated && variantName && saved.wall_groups?.[variantName]
  const config = grouping === 'day' || grouping === 'place' ? { ...saved, wall_group: grouping } : saved
  const viewKey = 'block:' + (cellId ?? rootId) + '/view'
  const personal = (useUserState(viewKey) ?? {}) as PhotoConfig
  const setView = (change: PhotoConfig) => store.userState.set(viewKey, { ...personal, ...change } as Json)
  const configured = Array.isArray(config.presets) ? config.presets.filter((p) => p && typeof p.id === 'string' && typeof p.name === 'string') : []
  const presets: Preset[] = configured.length ? configured : config.layout === 'photos'
    ? [{ id:'day', name:label('day'),group:'day' },{ id:'added_by',name:label('added_by'),group:'added_by' },
      {id:'mine',name:label('mine'),filter:{op:'cmp',field_id:'added_by',operator:'eq',value:{$viewer:true}}}]
    : [{id:'list',name:label('list'),layout:'list'},{id:'grid',name:label('grid'),layout:'grid'}]
  const preset = presets.find((p) => p.id === personal.preset) ?? presets.find((p) => p.id === (config.preset ?? (config.layout === 'photos' ? config.group : config.layout))) ?? presets[0]
  const settings: PhotoConfig = placeFilter ? { ...config, mode: 'all', layout: 'photos' } : {...config,...preset,...personal}
  if (!personal.group && !configured.length && !personal.preset && !config.preset && config.group) settings.group = config.group
  const view = settings.layout ?? 'list'
  const wallEnabled = !placeFilter && !!config.wall && !crumbs.length
  const wall = wallEnabled && (printing || !!standalone || settings.mode === 'wall')
  const media = mobile || config.accept === 'media'
  const tables = Object.fromEntries(Object.entries(payload?.bindings ?? {}).filter(([k]) => ['places','items','footprints'].includes(k)).map(([k,v]) => [k,v.entity_id]))
  const paramId = paramExpression(config.fixed_day) ? config.fixed_day.$param : undefined
  const viewParams = useViewParams(paramId ? cellId : undefined)
  const definition = viewParams.definitions.find(d => d.id === paramId)
  const rawDay = paramId ? viewParams.values[paramId] : config.fixed_day
  const day = rawDay === undefined || rawDay === null || rawDay === definition?.all_value ? undefined
    : rawDay === definition?.empty_value ? null : typeof rawDay === 'number' ? rawDay
      : typeof rawDay === 'string' && /^D-?\d+$/.test(rawDay) ? Number(rawDay.slice(1)) : NaN
  const dateField = config.item_fields?.date
  const daily = useProjectedRecords(day === undefined || !dateField ? undefined : tables.items, undefined, !dateField ? undefined : day == null ?
    { op: 'cmp', field_id: dateField, operator: 'is_empty' } : { op: 'cmp', field_id: dateField, operator: 'eq', value: 'D' + day })
  const invalidDay = (paramId !== undefined && !definition) || (day != null && !Number.isSafeInteger(day)) ||
    (day !== undefined && tables.items && !dateField)
  const issue = viewParams.error || daily.error || (!viewParams.loading && invalidDay ? t('aiworkspace.map.invalidBindings') : null)
  const [filtering, setFiltering] = useState(false)
  const [filters, setFilters] = useState<PhotoFilters>({})
  const filter = placeFilter ? undefined : mobile ? albumWall.config.wall_filter : photoFilter(preset.filter, filters, day, tables.items ? daily.rows.map(row => row.record_id) : undefined)
  const params = typeof day === 'number' ? { ...(config.params as Record<string, Json>), day } : config.params
  const base = useTableBase(config.tz || config.base_date ? tables.items : null).base
  const timezone = base?.tz ?? config.tz
  const options = { ...tables,
    ...(config.item_fields && { item_fields: config.item_fields }), ...(config.place_fields && { place_fields: config.place_fields }),
    ...(config.footprint_fields && { footprint_fields: config.footprint_fields }),
    ...(config.base_date ? {base_date:config.base_date} : {}), ...(filter ? {filter} : {}), ...(params ? {params} : {}), ...(timezone ? {timezone} : {}) }
  const [version,invalidate] = useState(0)
  const refresh = useCallback(() => invalidate((v) => v+1),[])
  const load = useCallback(() => store.session.read<DirectoryContent>(place.entityId), [store, place.entityId])
  const read = useLoad<ReadOk<DirectoryContent>>(load, version)
  const data = read.data?.entity_id === place.entityId ? read.data : undefined
  const listed = useDirectoryListing(store, placeFilter ? '' : place.entityId, options, refresh)
  const listing = listed.data?.entity_id === place.entityId ? listed.data : null
  const mounted = Boolean(data?.content.payload.mount)
  const [optimistic,setOptimistic] = useState<Record<string,Rating>>({})
  const members = useMemo(() => {
    const out:Record<string,DirectoryMember> = { ...(listing?.members ?? data?.content.payload.members) }
    for (const [key,rating] of Object.entries(optimistic)) {
      const member = out[key]
      if (member?.kind === 'file') out[key] = { ...member,rating }
    }
    return out
  },[listing,data,optimistic])
  const reloadListing = listed.reload
  const reader = mounted ? mountReader(store) : sessionAssetReader(store.session)
  const entries: Entry[] = placeFilter ? placeFilter.files : mobile ? Object.entries(members).flatMap(([key,member]): Photo[] => member.kind === 'file' ?
    [{ id: 'm:' + key, key, name: key.split('/').at(-1)!, member, kind: 'file' }] : []) : entriesAt(members, place.prefix, compare).filter((e) => e.kind !== 'file' || (!issue && !viewParams.loading && !daily.loading && (!filter || listing?.matches?.has(e.key))))
  const photos = entries.filter((entry):entry is Photo => entry.kind === 'file')
  const byId = new Map(Object.values(members).flatMap((m) => m.kind === 'file' ? [[m.object_id,m] as const] : []))
  const storedPicks = (Array.isArray(config.picks) ? config.picks : []).filter((p) => typeof p?.object_id === 'string').map((p) => {
    const m = byId.get(p.object_id)
    return m?.kind === 'file' ? {...p,group:groupOf(m,config)} : p
  })
  const recommend = !mobile && wall && config.wall_groups && !config.curated && !config.wall_filter && !listing?.truncated
  const picks = recommend ? fill(storedPicks, photos.filter(e => e.member.media === 'image' || e.member.media === 'video' || /^(image|video)\//.test(e.member.media_type ?? ''))
    .sort((a, b) => (b.member.rating?.total ?? 0) - (a.member.rating?.total ?? 0) || a.member.object_id.localeCompare(b.member.object_id))
    .map(e => ({ object_id: e.member.object_id, group: groupOf(e.member, config) })), targetOf(config), config.wall_excluded) : storedPicks
  const chosen = new Map(picks.map((p) => [p.object_id,p]))
  const groups = album(mobile ? [] : entries,settings,wall,listing?.places ?? [])
  const missingPicks = config.curated && listing && !listing.truncated ? picks.filter(p => !byId.has(p.object_id)) : []
  if (config.curated && wall) {
    const rank = (key: string) => picks.findIndex(p => p.group === key)
    groups.sort(([a],[b]) => (rank(a) < 0 ? Infinity : rank(a)) - (rank(b) < 0 ? Infinity : rank(b)))
  }
  const [previewGroup,setPreviewGroup] = useState<string|null>(null)
  const files = mobile ? [] : wall ? picks.flatMap((p) => photos.filter((e) => e.member.object_id === p.object_id && groupOf(e.member,config) === previewGroup)) : groups.flatMap(([,items]) => items)
  const person = useCurrentUser()
  const presence = usePresence()
  const displayName = (id?:string) => {
    if (!id) return label('other')
    if (person?.userId === id) return person.displayName
    const found = presence.members.find((p) => p.principal === id)
    return found?.name ?? (found ? presenceName(found) : id)
  }
  const titleFor = (key:string,first:Photo) => {
    if (config.titles?.[key]) return config.titles[key]
    if (wall ? config.wall_group !== 'day' : settings.group === 'place') return first.member.place_title ?? (key || t('aiworkspace.directory.album.noPlace'))
    if (!wall && settings.group === 'added_by') return displayName(key)
    return [first.member.day == null ? '' : t('aiworkspace.directory.photo.dayN',{n:first.member.day}),key || label('noDate')].filter(Boolean).join(' · ')
  }
  const [links,setLinks] = useState<{entries:Photo[];time:boolean}|null>(null)
  const [canvas,setCanvas] = useState<Photo|null>(null)
  const [adjusting,setAdjusting] = useState(false)
  const uploadGroup = useRef<string|null>(null)
  const cameraInput = useRef<HTMLInputElement>(null)
  const cell = useEntity(cellId ?? '')

  const windowReadOnly = useReadOnlyReason()
  const access = useWriteAccess(current, current?.capabilities.includes('update') ? 'update' : 'append')
  // `append` adds, and changes only what the caller added (目录控件 TODO §3.1); `update` changes everything
  const canUpdate = Boolean(current?.capabilities.includes('update'))
  const capable = Boolean(current && !current.source && !current.degraded && (canUpdate || current.capabilities.includes('append')))
  const mayEdit = !placeFilter && variant === 'edit' && !readOnlyReason && !windowReadOnly && capable
  const canCurate = !placeFilter && !!cellId && !!cell?.capabilities.includes('update') && variant !== 'static' && !windowReadOnly && !printing
  const canWrite = mayEdit && access.editable && Boolean(data) && !read.error && (!mounted || Boolean(listing))
  const principal = store.session.principal
  const own = (entry: Entry) => canUpdate || addedBy(members, entry, principal)
  const allOwn = (chosen: Entry[]) => chosen.every(own)
  const shell = useShell()
  const ownerHere = store.session.info()?.owner === true
  const [outsider, setOutsider] = useState(true)
  useEffect(() => { void store.session.outsider().then((v) => setOutsider(v || !!store.session.principal?.startsWith('did:')), () => undefined) }, [store])
  const canExport = Boolean(current?.capabilities.includes('export'))
  const readOnlyText = variant !== 'edit' ? null : readOnlyReason ?? windowReadOnly ?? (current?.source ? t('aiworkspace.directory.readOnlySource') : current && !capable ? t('aiworkspace.directory.readOnly') : null)

  const [menu, setMenu] = useState<MenuState | null>(null)
  const [dialog, setDialog] = useState<DialogState | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [selecting, setSelecting] = useState(false)
  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set())
  const [preview, setPreview] = useState<{ key: string; nonce: number } | null>(null)
  const [shownKey, setShownKey] = useState<string | null>(null)
  const [dropping, setDropping] = useState(false)
  const addButton = useRef<HTMLButtonElement>(null)
  const localInput = useRef<HTMLInputElement>(null)
  const picker = useFilePicker(setError)
  const queue = uploadQueue(store)

  const placeKey = `${place.entityId}:${place.prefix}`
  // a new place starts without a selection or a preview
  // (a link to a member asks for its preview together with the move to its folder)
  const [seenPlace, setSeenPlace] = useState(placeKey)
  const [pendingPreview, setPendingPreview] = useState<string | null>(null)
  if (seenPlace !== placeKey) {
    setSeenPlace(placeKey); setSelecting(false); setSelected(new Set()); setMenu(null)
    setPreview(pendingPreview ? { key: pendingPreview, nonce: 0 } : null); setShownKey(pendingPreview); setPendingPreview(null)
  } else if (pendingPreview !== null) setPendingPreview(null)
  // a folder that is gone (removed, renamed or moved elsewhere, here or by someone else): up one level
  if (data && place.prefix && crumbs.at(-1)?.kind === 'folder' && !folderExists(members, place.prefix)) setCrumbs(crumbs.slice(0, -1))

  const enter = (entry: Entry) => {
    if (!placeInside(place, entry)) return
    setCrumbs([...crumbs, entry.kind === 'dir' ? { kind: 'dir', name: entry.name, entityId: entry.member.entity_id } : { kind: 'folder', name: entry.name }])
  }
  const openPreview = (key: string) => { setPreview({ key, nonce: nextPreviewNonce() }); setShownKey(key) }

  // a link to a member (`record=<path>`) opens its folder and previews it
  // (kept until an editor of that Block applies it: the first one mounted may be replaced before the path resolves)
  const [linkTick, setLinkTick] = useState(0)
  const scoped = !!placeFilter
  useRecordFocus(placeFilter ? '' : cellId ?? '', (focus) => { if (cellId) { linkRequests.set(cellId, focus.record); setLinkTick((n) => n + 1) } })
  useEffect(() => {
    const path = cellId ? linkRequests.get(cellId) : undefined
    if (scoped || !cellId || path === undefined) return
    let live = true
    void resolvePath(rootId, path, async (id) => (await store.session.read<DirectoryContent>(id).catch(() => null))?.content.payload.members).then((found) => {
      if (!live) return
      linkRequests.delete(cellId)
      if (!found) { store.notify('info', aiwsT('aiworkspace.directory.linkMissing')); return }
      const target = placeOf(rootId, found.crumbs)
      const key = found.name !== null && variant !== 'static' ? `${target.prefix}${found.name}` : null
      setPendingPreview(key)
      if (!mobile || !key || target.entityId !== rootId) setCrumbs(found.crumbs)
      // already there: the place does not change, the preview opens now
      if (key) { setPreview({ key, nonce: nextPreviewNonce() }); setShownKey(key) }
    })
    return () => { live = false }
  }, [cellId, linkTick, rootId, store, variant, mobile, scoped])

  const run = async (action: () => Promise<unknown>) => {
    setError(null)
    try { await action() } catch (failure) { setError(describeError(failure)) }
  }
  const rate = shell.identity.guest || !principal ? null : (entry: Photo, value: number | null) => run(async () => {
    if (optimistic[entry.key]) return
    const previous = entry.member.rating ?? {total:3*(listing?.raters ?? 1),mine:null,by:{}}
    const rating = summary(previous,principal,value)
    setOptimistic((all) => ({...all,[entry.key]:rating}))
    try {
      await rateFile(store, mounted ? { entityId: place.entityId, name: entry.key } : { objectId: entry.member.object_id }, value)
      window.dispatchEvent(new CustomEvent('aiws-dir-rated',{detail:{workspace_id:store.session.workspaceId,entity_id:place.entityId,names:[entry.key]}}))
      listed.confirmRating(entry.key, rating)
    } finally {
      setOptimistic((all) => { const rest = {...all}; delete rest[entry.key]; return rest })
    }
  })
  const updateWall = (fn:(c:PhotoConfig) => PhotoConfig) => run(async () => {
    if (cellId && canCurate) await changeWall(store,cellId,fn)
  })
  const change = (patch:Partial<PhotoConfig>) => void updateWall((c) => ({...c,...patch}))
  const pin = (e:Photo,patch?:Partial<Picked>) => void updateWall(c => setOnWall(c, e.member.object_id, groupOf(e.member,config), true, patch))
  const remove = (id:string) => void updateWall(c => setOnWall(c, id, '', false))
  const autoFill = () => run(async () => {
    if (!cellId || !canCurate) return
    const conditions = [filter,config.wall_filter,{op:'cmp',field_id:'media',operator:'in',value:['image','video']}].filter(Boolean)
    const result = unwrap(await store.session.call<Result<{items:(FileMember & {name:string;etag?:string})[]}>>('dir.query',{
      workspace_id:store.session.workspaceId,entity_ids:[rootId],...options, filter:conditions.length === 1 ? conditions[0] : {op:'and',args:conditions} as Json,
      sort:{field_id:'rating.'+(config.wall_sort ?? 'total'),desc:true},
    }))
    const ranked = result.items.map((m) => ({object_id:mounted ? mountedId(rootId,m.name,m.etag) : m.object_id,group:groupOf(m,config)}))
    await changeWall(store,cellId,(c) => ({...c,picks:fill((c.picks ?? []).map((p) => ({...p,group:chosen.get(p.object_id)?.group ?? p.group})),ranked,targetOf(config),c.wall_excluded)}))
  })

  /** "Same name here": the user's choice for each, or null when they cancelled. */
  const askConflicts = (names: string[]) => new Promise<Record<string, Resolution> | null>((resolve) => {
    setDialog({ kind: 'conflict', names, done: (resolutions) => { setDialog(null); resolve(resolutions) } })
  })

  const addFiles = (chosen: File[], capture = false) => run(async () => {
    const group = uploadGroup.current
    uploadGroup.current = null
    if (!canWrite || !chosen.length) return
    const link:PhotoLink = {}
    if (group && window.confirm(label('confirm'))) {
      if (config.wall_group === 'day') link.date = group
      else if (tables.places) link.place = {entity_id:tables.places,selector:{kind:'table_record',record_id:group}}
    }
    const valid = chosen.filter((file) => !nameError({},place.prefix,file.name))
    if (valid.length !== chosen.length) setError(t('aiworkspace.directory.name.invalidFiles',{names:chosen.filter((f) => !valid.includes(f)).map((f) => f.name).join(', ')}))
    const target = group !== null && cellId && canCurate ? {cellId,group} : undefined
    queue.add(rootId, place, valid.map((file) => ({file,name:file.name,mode:'new',capture,link,wall:target})))
  })

  const freeName = (base: string) => (nameTaken(members, place.prefix, base) ? keepBothName(base, (n) => nameTaken(members, place.prefix, n)) : base)
  const pickFromZone = () => { void picker.files({ multiple: true, title: t('aiworkspace.directory.add.zoneTitle') }).then((chosen) => { if (chosen?.length) void addFiles(chosen) }) }
  /** Zone files dropped in (剪贴板规范 §2.2): read with this user's session, then added as files picked from the Zone are.
   * A folder is not taken apart into this place: said so. */
  const addZoneItems = (items: ZoneContent[]) => run(async () => {
    const files = items.filter((item) => item.kind === 'file')
    if (files.length < items.length) store.notify('info', t('aiworkspace.directory.foldersSkipped', { count: items.length - files.length }))
    if (files.length > 0) await addFiles(await readZoneItems(files))
  })
  const pickFromDevice = () => { uploadGroup.current = null; localInput.current?.click() }
  const uploadButtons = (group:string|null = null) => canWrite && <span className="aiws-photo-upload">
    {phone && media && <button type="button" className="is-primary" onClick={() => { uploadGroup.current=group;cameraInput.current?.click() }}>{label('camera')}</button>}
    <button type="button" data-testid="aiws-directory-device" onClick={() => {uploadGroup.current=group;localInput.current?.click()}}>{label(phone && media ? 'library' : 'upload')}</button>
  </span>

  const doMove = (moving: Entry[], to: Place) => run(async () => {
    if (samePlace(to, place)) return
    const names = mounted ? moving.filter((entry) => to.entityId === place.entityId && nameTaken(members, to.prefix, entry.name)).map((entry) => entry.name) : await moveConflicts(store, moving, to)
    const resolutions = names.length > 0 ? await askConflicts(names) : {}
    if (!resolutions) return
    if (mounted) { await moveMounted(store, place, moving, to, members, resolutions); reloadListing() }
    else await moveEntries(store, place, moving, to, resolutions)
    setSelecting(false)
    setSelected(new Set())
  })

  const download = (targets: Entry[]) => run(async () => {
    for (const entry of targets) if (entry.kind === 'file' && canExport) {
      const target = mounted ? { name: entry.key } : { object_id: entry.member.object_id }
      const { url } = unwrap(await store.session.call<Result<{ url: string }>>('asset.stream_url', {
        workspace_id: store.session.workspaceId, entity_id: place.entityId, ...target,
      }))
      const a = document.createElement('a')
      a.href = url
      a.download = entry.name
      a.click()
    }
  })
  // keeping a file is saving it into the Zone (the user's main file system); downloading stays the other entry
  const saveZone = useDirectorySaveToZone(store, reader.read)
  const saveToZone = (targets: Entry[]) => run(async () => {
    const saved = await saveZone(targets.flatMap((entry) => (entry.kind === 'file' ? [{ name: entry.name, objectId: entry.member.object_id }] : [])))
    if (saved.status !== 'saved') return
    store.notify('info', saved.count === 1 ? t('aiworkspace.directory.saveToZone.saved', { path: saved.path }) : t('aiworkspace.directory.saveToZone.savedMany', { count: saved.count, path: saved.path }))
    if (selecting) { setSelecting(false); setSelected(new Set()) }
  })

  // "Send a copy…" of the file whose menu is open (TODO #798 §3 D): to an app of this device through its share sheet,
  // which opens within the tap, so the copy is read as the menu opens. A phone that can sends instead of downloading (B).
  const menuFile = menu?.kind === 'row' && menu.entry.kind === 'file' ? menu.entry : null
  const sendKey = menuFile?.kind === 'file' ? `aiws:${store.session.workspaceId}:${menuFile.member.object_id}` : null
  const menuFileSendable = menuFile?.kind === 'file' && canExport && (menuFile.member.size ?? Infinity) <= SEND_COPY_PREPARE_BYTES
    && canSendCopy(menuFile.name, menuFile.member.media_type, menuFile.member.size)
  const sendState = useSendCopyState(menuFileSendable ? sendKey : null)
  useEffect(() => {
    if (!menuFileSendable || !sendKey || menuFile?.kind !== 'file') return
    void prepareSendCopy(sendKey, { name: menuFile.name, mime: menuFile.member.media_type }, () => reader.read(menuFile.member.object_id))
  }, [menuFile, menuFileSendable, sendKey, reader])
  const sendOffered = (entry: Entry) => menuFileSendable && menuFile === entry && sendState !== 'failed'
  const sendCopy = () => {
    if (!sendKey) return
    sendPreparedCopy(sendKey).catch((error: unknown) => store.notify('error', t('aiworkspace.directory.sendCopyFailed', { reason: error instanceof Error ? error.message : String(error) })))
  }

  const linkCell = cellId ?? store.outline.all().find((e) => e.type_id === 'buckyos.cell' && e.source_id === rootId && !e.deleted)?.entity_id
  const copyLink = (entry: Entry) => {
    if (!linkCell) { setDialog({ kind: 'linkless' }); return }
    copyRecordLink(store, linkCell, mobile && entry.kind === 'file' ? entry.key : pathOf(crumbs, entry.name), null, t('aiworkspace.directory.linkCopied'))
  }

  const replaceFile = (entry: Entry) => {
    if (entry.kind !== 'file') return
    void picker.file().then((file) => { if (file) queue.add(rootId, place, [{ file, name: entry.name, mode: 'replace' }]) })
  }

  // the near toolbar's "add" on a canvas: the editor opens with the add menu
  const intent = useIntent(cellId ?? '')
  useEffect(() => {
    // it waits for the directory: "add" needs to know whether this editor may write
    if (!intent || !cellId || variant !== 'edit' || !data) return
    consumeIntent(store, cellId, intent)
    if (intent.value === 'add' && canWrite && !mobile) setMenu({ kind: 'add', anchor: anchorOf(addButton.current) })
  }, [store, intent, cellId, variant, canWrite, data, mobile])

  const toggle = (entry: Entry) => setSelected((previous) => {
    const next = new Set(previous)
    if (next.has(entry.id)) next.delete(entry.id)
    else next.add(entry.id)
    return next
  })
  const chosenEntries = entries.filter((entry) => selected.has(entry.id))
  // videos of this directory become the footage of a new video (a mounted folder's are not Workspace files)
  const isFootage = (e: Entry) => e.kind === 'file' && roleOf(e.member.media_type ?? '', e.name) === 'footage'
  const canFilm = canExport && !mounted && canStart(store)
  const makeVideo = (chosen: readonly Entry[]) => {
    void run(async () => startWith(store, chosen.flatMap((e) => (e.kind === 'file' ? [{ entity_id: place.entityId, member: e.key, name: e.name, object_id: e.member.object_id, size: e.member.size, media_type: e.member.media_type }] : [])), ui.openEntity))
  }
  const startSelecting = (entry?: Entry) => { setSelecting(true); setSelected(new Set(entry ? [entry.id] : [])); setPreview(null) }

  const select = useSelectContent()
  const mountPath = data?.content.payload.mount?.replace(/^cyfs:\/\//, '') ?? null
  const mountFolder = () => run(async () => {
    const result = await select({ mode: 'folder', writable: true, title: t('aiworkspace.directory.mount.title') }, { id: 'aiws-directory-mount' })
    if (result.action !== 'selected') return
    const target = result.items[0]
    if (!target || target.origin !== 'zone' || target.source.kind !== 'cyfs-path') throw new Error(t('aiworkspace.directory.mount.zoneOnly'))
    const fresh = await readDirectory(store, place.entityId)
    if (!await setMount(store, place.entityId, target.source.path, fresh.content.key_revs.mount ?? 0, t('aiworkspace.directory.mount.edit', { name: here }))) throw new Error(t('aiworkspace.directory.saveFailed'))
  })
  const unmount = async () => {
    const fresh = await readDirectory(store, place.entityId)
    if (!await setMount(store, place.entityId, null, fresh.content.key_revs.mount ?? 0, t('aiworkspace.directory.mount.unmountEdit', { name: here }))) throw new Error(t('aiworkspace.directory.saveFailed'))
  }
  const openMountInFiles = () => { if (mountPath) desktopUIStore.openAppWindow('files', { launch: filesOpenLaunch(mountPath) }) }

  const addItems: DirMenuItem[] = [
    { id: 'device', label: t('aiworkspace.directory.add.device'), icon: Upload, testId: 'aiws-directory-add-device', run: pickFromDevice },
    ...(outsider ? [] : [{ id: 'zone', label: t('aiworkspace.directory.add.zone'), icon: FolderInput, testId: 'aiws-directory-add-zone', run: pickFromZone }]),
    { id: 'mkdir', label: t('aiworkspace.directory.add.folder'), icon: FolderPlus, testId: 'aiws-directory-add-folder', run: () => setDialog({ kind: 'mkdir' }) },
    ...(mounted ? [] : [{ id: 'existing', label: t('aiworkspace.directory.add.existing'), icon: FolderOpen, testId: 'aiws-directory-add-existing', run: () => setDialog({ kind: 'existing' }) }]),
  ]
  const rowItems = (entry: Entry): DirMenuItem[] => [
    ...(entry.kind === 'file' ? [{ id: 'preview', label: t('aiworkspace.directory.preview'), icon: Eye, testId: 'aiws-directory-action-preview', run: () => openPreview(entry.key) }]
      : [{ id: 'open', label: t('aiworkspace.directory.open'), icon: FolderOpen, testId: 'aiws-directory-action-open', run: () => enter(entry) }]),
    ...(entry.kind === 'file' && canWrite && own(entry) ? [
      { id:'place',testId:'aiws-directory-photo-place',label:mobile ? t('aiworkspace.directory.album.adjust') : label('location'),icon:Pin,run:()=>setLinks({entries:[entry],time:false}) },
      { id:'time',testId:'aiws-directory-photo-time',label:label('time'),icon:Pencil,run:()=>setLinks({entries:[entry],time:true}) },
    ]:[]),
    ...(entry.kind === 'file' && !mounted && canExport ? [
      {id:'copy',testId:'aiws-directory-photo-copy',label:label('copy'),icon:Copy,run:()=>copyPhoto(store,entry)},
      {id:'canvas',testId:'aiws-directory-photo-canvas',label:label('canvas'),icon:Plus,run:()=>setCanvas(entry)},
    ]:[]),
    ...(entry.kind === 'file' && canCurate && wallEnabled ? [{id:'pin',testId:'aiws-directory-photo-pin',label:label(chosen.has(entry.member.object_id)?'unpin':'pin'),icon:Pin,
      run:()=>chosen.has(entry.member.object_id)?remove(entry.member.object_id):pin(entry)}]:[]),
    ...(mayEdit && own(entry) ? [{ id: 'rename', label: t('aiworkspace.directory.rename'), icon: Pencil, testId: 'aiws-directory-rename', disabled: canWrite ? false as const : t('aiworkspace.directory.working'), run: () => setDialog({ kind: 'rename', entry }) }] : []),
    ...(mayEdit && entry.kind === 'file' && own(entry) ? [{ id: 'replace', label: t('aiworkspace.directory.replace'), icon: Replace, testId: 'aiws-directory-replace', disabled: canWrite ? false as const : t('aiworkspace.directory.working'), run: () => replaceFile(entry) }] : []),
    ...(mayEdit && !mounted && own(entry) ? [{ id: 'move', label: t('aiworkspace.directory.moveTo'), icon: FolderInput, testId: 'aiws-directory-move', disabled: canWrite ? false as const : t('aiworkspace.directory.working'), run: () => setDialog({ kind: 'move', entries: [entry] }) }] : []),
    ...(entry.kind === 'file' ? [
      // a guest, a Limited account or an External DID has no "My Files" here: downloading stays
      ...(outsider ? [] : [{ id: 'save-zone', label: t('aiworkspace.directory.saveToZone'), icon: FolderDown, testId: 'aiws-directory-save-zone', disabled: canExport ? false as const : t('aiworkspace.directory.needsExport'), run: () => { void saveToZone([entry]) } }]),
      ...(offersDownload(sendOffered(entry)) ? [{ id: 'download', label: t('aiworkspace.directory.download'), icon: Download, testId: 'aiws-directory-download', disabled: canExport ? false as const : t('aiworkspace.directory.needsExport'), run: () => { void download([entry]) } }] : []),
      ...(sendOffered(entry) ? [{ id: 'send-copy', label: sendState === 'ready' ? t('aiworkspace.directory.sendCopy') : t('aiworkspace.directory.preparingCopy'), icon: Send, testId: 'aiws-directory-send-copy', disabled: sendState === 'ready' ? false as const : t('aiworkspace.directory.preparingCopy'), run: sendCopy }] : []),
    ] : []),
    { id: 'link', label: t('aiworkspace.directory.copyLink'), icon: Link2, testId: 'aiws-directory-copy-link', run: () => copyLink(entry) },
    ...(variant !== 'static' ? [{ id: 'select', label: t('aiworkspace.directory.select'), icon: ListChecks, testId: 'aiws-directory-select', run: () => startSelecting(entry) }] : []),
    ...(mayEdit && own(entry) ? [{ id: 'remove', label: t('aiworkspace.directory.remove'), icon: Trash2, danger: true, testId: 'aiws-directory-remove', disabled: canWrite ? false as const : t('aiworkspace.directory.working'), run: () => setDialog({ kind: 'remove', entries: [entry] }) }] : []),
  ]
  const moreItems: DirMenuItem[] = [
    { id: 'select', label: t('aiworkspace.directory.select'), icon: ListChecks, testId: 'aiws-directory-select-mode', disabled: entries.length ? false : t('aiworkspace.directory.emptyTitle'), run: () => startSelecting() },
    { id:'view',testId:'aiws-directory-photo-view',label:label('layout'),icon:Eye,run:()=>setAdjusting(!adjusting) },
    { id:'reset',testId:'aiws-directory-photo-reset',label:label('reset'),icon:Replace,run:()=>store.userState.set(viewKey,null) },

    ...(cellId || linkCell ? [{ id: 'link', label: t('aiworkspace.directory.copyFolderLink'), icon: Copy, testId: 'aiws-directory-copy-folder-link', run: () => { if (linkCell) copyRecordLink(store, linkCell, crumbs.map((c) => c.name).join('/'), null, t('aiworkspace.directory.linkCopied')) } }] : []),
    // the owner mounts an empty directory on a folder of their Files, or takes the mount away (目录控件 TODO §3.5)
    ...(ownerHere && mayEdit && !place.prefix && !current?.source ? (mounted ? [
      { id: 'open-files', label: t('aiworkspace.directory.mount.open'), icon: ExternalLink, testId: 'aiws-directory-mount-open', run: openMountInFiles },
      { id: 'unmount', label: t('aiworkspace.directory.mount.unmount'), icon: Unlink, testId: 'aiws-directory-unmount', disabled: canWrite ? false as const : t('aiworkspace.directory.working'), run: () => setDialog({ kind: 'unmount' }) },
    ] : [
      { id: 'mount', label: t('aiworkspace.directory.mount.menu'), icon: FolderSync, testId: 'aiws-directory-mount', disabled: !canWrite ? t('aiworkspace.directory.working') : Object.keys(members).length > 0 ? t('aiworkspace.directory.mount.notEmpty') : false as const, run: mountFolder },
    ]) : []),
  ]

  // ---- rows: tap opens (or toggles while selecting), ⋯ has the actions, a long press starts selecting
  const press = useRef<{ timer: number; x: number; y: number; fired: boolean; touch: boolean } | null>(null)
  const cancelPress = () => { if (press.current) window.clearTimeout(press.current.timer) }
  // the click a browser may send when the finger lifts after a long press is not a tap (it lands wherever selecting
  // moved things): it is dropped, until the next press
  const ghost = useRef(false)
  const swallowGhostClick = (event: ReactMouseEvent) => { if (ghost.current) { ghost.current = false; event.preventDefault(); event.stopPropagation() } }
  const rowHandlers = (entry: Entry) => placeFilter || variant === 'static' ? {} : {
    onPointerDown: (event: ReactPointerEvent) => {
      cancelPress()
      if (event.button !== 0) { press.current = null; return }
      const state = { timer: 0, x: event.clientX, y: event.clientY, fired: false, touch: event.pointerType !== 'mouse' }
      state.timer = window.setTimeout(() => {
        state.fired = true
        ghost.current = true
        if (selecting) toggle(entry)
        else startSelecting(entry)
      }, LONG_PRESS_MS)
      press.current = state
    },
    onPointerMove: (event: ReactPointerEvent) => { const p = press.current; if (p && Math.hypot(event.clientX - p.x, event.clientY - p.y) > 10) cancelPress() },
    onPointerUp: cancelPress,
    onPointerCancel: cancelPress,
    onContextMenu: (event: ReactMouseEvent) => {
      event.preventDefault()
      // a finger's long press selects; a mouse's right click opens the row's menu
      if (press.current?.touch) return
      setMenu({ kind: 'row', anchor: { left: event.clientX, top: event.clientY, width: 0, height: 0 }, entry })
    },
  }
  const activate = (entry: Entry) => {
    if (press.current?.fired) { press.current = null; return }
    press.current = null
    if (selecting) { toggle(entry); return }
    if (entry.kind === 'file') (placeFilter?.open ?? openPreview)(entry.key)
    else enter(entry)
  }

  // ---- desktop: files dropped in are added; rows dragged onto a folder or a breadcrumb step move
  const draggable = canWrite && !phone && variant === 'edit'
  const photoDrag = useRef<string | null>(null)
  const endPhotoDrag = () => { if (photoDrag.current) desktopTransfers.withdraw(photoDrag.current); photoDrag.current = null }
  const dragRows = (event: DragEvent, entry: Entry) => {
    const ids = selecting && selected.has(entry.id) ? [...selected] : [entry.id]
    event.dataTransfer.setData(MOVE_MIME, JSON.stringify({ place, ids }))
    // outside this list the drag carries every dragged photo or none: a row that cannot go along (a sub-folder, another
    // kind of file) leaves the rows a move inside the directory only
    const dragged = entries.filter((e) => ids.includes(e.id))
    const photosOnly = dragged.flatMap((e) => (e.kind === 'file' && /^(image|video)\//.test(e.member.media_type ?? '') ? [e] : []))
    endPhotoDrag()
    if (!mounted && canExport && photosOnly.length > 0 && photosOnly.length === dragged.length) photoDrag.current = dragPhotos(store,photosOnly,event.dataTransfer)
    event.dataTransfer.effectAllowed = 'copyMove'
  }
  const dropTarget = (to: Place) => ({
    onDragOver: (event: DragEvent) => { if (draggable && event.dataTransfer.types.includes(MOVE_MIME)) { event.preventDefault(); event.stopPropagation(); event.dataTransfer.dropEffect = 'move' } },
    onDrop: (event: DragEvent) => {
      const raw = event.dataTransfer.getData(MOVE_MIME)
      if (!raw) return
      event.preventDefault()
      event.stopPropagation()
      const moved = JSON.parse(raw) as { place: Place; ids: string[] }
      if (!samePlace(moved.place, place)) return
      void doMove(entries.filter((entry) => moved.ids.includes(entry.id)), to)
    },
  })
  // files from this device and Zone references; this editor claims the drop it takes (the canvas around skips it)
  const fileDrop = draggable ? {
    onDragOver: (event: DragEvent) => {
      // rows let go of over a list and not on a folder: the drag is given up, the canvas around does not take it
      if (event.dataTransfer.types.includes(MOVE_MIME)) { event.stopPropagation(); return }
      const types = transferTypes(event.dataTransfer)
      if (types.includes('files') || types.includes(CONTENT_REFS_FORMAT)) { event.preventDefault(); event.stopPropagation(); event.dataTransfer.dropEffect = 'copy'; setDropping(true) }
    },
    onDragLeave: (event: DragEvent) => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setDropping(false) },
    onDrop: (event: DragEvent) => {
      if (event.dataTransfer.types.includes(MOVE_MIME)) return
      const reader = readTransferEvent(event.dataTransfer)
      const refs = reader.contentRefs()
      if (!refs && reader.files.length === 0) return
      event.preventDefault()
      event.stopPropagation()
      setDropping(false)
      if (refs) void addZoneItems(refs.items)
      else void addFiles(reader.files)
    },
  } : {}

  const rootName = placeFilter?.title || (root ? entityLabel(root) : t('aiworkspace.directory.defaultName'))
  const here = crumbs.at(-1)?.name ?? rootName
  const crumbPlace = (depth: number) => placeOf(rootId, crumbs.slice(0, depth))
  const breadcrumb = (
    <nav className="aiws-dir-crumbs" aria-label={t('aiworkspace.directory.crumbs')} data-testid="aiws-directory-crumbs">
      {crumbs.length > 0 && variant !== 'static' && (
        <button type="button" className="aiws-dir-icon" data-testid="aiws-directory-up" aria-label={t('aiworkspace.directory.up')} title={t('aiworkspace.directory.up')} onClick={() => setCrumbs(crumbs.slice(0, -1))}><ArrowLeft size={18} aria-hidden="true" /></button>
      )}
      {[rootName, ...crumbs.map((crumb) => crumb.name)].map((name, depth) => (
        <span key={depth} className="aiws-dir-crumb-step">
          {depth > 0 && <ChevronRight size={14} aria-hidden="true" />}
          {variant === 'static' ? <span className="aiws-dir-crumb">{name}</span> : (
            <button type="button" className="aiws-dir-crumb" data-testid="aiws-directory-crumb" data-depth={depth} aria-current={depth === crumbs.length ? 'location' : undefined}
              onClick={() => setCrumbs(crumbs.slice(0, depth))} {...(depth < crumbs.length ? dropTarget(crumbPlace(depth)) : {})}>{name}</button>
          )}
        </span>
      ))}
    </nav>
  )

  const metaOf = (entry: Entry) => entry.kind === 'file' ? (typeof entry.member.size === 'number' ? formatBytes(entry.member.size) : '')
    : entry.kind === 'folder' ? t('aiworkspace.directory.items', { count: entry.count }) : t('aiworkspace.directory.linked')
  /** What a removal takes away, said before it is confirmed (a folder goes with everything in it). */
  const removeBody = (entries: Entry[]) => {
    const { files, folders, links } = removalOf(members, entries)
    const what = [...(files ? [t('aiworkspace.directory.removeFiles', { count: files })] : []), ...(folders ? [t('aiworkspace.directory.removeFolders', { count: folders })] : [])]
    if (!what.length) return t('aiworkspace.directory.removeLinksOnly')
    return links ? t('aiworkspace.directory.removeBodyLinks', { what: list(what), count: links }) : t('aiworkspace.directory.removeBody', { what: list(what) })
  }

  const row = (entry: Entry) => {
    const isSelected = selected.has(entry.id)
    const label = entry.kind === 'file' ? entry.name : t('aiworkspace.directory.folderNamed', { name: entry.name })
    if (variant === 'static' && view === 'list') {
      return (
        <div key={entry.id} className="aiws-dir-row" role="listitem" data-testid="aiws-directory-member" data-name={entry.name} data-kind={entry.kind === 'file' ? 'file' : 'dir'}>
          <span className="aiws-dir-main"><Thumb kind={entry.kind} member={entry.kind === 'file' ? entry.member : undefined} name={entry.name} reader={reader} by={entry.kind === 'file' ? entry.member.added_by : undefined} display={entry.kind === 'file' ? displayName(entry.member.added_by) : undefined} avatar={entry.kind === 'file' && person?.userId === entry.member.added_by ? person?.avatarUrl : undefined} /><span className="aiws-dir-name">{entry.name}</span><span className="aiws-dir-meta">{metaOf(entry)}</span></span>
        </div>
      )
    }
    return (
      <div key={entry.id} className={`aiws-dir-row${isSelected ? ' is-selected' : ''}${shownKey !== null && preview && entry.kind === 'file' && entry.key === shownKey ? ' is-shown' : ''}`} role="listitem"
        data-testid="aiws-directory-member" data-name={entry.name} data-kind={entry.kind === 'file' ? 'file' : 'dir'} data-folder={entry.kind === 'folder' ? 'true' : undefined} data-selected={selecting ? String(isSelected) : undefined}
        draggable={draggable && (own(entry) || canExport)} onDragStart={draggable && (own(entry) || canExport) ? (event) => dragRows(event, entry) : undefined} onDragEnd={endPhotoDrag} {...(entry.kind !== 'file' ? dropTarget(placeInside(place, entry)!) : {})}>
        <button type="button" className="aiws-dir-main" data-testid="aiws-directory-open" aria-label={selecting ? t(isSelected ? 'aiworkspace.directory.deselectNamed' : 'aiworkspace.directory.selectNamed', { name: entry.name }) : label}
          aria-pressed={selecting ? isSelected : undefined} onClick={() => activate(entry)} {...rowHandlers(entry)}>
          {selecting && <span className={`aiws-dir-tick${isSelected ? ' is-on' : ''}`} aria-hidden="true" />}
          <Thumb kind={entry.kind} member={entry.kind === 'file' ? entry.member : undefined} name={entry.name} reader={reader} by={entry.kind === 'file' ? entry.member.added_by : undefined} display={entry.kind === 'file' ? displayName(entry.member.added_by) : undefined} avatar={entry.kind === 'file' && person?.userId === entry.member.added_by ? person?.avatarUrl : undefined} />
          <span className="aiws-dir-name">{entry.name}</span>
          <span className="aiws-dir-meta">{metaOf(entry)}</span>
        </button>
        {entry.kind === 'file' && <Badge rating={entry.member.rating} raters={listing?.raters ?? 0}/>}
        {entry.kind === 'file' && wallEnabled && chosen.has(entry.member.object_id) && <Pin className="aiws-photo-pin" size={18} fill="currentColor"/>}

        {!placeFilter && !selecting && (
          <button type="button" className="aiws-dir-icon aiws-dir-row-more" data-testid="aiws-directory-row-menu" aria-label={t('aiworkspace.directory.rowMenu', { name: entry.name })} title={t('aiworkspace.directory.rowMenu', { name: entry.name })}
            aria-haspopup="menu" onClick={(event) => setMenu({ kind: 'row', anchor: anchorOf(event.currentTarget), entry })}><MoreHorizontal size={18} aria-hidden="true" /></button>
        )}
      </div>
    )
  }

  const people = useMemo(() => placeFilter ? [] : contributors(members), [members, placeFilter])
  const totalBytes = entries.reduce((sum, entry) => sum + (entry.kind === 'file' ? entry.member.size ?? 0 : entry.kind === 'folder' ? entry.size : 0), 0)
  const unreadable = read.error && !data
  const previewing = preview && variant !== 'static' && files.some((file) => file.key === preview.key)

  let body: ReactNode
  if (unreadable) body = (
    <div className="aiws-error" role="alert" data-testid="aiws-directory-error">{t('aiworkspace.directory.unreadable', { error: read.error ?? '' })}
      <button type="button" onClick={read.reload}>{t('aiworkspace.common.retry')}</button>
      {crumbs.length > 0 && <button type="button" onClick={() => setCrumbs(crumbs.slice(0, -1))}>{t('aiworkspace.directory.up')}</button>}
    </div>
  )
  else if (!data) body = <div className="aiws-muted aiws-dir-loading">{t('aiworkspace.directory.loading')}</div>
  else if (issue) body = <div className="aiws-error" role="alert">{issue}</div>
  else if (daily.loading || viewParams.loading || filter && !listing && !listed.error) body = <div role="status">{t('aiworkspace.blocks.loading')}</div>
  else if (mobile) body = null
  else if (wall) body = <Highlights missing={missingPicks} config={{...config,picks}} groups={groups} reader={reader} raters={listing?.raters ?? 0}
    edit={canCurate} upload={uploadButtons} title={titleFor} change={change} pin={pin} remove={remove}
    onOpen={(photo) => { setPreviewGroup(groupOf(photo.member,config));openPreview(photo.key) }}
    empty={<div className="aiws-dir-empty">{Object.keys(members).length ? label('noMatch') : <>{t('aiworkspace.directory.emptyTitle')}{uploadButtons('')}</>}</div>}/>
  else if (entries.length === 0 && Object.keys(members).length && filter) body = <div className="aiws-dir-empty">{label('noMatch')}</div>
  else if (entries.length === 0) body = (
    <div className="aiws-dir-empty" data-testid="aiws-directory-empty">
      <FolderOpen size={32} aria-hidden="true" />
      <b>{t('aiworkspace.directory.emptyTitle')}</b>
      {canWrite ? (
        <>
          {!outsider && <span className="aiws-muted">{t('aiworkspace.directory.emptyHint')}</span>}
          <div className="aiws-dir-empty-actions">
            {uploadButtons()}
            {!outsider && <button type="button" data-testid="aiws-directory-empty-zone" onClick={pickFromZone}><FolderInput size={18}/>{t('aiworkspace.directory.add.zone')}</button>}
            <button type="button" data-testid="aiws-directory-empty-folder" onClick={() => setDialog({ kind: 'mkdir' })}><FolderPlus size={18} aria-hidden="true" />{t('aiworkspace.directory.add.folder')}</button>
          </div>
          <span className="aiws-muted aiws-dir-limits">{t('aiworkspace.directory.limits')}</span>
        </>
      ) : variant === 'edit' && <span className="aiws-muted">{t('aiworkspace.directory.empty')}</span>}
    </div>
  )
  else body = <div className={`aiws-dir-list is-${view === 'photos' ? 'grid is-photos' : view} size-${settings.size ?? 'm'}`} role="list" aria-label={here}>
    {entries.filter((e) => e.kind !== 'file').map(row)}
    {groups.map(([key,items]) => [
      (settings.group ?? (view === 'photos' ? 'day':'none')) !== 'none' && <h3 key={'group:'+key} className="aiws-photo-title">{settings.group === 'added_by' && key && <span className="aiws-photo-avatar">{person?.userId === key && person.avatarUrl ? <img src={person.avatarUrl} alt=""/> : displayName(key).slice(0,1).toUpperCase()}</span>}{titleFor(key,items[0])} · {items.length}</h3>,
      ...items.map(row),
    ])}
  </div>
  const controls = (keys:string[], value:string, select:(s:string)=>void) => <div className="aiws-photo-switch">{keys.map((k) => <button type="button" key={k} aria-pressed={k===value} onClick={() => select(k)}>{label(k)}</button>)}</div>

  return (
    <LockScope entity={mayEdit ? current : undefined}>
      <section className={`aiws-directory aiws-dir is-${size} is-${variant}${dropping ? ' is-dropping' : ''}${phone ? ' is-phone' : ''}`} data-testid="aiws-directory" data-size={size} data-variant={variant}
        data-view={view} data-place={placeKey} data-place-table={placeFilter?.place.entity_id} data-place-record={placeFilter?.place.selector.record_id} aria-label={rootName} data-role={variant === 'edit' && size === 'embedded' ? 'editor' : undefined} onClickCapture={swallowGhostClick} onPointerDownCapture={() => { ghost.current = false }} {...fileDrop}>
        {mobile ? <>
          {body ?? (listing && current?.capabilities.includes('read') && !read.error ?
            <MobileAlbum key={rootId + ':' + cellId} directory={rootId} cellId={cellId} config={saved} wall={albumWall} reader={reader}
              photos={photos} listing={listing} displayName={displayName} canExport={canExport}
              rate={rate} upload={canWrite ? pickFromDevice : null} download={photo => void download([photo])}
              more={(entry,anchor) => setMenu({kind:'row',entry,anchor})}
              makeVideo={canFilm ? makeVideo : null}
              openKey={preview?.key} clearKey={() => setPreview(null)} covered={!!(menu || links || dialog || canvas)}
              onError={setError} error={error} /> :
            <div role="status" style={{paddingTop: insets.top}}>{listed.error ?? read.error ?? t('aiworkspace.directory.loading')}</div>)}
        </> : <>
        {size === 'full' && (
          <div className="aiws-dir-topbar">
            {onClose && <button type="button" className="aiws-dir-icon" data-testid="aiws-directory-close" aria-label={t('aiworkspace.directory.back')} title={t('aiworkspace.directory.back')} onClick={onClose}><ArrowLeft size={20} aria-hidden="true" /></button>}
            <b className="aiws-dir-title">{rootName}</b>
          </div>
        )}
        {!placeFilter && variant !== 'static' && (
          <div className="aiws-dir-head">
            {size !== 'embedded' && <FolderOpen className="aiws-dir-head-icon" size={18} aria-hidden="true" />}
            {breadcrumb}
            {mayEdit && <button ref={addButton} type="button" className="aiws-dir-add is-primary" data-testid="aiws-directory-upload" disabled={!canWrite} aria-haspopup="menu"
              onClick={(event) => setMenu({ kind: 'add', anchor: anchorOf(event.currentTarget) })}><Plus size={18} aria-hidden="true" /><span>{t('aiworkspace.directory.add')}</span></button>}
            {uploadButtons()}
            <button type="button" className="aiws-dir-icon" data-testid="aiws-directory-more" aria-label={t('aiworkspace.directory.more')} title={t('aiworkspace.directory.more')} aria-haspopup="menu"
              onClick={(event) => setMenu({ kind: 'more', anchor: anchorOf(event.currentTarget) })}><MoreHorizontal size={18} aria-hidden="true" /></button>
          </div>
        )}
        {variant === 'static' && <div className="aiws-dir-head">{breadcrumb}</div>}
        {!placeFilter && <div className="aiws-photo-bar">
          {media && variant !== 'static' && <button type="button" aria-pressed={filtering} data-testid="aiws-photo-filters" onClick={() => setFiltering(v => !v)}>
            {t('aiworkspace.map.filters')}{Object.values(filters).some(Boolean) && ' •'}
          </button>}
          {wallEnabled && !standalone && controls(['wall','all'],wall?'wall':'all',(mode) => setView({mode:mode as 'wall'|'all'}))}
          {wall && canCurate && <button type="button" className="is-primary" onClick={() => void autoFill()}>{label('fill')}</button>}
          <div className="aiws-photo-switch">{presets.filter((p) => !standalone || p.filter || p.layout!=='list' && p.layout!=='grid').map((p) =>
            <button key={p.id} type="button" aria-pressed={preset.id === p.id} onClick={() => store.userState.set(viewKey,{mode:settings.mode ?? 'all',preset:p.id})}>{p.name}</button>)}</div>
        </div>}
        {filtering && <div className="aiws-photo-fields">
          {(['place', 'camera', 'added_by', 'captured_date', 'rating.mine', 'rating.avg'] as const).map((key) => {
            const heading = label(({ place: 'place', camera: 'sameCamera', added_by: 'added_by', captured_date: 'date', 'rating.mine': 'personal', 'rating.avg': 'avg' })[key])
            const choices = new Map<string, string>()
            if (key === 'rating.mine' || key === 'rating.avg') for (const score of [0, 1, 2, 3, 4]) choices.set(String(score), '> ' + score)
            else for (const m of Object.values(members)) {
              if (m.kind !== 'file') continue
              const value = key === 'camera' ? m.camera?.model || m.camera?.make : m[key]
              if (value) choices.set(value, key === 'place' ? m.place_title ?? value : key === 'added_by' ? displayName(value) : value)
            }
            return <label key={key}>{heading}
              <select data-testid={'aiws-photo-filter-' + key} value={filters[key] ?? ''} onChange={e => setFilters({ ...filters, [key]: e.target.value })}>
                <option value="">{t('aiworkspace.map.allDays')}</option>
                {[...choices].map(([id, title]) => <option key={id} value={id}>{title}</option>)}
              </select>
            </label>
          })}
          <button type="button" className="aiws-link" onClick={() => setFilters({})}>{t('aiworkspace.map.clearFilters')}</button>
        </div>}
        {adjusting && <div className="aiws-photo-fields">
          {controls(['list','grid','photos'],view,(layout)=>setView({layout:layout as Preset['layout']}))}
          {controls(['name','captured','added','rating'],settings.sort ?? (view==='photos'?'captured':'name'),(sort)=>setView({sort:sort as Preset['sort']}))}
          <label><input type="checkbox" checked={!!settings.desc} onChange={() => setView({desc:!settings.desc})}/>{label('desc')}</label>
          {controls(['day','place','added_by','none'],settings.group ?? (view==='photos'?'day':'none'),(group)=>setView({group:group as Preset['group']}))}
          {controls(['s','m','l'],settings.size ?? 'm',(size)=>setView({size:size as Preset['size']}))}
        </div>}
        {listed.error && <div className="aiws-error">{listed.error}</div>}
        {variant === 'edit' && readOnlyText && <div className="aiws-muted aiws-dir-note" data-testid="aiws-directory-readonly">{readOnlyText}</div>}
        {mountPath && variant !== 'static' && (
          <div className="aiws-muted aiws-dir-note aiws-dir-mount" data-testid="aiws-directory-mount-note">
            <FolderSync size={14} aria-hidden="true" />
            <span>{listed.error && !listing ? t('aiworkspace.directory.mount.unavailable') : listing?.truncated ? t('aiworkspace.directory.mount.truncated', { path: mountPath }) : t('aiworkspace.directory.mount.at', { path: mountPath })}</span>
            {ownerHere && <button type="button" className="aiws-dir-link" data-testid="aiws-directory-mount-open-inline" onClick={openMountInFiles}>{t('aiworkspace.directory.mount.open')}</button>}
          </div>
        )}
        {error && <div className="aiws-error" role="alert" data-testid="aiws-directory-error">{error} <button type="button" className="aiws-dir-icon" aria-label={t('aiworkspace.common.close')} onClick={() => setError(null)}><X size={14} aria-hidden="true" /></button></div>}
        {!placeFilter && variant !== 'static' && <UploadList rootId={rootId} />}
        <div className={`aiws-dir-body${previewing ? ' has-preview' : ''}`}>
          {body}
          {previewing && preview && <PreviewPane immersive={view === 'photos' || wall} key={`${placeKey}:${preview.key}:${preview.nonce}`} files={files} start={preview.key} allowExport={canExport} reader={reader}
            error={error} raters={listing?.raters ?? 0} displayName={displayName} actions={(file) => {
              const e = files.find((x) => x.key === file.key)!
              const pinned = chosen.has(file.member.object_id)
              return <>
                {wallEnabled && <span>{label(pinned?'pinned':'unpinned')}</span>}
                {wallEnabled && canCurate && <button onClick={() => pinned?remove(e.member.object_id):pin(e)}>{label(pinned?'unpin':'pin')}</button>}
                <details><summary>⋯</summary>
                  {canExport && <button onClick={() => void download([e])}>{t('aiworkspace.directory.download')}</button>}
                  {canWrite && own(e) && <button onClick={() => setLinks({entries:[e],time:false})}>{label('location')}</button>}
                  {wall && <button onClick={() => {
                    const source = standalone ?? cellId!
                    setPreview(null)
                    store.userState.set('block:'+source+'/view',{mode:'all',preset:preset.id})
                    linkRequests.set(source,e.key)
                    ui.openEntity(source)
                    requestRecordFocus(store, source,e.key)
                  }}>{label('source')}</button>}
                </details>
              </>
            }} onRate={rate && ((key, value) => { const file = files.find((item) => item.key === key); if (file) void rate(file, value) })} onShown={setShownKey} onClose={() => { setPreview(null); setShownKey(null) }} />}
        </div>
        {dropping && <div className="aiws-dir-dropping" aria-hidden="true">{t('aiworkspace.directory.dropHere')}</div>}
        {selecting ? (
          <div className="aiws-dir-bar" role="toolbar" aria-label={t('aiworkspace.directory.selected', { count: selected.size })} data-testid="aiws-directory-selection">
            <button type="button" className="aiws-dir-icon" data-testid="aiws-directory-bulk-cancel" aria-label={t('aiworkspace.common.cancel')} title={t('aiworkspace.common.cancel')} onClick={() => { setSelecting(false); setSelected(new Set()) }}><X size={18} aria-hidden="true" /></button>
            <span className="aiws-dir-bar-count">{t('aiworkspace.directory.selected', { count: selected.size })}</span>
            <button type="button" data-testid="aiws-directory-bulk-all" onClick={() => setSelected(selected.size === entries.length ? new Set() : new Set(entries.map((e) => e.id)))}>{t(selected.size === entries.length ? 'aiworkspace.directory.selectNone' : 'aiworkspace.directory.selectAll')}</button>
            <span className="aiws-grow" />
            {canWrite && chosenEntries.length>0 && allOwn(chosenEntries) && chosenEntries.every((e) => e.kind === 'file') && [false,true].map((time) =>
              <button key={String(time)} onClick={() => setLinks({entries:chosenEntries as Photo[],time})}>{label(time?'time':'location')}</button>)}
            {mayEdit && !mounted && <button type="button" data-testid="aiws-directory-bulk-move" aria-label={t('aiworkspace.directory.move.short')} title={t('aiworkspace.directory.move.short')} disabled={!canWrite || selected.size === 0 || !allOwn(chosenEntries)} onClick={() => setDialog({ kind: 'move', entries: chosenEntries })}><FolderInput size={18} aria-hidden="true" /><span>{t('aiworkspace.directory.move.short')}</span></button>}
            {canFilm && chosenEntries.some(isFootage) && <button type="button" data-testid="aiws-directory-bulk-video" title={t('aiworkspace.video.makeOne')} aria-label={t('aiworkspace.video.makeOne')} onClick={() => makeVideo(chosenEntries)}><Clapperboard size={18} aria-hidden="true" /><span>{t('aiworkspace.video.makeOne')}</span></button>}
            {!outsider && <button type="button" data-testid="aiws-directory-bulk-save-zone" disabled={selected.size === 0 || !canExport || chosenEntries.some((e) => e.kind !== 'file')}
              aria-label={t('aiworkspace.directory.saveToZone')} title={!canExport ? t('aiworkspace.directory.needsExport') : chosenEntries.some((e) => e.kind !== 'file') ? t('aiworkspace.directory.saveToZone.filesOnly') : t('aiworkspace.directory.saveToZone')}
              onClick={() => { void saveToZone(chosenEntries) }}><FolderDown size={18} aria-hidden="true" /><span>{t('aiworkspace.directory.saveToZone')}</span></button>}
            <button type="button" data-testid="aiws-directory-bulk-download" disabled={selected.size === 0 || !canExport || chosenEntries.some((e) => e.kind !== 'file')}
              aria-label={t('aiworkspace.directory.download')} title={!canExport ? t('aiworkspace.directory.needsExport') : chosenEntries.some((e) => e.kind !== 'file') ? t('aiworkspace.directory.filesOnly') : t('aiworkspace.directory.download')}
              onClick={() => { void download(chosenEntries) }}><Download size={18} aria-hidden="true" /><span>{t('aiworkspace.directory.download')}</span></button>
            {mayEdit && <button type="button" className="is-danger" data-testid="aiws-directory-bulk-remove" aria-label={t('aiworkspace.directory.remove')} title={t('aiworkspace.directory.remove')} disabled={!canWrite || selected.size === 0 || !allOwn(chosenEntries)} onClick={() => setDialog({ kind: 'remove', entries: chosenEntries })}><Trash2 size={18} aria-hidden="true" /><span>{t('aiworkspace.directory.remove')}</span></button>}
          </div>
        ) : data && entries.length > 0 && (
          <div className="aiws-dir-foot" data-testid="aiws-directory-count">
            <span>{t('aiworkspace.directory.items', { count: entries.length })}{totalBytes > 0 ? ` · ${formatBytes(totalBytes)}` : ''}</span>
            {people.length > 1 && <span className="aiws-dir-people" data-testid="aiws-directory-contributors" data-count={people.length}>{t('aiworkspace.directory.contributors', { count: people.length })}</span>}
            {size !== 'embedded' && variant === 'edit' && phone && mayEdit && <button type="button" className="aiws-dir-add" data-testid="aiws-directory-foot-add" disabled={!canWrite} onClick={(event) => setMenu({ kind: 'add', anchor: anchorOf(event.currentTarget) })}><Plus size={18} aria-hidden="true" />{t('aiworkspace.directory.add')}</button>}
          </div>
        )}
        </>}
        {links && <PhotoLinks {...links} all={photos.filter(own)} places={listing?.places ?? []} items={listing?.items ?? []} tables={tables} id={place.entityId} close={()=>setLinks(null)}/>}
        {canvas && <DirDialog label={label('canvas')} testId="aiws-photo-canvas" onClose={()=>setCanvas(null)} actions={null}>
          {store.outline.all().filter((e) => e.kind === 'surface' && !e.deleted && e.capabilities.includes('structure')).map((e) =>
            <button key={e.entity_id} onClick={() => void run(async () => {
              await insertPhotos(store,e.entity_id,[{kind:'file',name:canvas.name,object_id:canvas.member.object_id,size:canvas.member.size ?? 0,media_type:canvas.member.media_type ?? ''}])
              setCanvas(null)
              ui.openEntity(e.entity_id)
            })}>{entityLabel(e)}</button>)}
        </DirDialog>}
        {mayEdit && media && <input ref={cameraInput} type="file" accept="image/*" capture="environment" hidden onChange={(event) => {
          const photo = event.target.files?.[0]
          event.target.value = ''
          if (photo) void addFiles([photo],true)
        }}/>}
        {mayEdit && <input ref={localInput} type="file" multiple accept={media || mobile ? 'image/*,video/*':undefined} hidden data-testid="aiws-directory-local-input" onChange={(event) => {
          const chosen = [...(event.target.files ?? [])]
          event.target.value = ''
          if (chosen.length) void addFiles(chosen)
        }} />}

        {menu?.kind === 'add' && <DirMenu anchor={menu.anchor} label={t('aiworkspace.directory.add.title')} items={addItems} onClose={() => setMenu(null)} testId="aiws-directory-add-menu" />}
        {menu?.kind === 'more' && <DirMenu anchor={menu.anchor} label={t('aiworkspace.directory.more')} items={moreItems} onClose={() => setMenu(null)} testId="aiws-directory-more-menu" />}
        {menu?.kind === 'row' && <DirMenu anchor={menu.anchor} label={menu.entry.name} items={rowItems(menu.entry).filter(item => !mobile || !['select','preview','pin'].includes(item.id))} onClose={() => setMenu(null)} testId="aiws-directory-row-actions" />}

        {dialog?.kind === 'rename' && <NameDialog title={t('aiworkspace.directory.renameTitle', { name: dialog.entry.name })} initial={dialog.entry.name} confirm={t('aiworkspace.common.save')}
          check={(name) => nameError(members, place.prefix, name, dialog.entry.name)} onSubmit={async (name) => { if (mounted) { await renameMounted(store, place, dialog.entry, name, members); reloadListing() } else await renameEntry(store, place, dialog.entry, name) }} onClose={() => setDialog(null)} />}
        {dialog?.kind === 'mkdir' && <NameDialog title={t('aiworkspace.directory.newFolderTitle')} initial={freeName(t('aiworkspace.directory.newFolderName'))}
          confirm={t('aiworkspace.directory.create')} check={(name) => nameError(members, place.prefix, name)} onSubmit={async (name) => { if (mounted) { await mkdirMounted(store, place, name, members); reloadListing() } else await createSubdirectory(store, place, name) }} onClose={() => setDialog(null)} testId="aiws-directory-mkdir" />}
        {dialog?.kind === 'existing' && <ExistingDialog exclude={new Set([rootId, ...crumbs.flatMap((c) => (c.kind === 'dir' ? [c.entityId] : []))])} check={(name) => nameError(members, place.prefix, name)}
          onAdd={(id, name) => addExistingDirectory(store, place, id, name)} onClose={() => setDialog(null)} />}
        {dialog?.kind === 'remove' && <ConfirmDialog title={dialog.entries.length === 1 ? t('aiworkspace.directory.removeTitle', { name: dialog.entries[0].name }) : t('aiworkspace.directory.removeTitleMany', { count: dialog.entries.length })}
          body={mounted ? `${removeBody(dialog.entries)} ${t('aiworkspace.directory.mount.removeBody')}` : removeBody(dialog.entries)} confirm={t('aiworkspace.directory.remove')}
          onConfirm={async () => { if (mounted) { await removeMounted(store, place, dialog.entries); reloadListing() } else await removeEntries(store, place, dialog.entries); setSelecting(false); setSelected(new Set()); if (preview && dialog.entries.some((e) => e.kind === 'file' && e.key === preview.key)) setPreview(null) }} onClose={() => setDialog(null)} />}
        {dialog?.kind === 'move' && <MoveDialog rootId={rootId} rootName={rootName} crumbs={crumbs} from={place} moving={dialog.entries} onPick={(to) => doMove(dialog.entries, to)} onClose={() => setDialog(null)} />}
        {dialog?.kind === 'conflict' && <ConflictDialog names={dialog.names} onDone={dialog.done} />}
        {dialog?.kind === 'unmount' && <ConfirmDialog title={t('aiworkspace.directory.mount.unmountTitle', { name: here })} body={t('aiworkspace.directory.mount.unmountBody', { path: mountPath ?? '' })}
          confirm={t('aiworkspace.directory.mount.unmount')} onConfirm={unmount} onClose={() => setDialog(null)} />}
        {dialog?.kind === 'linkless' && <DirDialog label={t('aiworkspace.directory.copyLink')} testId="aiws-directory-linkless" onClose={() => setDialog(null)} actions={<button type="button" className="is-primary" onClick={() => setDialog(null)}>{t('aiworkspace.common.ok')}</button>}>
          <p className="aiws-muted">{t('aiworkspace.directory.noLink')}</p>
        </DirDialog>}
      </section>
    </LockScope>
  )
}
