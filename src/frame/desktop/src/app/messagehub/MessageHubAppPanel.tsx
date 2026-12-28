import { MessageHubView } from './MessageHubView'
import { MessageHubLink } from './MessageHubLink'
import { messageHubLaunchSchema, messageHubLinkSchema } from './launch'
import type { AppContentLoaderProps } from '../types'

export function MessageHubAppPanel({ launch, windowId }: AppContentLoaderProps) {
  // On a phone the view keeps its own content clear of the shell's title row (`--buckyos-inset-top`).
  const link = messageHubLinkSchema.safeParse(launch?.payload)
  if (link.success) return <div className="flex h-full flex-col"><MessageHubLink key={launch?.requestId} search={new URLSearchParams(link.data.search)} windowId={windowId} /></div>
  const payload = messageHubLaunchSchema.safeParse(launch?.payload)
  // An invalid launch payload must not fall back to another identity's data:
  // it opens an observer context with an empty owner, which the store denies.
  const contextRequest = payload.success ? payload.data.context : launch ? { ownerDid: '', mode: 'observe' as const } : undefined
  return <div className="h-full"><MessageHubView key={launch?.requestId} initialEntityId={payload.success ? payload.data.entityId : null} initialSessionId={payload.success ? payload.data.sessionId ?? null : null} initialMessageId={payload.success ? payload.data.messageId ?? null : null} initialShareId={payload.success ? payload.data.shareId : undefined} contextRequest={contextRequest} windowId={windowId} /></div>
}
