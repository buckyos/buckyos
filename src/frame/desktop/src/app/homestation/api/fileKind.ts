import { ndn } from 'buckyos'
import type { AttachmentInput } from '../datamodel/inputs'

const probes = new WeakMap<File, Promise<ndn.FileMediaMeta>>()

/**
 * Everything the bytes of a picked file say, location included: Chromium leaves
 * `File.type` empty for HEIC and reports `video/quicktime` only by extension.
 * Picking and uploading share one probe.
 */
export function probedMetaOf(file: File): Promise<ndn.FileMediaMeta> {
  let probe = probes.get(file)
  if (!probe) {
    probe = ndn.probeFileMeta(file)
    probes.set(file, probe)
  }
  return probe
}

/** The meta an upload hands on as `fileMeta`: never the place a photo or video was taken (F5). */
export async function fileMetaOf(file: File): Promise<ndn.FileMediaMeta> {
  const meta = { ...await probedMetaOf(file) }
  delete meta.geo
  return meta
}

export function attachmentKindOf(mime: string | undefined): AttachmentInput['kind'] {
  if (mime?.startsWith('video/')) return 'video'
  if (mime?.startsWith('audio/')) return 'audio'
  if (mime?.startsWith('image/')) return 'image'
  return 'file'
}

export async function attachmentKindOfFile(file: File): Promise<AttachmentInput['kind']> {
  return attachmentKindOf((await probedMetaOf(file)).mime)
}
