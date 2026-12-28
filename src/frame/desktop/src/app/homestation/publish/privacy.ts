/* Where a photo was taken stays on the phone unless the author writes a place (F5). Before upload — the bytes decide
 * the ObjId — a JPEG loses its GPS data: the Exif GPS directory is emptied and XMP GPS properties are blanked, in
 * place, so every offset in the file (multi-picture JPEGs from phones included) stays valid. Other formats (HEIC,
 * PNG, phone videos) can't be rewritten here: their location is only left out of the file's meta, and the composer
 * says the original still carries it. */

import { probedMetaOf } from '../api/fileKind'

const TYPE_SIZE = [0, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8, 4, 8, 4]
const GPS_POINTER = 0x8825

function clearExifGps(bytes: Uint8Array, tiff: number, end: number): boolean {
  if (tiff + 8 > end) return false
  const little = bytes[tiff] === 0x49 && bytes[tiff + 1] === 0x49
  if (!little && !(bytes[tiff] === 0x4d && bytes[tiff + 1] === 0x4d)) return false
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const u16 = (at: number) => view.getUint16(at, little)
  const u32 = (at: number) => view.getUint32(at, little)
  const ifd0 = tiff + u32(tiff + 4)
  if (ifd0 + 2 > end) return false
  const count = u16(ifd0)
  for (let index = 0; index < count; index++) {
    const entry = ifd0 + 2 + index * 12
    if (entry + 12 > end) return false
    if (u16(entry) !== GPS_POINTER) continue
    const gps = tiff + u32(entry + 8)
    if (gps + 2 > end) return false
    const fields = u16(gps)
    for (let field = 0; field < fields; field++) {
      const at = gps + 2 + field * 12
      if (at + 12 > end) break
      const size = (TYPE_SIZE[u16(at + 2)] ?? 1) * u32(at + 4)
      if (size > 4) {
        const data = tiff + u32(at + 8)
        if (data >= tiff && data + size <= end) bytes.fill(0, data, data + size)
      }
      bytes.fill(0, at, at + 12)
    }
    // an empty directory: no fields, and the next-directory link (now the first cleared field) is 0
    view.setUint16(gps, 0, little)
    return fields > 0
  }
  return false
}

const XMP_GPS = /<exif:GPS\w+>[^<]*<\/exif:GPS\w+>|exif:GPS\w+="[^"]*"|<exif:GPS\w+>[\s\S]*?<\/exif:GPS\w+>/g

function blankXmpGps(bytes: Uint8Array, start: number, end: number): boolean {
  const text = new TextDecoder('latin1').decode(bytes.subarray(start, end))
  let found = false
  for (const match of text.matchAll(XMP_GPS)) {
    bytes.fill(0x20, start + match.index, start + match.index + match[0].length)
    found = true
  }
  return found
}

const startsWith = (bytes: Uint8Array, at: number, text: string) => [...text].every((char, index) => bytes[at + index] === char.charCodeAt(0))

/** Clears the GPS data of the JPEG starting at `start`; returns where it ends (after EOI) and whether it had any. */
function clearJpeg(bytes: Uint8Array, start: number): { end: number; changed: boolean } {
  let changed = false
  let at = start + 2
  while (at + 4 <= bytes.length) {
    if (bytes[at] !== 0xff) return { end: bytes.length, changed }
    const marker = bytes[at + 1]
    if (marker === 0xff) { at++; continue }
    if (marker === 0xd9) return { end: at + 2, changed }
    if (marker === 0x01 || (marker >= 0xd0 && marker <= 0xd8)) { at += 2; continue }
    const length = (bytes[at + 2] << 8) | bytes[at + 3]
    const body = at + 4
    const end = at + 2 + length
    if (length < 2 || end > bytes.length) return { end: bytes.length, changed }
    if (marker === 0xe1 && startsWith(bytes, body, 'Exif\0\0')) changed = clearExifGps(bytes, body + 6, end) || changed
    else if (marker === 0xe1 && startsWith(bytes, body, 'http://ns.adobe.com/xap/1.0/')) changed = blankXmpGps(bytes, body, end) || changed
    at = end
    if (marker === 0xda) {
      // entropy-coded data up to the next marker (0xFF followed by anything but stuffing or a restart)
      while (at + 1 < bytes.length && !(bytes[at] === 0xff && bytes[at + 1] !== 0 && (bytes[at + 1] < 0xd0 || bytes[at + 1] > 0xd7))) at++
    }
  }
  return { end: bytes.length, changed }
}

/** A JPEG's bytes without GPS data (pictures embedded after the main one too); null when there was none to clear. */
export function withoutJpegLocation(bytes: Uint8Array): Uint8Array | null {
  if (bytes[0] !== 0xff || bytes[1] !== 0xd8) return null
  const copy = bytes.slice()
  let { end, changed } = clearJpeg(copy, 0)
  while (end < copy.length) {
    let next = end
    while (next + 2 < copy.length && !(copy[next] === 0xff && copy[next + 1] === 0xd8 && copy[next + 2] === 0xff)) next++
    if (next + 2 >= copy.length) break
    const embedded = clearJpeg(copy, next)
    changed = embedded.changed || changed
    end = Math.max(embedded.end, next + 2)
  }
  return changed ? copy : null
}

export interface PreparedFile {
  file: File
  /** The bytes or the meta said where it was taken. */
  hadLocation: boolean
  /** The bytes still carry it (a format this browser can't rewrite). */
  locationKept: boolean
}

/** A picked photo or video as it will be uploaded: a JPEG's GPS data removed; the location never goes into the meta. */
export async function prepareForUpload(file: File): Promise<PreparedFile> {
  const meta = await probedMetaOf(file).catch(() => null)
  const jpeg = meta?.mime === 'image/jpeg' || file.type === 'image/jpeg'
  if (jpeg) {
    const cleared = withoutJpegLocation(new Uint8Array(await file.arrayBuffer()))
    if (cleared) return { file: new File([cleared as BlobPart], file.name, { type: file.type || 'image/jpeg', lastModified: file.lastModified }), hadLocation: true, locationKept: false }
    return { file, hadLocation: !!meta?.geo, locationKept: false }
  }
  return { file, hadLocation: !!meta?.geo, locationKept: !!meta?.geo }
}
