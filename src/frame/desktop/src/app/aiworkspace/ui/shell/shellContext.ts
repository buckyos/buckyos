/* What the chrome of one open workspace shares (UI improvement §3, §12.1): the top-level view, the
 * active Surface, the right panel, dialogs, the personal layout preferences, the window size class and
 * whether this is a phone (§16). Layout preferences live in the user work state under the `ui:` prefix;
 * none of this is a document write. */

import { createContext, useContext } from 'react'
import { isPhoneSystem } from '../../../../components/shareTypes'
import { useFormFactor } from '../../../../models/DesktopUIDataModel'
import type { FormFactor } from '../../../../models/ui'
import type { AiwsClient } from '../../api/client'
import type { EntityEnvelope, WorkspaceInfo } from '../../api/types'
import { localizedLabels } from '../../i18n'
import { workspacePageUrl, WORKSPACE_ROUTE, zoneOrigin } from '../../links'
import { useStore, useUserState } from '../../state/hooks'
import { CANVAS_MODES, type CanvasMode } from '../blocks/registry'
import type { OfflineActions } from '../WorkspaceView'

/** `show` is a show's stage: never stored, it takes over the window until the show ends (第三期规划 §7.2). */
export type TopMode = 'sources' | 'canvas' | 'show'

/** The side drawer shows one kind of content at a time (UI 框架 PRD §3.2): the collaboration content went to the
 * members and permissions entry, the change status to the status panel (§4.5). */
export type SideTab = 'inspector' | 'relations' | 'annotations'
export const SIDE_TAB_LABEL: Readonly<Record<SideTab, string>> = localizedLabels({
  inspector: 'aiworkspace.shell.side.inspector', relations: 'aiworkspace.shell.side.relations', annotations: 'aiworkspace.shell.side.annotations',
})
/** Properties are the floating properties panel, not a tab (UI 框架 PRD §10.2). */
export const CANVAS_SIDE_TABS: SideTab[] = ['relations', 'annotations']

export type DialogRequest =
  | { kind: 'new'; tab: 'canvas' | 'workspace' | 'template'; /** The canvas folder a new canvas goes into (画布选择器“在此新建画布”). */ folderId?: string }
  | { kind: 'share' }
  | { kind: 'export' }
  | { kind: 'import' }
  | { kind: 'help' }
  /** Workspace controls (扩展控件 P0): definitions, builds, library, export. */
  | { kind: 'extensions'; defId?: string; /** M15: open on “upgrade all” of the controls with a newer version in the library. */ upgradeAll?: boolean }
  /** Export → Save as template… (扩展控件 P3, Q32). */
  | { kind: 'save-template' }
  | { kind: 'delete-surface'; surface: EntityEnvelope }
  /** A flow page as one document (ui/documents/PageDocument.tsx). */
  | { kind: 'page-document'; page: EntityEnvelope }

/** Personal layout preferences; "restore default layout" clears them. The tool zones' switches (and whether the status
 * bar is expanded) are the person's across Workspaces (UI 框架 PRD §4.6, §12; ui/framework/personal.ts); the grid, the
 * side drawer and the pinned extension controls are this Workspace's user state (`ui:*`). */
export interface LayoutPrefs { objectToolbar: boolean; viewToolbar: boolean; grid: boolean }
export const PREF_KEYS = { grid: 'ui:grid' } as const
export const LAYOUT_KEYS = ['ui:grid', 'ui:side', 'ui:pinned-defs', 'ui:data-layout'] as const

/** A running guide (第三期规划 §7.3): which path, which of its steps. */
export interface GuideState { pathId: string; index: number }

/** Size class of the application container (not the browser): §11 responsive rules. */
export type SizeClass = 'wide' | 'medium' | 'narrow'

// ---- phone (§16): what the shell decided (`useFormFactor`, `max-width: 768px`; TODO mobile-app-frame T4.0) — the
// Desktop, or the shared standalone page at `/workspace`. A Workspace's own origin has no shell: its page decides once,
// as it starts, and says so through PageFormFactor. A container width (the size class below) never makes a phone.

/** The form factor a page outside the Desktop's shell decided for itself (a Workspace's own origin). */
export const PageFormFactor = createContext<FormFactor | null>(null)

const PHONE_WIDTH = 768

export function workspaceFormFactor(): FormFactor {
  const { width, height, orientation } = window.screen
  const rotated = orientation?.type.startsWith('landscape') && orientation.angle % 180 !== 0
  const narrow = window.matchMedia?.(`(max-width: ${PHONE_WIDTH}px)`).matches
  return narrow || (Math.min(width, height) <= PHONE_WIDTH && (rotated || isPhoneSystem(navigator))) ? 'mobile' : 'desktop'
}

export function usePhone(): boolean {
  const page = useContext(PageFormFactor)
  const shell = useFormFactor()
  return (page ?? shell) === 'mobile'
}

export interface ShellApi {
  /** Workspace-level calls outside the open session (create, clone, import, export). */
  client: AiwsClient
  /** Leave the workspace (after the leave check) and show the list. */
  close: () => void
  openWorkspaceList: () => void
  openWorkspace: (workspaceId: string, conversation?: boolean) => void
  offline: OfflineActions
  topMode: TopMode
  setTopMode: (mode: TopMode) => void
  surfaces: EntityEnvelope[]
  activeSurface: EntityEnvelope | null
  selectSurface: (surfaceId: string) => void
  side: SideTab | null
  setSide: (tab: SideTab | null) => void
  openDialog: (request: DialogRequest) => void
  /** "成员与权限…" (UI 框架 PRD §4.2, §8.1): the data mode with the Workspace's permission editor as its tab. */
  openPermissions: () => void
  prefs: LayoutPrefs
  setPref: (key: keyof LayoutPrefs, value: boolean) => void
  resetLayout: () => void
  size: SizeClass
  /** A phone (§16): the canvas only, with one toolbar — a free canvas in view mode, a flow page in edit mode (§16.5);
   * nothing about it is written to the shared work state. */
  phone: boolean
  /** Developer tools are shown (dev server or dev override). */
  devTools: boolean
  /** Who this window acts as; a dev-override identity has no login session to end; a guest came through a public link;
   * a restricted session (Limited account, External DID) owns no workspace (hybrid SSO, from the current identity). */
  identity: { principal: string | null; dev: boolean; guest: boolean; restricted: boolean }
  /** Log out through the Desktop's sign-in flow (after the workspace's leave check). */
  logout: () => void
  /** A guest signs in (the Desktop login, coming back to this address). */
  login: () => void
  home: (() => void) | null
  /** Offline actions (prepare, take over, reopen) run one at a time; their failure stays visible. */
  runOffline: (label: string, work: () => Promise<void>) => void
  offlineBusy: string | null
  offlineError: string | null
  clearOfflineError: () => void
  /** Open "开始放映" (第三期规划 §7.2), optionally for a path and its first step. */
  startShow: (request?: { pathId?: string | null; stepId?: string | null }) => void
  /** The running guide, if any; `setGuide(null)` ends it. */
  guide: GuideState | null
  setGuide: (guide: GuideState | null) => void
}

export const ShellContext = createContext<ShellApi | null>(null)

/** The canvas sub-mode (user work state `canvas:mode`); a phone views a free canvas and edits a flow page (§16.5),
 * and leaves the stored mode alone. Not chosen yet: a guest of a public link who may not change the document views it
 * (and its controls run, Q27; owner 11-12), everyone else edits. */
export function useCanvasMode(): CanvasMode {
  const shell = useContext(ShellContext)
  const store = useStore()
  const state = useUserState<CanvasMode>('canvas:mode')
  if (shell?.phone) return shell.activeSurface && shell.activeSurface.layout?.mode !== 'free' ? 'edit' : 'view'
  if (state && CANVAS_MODES.includes(state)) return state
  return shell?.identity.guest && !store.session.info().capabilities.includes('update') ? 'view' : 'edit'
}

export const ZOOM_PRESETS = [25, 50, 75, 100, 150, 200]

/** The grant subject of a public link (store `PUBLIC_SUBJECT`): everyone, signed in or not — and what the
 * one-click public link grants (§8.3). */
export const PUBLIC_SUBJECT = 'public'
export const PUBLIC_LINK_CAPABILITIES = ['read', 'comment'] as const

/** An access link (§8.3): it names the workspace and Surface, carries no credential and grants nothing — the
 * Workspace's own origin `aiws-<id>.<zone>/<workspace>/<surface>?id=` (T4-8). A deployment without a host has no
 * page of the workspace to link to: the list is named instead. */
export function shareLink(info: WorkspaceInfo, surface: EntityEnvelope | null): string {
  return workspacePageUrl(info.public_base, info.title, surface ? { id: surface.entity_id, title: surface.title ?? surface.name ?? '' } : null) ?? `${zoneOrigin()}${WORKSPACE_ROUTE}`
}

export function useShell(): ShellApi {
  const shell = useContext(ShellContext)
  if (!shell) throw new Error('aiworkspace: no workspace shell in context')
  return shell
}
