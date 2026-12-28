import { lazy } from 'react'
import { registerPreviewSourceResolver } from '../../preview/hostSources'
import { detectRuntimeProfile, extensionOf, mediaTypeFromExtension, stripMediaTypeParams } from '../../preview/mediaTypes'
import {
  PreviewError,
  type ContentRef,
  type PreviewPipelineSource,
  type PreviewSessionContext,
  type PreviewSessionItemInput,
  type ResolvedPreviewSource,
} from '../../preview/types'
import type { ndn } from 'buckyos'
import { getMessageStableId, messageObjId, type MessageObject } from '../model/msgobj'
import { effectiveContent, messageRelations } from '../history/relations'
import type { ConversationMaterializedWindow, ConversationMessageReader } from '../history/types'
import { preloadImageDimensions } from './imageDimensions'
import { getObjectAccess, isLocalObjectId, objectFailure, type ObjectInfo } from '../history/objectAccess'
import type { ZoneSaveSource } from '../../saveToZone'

export const MESSAGEHUB_OBJECT_SOURCE = 'messagehub-object'
export const MESSAGEHUB_FOLDER_SOURCE = 'messagehub-folder'

export interface MessageObjectSourceValue {
  objId?: string
  folderId?: string
  innerPath?: string
  uri?: string
  name?: string
  reference: string
  /** `context_path` the object is read with (`ObjectAccess`). */
  context?: string
}

export type AttachmentKind = 'image' | 'video' | 'audio' | 'file'

export interface MessageAttachment {
  id: string
  source: ContentRef
  label: string
  objId?: string
  uri?: string
  /** `context_path` the object is read with (`ObjectAccess`). */
  context?: string
}

export function isHttpUri(uri: string | undefined): boolean {
  if (!uri) return false
  try {
    const parsed = new URL(uri)
    return parsed.protocol === 'https:' || parsed.protocol === 'http:'
  } catch {
    return false
  }
}

export function isTrustedImageUri(uri: string): boolean {
  try {
    const url = new URL(uri)
    const host = url.hostname.toLowerCase()
    const trusted = host === 'wikimedia.org' || host.endsWith('.wikimedia.org')
    return trusted && /\.(avif|bmp|gif|jpe?g|png|svg|webp)$/i.test(url.pathname)
  } catch {
    return false
  }
}

function uriName(uri: string): string | undefined {
  try {
    return decodeURIComponent(new URL(uri).pathname.split('/').filter(Boolean).pop() ?? '') || undefined
  } catch {
    return undefined
  }
}

export function attachmentKindOf(mimeType: string | undefined, name: string | undefined): AttachmentKind | null {
  const type = stripMediaTypeParams(mimeType) || mediaTypeFromExtension(extensionOf(name)) || ''
  if (!type || type === 'application/octet-stream') return null
  if (type.startsWith('image/')) return 'image'
  if (type.startsWith('video/')) return 'video'
  if (type.startsWith('audio/')) return 'audio'
  return 'file'
}

export function attachmentMediaType(info: Pick<ObjectInfo, 'mimeType' | 'name'> | undefined, label: string): string | undefined {
  return stripMediaTypeParams(info?.mimeType) || mediaTypeFromExtension(extensionOf(info?.name ?? label))
}

export function isInlineImageType(mediaType: string | undefined): boolean {
  return !!mediaType && detectRuntimeProfile().imageMediaTypes.includes(stripMediaTypeParams(mediaType))
}

/**
 * msg-center `context_path` of the objects a message shows: the message that
 * carries the refs, which is the latest edit once one replaced the content;
 * msg-center serves an attachment only through the binding of that message.
 * A message of a hosted group session (`ui_group_session` names the
 * session's MailboxAddress) is prefixed with the session.
 */
export function objectContextOf(message: MessageObject): string | undefined {
  const edited = messageRelations(message)?.edited
  const holder = edited ? edited.edits.findLast(edit => edit.at === edited.at)?.id : messageObjId(message)
  if (!holder) return undefined
  const session = message.ui_group_session
  return typeof session === 'string' && session ? `${session}/${holder}` : holder
}

export function messageAttachments(message: MessageObject, indexHint: number): MessageAttachment[] {
  if (message.ui_unavailable === true) return []
  const messageId = getMessageStableId(message, indexHint)
  const hasAccess = getObjectAccess() !== null
  const context = objectContextOf(message)
  const out: MessageAttachment[] = []
  ;(effectiveContent(message).refs ?? []).forEach((ref, refIndex) => {
    const attachment = attachmentOfRef(ref, `${messageId}#${refIndex}`, context, hasAccess)
    if (attachment) out.push(attachment)
  })
  return out
}

export async function preloadWindowImageDimensions(window: ConversationMaterializedWindow): Promise<ConversationMaterializedWindow> {
  const attachments = window.items.flatMap(item => item.kind === 'message' && !messageRelations(item.data)?.redacted
    ? messageAttachments(item.data, item.messageIndex)
    : [])
  if (attachments.length) await preloadImageDimensions(attachments)
  return window
}

export function attachmentOfRef(ref: ndn.RefItem, id: string, context?: string, hasAccess = getObjectAccess() !== null): MessageAttachment | null {
  const target = ref.target
  if (target.type !== 'data_obj') return null
  const hint = target.uri_hint?.trim()
  if (hint && isHttpUri(hint)) {
    if (!isTrustedImageUri(hint)) return null
    const label = ref.label ?? uriName(hint) ?? hint
    const value: MessageObjectSourceValue = { uri: hint, name: label, reference: hint }
    return { id, label, uri: hint, source: { kind: MESSAGEHUB_OBJECT_SOURCE, value } }
  }
  if (!hasAccess) return null
  const label = ref.label ?? target.obj_id
  const value: MessageObjectSourceValue = { objId: target.obj_id, name: label, reference: target.obj_id, ...(context ? { context } : {}) }
  return { id, label, objId: target.obj_id, source: { kind: MESSAGEHUB_OBJECT_SOURCE, value }, ...(context ? { context } : {}) }
}

function valueOf(source: ContentRef): MessageObjectSourceValue {
  const value = (source as { value?: unknown }).value
  if (!value || typeof value !== 'object') throw new PreviewError('INVALID_SOURCE', 'Invalid attachment reference')
  return value as MessageObjectSourceValue
}

function accessError(error: unknown): PreviewError {
  const text = error instanceof Error ? error.message : String(error)
  switch (objectFailure(error)) {
    case 'awaiting_acceptance': return new PreviewError('PERMISSION_DENIED', 'Accept the sender to view this attachment', { detail: text })
    case 'denied': return new PreviewError('PERMISSION_DENIED', 'You do not have access to this attachment', { detail: text })
    case 'not_found': return new PreviewError('NOT_FOUND', 'This attachment is no longer available', { detail: text })
    case 'too_large': return new PreviewError('TOO_LARGE', 'This attachment is too large to open here', { detail: text })
    case 'directory': return new PreviewError('UNSUPPORTED', 'Folders from other Zones cannot be opened yet', { detail: text })
    case 'unsupported': return new PreviewError('UNSUPPORTED', 'This attachment has no downloadable content', { detail: text })
    case 'corrupt': return new PreviewError('NETWORK', 'This attachment failed verification', { detail: text })
    default: return new PreviewError('NETWORK', 'The attachment could not be loaded', { detail: text, retryable: true })
  }
}

/** Everything but the bytes: `contentUrl` reads the whole object, which waits until someone opens it. */
async function describeMessageObject(source: ContentRef): Promise<PreviewPipelineSource> {
  const value = valueOf(source)
  if (value.uri) return resolveMessageObject(source)
  const rootId = value.folderId ?? value.objId
  if (!rootId) throw new PreviewError('INVALID_SOURCE', 'Invalid attachment reference')
  const access = getObjectAccess()
  if (!access) throw new PreviewError('NOT_FOUND', 'Attachments are not available here')
  const info = await access.describe(rootId, value.context, value.innerPath).catch((error: unknown) => {
    throw accessError(error)
  })
  if (!info.isFile) throw new PreviewError('UNSUPPORTED', 'This attachment is not a file')
  const name = value.innerPath ? value.name : info.name ?? value.name
  const hint = attachmentMediaType(info, name ?? '')
  const { prepareSave } = access
  const context = value.context
  // Without one the Pipeline cannot reach it (`not-content`): the original stands in for a thumbnail.
  const pipelineObjectId = isLocalObjectId(rootId) || !prepareSave || !context ? undefined : async () =>
    (await prepareSave(rootId, context, value.innerPath).catch((error: unknown) => {
      throw accessError(error)
    })).objId
  return {
    originalSource: source,
    sourceObjectId: value.objId,
    inputObjectId: value.objId,
    displayName: name,
    size: info.size,
    objectType: 'file',
    mediaTypeHints: hint ? [hint] : [],
    pipelineObjectId,
  }
}

async function resolveMessageObject(source: ContentRef): Promise<ResolvedPreviewSource> {
  const value = valueOf(source)
  if (value.uri) {
    const name = value.name ?? uriName(value.uri)
    const hint = mediaTypeFromExtension(extensionOf(uriName(value.uri) ?? name))
    return {
      originalSource: source,
      displayName: name,
      objectType: 'file',
      mediaTypeHints: hint ? [hint] : [],
      readRef: { kind: 'url', url: value.uri },
    }
  }
  const described = await describeMessageObject(source)
  const rootId = (value.folderId ?? value.objId)!
  const url = await getObjectAccess()!.contentUrl(rootId, value.context, value.innerPath).catch((error: unknown) => {
    throw accessError(error)
  })
  return {
    ...described,
    readRef: { kind: 'url', url },
    // The viewer says why it cannot convert this one.
    pipelineObjectId: described.pipelineObjectId ?? (async () => {
      throw new PreviewError('UNSUPPORTED', isLocalObjectId(rootId) ? 'The attachment has not been sent yet' : 'Converted previews need a Zone account')
    }),
  }
}

/** The bytes of an attachment, or of every file of a folder attachment by its path below it (the mock runtime's save). */
export async function attachmentFiles(objId: string, context: string | undefined, innerPath: string | undefined, kind: 'file' | 'dir'): Promise<Array<{ path: string; blob: Blob }>> {
  const access = getObjectAccess()
  if (!access) throw new Error('unavailable')
  const read = async (path: string | undefined) => (await fetch(await access.contentUrl(objId, context, path))).blob()
  if (kind === 'file') return [{ path: '', blob: await read(innerPath) }]
  const files: Array<{ path: string; blob: Blob }> = []
  const walk = async (path: string | undefined, below: string) => {
    for (const { name, isDirectory } of (await access.describe(objId, context, path)).entries ?? []) {
      const child = path ? `${path}/${name}` : name
      const relative = below ? `${below}/${name}` : name
      if (isDirectory) await walk(child, relative)
      else files.push({ path: relative, blob: await read(child) })
    }
  }
  await walk(innerPath, '')
  return files
}

/**
 * Saving an attachment (or what `innerPath` names in a folder attachment) into the viewer's own files: msg-center
 * hands it to the viewer's session (`msg.prepare_save_attachment`) through the message that carries it. None for a web
 * picture or a message not sent yet.
 */
export function attachmentSaveSource(address: { objId?: string; context?: string; innerPath?: string }, name: string, kind: 'file' | 'dir'): ZoneSaveSource | null {
  const access = getObjectAccess()
  const { objId, context, innerPath } = address
  if (!access?.prepareSave || !objId || !context || isLocalObjectId(objId)) return null
  const prepare = access.prepareSave
  return {
    name: name.split('/').pop() || name,
    kind,
    grant: () => prepare(objId, context, innerPath).then(prepared => prepared.objId),
    mockFiles: () => attachmentFiles(objId, context, innerPath, kind),
  }
}

function saveMessageObject(source: ContentRef, { name }: { name: string }): ZoneSaveSource | null {
  const value = (source as { value?: MessageObjectSourceValue }).value
  if (!value || value.uri) return null
  return attachmentSaveSource({ objId: value.folderId ?? value.objId, context: value.context, innerPath: value.innerPath }, name, 'file')
}

let installed = false

export function installMessageHubPreviewSources() {
  if (installed) return
  installed = true
  registerPreviewSourceResolver(MESSAGEHUB_FOLDER_SOURCE, {
    resolvePreviewSource: resolveMessageObject,
    describePreviewSource: describeMessageObject,
    FolderView: lazy(() => import('./MessageFolderPreview').then(module => ({ default: module.MessageFolderPreview }))),
  })
  registerPreviewSourceResolver(MESSAGEHUB_OBJECT_SOURCE, { resolvePreviewSource: resolveMessageObject, describePreviewSource: describeMessageObject, saveSource: saveMessageObject })
}

const LIST_WINDOW = 100
const DESCRIBE_TIMEOUT_MS = 2500
const READ_PAGE = 200

async function kindOf(attachment: MessageAttachment): Promise<AttachmentKind | null> {
  const known = attachmentKindOf(undefined, attachment.uri ? uriName(attachment.uri) : attachment.label)
  if (known || !attachment.objId) return known
  const access = getObjectAccess()
  if (!access) return null
  let timer = 0
  const timeout = new Promise<null>(resolve => { timer = window.setTimeout(() => resolve(null), DESCRIBE_TIMEOUT_MS) })
  const described = access.describe(attachment.objId, attachment.context).then(info => (info.isFile ? attachmentKindOf(info.mimeType, info.name ?? attachment.label) : null), () => null)
  const kind = await Promise.race([described, timeout])
  window.clearTimeout(timer)
  return kind
}

export async function listConversationMedia(reader: ConversationMessageReader, current: MessageAttachment): Promise<PreviewSessionItemInput[]> {
  const single = [{ id: current.id, source: current.source, title: current.label }]
  try {
    const all: MessageAttachment[] = []
    for (let start = 0; start < reader.totalCount; start += READ_PAGE) {
      const messages = await reader.readRange(start, READ_PAGE)
      messages.forEach((message, offset) => all.push(...messageAttachments(message, start + offset)))
    }
    const index = all.findIndex(item => item.id === current.id)
    if (index < 0) return single
    const nearby = all.slice(Math.max(0, index - LIST_WINDOW), index + LIST_WINDOW + 1)
    const kinds = await Promise.all(nearby.map(item => (item.id === current.id ? Promise.resolve('image' as const) : kindOf(item))))
    return nearby
      .filter((_, i) => kinds[i] === 'image' || kinds[i] === 'video')
      .map(item => ({ id: item.id, source: item.source, title: item.label }))
  } catch {
    return single
  }
}

export function conversationMediaSession(reader: ConversationMessageReader, current: MessageAttachment): PreviewSessionContext {
  return {
    kind: 'provider',
    sessionId: `messagehub:${reader.readerKey}:${reader.totalCount}:${current.id}`,
    currentItemId: current.id,
    provider: { listItems: () => listConversationMedia(reader, current) },
    navigation: 'bounded',
  }
}
