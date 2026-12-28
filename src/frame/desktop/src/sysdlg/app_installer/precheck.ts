import * as sdk from 'buckyos'
import { InstallerCallError } from './rpc'

/** The part of websdk's browser PIKG reader (`import { pikg } from 'buckyos'`) the dialog uses. */
interface BrowserPikgReader {
  inspectPikgBlob(blob: Blob, options?: { contents?: boolean }): Promise<{ app_doc?: { show_name?: string; app_type?: string } }>
  isPikgError(error: unknown): boolean
}

const reader = (): BrowserPikgReader | undefined => (sdk as unknown as { pikg?: BrowserPikgReader }).pikg

/**
 * A file of this device is read here first (structure, AppDoc, signature, no payload contents): a file that is not a
 * package is refused before anything is uploaded. The server's `apps.inspect` still decides everything else.
 * Answers null when the file passed, or when this build of the SDK has no browser reader.
 */
export async function precheckLocalPackage(file: File): Promise<InstallerCallError | null> {
  const pikg = reader()
  if (!pikg) return null
  try {
    await pikg.inspectPikgBlob(file, { contents: false })
    return null
  } catch (error) {
    if (!pikg.isPikgError(error)) return null
    const detail = error as { stage?: string; entry?: string; message?: string }
    return new InstallerCallError('pikg.inspect', 'INVALID_PACKAGE', [detail.message, detail.stage, detail.entry].filter(Boolean).join(' · '))
  }
}
