import { useCallback, useContext, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react'
import { Ellipsis, ListTree, Maximize2, Plus, Undo2, X } from 'lucide-react'
import { wallLayout } from '@controls/stickyNoteWall'
import type { EntityEnvelope } from '../../../api/types'
import { useLoad, useOutlineVersion, useStore, useUserState, useVersion, type AnnotationMark } from '../../../state/hooks'
import { useAiwsText } from '../../../useAiwsText'
import { CanvasOutlineContext, type OutlineControls } from '../../canvas/canvasOutline'
import { canFill, FullscreenInsets, showFullscreen } from '../../canvas/fullscreen'
import { photoLabels } from '../../directory/photos'
import '../../directory/mobileAlbum.css'
import { WallNoteCard } from '../../notes/Card'
import { paperLook, useLooks } from '../../notes/useLooks'
import { atTarget, authorName, getNotes, markOf, tally } from '../../notes/model'
import { writableWall } from '../../notes/placement'
import { usePeople } from '../../people'
import { MenuButton, type MenuItem } from '../../shell/popover'
import type { ControlBodyProps } from '../registry'
import { WallContext } from './context'
import { useWallDrag } from './drag'
import { commitWall, movable, pinOp, restoreOps } from './moves'
import './wall.css'

function useThreads(cells: EntityEnvelope[]) {
  const store = useStore()
  const version = useVersion('any')
  const ids = JSON.stringify([...new Set(cells.map(c => c.source_id!))].sort())
  const load = useCallback(async () => {
    const targets: string[] = JSON.parse(ids)
    const byParent = new Map<string, AnnotationMark[]>()
    const notes = await getNotes(store, targets)
    for (let i = 0; i < targets.length; i += 1000) {
      const replies = await store.session.listAnnotations({ target_ids: targets.slice(i, i + 1000) })
      for (const reply of replies) {
        const mark = markOf(reply)
        const key = mark.payload.target?.entity_id
        if (!key) continue
        if (!byParent.has(key)) byParent.set(key, [])
        byParent.get(key)!.push(mark)
      }
    }
    return new Map(notes.filter(n => n.payload.kind === 'note').map(note => [
      note.entityId, { note, replies: atTarget(byParent.get(note.entityId) ?? [], note.entityId) },
    ]))
  }, [ids, store])
  return useLoad(load, version)
}

export function StickyNoteWall({ containerId: id, size, mode, active, host, phone }: ControlBodyProps) {
  const store = useStore()
  const version = useOutlineVersion()
  const bridge = useContext(WallContext)
  const canvas = useContext(CanvasOutlineContext)
  const insets = useContext(FullscreenInsets)
  const print = mode === 'print'
  const full = host === 'page' && bridge?.fullscreen === id
  const { t, dateTime } = useAiwsText()
  const people = usePeople()
  const { looks } = useLooks()
  const wall = store.outline.get(id)
  const cells = store.outline.childrenOf(id).filter(c => {
    if (c.view_type !== 'note' || !c.source_id) return false
    const source = store.outline.get(c.source_id)
    return print || (source && !source.deleted && c.capabilities.includes('read') && source.capabilities.includes('read'))
  })
  const { data, loading, error } = useThreads(cells)
  const surface = bridge?.surfaceId ?? ''
  const canEdit = active && !print && !!bridge?.canArrange && writableWall(store, id, surface)
  const canPost = canEdit && bridge?.canPost
  const canMove = (cell: EntityEnvelope) => canEdit && movable(cell)
  const scroll = useRef<HTMLDivElement>(null)
  const [directory, setDirectory] = useState(false)
  const [query, search] = useState('')
  const [front, bringForward] = useState<string>()
  const [undo, setUndo] = useState<ReturnType<typeof store.undo.snapshot>['undo'][number]>()
  const history = useSyncExternalStore(store.undo.subscribe, store.undo.snapshot)
  const pref = 'block:' + id + '/wall'
  const material = useUserState<string>(pref) ?? 'cork'
  const right = insets.right + (full && size.h <= 460 && size.w >= 650 ? 80 : 0)
  const width = Math.max(1, size.w - insets.left - right)
  const { nodes, bounds } = wallLayout(cells, width)
  const widths = bridge?.widths
  useLayoutEffect(() => {
    widths?.set(id, width)
    return () => { widths?.delete(id) }
  }, [widths, width, id])
  const locate = useCallback((key: string) => {
    const box = scroll.current
    const item = box?.querySelector<HTMLElement>('[data-wall-cell="' + CSS.escape(key) + '"]')
    if (!box || !item) return
    setDirectory(false)
    bringForward(key)
    box.scrollTop = item.offsetParent instanceof HTMLElement
      ? item.offsetParent.offsetTop + item.offsetTop - (box.clientHeight - item.clientHeight) / 2 : item.offsetTop
    item.focus({ preventScroll: true })
  }, [])
  const request = bridge?.locate
  const last = useRef<typeof request>(undefined)
  useLayoutEffect(() => {
    if (!request || last.current === request || !data?.has(store.outline.get(request.cell)?.source_id ?? '') || store.outline.get(request.cell)?.parent_id !== id) return
    last.current = request
    locate(request.cell)
  }, [store, request, data, version, locate, id])
  useEffect(() => {
    if (!front) return
    const timer = window.setTimeout(() => bringForward(undefined), 3200)
    return () => window.clearTimeout(timer)
  }, [front])
  useEffect(() => {
    if (!undo) return
    const timer = window.setTimeout(() => setUndo(undefined), 6500)
    return () => window.clearTimeout(timer)
  }, [undo])
  const change = async (label: string, build: Parameters<typeof commitWall>[3]) => {
    bringForward(undefined)
    if (await commitWall(store, id, label, build)) setUndo(store.undo.snapshot().undo.at(-1))
  }
  const pin = (cell: EntityEnvelope, point: { x: number; y: number }) =>
    void change(t('aiworkspace.canvas.wall.pin'), () => [pinOp(store, cell, width, point)])
  const preview = useWallDrag(scroll, width, canEdit, key => {
    const cell = store.outline.get(key)
    return cell?.parent_id === id && canMove(cell) ? cell : undefined
  }, pin)
  const rows = cells.flatMap(cell => {
    const thread = data?.get(cell.source_id!)
    const pos = nodes.get(cell.entity_id)
    if (!thread || !pos) return []
    const { note } = thread
    const replies = thread.replies.filter(r => {
      const entry = store.outline.get(r.entityId)
      return entry && !entry.deleted && entry.capabilities.includes('read')
    })
    const { messages } = tally(note.payload.poll, replies)
    const { body, style } = note.payload
    const author = authorName(people, note)
    const when = note.envelope.created_at
    const { bg: color } = paperLook(looks, style, true)
    const title = body?.trim().split('\n')[0].slice(0, 120) || t('aiworkspace.blocks.note.image')
    const subtitle = [author, when && dateTime(when), t('aiworkspace.blocks.note.replies', { count: messages })].filter(Boolean).join(' · ')
    const text = [title, author, body, ...replies.flatMap(r => r.payload.body ? [r.payload.body, authorName(people, r)] : [])].join(' ')
    return [{ cell, pos, note, replies, text, node: { id: cell.entity_id, title, subtitle, color, badge: pos.pinned ? t('aiworkspace.blocks.note.fixed') : '', selected: front === cell.entity_id } }]
  })
  const pinned = rows.filter(row => row.pos.pinned && canMove(row.cell)).map(row => row.cell)
  const menu: MenuItem[] = [
    { id: 'wall-background', label: t(photoLabels.background), items: ['cork', 'linen', 'slate'].map(name => ({
      id: 'wall-' + name, label: t(photoLabels[name]), checked: name === material,
      run: () => { store.userState.set(pref, name); void store.userState.flush(pref) },
    })) },
  ]
  if (canEdit) menu.push({ id: 'wall-existing', label: t('aiworkspace.blocks.note.existing'), run: () => bridge?.reuse(id) })
  if (pinned.length) menu.push({ id: 'wall-reset', label: t('aiworkspace.canvas.wall.reset'),
    run: () => void change(t('aiworkspace.canvas.wall.reset'), () => restoreOps(store, id, pinned, width)) })
  const title = t('aiworkspace.canvas.wall.outline')
  const placeholder = t('aiworkspace.canvas.wall.search')
  const empty = t('aiworkspace.canvas.wall.empty')
  const outline = { title, empty, nodes: rows.map(row => row.node) }
  const controls: OutlineControls = { menu, search: placeholder, searchText: Object.fromEntries(rows.map(row => [row.node.id, row.text])) }
  const registration = JSON.stringify([outline, controls, width, version])
  const latest = useRef({ outline, controls })
  useLayoutEffect(() => { latest.current = { outline, controls } })
  const primary = phone && full
  useLayoutEffect(() => {
    if (canvas && primary) return canvas.set(latest.current.outline, locate, undefined, latest.current.controls)
  }, [canvas, primary, registration, locate])
  const expand = wall && !full && canFill(store, wall, phone ? 'phone' : 'desktop')
  const bottom = full ? Math.max(insets.bottom, insets.toolbarBottom, 54) + 10 : 14
  const top = primary ? Math.max(insets.top, 54) + 15 : print ? 18 : 58
  const held = preview && nodes.get(preview.id)
  const total = Math.max(bounds.h, preview && held ? preview.point.y + held.h + 26 : 0)
  return <div className="aiws-note-wall" data-testid={'aiws-note-wall-' + id} data-print={print || undefined}
    data-print-pending={print && loading || undefined} data-held={held ? true : undefined}
    onPointerDown={e => e.stopPropagation()} onDoubleClick={e => e.stopPropagation()} onWheel={e => e.stopPropagation()}
    onContextMenu={e => { e.stopPropagation(); e.preventDefault() }}>
    <div className={'aiws-wall-scroll is-wall is-' + (print ? 'linen' : material)} ref={scroll} data-testid="aiws-wall-scroll"
      style={{ padding: top + 'px ' + right + 'px ' + (print ? 0 : bottom + 65) + 'px ' + insets.left + 'px' }}>
      <div className="aiws-wall-board" style={{ height: total }}>
        {held && <div className="aiws-wall-ghost" data-testid="aiws-wall-ghost" style={{ left: held.x, top: held.y, width: held.w, height: held.h }} />}
        {rows.map(({ cell, pos, note, replies }) => {
          const moving = preview?.id === cell.entity_id
          const point = moving ? preview.point : pos
          return <div key={cell.entity_id} className="aiws-wall-cell" data-wall-cell={cell.entity_id}
            data-testid={'aiws-wall-cell-' + cell.entity_id} data-pinned={pos.pinned} data-slot={cell.slot} data-movable={canMove(cell) || undefined}
            data-front={front === cell.entity_id || undefined} data-dragging={moving || undefined}
            tabIndex={print || !active ? undefined : 0} style={{ left: point.x, top: point.y, width: pos.w, height: pos.h }}
            onKeyDown={e => {
              if (e.target !== e.currentTarget) return
              if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); e.stopPropagation(); bridge?.discuss(cell); return }
              if (!e.key.startsWith('Arrow') || !canMove(cell)) return
              e.preventDefault()
              e.stopPropagation()
              const d = e.shiftKey ? 10 : 1
              pin(cell, { x: pos.x + (e.key === 'ArrowLeft' ? -d : e.key === 'ArrowRight' ? d : 0),
                y: pos.y + (e.key === 'ArrowUp' ? -d : e.key === 'ArrowDown' ? d : 0) })
            }}>
            <WallNoteCard note={note} replies={replies} pinned={pos.pinned} print={print} onOpen={reply => bridge?.discuss(cell, reply)}/>
          </div>
        })}
      </div>
      {!rows.length && !loading && !print && <div className="aiws-wall-empty" role="status">{error || empty}</div>}
    </div>
    {!print && !primary && <div className="aiws-note-wall-tools">
      <button type="button" aria-label={title} title={title} onClick={() => setDirectory(!directory)}><ListTree size={20}/></button>
      <MenuButton items={menu} label={t('aiworkspace.blockui.menu')} testId="aiws-wall-menu"><Ellipsis size={18}/></MenuButton>
      {expand && <button type="button" data-testid="aiws-wall-expand" aria-label={t('aiworkspace.float.primary')}
        onClick={() => showFullscreen(store, id, phone ? 'phone' : 'desktop')}><Maximize2 size={18}/></button>}
    </div>}
    {directory && !primary && <div className="aiws-wall-directory" onKeyDown={e => { e.stopPropagation(); if (e.key === 'Escape') setDirectory(false) }}>
      <header><input autoFocus type="search" aria-label={placeholder} placeholder={placeholder} value={query} onChange={e => search(e.target.value)}/>
        <button type="button" aria-label={t('aiworkspace.common.close')} onClick={() => setDirectory(false)}><X size={18}/></button></header>
      {rows.filter(r => r.text.toLowerCase().includes(query.trim().toLowerCase())).map(({ node }) =>
        <button key={node.id} type="button" onClick={() => locate(node.id)}><i className="aiws-wall-swatch" style={{ backgroundColor: node.color }}/>
          <span>{node.title}<small>{node.subtitle}</small></span>{node.badge}</button>)}
    </div>}
    {canPost && <button type="button" className="aiws-note-wall-add" data-testid="aiws-wall-add" aria-label={t('aiworkspace.blocks.note.start')}
      style={{ bottom, right: 16 + insets.right }} onClick={() => bridge?.compose(id)}><Plus size={31}/></button>}
    {undo && history.undo.at(-1) === undo && <button type="button" className="aiws-wall-undo" data-testid="aiws-wall-undo"
      style={{ bottom: bottom + 8 }} onClick={async () => {
        setUndo(undefined)
        await store.undo.undo()
        if (store.undo.snapshot().problem) store.notify('error', t('aiworkspace.canvas.wall.conflict'))
      }}><Undo2 size={17}/>{t('aiworkspace.canvas.tool.undo')}</button>}
  </div>
}
