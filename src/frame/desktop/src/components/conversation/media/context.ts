import { createContext, useCallback, useContext } from 'react'
import type { PreviewSessionContext } from '../../preview/types'
import { openPreview } from '../backend'
import type { ConversationMessageReader } from '../history/types'
import { installMessageHubPreviewSources, type AttachmentKind, type MessageAttachment } from './source'
import { isPikgFile, useOpenPikgInstaller } from '../../../sysdlg/app_installer/open'

export interface MediaOpenRequest {
  attachment: MessageAttachment
  kind: AttachmentKind | null
  session?: PreviewSessionContext
  reader?: ConversationMessageReader
  hostContext?: string
}

export interface MessageMediaHostValue {
  open(request: MediaOpenRequest): void
  openSettings(): void
}

export interface ConversationMediaScopeValue {
  reader: ConversationMessageReader
  hostContext?: string
}

export const MessageMediaHostContext = createContext<MessageMediaHostValue | null>(null)
export const ConversationMediaScopeContext = createContext<ConversationMediaScopeValue | null>(null)

export function useMessageMediaHost(): MessageMediaHostValue | null {
  return useContext(MessageMediaHostContext)
}

export function useOpenAttachment(): (attachment: MessageAttachment, kind: AttachmentKind | null, session?: PreviewSessionContext) => void {
  const host = useContext(MessageMediaHostContext)
  const scope = useContext(ConversationMediaScopeContext)
  const openPikg = useOpenPikgInstaller()
  return useCallback((attachment, kind, session) => {
    // A received `.pikg` goes to the system installer (TODO §3.6), read from the named store where it already is.
    if (isPikgFile(attachment.label) && (attachment.objId || attachment.source.kind === 'cyfs-path')) {
      const launch = attachment.source.kind === 'cyfs-path' && 'path' in attachment.source
        ? { zonePath: String(attachment.source.path).replace(/^cyfs:\/\//, '') }
        : { object: { objId: attachment.objId!, name: attachment.label, ...(attachment.context ? { context: attachment.context } : {}) } }
      void openPikg({ ...launch, source: { kind: 'message' } }).catch(() => openPreview({ source: attachment.source, session, origin: { app: 'messagehub', hostContext: scope?.hostContext } }))
      return
    }
    installMessageHubPreviewSources()
    if (host) {
      host.open({ attachment, kind, session, reader: scope?.reader, hostContext: scope?.hostContext })
      return
    }
    openPreview({ source: attachment.source, session, origin: { app: 'messagehub', hostContext: scope?.hostContext } })
  }, [host, scope, openPikg])
}
