import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react'
import { Plus, X } from 'lucide-react'
import { useMobileHeader, useWindowMenu } from '../../desktop/windows/MobileNavContext'
import { useI18n } from '../../i18n/provider'
import { useDesktopUIStore, useFormFactor } from '../../models/DesktopUIDataModel'
import { getBootIdentity, storedIdentity } from '../../sso/identity'
import type { AppContentLoaderProps } from '../types'
import { useTerminalDialogs } from './useTerminalDialogs'
import type { Tab } from './rpc'
import { TerminalWindow } from './store'
import { TerminalPane } from './TerminalPane'
import './terminal.css'

function title(tab: Tab, tabs: Tab[]) {
  const same = tabs.filter(peer => peer.device_id === tab.device_id)
  const suffix = same.length > 1 && !tab.title ? ' ' + (same.indexOf(tab) + 1) : ''
  const duplicate = tabs.some(peer => peer.name === tab.name && peer.device_id !== tab.device_id)
  return [tab.title, tab.name + suffix, duplicate && tab.device_id.slice(-8)].filter(Boolean).join(' · ')
}

export function TerminalAppPanel({ windowId }: AppContentLoaderProps) {
  const { t } = useI18n()
  const dialogs = useTerminalDialogs()
  const { isOpen, dismissTop } = dialogs
  const mobile = useFormFactor() === 'mobile'
  const desktop = useDesktopUIStore()
  const front = useSyncExternalStore(desktop.subscribe, () => {
    const windows = desktop.getSnapshot().runtime.windows
    const self = windows.find(item => item.id === windowId)
    return !!self && self.state !== 'minimized' && !windows.some(item => item.state !== 'minimized' && item.zIndex > self.zIndex)
  })
  const [store] = useState(() => new TerminalWindow())
  const { layout, notice, loading } = useSyncExternalStore(store.subscribe, store.snapshot)
  const selected = layout?.selected
  const tabs = layout?.tabs ?? []
  const current = tabs.find(item => item.id === selected)
  const label = (tab: Tab) => [title(tab, tabs), tab.kind === 'remote' && t('terminal.remote')].filter(Boolean).join(' · ')
  const root = useRef<HTMLDivElement>(null)
  const activeTab = useRef<HTMLDivElement>(null)
  const dragging = useRef<string | null>(null)

  useLayoutEffect(() => {
    if (isOpen && notice?.reason === 'forbidden') dismissTop()
  }, [isOpen, dismissTop, notice])

  useEffect(() => {
    const timer = window.setTimeout(store.connect, 0)
    const hide = () => store.disconnect(true, true)
    const offline = () => store.sessions.forEach(session => session.offline())
    const online = () => store.sessions.forEach(session => session.refresh())
    const restore = (event: PageTransitionEvent) => { if (event.persisted) store.connect() }
    const identity = (event: StorageEvent) => {
      if (event.key !== null && event.key !== 'buckyos.identity') return
      const before = getBootIdentity()
      const now = storedIdentity()
      if (now?.kind !== 'account' || before.kind !== 'account' || now.user_id !== before.user_id || now.zone_host !== before.zone_host) store.disconnect(true)
    }
    window.addEventListener('storage', identity)
    window.addEventListener('pagehide', hide)
    window.addEventListener('pageshow', restore)
    window.addEventListener('online', online)
    window.addEventListener('offline', offline)
    return () => {
      window.clearTimeout(timer)
      window.removeEventListener('storage', identity)
      window.removeEventListener('pagehide', hide)
      window.removeEventListener('pageshow', restore)
      window.removeEventListener('online', online)
      window.removeEventListener('offline', offline)
      store.disconnect()
    }
  }, [store])

  useLayoutEffect(() => {
    activeTab.current?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }, [selected, mobile])

  useLayoutEffect(() => {
    const node = root.current
    const viewport = window.visualViewport
    if (!node || !viewport || !mobile) return
    const resize = () => {
      const bottom = node.getBoundingClientRect().bottom
      node.style.paddingBottom = Math.max(0, bottom - viewport.offsetTop - viewport.height) + 'px'
    }
    resize()
    viewport.addEventListener('resize', resize)
    viewport.addEventListener('scroll', resize)
    return () => {
      viewport.removeEventListener('resize', resize)
      viewport.removeEventListener('scroll', resize)
      node.style.paddingBottom = ''
    }
  }, [mobile, front])

  const choose = () => void dialogs.choose(store)
  const select = (id: string) => {
    if (selected !== id) void store.mutate('select', { id })
    else root.current?.querySelector<HTMLElement>('.terminal-pane:not([hidden]) :is(textarea,input)')?.focus()
  }
  useMobileHeader(mobile ? {
    title: current ? title(current, tabs) : t('apps.terminal'),
    subtitle: current?.kind === 'remote' ? t('terminal.remote') : null,
    title_menu: layout ? [
      ...tabs.map(tab => ({ id: tab.id, label: label(tab), active: tab.id === selected })),
      { id: 'new', label: t('terminal.new'), icon: 'plus' },
    ] : [],
  } : null, event => {
    if (event.kind !== 'title' || !event.id) return
    if (event.id === 'new') choose()
    else select(event.id)
  })
  useWindowMenu(mobile && current ? [
    { id: 'new', label: t('terminal.new'), icon: 'plus' },
    { id: 'rename', label: t('terminal.rename'), icon: 'edit' },
    { id: 'close', label: t('terminal.close'), icon: 'close', danger: true },
  ] : [], id => {
    if (id === 'new') choose()
    if (id === 'rename' && current) void dialogs.rename(store, current)
    if (id === 'close' && current) void dialogs.close(store, current)
  })

  return <div className="terminal-window" ref={root} dir="ltr">
    {!mobile && !!tabs.length && <div className="terminal-bar">
      <div role="tablist" aria-label={t('terminal.tabs')} onWheel={event => {
        if (!event.deltaX) event.currentTarget.scrollLeft += event.deltaY
      }}>
        {tabs.map((tab, index) => <div key={tab.id} className="terminal-tab" ref={selected === tab.id ? activeTab : null}
          data-active={selected === tab.id} draggable onDragStart={event => {
            dragging.current = tab.id
            event.dataTransfer.effectAllowed = 'move'
            event.dataTransfer.setData('application/x-terminal-tab', tab.id)
          }} onDragOver={event => {
            if (dragging.current) event.preventDefault()
          }} onDragEnd={() => { dragging.current = null }} onDrop={event => {
            event.preventDefault()
            const ids = tabs.map(item => item.id)
            const from = ids.indexOf(dragging.current ?? '')
            dragging.current = null
            if (from === -1 || from === index) return
            ids.splice(index, 0, ...ids.splice(from, 1))
            void store.mutate('reorder', { ids })
          }}>
          <button role="tab" aria-selected={selected === tab.id} title={label(tab)}
            onClick={() => select(tab.id)} onDoubleClick={() => void dialogs.rename(store, tab)}>
            <span>{title(tab, tabs)}</span>{tab.kind === 'remote' && <small>{t('terminal.remote')}</small>}
          </button>
          <button className="terminal-x" aria-label={t('terminal.close') + ' · ' + label(tab)}
            onClick={() => void dialogs.close(store, tab)}><X size={14} /></button>
        </div>)}
      </div>
      <button className="terminal-plus" aria-label={t('terminal.new')} title={t('terminal.new')} onClick={choose}><Plus size={17} /></button>
    </div>}
    {notice && <div role="alert" className="terminal-status">
      <span>{t('terminal.error.' + notice.reason, t('terminal.error.unavailable'))}</span>
      {notice.retry && <button onClick={notice.retry}>{t('common.retry')}</button>}
      {layout && <button aria-label={t('common.close')} onClick={store.dismiss}><X size={15} /></button>}
    </div>}
    {!layout && loading && <div className="terminal-status" role="status">{t('terminal.connecting')}</div>}
    {layout && !tabs.length && <button className="terminal-empty" onClick={choose}><Plus size={19} />{t('terminal.new')}</button>}
    {tabs.map(tab => <TerminalPane key={tab.id} tab={tab} session={store.sessions.get(tab.id)!}
      selected={selected === tab.id} active={front && !isOpen && selected === tab.id}
      retry={() => void store.mutate('retry', { id: tab.id })} choose={choose} />)}
  </div>
}
