/* The pictures of a long read being written: each is a file of the article's `cydir` (`images/<name>`), uploaded as
 * its own object as soon as it is inserted. The editor shows a picture from its local copy (also once uploaded), and one
 * the article already has (an edited post, a draft, a Zone file) as the Preview Pipeline's still at the long-read
 * editor's step, 2048, rather than its original. Only what is shown changes: the post refers to the original objects. */

import type { ndn } from 'buckyos'
import { ensurePreviewThumbnail } from '../../../components/preview/thumbnail'
import type { CoverPicture } from '../covers/picture'
import { fileSourceRef, stepBox } from '../media'
import type { ObjId } from '../protocol/feed'
import { IMAGE_PREFIX, articleImageName } from './schema'

export interface ArticleImage {
  name: string
  /** A copy on this device (inserted or pasted here); none for a picture the article already has. */
  url?: string
  status: 'uploading' | 'uploaded' | 'failed'
  object?: ObjId
  file?: ndn.FileObjectJson
  error?: string
}

/** What the editor shows of a picture: `url` once there is one; `failed` when its still couldn't be made. */
export interface ShownPicture { url?: string; via?: string; failed?: boolean }

const EDITOR_EDGE = 2048

interface Still extends ShownPicture { controller: AbortController }

const EXTENSIONS: Record<string, string> = { 'image/jpeg': 'jpg', 'image/png': 'png', 'image/gif': 'gif', 'image/webp': 'webp', 'image/heic': 'heic', 'image/heif': 'heif', 'image/avif': 'avif', 'image/svg+xml': 'svg' }

/** A picture's file name in the article directory: letters, digits, `.`, `_`, `-`, with an extension. */
export function pictureName(name: string, mime: string): string {
  const cleaned = name.normalize('NFC').replace(/\s+/g, '-').replace(/[^\p{L}\p{N}._-]/gu, '').replace(/^[.-]+/, '').slice(-80)
  const extension = EXTENSIONS[mime]
  if (!cleaned) return `image.${extension ?? 'png'}`
  return /\.[\p{L}\p{N}]{1,5}$/u.test(cleaned) || !extension ? cleaned : `${cleaned}.${extension}`
}

export class ArticleImages {
  private readonly images = new Map<string, ArticleImage>()
  private readonly listeners = new Set<() => void>()
  private readonly blobUrls: string[] = []
  private readonly stills = new Map<ObjId, Still>()
  private readonly covers = new Map<string, CoverPicture>()
  private readonly upload: (file: File) => Promise<ObjId>
  private version = 0

  constructor(upload: (file: File) => Promise<ObjId>) {
    this.upload = upload
  }

  getVersion = () => this.version

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener)
    return () => {
      this.listeners.delete(listener)
    }
  }

  private changed() {
    this.version++
    for (const listener of this.listeners) listener()
  }

  private uniqueName(name: string): string {
    if (!this.images.has(name)) return name
    const dot = name.lastIndexOf('.')
    const stem = dot > 0 ? name.slice(0, dot) : name
    const extension = dot > 0 ? name.slice(dot) : ''
    for (let index = 2; ; index++) if (!this.images.has(`${stem}-${index}${extension}`)) return `${stem}-${index}${extension}`
  }

  /** A picture the article already has (an edited post, a draft): `images/<name>` → its object. */
  addExisting(name: string, object: ObjId, file?: ndn.FileObjectJson): string {
    const known = this.images.get(name)
    const unique = known && known.object !== object ? this.uniqueName(name) : name
    this.images.set(unique, { name: unique, object, file, status: 'uploaded' })
    this.changed()
    return `${IMAGE_PREFIX}${unique}`
  }

  /** Inserts a picture of this device; the upload starts at once. Returns its address in the body. */
  addFile(file: File): string {
    const name = this.uniqueName(pictureName(file.name, file.type))
    const url = URL.createObjectURL(file)
    this.blobUrls.push(url)
    this.images.set(name, { name, url, status: 'uploading' })
    this.changed()
    void this.upload(file).then(
      object => this.update(name, { status: 'uploaded', object, error: undefined }),
      error => this.update(name, { status: 'failed', error: error instanceof Error ? error.message : String(error) }),
    )
    return `${IMAGE_PREFIX}${name}`
  }

  /** A picture of pasted HTML: copied into the article when its address can be read, else marked failed. */
  addRemote(src: string, alt: string): string {
    const tail = src.startsWith('data:') || src.startsWith('blob:') ? '' : decodeURIComponent(src.split(/[?#]/)[0].split('/').pop() ?? '')
    const name = this.uniqueName(pictureName(tail || alt || 'image', ''))
    this.images.set(name, { name, url: src, status: 'uploading' })
    void (async () => {
      try {
        const response = await fetch(src)
        if (!response.ok) throw new Error(`HTTP ${response.status}`)
        const blob = await response.blob()
        if (!blob.type.startsWith('image/')) throw new Error('not a picture')
        const file = new File([blob], pictureName(name, blob.type), { type: blob.type })
        const url = URL.createObjectURL(file)
        this.blobUrls.push(url)
        this.update(name, { url })
        const object = await this.upload(file)
        this.update(name, { status: 'uploaded', object })
      } catch (error) {
        this.update(name, { status: 'failed', error: error instanceof Error ? error.message : String(error) })
      }
    })()
    return `${IMAGE_PREFIX}${name}`
  }

  private update(name: string, patch: Partial<ArticleImage>) {
    const current = this.images.get(name)
    if (!current) return
    this.images.set(name, { ...current, ...patch })
    this.changed()
  }

  resolve(src: string): ArticleImage | undefined {
    const name = articleImageName(src)
    return name ? this.images.get(name) : undefined
  }

  /** The local copy, else the object's still (asked for once, then shared by every view of it). */
  shown(image: ArticleImage): ShownPicture {
    if (image.url) return { url: image.url, via: 'local' }
    if (!image.object) return {}
    const object = image.object
    let still = this.stills.get(object)
    if (!still) {
      const made: Still = { controller: new AbortController() }
      still = made
      this.stills.set(object, made)
      ensurePreviewThumbnail(fileSourceRef(object, image.file, image.name), stepBox(EDITOR_EDGE), made.controller.signal).then(
        thumbnail => {
          made.url = thumbnail.url
          made.via = thumbnail.via
          this.changed()
        },
        () => {
          if (made.controller.signal.aborted) return
          made.failed = true
          this.changed()
        },
      )
    }
    return { url: still.url, via: still.via, failed: still.failed }
  }

  /** The first picture of the body that is in the article, for the cover templates (the same value while it is). */
  coverPicture(sources: string[]): CoverPicture | undefined {
    const image = sources.map(src => this.resolve(src)).find(entry => entry?.status === 'uploaded')
    if (!image) return undefined
    const key = `${image.name}\n${image.url ?? ''}\n${image.object ?? ''}`
    let picture = this.covers.get(key)
    if (!picture) this.covers.set(key, (picture = { local: image.url, object: image.object, file: image.file, name: image.name }))
    return picture
  }

  /** What the body's pictures add to the publish input, and what still holds it back. */
  summarize(sources: string[]): { images: { name: string; object: ObjId }[]; uploading: number; failed: number } {
    const images: { name: string; object: ObjId }[] = []
    let uploading = 0
    let failed = 0
    for (const name of new Set(sources.map(articleImageName))) {
      const image = name ? this.images.get(name) : undefined
      if (!image) failed++
      else if (image.status === 'uploading') uploading++
      else if (image.status === 'failed' || !image.object) failed++
      else images.push({ name: image.name, object: image.object })
    }
    return { images, uploading, failed }
  }

  dispose() {
    for (const url of this.blobUrls) URL.revokeObjectURL(url)
    this.blobUrls.length = 0
    for (const still of this.stills.values()) still.controller.abort()
    this.stills.clear()
  }
}
