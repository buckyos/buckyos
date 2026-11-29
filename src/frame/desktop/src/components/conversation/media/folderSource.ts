import { PreviewError, type ContentRef } from '../../preview/types'
import { classifyFileKind, registerReaderProvider, sortEntriesForQuery, type FileEntry, type FolderReader } from '../backend'
import { getObjectAccess } from '../history/objectAccess'
import { MESSAGEHUB_FOLDER_SOURCE, MESSAGEHUB_OBJECT_SOURCE, type MessageAttachment, type MessageObjectSourceValue } from './source'

export { MESSAGEHUB_FOLDER_SOURCE }
const SCHEME = `${MESSAGEHUB_FOLDER_SOURCE}://`

export interface MessageFolderSource {
  kind: typeof MESSAGEHUB_FOLDER_SOURCE
  value: { objId: string; context?: string; name: string }
}

export function messageFolderSource(attachment: MessageAttachment, name: string): MessageFolderSource {
  if (!attachment.objId) throw new PreviewError('INVALID_SOURCE', 'Missing folder attachment')
  return { kind: MESSAGEHUB_FOLDER_SOURCE, value: { objId: attachment.objId, context: attachment.context, name } }
}

export function isMessageFolderSource(source: ContentRef): source is MessageFolderSource {
  if (source.kind !== MESSAGEHUB_FOLDER_SOURCE) return false
  const { value } = source
  return !!value && typeof value === 'object' && 'objId' in value && typeof value.objId === 'string' && 'name' in value && typeof value.name === 'string'
}

export function folderRootUrl(source: ContentRef): string {
  if (!isMessageFolderSource(source)) throw new PreviewError('INVALID_SOURCE', 'Invalid folder attachment')
  const { objId, context } = source.value
  return `${SCHEME}${encodeURIComponent(context ?? '')}/${encodeURIComponent(objId)}`
}

function folderLocation(url: string) {
  if (!url.startsWith(SCHEME)) throw new PreviewError('INVALID_SOURCE', 'Invalid folder location')
  const [context, objId, ...segments] = url.slice(SCHEME.length).split('/').map(decodeURIComponent)
  if (!objId) throw new PreviewError('INVALID_SOURCE', 'Missing folder attachment')
  return { objId, context: context || undefined, innerPath: segments.join('/') }
}

export function folderInnerPath(url: string): string {
  return folderLocation(url).innerPath
}

export function folderMemberSource(root: ContentRef, url: string, objId?: string): ContentRef {
  const base = folderRootUrl(root)
  if (!url.startsWith(`${base}/`)) throw new PreviewError('INVALID_SOURCE', 'Invalid folder member')
  const { objId: folderId, context, innerPath } = folderLocation(url)
  const value: MessageObjectSourceValue = {
    folderId, context, innerPath, objId,
    name: innerPath.split('/').pop(),
    reference: objId ?? `obj://${folderId}${url.slice(base.length)}`,
  }
  return { kind: MESSAGEHUB_OBJECT_SOURCE, value }
}

function createFolderReader(url: string): FolderReader {
  const { objId, context, innerPath } = folderLocation(url)
  const entries = async (): Promise<FileEntry[]> => {
    const access = getObjectAccess()
    if (!access) throw new PreviewError('NOT_FOUND', 'Attachments are not available here')
    const info = await access.describe(objId, context, innerPath || undefined)
    if (!info.isDirectory) throw new PreviewError('INVALID_SOURCE', 'This attachment is not a folder')
    return (info.entries ?? []).map(entry => {
      const path = `${url}/${encodeURIComponent(entry.name)}`
      return {
        id: path, path, name: entry.name, objId: entry.objId,
        kind: entry.isDirectory ? 'folder' : classifyFileKind(entry.name),
        sizeBytes: entry.size, modifiedAt: '',
      }
    })
  }
  return {
    url,
    capabilities: {
      kind: 'folder', acceptsContent: false, acceptsReferences: false, removal: null, canReorder: false,
      sortKeys: ['name'], defaultSortKey: 'name',
    },
    async list(query) {
      const sorted = sortEntriesForQuery(await entries(), query.sortKey, query.sortDir, query.foldersFirst)
      const end = query.offset + query.limit
      return {
        items: sorted.slice(query.offset, end).map(entry => ({ key: entry.id, entry })),
        totalCount: sorted.length, hasMore: end < sorted.length,
      }
    },
    async getItem(key) {
      const entry = (await entries()).find(e => e.id === key)
      return entry ? { key, entry } : null
    },
    watch: () => () => {},
    dispose() {},
  }
}

export function registerMessageFolderReader() {
  registerReaderProvider({ scheme: MESSAGEHUB_FOLDER_SOURCE, create: createFolderReader })
}
