/* "Copy as table" (表格数据导入 TODO §4.1, T6; 剪贴板规范 §2.2): a table view's rows — its filter and order, up to
 * 20 000 — as the BuckyOS typed table: an HTML table carrying the field definitions (`data-buckyos-table`: names,
 * types, scales, currencies, option labels) and each cell's wire value (`data-buckyos-value`: option labels instead of
 * ids), with the tab-separated text spreadsheets read. A reference means nothing outside its workspace (its text is
 * copied as a text field). A date counted from the
 * table's base date means nothing without that table either: its value is the day it computes to (none while the base
 * date is unknown), its text what the table shows. Pasting it into a workspace prefills the wizard with exactly those
 * types and options. */

import { isRelative, toConcrete } from 'buckyos'
import { typedTableRepresentations, typedTableText, type TableFieldType, type TypedTableCell, type TypedTableField } from 'buckyos/transfer'
import type { FieldDef, Json, QueryRow } from '../../api/types'
import { perWorkspace } from '../../state/emitter'
import { aiwsT } from '../../i18n'
import type { RelBase } from '../reldates'
import { formatValue, moneyParts } from '../values'

export const COPY_LIMIT = 20_000

/** What a table view shows: its columns and rows, in its order; `total` counts the rows past `COPY_LIMIT` too. */
export interface ShownTable { fields: FieldDef[]; rows: QueryRow[]; total: number; base: RelBase | null }
export interface TableCopy extends ShownTable { text: string; html: string }
export const tableCopiesOf = perWorkspace(() => new Map<string, () => TableCopy | Promise<TableCopy>>())

export function tableCopyNotice({ rows: { length: count }, total }: ShownTable) {
  return count < total ? aiwsT('aiworkspace.data.table.copiedPart', { count, total }) : aiwsT('aiworkspace.data.table.copied', { count })
}

function typedField(field: FieldDef): TypedTableField {
  const type: TableFieldType = field.type === 'object_ref' || field.type === 'person' ? 'text' : field.type
  return {
    name: field.name, type,
    ...(field.scale !== undefined && (type === 'decimal' || type === 'currency') ? { scale: field.scale } : {}),
    ...(field.currency && type === 'currency' ? { currency: field.currency } : {}),
    ...(field.options && (type === 'select' || type === 'multi_select') ? { options: field.options.map((o) => o.label) } : {}),
  }
}

/** The wire value with option ids as labels (ids mean nothing in another table), a reference or people as their text. */
function wireValue(field: FieldDef, value: Json): unknown {
  switch (field.type) {
    case 'select': return field.options?.find((o) => o.option_id === value)?.label ?? String(value)
    case 'multi_select': return (Array.isArray(value) ? value : []).map((id) => field.options?.find((o) => o.option_id === id)?.label ?? String(id))
    case 'object_ref': case 'person': return formatValue(field, value)
    case 'currency': return moneyParts(value) ?? undefined
    default: return value
  }
}

function typedCell(field: FieldDef, value: Json | undefined, base: RelBase | null | undefined): TypedTableCell {
  if (value === undefined || value === null) return {}
  if ((field.type === 'date' || field.type === 'datetime') && isRelative(value)) {
    const concrete = toConcrete(field.type, value, { base })
    return { ...(concrete !== null ? { value: concrete } : {}), text: formatValue(field, value, base) }
  }
  const wire = wireValue(field, value)
  return { ...(wire !== undefined ? { value: wire } : {}), text: formatValue(field, value) }
}

/** One cell as text: what its column would hold in the tab-separated text, without the header and unquoted. */
export function cellText(field: FieldDef, value: Json | undefined, base?: RelBase | null): string {
  const cell = typedCell(field, value, base)
  return cell.value !== undefined ? typedTableText(typedField(field), cell.value) : cell.text ?? ''
}

export function tableClipboard(fields: FieldDef[], rows: QueryRow[], base?: RelBase | null): { text: string; html: string } {
  const typed = typedTableRepresentations({ fields: fields.map(typedField), rows: rows.map((row) => fields.map((f) => typedCell(f, row.values[f.field_id], base))) })
  return { text: typed['text/plain'], html: typed['text/html'] }
}

/** The same as an ordinary table: one among other things is content, not a table to import. */
export function plainTable({ fields, rows, base }: ShownTable): { text: string; html: string } {
  const { text, html } = tableClipboard(fields, rows, base)
  return { text, html: html.replace(/^<meta[^>]*>/, '').replace(/ data-buckyos-[a-z-]+="[^"]*"/g, '') }
}
