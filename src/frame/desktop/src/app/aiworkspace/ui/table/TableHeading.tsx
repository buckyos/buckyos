import { useEffect, useRef, useState, type ReactNode } from 'react'
import { Info, Kanban, LayoutGrid, Rows3 } from 'lucide-react'
import { useAiwsText } from '../../useAiwsText'
import { TablePop, anchorOf } from './TablePop'
import type { GridStyle, ItemStyle } from './appearance'
import { TABLE_LAYOUTS, type TableLayout } from './model'

const itemLabels: Record<ItemStyle['id'] | 'default' | 'auto', string> = {
  default: 'aiworkspace.table.item.default', auto: 'aiworkspace.table.item.auto',
  'footprint.passport': 'aiworkspace.table.item.footprint.passport',
  'footprint.timeline': 'aiworkspace.table.item.footprint.timeline',
  'place.compact': 'aiworkspace.table.item.place.compact',
}
const styleLabels = { grid: 'aiworkspace.table.style.grid', striped: 'aiworkspace.table.style.striped', lines: 'aiworkspace.table.style.lines' }

/** "Save as a display": a name, then the Block's view becomes a display of its table. */
function SaveDisplay({ save }: { save: (title: string) => Promise<void> }) {
  const { t } = useAiwsText()
  const [name, setName] = useState<string | null>(null)
  const [state, setState] = useState<{ busy?: boolean; error?: string }>({})
  if (name === null) return <button type="button" data-testid="aiws-display-save-as" onClick={() => setName('')}>{t('aiworkspace.table.display.saveAs')}</button>
  const submit = async () => {
    if (!name.trim() || state.busy) return
    setState({ busy: true })
    try { await save(name.trim()); setName(null); setState({}) } catch (e) { setState({ error: String(e) }) }
  }
  return <form className="aiws-table-display-save" onSubmit={(e) => { e.preventDefault(); void submit() }}>
    <input autoFocus value={name} maxLength={80} aria-label={t('aiworkspace.table.display.name')} placeholder={t('aiworkspace.table.display.name')} data-testid="aiws-display-name" onChange={(e) => setName(e.target.value)} />
    <button type="submit" className="is-primary" disabled={!name.trim() || state.busy} data-testid="aiws-display-save">{t('aiworkspace.common.save')}</button>
    {state.error && <span className="aiws-error" role="alert">{state.error}</span>}
  </form>
}

export function TableHeading({ setupCards, title, layout, setLayout, layouts, displays, display, applyDisplay, saveDisplay, source, fields, records, reason, showHeader, showSearch, style, setAppearance, defaultLayout, itemStyle, styles, children }: {
  title: ReactNode; layout: TableLayout; setLayout: (layout: TableLayout) => void
  /** The display modes this view can take. */
  layouts: readonly TableLayout[]
  /** The table's displays, the one this Block is bound to, and binding it to another (absent: not allowed here). */
  displays?: readonly { id: string; title: string; problem: string }[]; display?: string
  applyDisplay?: (id: string) => void
  saveDisplay?: (title: string) => Promise<void>
  source: string; fields: number; records: number; reason?: string | null; showHeader: boolean; style: GridStyle
  showSearch?: boolean
  setupCards?: (anchor: ReturnType<typeof anchorOf>) => void
  defaultLayout?: string
  styles?: readonly ItemStyle[]
  itemStyle?: string
  setAppearance?: (change: { layout?: TableLayout | null; item_style?: string; show_header?: boolean; show_search?: boolean; grid_style?: GridStyle }) => void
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
    {layouts.includes('board') && <button type="button" className="aiws-table-tool" title={t('aiworkspace.table.layout.showBoard')} aria-label={t('aiworkspace.table.layout.showBoard')} aria-pressed={layout === 'board'}
      data-testid="aiws-table-board" onClick={() => setLayout(layout === 'board' ? 'grid' : 'board')}><Kanban aria-hidden="true" /></button>}
    <button type="button" className="aiws-table-tool" title={label} aria-label={label} aria-expanded={Boolean(position)} data-testid="aiws-table-properties"
      onFocus={(e) => { if (e.currentTarget.matches(':focus-visible')) open() }} onClick={() => { cancel(); open() }}><Info aria-hidden="true" /></button>
    {children}
    {position && <TablePop anchor={position} onClose={close} label={label} testId="aiws-table-properties-panel">
      <div className="aiws-table-properties" onPointerEnter={cancel} onPointerLeave={leave} onFocus={cancel}>
        <strong>{source}</strong><span>{t('aiworkspace.table.dimensions', { fields, records })}</span>{reason && <span>{reason}</span>}
        {setAppearance && <label>{t('aiworkspace.table.defaultLayout')} <select value={defaultLayout ?? ''} onChange={e => setAppearance({ layout: e.target.value as TableLayout || null })}>
          <option value="">{t('aiworkspace.table.device')}</option>
          {TABLE_LAYOUTS.filter((mode) => layouts.includes(mode.id)).map((mode) => <option key={mode.id} value={mode.id}>{t(mode.label)}</option>)}
        </select></label>}
        {Boolean(displays?.length) && <label>{t('aiworkspace.table.display.label')} <select value={displays?.some((d) => d.id === display) ? display : ''} disabled={!applyDisplay} data-testid="aiws-table-display"
          onChange={(e) => { if (e.target.value) applyDisplay?.(e.target.value) }}>
          <option value="">{t('aiworkspace.table.display.custom')}</option>
          {displays?.map((d) => <option key={d.id} value={d.id} disabled={Boolean(d.problem)} title={d.problem ? t('aiworkspace.table.display.unusable', { items: d.problem }) : undefined}>{d.title}</option>)}
        </select></label>}
        {saveDisplay && <SaveDisplay save={saveDisplay} />}
        {setupCards && <button type="button" data-testid="aiws-setup-cards" onClick={() => { close(); setupCards(position) }}>{t('aiworkspace.table.card.fields')}</button>}
        {Boolean(styles?.length) && <label>{t('aiworkspace.table.itemStyle')} <select value={itemStyle} disabled={!setAppearance} onChange={e => setAppearance?.({ item_style: e.target.value })}>
          {(['default', 'auto', ...(styles ?? []).map(s => s.id)] as const).map(id => <option value={id} key={id}>{t(itemLabels[id])}</option>)}
        </select></label>}
        <label><input type="checkbox" checked={showHeader} disabled={!setAppearance} onChange={(e) => setAppearance?.({ show_header: e.target.checked })} />{t('aiworkspace.table.showHeader')}</label>
        {showSearch !== undefined && <label><input type="checkbox" checked={showSearch} disabled={!setAppearance} data-testid="aiws-table-show-search"
          onChange={(e) => setAppearance?.({ show_search: e.target.checked })} />{t('aiworkspace.table.showSearch')}</label>}
        <label>{t('aiworkspace.table.style')} <select value={style} disabled={!setAppearance} onChange={(e) => setAppearance?.({ grid_style: e.target.value as GridStyle })}>
          {(['grid', 'striped', 'lines'] as const).map((item) => <option key={item} value={item}>{t(styleLabels[item])}</option>)}</select></label>
      </div>
    </TablePop>}
  </div>
}
