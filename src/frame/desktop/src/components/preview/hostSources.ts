import type { ComponentType } from 'react'
import type { ContentPreviewProps } from '../ContentPreview'
import type { ContentRef, PreviewPipelineSource, PreviewProvider, ResolvedPreviewSource } from './types'

export interface PreviewSourceResolver {
  /** A host-owned directory that is browsed through the host's access context. */
  FolderView?: ComponentType<ContentPreviewProps>
  resolvePreviewSource(
    source: ContentRef,
    opts: { signal?: AbortSignal; permissionsContext?: unknown },
  ): Promise<ResolvedPreviewSource>
  /**
   * The source without reading it, where `resolvePreviewSource` reads the whole original (an attachment behind a
   * bearer route): thumbnails and inline videos ask the Pipeline with this and resolve only to fall back on the original.
   */
  describePreviewSource?(source: ContentRef, opts: { signal?: AbortSignal }): Promise<PreviewPipelineSource>
  /** Pipeline work for this kind when it needs another session than the system provider's. */
  ensurePreviewWork?: PreviewProvider['ensurePreviewWork']
}

const resolvers = new Map<string, PreviewSourceResolver>()

export function registerPreviewSourceResolver(kind: string, resolver: PreviewSourceResolver): () => void {
  resolvers.set(kind, resolver)
  return () => {
    if (resolvers.get(kind) === resolver) resolvers.delete(kind)
  }
}

export function previewSourceResolverFor(kind: string): PreviewSourceResolver | undefined {
  return resolvers.get(kind)
}
