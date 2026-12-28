/* The composer's attachments: uploads with progress, cancel and retry, Zone items attached by object ID, reordering,
 * and the photo-location rule (F5) applied before a byte is uploaded. */

import type { ZoneContent } from 'buckyos/content'
import { useCallback, useEffect, useRef } from 'react'
import type { UseFormReturn } from 'react-hook-form'
import { attachmentKindOf, attachmentKindOfFile } from '../api/fileKind'
import { releaseAttachmentImport } from '../api/transport'
import type { AttachmentInput, PublishInput } from '../datamodel/inputs'
import { prepareInlineClip } from '../media'
import { useHomeStationStore } from '../store/context'
import { prepareForUpload } from './privacy'

interface Job {
  file: File | readonly File[]
  kind: AttachmentInput['kind']
  controller: AbortController
}

export interface LocationFound {
  /** The original bytes still carry the location (a format that can't be rewritten in the browser). */
  kept: boolean
}

export function useAttachments(form: UseFormReturn<PublishInput>, onLocation: (found: LocationFound) => void) {
  const store = useHomeStationStore()
  const jobs = useRef(new Map<string, Job>())
  const previews = useRef(new Map<string, string>())
  const locationRef = useRef(onLocation)
  useEffect(() => {
    locationRef.current = onLocation
  })
  useEffect(() => {
    const pending = jobs.current
    const urls = previews.current
    return () => {
      pending.forEach(job => {
        job.controller.abort()
        releaseAttachmentImport(job.file)
      })
      urls.forEach(url => URL.revokeObjectURL(url))
    }
  }, [])

  const update = useCallback((id: string, patch: Partial<AttachmentInput>) => {
    form.setValue('attachments', form.getValues('attachments').map(attachment => (attachment.id === id ? { ...attachment, ...patch } : attachment)), { shouldDirty: true })
  }, [form])

  const run = useCallback(async (id: string, kind: AttachmentInput['kind'], file: File | readonly File[]) => {
    const controller = new AbortController()
    jobs.current.set(id, { file, kind, controller })
    update(id, { status: 'uploading', error: undefined, progress: 0 })
    try {
      const object = await store.uploadAttachment(file, kind, { signal: controller.signal, onProgress: (loaded, total) => update(id, { progress: total ? Math.min(99, Math.round(loaded / total * 100)) : 0 }) })
      update(id, { status: 'uploaded', object, progress: 100 })
      // the feed plays a video's inline clip: its transcode starts now rather than when the first reader scrolls to it
      if (kind === 'video' && !Array.isArray(file)) prepareInlineClip(object, (file as File).name)
    } catch (error) {
      update(id, { status: controller.signal.aborted ? 'cancelled' : 'failed', error: error instanceof Error ? error.message : String(error) })
    }
  }, [store, update])

  const add = useCallback(async (kind: AttachmentInput['kind'], selected: File | readonly File[]) => {
    const id = crypto.randomUUID()
    const files = Array.isArray(selected) ? selected : null
    const name = files ? files[0]?.webkitRelativePath.split('/')[0] || 'folder' : (selected as File).name
    form.setValue('attachments', [...form.getValues('attachments'), { id, kind, name, status: 'uploading', progress: 0 }], { shouldDirty: true })
    let upload = selected
    if (!files && (kind === 'image' || kind === 'video')) {
      const prepared = await prepareForUpload(selected as File)
      upload = prepared.file
      if (prepared.hadLocation) locationRef.current({ kept: prepared.locationKept })
      if (kind === 'image') previews.current.set(id, URL.createObjectURL(prepared.file))
    }
    if (!form.getValues('attachments').some(attachment => attachment.id === id)) return
    await run(id, kind, upload)
  }, [form, run])

  /** Picked or pasted files of this device, each as the kind its bytes say. */
  const addFiles = useCallback((files: File[]) => {
    for (const file of files) void attachmentKindOfFile(file).then(kind => add(kind, file))
  }, [add])

  /** Zone items: one with an object ID is attached as it is; the others wait for `snapshot` (returns how many). */
  const addZone = useCallback((items: ZoneContent[]): number => {
    const ready = items.filter(item => item.objId)
    if (ready.length) {
      form.setValue('attachments', [
        ...form.getValues('attachments'),
        ...ready.map((item): AttachmentInput => ({
          id: crypto.randomUUID(),
          kind: item.kind === 'folder' ? 'dir' : attachmentKindOf(item.hints.mime),
          name: (item.hints.name ?? item.objId!).slice(0, 200),
          status: 'uploaded',
          object: item.objId,
        })),
      ], { shouldDirty: true })
    }
    return items.length - ready.length
  }, [form])

  const remove = useCallback((id: string) => {
    const job = jobs.current.get(id)
    if (job) {
      job.controller.abort()
      releaseAttachmentImport(job.file)
    }
    jobs.current.delete(id)
    form.setValue('attachments', form.getValues('attachments').filter(attachment => attachment.id !== id), { shouldDirty: true })
  }, [form])

  const retry = useCallback((id: string) => {
    const job = jobs.current.get(id)
    if (job) void run(id, job.kind, job.file)
  }, [run])

  const cancel = useCallback((id: string) => jobs.current.get(id)?.controller.abort(), [])

  const move = useCallback((from: number, to: number) => {
    const list = [...form.getValues('attachments')]
    if (from === to || from < 0 || to < 0 || from >= list.length || to >= list.length) return
    const [item] = list.splice(from, 1)
    list.splice(to, 0, item)
    form.setValue('attachments', list, { shouldDirty: true })
  }, [form])

  /** The local file behind an attachment of this session (covers are drawn from it). */
  const localFile = useCallback((id: string): File | undefined => {
    const file = jobs.current.get(id)?.file
    return file && !Array.isArray(file) ? file as File : undefined
  }, [])

  const preview = useCallback((id: string) => previews.current.get(id), [])

  /** After publishing: the imports are done with. */
  const release = useCallback(() => {
    jobs.current.forEach(job => releaseAttachmentImport(job.file))
    jobs.current.clear()
  }, [])

  return { add, addFiles, addZone, remove, retry, cancel, move, localFile, preview, release }
}

export type Attachments = ReturnType<typeof useAttachments>
