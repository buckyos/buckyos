import type { ndn } from 'buckyos'
import { FileThumb } from '../../../components/preview/FileThumb'
import { wantsThumbnail } from '../../filebrowser/fileDisplay'
import { homeStationTransport } from '../api/transport'
import { fileSourceRef } from '../media'
import { mockAttachmentFile } from '../mock/attachments'

export function AttachmentThumbnail({ objId, name, file }: { objId: string; name: string; file?: ndn.FileObjectJson }) {
  const directory = objId.startsWith('cydir:')
  const entry = { name, kind: directory ? 'folder' : 'other', mime: file?.mime } as const
  const source = !directory && wantsThumbnail(entry) && (homeStationTransport() || mockAttachmentFile(objId))
    ? fileSourceRef(objId, file, name)
    : null
  return <FileThumb entry={entry} source={source} box={60} iconSize={30} marks />
}
