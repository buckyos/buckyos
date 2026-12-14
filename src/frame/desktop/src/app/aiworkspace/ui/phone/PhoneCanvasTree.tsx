import { useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from 'react'
import { ChevronDown, ChevronRight, Group, Heading1, Heading2, Heading3, Search, Square, X } from 'lucide-react'
import type { EntityEnvelope } from '../../api/types'
import { useOutlineVersion, useStore } from '../../state/hooks'
import type { OutlineModel } from '../../state/outline'
import { useAiwsText } from '../../useAiwsText'
import { blockRegistry } from '../blocks/registry'
import { ENTRY_ICONS } from '../canvas/catalog'
import type { Laid } from '../canvas/layout'
import { controlRegistry } from '../controls/registry'
import { usePickerList } from '../surfaces/usePickerList'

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

export function PhoneCanvasTree({ main, layout, hidden, floating, selected, locate, onClose }: CanvasNavigation & { onClose: () => void }) {
  const store = useStore()
  const version = useOutlineVersion()
  const { t, num } = useAiwsText()
  const [query, setQuery] = useState('')
  const [folded, setFolded] = useState(new Set<string>())
  const page = usePageItems(main, !layout, version)
  const items = useMemo(() => {
    void version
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
      return { key, id, label, icon, type, depth, target, search, heading, path, branch: all[index + 1]?.depth > depth }
    })
  }, [version, layout, hidden, page, floating, store, t])
  const term = query.trim().toLowerCase()
  const rows = useMemo(() => {
    if (term) return items.filter(item => item.search.includes(term))
    let hideBelow = Infinity
    return items.filter(item => {
      if (item.depth > hideBelow) return false
      hideBelow = folded.has(item.key) ? item.depth : Infinity
      return true
    })
  }, [items, folded, term])
  const { listRef: scroller, virtualizer: list } = usePickerList(rows.length, () => 52)
  const [current, setCurrent] = useState<string>()
  const revealed = useRef(false)
  useEffect(() => {
    if (revealed.current || !rows.length || term) return
    const frame = requestAnimationFrame(() => {
      revealed.current = true
      let index = rows.findIndex(row => selected.has(row.id))
      if (!layout && page.length) {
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
  }, [rows, layout, page, selected, term, list])
  const toggle = (key: string) => {
    const next = new Set(folded)
    if (next.has(key)) next.delete(key)
    else next.add(key)
    setFolded(next)
  }
  const jump = (row: typeof rows[number]) => {
    onClose()
    locate(row.id, row.target)
  }
  const title = t(layout ? 'aiworkspace.phone.objects' : 'aiworkspace.phone.contents')
  const search = t('aiworkspace.phone.findBlock')
  return (
    <nav className="aiws-popover aiws-phone-tree" aria-label={title} data-testid="aiws-phone-tree">
      <div className="aiws-phone-tree-head">
        <b>{title}</b><span className="aiws-muted">{num(term ? rows.length : items.length)}</span>
        <button type="button" aria-label={t('aiworkspace.common.close')} onClick={onClose}><X size={20} /></button>
      </div>
      <label className="aiws-search">
        <Search size={17} aria-hidden="true" />
        <input type="search" enterKeyHint="search" aria-label={search} placeholder={search} value={query} data-testid="aiws-phone-tree-search"
          onChange={event => { setQuery(event.target.value); list.scrollToOffset(0) }}
          onKeyDown={event => { if (event.key === 'Enter' && !event.nativeEvent.isComposing && term && rows.length) jump(rows[0]) }} />
      </label>
      <div className="aiws-phone-tree-list" ref={scroller}>
        {!rows.length && <div className="aiws-muted" role="status">{t(term ? 'aiworkspace.datamode.noMatch' : 'aiworkspace.canvas.flow.empty')}</div>}
        <div style={{ height: list.getTotalSize(), position: 'relative' }}>
          {list.getVirtualItems().map(item => {
            const row = rows[item.index]
            const Icon = row.icon
            const active = layout ? selected.has(row.id) : current === row.key
            const closed = folded.has(row.key)
            return (
              <div key={row.key} className="aiws-phone-tree-row" data-depth={row.depth} data-current={active || undefined}
                style={{ top: item.start, height: item.size, paddingInlineStart: term ? 0 : Math.min(row.depth, 6) * 14 }}>
                <button type="button" data-testid={'aiws-phone-object-' + row.key} aria-current={active ? 'location' : undefined}
                  title={row.type} data-strong={row.branch || !!row.heading || undefined} onClick={() => jump(row)}>
                  <Icon size={17} aria-hidden="true" />
                  <span>{row.label}{term && row.path && <small aria-hidden="true">{row.path}</small>}</span>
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
