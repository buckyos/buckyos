/**
 * DesktopUIDataModel -- unified Desktop UI data store.
 *
 * Data is organised into two tiers:
 *
 * ┌─────────────────────────────────────────────────────────┐
 * │  需要同步的数据 (syncData)                                │
 * │  ─────────────────────────────────────────────────────  │
 * │  1. 外观设置      (appearance)                           │
 * │  2. 窗口布局设置   (windowLayout)                         │
 * │  3. AppItem 配置  (appItemConfig)                        │
 * │  4. AppItem 布局  (appItemLayout)                        │
 * │  5. 小部件布局配置 (widgetLayout)                          │
 * ├─────────────────────────────────────────────────────────┤
 * │  本地运行时瞬态 (runtime) — 不持久化、不同步                  │
 * │  windows / failure / contextMenu / grid spec / ...      │
 * └─────────────────────────────────────────────────────────┘
 *
 * Initialisation:
 *   init(formFactor, scenario?) 通过 isMockRuntime() 选择初始化路径。
 *   两种模式共用内置应用目录和布局默认值，只有 Mock 模式读取测试场景。
 */
import { createContext, useContext, useSyncExternalStore } from 'react'
import { getRuntimeEnvironment, RPCError } from 'buckyos'
import { appWindowId, resolveOpenApp } from 'buckyos/open-app'
import { fetchCurrentAccount } from '../api/account'
import { userTypeCanCreateAgents } from '../api/user_type'
import { fetchAppList } from '../api/app_mgr'
import { deleteDesktopItem, writeDesktopItem, type DesktopFolderListing, type DesktopSeedItem } from '../api/desktop_items'
import { translateNow } from '../i18n/translate'
import { currentZoneHost } from '../presentation/zone'
import { AGENT_GUIDE_APP_ID } from '../app/agent-setup/model'
import {
  resolveDesktopApps,
  findDesktopAppById,
} from '../app/registry'
import {
  buildAuthorizedAppDefinitions,
  withAccountBuiltins,
} from '../app/backend-apps'
import { requiresSiteTab, windowDeclarationOf } from '../app/windowDeclaration'
import type { DesktopAppItem } from '../app/types'
import {
  getDesktopWindowPositionBounds,
  getDesktopWindowWorkspaceBounds,
} from '../desktop/windows/geometry'
import {
  createDesktopWindowLayerDataModel,
  createWindowRecord,
  resolveDesktopWindowSizing,
} from '../desktop/windows/model'
import { desktopAvatarRowHeight, desktopWorkspaceInsets } from '../desktop/shell'
import { buildDesktopPayload, defaultDeadZone } from './desktopDefaults'
import {
  buildDesktopLayout,
  desktopEntryTarget,
  desktopSeed,
  fileNameStem,
  isDesktopObject,
  parseDesktopEntry,
  resolveShortcutApp,
  sameDesktopEntries,
  SHORTCUT_EXTENSION,
  shortcutRefForApp,
  shortcutText,
  uniqueFileName,
  WIDGET_EXTENSION,
  widgetText,
  type DesktopEntry,
} from './desktopFolder'
import { openDesktopFolder } from './openDesktopFolder'
import { clampWidgetSize, defaultWidgetSize, widgetDefinition } from '../desktop/widgets/catalog'
import { isMockRuntime } from '../runtime'
import { loadDesktopMock } from '../desktopMock'
import { getBootIdentity, loadCurrentIdentity, storedIdentity, usesRestrictedShell } from '../sso/identity'
import { WorkspaceDirectory } from './workspaceDirectory'
import { isWorkspaceTargetQuery, workspaceAppId, workspaceTarget } from '@buckyos/desktop-shared/workspaceApps'
import { workspaceLinkForLocale, workspaceOriginOn, workspacePageUrl } from '../app/aiworkspace/links'
import { isLauncherApp, supportsFormFactor } from './ui'
import type {
  AppDefinition,
  AppearanceSettings,
  AppIconItem,
  AppItemLayoutSettings,
  DeadZone,
  LayoutItem,
  DesktopPayload,
  DesktopSyncData,
  FormFactor,
  LayoutState,
  MockScenario,
  RuntimeContainer,
  SupportedLocale,
  SystemPreferencesInput,
  TaskbarAppItem,
  ThemeMode,
  WidgetItem,
  WidgetLayoutSettings,
  WindowAppearancePreferences,
  WindowGeometry,
  WindowLayoutSettings,
  WindowLaunch,
  WindowRecord,
} from './ui'
import {
  applyDragCollision,
  clamp,
  coordToSlot,
  deadZoneStorageKey,
  findNearestFittingRect,
  invalidatePositions,
  keepUnshownPositions,
  layoutStorageKey,
  readDeviceDeadZone,
  readJson,
  readWindowAppearancePreferences,
  resolveLayout,
  debugRuntimeContainerKey,
  sameWindowGeometry,
  sanitizeWindowGeometryMap,
  windowAppearanceStorageKey,
  windowGeometryStorageKey,
  writeJson,
  type GridRect,
  type ScanOrder,
  type WindowGeometryMap,
} from './layout'
import { legacyLayout, legacyLayoutSeed } from '../desktop/session/legacy'
import { SESSION_FORMAT, arrangementOf, arrangementPositions, type SessionStateKey } from '../desktop/session/model'
import { desktopSession } from '../desktop/session/store'

// ---------------------------------------------------------------------------
// Snapshot shape
// ---------------------------------------------------------------------------

/**
 * 本地运行时瞬态 — 不需要持久化/同步，仅存在于当前会话。
 */
export interface DesktopRuntimeState {
  /** 当前打开的窗口列表（运行中实例） */
  windows: WindowRecord[]
  /** 活动日志 */
  activityLog: string[]
  /** 没有就地位置可显示的失败（Desktop 文件夹写入、应用链接），由 ShellFailureDialog 弹出 */
  failure: string | { message: string; appAddress: string; openTab: () => boolean; blocked: boolean } | null
  /** 系统侧边栏是否展开（桌面端即左侧 taskbar 是否划出） */
  isSystemSidebarOpen: boolean
  /** 桌面端 taskbar 是否锁定常驻（持久化到 localStorage） */
  isTaskbarPinned: boolean
  /** 固定在桌面端 taskbar 上的应用，按显示顺序（持久化到 localStorage） */
  taskbarAppIds: string[]
  /** 用户拖动后的 taskbar 按钮顺序，含未固定的运行中应用（仅当前会话） */
  taskbarAppOrder: string[]
  /** 当前选中的桌面项目 */
  selectedItemId: string | null
  /** 桌面翻页进度 (0~1) */
  viewportProgress: number
  /** 右键菜单状态 */
  contextMenu: ContextMenuState | null
  /** 正在调整大小的小部件（显示锚点），失去焦点后清空 */
  resizingItemId: string | null
  removingItemId: string | null
  desktopFolder: DesktopFolderState
  /** 当前网格列数（由容器宽度计算） */
  gridCols: number
  /** 当前网格行数（由容器高度计算） */
  gridRows: number
  /** 当前网格行高（由容器高度计算） */
  gridRowHeight: number
}

export type DesktopFolderState = 'ready' | 'cached' | 'temporary'

/** What the Jarvis guide item shows: its linked Agent's name and avatar, or a creation status mark. */
export interface AgentGuidePresentation {
  label?: string
  iconUrl?: string
  badge?: AppDefinition['iconBadge']
}

const AGENT_GUIDE_LABEL_KEY = 'apps.agentGuide'

/** What the taskbar holds before the user pins or unpins anything. */
const defaultTaskbarAppIds = ['messagehub', 'aiworkspace', 'homestation', 'ai-center']

const KEPT_FOLDER_LIMIT = 256 * 1024

type FolderListing = DesktopFolderListing & { unavailable?: boolean; cached?: boolean }

export interface DesktopLoadFailure {
  stage: 'apps.list' | 'session' | 'desktop.init'
  code: string
  time: string
}

function loadFailure(stage: DesktopLoadFailure['stage'], cause?: unknown): DesktopLoadFailure {
  let code = stage === 'session' ? 'SESSION_UNAVAILABLE' : 'LOAD_FAILED'
  if (cause instanceof RPCError) {
    const status = (cause.data as { status?: unknown } | null)?.status
    if (cause.code === 'http_error' && typeof status === 'number' && Number.isInteger(status) && status >= 400 && status <= 599) {
      code = `HTTP_${status}`
    } else if (cause.code && ['transport', 'access_denied', 'unauthenticated', 'timeout'].includes(cause.code)) {
      code = cause.code.toUpperCase()
    }
  }
  return { stage, code, time: new Date().toISOString() }
}

function accountKey(prefix: string, zone: string, user: string) {
  return `${prefix}.${encodeURIComponent(zone)}.${encodeURIComponent(user)}`
}

/** The state a window comes back to from `minimized`. */
function restoredWindowState(app: AppDefinition, w: WindowRecord): WindowRecord['state'] {
  if (w.state !== 'minimized') return w.state
  return w.restoreState ?? (app.manifest.defaultMode === 'windowed' ? 'windowed' : 'maximized')
}

function minimizedWindow(w: WindowRecord, minimizedOrder: number | null): WindowRecord {
  return {
    ...w,
    state: 'minimized',
    restoreState: w.state === 'minimized' ? w.restoreState : w.state,
    minimizedOrder,
  }
}

function accountBuiltins(agentGuide: boolean, access: { is_zone_owner?: boolean; has_sn?: boolean } = {}) {
  return { agentGuide, zoneOwner: access.is_zone_owner === true, hasSn: access.has_sn === true }
}

async function desktopAccount() {
  const account = await fetchCurrentAccount().catch(() => null)
  return {
    userId: account?.user_id,
    agentGuideAllowed: Boolean(account && userTypeCanCreateAgents(account.user_type)),
  }
}

export interface ContextMenuState {
  itemId: string
  mouseX: number
  mouseY: number
}

/** Where an item added from the desktop's menu goes: the page the menu was opened on, and the cell under the pointer. */
export interface DesktopPlacement {
  pageIndex: number
  cell?: { x: number; y: number }
}

/**
 * DesktopUISnapshot — 完整的 UI 状态快照。
 *
 * 字段按数据性质分为三层：
 *  - 加载状态 (status/error/formFactor/scenario)
 *  - 需要同步的 5 个数据分组 (syncData)
 *  - 本地运行时瞬态 (runtime)
 *
 * 同时保留展平的便捷访问器（见底部 selector hooks）。
 */
export interface DesktopUISnapshot {
  // ── 加载 / 环境 ──
  status: 'idle' | 'loading' | 'success' | 'error'
  error: DesktopLoadFailure | null
  formFactor: FormFactor
  scenario: MockScenario

  // ── 需要同步的数据（5 个分组） ──
  syncData: DesktopSyncData

  // ── 合并后的 LayoutState（由 Group 4 + 5 组合而成） ──
  layoutState: LayoutState | null
  /** 经过自动分配位置后的完整布局（derived） */
  resolvedLayout: LayoutState | null

  // ── 解析后的 AppItem 列表（带 loader，derived from Group 3） ──
  apps: DesktopAppItem[]

  // ── 本地运行时瞬态 ──
  runtime: DesktopRuntimeState
}

// ---------------------------------------------------------------------------
// Helpers: LayoutState ↔ Group 4 + Group 5
// ---------------------------------------------------------------------------

/**
 * 从 LayoutState 中拆分出 AppItem 布局（Group 4）。
 */
function extractAppItemLayout(layout: LayoutState): AppItemLayoutSettings {
  return {
    pages: layout.pages.map((page) => ({
      pageId: page.id,
      items: page.items.filter((item): item is AppIconItem => item.type === 'app'),
    })),
  }
}

/**
 * 从 LayoutState 中拆分出小部件布局（Group 5）。
 */
function extractWidgetLayout(layout: LayoutState): WidgetLayoutSettings {
  return {
    pages: layout.pages.map((page) => ({
      pageId: page.id,
      items: page.items.filter((item): item is WidgetItem => item.type === 'widget'),
    })),
  }
}

/**
 * 将 Group 4 + Group 5 合并回 LayoutState。
 */
export function mergeToLayoutState(
  formFactor: FormFactor,
  deadZone: DeadZone,
  appItemLayout: AppItemLayoutSettings,
  widgetLayout: WidgetLayoutSettings,
): LayoutState {
  // Collect all page ids in order (union of both groups)
  const pageIdOrder: string[] = []
  const seen = new Set<string>()
  for (const page of [...appItemLayout.pages, ...widgetLayout.pages]) {
    if (!seen.has(page.pageId)) {
      seen.add(page.pageId)
      pageIdOrder.push(page.pageId)
    }
  }

  const appByPage = new Map(appItemLayout.pages.map((p) => [p.pageId, p.items]))
  const widgetByPage = new Map(widgetLayout.pages.map((p) => [p.pageId, p.items]))

  return {
    version: 1,
    formFactor,
    deadZone,
    pages: pageIdOrder.map((pageId) => ({
      id: pageId,
      items: [
        ...(widgetByPage.get(pageId) ?? []),
        ...(appByPage.get(pageId) ?? []),
      ],
    })),
  }
}

let windowActivity = 0
/** `zIndex` is renumbered as windows are raised; this only grows. */
function nextWindowActivity(): number {
  windowActivity += 1
  return windowActivity
}

/**
 * Bring `targetId` to `targetZIndex` and renumber the rest as `10 + index`
 * (the shell's long-standing stacking rule). Records whose values are
 * already right are returned as the same object, so the window layer's
 * memoised slots only re-render for windows that actually changed; when
 * nothing changes at all the input array itself is returned.
 */
function raiseWindow(
  windows: WindowRecord[],
  targetId: string,
  targetZIndex: number,
  patch: Partial<WindowRecord> = {},
): WindowRecord[] {
  let changed = false
  const next = windows.map((w, i) => {
    if (w.id === targetId) {
      const patched = { ...w, ...patch, zIndex: targetZIndex }
      const same = (Object.keys(patched) as Array<keyof WindowRecord>).every(
        (key) => patched[key] === w[key],
      )
      if (same) return w
      changed = true
      return { ...patched, lastActive: nextWindowActivity() }
    }
    if (w.zIndex === 10 + i) return w
    changed = true
    return { ...w, zIndex: 10 + i }
  })
  return changed ? next : windows
}

export interface OpenWindowRequest {
  viewportBounds?: ReturnType<typeof getDesktopWindowWorkspaceBounds>
  launch?: WindowLaunch
  path?: string
  title?: string
  windowPath?: string
  mode?: 'reuse' | 'new'
  /** Several windows for this request, whatever the app declares. */
  multi?: boolean
  windowId?: string
  fallback?: () => void
}

/** A page that shows one app alone (app/standalone): the page is that app's only window here. */
export interface StandalonePage {
  appId: string
  launch?: WindowLaunch
  /** Opens another window, outside this page. */
  openWindow: (app: DesktopAppItem, request: OpenWindowRequest) => string | null
  /** Shows another page of the app here; without it the window record carries the launch. */
  navigate?: (app: DesktopAppItem, request: OpenWindowRequest) => void
  close: () => void
}

// ---------------------------------------------------------------------------
// Store class
// ---------------------------------------------------------------------------

export class DesktopUIStore {
  // ---- listener protocol --------------------------------------------------
  private listeners = new Set<() => void>()
  private snapshot: DesktopUISnapshot

  // ---- internal mutable refs ----------------------------------------------
  private nextMinimizedOrder = 1
  private windowGeometryByApp: WindowGeometryMap = {}
  private readonly workspaces = new WorkspaceDirectory(identityChanged => {
    if (identityChanged && !this.standalone) void this.init(this.snapshot.formFactor, this.snapshot.scenario, true)
    else this.publishApps()
  })
  private defaultPayload: DesktopPayload | null = null
  private layoutUserId?: string
  private builtins = accountBuiltins(false)
  private agentGuidePresentation: AgentGuidePresentation = {}

  /** The Desktop folder's entries (models/desktopFolder.ts); the layout shows the ones this account can open. */
  private desktopEntries: DesktopEntry[] = []
  /** The folder as Files shows it; empty until it is listed. */
  private desktopFolderPath = ''
  /** False when the folder could not be listed: the defaults are shown, changes are not saved. */
  private desktopFolderAvailable = true
  private desktopFolderRefresh: Promise<void> | null = null
  private lastDesktopFolderRefresh = 0
  /** Folder writes in flight: a listing taken meanwhile could miss them, so refreshes wait. */
  private desktopFolderWrites = 0
  /** The last queued folder write; writes run one at a time, in the order they were made. */
  private desktopFolderWriteQueue: Promise<void> = Promise.resolve()
  /** A queued write failed: the folder is read again once every queued write has ended. */
  private desktopFolderWriteFailed = false
  private desktopFolderRecreated = false
  private static readonly DESKTOP_FOLDER_REFRESH_INTERVAL = 4000
  private static readonly SESSION_WAIT = 1500

  /** Last workspace bounds the view reported — lets non-React callers open windows. */
  private lastViewportBounds: ReturnType<typeof getDesktopWindowWorkspaceBounds> | null = null

  private standalone: StandalonePage | null = null
  /** Opens a new window somewhere else: the BuckyOS phone client's own view, when the desktop is a page of it; a
   * browser tab of its own for an installed App on a phone. */
  private windowOpener: { open: StandalonePage['openWindow']; only?: (app: DesktopAppItem) => boolean } | null = null

  /**
   * Window geometry is updated on every pointermove while dragging/resizing.
   * The in-memory map is always current; the localStorage write is coalesced
   * so we don't JSON.stringify + setItem on every frame.
   */
  private geometryWriteTimer: number | null = null
  private static readonly GEOMETRY_WRITE_DELAY = 200

  /**
   * Monotonic init token. `init()` can be invoked concurrently (StrictMode
   * double-effects, form-factor flips while a fetch is in flight); only the
   * most recent call is allowed to commit its result.
   */
  private initSeq = 0
  private appRefreshSeq = 0
  private accountVersion = 0
  private accountZone = ''
  private inflightInit: { key: string; promise: Promise<void> } | null = null

  /** Windows hidden by the last "show desktop", bottom-to-top. */
  private shownDesktopWindowIds: string[] = []

  /** Memo for `getTaskbarApps()`. */
  private taskbarAppsCache: {
    apps: DesktopAppItem[]
    windows: WindowRecord[]
    taskbarAppIds: string[]
    taskbarAppOrder: string[]
    items: TaskbarAppItem[]
  } | null = null

  /** Memo for `getWindowLayerModel()` — keyed on the inputs' identity. */
  private windowLayerModelCache: {
    apps: DesktopAppItem[]
    windows: WindowRecord[]
    model: ReturnType<typeof createDesktopWindowLayerDataModel>
  } | null = null

  constructor() {
    const runtimeContainer =
      (window.localStorage.getItem(debugRuntimeContainerKey) as RuntimeContainer | null) ?? getRuntimeEnvironment().container
    const windowAppearance = readWindowAppearancePreferences()

    const appearance: AppearanceSettings = {
      runtimeContainer,
      wallpaper: { mode: 'infinite' },
      deadZone: { ...defaultDeadZone },
      windowAppearance,
    }

    const windowLayout: WindowLayoutSettings = {
      geometryByApp: {},
    }

    this.snapshot = {
      status: 'idle',
      error: null,
      formFactor: 'desktop',
      scenario: 'normal',

      syncData: {
        appearance,
        windowLayout,
        appItemConfig: { apps: [] },
        appItemLayout: { pages: [] },
        widgetLayout: { pages: [] },
      },

      layoutState: null,
      resolvedLayout: null,
      apps: [],

      runtime: {
        windows: [],
        activityLog: [],
        failure: null,
        isSystemSidebarOpen: false,
        isTaskbarPinned: false,
        taskbarAppIds: defaultTaskbarAppIds,
        taskbarAppOrder: [],
        selectedItemId: null,
        viewportProgress: 0,
        contextMenu: null,
        resizingItemId: null,
        removingItemId: null,
        desktopFolder: 'ready',
        gridCols: 10,
        gridRows: 8,
        gridRowHeight: 78,
      },
    }

    // Make sure a coalesced geometry write is not lost when the page goes away.
    window.addEventListener('pagehide', () => this.flushGeometryWrite())
    desktopSession.onChange((key) => this.sessionChanged(key))
  }

  // ---- useSyncExternalStore protocol --------------------------------------

  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => {
      this.listeners.delete(listener)
    }
  }

  getSnapshot = () => this.snapshot

  private notify() {
    for (const listener of this.listeners) listener()
  }

  /**
   * Low-level update: accepts partial top-level fields + partial runtime.
   *
   * The snapshot is treated as immutable: a new object is produced and the
   * derived fields (`resolvedLayout`, `syncData`) are only recomputed when
   * one of their inputs actually changed. This matters because window
   * drag/resize calls `update()` on every pointermove — recomputing the
   * layout there would also churn the identity of `resolvedLayout`, which
   * every open app panel receives as a prop.
   */
  private update(
    partial: Partial<Pick<DesktopUISnapshot, 'status' | 'error' | 'formFactor' | 'scenario' | 'layoutState' | 'apps'>> & {
      runtime?: Partial<DesktopRuntimeState>
      appearance?: Partial<AppearanceSettings>
      /** Group 3: replace the AppItem config source list. */
      appItemApps?: AppDefinition[]
    },
  ) {
    const prev = this.snapshot
    const next: DesktopUISnapshot = { ...prev }

    // Merge top-level scalars
    if (partial.status !== undefined) next.status = partial.status
    if (partial.error !== undefined) next.error = partial.error
    if (partial.formFactor !== undefined) next.formFactor = partial.formFactor
    if (partial.scenario !== undefined) next.scenario = partial.scenario
    if (partial.apps !== undefined) next.apps = partial.apps
    if (partial.layoutState !== undefined) next.layoutState = partial.layoutState

    // Merge runtime
    if (partial.runtime) {
      next.runtime = { ...prev.runtime, ...partial.runtime }
    }

    // Merge appearance
    const appearance = partial.appearance
      ? { ...prev.syncData.appearance, ...partial.appearance }
      : prev.syncData.appearance
    const appItemApps = partial.appItemApps ?? prev.syncData.appItemConfig.apps

    // Derived: resolvedLayout (only when its inputs changed)
    const layoutInputsChanged =
      next.layoutState !== prev.layoutState ||
      next.formFactor !== prev.formFactor ||
      next.runtime.gridCols !== prev.runtime.gridCols ||
      next.runtime.gridRows !== prev.runtime.gridRows
    if (layoutInputsChanged) {
      next.resolvedLayout = this.computeResolvedLayout(next)
    }

    // Derived: syncData (rebuild only the groups whose source changed)
    const layoutChanged = next.layoutState !== prev.layoutState
    const geometryChanged =
      prev.syncData.windowLayout.geometryByApp !== this.windowGeometryByApp
    if (
      layoutChanged ||
      geometryChanged ||
      appearance !== prev.syncData.appearance ||
      appItemApps !== prev.syncData.appItemConfig.apps
    ) {
      next.syncData = {
        appearance,
        windowLayout: geometryChanged
          ? { geometryByApp: this.windowGeometryByApp }
          : prev.syncData.windowLayout,
        appItemConfig:
          appItemApps === prev.syncData.appItemConfig.apps
            ? prev.syncData.appItemConfig
            : { apps: appItemApps },
        appItemLayout: layoutChanged
          ? next.layoutState
            ? extractAppItemLayout(next.layoutState)
            : { pages: [] }
          : prev.syncData.appItemLayout,
        widgetLayout: layoutChanged
          ? next.layoutState
            ? extractWidgetLayout(next.layoutState)
            : { pages: [] }
          : prev.syncData.widgetLayout,
      }
    }

    this.snapshot = next
    this.notify()
  }

  // ---- Derived data recomputation -----------------------------------------

  private computeResolvedLayout(snapshot: DesktopUISnapshot): LayoutState | null {
    const { layoutState, formFactor } = snapshot
    const { gridCols, gridRows } = snapshot.runtime
    if (!layoutState) return null
    const scanOrder: ScanOrder = formFactor === 'mobile' ? 'row-major' : 'col-major'
    return resolveLayout(invalidatePositions(layoutState, gridCols, gridRows), gridCols, gridRows, scanOrder)
  }

  // ========================================================================
  // Initialisation
  // ========================================================================

  private resetAccount(zone: string) {
    this.flushGeometryWrite()
    this.accountZone = zone
    this.accountVersion++
    this.layoutUserId = undefined
    this.desktopFolderWriteFailed = false
    this.desktopEntries = []
    this.desktopFolderPath = ''
    this.desktopFolderAvailable = false
    this.closeGuards.clear()
    this.shownDesktopWindowIds = []
  }

  endSession(error: DesktopLoadFailure | null = loadFailure('session')) {
    this.initSeq++
    this.resetAccount(currentZoneHost())
    this.workspaces.clear()
    this.update({
      status: error ? 'error' : 'loading', error, apps: [], appItemApps: [], layoutState: null,
      runtime: { windows: [], contextMenu: null, failure: null, isSystemSidebarOpen: false },
    })
    desktopSession.setAccount(null)
  }

  async init(formFactor: FormFactor, scenario: MockScenario = 'normal', accountChanged = false) {
    const zone = currentZoneHost()
    if (!isMockRuntime() && !this.standalone && !accountChanged && this.accountZone === zone && this.snapshot.status === 'success') {
      if (this.snapshot.formFactor !== formFactor) return this.switchFormFactor(formFactor)
      await this.refreshApps().catch(() => {})
      return
    }
    this.standalone = null
    if (accountChanged || this.accountZone !== zone) this.resetAccount(zone)
    // Coalesce identical concurrent calls (StrictMode runs the mount effect
    // twice) so we neither double-fetch nor let a stale result win.
    const key = `${this.accountVersion}:${formFactor}:${scenario}`
    if (this.inflightInit?.key === key) {
      await this.inflightInit.promise
      return
    }
    this.workspaces.clear()
    const seq = ++this.initSeq
    const promise = isMockRuntime()
      ? this.initByMock(formFactor, scenario, seq)
      : this.initByReal(formFactor, seq)
    this.inflightInit = { key, promise }
    try {
      await promise
      if (!this.isStaleInit(seq) && this.snapshot.status === 'success') void this.refreshWorkspaces()
    } finally {
      if (this.inflightInit?.promise === promise) this.inflightInit = null
    }
  }

  /** True when a newer `init()` superseded the call identified by `seq`. */
  private isStaleInit(seq: number) {
    return seq !== this.initSeq
  }

  /**
   * The screen crossed the breakpoint: the same account's desktop in the other layout. Open windows stay as they are.
   */
  async switchFormFactor(formFactor: FormFactor) {
    const { status, scenario } = this.snapshot
    if (this.standalone || status !== 'success') {
      await this.init(formFactor, scenario)
      return
    }
    if (formFactor === this.snapshot.formFactor) return
    const seq = ++this.initSeq
    const defaultPayload = buildDesktopPayload(formFactor)
    const defaults = defaultPayload.layout
    const definitions = this.snapshot.syncData.appItemConfig.apps
    const apps = this.composeApps(definitions, formFactor)
    const stored = scenario === 'normal' ? this.savedPositions(formFactor, defaults) : null
    const layoutState = this.layoutFromFolder(apps, formFactor, stored, stored?.deadZone ?? defaults.deadZone)
    this.update({
      formFactor,
      apps,
      layoutState,
      appearance: { deadZone: layoutState.deadZone },
      runtime: { isSystemSidebarOpen: false, viewportProgress: 0, contextMenu: null, selectedItemId: null, resizingItemId: null },
    })
    try {
      if (isMockRuntime()) {
        const { fetchDesktopPayload } = await loadDesktopMock()
        const payload = await fetchDesktopPayload({ formFactor, scenario })
        if (this.isStaleInit(seq)) return
        const catalog = withAccountBuiltins(payload.apps, this.builtins)
        this.defaultPayload = { ...payload, apps: catalog }
        this.publishApps(catalog)
      } else {
        this.defaultPayload = defaultPayload
        await this.refreshApps()
      }
    } catch (error) {
      console.warn('desktop: the app catalog for this layout is unavailable', loadFailure('apps.list', error))
    }
  }

  private async initByMock(formFactor: FormFactor, scenario: MockScenario, seq: number) {
    this.update({
      status: 'loading',
      apps: [],
      error: null,
      formFactor,
      scenario,
      runtime: {
        windows: [],
        isSystemSidebarOpen: false,
        viewportProgress: 0,
      },
    })

    try {
      const { fetchDesktopPayload } = await loadDesktopMock()
      const [rawPayload, account, folder, { mockAppAccess }] = await Promise.all([
        fetchDesktopPayload({ formFactor, scenario }),
        desktopAccount(),
        scenario === 'normal' ? this.listFolder() : Promise.resolve(null),
        import('../api/control_panel_mock'),
      ])
      if (this.isStaleInit(seq)) return
      this.layoutUserId = account.userId
      this.builtins = accountBuiltins(account.agentGuideAllowed, mockAppAccess())
      await this.openSession(true)
      if (this.isStaleInit(seq)) return
      const payload = { ...rawPayload, apps: withAccountBuiltins(rawPayload.apps, this.builtins) }
      this.defaultPayload = payload
      const apps = this.resolveApps(payload.apps, formFactor)
      this.acceptFolder(this.keptFolderFor(folder))
      this.markFolderRecreated()
      const stored = scenario === 'normal' ? this.savedPositions(formFactor, payload.layout) : null
      const layoutState = this.layoutFromFolder(apps, formFactor, stored, stored?.deadZone ?? payload.layout.deadZone)

      this.update({
        status: 'success',
        apps,
        layoutState,
        // Populate syncData (Group 3) from payload
        appItemApps: payload.apps,
        appearance: {
          wallpaper: payload.wallpaper,
          deadZone: layoutState.deadZone,
        },
      })
    } catch {
      if (this.isStaleInit(seq)) return
      this.update({
        status: 'error',
        error: loadFailure('desktop.init'),
      })
    }
  }

  private async initByReal(formFactor: FormFactor, seq: number) {
    this.update({
      status: 'loading',
      apps: [],
      appItemApps: [],
      layoutState: null,
      error: null,
      formFactor,
      scenario: 'normal',
      runtime: {
        windows: [],
        contextMenu: null,
        failure: null,
        isSystemSidebarOpen: false,
        viewportProgress: 0,
      },
    })
    if (!this.layoutUserId) desktopSession.setAccount(null)

    let stage: DesktopLoadFailure['stage'] = 'desktop.init'
    try {
      const payload = buildDesktopPayload(formFactor)
      const [appsResult, identity, folder] = await Promise.all([
        fetchAppList(),
        loadCurrentIdentity().catch(() => null),
        this.listFolder(),
      ])
      if (this.isStaleInit(seq)) return
      stage = 'apps.list'
      if (!appsResult.data || !Array.isArray(appsResult.data.apps)) {
        throw appsResult.error ?? new Error('apps.list unavailable')
      }
      stage = 'session'
      if (
        identity?.kind !== 'account' || usesRestrictedShell(identity) ||
        identity.user_id !== appsResult.data.user_id || currentZoneHost() !== this.accountZone
      ) {
        throw new Error('Desktop account unavailable')
      }

      this.layoutUserId = identity.user_id
      this.builtins = accountBuiltins(userTypeCanCreateAgents(identity.user_type), appsResult.data)
      await this.openSession(true)
      if (this.isStaleInit(seq)) return
      stage = 'desktop.init'
      const authorizedDefinitions = withAccountBuiltins(
        buildAuthorizedAppDefinitions(payload.apps, appsResult.data.apps, this.backendAppMapperOptions()),
        this.builtins,
      )
      this.defaultPayload = payload
      const apps = this.resolveApps(authorizedDefinitions, formFactor)
      this.acceptFolder(this.keptFolderFor(folder))
      this.markFolderRecreated()
      const stored = this.savedPositions(formFactor, payload.layout)
      const layoutState = this.layoutFromFolder(apps, formFactor, stored, stored.deadZone)

      this.update({
        status: 'success',
        apps,
        layoutState,
        appItemApps: authorizedDefinitions,
        appearance: {
          wallpaper: payload.wallpaper,
          deadZone: layoutState.deadZone,
        },
      })
    } catch (err) {
      if (this.isStaleInit(seq)) return
      this.update({
        status: 'error',
        error: loadFailure(stage, err),
      })
    }
  }

  /**
   * A page that shows one app alone: the catalog at once and the installed Apps when they are known, no desktop, and
   * one window, which is the page. Returns that window's id.
   */
  startStandalone(page: StandalonePage, formFactor: FormFactor): string {
    this.workspaces.clear()
    this.standalone = page
    this.initSeq += 1
    const id = appWindowId(currentZoneHost(), page.appId)
    const payload = buildDesktopPayload(formFactor)
    this.builtins = accountBuiltins(true)
    const catalog = isMockRuntime() ? payload.apps : buildAuthorizedAppDefinitions(payload.apps, [])
    const definitions = withAccountBuiltins(catalog, this.builtins)
    this.defaultPayload = payload
    const apps = this.resolveApps(definitions, formFactor)
    const app = catalog.find(item => item.id === page.appId)
    const identity = getBootIdentity()
    this.layoutUserId = identity.kind === 'account' ? identity.user_id : undefined
    this.accountZone = currentZoneHost()
    this.desktopEntries = []
    this.desktopFolderPath = ''
    this.desktopFolderAvailable = false
    void this.openSession(false)
    const stored = this.savedPositions(formFactor, payload.layout)
    const layoutState = this.layoutFromFolder(apps, formFactor, stored, stored.deadZone)
    this.update({
      status: 'success',
      error: null,
      formFactor,
      scenario: 'normal',
      apps,
      appItemApps: definitions,
      layoutState,
      appearance: { wallpaper: payload.wallpaper, deadZone: layoutState.deadZone },
      runtime: {
        windows: app ? [{ ...createWindowRecord(app, { id, windowPath: '' }, 0), lastActive: nextWindowActivity(), launch: page.launch }] : [],
      },
    })
    const seq = this.initSeq
    void desktopAccount().then(async (account) => {
      if (this.isStaleInit(seq)) return
      if (!isMockRuntime()) {
        this.builtins.agentGuide = account.agentGuideAllowed
        return this.refreshApps()
      }
      const [{ contentFixtureEnabled, fetchDesktopPayload }, { mockAppAccess }] = await Promise.all([
        loadDesktopMock(), import('../api/control_panel_mock'),
      ])
      const { apps } = contentFixtureEnabled() ? await fetchDesktopPayload({ formFactor, scenario: 'normal' }) : payload
      if (this.isStaleInit(seq)) return
      this.builtins = accountBuiltins(account.agentGuideAllowed, mockAppAccess())
      this.publishApps(withAccountBuiltins(apps, this.builtins))
    }).catch(() => console.warn('standalone: installed apps are unavailable')).finally(() => {
      if (!this.isStaleInit(seq) && page.appId === 'my-sn-account' && !findDesktopAppById(this.snapshot.apps, page.appId)) page.close()
    })
    return id
  }

  /** Whether this page shows one app alone, without the desktop. */
  isStandalone() {
    return this.standalone !== null
  }

  // ========================================================================
  // Desktop folder (models/desktopFolder.ts)
  // ========================================================================

  private async openSession(wait: boolean) {
    const user = this.layoutUserId
    desktopSession.setAccount(user ? { zone: this.accountZone, user } : null, {
      seed: { layout: (scope) => legacyLayoutSeed(scope.user) },
    })
    this.windowGeometryByApp = sanitizeWindowGeometryMap(user ? readJson(this.windowGeometryKey()) : null)
    this.readTaskbar()
    if (!wait || !user || desktopSession.known('layout')) return
    await Promise.race([
      desktopSession.refresh(true).catch(() => {}),
      new Promise((resolve) => window.setTimeout(resolve, DesktopUIStore.SESSION_WAIT)),
    ])
    this.readTaskbar()
  }

  private windowGeometryKey() {
    return accountKey(windowGeometryStorageKey, this.accountZone, this.layoutUserId ?? '')
  }

  private keptFolderKey() {
    return this.layoutUserId ? accountKey('buckyos.desktop.folder.v1', this.accountZone, this.layoutUserId) : null
  }

  private savedPositions(formFactor: FormFactor, defaults: LayoutState): LayoutState {
    const deadZone = readDeviceDeadZone(formFactor) ?? defaults.deadZone
    const saved = desktopSession.known('layout')
      ? arrangementPositions(desktopSession.value('layout')[formFactor], formFactor, deadZone)
      : this.layoutUserId ? legacyLayout(formFactor, this.layoutUserId) : null
    return { ...(saved ?? defaults), deadZone }
  }

  private readTaskbar() {
    const taskbar = desktopSession.value('taskbar')
    const isTaskbarPinned = taskbar.pinned ?? false
    const taskbarAppIds = taskbar.apps ?? defaultTaskbarAppIds
    const { runtime } = this.snapshot
    if (runtime.isTaskbarPinned === isTaskbarPinned && JSON.stringify(runtime.taskbarAppIds) === JSON.stringify(taskbarAppIds)) return false
    this.update({ runtime: { isTaskbarPinned, taskbarAppIds } })
    return true
  }

  private sessionChanged(key: SessionStateKey | null) {
    const { status, scenario, formFactor, layoutState } = this.snapshot
    if (status !== 'success') return
    if (key === null) this.windowGeometryByApp = sanitizeWindowGeometryMap(this.layoutUserId ? readJson(this.windowGeometryKey()) : null)
    if ((key === null || key === 'taskbar') && this.readTaskbar() && formFactor === 'desktop') {
      this.normalizeOpenWindowsForViewport({ width: window.innerWidth, height: window.innerHeight })
    }
    if ((key === null || key === 'layout') && scenario === 'normal' && layoutState) {
      this.relayoutFromFolder()
      if (!this.standalone) void this.refreshDesktopFolder({ force: true })
    }
  }

  private commitArrangement() {
    const { layoutState, formFactor } = this.snapshot
    if (!layoutState || !this.canArrangeDesktop() || layoutState.formFactor !== formFactor) return
    const current = desktopSession.value('layout')
    const listed = new Set(this.desktopEntries.map((entry) => entry.name))
    const reliable = this.snapshot.runtime.desktopFolder === 'ready'
    desktopSession.change('layout', {
      ...current,
      [formFactor]: arrangementOf(layoutState, current[formFactor], (id) => !reliable || listed.has(id)),
    })
  }

  private markFolderRecreated() {
    if (!this.desktopFolderRecreated) return
    this.desktopFolderRecreated = false
    const current = desktopSession.value('layout')
    if (current.desktop?.length || current.mobile?.length) {
      desktopSession.change('layout', { v: SESSION_FORMAT, reset: current.reset + 1, why: 'folder' })
    }
  }

  /**
   * Lists the Desktop folder (creating it with the default items for a new account). When it cannot be listed
   * — an older control panel, a network error — the default items are shown without being saved.
   */
  private async listFolder(): Promise<FolderListing> {
    try {
      return await openDesktopFolder()
    } catch (error) {
      console.warn('desktop: the Desktop folder is unavailable, showing the default items', error)
      return {
        path: '',
        created: false,
        unavailable: true,
        items: desktopSeed(translateNow).map((item) => ({ name: item.name, kind: 'file' as const, size: item.text.length, mtime: 0, text: item.text })),
      }
    }
  }

  private keptFolderFor(folder: FolderListing | null): FolderListing | null {
    const key = this.keptFolderKey()
    if (!folder?.unavailable || !key) return folder
    const kept = readJson<Pick<DesktopFolderListing, 'path' | 'items'>>(key)
    if (!kept || typeof kept.path !== 'string' || !Array.isArray(kept.items)) return folder
    return { path: kept.path, items: kept.items, created: false, unavailable: true, cached: true }
  }

  /** Takes a listing in; null means no folder (the empty mock scenario). */
  private acceptFolder(folder: FolderListing | null) {
    if (folder?.created && this.layoutUserId) {
      window.localStorage.removeItem(layoutStorageKey('desktop', this.layoutUserId))
      window.localStorage.removeItem(layoutStorageKey('mobile', this.layoutUserId))
      this.desktopFolderRecreated = true
    }
    this.desktopEntries = folder ? folder.items.map(parseDesktopEntry) : []
    this.desktopFolderPath = folder?.path ?? ''
    this.desktopFolderAvailable = Boolean(folder && !folder.unavailable)
    this.lastDesktopFolderRefresh = Date.now()
    const desktopFolder: DesktopFolderState = !folder?.unavailable ? 'ready' : folder.cached ? 'cached' : 'temporary'
    if (desktopFolder !== this.snapshot.runtime.desktopFolder) this.update({ runtime: { desktopFolder } })
    const key = this.keptFolderKey()
    if (!key || !folder || folder.unavailable) return
    try {
      const kept = JSON.stringify({ path: folder.path, items: folder.items })
      if (kept.length <= KEPT_FOLDER_LIMIT) window.localStorage.setItem(key, kept)
      else window.localStorage.removeItem(key)
    } catch (error) {
      console.warn('desktop: the Desktop folder listing was not kept for offline use', error)
    }
  }

  /** The folder's entries as a layout, placed where `positions` has them (or by default when it is null). */
  private layoutFromFolder(
    apps: readonly AppDefinition[],
    formFactor: FormFactor,
    positions: LayoutState | null,
    deadZone: DeadZone,
  ): LayoutState {
    return buildDesktopLayout({
      entries: this.desktopEntries,
      folderPath: this.desktopFolderPath,
      apps: apps.filter(isLauncherApp),
      formFactor,
      deadZone,
      positions,
      cols: this.snapshot.runtime.gridCols,
      rows: this.snapshot.runtime.gridRows,
    })
  }

  /**
   * Rebuilds the layout from the current entries and apps. Every item sits where the user put it on this kind of
   * device (or where `positions` says); with nothing saved the default items take their default place.
   */
  private relayoutFromFolder(positions: LayoutState | null = this.savedArrangement()) {
    const { layoutState, formFactor, apps } = this.snapshot
    if (!layoutState) return
    const next = this.layoutFromFolder(apps, formFactor, positions, layoutState.deadZone)
    if (JSON.stringify(next.pages) === JSON.stringify(layoutState.pages)) return
    this.update({ layoutState: next })
  }

  private savedArrangement(): LayoutState | null {
    const { layoutState, formFactor } = this.snapshot
    if (!layoutState) return null
    const saved = this.savedPositions(formFactor, { ...layoutState, pages: [] })
    return saved.pages.length ? saved : null
  }

  /** The Desktop folder as Files shows it (`/home/{user}/Desktop`); empty when it is unavailable. */
  getDesktopFolderPath(): string {
    return this.desktopFolderPath
  }

  /**
   * Picks up changes made elsewhere (Files, another device). Coalesced and rate-limited, so callers can ask
   * on every focus; `force` skips the rate limit (after a local change in Files).
   */
  async refreshDesktopFolder(options: { force?: boolean } = {}): Promise<void> {
    const seq = this.initSeq
    const { status, scenario } = this.snapshot
    if (status !== 'success' || scenario !== 'normal' || this.desktopFolderWrites > 0) return
    if (this.desktopFolderRefresh) return this.desktopFolderRefresh
    if (!options.force && Date.now() - this.lastDesktopFolderRefresh < DesktopUIStore.DESKTOP_FOLDER_REFRESH_INTERVAL) return
    this.lastDesktopFolderRefresh = Date.now()
    this.desktopFolderRefresh = (async () => {
      const folder = await this.listFolder()
      if (seq !== this.initSeq || folder.unavailable || this.desktopFolderWrites > 0) return
      const recovered = !this.desktopFolderAvailable
      if (!recovered && !this.standalone && folder.path !== this.desktopFolderPath) {
        await this.init(this.snapshot.formFactor, this.snapshot.scenario, true)
        return
      }
      const entries = folder.items.map(parseDesktopEntry)
      if (!recovered && !folder.created && sameDesktopEntries(entries, this.desktopEntries)) return
      this.acceptFolder(folder)
      if (recovered && !this.standalone && !isMockRuntime()) await this.refreshApps().catch(() => {})
      if (seq !== this.initSeq) return
      // A folder created again (the user deleted it) starts over with the default arrangement.
      this.markFolderRecreated()
      this.relayoutFromFolder()
    })().finally(() => {
      this.desktopFolderRefresh = null
    })
    return this.desktopFolderRefresh
  }

  /** True when the Desktop folder was listed, so the desktop can change it. */
  canEditDesktop(): boolean {
    return this.snapshot.status === 'success' && this.snapshot.scenario === 'normal' && this.desktopFolderAvailable
  }

  canArrangeDesktop(): boolean {
    const { status, scenario, runtime } = this.snapshot
    return status === 'success' && scenario === 'normal' && !this.standalone && runtime.desktopFolder !== 'temporary'
  }

  /**
   * Runs a folder write after the ones already queued, so a write never races an earlier one on the same
   * file (adding a card back while its removal is still saving). A failure is shown, and once no write is
   * left the folder is read again, so the desktop matches it.
   */
  private async writeFolder(write: () => Promise<void>): Promise<void> {
    const account = this.accountVersion
    this.desktopFolderWrites += 1
    const run = this.desktopFolderWriteQueue.then(async () => {
      if (account !== this.accountVersion) return
      try {
        await write()
      } catch (error) {
        if (account !== this.accountVersion) return
        this.desktopFolderWriteFailed = true
        console.warn('desktop: Desktop folder write failed', error)
        this.update({ runtime: { failure: translateNow('desktop.folder.saveFailed', 'The Desktop folder could not be changed.') } })
      }
    })
    this.desktopFolderWriteQueue = run
    try {
      await run
    } finally {
      this.desktopFolderWrites -= 1
    }
    if (account !== this.accountVersion || this.desktopFolderWrites > 0 || !this.desktopFolderWriteFailed) return
    this.desktopFolderWriteFailed = false
    await this.refreshDesktopFolder({ force: true })
  }

  /** Whether a shortcut on the desktop opens this app. */
  isAppOnDesktop(appId: string): boolean {
    return Boolean(
      this.snapshot.layoutState?.pages.some((page) => page.items.some((item) => item.type === 'app' && item.appId === appId)),
    )
  }

  /** The Desktop folder entry an item shows. */
  getDesktopEntry(itemId: string): DesktopEntry | undefined {
    return this.desktopEntries.find((entry) => entry.name === itemId)
  }

  /** Whether the Desktop folder holds a widget of this type. */
  isWidgetOnDesktop(widgetType: string): boolean {
    return this.desktopEntries.some((entry) => entry.kind === 'widget' && entry.widget === widgetType)
  }

  /** A known widget, and one more of it is allowed: a type that can be added any number of times, or one not there yet. */
  canAddWidget(widgetType: string): boolean {
    const definition = widgetDefinition(widgetType)
    return Boolean(definition && this.canEditDesktop() && (definition.multiple || !this.isWidgetOnDesktop(widgetType)))
  }

  /**
   * The saved layout, with `item` on the page it is added on: in the free spot nearest the cell asked for, else
   * after the page's items (on a later page when this one is full).
   */
  private positionsWithNewItem(item: LayoutItem, placement: DesktopPlacement | undefined): LayoutState | undefined {
    const { layoutState } = this.snapshot
    const shown = this.snapshot.resolvedLayout ?? layoutState
    if (!placement || !layoutState || !shown || shown.pages.length === 0) return undefined
    const pageIndex = clamp(placement.pageIndex, 0, shown.pages.length - 1)
    const { gridCols: cols, gridRows: rows } = this.snapshot.runtime
    const order: ScanOrder = this.snapshot.formFactor === 'mobile' ? 'row-major' : 'col-major'
    const blocked = shown.pages[pageIndex].items.flatMap((other) =>
      other.x === undefined || other.y === undefined ? [] : [{ x: other.x, y: other.y, w: other.w, h: other.h }],
    )
    const spot = placement.cell && item.w <= cols && item.h <= rows
      ? findNearestFittingRect(
        { x: clamp(placement.cell.x, 0, cols - item.w), y: clamp(placement.cell.y, 0, rows - item.h) },
        item,
        blocked,
        cols,
        rows,
        order,
      )
      : null
    const placed: LayoutItem = spot
      ? { ...item, x: spot.x, y: spot.y, slotIndex: coordToSlot(spot.x, spot.y, cols, rows, order), preferredPage: pageIndex, placementType: 'manual' }
      : { ...item, x: undefined, y: undefined, slotIndex: undefined, preferredPage: pageIndex, placementType: 'auto' }
    return {
      ...layoutState,
      pages: shown.pages.map((page, index) => {
        const items = layoutState.pages[index]?.items ?? []
        return { id: page.id, items: index === pageIndex ? [...items, placed] : items }
      }),
    }
  }

  /**
   * Puts a shortcut to the app on the desktop: `{label}.lnk` in the Desktop folder, at `placement` or where there is
   * room. Returns the new item's id (its file name), or null when nothing was added.
   */
  addAppToDesktop(appId: string, label: string, placement?: DesktopPlacement): string | null {
    const app = this.snapshot.apps.find((entry) => entry.id === appId)
    if (!app || !isLauncherApp(app) || !this.canEditDesktop() || this.isAppOnDesktop(appId)) return null
    if (!resolveShortcutApp(shortcutRefForApp(app), this.snapshot.apps)) return null
    const taken = new Set(this.desktopEntries.map((entry) => entry.name))
    const name = uniqueFileName(fileNameStem(label, appId), SHORTCUT_EXTENSION, taken)
    const ref = shortcutRefForApp(app)
    this.desktopEntries = [...this.desktopEntries, { name, kind: 'app', app: ref, raw: { app: ref } }]
    const positions = this.positionsWithNewItem({ id: name, type: 'app', appId, w: 1, h: 1 }, placement)
    this.relayoutFromFolder(positions)
    if (positions) this.commitArrangement()
    void this.writeFolder(() => writeDesktopItem(name, shortcutText(ref), { create: true }))
    return name
  }

  /** Puts a widget on the desktop: `{name}.widget` in the Desktop folder. Returns its item id, or null when it was not added. */
  addWidgetToDesktop(widgetType: string, placement?: DesktopPlacement): string | null {
    const definition = widgetDefinition(widgetType)
    if (!definition || !this.canAddWidget(widgetType)) return null
    const label = translateNow(definition.labelKey, definition.label)
    const taken = new Set(this.desktopEntries.map((entry) => entry.name))
    const name = uniqueFileName(fileNameStem(label, definition.label), WIDGET_EXTENSION, taken)
    const raw = { widget: widgetType }
    this.desktopEntries = [...this.desktopEntries, { name, kind: 'widget', widget: widgetType, raw }]
    const positions = this.positionsWithNewItem({ id: name, type: 'widget', widgetType, config: {}, ...defaultWidgetSize(widgetType) }, placement)
    this.relayoutFromFolder(positions)
    if (positions) this.commitArrangement()
    void this.writeFolder(() => writeDesktopItem(name, widgetText(raw), { create: true }))
    return name
  }

  askRemoveDesktopItem(itemId: string | null) {
    const entry = itemId ? this.getDesktopEntry(itemId) : undefined
    const removingItemId = entry && isDesktopObject(entry) && this.canEditDesktop() ? entry.name : null
    this.update({ runtime: { removingItemId, contextMenu: null } })
  }

  /** Removes a shortcut or widget from the desktop (deletes its file). Documents and folders stay. */
  async removeDesktopItem(itemId: string): Promise<void> {
    const entry = this.getDesktopEntry(itemId)
    if (!entry || !isDesktopObject(entry) || !this.canEditDesktop()) return
    this.desktopEntries = this.desktopEntries.filter((other) => other !== entry)
    this.update({ runtime: { contextMenu: null, selectedItemId: null, resizingItemId: null, removingItemId: null } })
    this.relayoutFromFolder()
    await this.writeFolder(() => deleteDesktopItem(entry.name))
  }

  // ========================================================================
  // Grid spec (driven by container resize observer in the view)
  // ========================================================================

  /** Update grid geometry. The displayed layout follows it; a saved position a smaller grid cannot show is kept. */
  setGridSpec(cols: number, rows: number, rowHeight: number) {
    const { runtime } = this.snapshot
    if (
      cols === runtime.gridCols &&
      rows === runtime.gridRows &&
      rowHeight === runtime.gridRowHeight
    ) {
      return
    }

    this.update({
      runtime: { gridCols: cols, gridRows: rows, gridRowHeight: rowHeight },
    })
  }

  // ========================================================================
  // Window actions (操作运行时窗口 — 不属于同步数据)
  // ========================================================================

  /** An icon or a taskbar button: the app's window, or a new one. */
  openApp(
    appId: string,
    opts: {
      logActivity?: (msg: string) => void
      viewportBounds: ReturnType<typeof getDesktopWindowWorkspaceBounds>
    },
  ) {
    const app = findDesktopAppById(this.snapshot.apps, appId)
    if (!app) return
    this.lastViewportBounds = opts.viewportBounds

    // An app without a web page of its own: its details in App Service, as the installer's "Open" does.
    if (app.manifest.placement === 'new-container' || app.tier === 'external') {
      this.openAppWindow('app-service', {
        viewportBounds: opts.viewportBounds,
        launch: { requestId: crypto.randomUUID(), payload: { page: 'detail', serviceId: app.id } },
      })
      opts.logActivity?.(`Opened the details of ${appId}`)
      return
    }

    this.openAppWindow(appId, { viewportBounds: opts.viewportBounds })
    opts.logActivity?.(`Opened ${appId}`)
  }

  private fallbackViewportBounds() {
    const insets = desktopWorkspaceInsets(this.snapshot.runtime.isTaskbarPinned)
    return getDesktopWindowWorkspaceBounds({
      safeArea: { top: 0, bottom: 0, left: 0, right: 0 },
      topInset: insets.top,
      leftInset: insets.left,
      viewportSize: { width: window.innerWidth, height: window.innerHeight },
    })
  }

  /** Windows belong to this Zone; the Shell shows no other. */
  private openWindowDecision(app: DesktopAppItem, opts: { path?: string; windowPath?: string; mode?: 'reuse' | 'new'; multi?: boolean }) {
    const zone = currentZoneHost()
    const declaration = windowDeclarationOf(app.manifest)
    return resolveOpenApp(
      { zone, app: app.id, path: opts.path, window: opts.windowPath, mode: opts.mode },
      app.id,
      opts.multi ? { ...declaration, instance: 'multi' } : declaration,
      this.snapshot.runtime.windows.map((w) => ({
        id: w.id, zone, appInstance: w.appId, windowPath: w.windowPath, path: w.path, lastActive: w.lastActive,
      })),
    )
  }

  /**
   * Opens — or re-targets — a window that carries a launch request. Which window it is follows `resolveOpenApp`
   * (the app's declaration, `windowPath`, `mode`), unless `windowId` names one: multi-window apps such as Preview
   * schedule their own windows on top of this primitive and only exchange launch metadata with the shell, never
   * content. With `path`, the launch is that page: a window already showing it is only brought to the front.
   * Returns the window id, or null when the app is unknown.
   */
  /** Hands every new window — or only those of the apps `only` picks — to `opener` (null: the desktop's own windows again). */
  setWindowOpener(opener: StandalonePage['openWindow'] | null, only?: (app: DesktopAppItem) => boolean) {
    this.windowOpener = opener && { open: opener, only }
  }

  openAppWindow(appId: string, opts: OpenWindowRequest = {}): string | null {
    const app = findDesktopAppById(this.snapshot.apps, appId)
    if (!app || (app.workspaceRevoked && !opts.windowId)) return null
    const { windows } = this.snapshot.runtime
    if (opts.windowId && !windows.some(w => w.id === opts.windowId && w.appId === app.id)) return null
    if (!opts.windowId && !this.standalone && requiresSiteTab(app) && this.windowOpener?.only?.(app)) {
      return this.windowOpener.open(app, opts)
    }
    const decision = opts.windowId ? null : this.openWindowDecision(app, opts)
    const target = decision?.action === 'create'
      ? undefined
      : windows.find((w) => w.id === (decision ? decision.windowId : opts.windowId))

    if (target) {
      const stays = opts.path !== undefined && decision?.action === 'focus' && decision.navigate === undefined
      if (this.standalone?.navigate) {
        if (!stays && (opts.path !== undefined || opts.launch)) this.standalone.navigate(app, opts)
        return target.id
      }
      const top = windows.reduce((max, w) => Math.max(max, w.zIndex), windows.length + 10) + 1
      this.update({
        runtime: {
          windows: raiseWindow(windows, target.id, top, {
            state: restoredWindowState(app, target),
            minimizedOrder: null,
            // The app says where it is once it got there (app/pathContext.ts).
            ...(opts.launch && !stays ? { launch: opts.launch, title: opts.title ?? target.title, path: undefined } : {}),
          }),
        },
      })
      return target.id
    }
    if (decision?.action !== 'create') return null

    if (this.standalone) return this.standalone.openWindow(app, opts)
    if (this.windowOpener && (this.windowOpener.only?.(app) ?? true)) return this.windowOpener.open(app, opts)

    if (app.workspace?.zoneHost) {
      const { zoneHost, workspaceId } = app.workspace
      const address = workspacePageUrl(workspaceOriginOn(zoneHost, workspaceId), app.workspace.title ?? '')
      if (!address) return null
      const url = new URL(address)
      const payload = opts.launch?.payload as { action?: string; search?: string } | undefined
      if (payload?.action === 'workspace_target' && typeof payload.search === 'string') {
        const params = new URLSearchParams(payload.search)
        if (!isWorkspaceTargetQuery(params)) return null
        url.search = params.toString()
      }
      window.open(workspaceLinkForLocale(url.href, document.documentElement.lang || 'en'), '_blank', 'noopener,noreferrer')
      return app.id
    }

    const bounds = opts.viewportBounds ?? this.lastViewportBounds ?? this.fallbackViewportBounds()
    const preferredGeometry =
      this.snapshot.scenario === 'normal' ? this.windowGeometryByApp[app.id] : undefined
    const geometry = this.normalizeWindowGeometry(app, preferredGeometry, windows.length, bounds)
    const siblings = windows.filter((w) => w.appId === appId).length
    // Cascade sibling instances so a second window never lands exactly on the first.
    const cascade = siblings * 28
    const topZIndex = windows.reduce((top, w) => Math.max(top, w.zIndex), 10 + windows.length)
    const record: WindowRecord = {
      ...createWindowRecord(app, { id: decision.windowId, windowPath: decision.windowPath }, windows.length, geometry),
      // A new window always lands on top of the currently focused one.
      zIndex: topZIndex + 1,
      lastActive: nextWindowActivity(),
      ...(siblings > 0 ? {
        x: clamp(geometry.x + cascade, bounds.minX, Math.max(bounds.minX, bounds.maxRight - geometry.width)),
        y: clamp(geometry.y + cascade, bounds.minY, Math.max(bounds.minY, bounds.maxBottom - geometry.height)),
      } : {}),
      launch: opts.launch,
      title: opts.title,
    }
    this.update({ runtime: { windows: [...windows, record] } })
    return record.id
  }

  /** Update the shell-visible metadata of a window (title, launch request). */
  updateWindow(windowId: string, patch: Partial<Pick<WindowRecord, 'title' | 'launch' | 'path'>>) {
    const { windows } = this.snapshot.runtime
    const current = windows.find((w) => w.id === windowId)
    if (!current || (Object.keys(patch) as Array<keyof typeof patch>).every((key) => current[key] === patch[key])) return
    this.update({
      runtime: {
        windows: windows.map((w) => (w.id === windowId ? { ...w, ...patch } : w)),
      },
    })
  }

  refreshWorkspaces(force = false): Promise<void> {
    if (this.snapshot.status !== 'success' || this.snapshot.scenario !== 'normal') return Promise.resolve()
    return this.workspaces.refresh(currentZoneHost(), force).catch(() => {})
  }

  async ensureWorkspaceApp(id: string): Promise<DesktopAppItem | undefined> {
    const target = workspaceTarget(id)
    if (!target) return undefined
    const seq = this.initSeq
    const lookup = () => this.snapshot.apps.find(app => app.id === id && !app.workspaceRevoked &&
      app.workspace?.workspaceId === target.workspaceId && app.workspace.zoneHost === target.zoneHost)
    const known = lookup()
    if (known) return known
    await this.refreshWorkspaces()
    await this.workspaces.ready(!!target.zoneHost)
    if (seq === this.initSeq) return lookup()
  }

  async openWorkspace(workspaceId: string, payload?: unknown): Promise<string | null> {
    const id = workspaceAppId(workspaceId)
    if (!id || !await this.ensureWorkspaceApp(id)) return null
    return this.openAppWindow(id, payload === undefined ? {} : { launch: { requestId: crypto.randomUUID(), payload } })
  }

  private composeApps(definitions: AppDefinition[], formFactor: FormFactor): DesktopAppItem[] {
    const { apps: previous, runtime } = this.snapshot
    const workspaces = this.workspaces.definitions(definitions)
    const ids = new Set(workspaces.map(app => app.id))
    const running = new Set(runtime.windows.map(w => w.appId))
    const revoked = previous.filter(app => app.workspace && running.has(app.id) && !ids.has(app.id))
    const base = revoked.length ? definitions.filter(app => !revoked.some(old => old.id === app.id)) : definitions
    const apps = this.resolveApps([...base, ...workspaces], formFactor)
    for (const app of revoked) {
      apps.push({ ...app, workspace: { workspaceId: app.workspace!.workspaceId, zoneHost: app.workspace!.zoneHost }, text: undefined, iconUrl: undefined, workspaceRevoked: true, manifest: { ...app.manifest, showInLauncher: false } })
    }
    const known = new Set(apps.map(app => app.id))
    for (const app of previous) {
      if (!running.has(app.id) || known.has(app.id) || app.workspace || supportsFormFactor(app, formFactor)) continue
      if (!definitions.some(definition => definition.id === app.id)) continue
      apps.push({ ...app, manifest: { ...app.manifest, showInLauncher: false } })
    }
    return apps
  }

  private publishApps(definitions = this.snapshot.syncData.appItemConfig.apps, refreshed = false) {
    const apps = this.composeApps(definitions, this.snapshot.formFactor)
    const { windows } = this.snapshot.runtime
    const allowed = refreshed ? new Set(apps.map(app => app.id)) : null
    const kept = allowed ? windows.filter(w => allowed.has(w.appId)) : windows
    this.update({
      apps, appItemApps: definitions,
      error: refreshed ? null : this.snapshot.error,
      runtime: kept.length === windows.length ? undefined : { windows: kept },
    })
    if (!this.standalone) this.relayoutFromFolder()
  }

  async refreshApps() {
    const active = !this.standalone && !isMockRuntime()
    if (active && this.snapshot.status !== 'success') return
    const retrying = this.snapshot.error?.stage === 'apps.list'
    const seq = this.initSeq
    const refresh = ++this.appRefreshSeq
    const [result, identity] = await Promise.all([
      fetchAppList(),
      active ? loadCurrentIdentity().catch(() => null) : null,
    ])
    if (seq !== this.initSeq || refresh !== this.appRefreshSeq) return
    if (active) {
      const account = identity?.kind === 'anonymous' ? storedIdentity() : identity
      if ((identity && !account) || (account && (account.kind !== 'account' || usesRestrictedShell(account)))) {
        this.endSession()
        return
      }
      if (
        currentZoneHost() !== this.accountZone ||
        (account && account.user_id !== this.layoutUserId) ||
        (result.data?.user_id && result.data.user_id !== this.layoutUserId)
      ) {
        await this.init(this.snapshot.formFactor, this.snapshot.scenario, true)
        return
      }
    }
    try {
      if (!result.data?.user_id || !Array.isArray(result.data.apps)) throw result.error ?? new Error('apps.list unavailable')
      this.builtins = accountBuiltins(this.builtins.agentGuide, result.data)
      const definitions = withAccountBuiltins(
        buildAuthorizedAppDefinitions(this.defaultPayload?.apps ?? [], result.data.apps, this.backendAppMapperOptions()),
        this.builtins,
      )
      this.publishApps(definitions, active)
    } catch (cause) {
      if (active) {
        const error = loadFailure('apps.list', cause)
        if (['HTTP_401', 'HTTP_403', 'ACCESS_DENIED', 'UNAUTHENTICATED'].includes(error.code)) this.endSession(error)
        else this.update({ error })
      }
      throw cause
    }
    if (!this.standalone && !retrying) void this.refreshWorkspaces()
  }

  /** Updates the Jarvis guide item's label, image and status mark (see app/agent-setup/guide.ts). */
  setAgentGuidePresentation(presentation: AgentGuidePresentation) {
    const current = this.agentGuidePresentation
    if (
      current.label === presentation.label &&
      current.iconUrl === presentation.iconUrl &&
      current.badge === presentation.badge
    ) return
    this.agentGuidePresentation = presentation
    if (!this.snapshot.apps.some((app) => app.id === AGENT_GUIDE_APP_ID)) return
    this.update({ apps: this.snapshot.apps.map((app) => this.decorateApp(app)) })
  }

  private decorateApp<T extends AppDefinition>(app: T): T {
    if (app.id !== AGENT_GUIDE_APP_ID) return app
    const { label, iconUrl, badge } = this.agentGuidePresentation
    return { ...app, labelKey: AGENT_GUIDE_LABEL_KEY, text: label ? { title: label } : undefined, iconUrl, iconBadge: badge }
  }

  private backendAppMapperOptions() {
    return { zoneHost: currentZoneHost(), protocol: window.location.protocol }
  }

  private resolveApps(definitions: AppDefinition[], formFactor: FormFactor): DesktopAppItem[] {
    return resolveDesktopApps(definitions, formFactor).map((app) => this.decorateApp(app))
  }

  private closeGuards = new Map<string, (reason?: 'user' | 'logout' | 'shell') => Promise<boolean>>()
  private closingWindows = new Set<string>()

  registerCloseGuard(windowId: string, guard: (reason?: 'user' | 'logout' | 'shell') => Promise<boolean>) {
    this.closeGuards.set(windowId, guard)
    return () => { this.closeGuards.delete(windowId) }
  }

  async prepareLogout(): Promise<boolean> {
    return this.mayCloseAll('logout')
  }

  /** Asks every window whether it may be closed. */
  async mayCloseAll(reason: 'user' | 'logout' | 'shell'): Promise<boolean> {
    for (const guard of this.closeGuards.values()) if (!await guard(reason)) return false
    return true
  }

  closeWindow(windowId: string, force = false) {
    const guard = this.closeGuards.get(windowId)
    if (!force && guard) {
      if (this.closingWindows.has(windowId)) return
      this.closingWindows.add(windowId)
      void guard().then(allow => { if (allow) this.closeWindow(windowId, true) })
        .finally(() => this.closingWindows.delete(windowId))
      return
    }
    if (this.standalone) {
      this.standalone.close()
      return
    }
    this.closeGuards.delete(windowId)
    const closing = this.snapshot.runtime.windows.find((w) => w.id === windowId)
    if (closing) {
      // Group 2: 窗口关闭时记录位置和大小
      this.persistWindowGeometry(closing.appId, {
        x: closing.x,
        y: closing.y,
        width: closing.width,
        height: closing.height,
      })
    }
    this.update({
      runtime: {
        windows: this.snapshot.runtime.windows.filter((w) => w.id !== windowId),
      },
    })
    if (closing && this.snapshot.apps.some(app => app.id === closing.appId && app.workspaceRevoked)) this.publishApps()
  }

  minimizeWindow(windowId: string) {
    const order = this.nextMinimizedOrder++
    this.update({
      runtime: {
        windows: this.snapshot.runtime.windows.map((w) =>
          w.id === windowId ? minimizedWindow(w, order) : w,
        ),
      },
    })
  }

  toggleMaximizeWindow(windowId: string) {
    this.update({
      runtime: {
        windows: this.snapshot.runtime.windows.map((w) =>
          w.id === windowId
            ? {
                ...w,
                state:
                  w.state === 'maximized'
                    ? ('windowed' as const)
                    : ('maximized' as const),
              }
            : w,
        ),
      },
    })
  }

  focusWindow(windowId: string) {
    const { windows } = this.snapshot.runtime
    if (!windows.some((w) => w.id === windowId)) return
    const nextWindows = raiseWindow(windows, windowId, windows.length + 12)
    // Clicking the window that is already in front changes nothing.
    if (nextWindows === windows) return
    this.update({ runtime: { windows: nextWindows } })
  }

  updateWindowGeometry(
    windowId: string,
    geometry: Partial<WindowGeometry>,
  ) {
    this.update({
      runtime: {
        windows: this.snapshot.runtime.windows.map((w) => {
          if (w.id !== windowId) return w
          const next = { ...w, ...geometry }
          // Group 2: 实时更新窗口布局设置
          this.persistWindowGeometry(w.appId, {
            x: next.x,
            y: next.y,
            width: next.width,
            height: next.height,
          })
          return next
        }),
      },
    })
  }

  /**
   * Minimize all visible windows ("return to desktop").
   */
  returnToDesktop() {
    const visibleWindowIds = [...this.snapshot.runtime.windows]
      .filter((w) => w.state !== 'minimized')
      .sort((a, b) => a.zIndex - b.zIndex)
      .map((w) => w.id)

    const minimizedOrderMap = new Map(
      visibleWindowIds.map((id, i) => [id, this.nextMinimizedOrder + i]),
    )
    this.nextMinimizedOrder += visibleWindowIds.length
    this.shownDesktopWindowIds = visibleWindowIds

    this.update({
      runtime: {
        windows: this.snapshot.runtime.windows.map((w) =>
          w.state === 'minimized'
            ? w
            : minimizedWindow(w, minimizedOrderMap.get(w.id) ?? null),
        ),
        isSystemSidebarOpen: false,
      },
    })
  }

  /**
   * The taskbar's "Show desktop": minimizes every window, and when nothing has
   * been brought back since, a second press restores the windows it hid in
   * their old stacking order.
   */
  toggleShowDesktop() {
    const { windows } = this.snapshot.runtime
    if (windows.some((w) => w.state !== 'minimized')) {
      this.returnToDesktop()
      return
    }
    const hidden = this.shownDesktopWindowIds
    this.shownDesktopWindowIds = []
    // `hidden` is bottom-to-top, so later entries land higher.
    let top = windows.reduce((max, w) => Math.max(max, w.zIndex), 10 + windows.length)
    const restored = new Map<string, number>()
    for (const id of hidden) {
      if (windows.some((w) => w.id === id)) restored.set(id, ++top)
    }
    if (restored.size === 0) return
    this.update({
      runtime: {
        windows: windows.map((w) => {
          const zIndex = restored.get(w.id)
          const app = findDesktopAppById(this.snapshot.apps, w.appId)
          if (zIndex === undefined || !app) return w
          return { ...w, state: restoredWindowState(app, w), minimizedOrder: null, zIndex }
        }),
      },
    })
  }

  /**
   * A taskbar click on an app that has windows: minimizes its window when it
   * is in front, otherwise restores and raises its front-most window (or the
   * one minimized last). Returns false when the app has no window, so the
   * caller launches it.
   */
  activateTaskbarApp(appId: string): boolean {
    const own = this.snapshot.runtime.windows.filter((w) => w.appId === appId)
    if (own.length === 0) return false
    const front = this.getWindowLayerModel().topWindow
    if (front?.appId === appId) {
      if (front.app.manifest.allowMinimize) this.minimizeWindow(front.id)
      return true
    }
    const visible = own.filter((w) => w.state !== 'minimized')
    const target = visible.length > 0
      ? visible.reduce((a, b) => (b.zIndex > a.zIndex ? b : a))
      : own.reduce((a, b) => ((b.minimizedOrder ?? 0) > (a.minimizedOrder ?? 0) ? b : a))
    this.openAppWindow(appId, { windowId: target.id })
    return true
  }

  /**
   * Normalise all open window positions for a new viewport size.
   */
  normalizeOpenWindowsForViewport(
    viewportSize: { width: number; height: number },
    safeArea?: { top: number; bottom: number; left: number; right: number },
  ) {
    const resolvedSafeArea = safeArea ?? { top: 0, bottom: 0, left: 0, right: 0 }
    const insets = desktopWorkspaceInsets(this.snapshot.runtime.isTaskbarPinned)
    const bounds = getDesktopWindowWorkspaceBounds({
      safeArea: resolvedSafeArea,
      topInset: resolvedSafeArea.top + insets.top,
      leftInset: insets.left,
      viewportSize,
    })
    this.lastViewportBounds = bounds

    let changed = false
    const nextWindows = this.snapshot.runtime.windows.map((w, i) => {
      const app = findDesktopAppById(this.snapshot.apps, w.appId)
      if (!app) return w
      const normalizedGeometry = this.normalizeWindowGeometry(app, w, i, bounds)
      const geometry = {
        ...normalizedGeometry,
        x: clamp(
          normalizedGeometry.x,
          bounds.minX,
          bounds.maxRight - normalizedGeometry.width,
        ),
        y: clamp(
          normalizedGeometry.y,
          bounds.minY,
          bounds.maxBottom - normalizedGeometry.height,
        ),
      }
      if (sameWindowGeometry(w, geometry)) return w
      changed = true
      this.persistWindowGeometry(w.appId, geometry)
      return { ...w, ...geometry }
    })

    if (changed) {
      this.update({ runtime: { windows: nextWindows } })
    }
  }

  // ========================================================================
  // Layout actions (操作 Group 4 + Group 5)
  // ========================================================================

  /**
   * Handle drag-stop with proposal-compliant collision rules
   * (see `applyDragCollision` in layout.ts):
   *
   * 1. **Empty target footprint** → place directly, 100% success
   * 2. **Occupied** → bump every displaced item to the nearest position
   *    where its full footprint fits (same page only)
   * 3. **Nothing fits** → same-page reorder for all-1×1 pages,
   *    otherwise the drop reverts
   *
   * Drag logic is intentionally separate from resize reflow.
   */
  handleGridDragStop(
    pageId: string,
    oldItem: { i: string; x: number; y: number; w: number; h: number } | null,
    newItem: { i: string; x: number; y: number; w: number; h: number } | null,
  ) {
    if (!newItem) return
    const positionChanged =
      !oldItem ||
      oldItem.x !== newItem.x ||
      oldItem.y !== newItem.y ||
      oldItem.w !== newItem.w ||
      oldItem.h !== newItem.h

    if (!positionChanged) return

    const { layoutState, resolvedLayout, formFactor } = this.snapshot
    if (!layoutState || !resolvedLayout) return

    const { gridCols: cols, gridRows: rows } = this.snapshot.runtime
    const order: ScanOrder = formFactor === 'mobile' ? 'row-major' : 'col-major'

    // Collide against the page *as displayed*: auto-placed items only have
    // a position in `resolvedLayout`. Resolving them on the unpositioned
    // `layoutState` page ignored them as occupants and, worse, re-derived
    // their tail slot after the drop, so every auto item on the page slid
    // along behind the dragged one.
    const resolvedPageIndex = resolvedLayout.pages.findIndex((page) => page.id === pageId)
    if (resolvedPageIndex < 0) return
    const nextPage = applyDragCollision(
      resolvedLayout.pages[resolvedPageIndex],
      oldItem,
      newItem,
      cols,
      rows,
      order,
    )
    if (nextPage === resolvedLayout.pages[resolvedPageIndex]) return

    // Commit the layout *as displayed*, with the target page replaced by the
    // collision result. `resolveLayout` places every item of `layoutState`
    // on some page (creating overflow pages when needed), so taking its
    // pages wholesale keeps items that a shrunken grid pushed off the page
    // they are stored on: replacing only the target page with its resolved
    // contents used to drop those (they were stored on the target page but
    // displayed elsewhere), together with their config such as note text.
    // Auto-placed items keep `placementType: 'auto'`, so a later resize may
    // still reflow them. An item this grid cannot show where it was saved
    // keeps that saved place unless the drop moved it.
    const pages = keepUnshownPositions(
      layoutState,
      resolvedLayout,
      resolvedLayout.pages.map((page, index) => (index === resolvedPageIndex ? nextPage : page)),
    )

    this.update({ layoutState: { ...layoutState, pages } })
    this.commitArrangement()
  }

  moveItemBetweenPages(itemId: string, direction: -1 | 1) {
    const { layoutState, resolvedLayout, formFactor } = this.snapshot
    if (!layoutState || !resolvedLayout) return

    const resolvedPageIndex = resolvedLayout.pages.findIndex((page) =>
      page.items.some((item) => item.id === itemId),
    )
    if (resolvedPageIndex < 0) return

    const currentPageIndex = layoutState.pages.findIndex((page) =>
      page.items.some((item) => item.id === itemId),
    )
    if (currentPageIndex < 0) return

    const item = layoutState.pages[currentPageIndex].items.find(
      (entry) => entry.id === itemId,
    )
    if (!item) return

    const targetPageIndex = resolvedPageIndex + direction
    if (targetPageIndex < 0) return

    const nextPages = layoutState.pages.map((page) => ({
      ...page,
      items: [...page.items],
    }))

    // `resolvedLayout` may contain overflow pages that do not exist in
    // `layoutState` yet, so the target index can be more than one page past
    // the end — create every missing page, not just one.
    while (targetPageIndex >= nextPages.length) {
      nextPages.push({
        id: `${formFactor}-page-${nextPages.length + 1}`,
        items: [],
      })
    }

    nextPages[currentPageIndex].items = nextPages[currentPageIndex].items.filter(
      (entry) => entry.id !== itemId,
    )
    nextPages[targetPageIndex].items.push({
      ...item,
      x: undefined,
      y: undefined,
      slotIndex: undefined,
      preferredPage: targetPageIndex,
      placementType: 'manual',
    })

    this.update({
      layoutState: { ...layoutState, pages: nextPages },
      runtime: { contextMenu: null, resizingItemId: null },
    })
    const placed = this.snapshot.resolvedLayout?.pages.flatMap((page, pageIndex) =>
      page.items.flatMap((entry) => (entry.id === itemId ? [{ pageIndex, entry }] : [])),
    )[0]
    const moved = this.snapshot.layoutState
    if (placed && moved) {
      this.update({
        layoutState: {
          ...moved,
          pages: this.snapshot.resolvedLayout!.pages.map((page, pageIndex) => ({
            id: page.id,
            items: [
              ...(moved.pages[pageIndex]?.items.filter((entry) => entry.id !== itemId) ?? []),
              ...(pageIndex === placed.pageIndex ? [placed.entry] : []),
            ],
          })),
        },
      })
    }
    this.commitArrangement()
  }

  /**
   * Gives a widget the cells its resize handles were let go on, kept within its size limits and the grid. Items in
   * the way make room as they do for a drop; when they cannot, the widget keeps its size. Returns its cells after.
   */
  resizeWidget(itemId: string, next: GridRect): GridRect | null {
    const page = this.snapshot.resolvedLayout?.pages.find((entry) => entry.items.some((item) => item.id === itemId))
    const item = page?.items.find((entry) => entry.id === itemId)
    if (!page || item?.type !== 'widget' || item.x === undefined || item.y === undefined) return null
    const { gridCols: cols, gridRows: rows } = this.snapshot.runtime
    const size = clampWidgetSize(item.widgetType, next, { cols, rows })
    const target = { i: itemId, x: clamp(next.x, 0, cols - size.w), y: clamp(next.y, 0, rows - size.h), ...size }
    this.handleGridDragStop(page.id, { i: itemId, x: item.x, y: item.y, w: item.w, h: item.h }, target)
    const placed = this.snapshot.resolvedLayout?.pages.find((entry) => entry.id === page.id)?.items.find((entry) => entry.id === itemId)
    if (!placed || placed.x === undefined || placed.y === undefined) return null
    return { x: placed.x, y: placed.y, w: placed.w, h: placed.h }
  }

  /** Saves part of a widget's own settings (a note's text, a player's folder) into its `.widget` file. */
  updateWidgetConfig(itemId: string, patch: Record<string, unknown>) {
    const { layoutState } = this.snapshot
    const entry = this.getDesktopEntry(itemId)
    if (!layoutState || entry?.kind !== 'widget') return

    const raw = { ...entry.raw, ...patch, widget: entry.widget }
    this.desktopEntries = this.desktopEntries.map((other) => (other === entry ? { ...entry, raw } : other))
    this.update({
      layoutState: {
        ...layoutState,
        pages: layoutState.pages.map((page) => ({
          ...page,
          items: page.items.map((item) =>
            item.id === itemId && item.type === 'widget'
              ? { ...item, config: { ...item.config, ...patch } }
              : item,
          ),
        })),
      },
    })
    if (!this.canEditDesktop()) return
    void this.writeFolder(() => writeDesktopItem(entry.name, widgetText(raw)))
  }

  /**
   * Puts the desktop of this kind of device back in the default arrangement. The Desktop folder, the desktops of the
   * other kinds and open windows are left alone.
   */
  restoreLayout(): boolean {
    if (!desktopSession.scope || this.snapshot.scenario !== 'normal') return false
    const current = desktopSession.value('layout')
    desktopSession.change('layout', { v: SESSION_FORMAT, reset: current.reset + 1, why: 'restore' })
    this.relayoutFromFolder()
    return true
  }

  /**
   * Writes back the default items the Desktop folder no longer has (by what they open, not by name). Returns how
   * many were added, or null when the folder could not be read or written.
   */
  async restoreMissingItems(): Promise<number | null> {
    if (!this.defaultPayload) return null
    const seq = this.initSeq
    if (!this.desktopFolderAvailable && this.snapshot.scenario === 'normal') {
      const folder = await this.listFolder()
      if (this.isStaleInit(seq)) return null
      if (folder.unavailable) {
        this.setFailure(translateNow('desktop.folder.saveFailed'))
        return null
      }
      this.acceptFolder(folder)
    }
    if (!this.canEditDesktop()) return null

    const missing: DesktopSeedItem[] = []
    const present = new Set(this.desktopEntries.map(desktopEntryTarget))
    const taken = new Set(this.desktopEntries.map((entry) => entry.name))
    for (const item of desktopSeed(translateNow)) {
      const entry = parseDesktopEntry({ name: item.name, kind: 'file', size: 0, mtime: 0, text: item.text })
      if (present.has(desktopEntryTarget(entry))) continue
      const dot = item.name.lastIndexOf('.')
      const name = uniqueFileName(item.name.slice(0, dot), item.name.slice(dot), taken)
      taken.add(name)
      missing.push({ name, text: item.text })
      this.desktopEntries = [...this.desktopEntries, { ...entry, name }]
    }
    if (missing.length) {
      let saved = false
      await this.writeFolder(async () => {
        for (const item of missing) await writeDesktopItem(item.name, item.text, { create: true })
        saved = true
      })
      if (!saved || this.isStaleInit(seq)) return null
    }
    this.relayoutFromFolder()
    return missing.length
  }

  async restoreDefaults() {
    return (await this.restoreMissingItems()) !== null && this.restoreLayout()
  }

  async loadDesktopFolder() {
    if (!this.standalone || this.desktopFolderAvailable) return
    const seq = this.initSeq
    const folder = await this.listFolder()
    if (this.isStaleInit(seq) || folder.unavailable) return
    this.acceptFolder(folder)
    this.relayoutFromFolder()
  }

  // ========================================================================
  // Preferences / settings (操作 Group 1: 外观设置)
  // ========================================================================

  applySettings(
    values: SystemPreferencesInput,
    callbacks: {
      setLocale: (locale: SupportedLocale) => void
      setThemeMode: (mode: ThemeMode) => void
      viewportSize: { width: number; height: number }
    },
  ) {
    const nextDeadZone: DeadZone = {
      top: values.deadZoneTop,
      bottom: values.deadZoneBottom,
      left: values.deadZoneLeft,
      right: values.deadZoneRight,
    }
    const nextWindowAppearance: WindowAppearancePreferences = {
      titleBarOpacity: values.titleBarOpacity,
      backgroundOpacity: values.backgroundOpacity,
    }

    // locale & theme are managed by their own Providers
    callbacks.setLocale(values.locale)
    callbacks.setThemeMode(values.theme as ThemeMode)

    writeJson(windowAppearanceStorageKey, nextWindowAppearance)

    const { layoutState, formFactor } = this.snapshot
    writeJson(deadZoneStorageKey(formFactor), nextDeadZone)
    this.update({
      layoutState: layoutState
        ? { ...layoutState, deadZone: nextDeadZone }
        : layoutState,
      appearance: {
        windowAppearance: nextWindowAppearance,
        deadZone: nextDeadZone,
      },
    })

    if (this.snapshot.formFactor === 'desktop') {
      this.normalizeOpenWindowsForViewport(callbacks.viewportSize)
    }
  }

  /** Window opacity from the account (AccountAppearanceSync); the Settings app saves it through applySettings. */
  setWindowAppearance(next: WindowAppearancePreferences) {
    const current = this.snapshot.syncData.appearance.windowAppearance
    if (
      current.titleBarOpacity === next.titleBarOpacity &&
      current.backgroundOpacity === next.backgroundOpacity
    ) {
      return
    }
    writeJson(windowAppearanceStorageKey, next)
    this.update({ appearance: { windowAppearance: { ...next } } })
  }

  // ========================================================================
  // Simple setters for transient UI state (runtime)
  // ========================================================================

  setFailure(message: DesktopRuntimeState['failure']) {
    this.update({ runtime: { failure: message } })
  }

  setSelectedItemId(id: string | null) {
    this.update({ runtime: { selectedItemId: id } })
  }

  setContextMenu(menu: ContextMenuState | null) {
    this.update({ runtime: { contextMenu: menu } })
  }

  setResizingItemId(id: string | null) {
    if (id === this.snapshot.runtime.resizingItemId) return
    this.update({ runtime: { resizingItemId: id } })
  }

  setViewportProgress(progress: number) {
    if (progress === this.snapshot.runtime.viewportProgress) return
    this.update({ runtime: { viewportProgress: progress } })
  }

  toggleSystemSidebar() {
    this.update({
      runtime: { isSystemSidebarOpen: !this.snapshot.runtime.isSystemSidebarOpen },
    })
  }

  closeSystemSidebar() {
    this.update({ runtime: { isSystemSidebarOpen: false } })
  }

  /**
   * Pin (or unpin) the desktop taskbar. A pinned taskbar takes its width from
   * the window workspace, so open windows are pushed out from under it.
   * Unpinning leaves it open until the next outside click.
   */
  setTaskbarPinned(pinned: boolean, viewportSize: { width: number; height: number }) {
    if (pinned === this.snapshot.runtime.isTaskbarPinned) return
    desktopSession.change('taskbar', { ...desktopSession.value('taskbar'), pinned })
    this.update({ runtime: { isTaskbarPinned: pinned, isSystemSidebarOpen: true } })
    this.normalizeOpenWindowsForViewport(viewportSize)
  }

  /** Pin an app to the end of the desktop taskbar, or unpin it. */
  setTaskbarAppPinned(appId: string, pinned: boolean) {
    const current = this.snapshot.runtime.taskbarAppIds
    if (current.includes(appId) === pinned) return
    const next = pinned ? [...current, appId] : current.filter((id) => id !== appId)
    desktopSession.change('taskbar', { ...desktopSession.value('taskbar'), apps: next })
    this.update({ runtime: { taskbarAppIds: next } })
  }

  /**
   * Move a taskbar button to `index` among the buttons the taskbar shows.
   * Pinned apps keep their new order across reloads; running ones that are
   * not pinned keep their place for the session.
   */
  moveTaskbarApp(appId: string, index: number) {
    const order = this.getTaskbarApps().map((item) => item.appId)
    const from = order.indexOf(appId)
    if (from < 0 || from === index) return
    order.splice(from, 1)
    order.splice(index, 0, appId)
    const pinned = this.snapshot.runtime.taskbarAppIds
    // Pinned apps the taskbar cannot show (not installed here) stay pinned.
    const taskbarAppIds = [
      ...order.filter((id) => pinned.includes(id)),
      ...pinned.filter((id) => !order.includes(id)),
    ]
    if (JSON.stringify(taskbarAppIds) !== JSON.stringify(pinned)) {
      desktopSession.change('taskbar', { ...desktopSession.value('taskbar'), apps: taskbarAppIds })
    }
    this.update({ runtime: { taskbarAppIds, taskbarAppOrder: order } })
  }

  logActivity(message: string, locale: string) {
    const stamp = new Intl.DateTimeFormat(locale, {
      hour: '2-digit',
      minute: '2-digit',
      second: '2-digit',
    }).format(new Date())

    this.update({
      runtime: {
        activityLog: [
          `${stamp} · ${message}`,
          ...this.snapshot.runtime.activityLog,
        ].slice(0, 8),
      },
    })
  }

  // ========================================================================
  // Derived data (computed from snapshot, no state change)
  // ========================================================================

  getWindowLayerModel() {
    const { apps } = this.snapshot
    const { windows } = this.snapshot.runtime
    const cached = this.windowLayerModelCache
    if (cached && cached.apps === apps && cached.windows === windows) {
      return cached.model
    }
    const model = createDesktopWindowLayerDataModel(apps, windows)
    this.windowLayerModelCache = { apps, windows, model }
    return model
  }

  /**
   * The desktop taskbar's app buttons: pinned apps in pinned order, then the
   * other apps with open windows in the order they were opened. Buttons the
   * user has dragged keep that order ahead of the rest.
   */
  getTaskbarApps(): TaskbarAppItem[] {
    const { apps } = this.snapshot
    const { windows, taskbarAppIds, taskbarAppOrder } = this.snapshot.runtime
    const cached = this.taskbarAppsCache
    if (
      cached &&
      cached.apps === apps &&
      cached.windows === windows &&
      cached.taskbarAppIds === taskbarAppIds &&
      cached.taskbarAppOrder === taskbarAppOrder
    ) {
      return cached.items
    }
    const frontAppId = this.getWindowLayerModel().topWindow?.appId
    const pinned = new Set(taskbarAppIds)
    const rank = (id: string) => {
      const index = taskbarAppOrder.indexOf(id)
      return index < 0 ? taskbarAppOrder.length : index
    }
    const ids = [...new Set([...taskbarAppIds, ...windows.map((w) => w.appId)])].sort(
      (a, b) => rank(a) - rank(b),
    )
    const items = ids.flatMap((appId): TaskbarAppItem[] => {
      const app = findDesktopAppById(apps, appId)
      if (!app) return []
      return [{
        appId: app.id,
        accent: app.accent,
        iconKey: app.iconKey,
        iconUrl: app.iconUrl,
        labelKey: app.labelKey,
        text: app.text,
        pinned: pinned.has(app.id),
        windowCount: windows.filter((w) => w.appId === app.id).length,
        active: frontAppId === app.id,
      }]
    })
    // Window drags replace `windows` on every move; keep the old array when
    // nothing the taskbar shows has changed.
    const same =
      cached !== null &&
      cached.items.length === items.length &&
      cached.items.every((item, i) => {
        const next = items[i]
        return (Object.keys(next) as Array<keyof TaskbarAppItem>).every((key) => next[key] === item[key])
      })
    const result = same && cached ? cached.items : items
    this.taskbarAppsCache = { apps, windows, taskbarAppIds, taskbarAppOrder, items: result }
    return result
  }

  getResolvedDeadZone(): DeadZone {
    return (
      this.snapshot.syncData.appearance.deadZone ??
      this.defaultPayload?.layout.deadZone ?? { top: 0, bottom: 0, left: 0, right: 0 }
    )
  }

  // ========================================================================
  // Private helpers
  // ========================================================================

  /** Group 2: 持久化窗口几何信息（内存立即更新，localStorage 写入合并） */
  private persistWindowGeometry(appId: string, geometry: WindowGeometry) {
    if (sameWindowGeometry(this.windowGeometryByApp[appId], geometry)) return
    this.windowGeometryByApp = { ...this.windowGeometryByApp, [appId]: geometry }
    if (this.geometryWriteTimer !== null) return
    this.geometryWriteTimer = window.setTimeout(
      () => this.flushGeometryWrite(),
      DesktopUIStore.GEOMETRY_WRITE_DELAY,
    )
  }

  private flushGeometryWrite() {
    if (this.geometryWriteTimer === null) return
    window.clearTimeout(this.geometryWriteTimer)
    this.geometryWriteTimer = null
    if (this.layoutUserId) writeJson(this.windowGeometryKey(), this.windowGeometryByApp)
  }

  private normalizeWindowGeometry(
    app: AppDefinition,
    geometry: Partial<WindowGeometry> | undefined,
    index: number,
    viewportBounds: ReturnType<typeof getDesktopWindowWorkspaceBounds>,
  ): WindowGeometry {
    const sizing = resolveDesktopWindowSizing(app)
    const minWidth = Math.min(sizing.minWidth, viewportBounds.maxWidth)
    const minHeight = Math.min(sizing.minHeight, viewportBounds.maxHeight)
    const fixed = app.manifest.resizable === false
    const width = clamp(
      (fixed ? undefined : geometry?.width) ?? sizing.width,
      minWidth,
      viewportBounds.maxWidth,
    )
    const height = clamp(
      (fixed ? undefined : geometry?.height) ?? sizing.height,
      minHeight,
      viewportBounds.maxHeight,
    )
    const defaultX = viewportBounds.minX + 24 + (index % 4) * 36
    // New windows open below the desktop's floating avatar.
    const defaultY = viewportBounds.minY + desktopAvatarRowHeight + (index % 3) * 32
    const positionBounds = getDesktopWindowPositionBounds(viewportBounds, {
      width,
      height,
    })
    return {
      width,
      height,
      x: clamp(geometry?.x ?? defaultX, positionBounds.minX, positionBounds.maxX),
      y: clamp(geometry?.y ?? defaultY, positionBounds.minY, positionBounds.maxY),
    }
  }
}

// ---------------------------------------------------------------------------
// Singleton + React context + hooks
// ---------------------------------------------------------------------------

/** Global store instance. */
export const desktopUIStore = new DesktopUIStore()

const DesktopUIStoreContext = createContext<DesktopUIStore>(desktopUIStore)

export const DesktopUIStoreProvider = DesktopUIStoreContext.Provider

export function useDesktopUIStore() {
  return useContext(DesktopUIStoreContext)
}

/**
 * Subscribe to the full snapshot.
 */
export function useDesktopUISnapshot() {
  const store = useDesktopUIStore()
  return useSyncExternalStore(store.subscribe, store.getSnapshot)
}

// ---------------------------------------------------------------------------
// Convenience selector hooks
// ---------------------------------------------------------------------------

/** 需要同步的完整数据 */
export function useDesktopSyncData() {
  return useDesktopUISnapshot().syncData
}

/** Group 1: 外观设置 */
export function useAppearanceSettings() {
  return useDesktopUISnapshot().syncData.appearance
}

/** Group 2: 窗口布局设置 */
export function useWindowLayoutSettings() {
  return useDesktopUISnapshot().syncData.windowLayout
}

/** Group 3: AppItem 配置 */
export function useAppItemConfig() {
  return useDesktopUISnapshot().syncData.appItemConfig
}

/** Group 4: AppItem 布局 */
export function useAppItemLayout() {
  return useDesktopUISnapshot().syncData.appItemLayout
}

/** Group 5: 小部件布局配置 */
export function useWidgetLayout() {
  return useDesktopUISnapshot().syncData.widgetLayout
}

/** 解析后的 App 列表（带 loader） */
export function useDesktopApps() {
  return useDesktopUISnapshot().apps
}

/** 布局状态 */
export function useDesktopLayout() {
  const snap = useDesktopUISnapshot()
  return {
    layoutState: snap.layoutState,
    resolvedLayout: snap.resolvedLayout,
  }
}

/** Phone or desktop as the shell decided it (`max-width: 768px`): an app follows this, not a breakpoint of its own. */
export function useFormFactor(): FormFactor {
  const store = useDesktopUIStore()
  return useSyncExternalStore(store.subscribe, () => store.getSnapshot().formFactor)
}

/** 运行时瞬态 */
export function useDesktopRuntime() {
  return useDesktopUISnapshot().runtime
}

/** 加载状态 */
export function useDesktopUIStatus() {
  const snap = useDesktopUISnapshot()
  return { status: snap.status, error: snap.error }
}
