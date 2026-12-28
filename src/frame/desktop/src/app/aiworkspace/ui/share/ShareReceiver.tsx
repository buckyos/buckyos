/* What another App of the device shared with this Workspace (`config.share_targets`): a table's entry fills in one row
 * for the user to check and add, a directory's uploads the files. It writes to what the entry names or nowhere. */

import { useCallback, useContext, useEffect, useMemo, useRef, useState } from 'react'
import { X } from 'lucide-react'
import { isGoogleMapsUrl, PLACE_SCHEMA, type ShareItem, type ShareRequest, type ShareStatus } from 'buckyos/content'
import { PLACE_SCHEMA_ID } from '@controls/map'
import { useI18n } from '../../../../i18n/provider'
import { standaloneFrame } from '../../../standalone/frame'
import { shareErrorText } from '../../../standalone/share'
import { randomId } from '../../api/ids'
import { describeError } from '../../api/session'
import type { EntityEnvelope, Json, QueryRow, ShareTarget, TableSourceContent } from '../../api/types'
import { useEntity, useLoad, useReadOnlyReason, useStore, useWorkspaceUi, useWriteAccess } from '../../state/hooks'
import { useWorkspaceSettings } from '../../state/settings'
import { useAiwsText } from '../../useAiwsText'
import { accepted } from '../canvas/surfaceManage'
import { requestRecordFocus } from '../controls/data/focus'
import { formatBytes } from '../directory/format'
import { nameError } from '../directory/ops'
import { UploadList } from '../directory/parts'
import { uploadQueue, type UploadJob } from '../directory/uploads'
import { Modal } from '../shell/dialogs'
import { useShell } from '../shell/shellContext'
import { entityLabel } from '../sources/dataOps'
import { insertRecordOp, missingRecordFields } from '../table/insert'
import { recordTitle } from '../table/model'
import { canReadMapPoint, notifyPlaceAdded, resolvePlacePoint, useExistingLink } from '../table/placePaste'
import { PointDraft } from '../table/PointField'
import { pointDraftProblem } from '../table/pointRules'
import { DraftRecordForm, useDraftRecord, type DraftFieldDef } from '../table/RecordForm'
import { outcomeReason } from '../table/TableTree'
import { WorkspaceShareContext } from './shareContext'
import { fieldOfPart, sharedValues, shareTargetsOf, takesContent } from './targets'
import './share.css'

export function ShareReceiver() {
  const share = useContext(WorkspaceShareContext)
  return share ? <Received key={share.requestId} share={share} /> : null
}

type Settle = (status: ShareStatus) => void

function Received({ share }: { share: ShareRequest }) {
  const { t } = useAiwsText()
  const settings = useWorkspaceSettings()
  const readOnly = useReadOnlyReason()
  const target = shareTargetsOf(settings.value).find((item) => item.id === share.handlerId)
  const entity = useEntity(target?.target.entity_id ?? '')
  const append = useWriteAccess(entity, 'append')
  const update = useWriteAccess(entity, 'update')
  const settle: Settle = (status) => standaloneFrame.settleShare(share.requestId, status)
  const cancel = () => settle('canceled')
  if (settings.loading) return null
  const name = entity ? entityLabel(entity) : ''
  const problem = !target ? t('aiworkspace.receive.removed')
    : !takesContent(entity, target.to) ? t('aiworkspace.receive.targetGone')
      : readOnly ?? (!append.editable && !update.editable ? t('aiworkspace.receive.cannotAdd', { name }) : null)
  if (!target || !entity || problem) {
    return (
      <Modal label={t('aiworkspace.receive.title')} testId="aiws-share-problem" className="aiws-share-dialog" onClose={cancel}>
        <Head title={target?.title ?? t('aiworkspace.receive.title')} onClose={cancel} />
        <div className="aiws-warning" role="alert">{problem}</div>
        <div className="aiws-dialog-actions"><span className="aiws-grow" /><button type="button" className="is-primary" onClick={cancel}>{t('aiworkspace.common.close')}</button></div>
      </Modal>
    )
  }
  return target.to === 'table' ? <ReceivedRow target={target} entity={entity} item={share.items[0]} settle={settle} /> : <ReceivedFiles target={target} entity={entity} share={share} settle={settle} />
}

function Head({ title, onClose }: { title: string; onClose: () => void }) {
  const { t } = useAiwsText()
  return (
    <div className="aiws-dialog-head"><b className="aiws-user-text">{title}</b><span className="aiws-grow" />
      <button type="button" className="aiws-tool aiws-tool-small aiws-dialog-close" aria-label={t('aiworkspace.common.close')} title={t('aiworkspace.common.close')} data-testid="aiws-share-close" onClick={onClose}><X size={16} aria-hidden="true" /></button>
    </div>
  )
}

// ---- a table: one row, checked before it is added

function ReceivedRow({ target, entity, item, settle }: { target: ShareTarget; entity: EntityEnvelope; item: ShareItem; settle: Settle }) {
  const { t } = useAiwsText()
  const store = useStore()
  const id = entity.entity_id
  const table = useLoad(useCallback(() => store.session.read<TableSourceContent>(id), [store, id]))
  const cancel = () => settle('canceled')
  const content = table.data?.content
  const problem = table.error ?? (content?.payload.data_mode && content.payload.data_mode !== 'embedded' ? t('aiworkspace.receive.cannotAdd', { name: entityLabel(entity) }) : null)
  return (
    <Modal label={target.title} testId="aiws-share-row" className="aiws-share-dialog" onClose={cancel}>
      <Head title={`${target.title} · ${entityLabel(entity)}`} onClose={cancel} />
      {problem ? <div className="aiws-error" role="alert">{problem}</div>
        : content ? <RowForm target={target} entity={entity} item={item} table={content} settle={settle} /> : <div className="aiws-muted">{t('aiworkspace.blocks.loading')}</div>}
    </Modal>
  )
}

function RowForm({ target, entity, item, table, settle }: { target: ShareTarget; entity: EntityEnvelope; item: ShareItem; table: TableSourceContent; settle: Settle }) {
  const { t } = useAiwsText()
  const store = useStore()
  const { client } = useShell()
  const ui = useWorkspaceUi()
  const id = entity.entity_id
  const place = entity.schema_id === PLACE_SCHEMA_ID
  const { fields } = table
  const titleField = fields.find((field) => field.field_id === table.payload.title_field_id)
  const [recordId] = useState(() => randomId('r'))
  const [expanded, setExpanded] = useState(false)
  const [status, setStatus] = useState<string | null>(null)
  const [pending, setPending] = useState(false)

  // a short link does not say where the place is; the row does not wait for the answer
  const link = item.kind === 'link' && item.data?.schema === PLACE_SCHEMA && isGoogleMapsUrl(item.url) ? item : null
  const ignorePoint = !!link && !canReadMapPoint(new URL(link.url))
  const lookup = link && !ignorePoint && !link.data?.value.geo && fieldOfPart(target, 'lat') && fieldOfPart(target, 'lon') ? link.url : null
  const [point, setPoint] = useState<{ lat: number; lon: number } | null | 'asking' | 'edited'>(lookup ? 'asking' : null)
  const asked = useRef<Promise<{ lat: number; lon: number } | null> | null>(null)
  useEffect(() => {
    if (!lookup) return
    asked.current ??= resolvePlacePoint(client, lookup)
    let live = true
    void asked.current.then((geo) => { if (live) setPoint(current => current === 'asking' ? geo : current) })
    return () => { live = false }
  }, [client, lookup])
  const withPoint = useCallback((geo: { lat: number; lon: number } | null): ShareItem => ({ ...item, data: { schema: PLACE_SCHEMA, value: { ...item.data?.value, geo } } }), [item])
  const given = useMemo(() => {
    const value = ignorePoint ? withPoint(null) : point && typeof point === 'object' ? withPoint(point) : item
    return sharedValues(target, value, fields)
  }, [target, item, fields, point, ignorePoint, withPoint])

  const mapped = Object.keys(target.fields ?? {})
  const missing = missingRecordFields(store.core, fields, entity.schema_id, given)
  const shown = fields.filter((field) => !field.submitter && field.field_id !== table.payload.tree?.order_field && (expanded || mapped.includes(field.field_id) || missing.includes(field.field_id)))
  const more = fields.filter((field) => !field.submitter && field.field_id !== table.payload.tree?.order_field).length > shown.length
  const asking: DraftFieldDef[] = shown.map((field) => ({ id: field.field_id, name: field.name, def: missing.includes(field.field_id) ? { ...field, required: true } : field,
    testId: `aiws-record-field-${field.field_id}`, fallback: field.default, start: given[field.field_id], base: table.base, sourceId: id }))
  const original = useDraftRecord(asking)
  const lat = asking.find((field) => field.id === fieldOfPart(target, 'lat'))
  const lon = asking.find((field) => field.id === fieldOfPart(target, 'lon'))
  const pair = lat && lon ? { lat, lon } : null

  // the same link is in the table already
  const urlField = fieldOfPart(target, 'url')
  const url = urlField && given[urlField]
  const existing = useExistingLink(id, urlField, urlField && typeof url === 'string' && original.values[urlField] === url ? url : undefined)
  const set: typeof original.set = (field, raw) => {
    if (point === 'asking' && (field === lat?.id || field === lon?.id || (field === urlField && raw !== url))) setPoint('edited')
    original.set(field, raw)
  }
  const draft = { ...original, set }

  const open = (record: string) => {
    const cell = ui.entities.find((e) => !e.deleted && e.capabilities.includes('read') &&
      (place ? e.view_type === 'table' && e.source_id === id : e.source_id === id || Object.values(e.bindings ?? {}).flat().includes(id)))
    requestRecordFocus(store, cell?.entity_id ?? 'source:' + id, record)
    ui.openEntity(cell?.entity_id ?? id)
  }

  /** The point that came after the row was added, unless someone has given it one. */
  const addPoint = async (written: Record<string, Json>) => {
    const geo = await asked.current
    if (!geo || !pair || (urlField && written[urlField] !== url)) return
    const late = Object.entries(sharedValues(target, withPoint(geo), fields)).filter(([field]) => field === pair.lat.id || field === pair.lon.id)
    if (late.length !== 2 || late.some(([field]) => field in written)) return
    const row = await store.session.read<QueryRow>(id, { kind: 'table_record', record_id: recordId })
    const values = late.filter(([field]) => row.content.values[field] === undefined || row.content.values[field] === null)
    if (values.length !== late.length || (urlField && row.content.values[urlField] !== url)) return
    await store.submit({ editId: `record:${id}:${recordId}:point`, label: target.title, operations: [{ op: 'table.set_values', source_id: id,
      field_type_revs: Object.fromEntries(values.map(([field]) => [field, fields.find((f) => f.field_id === field)!.type_rev])),
      values: values.map(([field, value]) => ({ record_id: recordId, field_id: field, value, expect: { rev: row.content.revs?.[field] ?? 0 } })) }] })
  }

  const add = async () => {
    if (pending) return
    const unseen = Object.fromEntries(Object.entries(given).filter(([field]) => !asking.some((f) => f.id === field)))
    const values = { ...unseen, ...draft.values }
    const errors = { ...draft.invalid }
    for (const field of missingRecordFields(store.core, fields, entity.schema_id, values)) errors[field] ??= t('aiworkspace.data.record.required', { name: fields.find((f) => f.field_id === field)?.name ?? field })
    const wrong = pair && pointDraftProblem(t, pair.lat, pair.lon, draft)
    if (pair && wrong) errors[pair.lat.id] = wrong
    draft.setErrors(errors)
    if (Object.keys(errors).length) { setStatus(null); return }
    setPending(true)
    try {
      const outcome = await store.submit({ editId: `record:${id}:${recordId}`, label: target.title, operations: [insertRecordOp(id, fields, recordId, values)] })
      if (!accepted(outcome)) { setStatus(outcomeReason(outcome) || t('aiworkspace.data.record.addFailed')); return }
      if (point === 'asking') void addPoint(values).catch(() => undefined)
      if (place) notifyPlaceAdded(store, open, recordId)
      else store.notify('info', t('aiworkspace.receive.added', { name: entityLabel(entity) }), { label: t('aiworkspace.receive.open'), run: () => open(recordId) })
      settle('done')
    } catch (error) {
      setStatus(describeError(error))
    } finally {
      setPending(false)
    }
  }

  return (
    <form onSubmit={(event) => { event.preventDefault(); void add() }}>
      {existing && (
        <div className="aiws-warning" role="status" data-testid="aiws-share-existing">
          {t('aiworkspace.receive.existing', { name: recordTitle(titleField, existing, t('aiworkspace.table.record.untitled')) })}{' '}
          <button type="button" className="aiws-link" data-testid="aiws-share-open-existing" onClick={() => { settle('canceled'); open(existing.record_id) }}>{t(place ? 'aiworkspace.map.openExisting' : 'aiworkspace.receive.openExisting')}</button>
        </div>
      )}
      <DraftRecordForm fields={asking} draft={draft} autoFocusFirst={false} ariaLabel={(name) => t('aiworkspace.data.record.newAria', { name })}
        parts={pair ? { replace: (field) => (field.id === pair.lat.id ? <PointDraft lat={pair.lat} lon={pair.lon} draft={draft} /> : field.id === pair.lon.id ? null : undefined) } : undefined} />
      {(lookup || ignorePoint) && pair && (point === null || point === 'asking') && !String(draft.rawFor(pair.lat)) && (
        <div className="aiws-muted" role="status" data-testid="aiws-share-point">{t(point === 'asking' ? 'aiworkspace.receive.locating' : 'aiworkspace.receive.noPoint')}</div>
      )}
      {more && <button type="button" data-testid="aiws-share-more-fields" onClick={() => setExpanded(true)}>{t('aiworkspace.table.record.expandFields')}</button>}
      {status && <div className="aiws-error" role="alert" data-testid="aiws-share-error">{status}</div>}
      <div className="aiws-dialog-actions">
        <span className="aiws-grow" />
        <button type="button" onClick={() => settle('canceled')}>{t('aiworkspace.common.cancel')}</button>
        <button type="submit" className="is-primary" data-testid="aiws-share-add" disabled={pending}>{t('aiworkspace.receive.add')}</button>
      </div>
    </form>
  )
}

// ---- a directory: the files, by its upload queue

const running = (job: UploadJob) => job.state === 'persisting' || job.state === 'waiting' || job.state === 'sending' || job.state === 'saving'

function ReceivedFiles({ target, entity, share, settle }: { target: ShareTarget; entity: EntityEnvelope; share: ShareRequest; settle: Settle }) {
  const { t } = useAiwsText()
  const { t: desktopT } = useI18n()
  const store = useStore()
  const ui = useWorkspaceUi()
  const queue = uploadQueue(store)
  const id = entity.entity_id
  const files = share.items.filter((item) => item.kind === 'file')
  const [step, setStep] = useState<'asking' | 'reading' | 'sending'>('asking')
  const [error, setError] = useState<string | null>(null)
  /** This share's uploads as last seen: a finished one leaves the queue's list after a while. */
  const jobs = useRef(new Map<string, UploadJob>())
  const closed = useRef(false)
  const finish = (status: ShareStatus) => { closed.current = true; settle(status) }
  const finished = () => ([...jobs.current.values()].some((job) => job.state === 'done') ? 'done' : 'canceled')

  const latest = useRef(() => {})
  useEffect(() => {
    latest.current = () => {
      const listed = new Map(queue.list(id).map((job) => [job.id, job]))
      for (const key of jobs.current.keys()) { const job = listed.get(key); if (job) jobs.current.set(key, job) }
      const open = [...jobs.current.values()].some((job) => running(job) || ((job.state === 'failed' || job.state === 'paused') && listed.has(job.id)))
      if (step === 'sending' && !open && !error && !closed.current) {
        if (finished() === 'done') store.notify('info', t('aiworkspace.receive.uploaded', { name: entityLabel(entity) }), { label: t('aiworkspace.receive.open'), run: () => ui.openEntity(id) })
        finish(finished())
      }
    }
    latest.current()
  })
  useEffect(() => queue.subscribe(() => latest.current()), [queue])

  const upload = async () => {
    setStep('reading')
    setError(null)
    const refused: string[] = []
    try {
      for (const item of files) {
        const file = await item.read()
        if (closed.current) return
        if (nameError({}, '', file.name)) { refused.push(file.name); continue }
        for (const job of queue.add(id, { entityId: id, prefix: '' }, [{ file, name: file.name, mode: 'new' }])) jobs.current.set(job.id, job)
      }
    } catch (failure) {
      setError(shareErrorText(desktopT, failure) ?? describeError(failure))
    }
    if (refused.length) setError(t('aiworkspace.directory.name.invalidFiles', { names: refused.join(', ') }))
    if (!closed.current) setStep('sending')
  }
  const close = () => {
    for (const job of jobs.current.values()) { if (running(job)) queue.cancel(job.id); else if (job.state === 'failed') queue.dismiss(job.id) }
    finish(finished())
  }
  return (
    <Modal label={target.title} testId="aiws-share-files" className="aiws-share-dialog" onClose={close}>
      <Head title={`${target.title} · ${entityLabel(entity)}`} onClose={close} />
      {step !== 'sending' && <ul className="aiws-share-files">{files.map((file, index) => <li key={index}><span>{file.name}</span><span className="aiws-muted">{formatBytes(file.size)}</span></li>)}</ul>}
      {step === 'reading' && <div className="aiws-muted" role="status">{t('aiworkspace.receive.reading')}</div>}
      {step === 'sending' && <UploadList rootId={id} />}
      {error && <div className="aiws-error" role="alert" data-testid="aiws-share-error">{error}</div>}
      <div className="aiws-dialog-actions">
        <span className="aiws-grow" />
        <button type="button" onClick={close}>{t(step === 'sending' && error ? 'aiworkspace.common.close' : 'aiworkspace.common.cancel')}</button>
        {step !== 'sending' && <button type="button" className="is-primary" data-testid="aiws-share-upload" disabled={step !== 'asking'} onClick={() => { void upload() }}>{t('aiworkspace.receive.upload')}</button>}
      </div>
    </Modal>
  )
}
