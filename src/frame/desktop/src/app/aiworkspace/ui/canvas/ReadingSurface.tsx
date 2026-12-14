import { useContext, useLayoutEffect, useRef, useState, type CSSProperties } from 'react'
import { BookOpen, Camera, CalendarDays, FileText, LayoutDashboard, Map, Palette, Ticket } from 'lucide-react'
import type { EntityEnvelope } from '../../api/types'
import { useEntity, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { BlockHost } from '../blocks/BlockHost'
import type { CanvasMode } from '../blocks/registry'
import { SurfaceParams } from '../controls/schedule/SurfaceParams'
import { DataFlow } from '../controls/data/DataFlow'
import { useRecords } from '../controls/data/records'
import { usePicture } from '../notes/usePicture'
import { useShell } from '../shell/shellContext'
import { ReadingContext, readable, readingKey, readingTarget, type ReadingHeader, type ReadingLayout } from './reading'
import { artId, blockStyle, ThemeContext } from './theme'
import './reading.css'

function Masthead({ header, title }: { header?: ReadingHeader; title: string }) {
  const theme = useContext(ThemeContext)
  const { t } = useAiwsText()
  const summary = useEntity(header?.summary?.entity_id ?? '')
  const roster = useEntity(header?.roster?.entity_id ?? '')
  const { snapshot: data } = useRecords(readable(summary) ? summary.entity_id : undefined)
  const { snapshot: members } = useRecords(readable(roster) ? roster.entity_id : undefined)
  const row = !data.error && data.rows.find(r => r.record_id === header?.summary?.record_id)
  const values = row ? row.values : {}
  const date = [values.start_date, values.end_date].filter(v => typeof v === 'string' && v).join(' – ')
  const hero = usePicture(header && artId(theme, 'hero'))
  const label = typeof values.title === 'string' && values.title || (typeof header?.title === 'string' && header.title) || title
  const count = !members.error && members.rows.length
  return <header className="aiws-read-header" data-art={!!hero}>
    {hero && <i aria-hidden="true" style={{ backgroundImage: hero, backgroundPosition: Math.min(100, Math.max(0, Number.isFinite(theme.focus) ? Number(theme.focus) : 75)) + '% center' }} />}
    <div><h1>{label}</h1>
      {(date || !!count) && <p>{[date, count && t('aiworkspace.canvas.reading.people', { count })].filter(Boolean).join(' · ')}</p>}
    </div>
  </header>
}

function Postcard() {
  const { t } = useAiwsText()
  const [open, setOpen] = useState(false)
  const theme = useContext(ThemeContext)
  const slot = artId(theme, 'route')
  const src = usePicture(open ? slot : undefined)
  return slot ? <details className="aiws-postcard" onToggle={e => setOpen(e.currentTarget.open)}>
    <summary>{t('aiworkspace.canvas.reading.illustration')}</summary>
    {src && <i aria-hidden="true" style={{ backgroundImage: src }} />}
  </details> : null
}

export function ReadingNav({ layout, id, target, change, customize }: {
  layout: ReadingLayout; id: string; target: string | null; change?: () => void; customize?: () => void
}) {
  const store = useStore()
  const shell = useShell()
  const { t } = useAiwsText()
  const theme = useContext(ThemeContext)
  const camera = usePicture(layout.nav.some(link => link.icon === 'photos') ? artId(theme, 'camera') : undefined)
  const map = usePicture(layout.nav.some(link => link.icon === 'route') ? artId(theme, 'map') : undefined)
  const entries = {
    itinerary: [CalendarDays, t('aiworkspace.canvas.reading.itinerary')], route: [Map, t('aiworkspace.canvas.reading.route')],
    bookings: [Ticket, t('aiworkspace.scene.trip.bookings')], notes: [FileText, t('aiworkspace.canvas.reading.notes')],
    photos: [Camera, t('aiworkspace.scene.trip.photos')],
  } as const
  return <nav className="aiws-reading-nav" aria-label={t('aiworkspace.canvas.reading.pages')}>
    {layout.nav.map((item, index) => {
      const name = item.icon
      const [Icon, label] = name && Object.hasOwn(entries, name) ? entries[name as keyof typeof entries] : [BookOpen, item.label]
      const next = item.target?.entity_id ?? null
      const sticker = name === 'photos' ? camera : name === 'route' ? map : undefined
      const active = id === item.entity_id && target === next
      return <button type="button" key={index} aria-current={active ? 'page' : undefined} data-testid={'aiws-read-' + (item.icon || index)}
        onClick={() => {
          readingTarget(store, item.entity_id, next)
          if (store.userState.get(readingKey(item.entity_id)) === false) store.userState.set(readingKey(item.entity_id), true)
          if (item.entity_id !== id) shell.selectSurface(item.entity_id)
        }}>{sticker ? <i aria-hidden="true" style={{ backgroundImage: sticker }}/> : <Icon size={17}/>}<span>{label}</span></button>
    })}
    {customize && <button type="button" data-testid="aiws-reading-style" title={t('aiworkspace.canvas.reading.style')} aria-label={t('aiworkspace.canvas.reading.style')} onClick={customize}><Palette size={17}/></button>}
    {change && <button type="button" data-testid="aiws-reading-canvas" title={t('aiworkspace.canvas.reading.canvas')} aria-label={t('aiworkspace.canvas.reading.canvas')} onClick={change}>
      <LayoutDashboard size={17}/><span>{t('aiworkspace.canvas.reading.canvas')}</span></button>}
  </nav>
}

function ReadingBlock({ item, mode }: { item: EntityEnvelope; mode: CanvasMode }) {
  const { phone } = useShell()
  const theme = useContext(ThemeContext)
  const id = item.entity_id
  const data = item.view_type === 'table' || item.view_type === 'directory'
  return <section className="aiws-read-block" data-cell-id={id} data-view={item.view_type ?? item.kind} style={blockStyle(theme, item.kind ?? '', item.config)}>
    {item.type_id === 'buckyos.cell'
      ? <BlockHost cellId={id} mode={phone && data ? 'edit' : mode} view="canvas" editorActive={data}/>
      : <DataFlow containerId={id} mode={mode} height={item.kind === 'params' ? 60 : undefined}/>}
    {item.kind === 'map' && <Postcard/>}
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
  const hasTable = body.some(item => item.view_type === 'table')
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
            return !phone || !hasTable || item.kind !== 'map' || !layout.nav.some(link => link.target?.entity_id === item.entity_id)
          })
          return shown.length ? <div className="aiws-read-region" data-layout={shown.length > 1 ? kind : 'single'} key={i}>
            {shown.map(item => <ReadingBlock key={item.entity_id} item={item} mode={mode}/>)}
          </div> : null
        })}
      </div>
    </div>
  </ReadingContext.Provider>
}
