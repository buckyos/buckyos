/* The cover a post is published with (F4, P2). It is part of the object, so it is made now: the chosen article
 * template or picture, the chosen video frame, a voice note's embedded picture, a template for files. A post whose
 * cover-making parts didn't change keeps the cover it has. Making a cover never stops a post from publishing. */

import { articleCoverFile } from '../covers/article'
import { embeddedAudioCover, filesCoverFile } from '../covers/media'
import { coverPictureKey, type CoverPicture } from '../covers/picture'
import type { ArticleCoverData, FilesCoverKind } from '../covers/templates'
import type { PublishInput } from '../datamodel/inputs'
import type { DraftMode } from '../datamodel/types'
import type { ObjId } from '../protocol/feed'
import type { ArticleCoverChoice, FrameCapture } from './CoverPicker'
import { coverKey, type ComposerSeed } from './seed'

export interface CoverContext {
  mode: DraftMode
  input: PublishInput
  existing?: ComposerSeed['cover']
  article: { choice: ArticleCoverChoice; data: Omit<ArticleCoverData, 'picture'>; picture?: CoverPicture }
  frame: FrameCapture | null
  localFile: (attachmentId: string) => File | undefined
  countLabel: (kind: FilesCoverKind, total: number) => string
  upload: (file: File, key: string) => Promise<ObjId>
}

async function attempt(make: () => Promise<File | null>, upload: (file: File) => Promise<ObjId>): Promise<ObjId | undefined> {
  try {
    const file = await make()
    return file ? await upload(file) : undefined
  } catch {
    return undefined
  }
}

export async function makeCover(context: CoverContext): Promise<ObjId | undefined> {
  const { mode, input, existing } = context
  if (mode === 'article') {
    const { choice, data, picture } = context.article
    if (choice.kind === 'current') return existing?.object
    if (choice.kind === 'own') return choice.object
    const key = `article:${choice.template}:${data.title}:${data.summary}:${picture ? coverPictureKey(picture) : ''}`
    return attempt(() => articleCoverFile(choice.template, data, picture), file => context.upload(file, key))
  }
  if (input.link) return undefined
  const kept = existing && existing.key === coverKey(input, mode) ? existing.object : undefined
  const video = input.attachments.find(attachment => attachment.kind === 'video')
  if (video) {
    if (context.frame && context.localFile(video.id)) {
      const made = await attempt(context.frame, file => context.upload(file, `frame:${video.id}:${file.size}`))
      if (made) return made
    }
    return kept
  }
  if (kept) return kept
  const audio = input.attachments.find(attachment => attachment.kind === 'audio')
  if (audio) {
    const local = context.localFile(audio.id)
    const embedded = local ? await attempt(() => embeddedAudioCover(local), file => context.upload(file, `audio:${audio.id}`)) : undefined
    return embedded ?? attempt(() => filesCoverFile({ kind: 'audio', names: [audio.name], total: 1, countLabel: '' }), file => context.upload(file, `audio-template:${audio.id}`))
  }
  const files = input.attachments.filter(attachment => attachment.kind === 'file' || attachment.kind === 'dir')
  if (files.length) {
    const kind: FilesCoverKind = files.length === 1 && files[0].kind === 'dir' ? 'folder' : 'files'
    const names = files.map(attachment => attachment.name)
    return attempt(() => filesCoverFile({ kind, names, total: files.length, countLabel: context.countLabel(kind, files.length) }), file => context.upload(file, `files:${names.join('/')}`))
  }
  return undefined
}
