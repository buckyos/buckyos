/**
 * NFSP-backed Preview provider — nfs_server is the P0 Pipeline Provider
 * (PRD §23.1). Source Resolver = `resolve` (base/ident/access), container
 * enumeration = `list`, read references = the data plane `/nfs/v1/read/*`.
 *
 * Pipeline calls map onto `repr` (ensure) / `get_repr` (query). nfs_server
 * advertises `repr` while any converter is present and lists in
 * `hello.repr.profiles` what it can produce (ffmpeg: image / video / audio /
 * thumbnail, `inline-video` with libx264; LibreOffice: `preview-document`, a
 * PDF, and `preview-sheet`, an xlsx workbook; pandoc: `preview-html`). A
 * thumbnail names its ladder edge (`max_edge`) only to a node that lists
 * `hello.repr.thumbnail_edges`. A format whose profile
 * is absent plans as Unsupported with the node's reason — never a fake
 * result. Results are read from the `preview-cache` bucket through the URL
 * (with a short-lived token) the node signs.
 */

import { bucket, getActiveSessionToken, ndm } from 'buckyos'
import { parseObjRefString } from 'buckyos/content'
import type { NfsBrowserClient } from '../../api/nfs_browser_client'
import { NfspError, type LocatorLike, type NodeInfo, type ReprRecord, type ReprResult, type ReprSource, type WireRef } from '../../api/nfsp_client'
import { effectiveListLimit, ensureSession, nfspBaseUrl, nfspClient } from '../../app/filebrowser/data/nfsp/client'
import { extensionOf, mediaTypeFromExtension, pipelineDocumentProfile, rendererForMediaType, thumbnailEdge } from './mediaTypes'
import { asBucketObjectRef, bucketRefOf, resolveBucketSource } from './bucketSource'
import { resolveNdmSource } from './ndmSource'
import { cyfsPathToLocal, normalizeCyfsPath, parentCyfsPath } from './session'
import { parentInnerPath } from '../../app/filebrowser/data/urls'
import {
  isBlobRef,
  isCyfsPathRef,
  isObjectIdRef,
  PreviewError,
  type ContentRef,
  type EnsurePreviewWorkRequest,
  type PreviewProvider,
  type PreviewReadRef,
  type PreviewPipelineSource,
  type PreviewResult,
  type PreviewSessionItemInput,
  type PreviewWorkState,
} from './types'

const REPR_FEATURE = 'repr'
const WANT = ['base', 'ident', 'access'] as const

function toPreviewError(err: unknown): PreviewError {
  if (err instanceof PreviewError) return err
  if (err instanceof DOMException && err.name === 'AbortError') return new PreviewError('CANCELLED', 'Cancelled')
  if (err instanceof NfspError) {
    switch (err.code) {
      case 'NOT_FOUND':
      case 'STALE':
        return new PreviewError('NOT_FOUND', 'This content no longer exists', { detail: err.code })
      case 'PERMISSION_DENIED':
        return new PreviewError('PERMISSION_DENIED', 'You do not have access to this content', { detail: err.code })
      case 'UNSUPPORTED':
        return new PreviewError('UNSUPPORTED', 'The server does not support this operation', { detail: err.code })
      case 'NEED_PULL':
        return new PreviewError('NOT_FOUND', 'The content is not available on this node yet', { detail: err.code, retryable: true })
      case 'PASSWORD_REQUIRED':
      case 'PASSWORD_INVALID':
        return new PreviewError('PERMISSION_DENIED', 'This archive member is encrypted', { detail: err.code })
      case 'ARCHIVE_CORRUPT':
        return new PreviewError('CORRUPTED', 'The archive is damaged', { detail: err.code })
      case 'QUOTA_EXCEEDED':
        return new PreviewError('TOO_LARGE', 'The content is larger than the server allows here', { detail: err.code })
      default:
        return new PreviewError(err.httpStatus >= 500 ? 'NETWORK' : 'INTERNAL', 'The content server rejected the request', { detail: err.code })
    }
  }
  return new PreviewError('NETWORK', 'Could not reach the content server', { detail: String(err) })
}

function nodeIdOf(info: NodeInfo): string {
  if (info.node_id) return info.node_id
  const ref = info.ref
  return ref.type === 'live' ? ref.node_id : ref.obj_id
}

/** Which NFSP session a provider talks through and how it turns a source into a locator (the default: the user's session, DFS paths). */
export interface NfspPreviewSession {
  client: () => NfsBrowserClient
  ensure: () => Promise<unknown>
  locate: (source: ContentRef) => LocatorLike
}

function defaultLocate(source: ContentRef): LocatorLike {
  if (isCyfsPathRef(source)) return cyfsPathToLocal(source.path)
  if (isObjectIdRef(source)) return source.innerPath ? { type: 'object', obj_id: source.objectId, inner_path: source.innerPath } : { type: 'object', obj_id: source.objectId }
  throw new PreviewError('INVALID_SOURCE', `Unsupported source kind "${source.kind}"`)
}

const DEFAULT_SESSION: NfspPreviewSession = { client: nfspClient, ensure: ensureSession, locate: defaultLocate }

function absoluteUrl(url: string): string {
  return /^[a-z][a-z0-9+.-]*:/i.test(url) ? url : `${nfspClient().raw.baseUrl}${url}`
}

function readRefOf(info: NodeInfo, name: string | undefined, session: NfspPreviewSession): PreviewReadRef {
  const access = info.access_urls?.find((u) => u.kind === 'read')
  const nodeId = nodeIdOf(info)
  const raw = session.client().raw
  if (access && session !== DEFAULT_SESSION) {
    // Capability read URLs (the computer's) already carry their grant; downloads add to them.
    const url = absoluteUrl(access.url)
    const download = new URL(url, window.location.href)
    download.searchParams.set('download', '1')
    if (name) download.searchParams.set('name', name)
    return { kind: 'url', url, downloadUrl: download.toString() }
  }
  return {
    kind: 'url',
    url: access ? absoluteUrl(access.url) : raw.readUrl(nodeId),
    downloadUrl: raw.readUrl(nodeId, { download: true, name }),
  }
}

async function resolveNode(source: ContentRef, session: NfspPreviewSession, signal?: AbortSignal): Promise<NodeInfo> {
  await session.ensure()
  if (signal?.aborted) throw new PreviewError('CANCELLED', 'Cancelled')
  let info: NodeInfo | null
  try {
    info = await session.client().resolve(session.locate(source), [...WANT])
  } catch (err) {
    throw toPreviewError(err)
  }
  if (!info) throw new PreviewError('NOT_FOUND', 'This content no longer exists')
  return info
}

// ─── `repr` wire (frozen with nfs_server preview/rpc.rs and websdk nfsp.ts) ───

function mapWireResult(result: ReprResult): PreviewResult {
  // `document` is a PDF; `sheet` (an xlsx workbook) and `html` name their renderers.
  return {
    resultType: result.result_type === 'document' ? 'pdf' : result.result_type,
    readRef: { kind: 'url', url: absoluteUrl(result.read_url) },
    mediaType: result.media_type,
    sourceVersion: result.source_version,
    width: result.width,
    height: result.height,
    durationSeconds: result.duration,
    fidelityNote: result.fidelity,
    cacheable: true,
  }
}

function mapWireRecord(record: Exclude<ReprRecord, { state: 'unsupported' }>): PreviewWorkState {
  if (record.state === 'completed') {
    return { workKey: record.work_key, state: 'completed', attemptId: record.attempt_id, result: mapWireResult(record.result) }
  }
  if (record.state === 'failed') {
    return {
      workKey: record.work_key,
      state: 'failed',
      attemptId: record.attempt_id,
      error: { code: record.error.code, message: record.error.message, retryable: record.error.retryable, retryAfter: record.error.retry_after },
    }
  }
  return { workKey: record.work_key, state: 'processing', attemptId: record.attempt_id, progress: record.progress, retryAfterMs: record.retry_after_ms }
}

/** The nfs_server profile (preview/convert.rs) a request needs; null = only the node can tell. */
function reprProfileOf(request: EnsurePreviewWorkRequest): string | null {
  if (request.targetProfile.purpose === 'thumbnail') return 'thumbnail'
  if (request.targetProfile.purpose === 'inline') return 'inline-video'
  const document = pipelineDocumentProfile(request.mediaType)
  if (document) return document
  switch (rendererForMediaType(request.mediaType ?? '')) {
    case 'image':
      return 'preview-image'
    case 'video':
      return 'preview-video'
    case 'audio':
      return 'preview-audio'
    default:
      return null
  }
}

/** Where the node finds the bytes: an NFSP ref, a bucket binding or a named object. */
async function reprTarget(resolved: PreviewPipelineSource): Promise<{ at: WireRef | null; source?: ReprSource } | null> {
  const bucketRef = bucketRefOf(resolved)
  if (bucketRef) {
    const parsed = bucket.parseBucketObjUrl(bucketRef.url)
    if (!parsed) return null
    return { at: null, source: { bucket: { bucket_id: parsed.bucketId, key: parsed.key, version: bucketRef.version, access_token: bucketRef.token } } }
  }
  if (resolved.providerHandle) return { at: resolved.providerHandle as WireRef }
  if (isObjectIdRef(resolved.originalSource) && resolved.sourceObjectId) return { at: null, source: { obj_id: resolved.sourceObjectId } }
  if (resolved.pipelineObjectId) return { at: null, source: { obj_id: await resolved.pipelineObjectId() } }
  return null
}

export function createNfspPreviewProvider(session: NfspPreviewSession = DEFAULT_SESSION): PreviewProvider {
  // A thumbnail and the open viewer can request the same bytes at the same time.
  const zoneSnapshots = new WeakMap<File, Promise<string>>()
  function snapshotForConversion(file: File): Promise<string> {
    const existing = zoneSnapshots.get(file)
    if (existing) return existing
    const pending = (async () => {
      const endpoint = session.client().raw.baseUrl
      const sessionToken = new URL(endpoint, window.location.href).origin === window.location.origin ? await getActiveSessionToken() : null
      // Materialize from the complete captured File, without reusing a server-side sampled quick hash.
      const snapshot = await ndm.importFiles([file], { mode: 'single_file', endpoint: '', autoStartUpload: false })
      try {
        const status = await ndm.ensureUploaded(snapshot.sessionId, { endpoint, sessionToken })
        if (status.objectStatus !== 'ready') throw new PreviewError('NETWORK', 'Could not prepare these bytes for preview', { retryable: true })
        return snapshot.selection.objectId
      } finally {
        ndm.releaseImportSession(snapshot.sessionId)
      }
    })().catch(error => {
      zoneSnapshots.delete(file)
      throw error
    })
    zoneSnapshots.set(file, pending)
    return pending
  }

  /** What each unfinished work was asked for: a restarted server wants to check access to the content again. */
  const unfinished = new Map<string, EnsurePreviewWorkRequest>()
  const settle = (state: PreviewWorkState): PreviewWorkState => {
    if (state.state !== 'processing') unfinished.delete(state.workKey)
    return state
  }

  const provider: PreviewProvider = {
    id: 'nfsp',

    async resolvePreviewSource(source, { signal }) {
      const bucketRef = asBucketObjectRef(source)
      if (bucketRef) return resolveBucketSource(bucketRef, signal)
      if (isObjectIdRef(source) && !source.innerPath) {
        const endpoint = nfspBaseUrl()
        const token = new URL(endpoint).origin === window.location.origin ? await getActiveSessionToken() : null
        return resolveNdmSource(source, endpoint, token, signal)
      }
      if (isBlobRef(source)) {
        const { blob, name, zoneSource } = source.value
        const hint = blob.type || mediaTypeFromExtension(extensionOf(name))
        const ref = zoneSource ? parseObjRefString(zoneSource) : undefined
        // Only a whole immutable object was read by this ID. A path may have changed since the draft was added.
        const objectId = ref?.kind === 'object-id' && !ref.innerPath ? ref.objectId : undefined
        return {
          originalSource: source,
          displayName: name ?? 'Dropped content',
          size: blob.size,
          objectType: 'file',
          mediaTypeHints: hint ? [hint] : [],
          readRef: { kind: 'blob', blob },
          pipelineObjectId: objectId ? async () => objectId : zoneSource && blob instanceof File ? () => snapshotForConversion(blob) : undefined,
        }
      }
      const info = await resolveNode(source, session, signal)
      const name = info.name ?? (isCyfsPathRef(source) ? cyfsPathToLocal(source.path).split('/').pop() : undefined)
      const hint = name ? mediaTypeFromExtension(extensionOf(name)) : undefined
      const containerPath = isCyfsPathRef(source) ? parentCyfsPath(normalizeCyfsPath(source.path)) : null
      const archiveParent = isObjectIdRef(source) && source.innerPath ? parentInnerPath(source.innerPath) : null
      return {
        originalSource: source,
        sourceObjectId: info.ref.type === 'object' ? info.ref.obj_id : undefined,
        inputObjectId: info.obj_id,
        versionToken: info.etag ?? info.revision,
        displayName: name,
        size: info.size,
        objectType: info.kind,
        mediaTypeHints: hint ? [hint] : [],
        readRef: readRefOf(info, name, session),
        containerRef: containerPath
          ? { kind: 'cyfs-path', path: containerPath }
          : archiveParent && isObjectIdRef(source) ? { kind: 'object-id', objectId: source.objectId, innerPath: archiveParent } : undefined,
        providerHandle: info.ref,
      }
    },

    async enumerateContainer(container, { signal }) {
      await session.ensure()
      const client = session.client()
      const at = session.locate(container)
      const containerLocal = isCyfsPathRef(container) ? cyfsPathToLocal(container.path) : null
      const items: PreviewSessionItemInput[] = []
      let cursor: string | undefined
      const limit = effectiveListLimit(500)
      const MAX_ITEMS = 5000
      for (;;) {
        if (signal?.aborted) throw new PreviewError('CANCELLED', 'Cancelled')
        let listing
        try {
          listing = await client.list(at, { cursor, limit, order: 'name' }, ['base'])
        } catch (err) {
          throw toPreviewError(err)
        }
        if (!listing) throw new PreviewError('NOT_FOUND', 'This folder no longer exists')
        for (const entry of listing.entries) {
          if (entry.target.kind !== 'file') continue
          const canonical = entry.canonical_path
          if (canonical?.startsWith('cyfs://')) {
            items.push({ id: entry.entry_ref, source: { kind: 'cyfs-path', path: normalizeCyfsPath(canonical) }, title: entry.name })
          } else if (containerLocal !== null) {
            const path = containerLocal === '/' ? `/${entry.name}` : `${containerLocal}/${entry.name}`
            items.push({ id: entry.entry_ref, source: { kind: 'cyfs-path', path: normalizeCyfsPath(path) }, title: entry.name })
          } else if (entry.target.ref.type === 'object') {
            const { obj_id: objectId, inner_path: innerPath } = entry.target.ref
            items.push({ id: entry.entry_ref, source: innerPath ? { kind: 'object-id', objectId, innerPath } : { kind: 'object-id', objectId }, title: entry.name })
          }
          if (items.length >= MAX_ITEMS) return items
        }
        if (!listing.next_cursor || listing.entries.length === 0) return items
        cursor = listing.next_cursor
      }
    },

    async ensurePreviewWork(request) {
      await session.ensure()
      const raw = session.client().raw
      const capability = raw.reprCapability
      const profile = reprProfileOf(request)
      const profiles = capability?.available ? capability.profiles : []
      if (!raw.features.includes(REPR_FEATURE) || (profile && !profiles.includes(profile))) {
        // `detail` names the missing converters, also next to `available: true`.
        const detail = capability && 'detail' in capability ? capability.detail : undefined
        return { kind: 'unsupported', reason: 'no-pipeline', detail: detail ?? 'The content server has no Preview Pipeline' }
      }
      const { source, runtimeProfile, targetProfile, options } = request
      options?.signal?.throwIfAborted()
      const target = await reprTarget(source)
      options?.signal?.throwIfAborted()
      if (!target) return { kind: 'unsupported', reason: 'not-content', detail: 'The source has no stable content identity' }
      // An older node rejects the field it does not know.
      const edges = capability?.available ? capability.thumbnail_edges : undefined
      const maxEdge = targetProfile.purpose === 'thumbnail' && edges?.length ? thumbnailEdge(targetProfile.viewport, edges) : undefined
      try {
        const record = await raw.repr(target.at, {
          purpose: targetProfile.purpose,
          ...(maxEdge ? { max_edge: maxEdge } : {}),
          source: target.source,
          runtime: {
            accept: runtimeProfile.acceptTypes,
            image: runtimeProfile.imageMediaTypes,
            video: runtimeProfile.videoMediaTypes,
            audio: runtimeProfile.audioMediaTypes,
            video_codecs: runtimeProfile.videoCodecs,
            heic: runtimeProfile.heic,
            pdf_inline: runtimeProfile.pdfInline,
          },
          retry: options?.retry || undefined,
          expected_attempt_id: options?.expectedAttemptId,
        })
        if (record.state === 'unsupported') return { kind: 'unsupported', reason: record.reason, detail: record.detail }
        const state = mapWireRecord(record)
        if (state.state === 'processing') unfinished.set(state.workKey, { ...request, options: undefined })
        return settle(state)
      } catch (err) {
        const mapped = toPreviewError(err)
        if (mapped.code === 'UNSUPPORTED') {
          return { kind: 'unsupported', reason: 'no-pipeline', detail: mapped.detail }
        }
        throw mapped
      }
    },

    async getPreviewWork(workKey, { signal }) {
      if (signal?.aborted) throw new PreviewError('CANCELLED', 'Cancelled')
      try {
        const record = await session.client().raw.getRepr(workKey)
        if (record.state === 'unsupported') throw new PreviewError('UNSUPPORTED', record.detail ?? 'No Preview Pipeline for this content')
        return settle(mapWireRecord(record))
      } catch (err) {
        const request = err instanceof NfspError && err.details.reason === 'repr_required' ? unfinished.get(workKey) : undefined
        if (!request) throw toPreviewError(err)
        unfinished.delete(workKey)
        const state = await provider.ensurePreviewWork({ ...request, options: { signal } })
        if ('kind' in state) throw new PreviewError('UNSUPPORTED', state.detail ?? 'No Preview Pipeline for this content')
        return state
      }
    },
  }
  return provider
}
