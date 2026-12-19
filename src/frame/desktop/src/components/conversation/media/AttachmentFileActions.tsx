import { Download, FolderCheck, FolderDown, Send } from 'lucide-react'
import { useMemo, useState } from 'react'
import { extensionOf, mediaTypeFromExtension } from 'buckyos/content'
import { LoadingOrb } from '../../LoadingOrb'
import { canSendCopy, offersDownload, prepareSendCopy, sendCopyMaxBytes, sendCopyState, sendPreparedCopy, useSendCopyState } from '../../delivery'
import { useI18n } from '../../../i18n/provider'
import { useSaveToZone } from '../../saveToZone'
import { getObjectAccess } from '../history/objectAccess'
import { attachmentSaveSource, type MessageAttachment } from './source'

type AttachmentAddress = Pick<MessageAttachment, 'objId' | 'context'>

/**
 * Saves the attachment (or what `innerPath` names in a folder attachment) into the viewer's own files, at a place
 * they pick in the Zone. The main way to keep what was received; downloading is the desktop's extra.
 */
export function SaveButton({ attachment, name, kind, innerPath, compact = false, overlay = false }: { attachment: AttachmentAddress; name: string; kind: 'file' | 'dir'; innerPath?: string; compact?: boolean; overlay?: boolean }) {
  const { t } = useI18n()
  const save = useSaveToZone(t('messagehub.media.saveNameTaken'))
  const [state, setState] = useState<{ phase: 'idle' | 'saving' | 'failed' } | { phase: 'saved'; path: string }>({ phase: 'idle' })
  const source = attachmentSaveSource({ objId: attachment.objId, context: attachment.context, innerPath }, name, kind)
  if (!source) return null
  const run = () => {
    if (state.phase === 'saving') return
    setState({ phase: 'saving' })
    save(source).then(result => setState(result.status === 'saved' ? { phase: 'saved', path: result.path } : { phase: 'idle' }), () => setState({ phase: 'failed' }))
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
      {state.phase === 'saving' ? <LoadingOrb size={size} decorative monochrome /> : state.phase === 'saved' ? <FolderCheck size={size} /> : <FolderDown size={size} />}
    </button>
  )
}

/**
 * Downloading to this device (TODO #798 §3 B), next to saving into the Zone. A phone whose share sheet takes the file
 * sends a copy instead (D): to its photos, Lark or WeChat.
 */
export function DownloadButton({ attachment, name, size, innerPath, compact = false }: { attachment: AttachmentAddress; name: string; size?: number; innerPath?: string; compact?: boolean }) {
  const { t } = useI18n()
  const [state, setState] = useState<'idle' | 'loading' | 'failed'>('idle')
  const fileName = name.split('/').pop() || name
  const shown = useMemo(
    () => offersDownload(!!attachment.objId && canSendCopy(fileName, mediaTypeFromExtension(extensionOf(fileName)) || undefined, size)),
    [attachment.objId, fileName, size],
  )
  if (!shown) return <SendCopyButton attachment={attachment} name={fileName} innerPath={innerPath} compact={compact} />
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
      {state === 'loading' ? <LoadingOrb size={compact ? 14 : 18} decorative monochrome /> : <Download size={compact ? 14 : 18} />}
    </button>
  )
}

/** How long after a tap the share sheet may still open by itself: the copy read in that time goes at once. */
const SHARE_WITHIN_TAP_MS = 900

/**
 * "Send a copy…" of an attachment (TODO #798 §3 D, T5): the share sheet of this device with the file. The sheet must
 * open within the tap, so a file not read in time waits, ready, for the next tap.
 */
function SendCopyButton({ attachment, name, innerPath, compact }: { attachment: AttachmentAddress; name: string; innerPath?: string; compact: boolean }) {
  const { t } = useI18n()
  const key = `attachment:${attachment.objId}:${attachment.context ?? ''}:${innerPath ?? ''}`
  const state = useSendCopyState(key)
  const [failed, setFailed] = useState(false)
  const send = () => sendPreparedCopy(key).then(() => setFailed(false), (error: unknown) => {
    // The tap's moment had passed: the copy stays ready for the next one.
    if (!(error instanceof DOMException && error.name === 'NotAllowedError')) setFailed(true)
  })
  const tap = () => {
    if (state === 'ready') { void send(); return }
    if (state === 'preparing') return
    const access = getObjectAccess()
    const objId = attachment.objId
    if (!access || !objId) return
    const at = performance.now()
    setFailed(false)
    void prepareSendCopy(key, { name, mime: mediaTypeFromExtension(extensionOf(name)) || undefined }, async () => {
      const response = await fetch(await access.contentUrl(objId, attachment.context, innerPath))
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      if (Number(response.headers.get('Content-Length') ?? 0) > sendCopyMaxBytes()) throw new Error('too large')
      return response.blob()
    }).then(() => {
      if (sendCopyState(key) === 'ready' && performance.now() - at < SHARE_WITHIN_TAP_MS) void send()
      else if (sendCopyState(key) === 'failed') setFailed(true)
    })
  }
  const label = failed || state === 'failed' ? `${t('messagehub.media.sendCopyFailed', 'Could not send a copy')} · ${t('messagehub.retry')}`
    : state === 'preparing' ? t('delivery.preparingCopy', 'Preparing a copy…')
      : t('messagehub.media.sendCopy', 'Send a copy of {{name}}…', { name })
  return (
    <button
      type="button"
      onClick={tap}
      className={`flex shrink-0 items-center justify-center rounded-lg focus-visible:outline focus-visible:outline-2 focus-visible:outline-[color:var(--cp-accent)] ${compact ? 'h-8 w-8' : 'h-11 w-11'}`}
      style={{ color: failed || state === 'failed' ? 'var(--cp-danger)' : 'inherit', opacity: state === 'ready' || failed ? 1 : 0.8 }}
      aria-label={label}
      title={label}
      aria-busy={state === 'preparing'}
      data-testid="attachment-send-copy"
      data-state={failed ? 'failed' : state}
    >
      {state === 'preparing' ? <LoadingOrb size={compact ? 14 : 18} decorative monochrome /> : <Send size={compact ? 14 : 18} />}
    </button>
  )
}
