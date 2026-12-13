import type { WorkspaceStore } from '../../state/store'
import type { ImportedAsset } from '../../api/session'
import { aiwsT } from '../../i18n'
import { copyWithCommand, desktopTransfers, withTransferHandle, writeTransferEvent } from '../../../../transfer'
import { AIWS_APP, assetRef, CLIP_FORMAT, selectionRepresentations } from '../canvas/transfer'
import { importedAssetOps } from '../sources/dataOps'
import { keepBothName } from './model'
import { submitDirectory } from './ops'
import type { Photo } from './photos'

export type PhotoClip = { kind: 'directory-photo'; file: Extract<ImportedAsset,{kind:'file'}> }

export function transferPhoto(store: WorkspaceStore, entry: Photo, drag?: DataTransfer) {
  const file: PhotoClip['file'] = { kind:'file', name: entry.name, object_id:entry.member.object_id, media_type:entry.member.media_type ?? '', size:entry.member.size ?? 0 }
  const clip: PhotoClip = { kind:'directory-photo',file }
  const offer = desktopTransfers.offer({ purpose:'copy', source:{ app:AIWS_APP },scope:{ workspaceId:store.session.workspaceId },
    itemKeys:[entry.key],formats:{[CLIP_FORMAT]:clip},operations:['copy'] })
  const data = withTransferHandle(selectionRepresentations([{text:entry.name,ref:assetRef(file,entry.name)}]),offer.offerId)
  if (drag) writeTransferEvent(drag,data)
  else void copyWithCommand(data).then((result) => {
    if (!result.ok) store.notify('error',aiwsT('aiworkspace.canvas.clipboard.writeRefused'))
  })
}

export async function placePhoto(store: WorkspaceStore, surfaceId: string, file: PhotoClip['file'], at?: {x:number;y:number}) {
  const surface = store.outline.get(surfaceId)
  const folder = surface?.content_folder_id
  if (!folder) throw new Error(aiwsT('aiworkspace.directory.saveFailed'))
  const viewport = store.userState.get('phone-viewport:' + surfaceId) as {x:number;y:number;zoom:number} | undefined
  const center = at ?? { x: Math.round((viewport?.x ?? 0) + innerWidth / (viewport?.zoom ?? 1) / 2 - 160), y: Math.round((viewport?.y ?? 0) + innerHeight / (viewport?.zoom ?? 1) / 2 - 120) }
  const names = new Set(store.outline.childrenOf(folder).map((e) => e.name))
  const name = names.has(file.name) ? keepBothName(file.name,(n) => names.has(n)) : file.name
  const operations = importedAssetOps(store,folder,[{...file,name}],{ parentId:surfaceId, free:surface.layout?.mode === 'free',...center })
  await submitDirectory(store,'photo:'+surfaceId,aiwsT('aiworkspace.directory.photo.canvas'),operations)
}
