import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type RefObject } from 'react'
import { ArrowLeft, Bookmark, CalendarClock, CalendarDays, Check, ChevronDown, ChevronRight, GitBranch, Group, Heading1, Heading2, Heading3, Heart, ListTree, MapPin, Route, Search, Square, UserRound, X } from 'lucide-react'
import type { EntityEnvelope } from '../../api/types'
import { useOutlineVersion, useStore } from '../../state/hooks'
import type { OutlineModel } from '../../state/outline'
import { useAiwsText } from '../../useAiwsText'
import { blockRegistry } from '../blocks/registry'
import { useCanvasOutline } from '../canvas/canvasOutline'
import { ENTRY_ICONS } from '../canvas/catalog'
import type { Laid } from '../canvas/layout'
import { placeIcons } from '../controls/map/placeIcons'
import { controlRegistry } from '../controls/registry'
import { usePickerList } from '../surfaces/usePickerList'
import { OutlineImage } from './OutlineImage'
import { usePhoneViewport } from './titleRow'

export interface CanvasNavigation {
  main: RefObject<HTMLElement | null>
  layout: ReadonlyMap<string, Laid> | null
  hidden?: ReadonlySet<string>
  floating: readonly EntityEnvelope[]
  selected: ReadonlySet<string>
  locate: (id: string, target?: HTMLElement) => void
}

interface Item {
  entity: EntityEnvelope
  depth: number
  target?: HTMLElement
  text?: string
  heading?: number
}

function pageItems(page: HTMLElement, outline: OutlineModel) {
  const items: Item[] = []
  const walk = (parent: HTMLElement, depth: number) => {
    const levels: number[] = []
    for (const block of parent.querySelectorAll<HTMLElement>(':scope > [data-flow-item][data-cell-id], :scope > .aiws-read-region > .aiws-read-block')) {
      const entity = outline.get(block.dataset.cellId ?? '')
      if (!entity || entity.deleted) continue
      const prose = entity.view_type === 'richtext' ? block.querySelector('.aiws-prose') : null
      const headings = prose ? [...prose.querySelectorAll<HTMLElement>(':scope > :is(h1,h2,h3)')].filter(h => h.textContent.trim()) : []
      if (!headings.length || headings[0] !== prose?.firstElementChild) {
        const text = prose?.firstElementChild?.textContent.trim().slice(0, 120)
        items.push({ entity, depth: depth + levels.length, target: block, text })
      }
      for (const target of headings) {
        const heading = Number(target.tagName[1])
        while (levels.length && levels[levels.length - 1] >= heading) levels.pop()
        items.push({ entity, depth: depth + levels.length, target, text: target.textContent.trim(), heading })
        levels.push(heading)
      }
      if (block.dataset.flowItem === 'group') walk(block, depth + levels.length + 1)
    }
  }
  walk(page, 0)
  return items
}

function usePageItems(main: CanvasNavigation['main'], enabled: boolean, version: number) {
  const store = useStore()
  const [items, setItems] = useState<Item[]>([])
  useLayoutEffect(() => {
    if (!enabled) return
    const page = main.current?.querySelector<HTMLElement>('.aiws-flow, .aiws-read-page')
    if (!page) return
    let frame = 0
    const update = () => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => setItems(pageItems(page, store.outline)))
    }
    update()
    const observer = new MutationObserver(changes => {
      if (changes.some(({ target }) => {
        const el = target instanceof Element ? target : target.parentElement
        return el === page || el?.matches('.aiws-read-region, [data-flow-item="group"]') ||
          el?.closest('.aiws-prose, [data-view="richtext"]')
      })) update()
    })
    observer.observe(page, { childList: true, characterData: true, subtree: true })
    return () => { observer.disconnect(); cancelAnimationFrame(frame) }
  }, [enabled, main, store, version])
  return items
}

const headingIcons = [Heading1, Heading2, Heading3]
const badgeIcons = new Map([...placeIcons, ['branch', GitBranch], ['bookmark', Bookmark]])

export function PhoneCanvasTree({ main, layout, hidden, floating, selected, locate, onClose }: CanvasNavigation & { onClose: () => void }) {
  const store = useStore()
  const version = useOutlineVersion()
  const { t, num } = useAiwsText()
  const [query, setQuery] = useState('')
  const [folded, setFolded] = useState(new Set<string>())
  const outline = useCanvasOutline()
  const [objects, setObjects] = useState(false)
  const custom = objects && outline?.controls ? null : outline
  const controls = custom?.controls
  const drawer = usePhoneViewport(!!controls?.search)
  const [choice, setChoice] = useState('')
  const tabs = custom?.tabs
  const tab = tabs?.find(item => item.id === choice) ?? tabs?.[0]
  const tabbed = !!tabs && tabs.length > 1
  const panelId = useId()
  const offsets = useRef(new Map<string, number>())
  const page = usePageItems(main, !layout && !custom, version)
  const items = useMemo(() => {
    void version
    if (tab) return tab.rows.map(node => ({
      key: node.id, id: node.id, label: node.title, icon: node.icon === 'calendar' ? CalendarClock : Route,
      type: node.title, depth: node.depth, target: undefined, heading: undefined,
      search: [node.title, node.subtitle, ...(node.lines ?? []), controls?.searchText?.[node.id]].join(' ').toLowerCase(), path: '', branch: node.branch, node,
    }))
    const all: Item[] = []
    if (layout) {
      for (const { entity, depth, backing, band } of layout.values()) {
        if (!backing && !band && !hidden?.has(entity.entity_id)) all.push({ entity, depth })
      }
    } else all.push(...page)
    for (const entity of floating) if (!layout?.has(entity.entity_id)) all.push({ entity, depth: 0 })
    const trail: string[] = []
    return all.map(({ entity, depth, target, text, heading }, index) => {
      const id = entity.entity_id
      const kind = entity.view_type ?? entity.kind ?? ''
      const def = entity.view_type ? blockRegistry.get(kind) : controlRegistry.get(kind)
      const source = store.outline.get(entity.source_id ?? entity.def_id ?? '')
      const type = def?.title || (kind === 'group' ? t('aiworkspace.canvas.group') : kind)
      const label = (heading && text) || entity.title?.trim() || text || entity.name || source?.title || source?.name || type || t('aiworkspace.phone.untitled')
      const icon = heading ? headingIcons[heading - 1] : def?.icon ?? ENTRY_ICONS[kind] ?? (kind === 'group' ? Group : Square)
      const search = [label, text, entity.title, entity.name, type, kind, id].join(' ').toLowerCase()
      const key = heading ? id + '/' + (target?.dataset.blockId || index) : id
      trail.length = depth
      const path = trail.join(' / ')
      trail.push(label)
      return { key, id, label, icon, type, depth, target, search, heading, path, node: undefined, branch: all[index + 1]?.depth > depth }
    })
  }, [version, layout, hidden, page, floating, store, t, tab, controls])
  const term = custom && !controls?.search ? '' : query.trim().toLowerCase()
  const filters = useMemo(() => {
    const saved = tab && custom?.selections.get(tab.id)
    return tab?.filters.map(({ options }, index) => options.find(option => option.id === saved?.[index])?.id ?? '') ?? []
  }, [custom, tab])
  const filtered = filters.some(Boolean)
  const rows = useMemo(() => {
    if (term) return items.filter(item => item.search.includes(term))
    let hideBelow = Infinity
    return items.filter(item => {
      if (item.depth > hideBelow) return false
      hideBelow = folded.has(item.key) ? item.depth : Infinity
      return !filtered || filters.every(id => !id || item.node?.tags?.includes(id))
    })
  }, [items, folded, term, filters, filtered])
  const getItemKey = useCallback((i: number) => rows[i].key, [rows])
  const { listRef: scroller, virtualizer: list } = usePickerList(rows.length, i => {
    const node = rows[i].node
    return controls ? 66 : node?.mediaCard ? 116 : node?.image || node?.lines ? 108 : custom ? 46 : 52
  }, getItemKey)
  const [current, setCurrent] = useState<string>()
  const revealed = useRef<string | null | undefined>(undefined)
  const tabId = tab?.id ?? null
  useEffect(() => {
    if (revealed.current === tabId || term || (!rows.length && !tabbed)) return
    const frame = requestAnimationFrame(() => {
      revealed.current = tabId
      if (tabId !== null) {
        const saved = offsets.current.get(tabId)
        list.scrollToOffset(saved ?? 0)
        if (saved != null) return
      }
      let index = rows.findIndex(row => row.node ? row.node.selected : selected.has(row.id))
      if (!custom && !layout && page.length) {
        const host = page[0].target?.closest<HTMLElement>('.aiws-reading, .aiws-flow-host')
        if (!host) return
        const top = host.getBoundingClientRect().top + parseFloat(getComputedStyle(host).scrollPaddingTop) + 2
        const visible = rows.findLastIndex(row => row.target && row.target.getBoundingClientRect().top <= top)
        index = Math.max(visible, 0)
      }
      if (index >= 0) {
        setCurrent(rows[index].key)
        list.scrollToIndex(index, { align: 'auto' })
      }
    })
    return () => cancelAnimationFrame(frame)
  }, [rows, layout, page, selected, term, list, custom, tabId, tabbed])
  const choose = (id: string) => {
    if (!tab || tab.id === id) return
    offsets.current.set(tab.id, scroller.current?.scrollTop ?? 0)
    setChoice(id)
  }
  const filter = (index: number, value: string) => {
    if (!tab || filters[index] === value) return
    custom?.filter(tab.id, filters.with(index, value))
    list.scrollToOffset(0)
  }
  const toggle = (key: string) => {
    const next = new Set(folded)
    if (next.has(key)) next.delete(key)
    else next.add(key)
    setFolded(next)
  }
  const jump = (row: typeof rows[number]) => {
    onClose()
    if (custom) custom.activate(row.id)
    else locate(row.id, row.target)
  }
  const treeTitle = t(layout || outline?.controls ? 'aiworkspace.phone.objects' : 'aiworkspace.phone.contents')
  const title = custom?.title || treeTitle
  const search = controls?.search || t('aiworkspace.phone.findBlock')
  const change = (run: () => void) => { run(); list.scrollToOffset(0) }
  const group = controls?.group
  const clear = controls?.clear
  return (
    <nav ref={drawer} className="aiws-popover aiws-phone-tree" aria-label={title} data-testid="aiws-phone-tree"
      data-custom={!!custom || undefined} data-controlled={!!controls || undefined}>
      <div className="aiws-phone-tree-head">
        {tabbed ? (
          <div className="aiws-phone-tree-tabs" role="tablist" aria-label={title}>
            {tabs.map((item, index) => (
              <button type="button" key={item.id} role="tab" aria-selected={tab === item} aria-controls={panelId}
                data-testid={item.id ? 'aiws-phone-tab-' + item.id : undefined} tabIndex={tab === item ? 0 : -1}
                onClick={() => choose(item.id)}
                onKeyDown={event => {
                  const next = event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1
                    : event.key === 'ArrowLeft' ? (index + tabs.length - 1) % tabs.length
                      : event.key === 'ArrowRight' ? (index + 1) % tabs.length : -1
                  if (next < 0) return
                  event.preventDefault()
                  event.stopPropagation()
                  choose(tabs[next].id)
                  event.currentTarget.parentElement?.querySelectorAll('button')[next].focus()
                }}>{item.title || title}</button>
            ))}
          </div>
        ) : <b>{title}</b>}
        {!custom && <span className="aiws-muted">{num(term ? rows.length : items.length)}</span>}
        {outline?.controls && <button type="button" data-testid="aiws-phone-tree-objects"
          aria-label={objects ? outline.title : treeTitle} title={objects ? outline.title : treeTitle}
          onClick={() => { setObjects(!objects); setQuery(''); setFolded(new Set()); setChoice('') }}>
          {objects ? <ArrowLeft size={20} /> : <ListTree size={20} />}
        </button>}
        <button type="button" aria-label={t('aiworkspace.common.close')} onClick={onClose}><X size={20} /></button>
      </div>
      {controls && (group || !!controls.filters?.length || controls.summary || clear) && <div className="aiws-outline-controls">
        {group && <div className="aiws-outline-group" role="group" aria-label={t('aiworkspace.canvas.group')}>
          {group.options.map(option => (
            <button key={option.id} type="button" aria-pressed={group.value === option.id} data-testid={'aiws-outline-group-' + option.id}
              onClick={() => { if (option.id !== group.value) change(() => group.change(option.id)) }}>
              {option.icon === 'calendar' && <CalendarDays aria-hidden="true" size={16} />}
              {option.icon === 'place' && <MapPin aria-hidden="true" size={16} />}
              {option.title}
            </button>
          ))}
        </div>}
        {!!controls.filters?.length && <div className="aiws-outline-filters">
          {controls.filters.map(filter => (
            <button key={filter.id} type="button" aria-pressed={filter.active} data-testid={'aiws-outline-filter-' + filter.id}
              onClick={() => change(filter.toggle)}>
              {filter.icon === 'heart' && <Heart size={16} aria-hidden="true" />}
              {filter.icon === 'user' && <UserRound size={16} aria-hidden="true" />}
              {filter.title}
            </button>
          ))}
        </div>}
        {(controls.summary || clear) && <div className="aiws-outline-summary">
          <span aria-live="polite">{controls.summary}</span>
          {clear && <button type="button" data-testid="aiws-outline-clear"
            onClick={() => change(clear.run)}>{clear.title}</button>}
        </div>}
      </div>}
      {tab && filters.length > 0 && <div className="aiws-phone-tree-filters">
        {tab.filters.map(({ title, options }, index) => index === 0 ? (
          <div className="aiws-phone-tree-chips" key={index} role="group" aria-label={title}>
            {[{ id: '', title }, ...options].map(option => (
              <button type="button" key={option.id} aria-pressed={filters[index] === option.id}
                onClick={() => filter(index, option.id)}>{option.title}</button>
            ))}
          </div>
        ) : (
          <label key={index} className="aiws-phone-tree-select">
            <select aria-label={title} value={filters[index]} data-active={!!filters[index] || undefined}
              onChange={event => filter(index, event.target.value)}>
              <option value="">{title}</option>
              {options.map(option => <option key={option.id} value={option.id}>{option.title}</option>)}
            </select>
            <ChevronDown size={15} aria-hidden="true" />
          </label>
        ))}
      </div>}
      {(!custom || controls?.search) && <label className="aiws-search">
        <Search size={17} aria-hidden="true" />
        <input type="search" enterKeyHint="search" aria-label={search} placeholder={search} value={query} data-testid="aiws-phone-tree-search"
          onChange={event => { setQuery(event.target.value); list.scrollToOffset(0) }}
          onKeyDown={event => { if (event.key === 'Enter' && event.isTrusted && !event.nativeEvent.isComposing && term && rows.length && !rows[0].node?.disabled) jump(rows[0]) }} />
      </label>}
      <div className="aiws-phone-tree-list" ref={scroller} id={panelId} role={tabbed ? 'tabpanel' : undefined}
        aria-label={tabbed ? tab?.title || title : undefined}>
        {!rows.length && <div className="aiws-muted" role="status">{term || filtered
          ? t('aiworkspace.datamode.noMatch') : tab?.empty || t('aiworkspace.canvas.flow.empty')}</div>}
        <div style={{ height: list.getTotalSize(), position: 'relative' }}>
          {list.getVirtualItems().map(item => {
            const row = rows[item.index]
            const Icon = row.icon
            const node = row.node
            const numbered = /^\d+$/.test(node?.badge ?? '')
            const active = node ? node.selected : layout ? selected.has(row.id) : current === row.key
            const closed = folded.has(row.key)
            const heading = <>
              {(!node || node.icon) && <Icon size={17} aria-hidden="true" />}
              {node && (node.badge || node.color) && <b className="aiws-phone-badge" data-number={numbered || undefined}
                style={numbered || !node.badge ? { backgroundColor: node.color } : { borderColor: node.color }}>{node.badge}</b>}
              {node?.lines ? <strong>{node.title}</strong>
                : <span>{row.label}{term && row.path && <small aria-hidden="true">{row.path}</small>}</span>}
              {node?.subtitle && <small>{node.subtitle}</small>}
              {node && active && <Check size={18} aria-hidden="true" />}
            </>
            return (
              <div key={row.key} className="aiws-phone-tree-row" data-depth={row.depth} data-current={active || undefined}
                data-index={node?.mediaCard ? item.index : undefined} ref={node?.mediaCard ? list.measureElement : undefined}
                style={{ top: item.start, height: node?.mediaCard ? undefined : item.size, paddingInlineStart: term ? 0 : Math.min(row.depth, 6) * 14 }}>
                <button type="button" data-testid={(node ? 'aiws-phone-outline-' : 'aiws-phone-object-') + row.key} aria-current={active ? 'location' : undefined}
                  title={row.type} data-card={!controls && !!(node?.lines || node?.image) || undefined} data-photo={!controls && !!node?.image || undefined}
                  data-media={node?.mediaCard || undefined}
                  data-strong={row.branch || !!row.heading || !!node && !row.depth || undefined} disabled={node?.disabled}
                  aria-label={node?.image && !controls ? [node.title, ...(node.badges ?? []).map(badge => badge.label), ...(node.lines ?? []), node.subtitle,
                    ...(node.labels ?? []), ...(node.marks ?? []).map(mark => mark.label)].filter(Boolean).join(' · ') : undefined}
                  onClick={event => { if (!node || event.isTrusted) jump(row) }}>
                  {controls && node ? <>
                    {node.color && <i className="aiws-wall-swatch" aria-hidden="true" style={{ backgroundColor: node.color }} />}
                    {node.image && <span className="aiws-phone-card-photo" aria-hidden="true"><OutlineImage image={node.image} /></span>}
                    <span>{node.title}{node.subtitle && <small>{node.subtitle}</small>}</span>
                    {node.badge && <small>{node.badge}</small>}
                    {active ? <Check size={18} aria-hidden="true" /> : node.badge && <ChevronRight size={16} aria-hidden="true" />}
                  </> : node?.image ? <>
                    <span className="aiws-phone-card-photo" aria-hidden="true"><OutlineImage image={node.image} /></span>
                    {!!node.marks?.length && <span className="aiws-phone-card-marks">
                      {node.marks.slice(0, 5).map((mark, index) => <b className="aiws-phone-card-mark" key={index}
                        style={{ backgroundColor: mark.color }}>{mark.label}</b>)}
                      {node.marks.length > 5 && <b className="aiws-phone-card-mark">+{num(node.marks.length - 5)}</b>}
                    </span>}
                    {!!node.badges?.length && <span className="aiws-phone-card-badges" aria-hidden="true">
                      {node.badges.map(({ label, icon }, i) => {
                        const BadgeIcon = badgeIcons.get(icon)
                        return <b key={i} title={label}>{BadgeIcon ? <BadgeIcon size={15} /> : label}</b>
                      })}
                    </span>}
                    <span className="aiws-phone-card-caption">
                      <strong>{node.title}</strong>
                      {node.mediaCard ? <>
                        {node.lines?.map((line, i) => <small key={i}>{line}</small>)}
                        {node.subtitle && <span>{node.subtitle}</span>}
                        {!!node.labels?.length && <span className="aiws-phone-card-labels">
                          {node.labels.map((label, i) => <bdi key={i}>{label}</bdi>)}
                        </span>}
                      </> : (node.lines?.[0] || node.subtitle) && <small>{node.lines?.[0] || node.subtitle}</small>}
                    </span>
                  </> : node?.lines ? <>
                    <span className="aiws-phone-card-head">{heading}</span>
                    {node.lines.map((line, i) => <small key={i}>{line}</small>)}
                  </> : heading}
                </button>
                {row.branch && !term &&
                  <button type="button" aria-expanded={!closed} aria-label={t(closed ? 'aiworkspace.surfaces.expand' : 'aiworkspace.surfaces.collapse', { name: row.label })}
                    onClick={() => toggle(row.key)}>{closed ? <ChevronRight size={17} /> : <ChevronDown size={17} />}</button>}
              </div>
            )
          })}
        </div>
      </div>
    </nav>
  )
}
