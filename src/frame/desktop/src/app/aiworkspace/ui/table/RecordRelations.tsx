import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ComponentProps, type ReactNode } from 'react'
import { FilePlus2, ListPlus, LockKeyhole, Paperclip, Unlink } from 'lucide-react'
import { useMobileBackHandler } from '../../../../desktop/windows/MobileNavContext'
import type { Json, QueryRow } from '../../api/types'
import { randomId } from '../../api/ids'
import { describeError } from '../../api/session'
import { useEntity, useLoad, useSessionStatus, useStore, useWriteAccess } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useDirectoryListing } from '../directory/listing'
import { keepBothName, type DirectoryContent } from '../directory/model'
import { PreviewPane, type PreviewFile } from '../directory/parts'
import { recordTarget } from '../notes/model'
import { useOverlayMounted } from '../shell/popover'
import { addTask, online, relationsOf } from './relations'
import { OrderSource } from './OrderSource'
import { usePop, TableMenu, TablePop, type MenuItem } from './TablePop'
import './relations.css'

type Props = { config?: Record<string, Json>; sourceId: string; writable: boolean; children: ReactNode }
type FileLink = PreviewFile & { directory: string; restricted: boolean; editable: boolean }
type Access = { id: string; restricted: boolean }
type Context = Pick<Props, 'sourceId' | 'writable'> & {
  files: Map<string, FileLink[]>
  upload: Access[]
  tasks?: ReturnType<typeof relationsOf>['tasks']
  orders?: ReturnType<typeof relationsOf>['orders']
  refresh: () => void
  revision: number
}
const Relations = createContext<Context | null>(null)
const noop = () => {}

export function RecordRelations({ children, ...props }: Props) {
  const bindings = useMemo(() => relationsOf(props.config), [props.config])
  return bindings.tasks || bindings.shared || bindings.restricted || bindings.orders
    ? <BoundRelations {...props} bindings={bindings}>{children}</BoundRelations> : children
}

function useAttachments(id: string | undefined, restricted: boolean, revision: number) {
  const store = useStore()
  const session = online(store.session)
  const access = useMemo(() => ({ id, session, restricted, revision }), [id, session, restricted, revision])
  const check = useCallback(async () => {
    if (!access.id || !access.session) return null
    const dir = await access.session.read<DirectoryContent>(access.id)
    if (dir.type_id !== 'buckyos.dir' || dir.content.payload.mount || !!dir.content.payload.meta?.private !== access.restricted) return null
    return { dir, access }
  }, [access])
  const { data: verified, error } = useLoad(check)
  const dir = !error && verified?.access === access ? verified.dir : undefined
  const listing = useDirectoryListing(store, dir?.entity_id ?? '', {}, noop)
  const data = dir && !listing.error && listing.data?.entity_id === dir.entity_id ? listing.data : null
  const append = useWriteAccess(dir, 'append').editable
  const update = useWriteAccess(dir).editable
  const reload = listing.reload
  return useMemo(() => ({ data, reload, append: append || update, update, restricted }), [data, reload, append, update, restricted])
}

function BoundRelations({ bindings, children, sourceId, writable }: Props & { bindings: ReturnType<typeof relationsOf> }) {
  const store = useStore()
  const [revision, setRevision] = useState(0)
  useEffect(() => store.session.subscribeAcl(() => setRevision(n => n + 1)), [store])
  const status = useSessionStatus()
  const secure = status.kind === 'live' && store.session.info().order_version === 1
  const tasks = useEntity(bindings.tasks?.id ?? '')
  const canAdd = useWriteAccess(tasks, 'append').editable
  const shared = useAttachments(bindings.shared, false, revision)
  const restricted = useAttachments(secure ? bindings.restricted : undefined, true, revision)
  const files = useMemo(() => {
    const grouped = new Map<string, FileLink[]>()
    for (const dir of [shared, restricted]) {
      if (!dir.data) continue
      const directory = dir.data.entity_id
      for (const [name, member] of Object.entries(dir.data.members)) {
        if (member.kind !== 'file' || member.link?.item?.entity_id !== sourceId) continue
        const record = member.link.item.selector.record_id
        const list = grouped.get(record) ?? []
        const editable = dir.update || (dir.append && !!member.added_by && member.added_by === store.session.principal)
        list.push({ key: directory + '/' + name, directory, name, member, restricted: dir.restricted, editable })
        grouped.set(record, list)
      }
    }
    return grouped
  }, [sourceId, shared, restricted, store])
  const upload = [restricted, shared].flatMap(dir => dir.data && dir.append ? [{ id: dir.data.entity_id, restricted: dir.restricted }] : [])
  const refresh = () => { shared.reload(); restricted.reload() }
  return <Relations.Provider value={{ sourceId, writable, files, upload, orders: secure ? bindings.orders : undefined,
    tasks: canAdd && writable ? bindings.tasks : undefined, refresh, revision }}>{children}</Relations.Provider>
}

function TaskForm({ context, recordId, close }: { context: Context; recordId: string; close: () => void }) {
  const { t } = useAiwsText()
  const store = useStore()
  const [title, setTitle] = useState('')
  const [pending, setPending] = useState(false)
  const [error, setError] = useState('')
  const save = async () => {
    if (pending || !title.trim() || !context.tasks) return
    setPending(true)
    try {
      const target = recordTarget(context.sourceId, recordId)
      const row = await store.session.read<QueryRow>(context.sourceId, target.selector)
      const operation = await addTask(store.session, context.sourceId, recordId, context.tasks, title.trim())
      const editId = 'todo:' + randomId()
      const result = await store.submit({ editId, label: t('aiworkspace.table.relations.addTask'), operations: [operation],
        preconditions: [{ target, expect: { rev: row.content.rev } }] })
      if (result.status !== 'accepted' && result.status !== 'saved_locally') {
        setError(store.edits.get(editId)?.detail ?? t('aiworkspace.datactl.conflict'))
        return
      }
      close()
    } catch (e) { setError(describeError(e)) }
    finally { setPending(false) }
  }
  return <form onSubmit={e => { e.preventDefault(); void save() }}>
    <input className="aiws-field-input" autoFocus value={title} onChange={e => setTitle(e.target.value)}
      data-testid="aiws-linked-todo-title" placeholder={t('aiworkspace.todo.addPlaceholder')} />
    {error && <p className="aiws-error" role="alert">{error}</p>}
    <div className="aiws-table-pop-actions"><button disabled={pending || !title.trim()} type="submit">{t('aiworkspace.table.relations.addTask')}</button></div>
  </form>
}

function FileList({ context, files }: { context: Context; files: FileLink[] }) {
  const { t } = useAiwsText()
  const store = useStore()
  const [start, setStart] = useState<string>()
  const close = () => setStart(undefined)
  const active = !!start && files.some(file => file.key === start)
  useMobileBackHandler(active ? close : null)
  useOverlayMounted(active)
  const unlink = async (file: FileLink) => {
    const session = online(store.session)
    if (!session || !file.editable || !window.confirm(t('aiworkspace.table.relations.keep'))) return
    const link = { ...file.member.link }
    delete link.item
    const name = t('aiworkspace.table.relations.unlink')
    try {
      const result = await store.undo.hold(session.commit([{ op: 'dir.link', entity_id: file.directory, name: file.name,
        link: Object.keys(link).length ? link : null, expect: { rev: file.member.rev ?? 0 } }], { message: name }))
      if (result.status === 'accepted') store.undo.pushCommit(result.commit_id, name)
      else store.notify('error', t('aiworkspace.datactl.conflict'))
    } catch { store.notify('error', t('aiworkspace.directory.saveFailed')) }
    finally { context.refresh() }
  }
  return <div className="aiws-relation-files">
    {files.map(file => <div key={file.key}>
      <button type="button" className="aiws-link" onClick={() => setStart(file.key)}>
        {file.restricted ? <LockKeyhole size={14} aria-label={t('aiworkspace.table.relations.private')} /> : <Paperclip size={14} />}
        {file.name}
      </button>
      {context.writable && file.editable && <button type="button" className="aiws-table-btn" aria-label={t('aiworkspace.table.relations.unlink')}
        onClick={() => void unlink(file)}><Unlink size={15} /></button>}
    </div>)}
    {active && <PreviewPane key={JSON.stringify(files.map(file => [file.key, file.member.object_id]))} immersive files={files}
      start={start} reader={{ workspaceId: store.session.workspaceId, read: id => online(store.session)!.fetchAsset(id), grant: async () => [] }}
      allowExport={false} onRate={null} onShown={noop} onClose={close} actions={() => null} error={null} raters={0} displayName={id => id ?? ''} />}
  </div>
}

export type RelationAction = 'files' | 'add-task'
type RelationMenu = ComponentProps<typeof TableMenu> & { action?: RelationAction; open: (action: RelationAction) => void }

export function CardRelations({ recordId, menu }: { recordId: string; menu?: RelationMenu }) {
  const context = useContext(Relations)
  const { t } = useAiwsText()
  const pops = usePop<RelationAction>()
  const files = context?.files.get(recordId)
  const label = t('aiworkspace.table.relations.files', { count: files?.length ?? 0 })
  const task = t('aiworkspace.table.relations.addTask')
  const pop = menu?.action ? { kind: menu.action, anchor: menu.anchor } : pops.pop
  const close = menu?.onClose ?? pops.close
  const unavailable = !!pop && !(pop.kind === 'files' ? files : context?.tasks)
  useEffect(() => { if (unavailable) close() }, [unavailable, close])
  const panel = pop && context && !unavailable && (
    <TablePop anchor={pop.anchor} onClose={close} label={pop.kind === 'files' ? label : task}>
      {pop.kind === 'add-task' ? <TaskForm context={context} recordId={recordId} close={close} />
        : files && <FileList context={context} files={files} />}
    </TablePop>
  )
  if (menu) {
    if (menu.action) return panel
    const actions: MenuItem[] = []
    if (files) actions.push({ id: 'files', icon: <Paperclip size={14} />, label, run: () => menu.open('files') })
    if (context?.tasks) actions.push({ id: 'add-task', icon: <ListPlus size={16} />, label: task, run: () => menu.open('add-task') })
    return <TableMenu {...menu} items={[...actions, ...menu.items]} />
  }
  if (!context || (!files && !context.tasks)) return null
  return <div className="aiws-card-relations" onClick={e => e.stopPropagation()} onPointerDown={e => e.stopPropagation()} onKeyDown={e => e.stopPropagation()}>
    {files && <button type="button" className="aiws-link" onClick={e => pops.open('files', e.currentTarget)}><Paperclip size={14} /> {label}</button>}
    {context.tasks && <button type="button" className="aiws-link" onClick={e => pops.open('add-task', e.currentTarget)}><ListPlus size={16} /> {task}</button>}
    {panel}
  </div>
}

function Attach({ context, recordId }: { context: Context; recordId: string }) {
  const store = useStore()
  const { t } = useAiwsText()
  const [busy, setBusy] = useState(false)
  const attach = async (target: Access, files: File[]) => {
    const session = online(store.session)
    if (!session || busy || !files.length || (!target.restricted && !window.confirm(t('aiworkspace.table.relations.confirmShare')))) return
    setBusy(true)
    try {
      const link = { item: recordTarget(context.sourceId, recordId) }
      for (const file of files) {
        const done = await session.uploadIntoDirectory(target.id, file.name, file, { link })
        if (!done.already) continue
        const { content } = await session.read<DirectoryContent>(target.id)
        const { members, links } = content.payload
        const original = members[done.name]
        if (original?.kind !== 'file' || original.object_id !== done.object_id) throw new Error()
        const hasLink = Object.entries(members).some(([name, member]) => member.kind === 'file' && member.object_id === original.object_id &&
          links?.[name]?.item?.entity_id === context.sourceId && links[name].item?.selector.record_id === recordId)
        if (hasLink) continue
        const alias = !!links?.[done.name]?.item
        const name = alias ? keepBothName(done.name, key => key in members) : done.name
        const key = { entity_id: target.id, name, expect: { rev: content.key_revs['m:' + name] ?? 0 } }
        const result = await session.commit([
          ...(alias ? [{ op: 'dir.set_member', ...key, member: { kind: 'file', object_id: original.object_id } }] : []),
          { op: 'dir.link', ...key, link: { ...links?.[name], ...link } },
        ])
        if (result.status !== 'accepted') throw new Error()
      }
    } catch { store.notify('error', t('aiworkspace.directory.saveFailed')) }
    finally { context.refresh(); setBusy(false) }
  }
  return <div className="aiws-record-attach">
    {context.upload.map(dir => <label key={dir.id} className="aiws-link">
      {dir.restricted ? <LockKeyhole size={14} /> : <FilePlus2 size={14} />}
      {t(dir.restricted ? 'aiworkspace.table.relations.addPrivate' : 'aiworkspace.table.relations.share')}
      <input type="file" disabled={busy} multiple data-testid={dir.restricted ? 'aiws-private-file' : 'aiws-share-file'}
        onChange={event => { void attach(dir, Array.from(event.target.files ?? [])); event.target.value = '' }} />
    </label>)}
  </div>
}

export function PanelRelations({ row }: { row: QueryRow }) {
  const context = useContext(Relations)
  if (!context) return null
  const files = context.files.get(row.record_id)
  return <div key={row.record_id} className="aiws-panel-relations">
    {files && <FileList context={context} files={files} />}
    {context.writable && context.upload.length > 0 && <Attach context={context} recordId={row.record_id} />}
    {context.orders && <OrderSource key={JSON.stringify([context.sourceId, context.orders, context.revision])} link={context.orders} writable={context.writable} source={context.sourceId} row={row} />}
  </div>
}
