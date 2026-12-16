import { useCallback, useState } from 'react'
import { recordRefId } from 'buckyos'
import type { FieldDef, Json, TableSourceContent } from '../../api/types'
import { useLoad, useOutlineVersion, useStore, useVersion, useWorkspaceUi } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { requestRecordFocus } from '../controls/data/focus'
import { recordTitle, titleFieldOf } from './model'
import { RecordRefDisplay } from './recordRefs'

type Link = { id: string; source: string; record: string; title: string; field: string }

/** A record reference of a row of a query table (Table 内核与扩展 TODO P0.2): the record the row was made from, and
 * the way to it — the table it belongs to, where it can be edited. */
export function OriginalRecord({ field, value, onClose }: { field: FieldDef; value: Json; onClose: () => void }) {
  const { t } = useAiwsText()
  const store = useStore()
  const ui = useWorkspaceUi()
  const table = field.ref_table
  const record = recordRefId(value, table)
  const entity = table ? store.outline.get(table) : undefined
  if (!table || !record || !entity || entity.deleted || !entity.capabilities.includes('read')) return <RecordRefDisplay field={field} value={value} />
  const open = () => {
    const cell = ui.entities.find(e => !e.deleted && e.view_type === 'table' && e.source_id === table && e.capabilities.includes('read'))
    onClose()
    requestRecordFocus(store, cell?.entity_id ?? 'source:' + table, record)
    ui.openEntity(cell?.entity_id ?? table)
  }
  return <span className="aiws-record-original">
    <RecordRefDisplay field={field} value={value} />
    <button type="button" className="aiws-link" data-testid="aiws-record-original" onClick={open}>{t('aiworkspace.table.record.openOriginal')}</button>
  </span>
}

export function RecordLinks({ sourceId, recordId, onOpen, onClose }: {
  sourceId: string; recordId: string; onOpen: (id: string) => void; onClose: () => void
}) {
  const [open, setOpen] = useState(false)
  const { t } = useAiwsText()
  return <details data-testid="aiws-record-links" onToggle={e => setOpen(e.currentTarget.open)}>
    <summary>{t('aiworkspace.data.relations.incoming')}</summary>
    {open && <Incoming key={recordId} sourceId={sourceId} recordId={recordId} onOpen={onOpen} onClose={onClose} />}
  </details>
}

function Incoming({ sourceId, recordId, onOpen, onClose }: {
  sourceId: string; recordId: string; onOpen: (id: string) => void; onClose: () => void
}) {
  const { t } = useAiwsText()
  const store = useStore()
  const ui = useWorkspaceUi()
  const version = useVersion('any')
  const outline = useOutlineVersion()
  const load = useCallback(async () => {
    const relations = await store.session.relations(sourceId)
    const tables = new Set(relations.incoming.filter(line => line.kind === 'value_link').map(line => line.entity_id))
    const links: Link[] = []
    for (const source of tables) {
      const entity = store.outline.get(source)
      if (entity?.type_id !== 'buckyos.table-source' || entity.deleted || !entity.capabilities.includes('read')) continue
      const { content } = await store.readBatched<TableSourceContent>(source)
      const refs = content.fields.filter(field => field.ref_purpose === 'record' && field.ref_table === sourceId)
      if (!refs.length) continue
      const title = titleFieldOf(content.fields, content.payload.title_field_id)
      const ids = refs.map(field => field.field_id)
      if (title && !ids.includes(title.field_id)) ids.push(title.field_id)
      const conditions = refs.map(field => ({ op: 'cmp' as const, field_id: field.field_id, operator: 'eq', value: recordId }))
      let cursor: string | undefined
      do {
        const page = await store.session.query({ source_id: source, tree: false, fields: ids, limit: 200, cursor,
          filter: conditions.length === 1 ? conditions[0] : { op: 'or', args: conditions } })
        for (const row of page.rows) for (const field of refs) {
          if (recordRefId(row.values[field.field_id], sourceId) !== recordId) continue
          links.push({ source, record: row.record_id, field: field.name, id: JSON.stringify([source, row.record_id, field.field_id]),
            title: recordTitle(title, row, t('aiworkspace.table.record.untitled')) })
        }
        cursor = page.next_cursor ?? undefined
      } while (cursor)
    }
    return { links, version, outline }
  }, [store, sourceId, recordId, version, outline, t])
  const { data, error } = useLoad(load)
  if (error) return <span className="aiws-muted">{t('aiworkspace.table.ref.unavailable')}</span>
  if (!data || data.version !== version || data.outline !== outline) return <span className="aiws-muted">{t('aiworkspace.data.relations.loading')}</span>
  if (!data.links.length) return <span className="aiws-muted">{t('aiworkspace.data.relations.noIncoming')}</span>
  const follow = (link: Link) => {
    if (link.source === sourceId) { onOpen(link.record); return }
    const cell = ui.entities.find(e => !e.deleted && e.view_type === 'table' && e.source_id === link.source && e.capabilities.includes('read'))
    onClose()
    requestRecordFocus(store, cell?.entity_id ?? 'source:' + link.source, link.record)
    ui.openEntity(cell?.entity_id ?? link.source)
  }
  return <ul className="aiws-relation-list">
    {data.links.map(link => {
      const entity = store.outline.get(link.source)
      return entity?.capabilities.includes('read') && <li key={link.id}>
        <button type="button" className="aiws-link" data-testid="aiws-record-backlink" onClick={() => follow(link)}>
          {entity.title ?? entity.name} · {link.field} · {link.title}
        </button>
      </li>
    })}
  </ul>
}
