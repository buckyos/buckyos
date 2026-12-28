import type { FileMenuContext } from './types'
import { downloadWay } from '../data/downloads'
import { folderOps } from '../data/folderOps'
import { permissionSource } from '../data/permissions'
import { dfsPathOf } from '../data/urls'

export interface CommandState {
  state: 'available' | 'denied' | 'unsupported' | 'loading'
  reason?: string
}
const available: CommandState = { state: 'available' }
export function commandState(command: string, ctx: FileMenuContext): CommandState {
  if (ctx.capabilities.availability === 'loading' && ['copy','copy-to','copy-other','cut','rename','move-to','move-other','delete','paste','upload','new-folder','remove-from-collection'].includes(command)) return { state: 'loading', reason: 'Permissions are loading' }
  const unsupported = (reason: string): CommandState => ({ state: 'unsupported', reason })
  if (['settings', 'new-file', 'camera'].includes(command)) return unsupported('This service does not support this action')
  if (command === 'share') {
    if (ctx.entries.length !== 1) return unsupported('Select one item to share')
    const path = ctx.entries[0]?.path
    if (!path || !path.startsWith('/') || path.split('/').filter(Boolean).length < 2) return unsupported('Only files and folders in the file system can be shared')
    if (ctx.items.some((item) => item.ref?.broken || item.entry.link?.broken)) return unsupported('The original file is unavailable')
  }
  if (command === 'permissions' || command === 'folder-permissions') {
    if (!permissionSource()) return unsupported('This service does not support permissions')
    const path = command === 'permissions' ? ctx.entries[0]?.path : dfsPathOf(ctx.currentUrl)
    if (command === 'permissions' && ctx.entries.length !== 1) return unsupported('Select one item to see its permissions')
    if (!path || !path.startsWith('/') || path === '/') return unsupported('Permissions apply to files and folders in the file system')
    if (ctx.items.some((item) => item.ref?.broken || item.entry.link?.broken)) return unsupported('The original file is unavailable')
    return available
  }
  if (['copy', 'copy-to', 'copy-other'].includes(command)) {
    // Copy only puts the selection on the clipboard (other Apps read it); copying content is the paste's business.
    if (command !== 'copy' && !folderOps().supportsCopy) return unsupported(folderOps().copyUnavailableReason ?? 'File content copying is not supported')
    if (!ctx.entries.length) return unsupported('Select a file first')
    if (ctx.entries.some((entry) => !entry.path.startsWith('/') && !entry.path.startsWith('device://'))) return unsupported('This item does not resolve to a local filesystem entity')
    if (command === 'copy-other' && !ctx.otherPath) return unsupported('Open a destination in the other pane')
  }
  // What the clipboard holds is read on paste (it may come from another App); here only the destination counts.
  if (command === 'paste' && (ctx.searching || (!ctx.capabilities.acceptsReferences && !ctx.capabilities.acceptsContent))) return unsupported('Choose a writable destination folder')
  if (ctx.busy && ['copy-to', 'copy-other', 'cut', 'paste', 'rename', 'move-to', 'move-other', 'delete', 'remove-from-collection', 'download'].includes(command)) return { state: 'loading', reason: 'Wait for the current operation to finish' }
  if (['rename', 'cut', 'move-to', 'move-other', 'delete'].includes(command)) {
    if (ctx.searching) return unsupported('Open the original location to change this file')
    if (!ctx.capabilities.acceptsContent || (command === 'delete' && ctx.capabilities.removal !== 'destroy')) return { state: 'denied', reason: 'This location is read-only' }
    if (ctx.entries.length === 0) return unsupported('Select a file first')
    if (command === 'rename' && ctx.entries.length !== 1) return unsupported('Select one file to rename')
  }
  if (['upload', 'new-folder', 'add-mount'].includes(command) && (!ctx.capabilities.acceptsContent || ctx.searching)) return unsupported('Choose a writable folder')
  if (['unmount', 'reconnect'].includes(command)) {
    if (ctx.entries.length !== 1 || !ctx.entries[0].mount) return unsupported('Select one mounted folder')
    if (!ctx.capabilities.acceptsContent) return { state: 'denied', reason: 'This location is read-only' }
    return available
  }
  if (command === 'add-existing' && !ctx.capabilities.acceptsReferences) return unsupported('This location does not accept references')
  if (['remove-from-collection', 'remove-broken'].includes(command) && (ctx.capabilities.removal !== 'remove-ref' || ctx.searching)) return unsupported('Select references in a writable collection')
  const download = command === 'download' ? downloadWay(ctx.entries) : null
  if (download?.way === 'unsupported') return unsupported(download.reason)
  if (command === 'copy-image' || command === 'send-copy') {
    if (ctx.entries.length !== 1 || ctx.entries[0].kind === 'folder') return unsupported('Select one file')
    if (command === 'send-copy' && ctx.delivery?.sendCopy !== 'ready') return { state: 'loading', reason: 'Preparing a copy' }
  }
  const op = command === 'copy-image' || command === 'send-copy' || command === 'import-aiws' ? 'download' : command === 'copy-to' || command === 'copy-other' ? 'copy' : command === 'cut' || command === 'move-to' || command === 'move-other' ? 'move' : command
  if (['rename', 'move', 'delete', 'download', 'share', 'copy'].includes(op)) {
    for (const entry of ctx.entries) {
      const value = entry.operations?.[op as keyof NonNullable<typeof entry.operations>]
      if (value && value !== 'available') return { state: value, reason: value === 'loading' ? 'Permissions are loading' : value === 'denied' ? 'You do not have permission for this action' : 'This item does not support this action' }
    }
  }
  const broken = ctx.items.filter((item) => item.ref?.broken || item.entry.link?.broken).length
  // A download of several items lists the broken ones as not included.
  const together = (download?.way === 'zip' || download?.way === 'app') && broken < ctx.items.length
  if (broken && !together && ['copy', 'copy-to', 'copy-other', 'open', 'preview-new-window', 'download', 'copy-image', 'send-copy', 'import-aiws', 'cut', 'rename', 'move-to'].includes(command)) return unsupported('The original file is unavailable')
  return available
}
