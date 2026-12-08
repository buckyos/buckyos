/* Where the handover panel of "Import to AI Workspace…" shows (components/aiwsImport.ts): over the whole page, beside
 * the system's "Open with…" (DesktopRoute, the standalone page). The panel is AI Workspace's and loads when asked. */
import { lazy, Suspense, useSyncExternalStore } from 'react'
import { aiwsImportRequest, closeAiwsImport, subscribeAiwsImport } from './aiwsImport'

const SourceHandover = lazy(() => import('../app/aiworkspace/ui/handover/SourceHandover'))

export function AiwsImportHost() {
  const request = useSyncExternalStore(subscribeAiwsImport, aiwsImportRequest, aiwsImportRequest)
  if (!request) return null
  return (
    <Suspense fallback={null}>
      <SourceHandover key={request.id} request={request} onClose={() => closeAiwsImport(request.id)} />
    </Suspense>
  )
}
