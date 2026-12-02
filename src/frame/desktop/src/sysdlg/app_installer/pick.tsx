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
    renderBody: ({ close }) => <SelectDialog input={input} callerId="app-installer" compact={compact} onDone={close} />,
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
