import { Download, FolderCheck, FolderDown, Loader2 } from 'lucide-react'
import { useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import { useSaveToZone } from '../../saveToZone'
import { getObjectAccess, isLocalObjectId } from '../history/objectAccess'
import type { MessageAttachment } from './source'

type AttachmentAddress = Pick<MessageAttachment, 'objId' | 'context'>

/** The bytes of an attachment, or of every file of a folder attachment by its path below it (the mock runtime's save). */
async function attachmentFiles(objId: string, context: string | undefined, innerPath: string | undefined, kind: 'file' | 'dir'): Promise<Array<{ path: string; blob: Blob }>> {
  const access = getObjectAccess()
  if (!access) throw new Error('unavailable')
  const read = async (path: string | undefined) => (await fetch(await access.contentUrl(objId, context, path))).blob()
  if (kind === 'file') return [{ path: '', blob: await read(innerPath) }]
  const files: Array<{ path: string; blob: Blob }> = []
  const walk = async (path: string | undefined, below: string) => {
    for (const { name, isDirectory } of (await access.describe(objId, context, path)).entries ?? []) {
      const child = path ? `${path}/${name}` : name
      const relative = below ? `${below}/${name}` : name
      if (isDirectory) await walk(child, relative)
      else files.push({ path: relative, blob: await read(child) })
    }
  }
  await walk(innerPath, '')
  return files
}

/**
 * Saves the attachment (or what `innerPath` names in a folder attachment) into the viewer's own files, at a place
 * they pick in the Zone. The main way to keep what was received; downloading is the desktop's extra.
 */
export function SaveButton({ attachment, name, kind, innerPath, compact = false, overlay = false }: { attachment: AttachmentAddress; name: string; kind: 'file' | 'dir'; innerPath?: string; compact?: boolean; overlay?: boolean }) {
  const { t } = useI18n()
  const save = useSaveToZone(t('messagehub.media.saveNameTaken'))
  const [state, setState] = useState<{ phase: 'idle' | 'saving' | 'failed' } | { phase: 'saved'; path: string }>({ phase: 'idle' })
  const access = getObjectAccess()
  const objId = attachment.objId
  const context = attachment.context
  if (!access?.prepareSave || !objId || !context || isLocalObjectId(objId)) return null
  const prepare = access.prepareSave
  const run = () => {
    if (state.phase === 'saving') return
    setState({ phase: 'saving' })
    save({
      name: name.split('/').pop() || name,
      kind,
      grant: () => prepare(objId, context, innerPath).then(prepared => prepared.objId),
      mockFiles: () => attachmentFiles(objId, context, innerPath, kind),
    }).then(result => setState(result.status === 'saved' ? { phase: 'saved', path: result.path } : { phase: 'idle' }), () => setState({ phase: 'failed' }))
  }
  const label = state.phase === 'saved' ? t('messagehub.media.saved', undefined, { path: state.path })
    : state.phase === 'failed' ? `${t('messagehub.media.saveFailed')} · ${t('messagehub.retry')}`
      : t('messagehub.media.save', undefined, { name })
  const size = compact || overlay ? 14 : 18
  const placement = overlay
    ? `h-8 w-8 rounded-full text-white ${state.phase === 'idle' ? 'opacity-0 group-hover/collect:opacity-100 focus-visible:opacity-100' : ''}`
    : `rounded-lg ${compact ? 'h-8 w-8' : 'h-11 w-11'}`
  return (
    <button
      type="button"
      onClick={run}
      className={`flex shrink-0 items-center justify-center focus-visible:outline focus-visible:outline-2 focus-visible:outline-[color:var(--cp-accent)] ${placement}`}
      style={overlay ? { background: 'rgba(0,0,0,0.55)', color: state.phase === 'failed' ? 'var(--cp-danger)' : undefined } : { color: state.phase === 'failed' ? 'var(--cp-danger)' : 'inherit', opacity: state.phase === 'idle' ? 0.8 : 1 }}
      aria-label={label}
      title={label}
      aria-busy={state.phase === 'saving'}
      data-testid="attachment-save"
      data-state={state.phase}
    >
      {state.phase === 'saving' ? <Loader2 size={size} className="animate-spin" /> : state.phase === 'saved' ? <FolderCheck size={size} /> : <FolderDown size={size} />}
    </button>
  )
}

/** Downloading to this device: a desktop's extra next to saving into the Zone, not offered on phones. */
const canDownload = () => !window.matchMedia?.('(pointer: coarse)').matches

export function DownloadButton({ attachment, name, innerPath, compact = false }: { attachment: AttachmentAddress; name: string; innerPath?: string; compact?: boolean }) {
  const { t } = useI18n()
  const [state, setState] = useState<'idle' | 'loading' | 'failed'>('idle')
  const [shown] = useState(canDownload)
  if (!shown) return null
  const download = () => {
    const access = getObjectAccess()
    if (!access || !attachment.objId || state === 'loading') return
    setState('loading')
    access.contentUrl(attachment.objId, attachment.context, innerPath).then(url => {
      const anchor = document.createElement('a')
      anchor.href = url
      anchor.download = name.split('/').pop() || name
      anchor.rel = 'noopener'
      anchor.click()
      setState('idle')
    }, () => setState('failed'))
  }
  const label = state === 'failed' ? `${t('messagehub.media.downloadFailed')} · ${t('messagehub.retry')}` : t('messagehub.media.download', undefined, { name })
  return (
    <button
      type="button"
      onClick={download}
      className={`flex shrink-0 items-center justify-center rounded-lg focus-visible:outline focus-visible:outline-2 focus-visible:outline-[color:var(--cp-accent)] ${compact ? 'h-8 w-8' : 'h-11 w-11'}`}
      style={{ color: state === 'failed' ? 'var(--cp-danger)' : 'inherit', opacity: state === 'failed' ? 1 : 0.8 }}
      aria-label={label}
      title={label}
      aria-busy={state === 'loading'}
      data-testid="attachment-download"
      data-state={state}
    >
      {state === 'loading' ? <Loader2 size={compact ? 14 : 18} className="animate-spin" /> : <Download size={compact ? 14 : 18} />}
    </button>
  )
}
