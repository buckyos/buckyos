import { mockAttachmentUrl, readMockAttachment } from '../mock/attachments'
import { Download, FolderCheck, FolderDown, Loader2 } from 'lucide-react'
import { useEffect, useState, type DragEvent } from 'react'
import type { ndn } from 'buckyos'
import { readZoneContent } from 'buckyos/content'
import { contentRefsRepresentations } from 'buckyos/transfer'
import { writeTransferEvent } from '../../../transfer'
import { useSaveToZone } from '../../../components/saveToZone'
import { isMockRuntime } from '../../../runtime'
import { useI18n } from '../../../i18n/provider'
import { homeStationTransport } from '../api/transport'
import type { ResolvedMedia } from '../datamodel/types'
import { AttachmentGallery } from './AttachmentGallery'
import { AttachmentThumbnail } from './AttachmentThumbnail'

const read = (id: string, content = false, signal?: AbortSignal) => {
  const transport = homeStationTransport()
  return transport ? fetch(content ? transport.contentUrl(id) : transport.objectUrl(id), { signal }) : readMockAttachment(id)
}

/** The bytes of a posted file, or of every file of a posted folder by its path below it (the mock runtime's save). */
async function postedFiles(objId: string): Promise<Array<{ path: string; blob: Blob }>> {
  const files: Array<{ path: string; blob: Blob }> = []
  const walk = async (id: string, path: string) => {
    const response = await read(id, !id.startsWith('cydir:'))
    if (!response.ok) throw new Error(`HTTP ${response.status}`)
    if (!id.startsWith('cydir:')) { files.push({ path, blob: await response.blob() }); return }
    const object = await response.json() as { body: Record<string, string> }
    for (const [name, child] of Object.entries(object.body)) await walk(child, path ? `${path}/${name}` : name)
  }
  await walk(objId, '')
  return files
}

/** Saves a posted file or folder into the viewer's own files, at a place they pick in the Zone. */
function SaveButton({ objId, name }: { objId: string; name: string }) {
  const { t } = useI18n()
  const save = useSaveToZone(t('homestation.attachment.saveNameTaken'))
  const [state, setState] = useState<{ phase: 'idle' | 'saving' | 'failed' } | { phase: 'saved'; path: string }>({ phase: 'idle' })
  const run = () => {
    if (state.phase === 'saving') return
    setState({ phase: 'saving' })
    save({
      name,
      kind: objId.startsWith('cydir:') ? 'dir' : 'file',
      grant: async () => {
        const transport = homeStationTransport()
        if (!transport) {
          if (isMockRuntime()) return objId
          throw new Error('unavailable')
        }
        return (await transport.prepareSave(objId)).objId
      },
      mockFiles: () => postedFiles(objId),
    }).then(result => setState(result.status === 'saved' ? { phase: 'saved', path: result.path } : { phase: 'idle' }), () => setState({ phase: 'failed' }))
  }
  const label = state.phase === 'saved' ? t('homestation.attachment.saved', undefined, { path: state.path })
    : state.phase === 'failed' ? t('homestation.attachment.saveFailed')
      : t('homestation.attachment.save', undefined, { name })
  return (
    <button type="button" onClick={run} className="hs-file-save" aria-label={label} title={label}
      aria-busy={state.phase === 'saving'} data-testid="hs-attachment-save" data-state={state.phase}>
      {state.phase === 'saving' ? <Loader2 size={14} className="animate-spin" /> : state.phase === 'saved' ? <FolderCheck size={14} /> : <FolderDown size={14} />}
      <span>{state.phase === 'failed' ? t('common.retry') : t('homestation.attachment.saveAs')}</span>
    </button>
  )
}

export function ObjectAttachment({ objId, name, file, expanded, onToggle }: {
  objId: string
  name: string
  file?: ndn.FileObjectJson
  expanded: boolean
  onToggle: () => void
}) {
  // Downloading to this device is a desktop's extra next to saving into the Zone; so is dragging it out.
  const [canDownload] = useState(() => !window.matchMedia?.('(pointer: coarse)').matches)
  const directory = objId.startsWith('cydir:')
  // The posted file or folder as a Zone reference (`obj://<objId>`, 剪贴板规范 §2.2): the target reads it with its own session.
  const ref = canDownload ? readZoneContent({ origin: 'zone', kind: directory ? 'folder' : 'file', source: { kind: 'object-id', objectId: objId }, hints: { name } }) : undefined
  const dragOut = (event: DragEvent) => {
    if (!ref) return
    event.stopPropagation()
    writeTransferEvent(event.dataTransfer, contentRefsRepresentations([ref]))
    event.dataTransfer.effectAllowed = 'copy'
  }
  return <div className="hs-file-tile" data-testid="hs-object-attachment" data-name={name} draggable={ref ? true : undefined} onDragStart={ref ? dragOut : undefined}>
    <button type="button" className="hs-file-select" onClick={onToggle} aria-label={name} title={name} aria-expanded={expanded}>
      <span className="hs-file-cover"><AttachmentThumbnail objId={objId} name={name} file={file} /></span>
      <AttachmentName name={name} />
    </button>
    <SaveButton objId={objId} name={name} />
  </div>
}

function AttachmentName({ name }: { name: string }) {
  const dot = name.lastIndexOf('.')
  if (dot <= 0) return <span className="hs-file-name line-clamp-2 [overflow-wrap:anywhere]" dir="auto">{name}</span>
  const stem = name.slice(0, dot)
  const split = stem.match(/^(.+[-_. ])(.+)$/u)
  return <span className="hs-file-name" dir="auto">
    <span className="hs-file-stem">{split?.[1] ?? stem}</span><wbr />
    <span className="hs-file-ending"><span className="hs-file-stem">{split?.[2]}</span><span className="truncate">{name.slice(dot)}</span></span>
  </span>
}

function FolderContents({ objId }: { objId: string }) {
  const { t } = useI18n()
  const [items, setItems] = useState<ResolvedMedia[]>()
  const [error, setError] = useState('')
  useEffect(() => {
    const controller = new AbortController()
    async function load() {
      const response = await read(objId, false, controller.signal)
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      const { body } = await response.json() as { body: Record<string, string> }
      if (!controller.signal.aborted) setItems(Object.entries(body).map(([alt, object]) => ({ alt, object })))
    }
    void load().catch((reason: unknown) => {
      if (!controller.signal.aborted) setError(reason instanceof Error ? reason.message : String(reason))
    })
    return () => controller.abort()
  }, [objId])
  if (error) return <p className="hs-meta" role="alert">{error}</p>
  if (!items) return <p className="hs-meta" role="status">{t('homestation.state.loading')}</p>
  if (!items.length) return <p className="hs-meta">{t('sysdlg.select.empty')}</p>
  return <AttachmentGallery items={items} />
}

export function AttachmentDetails({ objId, name }: { objId: string; name: string }) {
  const { t } = useI18n()
  const directory = objId.startsWith('cydir:')
  const transport = homeStationTransport()
  const canDownload = !directory && !window.matchMedia('(pointer: coarse)').matches
  return <div className="hs-file-details">
    <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
      <span className="min-w-0 [overflow-wrap:anywhere]" dir="auto">{name}</span>
      {canDownload && <a className="hs-link inline-flex items-center gap-1" href={transport ? transport.contentUrl(objId) : mockAttachmentUrl(objId)}
        download={name} aria-label={t('homestation.attachment.download', undefined, { name })}>
        <Download size={14} />{t('filebrowser.menu.download')}
      </a>}
    </div>
    {directory && <FolderContents key={objId} objId={objId} />}
  </div>
}
