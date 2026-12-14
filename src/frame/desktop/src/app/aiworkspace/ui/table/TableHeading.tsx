import { useEffect, useRef, useState, type ReactNode } from 'react'
import { Info, LayoutGrid, Rows3 } from 'lucide-react'
import { useAiwsText } from '../../useAiwsText'
import { TablePop, anchorOf } from './TablePop'
import type { GridStyle, ItemStyle } from './appearance'
import type { TableLayout } from './model'

const itemLabels: Record<ItemStyle['id'] | 'default' | 'auto', string> = {
  default: 'aiworkspace.table.item.default', auto: 'aiworkspace.table.item.auto',
  'footprint.passport': 'aiworkspace.table.item.footprint.passport',
  'footprint.timeline': 'aiworkspace.table.item.footprint.timeline',
  'place.compact': 'aiworkspace.table.item.place.compact',
}
const styleLabels = { grid: 'aiworkspace.table.style.grid', striped: 'aiworkspace.table.style.striped', lines: 'aiworkspace.table.style.lines' }

export function TableHeading({ setupCards, title, layout, setLayout, source, fields, records, reason, showHeader, style, setAppearance, defaultLayout, itemStyle, styles, children }: {
  title: ReactNode; layout: TableLayout; setLayout: (layout: TableLayout) => void
  source: string; fields: number; records: number; reason?: string | null; showHeader: boolean; style: GridStyle
  setupCards?: (anchor: ReturnType<typeof anchorOf>) => void
  defaultLayout?: string
  styles?: readonly ItemStyle[]
  itemStyle?: string
  setAppearance?: (change: { layout?: TableLayout | null; item_style?: string; show_header?: boolean; grid_style?: GridStyle }) => void
  children?: ReactNode
}) {
  const { t } = useAiwsText()
  const [position, setPosition] = useState<ReturnType<typeof anchorOf> | null>(null)
  const open = () => setPosition(anchorOf(anchor.current))
  const anchor = useRef<HTMLDivElement>(null)
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const cancel = () => clearTimeout(timer.current)
  const close = () => { cancel(); setPosition(null) }
  const leave = () => { cancel(); timer.current = setTimeout(close, 300) }
  useEffect(() => () => clearTimeout(timer.current), [])
  const label = t('aiworkspace.table.properties')
  return <div className="aiws-table-heading" ref={anchor}>
    <div className="aiws-table-heading-title" onPointerEnter={(e) => { if (e.pointerType === 'mouse') { cancel(); timer.current = setTimeout(open, 500) } }}
      onPointerLeave={leave}>{title}</div>
    <button type="button" className="aiws-table-tool" title={t(layout === 'grid' ? 'aiworkspace.table.layout.showCards' : 'aiworkspace.table.layout.showGrid')}
      aria-label={t(layout === 'grid' ? 'aiworkspace.table.layout.showCards' : 'aiworkspace.table.layout.showGrid')} data-testid="aiws-table-toggle-layout" onClick={() => setLayout(layout === 'grid' ? 'cards' : 'grid')}>
      {layout === 'grid' ? <LayoutGrid aria-hidden="true" /> : <Rows3 aria-hidden="true" />}</button>
    <button type="button" className="aiws-table-tool" title={label} aria-label={label} aria-expanded={Boolean(position)} data-testid="aiws-table-properties"
      onFocus={(e) => { if (e.currentTarget.matches(':focus-visible')) open() }} onClick={() => { cancel(); open() }}><Info aria-hidden="true" /></button>
    {children}
    {position && <TablePop anchor={position} onClose={close} label={label} testId="aiws-table-properties-panel">
      <div className="aiws-table-properties" onPointerEnter={cancel} onPointerLeave={leave} onFocus={cancel}>
        <strong>{source}</strong><span>{t('aiworkspace.table.dimensions', { fields, records })}</span>{reason && <span>{reason}</span>}
        {setAppearance && <label>{t('aiworkspace.table.defaultLayout')} <select value={defaultLayout ?? ''} onChange={e => setAppearance({ layout: e.target.value as TableLayout || null })}>
          <option value="">{t('aiworkspace.table.device')}</option>
          <option value="grid">{t('aiworkspace.table.gridLabel')}</option><option value="cards">{t('aiworkspace.table.layout.cards')}</option>
        </select></label>}
        {setupCards && <button type="button" data-testid="aiws-setup-cards" onClick={() => { close(); setupCards(position) }}>{t('aiworkspace.table.card.fields')}</button>}
        {Boolean(styles?.length) && <label>{t('aiworkspace.table.itemStyle')} <select value={itemStyle} disabled={!setAppearance} onChange={e => setAppearance?.({ item_style: e.target.value })}>
          {(['default', 'auto', ...(styles ?? []).map(s => s.id)] as const).map(id => <option value={id} key={id}>{t(itemLabels[id])}</option>)}
        </select></label>}
        <label><input type="checkbox" checked={showHeader} disabled={!setAppearance} onChange={(e) => setAppearance?.({ show_header: e.target.checked })} />{t('aiworkspace.table.showHeader')}</label>
        <label>{t('aiworkspace.table.style')} <select value={style} disabled={!setAppearance} onChange={(e) => setAppearance?.({ grid_style: e.target.value as GridStyle })}>
          {(['grid', 'striped', 'lines'] as const).map((item) => <option key={item} value={item}>{t(styleLabels[item])}</option>)}</select></label>
      </div>
    </TablePop>}
  </div>
}
