import { useCallback, useContext, useState } from 'react'
import { ndn } from 'buckyos'
import { PLACE_SCHEMA_ID } from '@controls/map'
import { resolveForm, type FormDef } from '@controls/tabledefs'
import type { Operation, QueryRow, StagedAsset, TableSourceContent } from '../../api/types'
import { useEntity, useLoad, useStore, useVersion, useWriteAccess } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useConversationBackend } from '../../../../components/conversation/backend'
import { ShellContext } from '../shell/shellContext'
import { panelAgent, panelSession, sendToPanelSession } from '../jarvis/session'
import { canChatWithAgent, openJarvis } from '../jarvis/open'
import { readDirectory } from '../directory/ops'
import { UNSET } from '../values'
import { writeOperation } from './model'
import { outcomeReason } from './TableTree'
import { FootprintMedia } from './FootprintMedia'
import { PlaceStyle } from './PlaceStyle'

type Spec = NonNullable<FormDef['stamp']>
type Target = { table: string; record: string }

/** Place detail on a map and in a table use the same default form and the same owner-managed directory. */
export function PlaceStamp({ table, record, onDone }: Target & { onDone?: () => void }) {
  const store = useStore()
  const source = useEntity(table)
  const allowed = source?.schema_id === PLACE_SCHEMA_ID && !source.deleted && source.capabilities.includes('read')
  const load = useCallback(async () => allowed ? store.readBatched<TableSourceContent>(table) : null, [store, table, allowed])
  const { data, error } = useLoad(load, useVersion('e:' + table))
  if (!allowed || error || data?.entity_id !== table) return null
  const spec = resolveForm(data.content.payload.config)?.stamp
  const field = data.content.fields.find(f => f.field_id === 'ext' && f.type === 'json')
  const library = spec && typeof spec.directory?.entity_id === 'string' && data.content.fields.some(f => f.field_id === spec.field && f.type === 'text') ? spec : undefined
  return <>
    {field && <PlaceStyle key={JSON.stringify([table, record])} table={table} record={record} field={field}
      config={data.content.payload.config} stamp={library} onDone={onDone} />}
    {library && <Library key={JSON.stringify([table, record, library])} table={table} record={record} spec={library} />}
  </>
}

type Request = { agent: string; sessionId: string; tag: string }

/** Only an image attached by the expected Agent in a reply marked for this particular request can be previewed. */
function Reply({ request, preview }: { request: Request; preview: (objectId: string) => void }) {
  const store = useStore()
  const backend = useConversationBackend()
  const { t } = useAiwsText()
  if (!backend) return null
  return <backend.SessionSource sessionId={request.sessionId}>{state => {
    const replies = state.status === 'ready' ? state.source.reader.timeline ?? [] : []
    const message = replies.findLast(m => m.from === request.agent && m.content.content?.includes(request.tag))
    const images = message?.content.refs?.flatMap(ref => ref.target.type === 'data_obj' && ndn.isFileRef(ref.target.obj_id) ? [ref.target.obj_id] : []) ?? []
    return <>
      {images.length ? images.map((id,i) => <button type="button" key={id} onClick={() => preview(id)}>{t('aiworkspace.foot.preview')} {i+1}</button>) :
        <span role="status">{t(message ? 'aiworkspace.foot.generationFailed' : 'aiworkspace.foot.waiting')}</span>}
      <button type="button" onClick={() => openJarvis(store)}>{t('aiworkspace.jarvis.action')}</button>
    </>
  }}</backend.SessionSource>
}

function Library({ table, record, spec }: Target & { spec: Spec }) {
  const store = useStore()
  const shell = useContext(ShellContext)
  const { t } = useAiwsText()
  const id = spec.directory.entity_id
  const library = useEntity(id)
  const source = useEntity(table)
  const allowed = library?.type_id === 'buckyos.dir' && !library.deleted && library.capabilities.includes('read')
  const creator = library?.created_by
  const update = useWriteAccess(source)
  const append = useWriteAccess(library, 'append')
  const owner = allowed && store.session.info().owner && update.editable && append.editable
  const load = useCallback(async () => {
    if (!allowed) return null
    const [directory, place, row] = await Promise.all([
      readDirectory(store, id), store.readBatched<TableSourceContent>(table),
      store.session.read<QueryRow>(table, { kind: 'table_record', record_id: record }),
    ])
    const dir = directory.content.payload
    if (dir.mount || !dir.meta?.footprint_stamps) return null
    const field = place.content.fields.find(f => f.field_id === spec.field && f.type === 'text')
    if (!field) return null
    const stamps = Object.entries(dir.members).flatMap(([name, m]) =>
      m.kind === 'file' && m.media_type?.startsWith('image/') && (!m.added_by || m.added_by === creator)
        ? [{ name, id: m.object_id }] : [])
    return { stamps, row: row.content, field }
  }, [allowed, id, table, record, spec.field, store, creator])
  const current = useLoad(load, useVersion('e:' + table) + '/' + useVersion('e:' + id))
  const [features, setFeatures] = useState('')
  const [prompt, setPrompt] = useState<string>()
  const [request, setRequest] = useState<Request>()
  const [pending, setPending] = useState(false)
  const [error, setError] = useState('')
  const [candidate, setCandidate] = useState<StagedAsset>()
  const [objectId, setObjectId] = useState('')
  if (!allowed || current.error || !current.data) return null
  const { row, field, stamps } = current.data
  const value = row.values[field.field_id]
  const selected = stamps.find(s => s.id === value)
  const template = typeof spec.prompt === 'string' ? spec.prompt : ''
  const suggested = template.replace(/\{\{(title|category|features)\}\}/g, (_, key: string) =>
    key === 'features' ? features : String(row.values[key] ?? ''))
  const message = (prompt ?? suggested).trim()
  const work = async (run: () => Promise<void>) => {
    if (!owner || pending) return
    setPending(true)
    setError('')
    try { await run() } catch (e) { setError(String(e)) } finally { setPending(false) }
  }
  const generate = () => work(async () => {
    if (!message || !shell || !canChatWithAgent(shell.identity)) return
    const agent = await panelAgent()
    if (!agent) throw Error(t('aiworkspace.jarvis.none'))
    const tag = crypto.randomUUID()
    const sessionId = await panelSession(agent)
    await sendToPanelSession(agent, t('aiworkspace.foot.request', { tag, prompt: JSON.stringify(message) }))
    setRequest({ agent: agent.did, sessionId, tag })
    setCandidate(undefined)
  })
  const preview = (input: string | File) => work(async () => {
    if (typeof input === 'string' && !ndn.isFileRef(input)) throw Error(t('aiworkspace.foot.unavailable'))
    const asset = typeof input === 'string' ? await store.session.importObject(input) : await store.session.uploadAsset(input, input.name)
    if (!asset.media_type.startsWith('image/') || !ndn.isFileRef(asset.object_id)) throw Error(t('aiworkspace.foot.unavailable'))
    setCandidate(asset)
  })
  const choose = (file?: string) => work(async () => {
    const operations: Operation[] = []
    if (file && !stamps.some(s => s.id === file)) {
      if (file !== candidate?.object_id) return
      operations.push({ op: 'dir.set_member', entity_id: id, name: crypto.randomUUID() + '.' + candidate.media_type.slice(6).replace(/[^a-z0-9]+/g, ''),
        member: { kind: 'file', object_id: file }, expect: { rev: 0 } })
    }
    operations.push(writeOperation(table, field, record, file ?? UNSET, row.revs[field.field_id] ?? 0))
    const result = await store.submit({ operations, editId: 'stamp:' + table + '/' + record, label: t('aiworkspace.foot.stamp') })
    if (result.status !== 'accepted' && result.status !== 'saved_locally') throw Error(outcomeReason(result))
    setCandidate(undefined)
    current.reload()
  })
  return <div className="aiws-stamp-settings">
    {selected && <span>{t('aiworkspace.foot.stamp')} <FootprintMedia key={selected.id} id={selected.id} /></span>}
    {owner && <details data-testid="aiws-stamp">
      <summary>{t('aiworkspace.foot.generate')}</summary>
      <fieldset disabled={pending}>
        {stamps.length > 0 && <div className="aiws-foot-files">{stamps.map(s => <button type="button" key={s.name} title={s.name}
          aria-label={s.name} aria-pressed={selected?.id === s.id} onClick={() => void choose(s.id)}><FootprintMedia id={s.id} /></button>)}</div>}
        {value && <button type="button" onClick={() => void choose()}>{t('aiworkspace.foot.clear')}</button>}
        {template && shell && canChatWithAgent(shell.identity) && <>
          <label>{t('aiworkspace.foot.features')}<input value={features} onChange={e => { setFeatures(e.target.value); setPrompt(undefined) }} /></label>
          <label>{t('aiworkspace.foot.prompt')}<textarea rows={4} value={prompt ?? suggested} onChange={e => setPrompt(e.target.value)} /></label>
          <button type="button" disabled={!message} onClick={() => void generate()}>{t(request ? 'aiworkspace.foot.regenerate' : 'aiworkspace.foot.send')}</button>
          {request && <>
            <Reply request={request} preview={id => void preview(id)} />
            <label>{t('aiworkspace.foot.object')}<input value={objectId} onChange={e => setObjectId(e.target.value)} /></label>
            <button type="button" disabled={!objectId.trim()} onClick={() => void preview(objectId.trim())}>{t('aiworkspace.foot.preview')}</button>
          </>}
        </>}
        <label>{t('aiworkspace.common.upload')}<input type="file" accept="image/*" onChange={e => {
          const file = e.target.files?.[0]
          if (file) void preview(file)
          e.target.value = ''
        }} /></label>
        {candidate && <div className="aiws-foot-files">
          <span className="aiws-foot-stamp"><FootprintMedia key={candidate.object_id} stamp id={candidate.object_id} /></span>
          <button type="button" data-testid="aiws-stamp-choose" onClick={() => void choose(candidate.object_id)}>{t('aiworkspace.foot.choose')}</button>
        </div>}
      </fieldset>
      {error && <span role="alert">{error}</span>}
    </details>}
  </div>
}
