import { useEffect, useState, type DragEvent } from 'react'
import { FolderCheck, FolderDown } from 'lucide-react'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useSaveToZone } from '../../../components/saveToZone'
import type { ndn } from 'buckyos'
import { readZoneContent } from 'buckyos/content'
import { contentRefsRepresentations } from 'buckyos/transfer'
import { writeTransferEvent } from '../../../transfer'
import { useI18n } from '../../../i18n/provider'
import { homeStationTransport } from '../api/transport'
import type { ResolvedMedia } from '../datamodel/types'
import { fileSourceRef, homeStationSaveSource } from '../media'
import { readMockAttachment } from '../mock/attachments'
import { AttachmentGallery } from './AttachmentGallery'
import { AttachmentThumbnail } from './AttachmentThumbnail'
import { useMediaViewer } from './mediaViewer'

export function ObjectAttachment({ objId, name, file, expanded, onToggleFolder }: {
  objId: string
  name: string
  file?: ndn.FileObjectJson
  expanded: boolean
  onToggleFolder: () => void
}) {
  const viewer = useMediaViewer()
  const canDrag = !window.matchMedia('(pointer: coarse)').matches
  const directory = objId.startsWith('cydir:')
  // The posted file or folder as a Zone reference (`obj://<objId>`, 剪贴板规范 §2.2): the target reads it with its own session.
  const ref = canDrag ? readZoneContent({ origin: 'zone', kind: directory ? 'folder' : 'file', source: { kind: 'object-id', objectId: objId }, hints: { name } }) : undefined
  const dragOut = (event: DragEvent) => {
    if (!ref) return
    event.stopPropagation()
    writeTransferEvent(event.dataTransfer, contentRefsRepresentations([ref]))
    event.dataTransfer.effectAllowed = 'copy'
  }
  const open = async (trigger: HTMLButtonElement) => {
    if (directory) {
      onToggleFolder()
      return
    }
    await viewer.open({ title: name, source: fileSourceRef(objId, file, name), height: 'min(70dvh, 800px)', testId: 'hs-attachment-preview' })
    if (trigger.isConnected) trigger.focus({ preventScroll: true })
  }
  return <div className="hs-file-tile relative min-w-0" data-testid="hs-object-attachment" data-name={name} draggable={ref ? true : undefined} onDragStart={ref ? dragOut : undefined}>
    <button type="button" className="hs-file-select" onClick={event => void open(event.currentTarget)} title={name} aria-label={name}
      aria-haspopup={directory ? undefined : 'dialog'} aria-expanded={directory ? expanded : undefined}>
      <span className="hs-file-cover"><AttachmentThumbnail objId={objId} name={name} file={file} /></span>
      <AttachmentName name={name} />
    </button>
    <SaveAttachmentButton objId={objId} name={name} />
  </div>
}

/** "Save to My Files…" of a posted file or folder (TODO #798 T6): into the reader's own files, where they pick. */
function SaveAttachmentButton({ objId, name }: { objId: string; name: string }) {
  const { t } = useI18n()
  const save = useSaveToZone(t('delivery.nameTaken', 'That name is taken here. Choose another name.'))
  const [state, setState] = useState<{ phase: 'idle' | 'saving' | 'failed' } | { phase: 'saved'; path: string }>({ phase: 'idle' })
  const source = homeStationSaveSource(objId, name)
  if (!source) return null
  const run = () => {
    if (state.phase === 'saving') return
    setState({ phase: 'saving' })
    save(source).then(result => setState(result.status === 'saved' ? { phase: 'saved', path: result.path } : { phase: 'idle' }), () => setState({ phase: 'failed' }))
  }
  const label = state.phase === 'saved' ? t('delivery.saved', 'Saved to {{path}}', { path: state.path })
    : state.phase === 'failed' ? t('delivery.saveFailedNamed', 'Could not save {{name}} to My Files. Try again.', { name })
      : state.phase === 'saving' ? t('delivery.saving', 'Saving to My Files…')
        : t('delivery.saveNamed', 'Save {{name}} to My Files…', { name })
  return <button type="button" className="hs-file-save" onClick={run} aria-label={label} title={label} aria-busy={state.phase === 'saving'} data-testid="hs-attachment-save" data-state={state.phase}>
    {state.phase === 'saving' ? <LoadingOrb size={13} decorative /> : state.phase === 'saved' ? <FolderCheck size={13} /> : <FolderDown size={13} />}
  </button>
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
      const transport = homeStationTransport()
      const response = transport ? await fetch(transport.objectUrl(objId), { signal: controller.signal }) : await readMockAttachment(objId)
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

export function AttachmentFolder({ objId, name }: { objId: string; name: string }) {
  return <div className="hs-file-details">
    <span className="[overflow-wrap:anywhere]" dir="auto">{name}</span>
    <FolderContents objId={objId} />
  </div>
}
