import { useContext, useLayoutEffect, useRef, useState, type CSSProperties } from 'react'
import { Camera, FileText, LayoutDashboard, Palette, Ticket } from 'lucide-react'
import type { EntityEnvelope } from '../../api/types'
import { useStore, useWorkspaceUi } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { BlockHost } from '../blocks/BlockHost'
import type { CanvasMode } from '../blocks/registry'
import { SurfaceParams } from '../controls/schedule/SurfaceParams'
import { DataFlow } from '../controls/data/DataFlow'
import { useRecordSets } from '../controls/data/records'
import { usePicture } from '../notes/usePicture'
import { useShell } from '../shell/shellContext'
import { SurfaceIcon } from './icons'
import { ReadingContext, readable, readingKey, readingTarget, type HeaderBinding, type ReadingHeader, type ReadingLayout } from './reading'
import { artId, blockStyle, ThemeContext } from './theme'
import './reading.css'

function Masthead({ header, title }: { header?: ReadingHeader; title: string }) {
  const theme = useContext(ThemeContext)
  const ui = useWorkspaceUi()
  const details = Array.isArray(header?.details) ? header.details : []
  const sources = [header?.title_field, ...details].flatMap(field => {
    const table = field && ui.byId.get(field.entity_id)
    return readable(table) && table.type_id === 'buckyos.table-source' ? [table.entity_id] : []
  })
  const { snapshots } = useRecordSets([...new Set(sources)])
  const value = (field?: HeaderBinding) => {
    if (!field || typeof field !== 'object') return ''
    const data = snapshots.get(field.entity_id)
    if (!data || data.error || data.loading) return ''
    const v = 'aggregate' in field ? field.aggregate === 'count' && data.rows.length
      : data.rows.find(r => r.record_id === field.record_id)?.values[field.field_id]
    if (typeof v !== 'number' && (typeof v !== 'string' || !v)) return ''
    return (field.prefix ?? '') + v + (field.suffix ?? '')
  }
  const hero = usePicture(header && artId(theme, header.art ?? 'hero'))
  const label = value(header?.title_field) || (typeof header?.title === 'string' && header.title) || title
  const line = details.reduce((text, field) => {
    const part = value(field)
    return part ? text + (text ? field.separator ?? ' · ' : '') + part : text
  }, '')
  return <header className="aiws-read-header" data-art={!!hero}>
    {hero && <i aria-hidden="true" style={{ backgroundImage: hero, backgroundPosition: Math.min(100, Math.max(0, Number.isFinite(theme.focus) ? Number(theme.focus) : 75)) + '% center' }} />}
    <div><h1>{label}</h1>
      {line && <p>{line}</p>}
    </div>
  </header>
}

function Illustration({ name }: { name: string }) {
  const { t } = useAiwsText()
  const [open, setOpen] = useState(false)
  const theme = useContext(ThemeContext)
  const slot = artId(theme, name)
  const src = usePicture(open ? slot : undefined)
  return slot ? <details className="aiws-reading-art" onToggle={e => setOpen(e.currentTarget.open)}>
    <summary>{t('aiworkspace.canvas.reading.art')}</summary>
    {src && <i aria-hidden="true" style={{ backgroundImage: src }} />}
  </details> : null
}

function NavIcon({ icon, art }: { icon?: string; art?: string }) {
  const theme = useContext(ThemeContext)
  const sticker = usePicture(art ? artId(theme, art) : undefined)
  if (sticker) return <i aria-hidden="true" style={{ backgroundImage: sticker }}/>
  if (icon === 'camera') return <Camera size={17}/>
  if (icon === 'ticket') return <Ticket size={17}/>
  if (icon === 'file') return <FileText size={17}/>
  return <SurfaceIcon surface={{ icon }} size={17}/>
}

export function ReadingNav({ layout, id, target, change, customize }: {
  layout: ReadingLayout; id: string; target: string | null; change?: () => void; customize?: () => void
}) {
  const store = useStore()
  const shell = useShell()
  const { t } = useAiwsText()
  return <nav className="aiws-reading-nav" aria-label={t('aiworkspace.canvas.reading.pages')}>
    {layout.nav.map((item, index) => {
      const next = item.target?.entity_id ?? null
      const active = id === item.entity_id && target === next
      return <button type="button" key={index} aria-current={active ? 'page' : undefined} data-testid={'aiws-read-' + (item.id || index)}
        onClick={() => {
          readingTarget(store, item.entity_id, next)
          if (store.userState.get(readingKey(item.entity_id)) === false) store.userState.set(readingKey(item.entity_id), true)
          if (item.entity_id !== id) shell.selectSurface(item.entity_id)
        }}><NavIcon icon={item.icon} art={item.art}/><span>{item.label}</span></button>
    })}
    {customize && <button type="button" data-testid="aiws-reading-style" title={t('aiworkspace.canvas.reading.style')} aria-label={t('aiworkspace.canvas.reading.style')} onClick={customize}><Palette size={17}/></button>}
    {change && <button type="button" data-testid="aiws-reading-canvas" title={t('aiworkspace.canvas.reading.canvas')} aria-label={t('aiworkspace.canvas.reading.canvas')} onClick={change}>
      <LayoutDashboard size={17}/><span>{t('aiworkspace.canvas.reading.canvas')}</span></button>}
  </nav>
}

function ReadingBlock({ item, mode, art }: { item: EntityEnvelope; mode: CanvasMode; art?: string }) {
  const { phone } = useShell()
  const theme = useContext(ThemeContext)
  const id = item.entity_id
  const data = item.view_type === 'table' || item.view_type === 'directory'
  return <section className="aiws-read-block" data-cell-id={id} data-view={item.view_type ?? item.kind} style={blockStyle(theme, item.kind ?? '', item.config)}>
    {item.type_id === 'buckyos.cell'
      ? <BlockHost cellId={id} mode={phone && data ? 'edit' : mode} view="canvas" editorActive={data}/>
      : <DataFlow containerId={id} mode={mode} height={item.kind === 'params' ? 60 : undefined}/>}
    {art && <Illustration name={art}/>}
  </section>
}

export function ReadingSurface({ surface, layout, target, mode, positions, style }: {
  style: CSSProperties
  surface: EntityEnvelope; layout: ReadingLayout; target: string | null; mode: CanvasMode; positions: Map<string, number>
}) {
  const { phone } = useShell()
  const root = useRef<HTMLDivElement>(null)
  const slot = target || ''
  useLayoutEffect(() => {
    const el = root.current!
    const top = positions.get(slot) ?? 0
    const observer = new ResizeObserver(() => {
      el.scrollTop = top
      if (el.scrollTop + 1 >= top) observer.disconnect()
    })
    if (top) observer.observe(el.firstElementChild!)
    el.scrollTop = top
    const cancel = () => observer.disconnect()
    el.addEventListener('pointerdown', cancel)
    el.addEventListener('wheel', cancel)
    el.addEventListener('keydown', cancel)
    return () => {
      cancel()
      positions.set(slot, el.scrollTop)
      el.removeEventListener('pointerdown', cancel)
      el.removeEventListener('wheel', cancel)
      el.removeEventListener('keydown', cancel)
    }
  }, [positions, slot])
  const body = layout.regions.flatMap(region => region.items)
  return <ReadingContext.Provider value>
    <div className="aiws-reading" data-testid="aiws-reading" data-target={target ?? undefined} ref={root} style={style}>
      <div className="aiws-read-page">
        {!target && <Masthead header={layout.header} title={surface.title ?? surface.name ?? ''}/>}
        {!body.some(item => item.kind === 'params' && (!target || item.entity_id === target || item.placement?.viewport?.role === 'toolbar')) &&
          <SurfaceParams surfaceId={surface.entity_id} reading/>}
        {layout.regions.map(({ items, layout: kind }, i) => {
          const shown = items.filter(item => {
            if (item.placement?.viewport?.role === 'toolbar') return true
            if (target) return item.entity_id === target
            return !phone || layout.options.get(item.entity_id)?.phone !== 'separate' || !layout.nav.some(link => link.target?.entity_id === item.entity_id)
          })
          return shown.length ? <div className="aiws-read-region" data-layout={shown.length > 1 ? kind : 'single'} key={i}>
            {shown.map(item => <ReadingBlock key={item.entity_id} item={item} mode={mode} art={layout.options.get(item.entity_id)?.art}/>)}
          </div> : null
        })}
      </div>
    </div>
  </ReadingContext.Provider>
}
