/* A table view on a printed page (打印 TODO T9): every row of the view (its filter and order, a Block's row limit), the
 * columns it shows at their widths, one static HTML table. On screen the table is a virtual scroller; here it is laid out
 * whole, and the flow pagination breaks it between rows with its header repeated (`PrintFragmentContext.rows`). On a free
 * canvas the Block's box cuts it off where the screen does. A tree table prints as its tree (树形表格 TODO H4): the first
 * column indented by level, unfolded down to the view's `expand_depth` (what each person folded is theirs, not the
 * page's), the path to a filter's match lighter; the row limit counts the matches. */

import { useCallback, useContext } from 'react'
import { Check } from 'lucide-react'
import type { CellPayload, FieldDef, KeyedContent, QueryRow, TableBase, TableSourceContent } from '../../api/types'
import { useLoad, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { asFormula, formulaResult } from '../../ui/formula'
import { blockColumns, toneOf, type Column } from '../../ui/table/model'
import { MIN_ROW_HEIGHT, ROW_HEIGHT, tableAppearance } from '../../ui/table/appearance'
import { optionPillStyle } from '../../ui/statusLook'
import { PeopleDisplay } from '../../ui/table/RecordForm'
import { ReferenceDisplay } from '../../ui/table/TableReference'
import { TREE_INDENT } from '../../ui/table/tree'
import { formatValue } from '../../ui/values'
import { PrintFragmentContext } from './context'

const PAGE = 1000
/** Rows beyond this are not printed (a table this long is a data export, not a page). */
const MAX_ROWS = 20_000

interface TableData { appearance: ReturnType<typeof tableAppearance>; title: string; columns: Column[]; rows: QueryRow[]; fields: FieldDef[]; base: TableBase | null }

function Value({ field, row, fields, base }: { field: FieldDef; row: QueryRow; fields: FieldDef[]; base: TableBase | null }) {
  const value = row.values[field.field_id]
  const formula = asFormula(value)
  if (formula) {
    const result = formulaResult(formula, row.values, fields)
    return <>{result === null ? `= ${formula.$formula.expr}` : String(result)}</>
  }
  if (field.ref_purpose) return <ReferenceDisplay field={field} value={value} print />
  if (field.type === 'person') return <PeopleDisplay value={value} />
  if (field.type === 'boolean') return value === true ? <Check size={14} aria-label={formatValue(field, value)} /> : null
  if ((field.type === 'select' || field.type === 'multi_select') && value !== undefined && value !== null) {
    const ids = (Array.isArray(value) ? value : [value]).map(String)
    return (
      <span className="aiws-pills">
        {ids.map((id) => {
          const option = field.options?.find((o) => o.option_id === id)
          return <span key={id} className="aiws-pill" data-tone={toneOf(id)} data-color={option?.color} style={optionPillStyle(option)}>{option?.label ?? id}</span>
        })}
      </span>
    )
  }
  return <>{formatValue(field, value, base)}</>
}

export function PrintTable({ cellId, width, height }: { cellId: string; width: number; height: number | null }) {
  const store = useStore()
  const { t } = useAiwsText()
  const fragment = useContext(PrintFragmentContext)
  // a box of fixed height (a free canvas) shows the rows that fit; a flow page prints them all
  const wanted = height === null ? MAX_ROWS : Math.max(1, Math.ceil(height / MIN_ROW_HEIGHT) + 1)
  const load = useCallback(async (): Promise<TableData | null> => {
    const cell = await store.session.read<KeyedContent<CellPayload>>(cellId)
    const payload = cell.content.payload
    const sourceId = payload.source_ref?.entity_id
    if (!sourceId) return null
    const source = await store.session.read<TableSourceContent>(sourceId)
    const fields = source.content.fields
    const columns = blockColumns(fields, payload.fields).filter((c) => c.shown).map(({ field, width: w }) => ({ field, width: w }))
    const rowLimit = (payload as { row_limit?: unknown }).row_limit
    const limit = Math.min(wanted, typeof rowLimit === 'number' ? rowLimit : MAX_ROWS)
    const savedDepth = payload.config?.expand_depth
    const expandDepth = typeof savedDepth === 'number' && savedDepth >= 1 ? Math.floor(savedDepth) : null
    const rows: QueryRow[] = []
    // a tree's limit counts the matches; the path to them comes along
    let matches = 0
    for (let cursor: string | null = null; matches < limit && rows.length < MAX_ROWS;) {
      const page = await store.session.query({ view_id: cellId, limit: Math.min(PAGE, Math.max(limit - matches, 50)), ...(cursor ? { cursor } : {}), consistency: 'snapshot' })
      for (const row of page.rows) {
        if (matches >= limit) break
        if (!row.tree?.context) matches += 1
        if (expandDepth === null || !row.tree || row.tree.depth < expandDepth) rows.push(row)
      }
      cursor = page.next_cursor ?? null
      if (!cursor || page.rows.length === 0) break
    }
    return { columns, rows, fields, base: source.content.base ?? null, appearance: tableAppearance(payload.config), title: payload.title ?? source.title ?? source.name ?? '' }
  }, [store, cellId, wanted])
  const data = useLoad(load)
  if (data.error) return <div className="aiws-print-blank" />
  if (!data.data) return <div className="aiws-block-loading" data-testid={`aiws-block-loading-${cellId}`}>{t('aiworkspace.blocks.loading')}</div>
  const { columns, rows, fields, base, appearance, title } = data.data
  // the view's widths, narrowed together when they do not fit the page
  const total = columns.reduce((sum, c) => sum + c.width, 0)
  const scale = total > width ? width / total : 1
  const [from, to] = fragment?.rows ?? [0, rows.length]
  return (
    <table className="aiws-print-table" data-grid-style={appearance.style} style={{ width: total * scale }} data-testid={`aiws-print-table-${cellId}`} data-rows={rows.length}>
      {!fragment && title && <caption>{title}</caption>}
      <colgroup>{columns.map((c) => <col key={c.field.field_id} style={{ width: c.width * scale }} />)}</colgroup>
      {appearance.showHeader && <thead data-print-header="">
        <tr>{columns.map((c) => <th key={c.field.field_id}>{c.field.name}</th>)}</tr>
      </thead>}
      <tbody>
        {rows.slice(from, to).map((row, i) => (
          <tr key={row.record_id} data-print-row={from + i} data-stripe={(from + i) % 2} data-tree-depth={row.tree?.depth} data-context={row.tree?.context ? 'true' : undefined}
            style={{ height: appearance.rowHeights[row.record_id] ?? ROW_HEIGHT, ...(row.tree?.context ? { opacity: 0.55 } : {}) }}>
            {columns.map((c, col) => (
              <td key={c.field.field_id} data-type={c.field.type} style={col === 0 && row.tree?.depth ? { paddingInlineStart: row.tree.depth * TREE_INDENT + 6 } : undefined}>
                <Value field={c.field} row={row} fields={fields} base={base} />
              </td>
            ))}
          </tr>
        ))}
      </tbody>
    </table>
  )
}
