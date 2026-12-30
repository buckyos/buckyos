import type { WorkspaceStore } from '../../state/store'
import type { ImportedAsset } from '../../api/session'
import { aiwsT } from '../../i18n'
import { copyWithCommand, desktopTransfers, withTransferHandle, writeTransferEvent } from '../../../../transfer'
import { AIWS_APP, CLIP_FORMAT, fileItem, selectionRepresentations } from '../canvas/transfer'
import { importedAssetOps } from '../sources/dataOps'
import { keepBothName } from './model'
import { submitDirectory } from './ops'
import type { Photo } from './photos'

type PhotoFile = Extract<ImportedAsset,{kind:'file'}>
export type PhotoClip = { kind: 'directory-photo'; files: PhotoFile[] }

const photoFile = (entry: Photo): PhotoFile => ({ kind:'file', name: entry.name, object_id:entry.member.object_id, media_type:entry.member.media_type ?? '', size:entry.member.size ?? 0 })

/** The photos behind a new record and what one write of them puts down: the reference list names every one of them. */
function offerPhotos(store: WorkspaceStore, entries: Photo[], purpose: 'copy' | 'drag') {
  const files = entries.map(photoFile)
  const clip: PhotoClip = { kind:'directory-photo',files }
  const offer = desktopTransfers.offer({ purpose, source:{ app:AIWS_APP },scope:{ workspaceId:store.session.workspaceId },
    itemKeys:entries.map((entry) => entry.key),formats:{[CLIP_FORMAT]:clip},operations:['copy'] })
  return { offerId: offer.offerId, data: withTransferHandle(selectionRepresentations(files.map((file) => fileItem(file,file.name))),offer.offerId) }
}

export function copyPhoto(store: WorkspaceStore, entry: Photo) {
  void copyWithCommand(offerPhotos(store,[entry],'copy').data).then((result) => {
    if (!result.ok) store.notify('error',aiwsT('aiworkspace.canvas.clipboard.writeRefused'))
  })
}

/** Puts dragged photos on the drag. The record is a drag's: it leaves a pending cut alone (剪贴板规范 §3.4). The caller
 * withdraws it (`desktopTransfers.withdraw`) when the drag ends. */
export function dragPhotos(store: WorkspaceStore, entries: Photo[], drag: DataTransfer): string {
  const { offerId, data } = offerPhotos(store,entries,'drag')
  writeTransferEvent(drag,data)
  return offerId
}

/** Photos as resource Blocks of a canvas, in one commit. */
export async function insertPhotos(store: WorkspaceStore, surfaceId: string, files: PhotoFile[], at?: {x:number;y:number}) {
  const surface = store.outline.get(surfaceId)
  const folder = surface?.content_folder_id
  if (!folder) throw new Error(aiwsT('aiworkspace.directory.saveFailed'))
  const viewport = store.userState.get('phone-viewport:' + surfaceId) as {x:number;y:number;zoom:number} | undefined
  const center = at ?? { x: Math.round((viewport?.x ?? 0) + innerWidth / (viewport?.zoom ?? 1) / 2 - 160), y: Math.round((viewport?.y ?? 0) + innerHeight / (viewport?.zoom ?? 1) / 2 - 120) }
  const names = new Set(store.outline.childrenOf(folder).map((e) => e.name))
  const placed = files.map((file) => {
    const name = names.has(file.name) ? keepBothName(file.name,(n) => names.has(n)) : file.name
    names.add(name)
    return {...file,name}
  })
  const operations = importedAssetOps(store,folder,placed,{ parentId:surfaceId, free:surface.layout?.mode === 'free',...center })
  await submitDirectory(store,'photo:'+surfaceId,aiwsT('aiworkspace.directory.photo.canvas'),operations)
}
