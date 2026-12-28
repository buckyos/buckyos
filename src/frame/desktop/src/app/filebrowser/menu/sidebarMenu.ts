/**
 * Context menu of the navigation area (favorites, folder tree, AI topics,
 * collections, the computer). Built as the same `FileMenuSection[]` data the
 * file list uses, so the desktop popup and the phone's action sheet render it
 * unchanged. Commands carry the `nav-` prefix: they act on the row that was
 * pressed, never on the pane's selection.
 */

import type { FileMenuAction, FileMenuIcon, FileMenuLabel, FileMenuSection } from './types'

export type SidebarMenuTarget =
  /** A folder of the tree: a Zone folder or one of the computer. */
  | { kind: 'folder'; url: string; name: string; root?: boolean; mount?: boolean; locked?: boolean }
  /** A fixed place (My files, Recent, Published, Library) or a pinned folder. */
  | { kind: 'place'; url: string; name: string; pinned?: boolean }
  | { kind: 'topic'; url: string; name: string }
  | { kind: 'collection'; url: string; name: string }

export interface SidebarMenuContext {
  target: SidebarMenuTarget
  /** The row's location is in the pinned list. */
  pinned: boolean
  canOpenInNewTab: boolean
  canOpenInRightPane: boolean
  /** This backend can add and remove mounts. */
  mounts: boolean
}

const label = (key: string, fallback: string): FileMenuLabel => ({ key: `filebrowser.menu.${key}`, fallback })

function action(command: string, labelValue: FileMenuLabel, icon: FileMenuIcon, extra?: Partial<FileMenuAction>): FileMenuAction {
  return { type: 'action', id: command, command, label: labelValue, icon, ...extra }
}

/** DFS path depth of a location (`dfs:///home/alice` → 2); 0 for anything else. */
const dfsDepth = (url: string) => (url.startsWith('dfs://') ? url.slice('dfs://'.length).split('/').filter(Boolean).length : 0)

export function buildSidebarMenu(context: SidebarMenuContext): FileMenuSection[] {
  const { target } = context
  const open: FileMenuSection = [action('nav-open', label('open', 'Open'), 'open')]
  if (context.canOpenInNewTab) open.push(action('nav-open-new-tab', label('openNewTab', 'Open in new tab'), 'open-new-tab'))
  if (context.canOpenInRightPane) open.push(action('nav-open-right', label('openRight', 'Open in right pane'), 'open-right'))

  const zoneFolder = target.url.startsWith('dfs://')
  const copyPath = action('nav-copy-path', label('copyPath', 'Copy path'), 'copy')
  const pin = context.pinned
    ? action('nav-unpin', label('unpin', 'Remove from favorites'), 'unpin')
    : action('nav-pin', label('pin', 'Add to favorites'), 'pin')

  if (target.kind === 'topic') return [open]
  if (target.kind === 'collection') return [open]
  if (target.kind === 'place') {
    // "Recent" is a view: it has no path to copy and nothing to pin.
    const extras = zoneFolder ? [copyPath, ...(target.pinned ? [pin] : [])] : []
    return extras.length ? [open, extras] : [open]
  }

  if (target.locked) return [[copyPath]]
  const refresh = action('nav-refresh', label('refresh', 'Refresh'), 'refresh')
  // The computer's folders: the tree only opens them; changes are made in the file list.
  if (!zoneFolder) return [open, [copyPath, refresh]]

  const sections: FileMenuSection[] = [open]
  sections.push([
    action('nav-new-folder', label('newFolder', 'New folder'), 'new-folder'),
    ...(context.mounts && !target.mount ? [action('nav-add-mount', label('addMount', 'Add mount…'), 'mount')] : []),
  ])
  sections.push([copyPath, pin, refresh])
  const depth = dfsDepth(target.url)
  const manage: FileMenuSection = []
  if (!target.root) manage.push(action('nav-rename', label('rename', 'Rename…'), 'rename'))
  if (depth >= 2 && !target.mount) manage.push(action('nav-share', label('share', 'Share…'), 'share'))
  manage.push(action('nav-permissions', label('permissions', 'Permissions…'), 'permissions'))
  sections.push(manage)
  if (!target.root) {
    sections.push([
      target.mount
        ? action('nav-unmount', label('unmount', 'Remove mount…'), 'unmount', { danger: true })
        : action('nav-delete', label('delete', 'Delete'), 'trash', { danger: true }),
    ])
  }
  return sections
}
