/**
 * URL-scheme → FolderReader registry (same data-driven pattern as the
 * context-menu registry). Plugging in a real backend = registering a new
 * provider; the UI keeps resolving through `resolveReader()`.
 */

import type { FolderReader } from './FolderReader'
import { normalizeUrl, urlScheme } from './urls'

export interface ReaderProvider {
  scheme: string // 'dfs' | 'view' | 'collection' | ...
  create(url: string): FolderReader
}

const providers = new Map<string, ReaderProvider>()

/** Register a provider; returns a disposer that unregisters it. */
export function registerReaderProvider(provider: ReaderProvider): () => void {
  providers.set(provider.scheme, provider)
  return () => {
    if (providers.get(provider.scheme) === provider) providers.delete(provider.scheme)
  }
}

export function resolveReader(url: string): FolderReader {
  const canonical = normalizeUrl(url)
  const scheme = urlScheme(canonical)
  const provider = scheme ? providers.get(scheme) : null
  if (!provider) {
    // Only the scheme: the address may carry a credential.
    throw new Error(`filebrowser: no reader registered for ${scheme}://`)
  }
  return provider.create(canonical)
}

/** Whether Files has a reader for this address; creating one does not contact the server. */
export function hasReader(url: string): boolean {
  try {
    resolveReader(url)
    return true
  } catch {
    return false
  }
}
