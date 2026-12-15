import type { Json } from '../../api/types'
import type { WorkspaceSession } from '../../api/session'
import { isTableLayout, type TableLayout } from './model'

export const ROW_HEIGHT = 34
export const MIN_ROW_HEIGHT = 28
export const MAX_ROW_HEIGHT = 320

export type GridStyle = 'grid' | 'striped' | 'lines'

/** What a table gives every Block of it that says nothing itself (Table 内核与扩展 TODO E1, E3.1): its default layout
 * and card. The Block's own configuration — or this person's, at the table itself — comes over it. */
export function inheritedConfig(table: Record<string, Json> | undefined, own: Record<string, Json> | null | undefined): Record<string, Json> | undefined {
  if (!table || (table.layout === undefined && table.card === undefined)) return own ?? undefined
  return { ...(table.layout === undefined ? {} : { layout: table.layout }), ...(table.card === undefined ? {} : { card: table.card }), ...own }
}

export function tableAppearance(config: Record<string, Json> = {}) {
  const style: GridStyle = config.grid_style === 'striped' || config.grid_style === 'lines' ? config.grid_style : 'grid'
  const heights = config.row_heights
  const rowHeights: Record<string, number> = Object.create(null)
  if (heights && typeof heights === 'object' && !Array.isArray(heights)) {
    for (const [id, px] of Object.entries(heights)) if (typeof px === 'number' && Number.isFinite(px)) rowHeights[id] = Math.max(MIN_ROW_HEIGHT, Math.min(px, MAX_ROW_HEIGHT))
  }
  const layout: TableLayout | undefined = isTableLayout(config.layout) ? config.layout : undefined
  const itemStyle = typeof config.item_style === 'string' ? config.item_style : 'default'
  return { layout, itemStyle, style, showHeader: config.show_header !== false, rowHeights }
}

export async function cleanRowHeights(session: WorkspaceSession, sourceId: string, heights: Record<string, number>, visible: Set<string>) {
  const ids = Object.keys(heights).filter((id) => !visible.has(id))
  for (let i = 0; i < ids.length; i += 64) {
    const batch = ids.slice(i, i + 64)
    const result = await session.readMany(batch.map((id) => ({ entity_id: sourceId, selector: { kind: 'table_record', record_id: id } })))
    result.forEach((r, j) => { if ('error' in r && ['TARGET_DELETED', 'NOT_FOUND'].includes(r.error.code)) delete heights[batch[j]] })
  }
  return heights
}

const footprint = { place_name: 'text', actor: 'text', attribution: 'select', kind: 'select', occurred_at: 'datetime' }
const styles = [
  { schema: 'buckyos.footprint@1', id: 'footprint.passport', required: footprint, height: 176, width: 312 },
  { schema: 'buckyos.footprint@1', id: 'footprint.timeline', required: footprint, height: 168, width: 0 },
  { schema: 'buckyos.place@1', id: 'place.compact', required: { title: 'text' }, height: 110, width: 260 },
] as const

export type ItemStyle = (typeof styles)[number]
export function itemStyles(schema: string | null | undefined, columns: readonly { field: { field_id: string; type: string } }[], tree: boolean) {
  if (tree) return []
  const visible = new Map(columns.map(c => [c.field.field_id, c.field.type]))
  return styles.filter(s => s.schema === schema && Object.entries(s.required).every(([key, type]) => visible.get(key) === type))
}

export function footprintActionKey(kind: unknown) {
  if (kind === 'arrive') return 'aiworkspace.foot.arrive'
  if (kind === 'leave') return 'aiworkspace.foot.leave'
  return 'aiworkspace.foot.checkin'
}
