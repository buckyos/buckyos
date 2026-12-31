/* The board of the table editor (Table 内核与扩展 TODO E3): the rows of the same view — its filter, its order, the
 * reader's rights — laid out in columns by the value of one select field. A display mode like the grid and the cards:
 * it draws the rows the editor's pager loads and opens a record through the editor. Read only: a card is not dragged
 * to another column. */

import { useEffect, useMemo, type RefObject } from 'react'
import { plainCardLines, type CardFields } from '@controls/cards'
import { boardColumns } from '@controls/tabledefs'
import type { FieldDef, QueryRow } from '../../api/types'
import { useAiwsText } from '../../useAiwsText'
import type { PagerSnapshot, TablePager } from '../tablePager'
import type { RelBase } from '../reldates'
import { optionPillStyle } from '../statusLook'
import { formatValue } from '../values'
import { CardContent } from './CardContent'
import { shownValue, type Column } from './model'
import { CellDisplay } from './RecordForm'
import './board.css'

/** The rows a board loads without being asked: its columns count what is loaded. */
const BOARD_ROWS = 400

export interface TableBoardProps {
  tableId: string
  /** The select field the columns are made of. */
  by: FieldDef
  columns: Column[]
  titleField: FieldDef | undefined
  card?: CardFields<FieldDef> | null
  rows: PagerSnapshot
  pager: TablePager
  scrollRef: RefObject<HTMLDivElement | null>
  maxHeight: number | null
  highlight?: string
  picked?: string
  base?: RelBase | null
  onOpen: (recordId: string) => void
}

export function TableBoard({ tableId, by, columns, titleField, card, rows, pager, scrollRef, maxHeight, highlight, picked, base, onOpen }: TableBoardProps) {
  const { t } = useAiwsText()
  const loaded = rows.rows.length
  useEffect(() => { if (!rows.done && !rows.loading && loaded < BOARD_ROWS) pager.ensure(Math.min(BOARD_ROWS, loaded + 100) - 1) }, [pager, rows.done, rows.loading, loaded])
  const lanes = useMemo(() => boardColumns(rows.rows, by), [rows.rows, by])
  // the column's field and the title are said once: by the column, by the card's first line
  const others = useMemo(() => columns.map((column) => column.field).filter((field) => field.field_id !== by.field_id && field.field_id !== titleField?.field_id), [columns, by, titleField])
  return (
    <div ref={scrollRef} className="aiws-table-scroll aiws-table-board" style={maxHeight === null ? undefined : { maxHeight }} data-testid={`aiws-table-scroll-${tableId}`} data-board-field={by.field_id}>
      <div className="aiws-board-lanes">
        {lanes.map((lane) => {
          const option = by.options?.find((item) => item.option_id === lane.key)
          const name = option?.label ?? t('aiworkspace.data.value.notSet')
          return (
            <section key={lane.key ?? ''} className="aiws-board-lane" aria-label={`${by.name}: ${name}`} data-testid="aiws-board-lane" data-option={lane.key ?? ''}>
              <header className="aiws-board-head">
                <span className={option ? 'aiws-pill' : 'aiws-muted'} style={optionPillStyle(option)}>{name}</span>
                <span className="aiws-muted" data-testid="aiws-board-count">{lane.rows.length}</span>
              </header>
              <div role="list" className="aiws-board-cards">
                {lane.rows.map((row) => <BoardCard key={row.record_id} row={row} card={card} titleField={titleField} lines={plainCardLines(others, row)} base={base}
                  current={highlight === row.record_id || picked === row.record_id} onOpen={onOpen} />)}
              </div>
            </section>
          )
        })}
      </div>
      {!rows.done && loaded >= BOARD_ROWS && <div className="aiws-board-more">
        <span className="aiws-muted">{t('aiworkspace.table.board.partial', { shown: loaded, total: rows.total })}</span>
        <button type="button" disabled={rows.loading} onClick={() => pager.ensure(loaded + 199)}>{t('aiworkspace.table.board.more')}</button>
      </div>}
    </div>
  )
}

function BoardCard({ row, card, titleField, lines, base, current, onOpen }: { row: QueryRow; card?: CardFields<FieldDef> | null; titleField: FieldDef | undefined; lines: FieldDef[]; base?: RelBase | null; current: boolean; onOpen: (recordId: string) => void }) {
  const { t } = useAiwsText()
  const title = titleField ? formatValue(titleField, row.values[titleField.field_id], base) : ''
  return (
    <div role="listitem">
      <button type="button" className={`aiws-board-card${current ? ' is-selected' : ''}`} data-testid="aiws-board-card" data-record-id={row.record_id} onClick={() => onOpen(row.record_id)}>
        {card ? <CardContent row={row} fields={{ ...card, status: undefined }} base={base} /> : <>
          <strong className={title ? '' : 'aiws-muted'}>{title || t('aiworkspace.table.record.untitled')}</strong>
          {lines.map((field) => (
            <span key={field.field_id} className="aiws-table-card-line" data-field-id={field.field_id}>
              <span className="aiws-table-card-label">{field.name}</span>
              <span className="aiws-table-card-value"><CellDisplay def={field} value={row.values[field.field_id]} shown={shownValue(field, row.values[field.field_id], base, true)} /></span>
            </span>
          ))}
        </>}
      </button>
    </div>
  )
}
