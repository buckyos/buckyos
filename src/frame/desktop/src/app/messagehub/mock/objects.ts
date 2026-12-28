import type { AttachmentDirectory } from '../../../components/conversation/input/attachmentDraft'
import { ObjectRouteError, retryingObjectRead, type ObjectAccess, type ObjectInfo } from '../../../components/conversation/history/objectAccess'

interface MockObject {
  name: string
  mimeType: string
  dimensions?: { width: number; height: number }
  make: () => Promise<Blob>
}

// Literal codes only; the table is reset before the code width would grow.
function lzwLiterals(indices: Uint8Array, minCodeSize: number): number[] {
  const clear = 1 << minCodeSize
  const width = minCodeSize + 1
  const maxRun = (1 << minCodeSize) - 2
  const out: number[] = []
  let acc = 0
  let bits = 0
  const emit = (code: number) => {
    acc |= code << bits
    bits += width
    while (bits >= 8) {
      out.push(acc & 0xff)
      acc >>= 8
      bits -= 8
    }
  }
  let run = 0
  emit(clear)
  for (const index of indices) {
    if (run === maxRun) {
      emit(clear)
      run = 0
    }
    emit(index)
    run += 1
  }
  emit(clear + 1)
  if (bits > 0) out.push(acc & 0xff)
  return out
}

function encodeGif(width: number, height: number, palette: Array<[number, number, number]>, frames: Uint8Array[], delayCs: number): Uint8Array {
  const bytes: number[] = []
  const push = (...values: number[]) => {
    for (const value of values) bytes.push(value)
  }
  const word = (value: number) => push(value & 0xff, (value >> 8) & 0xff)
  const ascii = (text: string) => push(...[...text].map(char => char.charCodeAt(0)))
  ascii('GIF89a')
  word(width)
  word(height)
  push(0xf2, 0, 0) // global colour table, 8 entries
  for (const [r, g, b] of palette) push(r, g, b)
  push(0x21, 0xff, 0x0b)
  ascii('NETSCAPE2.0')
  push(0x03, 0x01, 0x00, 0x00, 0x00) // loop forever
  for (const frame of frames) {
    push(0x21, 0xf9, 0x04, 0x00)
    word(delayCs)
    push(0x00, 0x00)
    push(0x2c)
    word(0)
    word(0)
    word(width)
    word(height)
    push(0x00)
    push(3)
    const data = lzwLiterals(frame, 3)
    for (let i = 0; i < data.length; i += 255) {
      const chunk = data.slice(i, i + 255)
      push(chunk.length, ...chunk)
    }
    push(0x00)
  }
  push(0x3b)
  return new Uint8Array(bytes)
}

function makeOrbitGif(): Blob {
  const width = 160
  const height = 100
  const palette: Array<[number, number, number]> = [
    [24, 32, 56], [52, 72, 120], [96, 165, 250], [250, 204, 21],
    [244, 114, 182], [255, 255, 255], [34, 197, 94], [15, 20, 36],
  ]
  const frames: Uint8Array[] = []
  const count = 12
  for (let f = 0; f < count; f += 1) {
    const pixels = new Uint8Array(width * height)
    const angle = (f / count) * Math.PI * 2
    const cx = width / 2 + Math.cos(angle) * 48
    const cy = height / 2 + Math.sin(angle) * 28
    for (let y = 0; y < height; y += 1) {
      for (let x = 0; x < width; x += 1) {
        const dx = x - width / 2
        const dy = (y - height / 2) * 1.7
        let color = (x + y) % 16 < 8 ? 0 : 7
        if (Math.abs(Math.hypot(dx, dy) - 50) < 1.2) color = 1
        if (Math.hypot(x - width / 2, y - height / 2) < 10) color = 3
        if (Math.hypot(x - cx, y - cy) < 8) color = f % 2 === 0 ? 2 : 4
        pixels[y * width + x] = color
      }
    }
    frames.push(pixels)
  }
  return new Blob([encodeGif(width, height, palette, frames, 8) as BlobPart], { type: 'image/gif' })
}

function makeFakeMov(): Blob {
  const head = [0, 0, 0, 0x14, ...[...'ftypqt  '].map(c => c.charCodeAt(0)), 0, 0, 0, 0, ...[...'qt  '].map(c => c.charCodeAt(0))]
  return new Blob([new Uint8Array([...head, ...new Array(8192).fill(0)])], { type: 'video/quicktime' })
}

/** A 16 kHz mono WAV whose loudness rises and falls like speech, for voice-note fixtures. */
function makeVoiceWav(seconds: number): Blob {
  const rate = 16_000
  const count = Math.round(seconds * rate)
  const view = new DataView(new ArrayBuffer(44 + count * 2))
  const ascii = (offset: number, text: string) => [...text].forEach((char, index) => view.setUint8(offset + index, char.charCodeAt(0)))
  ascii(0, 'RIFF')
  view.setUint32(4, 36 + count * 2, true)
  ascii(8, 'WAVEfmt ')
  view.setUint32(16, 16, true)
  view.setUint16(20, 1, true)
  view.setUint16(22, 1, true)
  view.setUint32(24, rate, true)
  view.setUint32(28, rate * 2, true)
  view.setUint16(32, 2, true)
  view.setUint16(34, 16, true)
  ascii(36, 'data')
  view.setUint32(40, count * 2, true)
  for (let index = 0; index < count; index += 1) {
    const time = index / rate
    const envelope = Math.max(0, Math.sin(time * Math.PI * 2.2)) * (0.45 + 0.4 * Math.sin(time * 1.7))
    view.setInt16(44 + index * 2, Math.round(Math.sin(time * Math.PI * 2 * 220) * envelope * 12_000), true)
  }
  return new Blob([view.buffer], { type: 'audio/wav' })
}

/** Waveform of `cyfile:mock-voice-note`, as the recorder would have sent it. */
export const MOCK_VOICE_NOTE = {
  objId: 'cyfile:mock-voice-note',
  label: 'voice-20261019-091500.wav',
  voice: { duration_ms: 3200, waveform: [2, 12, 24, 30, 28, 18, 6, 1, 0, 4, 15, 26, 31, 27, 16, 5, 0, 2, 10, 21, 27, 25, 15, 4, 0, 1, 8, 17, 22, 20, 11, 3] },
}

const generators = () => import('../../../components/preview/mockProvider')

const MOCK_OBJECTS: Record<string, MockObject> = {
  'cyfile:mock-gif-orbit': { name: 'orbit-loader.gif', mimeType: 'image/gif', make: async () => makeOrbitGif() },
  'cyfile:mock-photo-harbor': { name: 'harbor-sunset.png', mimeType: 'image/png', dimensions: { width: 1200, height: 800 }, make: async () => (await generators()).makeMockPng('Harbor sunset', 'harbor-sunset', 1200, 800) },
  'cyfile:mock-video-clip': {
    name: 'screen-recording.webm',
    mimeType: 'video/webm',
    make: async () => {
      const blob = await (await generators()).makeMockWebm()
      if (!blob) throw new Error('415 this runtime cannot record video')
      return blob
    },
  },
  'cyfile:mock-video-interview': { name: 'interview-cut.mov', mimeType: 'video/quicktime', make: async () => makeFakeMov() },
  [MOCK_VOICE_NOTE.objId]: { name: MOCK_VOICE_NOTE.label, mimeType: 'audio/wav', make: async () => makeVoiceWav(MOCK_VOICE_NOTE.voice.duration_ms / 1000) },
  'cyfile:mock-doc-brief': { name: 'design-brief.pdf', mimeType: 'application/pdf', make: async () => (await generators()).makeMockPdf('Design brief', ['Dashboard redesign — goals, scope and review dates.', 'Generated MessageHub mock attachment.']) },
}

const blobs = new Map<string, Promise<Blob>>()
const urls = new Map<string, Promise<string>>()
const uploads = new Map<string, MockObject>()
const directories = new Map<string, AttachmentDirectory>()

export function registerMockDirectory(objId: string, directory: AttachmentDirectory) { directories.set(objId, directory) }

function resolveMockId(objId: string, innerPath?: string): string {
  if (!innerPath) return objId
  let node: AttachmentDirectory | { kind: 'file'; file: File } | undefined = directories.get(objId)
  for (const part of innerPath.split('/')) node = node?.kind === 'dir' ? node.children.find(child => (child.kind === 'dir' ? child.name : child.file.name) === part) : undefined
  if (!node) throw new Error('404 object unavailable')
  const key = `${objId}/${innerPath}`
  if (node.kind === 'dir') registerMockDirectory(key, node)
  else registerMockUpload(key, node.file.name, node.file)
  return key
}

export function registerMockUpload(objId: string, name: string, blob: Blob) {
  uploads.set(objId, { name, mimeType: blob.type, make: async () => blob })
}

const specOf = (objId: string): MockObject | undefined => MOCK_OBJECTS[objId] ?? uploads.get(objId)

function blobOf(objId: string): Promise<Blob> {
  const spec = specOf(objId)
  if (!spec) return Promise.reject(new Error('404 object unavailable'))
  let pending = blobs.get(objId)
  if (!pending) {
    pending = spec.make()
    pending.catch(() => blobs.delete(objId))
    blobs.set(objId, pending)
  }
  return pending
}

/**
 * What a test wants the route to do, by file name: refuse reads
 * (`window.__mockObjectAnswers = { 'a.pdf': { status, reason, retryAfter } }`)
 * or describe a file as still in another Zone (`window.__mockRemoteObjects = ['a.webm']`).
 * `window.__mockContentReads = []` collects the names whose whole content was read.
 */
interface MockObjectAnswer { status: number; reason: string; retryAfter?: number; contentOnly?: boolean }
const testHooks = () => window as Window & { __mockObjectAnswers?: Record<string, MockObjectAnswer>; __mockRemoteObjects?: string[]; __mockContentReads?: string[] }

function answerOf(objId: string, read: 'describe' | 'content') {
  const name = specOf(objId)?.name
  const answer = name ? testHooks().__mockObjectAnswers?.[name] : undefined
  if (answer && (read === 'content' || !answer.contentOnly)) throw new ObjectRouteError(answer.status, answer.reason, answer.retryAfter)
}

export const mockObjectAccess: ObjectAccess = {
  describe(objId, _context, innerPath) {
    return retryingObjectRead(() => mockDescribe(objId, innerPath))
  },
  contentUrl(objId, _context, innerPath) {
    objId = resolveMockId(objId, innerPath)
    testHooks().__mockContentReads?.push(specOf(objId)?.name ?? objId)
    let pending = urls.get(objId)
    if (!pending) {
      const id = objId
      pending = retryingObjectRead(async () => {
        answerOf(id, 'content')
        return URL.createObjectURL(await blobOf(id))
      })
      pending.catch(() => urls.delete(id))
      urls.set(objId, pending)
    }
    return pending
  },
  async collect(objId, context) {
    const spec = specOf(objId)
    if (!spec || !context) throw new Error('404 object unavailable')
    const key = `${context.slice(context.lastIndexOf('/') + 1)}/${spec.name}`
    mockCollected.set(key, objId)
    return { bucketId: 'user/msg-center/mock/collected', key }
  },
  async prepareSave(objId, _context, innerPath) {
    const id = resolveMockId(objId, innerPath)
    if (!directories.has(id) && !specOf(id)) throw new Error('404 object unavailable')
    return { objId: id, kind: directories.has(id) ? 'dir' : 'file' }
  },
}

async function mockDescribe(objId: string, innerPath?: string): Promise<ObjectInfo> {
  objId = resolveMockId(objId, innerPath)
  answerOf(objId, 'describe')
  const directory = directories.get(objId)
  if (directory) return {
    objId, name: directory.name, isFile: false, isDirectory: true,
    entries: directory.children.map(child => {
      const name = child.kind === 'dir' ? child.name : child.file.name
      return { name, objId: `${objId}/${name}`, isDirectory: child.kind === 'dir', size: child.kind === 'file' ? child.file.size : undefined }
    }),
  }
  const spec = specOf(objId)
  if (!spec) throw new Error('404 object unavailable')
  const blob = await blobOf(objId).catch(() => null)
  return { objId, isFile: true, name: spec.name, mimeType: spec.mimeType, size: blob?.size, ...spec.dimensions, remote: testHooks().__mockRemoteObjects?.includes(spec.name) } satisfies ObjectInfo
}

/** What the viewer collected (`collect`): key → object id, for tests. */
export const mockCollected = new Map<string, string>()
