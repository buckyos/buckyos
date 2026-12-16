import { useCallback, useState } from 'react'
import { LockKeyhole } from 'lucide-react'
import { ORDER_SCHEMA_ID, orderToSourceRecord, readOrderSource, setValuesOps, type OrderSourcePreview, type ndn } from 'buckyos'
import { randomId } from '../../api/ids'
import type { Json, Operation, QueryRow, TableSourceContent } from '../../api/types'
import { useLoad, useStore, useVersion, useWriteAccess } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { recordTarget } from '../notes/model'
import { online, type OrderLink } from './relations'

type Props = { source: string; row: QueryRow; link: OrderLink; writable: boolean }
type Proposal = OrderSourcePreview & { row: QueryRow }

function visibleOrder(order: ndn.OrderObject, accounting: boolean) {
  if (accounting) return order
  const { site, order_id, placed_on, status, buyer, notes, documents } = order
  return { site, order_id, placed_on, status, buyer, notes, documents,
    items: order.items.map(({ name, quantity, status, image }) => ({ name, quantity, status, image })) }
}

export function OrderSource({ source, row, link, writable }: Props) {
  const store = useStore()
  const { t } = useAiwsText()
  const id = row.record_id
  const version = useVersion('e:' + link.id)
  const session = online(store.session)
  const load = useCallback(async () => {
    if (!session) return null
    const table = await session.read<TableSourceContent>(link.id)
    if (table.schema_id !== ORDER_SCHEMA_ID || !table.content.fields.some(f => f.field_id === 'target' && f.ref_table === source)) return null
    const history: Record<string, Json>[] = []
    let cursor: string | undefined
    do {
      const page = await session.query({ source_id: link.id, tree: false, limit: 100, cursor,
        filter: { op: 'cmp', field_id: 'target', operator: 'eq', value: id } })
      history.push(...page.rows.map(item => item.values))
      cursor = page.next_cursor ?? undefined
    } while (cursor)
    const previous = new Set(history.map(item => item.previous))
    const head = history.find(item => !previous.has(item.object_id))
    const current = head && readOrderSource(head)
    const review = current && orderToSourceRecord(current, { target: { entity_id: source, record_id: id }, history }).review
    return { table, history, current, head, review }
  }, [session, link.id, id, source])
  const { data, error, reload } = useLoad(load, version)
  const append = useWriteAccess(data?.table, 'append').editable
  const [raw, setRaw] = useState<string>()
  const [proposal, setProposal] = useState<Proposal>()
  const [shareTitle, setShareTitle] = useState(false)
  const [sharePaid, setSharePaid] = useState(false)
  const [verified, setVerified] = useState(false)
  const [issue, setIssue] = useState('')
  const [pending, setPending] = useState(false)
  if (!data || error || !session) return null
  const { current, head, history, review } = data
  const accounting = !!link.paid && !!link.currency
  const reset = (text?: string) => {
    setVerified(false)
    setRaw(text)
    setProposal(undefined)
    setShareTitle(false)
    setSharePaid(false)
    setIssue('')
  }
  const preview = () => {
    try {
      const next = orderToSourceRecord(JSON.parse(raw ?? ''), { target: { entity_id: source, record_id: id }, history, accounting })
      setProposal({ ...next, row })
      setIssue('')
    } catch { setIssue(t('aiworkspace.table.order.invalid')) }
  }
  const save = async () => {
    if (!proposal || !append || !writable || proposal.duplicate || pending) return
    if (proposal.values.previous !== head?.object_id) {
      reset(raw)
      setIssue(t('aiworkspace.datactl.conflict'))
      return
    }
    const changes: Record<string, Json> = {}
    if (shareTitle && link.title) changes[link.title] = proposal.title
    if (sharePaid && link.paid && link.currency && proposal.currency && proposal.paid != null) {
      const value = Number(proposal.paid)
      if (!Number.isFinite(value) || value.toFixed(proposal.paid.split('.')[1]?.length ?? 0) !== proposal.paid) {
        setIssue(t('aiworkspace.table.order.precision'))
        return
      }
      changes[link.paid] = value
      changes[link.currency] = proposal.currency
    }
    const record = randomId('o')
    const operations: Operation[] = [
      { op: 'table.insert_records', source_id: link.id, records: [{ record_id: record, values: proposal.values }] },
      ...setValuesOps(source, proposal.row, changes) as Operation[],
    ]
    setPending(true)
    try {
      const message = t('aiworkspace.table.order.link')
      const result = await store.undo.hold(session.commit(operations, { message,
        preconditions: [{ target: recordTarget(source, id), expect: { rev: proposal.row.rev } }] }))
      if (result.status !== 'accepted') {
        if (result.status === 'conflict') reset(raw)
        setIssue(t(result.status === 'conflict' ? 'aiworkspace.datactl.conflict' : 'aiworkspace.table.order.failed'))
        return
      }
      store.undo.pushCommit(result.commit_id, message)
      reset()
      const saved = await session.read<QueryRow>(link.id, { kind: 'table_record', record_id: record })
      if (saved.content.values.object_id !== proposal.objectId) throw new Error()
      readOrderSource(saved.content.values)
      setVerified(true)
    } catch { setIssue(t('aiworkspace.table.order.unconfirmed')) }
    finally { reload(); setPending(false) }
  }
  const summary = proposal ? visibleOrder(proposal.order, accounting) : null
  const fields = proposal?.changes.filter(key => summary && key in summary)
  return <section className="aiws-order-source" data-testid="aiws-order-source">
    {verified && <p role="status">{t('aiworkspace.table.order.saved')}</p>}
    {current && <details>
      <summary>{t('aiworkspace.table.order.original')} · {current.status} · {current.placed_on}</summary>
      <small>{String(head?.object_id)}</small>
      <pre>{JSON.stringify(visibleOrder(current, accounting), null, 2)}</pre>
    </details>}
    {review && <p role="status">{t('aiworkspace.table.order.review')}</p>}
    {append && writable && (raw === undefined
      ? <button type="button" className="aiws-link" data-testid="aiws-link-order" onClick={() => reset('')}>
        <LockKeyhole size={14} /> {t('aiworkspace.table.order.link')}
      </button>
      : <fieldset disabled={pending}>
        <legend>{t('aiworkspace.table.order.link')}</legend>
        <p>{t('aiworkspace.table.order.hint')}</p>
        {!proposal ? <>
          <textarea className="aiws-field-input" data-testid="aiws-order-json" rows={4} value={raw}
            placeholder={t('aiworkspace.table.order.paste')} onChange={e => reset(e.target.value)} />
          <input type="file" accept=".cyorder,.json,application/json" onChange={async event => {
            const file = event.target.files?.[0]
            if (!file) return
            try {
              if (file.size > 1024 * 1024) throw new Error()
              reset(await file.text())
            } catch { setIssue(t('aiworkspace.table.order.invalid')) }
          }} />
        </> : <>
          <strong>{proposal.title}</strong>
          <p>{proposal.order.site} · {proposal.order.placed_on} · {proposal.order.status}</p>
          {proposal.review && <p role="status">{t('aiworkspace.table.order.review')}</p>}
          {proposal.duplicate && <p role="status">{t('aiworkspace.table.order.duplicate')}</p>}
          {!!fields?.length && <p>{t('aiworkspace.table.order.changes', { fields: fields.join(', ') })}</p>}
          <details><summary>{t('aiworkspace.table.order.original')}</summary><pre>{JSON.stringify(summary, null, 2)}</pre></details>
          {!proposal.duplicate && <>
            <p>{t('aiworkspace.table.order.sharing')}</p>
            {link.title && <label><input type="checkbox" checked={shareTitle} onChange={e => setShareTitle(e.target.checked)} />
              {t('aiworkspace.table.order.shareTitle', { title: proposal.title })}</label>}
            {accounting && proposal.paid != null && <label><input type="checkbox" checked={sharePaid} data-testid="aiws-order-paid" onChange={e => setSharePaid(e.target.checked)} />
              {t('aiworkspace.table.order.sharePaid', { amount: proposal.paid + ' ' + proposal.currency })}</label>}
          </>}
        </>}
        <div className="aiws-table-pop-actions">
          <button type="button" onClick={() => reset()}>{t('aiworkspace.common.cancel')}</button>
          {!proposal ? <button type="button" disabled={!raw} data-testid="aiws-order-preview" onClick={preview}>{t('aiworkspace.table.order.preview')}</button>
            : !proposal.duplicate && <button type="button" data-testid="aiws-order-confirm" onClick={() => void save()}>{t('aiworkspace.table.order.confirm')}</button>}
        </div>
      </fieldset>)}
    {issue && <p className="aiws-error" role="alert">{issue}</p>}
  </section>
}
