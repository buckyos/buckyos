import { SquareArrowOutUpRight } from 'lucide-react'
import { useCallback, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { ContentPreview, type PreviewHostAction } from '../../ContentPreview'
import { PhonePreview } from '../../PhonePreview'
import type { ContentRef, PreviewSessionContext } from '../../preview/types'
import { useI18n } from '../../../i18n/provider'
import { useFormFactor } from '../../../models/DesktopUIDataModel'
import { useWindowScope } from '../../../desktop/windows/MobileNavContext'
import { openPreview } from '../backend'
import { MessageMediaHostContext, type MediaOpenRequest, type MessageMediaHostValue } from './context'
import { MediaSettingsDialog } from './MediaSettingsDialog'
import { mediaSettingsStore } from './settings'
import { conversationMediaSession, installMessageHubPreviewSources } from './source'

interface ViewerState {
  key: number
  source: ContentRef
  session?: PreviewSessionContext
  title: string
  hostContext?: string
}

let viewerCounter = 0

/**
 * Where a conversation's attachments open. On a phone always in the Preview App, a window (or, on a page that shows one
 * App alone, a page) of its own; elsewhere in a pop-up over the conversation or in a Preview window, as the user chose.
 * The pop-up also stands in where there is no window to open one from (a guest's page) or no Preview App.
 */
export function MessageMediaHost({ windowId: hostWindowId, children }: { windowId?: string; children: ReactNode }) {
  const phone = useFormFactor() === 'mobile'
  const scope = useWindowScope()
  const windowId = hostWindowId ?? (phone && scope ? scope : undefined)
  const [viewer, setViewer] = useState<ViewerState | null>(null)
  const [settingsOpen, setSettingsOpen] = useState(false)
  const returnFocus = useRef<HTMLElement | null>(null)

  const openInWindow = useCallback((source: ContentRef, session: PreviewSessionContext | undefined, hostContext: string | undefined) => {
    if (!windowId) return null
    installMessageHubPreviewSources()
    return openPreview({ source, session, origin: { app: 'messagehub', windowId, hostContext } })
  }, [windowId])

  const value = useMemo<MessageMediaHostValue>(() => ({
    open({ attachment, kind, reader, session: requestedSession, hostContext }: MediaOpenRequest) {
      const session = requestedSession ?? (reader && (kind === 'image' || kind === 'video') ? conversationMediaSession(reader, attachment) : undefined)
      if ((phone || mediaSettingsStore.getSnapshot().previewTarget === 'window') && openInWindow(attachment.source, session, hostContext)) return
      returnFocus.current = document.activeElement instanceof HTMLElement ? document.activeElement : null
      viewerCounter += 1
      setViewer({ key: viewerCounter, source: attachment.source, session, title: attachment.label, hostContext })
    },
    openSettings() {
      setSettingsOpen(true)
    },
  }), [openInWindow, phone])

  const close = useCallback(() => setViewer(null), [])

  useLayoutEffect(() => {
    if (viewer) return
    const target = returnFocus.current
    returnFocus.current = null
    if (target?.isConnected) target.focus({ preventScroll: true })
  }, [viewer])

  return (
    <MessageMediaHostContext.Provider value={value}>
      {children}
      {viewer ? (
        <MediaViewerOverlay
          viewer={viewer}
          onClose={close}
          onOpenInWindow={windowId ? (source, session) => {
            if (openInWindow(source, session, viewer.hostContext)) close()
          } : undefined}
        />
      ) : null}
      {settingsOpen ? <MediaSettingsDialog choosesTarget={!phone} canUseWindow={!!windowId} onClose={() => setSettingsOpen(false)} /> : null}
    </MessageMediaHostContext.Provider>
  )
}

function MediaViewerOverlay({
  viewer,
  onClose,
  onOpenInWindow,
}: {
  viewer: ViewerState
  onClose: () => void
  onOpenInWindow?: (source: ContentRef, session: PreviewSessionContext | undefined) => void
}) {
  const { t } = useI18n()
  // A phone window has the host's title row over its top: the viewer takes the row over (`PhonePreview`) instead of
  // floating its own toolbar under it.
  const formFactor = useFormFactor()
  const windowScope = useWindowScope()
  const phone = formFactor === 'mobile' && windowScope !== ''
  const hostActions = useMemo<PreviewHostAction[]>(() => onOpenInWindow ? [{
    id: 'messagehub-open-preview-window',
    label: t('messagehub.media.openInWindow', 'Open in Preview window'),
    icon: <SquareArrowOutUpRight size={15} />,
    placement: 'toolbar',
    onInvoke: ({ item }) => {
      const session = viewer.session?.kind === 'provider' ? { ...viewer.session, currentItemId: item.id } : viewer.session
      onOpenInWindow(item.source, session)
    },
  }] : [], [onOpenInWindow, t, viewer.session])

  if (phone) {
    // The ground runs under the status bar and the title row in the window's own colour, as the Preview App's window
    // does: no band of another colour above the content, which starts below the row.
    return (
      <div
        role="dialog"
        aria-modal="true"
        aria-label={viewer.title}
        data-testid="messagehub-media-viewer"
        className="absolute inset-0 z-50"
        style={{ background: 'var(--cp-bg)', paddingTop: 'var(--buckyos-inset-top, 0px)' }}
      >
        <PhonePreview
          key={viewer.key}
          title={viewer.title}
          source={viewer.source}
          session={viewer.session}
          uiMode="auto"
          hostActions={hostActions}
          autoFocus
          onClose={onClose}
          data-testid="messagehub-media-preview"
        />
      </div>
    )
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label={viewer.title}
      data-testid="messagehub-media-viewer"
      className="absolute inset-0 z-50 flex items-center justify-center sm:p-6"
      style={{ background: 'rgba(8, 10, 16, 0.62)' }}
      onClick={onClose}
    >
      <div
        className="relative h-full w-full max-w-[1400px] overflow-hidden sm:rounded-[20px]"
        style={{ boxShadow: 'var(--cp-panel-shadow)' }}
        onClick={event => event.stopPropagation()}
      >
        <ContentPreview
          key={viewer.key}
          source={viewer.source}
          session={viewer.session}
          uiMode="auto"
          hostActions={hostActions}
          autoFocus
          onRequestExit={onClose}
          data-testid="messagehub-media-preview"
        />
      </div>
    </div>
  )
}
