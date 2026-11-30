/**
 * Landing view of the Preview App when launched without content (§13.2):
 * open a CYFS path / Object ID, drop files of this device or Zone files (from
 * Files, a conversation or another App), reopen the last session, or — in the
 * mock runtime — browse the generated sample gallery.
 */

import { FolderOpen, History, ScanEye, Settings2, Upload } from 'lucide-react'
import '../../components/preview/files.css'
import { useEffect, useState, type DragEvent } from 'react'
import type { SelectedContent } from 'buckyos/content'
import { CONTENT_REFS_FORMAT, mayCarryContentRefs, transferTypes } from 'buckyos/transfer'
import type { ContentRef, PreviewSessionContext, PreviewSessionItemInput } from '../../components/preview/types'
import { useI18n } from '../../i18n/provider'
import { isMockRuntime } from '../../runtime'
import { useSelectContent } from '../../sysdlg'
import { isEditableTarget, readTransferEvent } from '../../transfer'
import { usePreviewSettings } from './settings'
import type { PreviewOpenRequest } from './types'
import { previewWindowManager } from './windowManager'

const ORIGIN = { app: 'preview' }

function parseReference(input: string): ContentRef {
  const value = input.trim()
  if (value.startsWith('obj://bucket/')) return { kind: 'bucket-object', url: value }
  // Object ids carry no path separators; anything else is a path.
  if (!value.includes('/') && /^[A-Za-z0-9:_-]{16,}$/.test(value)) return { kind: 'object-id', objectId: value }
  return { kind: 'cyfs-path', path: value }
}

function itemsToRequest(items: Array<{ source: ContentRef; title: string }>): PreviewOpenRequest | null {
  if (!items.length) return null
  if (items.length === 1) return { source: items[0].source, origin: ORIGIN }
  const session: PreviewSessionContext = { kind: 'list', items, currentIndex: 0, navigation: 'wrap' }
  return { source: items[0].source, session, origin: ORIGIN }
}

const filesToRequest = (files: File[]) => itemsToRequest(files.map((file) => ({ source: { kind: 'blob', value: { blob: file, name: file.name } }, title: file.name })))

/** Zone items are opened by reference (the Preview reads them with the user's session); files of this device as blobs. */
function selectedToRequest(items: SelectedContent[]): PreviewOpenRequest | null {
  return itemsToRequest(items.flatMap((item): Array<{ source: ContentRef; title: string }> => {
    if (item.origin === 'zone') {
      if (item.kind === 'folder') return []
      if (item.source.kind === 'object-id') {
        const { objectId, innerPath } = item.source
        return [{ source: { kind: 'object-id', objectId, ...(innerPath ? { innerPath } : {}) }, title: item.hints.name ?? (innerPath ?? objectId).split('/').pop() ?? objectId }]
      }
      return [{ source: { kind: 'cyfs-path', path: item.source.path }, title: item.hints.name ?? item.source.path.slice(item.source.path.lastIndexOf('/') + 1) }]
    }
    if (item.kind === 'file') return [{ source: { kind: 'blob', value: { blob: item.file, name: item.file.name } }, title: item.file.name }]
    return []
  }))
}

export function PreviewLanding({ onOpen, onOpenSettings }: { onOpen: (request: PreviewOpenRequest) => void; onOpenSettings: () => void }) {
  const { t } = useI18n()
  const settings = usePreviewSettings()
  const [value, setValue] = useState('')
  const [dragOver, setDragOver] = useState(false)
  const [notice, setNotice] = useState<string | null>(null)
  const [lastSession] = useState(() => (settings.restoreLastSession ? previewWindowManager.lastSession() : null))
  const selectContent = useSelectContent()
  // The sample gallery only exists in the mock runtime; load it lazily so the
  // mock provider stays out of the production chunk.
  const [samples, setSamples] = useState<{ container: ContentRef; items: PreviewSessionItemInput[] } | null>(null)
  useEffect(() => {
    if (!isMockRuntime()) return
    let cancelled = false
    void import('../../components/preview/mockProvider').then((mod) => {
      if (!cancelled) setSamples({ container: mod.MOCK_SAMPLES_CONTAINER, items: mod.mockSampleItems() })
    })
    return () => {
      cancelled = true
    }
  }, [])

  const submit = () => {
    if (!value.trim()) return
    onOpen({ source: parseReference(value), origin: ORIGIN })
  }
  const chooseFiles = async () => {
    const result = await selectContent({ mode: 'open', multiple: true, allowLocal: true }, { id: 'preview' })
    const request = result.action === 'selected' ? selectedToRequest(result.items) : null
    if (request) onOpen(request)
  }
  // Zone files dropped here open like opening them from Files (by reference, read with the user's session); the
  // files of this device as blobs. Folders are not content to preview.
  const handleDrop = (event: DragEvent<HTMLDivElement>) => {
    setDragOver(false)
    const reader = readTransferEvent(event.dataTransfer)
    const refs = reader.contentRefs()
    // A text dropped on the address field stays text there.
    if (!refs && !reader.files.length && isEditableTarget(event.target)) return
    event.preventDefault()
    const request = refs ? selectedToRequest(refs.items) : filesToRequest(reader.files)
    if (request) onOpen(request)
    else if (refs) setNotice(t('previewApp.landing.dropFolder', 'Folders cannot be previewed. Open them in Files.'))
  }
  const acceptsDrag = (event: DragEvent) => {
    const types = transferTypes(event.dataTransfer)
    if (types.includes('files') || types.includes(CONTENT_REFS_FORMAT)) return true
    return mayCarryContentRefs(types) && !isEditableTarget(event.target)
  }

  return (
    <div
      className="files-ui flex h-full w-full flex-col items-center overflow-y-auto bg-[color:var(--cp-surface-opaque)] px-4 pb-12 sm:px-6"
      style={{ paddingTop: 'calc(var(--buckyos-inset-top, 0px) + 48px)' }}
      data-testid="preview-landing"
      onDragOver={(event) => {
        if (!acceptsDrag(event)) return
        event.preventDefault()
        event.dataTransfer.dropEffect = 'copy'
        setDragOver(true)
        setNotice(null)
      }}
      onDragLeave={() => setDragOver(false)}
      onDrop={handleDrop}
    >
      <div className="flex w-full max-w-xl flex-col items-center gap-5 text-center">
        <div className="text-[color:var(--cp-muted)]">
          <ScanEye size={32} strokeWidth={1.5} />
        </div>
        <div>
          <h1 className="text-[20px] font-medium text-[color:var(--cp-text)]">{t('apps.preview', 'Preview')}</h1>
          <p className="mt-1 text-[14px] leading-6 text-[color:var(--cp-muted)]">
            {t('previewApp.landing.body', 'Quick look at any file, CYFS path or Object ID. Content first — the toolbar appears when you move.')}
          </p>
        </div>

        <form
          className="flex w-full items-center gap-2"
          onSubmit={(event) => {
            event.preventDefault()
            submit()
          }}
        >
          <input
            value={value}
            onChange={(event) => setValue(event.target.value)}
            placeholder={t('previewApp.landing.placeholder', 'cyfs:///home/… or an Object ID')}
            aria-label={t('previewApp.landing.placeholder', 'cyfs:///home/… or an Object ID')}
            data-testid="preview-landing-input"
            className="files-input !min-h-10 flex-1 !rounded-[10px] font-[family-name:var(--files-mono)] !text-[13px]"
          />
          <button
            type="submit"
            data-testid="preview-landing-open"
            className="files-btn files-btn-primary files-btn-lg"
            disabled={!value.trim()}
          >
            {t('common.open', 'Open')}
          </button>
        </form>

        <div
          className={`flex w-full flex-col items-center gap-3 rounded-[12px] border border-dashed px-6 py-8 text-[13px] text-[color:var(--cp-muted)] transition-colors ${
            dragOver ? 'border-[color:var(--cp-accent)] bg-[color:var(--files-selected)]' : 'border-[color:var(--cp-border)]'
          }`}
          data-testid="preview-landing-dropzone"
        >
          <Upload size={20} strokeWidth={1.5} />
          <span>{t('previewApp.landing.drop', 'Drop files here to preview them (several files become one session)')}</span>
          {notice ? <span role="status" className="text-[color:var(--cp-text)]" data-testid="preview-landing-notice">{notice}</span> : null}
          <button
            type="button"
            onClick={() => void chooseFiles()}
            data-testid="preview-landing-choose"
            className="files-btn"
          >
            <FolderOpen size={16} /> {t('previewApp.landing.chooseFiles', 'Choose files…')}
          </button>
        </div>

        <div className="flex flex-wrap items-center justify-center gap-2">
          {lastSession ? (
            <button
              type="button"
              onClick={() => onOpen(lastSession)}
              className="files-btn files-btn-ghost"
            >
              <History size={16} /> {t('previewApp.landing.restore', 'Reopen last session')}
            </button>
          ) : null}
          <button
            type="button"
            onClick={onOpenSettings}
            className="files-btn files-btn-ghost"
            data-testid="preview-landing-settings"
          >
            <Settings2 size={16} /> {t('previewApp.action.settings', 'Preview settings…')}
          </button>
        </div>

        {samples?.items.length ? (
          <div className="w-full text-left">
            <p className="files-label mb-2">
              {t('previewApp.landing.samples', 'Sample gallery (mock runtime)')}
            </p>
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
              {samples.items.map((item) => (
                <button
                  key={item.title}
                  type="button"
                  data-testid={`preview-sample-${item.title}`}
                  onClick={() =>
                    onOpen({
                      source: item.source,
                      session: { kind: 'container', container: samples.container, current: item.source },
                      origin: ORIGIN,
                    })
                  }
                  className="fb-row h-9 truncate rounded-[8px] border border-[color:var(--files-hairline)] px-3 text-left font-[family-name:var(--files-mono)] text-[12px] text-[color:var(--cp-text)] transition-colors hover:bg-[color:var(--files-hover)]"
                  title={item.title}
                >
                  {item.title}
                </button>
              ))}
            </div>
          </div>
        ) : null}
      </div>
    </div>
  )
}
