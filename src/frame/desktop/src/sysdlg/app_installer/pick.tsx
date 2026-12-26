import { objectUrl } from 'buckyos'
import type { SelectDialogResult } from 'buckyos/content'
import type { WindowDialogApi } from '../../desktop/windows/dialogs'
import { SelectDialog } from '../select/SelectDialog'
import { parseSelectDialogParams } from '../select/schemas'
import { PIKG_MIME } from './launch'

export type PickedPackage =
  | { kind: 'zone'; path: string; name: string }
  | { kind: 'object'; objId: string; name: string; size?: number }
  | { kind: 'file'; file: File }

const dfsPath = (cyfs: string) => cyfs.startsWith('cyfs://') ? cyfs.slice('cyfs://'.length) || '/' : cyfs

/** The system picker for one `.pikg`: the Zone first, this device as its local source (U2). */
export async function pickPackage(windowDialog: WindowDialogApi, title: string): Promise<PickedPackage | null> {
  const input = parseSelectDialogParams({ mode: 'open', allowLocal: true, accept: [{ ext: ['.pikg'] }, { mime: PIKG_MIME }], title })
  const compact = windowDialog.surface === 'mobile'
  const result = await windowDialog.open<SelectDialogResult>({
    ariaLabel: title,
    title,
    presentation: compact ? 'sheet' : 'modal',
    size: 'lg',
    dismissible: true,
    closeOnBackdrop: false,
    renderBody: ({ close }) => <SelectDialog input={input} caller={{ id: 'app-installer' }} compact={compact} onDone={close} />,
  })
  const item = result?.action === 'selected' ? result.items[0] : undefined
  if (!item) return null
  if (item.origin === 'local') return item.kind === 'file' ? { kind: 'file', file: item.file } : null
  if (item.kind !== 'file') return null
  if (item.source.kind === 'cyfs-path') {
    const path = dfsPath(item.source.path)
    return { kind: 'zone', path, name: item.hints.name ?? path.slice(path.lastIndexOf('/') + 1) }
  }
  return { kind: 'object', objId: item.source.objectId, name: item.hints.name ?? item.source.objectId, size: item.hints.size }
}

export function readableZoneFolder(target: string): string {
  try {
    return target.split('/').map(decodeURIComponent).join('/')
  } catch {
    return target
  }
}

export async function pickZoneFolder(windowDialog: WindowDialogApi, title: string, options: { start?: string; writable: boolean }): Promise<string | null> {
  const start = options.start?.startsWith('cyfs:///') ? { start: { kind: 'cyfs-path' as const, path: readableZoneFolder(options.start) } } : {}
  const input = parseSelectDialogParams({ mode: 'folder', title, writable: options.writable, ...start })
  const compact = windowDialog.surface === 'mobile'
  const result = await windowDialog.open<SelectDialogResult>({
    ariaLabel: title,
    title,
    presentation: compact ? 'sheet' : 'modal',
    size: 'lg',
    dismissible: true,
    closeOnBackdrop: false,
    renderBody: ({ close }) => <SelectDialog input={input} caller={{ id: 'app-installer-mount' }} compact={compact} onDone={close} />,
  })
  const item = result?.action === 'selected' ? result.items[0] : undefined
  if (!item || item.origin !== 'zone' || item.kind !== 'folder' || item.source.kind !== 'cyfs-path') return null
  const path = dfsPath(item.source.path)
  return path === '/' ? null : `cyfs://${path.split('/').map(objectUrl.encodeObjSegment).join('/')}`
}
