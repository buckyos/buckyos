/* The data mode on a phone (UI 框架 PRD §5.6): one column in three layers, under the system's title row (mobile-app-frame
 * TODO T4.2), which is its only bar. (1) The object tree, the whole screen: the row says "数据模式" over the workspace's
 * name, its Back returns to the canvas, its "more" is the main menu; the search with the filter, how many objects are
 * open and ＋ are one row above the tree, rows at least 48 px with their ⋯ always shown; the Workspace's name is on the
 * left of the status bar while the tree shows (owner 11-14, as on a desktop). (2) The editor of the current object, the
 * whole screen: the row names the object, its Back returns to the tree, its "more" starts with the open objects (tap one
 * to switch, like the tabs). (3) The right sidebar's three tabs as a bottom panel, from "more" or from the object's line
 * in the status bar. Back from an editor that a canvas's "展开" opened goes straight back to the canvas. */

import { createElement, useState } from 'react'
import { X } from 'lucide-react'
import { DATA_ID, type EntityEnvelope } from '../../api/types'
import { useOverlayMounted, type MenuItem } from '../shell/popover'
import { AnnotationsPanel } from '../shell/AnnotationsPanel'
import { SidePanel } from '../shell/SidePanel'
import { useStore, useWorkspaceUi } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { buildMenu } from '../framework/actions'
import { useActionContext } from '../framework/hooks'
import { usePhoneRow } from '../phone/titleRow'
import { useShell } from '../shell/shellContext'
import { StatusDock } from '../shell/StatusSummary'
import { dataMenu, type SideTab } from './actions'
import type { DataController } from './DataModeView'
import { TabEditor } from './editors'
import { acceptsData, iconOf, nameOf, sideTabsOf } from './model'
import { ObjectTree } from './ObjectTree'
import { SideContent } from './SideBar'
import { ObjectInfo, WorkspaceInfo } from './StatusInfo'
import { useDirty } from './hooks'
import { dataTabsOf, PERMISSIONS_TAB } from './tabs'

export function PhoneDataMode({ data }: { data: DataController }) {
  const { t } = useAiwsText()
  const store = useStore()
  const shell = useShell()
  const ui = useWorkspaceUi()
  const actions = useActionContext(null)
  const tabs = dataTabsOf(store)
  const { state, activeEntity, host } = data
  const [chosen, setPanel] = useState<SideTab | null>(null)
  // a menu asked for the sidebar ("权限…", "发布…"): its tab as the bottom panel, until it is closed
  const [seenAsk, setSeenAsk] = useState(0)
  const panel = chosen ?? (data.sideAsked > seenAsk ? data.sideTab : null)
  const closePanel = () => { setPanel(null); setSeenAsk(data.sideAsked) }
  const [switcher, setSwitcher] = useState(false)
  const activeTab = state.tabs.find((tab) => tab.id === state.active)
  const editing = state.phone.layer === 'editor' && activeTab
  const back = () => {
    if (state.phone.returnTo === 'canvas') { tabs.showTree(); shell.setTopMode('canvas'); return }
    tabs.showTree()
  }
  const name = activeTab ? nameOf(store, activeEntity, activeTab.id) : ''
  const canComment = Boolean(ui.annotate) && Boolean(activeEntity)
  const commentFolder = activeEntity?.parent_id && acceptsData(store.outline.get(activeEntity.parent_id)) ? activeEntity.parent_id : DATA_ID
  const moreItems: MenuItem[] = activeTab ? [
    ...sideTabsOf(activeTab.id).map((tab): MenuItem => ({ id: `side-${tab}`, testId: `aiws-dm-phone-side-${tab}`, label: t(`aiworkspace.datamode.side.${tab}`), run: () => { data.setSideTab(tab); setPanel(tab) } })),
    ...(canComment ? [{ id: 'sep-comment', separator: true }, { id: 'comment', testId: 'aiws-dm-phone-comment', label: t('aiworkspace.shell.view.annotate'), run: () => {
      if (!activeEntity || !ui.annotate) return
      ui.annotate({ target: { entity_id: activeEntity.entity_id }, label: name })
      shell.setSide('annotations')
    } } as MenuItem] : []),
    ...(activeTab.id !== PERMISSIONS_TAB ? [{ id: 'sep-object', separator: true } as MenuItem, ...dataMenu({ ...actions, target: activeTab.id, host }).filter((item) => item.id !== 'open' && item.id !== 'open-tab')] : []),
    { id: 'sep-close', separator: true },
    { id: 'close', testId: 'aiws-dm-phone-close', label: t('aiworkspace.datamode.tab.close'), run: () => tabs.close(activeTab.id) },
  ] : []
  const workspace = store.session.info().title
  const row = usePhoneRow(editing
    ? { title: name, subtitle: workspace, back, menu: () => [{ id: 'opened', label: t('aiworkspace.datamode.phone.opened', { count: state.tabs.length }), run: () => setSwitcher(true) }, ...moreItems] }
    : { title: t('aiworkspace.framework.dataMode'), subtitle: workspace, back: () => shell.setTopMode('canvas'), menu: () => buildMenu(actions, { phone: true }) },
  { label: editing ? name : t('aiworkspace.shell.toolbar.mainMenu'), testId: editing ? 'aiws-dm-phone-menu' : 'aiws-main-menu-list' })
  return (
    <div className="aiws-sources-stage aiws-dm is-phone" data-testid="aiws-dm" data-layout="phone" data-layer={editing ? 'editor' : 'tree'}>
      {row}
      <div className="aiws-sources-work aiws-dm-work">
        <div className="aiws-sources aiws-dm-body" data-testid="aiws-sources" data-active={state.active ?? ''}>
          {editing ? (
            <main className="aiws-dm-main">
              <div className="aiws-dm-editor" data-testid="aiws-dm-editor" data-tab-id={activeTab.id}>
                <TabEditor key={activeTab.id} id={activeTab.id} entity={activeTab.id === PERMISSIONS_TAB ? undefined : store.outline.get(activeTab.id)} page={activeTab.page}
                  onPage={(page) => tabs.setPage(activeTab.id, page)} onOpen={(id) => tabs.open(id)} />
              </div>
            </main>
          ) : (
            <aside className="aiws-dm-left is-phone" data-testid="aiws-dm-left">
              <ObjectTree activeId={state.active} host={{ ...host, open: (id, options) => host.open(id, { ...options, preview: false }) }} phone coarse
                tail={state.tabs.length > 0 && (
                  <button type="button" className="aiws-tool aiws-dm-phone-count" aria-label={t('aiworkspace.datamode.phone.open', { count: state.tabs.length })} data-testid="aiws-dm-phone-tabs" onClick={() => setSwitcher(true)}><span>{state.tabs.length}</span></button>
                )} />
            </aside>
          )}
        </div>
        <StatusDock info={editing ? <ObjectInfo id={state.active} entity={activeEntity} onOpen={() => setPanel(data.sideTab)} /> : <WorkspaceInfo />} />
      </div>
      {panel && activeTab && <SidePanelSheet id={activeTab.id} entity={activeEntity} tab={sideTabsOf(activeTab.id).includes(panel) ? panel : 'history'} onTab={(tab) => { data.setSideTab(tab); setPanel(tab) }} focus={data.focus} onClose={closePanel} />}
      <SidePanel tabs={['annotations']} render={() => <AnnotationsPanel parentId={commentFolder} />} />
      {switcher && <Switcher onClose={() => setSwitcher(false)} />}
      {data.dialogs}
    </div>
  )
}

/** The right sidebar's tabs as a bottom panel (§5.6 layer 3). */
function SidePanelSheet({ id, entity, tab, onTab, focus, onClose }: { id: string; entity: EntityEnvelope | undefined; tab: SideTab; onTab: (tab: SideTab) => void; focus: DataController['focus']; onClose: () => void }) {
  const { t } = useAiwsText()
  useOverlayMounted(true)
  return (
    <div className="aiws-dm-sheet-backdrop" onPointerDown={(event) => { if (event.target === event.currentTarget) onClose() }}>
      <div className="aiws-dm-sheet is-tall" role="dialog" aria-label={t(`aiworkspace.datamode.side.${tab}`)} data-testid="aiws-dm-phone-panel" data-tab={tab}>
        <div className="aiws-dm-sheet-grip" aria-hidden="true" />
        <div className="aiws-dm-sheet-head">
          <div className="aiws-dm-side-tabs" role="tablist" aria-label={t('aiworkspace.datamode.side.label')}>
            {sideTabsOf(id).map((x) => <button key={x} type="button" role="tab" aria-selected={tab === x} data-testid={`aiws-dm-side-tab-${x}`} onClick={() => onTab(x)}>{t(`aiworkspace.datamode.side.${x}`)}</button>)}
          </div>
          <span className="aiws-grow" />
          <button type="button" className="aiws-tool" aria-label={t('aiworkspace.common.close')} data-testid="aiws-dm-phone-panel-close" onClick={onClose}><X size={20} /></button>
        </div>
        <div className="aiws-dm-sheet-body aiws-dm-side-body"><SideContent id={id} entity={entity} tab={tab} focus={focus} /></div>
      </div>
    </div>
  )
}

/** The open objects, like the tabs: tap one to switch, × to close it. */
function Switcher({ onClose }: { onClose: () => void }) {
  const { t } = useAiwsText()
  const store = useStore()
  const tabs = dataTabsOf(store)
  const state = tabs.snapshot()
  useOverlayMounted(true)
  return (
    <div className="aiws-dm-sheet-backdrop" onPointerDown={(event) => { if (event.target === event.currentTarget) onClose() }}>
      <div className="aiws-dm-sheet" role="dialog" aria-label={t('aiworkspace.datamode.tabs')} data-testid="aiws-dm-phone-switcher">
        <div className="aiws-dm-sheet-grip" aria-hidden="true" />
        <div className="aiws-dm-sheet-head"><b>{t('aiworkspace.datamode.phone.opened', { count: state.tabs.length })}</b><span className="aiws-grow" /><button type="button" className="aiws-tool" aria-label={t('aiworkspace.common.close')} onClick={onClose}><X size={20} /></button></div>
        <div className="aiws-dm-sheet-body">
          {state.tabs.map((tab) => <SwitchRow key={tab.id} id={tab.id} active={tab.id === state.active} onPick={() => { tabs.activate(tab.id); onClose() }} onClose={() => tabs.close(tab.id)} />)}
        </div>
      </div>
    </div>
  )
}

function SwitchRow({ id, active, onPick, onClose }: { id: string; active: boolean; onPick: () => void; onClose: () => void }) {
  const { t } = useAiwsText()
  const store = useStore()
  const entity = id === PERMISSIONS_TAB ? undefined : store.outline.get(id)
  const dirty = useDirty(id)
  const name = nameOf(store, entity, id)
  return (
    <div className={`aiws-dm-switch${active ? ' is-active' : ''}`} data-testid="aiws-dm-phone-switch" data-tab-id={id}>
      <button type="button" className="aiws-dm-sheet-item" onClick={onPick}>{createElement(iconOf(entity, id), { size: 18, 'aria-hidden': true })}<span className="aiws-menu-label">{name}</span>{dirty && <span className="aiws-dm-tab-dot" />}</button>
      <button type="button" className="aiws-tool" aria-label={t('aiworkspace.datamode.tab.closeNamed', { name })} data-testid="aiws-dm-phone-switch-close" onClick={onClose}><X size={18} /></button>
    </div>
  )
}
