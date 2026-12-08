import { bucketObjectRef, resolveBucketSource } from '../../components/preview/bucketSource'
import { registerPreviewSourceResolver } from '../../components/preview/hostSources'
import { ensureRuntimeProfile } from '../../components/preview/mediaTypes'
import { ensurePreviewProvider } from '../../components/preview/provider'
import { pipelineSourceOf } from '../../components/preview/thumbnail'
import { PreviewError, type ContentRef, type ResolvedPreviewSource } from '../../components/preview/types'
import { homeStationTransport, personalContentHome, readerCanSave } from './api/transport'
import { mockAttachmentFile, readMockAttachment } from './mock/attachments'
import { placeholderSvg } from './mock/media'
import type { ndn } from 'buckyos'
import type { ObjId } from './protocol/feed'
import type { ZoneSaveSource } from '../../components/saveToZone'
import { readWithin, type AiwsImportItem } from '../../components/aiwsImport'
import { mediaTypeFromExtension, extensionOf } from '../../components/preview/mediaTypes'
import type { FeedItemView } from './datamodel/types'

export const HOMESTATION_FILE_SOURCE = 'homestation-file'

export interface HomeStationFileSourceValue {
  objId: ObjId
  name: string
  reference: string
  alt?: string
  file?: ndn.FileObjectJson
  url?: string
  personalHome?: string
}

export function mediaUrl(objId: ObjId, file: ndn.FileObjectJson | undefined, label?: string) {
  const transport = homeStationTransport()
  return transport ? transport.contentUrl(objId) : `data:image/svg+xml;charset=utf-8,${encodeURIComponent(placeholderSvg(objId, file, label))}`
}

export function fileSourceRef(objId: ObjId, file: ndn.FileObjectJson | undefined, alt?: string): ContentRef {
  const transport = homeStationTransport()
  const value: HomeStationFileSourceValue = transport
    ? { objId, name: file?.name ?? alt ?? objId, reference: objId, alt, file, url: transport.contentUrl(objId), personalHome: personalContentHome }
    : { objId, name: mockAttachmentFile(objId)?.name ?? `${alt ?? file?.name ?? 'image'}.svg`, reference: objId, alt, file }
  return { kind: HOMESTATION_FILE_SOURCE, value }
}

/** A box (CSS px) for which the Pipeline gives the ladder step `edge` (320 / 640 / 1280 / 2048) on this screen. */
export function stepBox(edge: number): { width: number; height: number } {
  const side = edge / (window.devicePixelRatio || 1)
  return { width: side, height: side }
}

/**
 * Starts the inline rendition (≤720p MP4) of a video just uploaded for a post, so the first reader of the feed does not
 * wait for its transcode: one `repr`, not followed — the node finishes the work by itself and keeps it for every App
 * (the result is keyed by the content, whichever binding the post reads it from). Never in the way: failures are dropped.
 */
export function prepareInlineClip(objId: ObjId, name: string) {
  void (async () => {
    const provider = await ensurePreviewProvider()
    const { known } = await pipelineSourceOf(provider, fileSourceRef(objId, undefined, name), new AbortController().signal)
    const runtime = await ensureRuntimeProfile()
    await provider.ensurePreviewWork({
      source: known,
      mediaType: known.mediaTypeHints[0],
      runtimeProfile: { ...runtime, acceptTypes: ['video'] },
      targetProfile: { purpose: 'inline', viewport: { width: window.innerWidth, height: window.innerHeight, dpr: window.devicePixelRatio || 1 }, quality: 'balanced' },
    })
  })().catch(() => {})
}

function cancelled(error: unknown, signal?: AbortSignal): boolean {
  return !!signal?.aborted || (error instanceof DOMException && error.name === 'AbortError')
}

/**
 * A HomeStation file reads from its bucket binding on the nfs-server data
 * plane, or through HomeStation's content route. In the personal feed,
 * the viewer's session can request conversion of an unbound file by ID.
 */
async function resolveFile(source: ContentRef, { signal }: { signal?: AbortSignal }): Promise<ResolvedPreviewSource> {
  const value = (source as { value?: HomeStationFileSourceValue }).value
  if (!value?.objId) throw new PreviewError('NOT_FOUND', 'Unknown HomeStation file')
  if (!value.url) {
    const blob = mockAttachmentFile(value.objId) ?? new Blob([placeholderSvg(value.objId, value.file, value.alt)], { type: 'image/svg+xml' })
    return { originalSource: source, sourceObjectId: value.objId, inputObjectId: value.objId, displayName: value.name, size: blob.size, objectType: 'file', mediaTypeHints: blob.type ? [blob.type] : [], readRef: { kind: 'blob', blob } }
  }
  const transport = homeStationTransport()
  let bound = null
  try {
    bound = transport ? await transport.contentRef(value.objId, signal) : null
  } catch (error) {
    if (cancelled(error, signal)) throw new PreviewError('CANCELLED', 'Cancelled')
  }
  const hints = [value.file?.mime ?? bound?.mime ?? ''].filter(Boolean)
  if (bound) {
    const bucketRef = bucketObjectRef({ bucketId: bound.bucketId, key: bound.key }, { version: bound.version, token: bound.token })
    try {
      const resolved = await resolveBucketSource(bucketRef, signal)
      return { ...resolved, originalSource: source, sourceObjectId: value.objId, displayName: value.name, mediaTypeHints: hints.length ? hints : resolved.mediaTypeHints, providerHandle: bucketRef }
    } catch (error) {
      if (cancelled(error, signal) || (error instanceof PreviewError && error.code === 'CANCELLED')) throw new PreviewError('CANCELLED', 'Cancelled')
      // No bucket client here (a dev override on the mock shell): the content route serves it too.
    }
  }
  return {
    originalSource: source,
    sourceObjectId: value.objId,
    inputObjectId: value.objId,
    displayName: value.name,
    size: value.file?.size,
    objectType: 'file',
    mediaTypeHints: hints,
    readRef: { kind: 'url', url: value.url },
    pipelineObjectId: value.personalHome && transport
      ? async () => (await transport.prepareSave(value.objId, value.personalHome)).objId
      : undefined,
  }
}

/**
 * "Save to My Files…" of a post's file (TODO #798 T6): HomeStation hands it to the reader's own session
 * (`…/objects/<id>/save`), which commits it into their files. Only a signed-in account of this Zone has files here.
 */
export function homeStationSaveSource(objId: ObjId, name: string): ZoneSaveSource | null {
  const transport = homeStationTransport()
  if (transport && !readerCanSave()) return null
  const kind = objId.startsWith('cydir:') ? 'dir' : 'file'
  return {
    name,
    kind,
    grant: async () => (transport ? (await transport.prepareSave(objId)).objId : objId),
    mockFiles: () => mockObjectFiles(objId, name),
  }
}

/** The mock runtime's bytes of a post's file, or of each file of a posted folder by its path below it. */
async function mockObjectFiles(objId: ObjId, name: string): Promise<Array<{ path: string; blob: Blob }>> {
  if (!objId.startsWith('cydir:')) {
    return [{ path: '', blob: mockAttachmentFile(objId) ?? new Blob([placeholderSvg(objId, undefined, name)], { type: 'image/svg+xml' }) }]
  }
  const files: Array<{ path: string; blob: Blob }> = []
  const walk = async (id: string, below: string) => {
    const { body } = await (await readMockAttachment(id)).json() as { body: Record<string, string> }
    for (const [child, childId] of Object.entries(body)) {
      const path = below ? `${below}/${child}` : child
      if (childId.startsWith('cydir:')) await walk(childId, path)
      else files.push({ path, blob: mockAttachmentFile(childId) ?? new Blob([]) })
    }
  }
  await walk(objId, '')
  return files
}

function saveFile(source: ContentRef, { name }: { name: string }): ZoneSaveSource | null {
  const value = (source as { value?: HomeStationFileSourceValue }).value
  return value?.objId ? homeStationSaveSource(value.objId, name) : null
}

let installed = false

export function installHomeStationPreviewSource() {
  if (installed) return
  installed = true
  registerPreviewSourceResolver(HOMESTATION_FILE_SOURCE, { resolvePreviewSource: resolveFile, saveSource: saveFile })
}

/**
 * "Import to AI Workspace…" of a post's files (TODO aiws-import-quick-entry §3, T4/T5): the file it wraps and its
 * attachments, read here as Preview reads them (the bucket binding or HomeStation's content route, Q7), once the reader
 * has chosen where they go. A long read's folder and posted folders are not files: left out.
 */
export function postImportItems(item: FeedItemView): AiwsImportItem[] {
  const parts: Array<{ objId: ObjId; file?: ndn.FileObjectJson; name: string }> = []
  const wraps = item.object.wraps
  if (wraps && item.contentType !== 'article') parts.push({ objId: wraps, file: item.wrappedFile, name: item.wrappedFile?.name ?? item.object.content?.title ?? wraps })
  for (const part of item.media) parts.push({ objId: part.object, file: part.file, name: part.alt || part.file?.name || part.object })
  return parts.filter(({ objId }) => !objId.startsWith('cydir:')).map(({ objId, file, name }) => ({
    name,
    mime: file?.mime ?? (mediaTypeFromExtension(extensionOf(name)) || undefined),
    size: file?.size,
    read: async (signal) => {
      const resolved = await resolveFile(fileSourceRef(objId, file, name), { signal })
      if (!resolved.readRef) throw new PreviewError('NOT_FOUND', 'This file has no content to read')
      return readWithin(resolved.readRef, signal)
    },
  }))
}
