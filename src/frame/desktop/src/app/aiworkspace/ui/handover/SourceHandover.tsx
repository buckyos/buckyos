/* The handover panel where "Import to AI Workspace…" was chosen (components/aiwsImport.ts, TODO aiws-import-quick-entry
 * §3.1–§3.2): over Preview, Files or a chat, so the user stays where they were while choosing. Once a canvas is chosen,
 * what is not a Zone reference is read here (another's object, an archive member: Q7), a new workspace is created,
 * and the files go
 * - in the Desktop: to the chosen Workspace's window, in memory;
 * - from a Preview opened alone in a tab: to the workspace's own page, opened (or reused by name) with the references
 *   in its address (pageImport.ts).
 * A failure stays in the panel; cancelling reads nothing and hands nothing over. */

import { useEffect, useState } from 'react'
import type { ZoneContent } from 'buckyos/content'
import { AIWS_IMPORT_MAX_BYTES, AiwsImportNotFile, AiwsImportTooLarge, type AiwsImportRequest } from '../../../../components/aiwsImport'
import { desktopUIStore } from '../../../../models/DesktopUIDataModel'
import { AiwsClient, unwrap } from '../../api/client'
import { resolveTransport } from '../../api/transport'
import { loadAiwsLocale } from '../../i18n'
import { reserveWorkspaceTab, workspaceLaunchUrl } from '../../launch'
import { workspacePageUrl } from '../../links'
import { useAiwsText } from '../../useAiwsText'
import { externalImports, type HandoverTarget } from '../import/externalImport'
import { usePhone } from '../shell/shellContext'
import { HandoverPanel, type HandoverChoice } from './HandoverPanel'
import { withPageImport, workspaceWindowName } from './pageImport'

/** A failure whose text is already what the panel says. */
class HandoverMessage extends Error {
  constructor(message: string) {
    super(message)
    this.name = 'HandoverMessage'
  }
}

function formatLimit(bytes: number): string {
  return `${Math.round(bytes / (1024 * 1024))} MB`
}

export default function SourceHandover({ request, onClose }: { request: AiwsImportRequest; onClose: () => void }) {
  const { t } = useAiwsText()
  const phone = usePhone()
  const [availability] = useState(resolveTransport)
  const [client] = useState(() => (availability.ok ? new AiwsClient(availability.transport) : null))
  const [textReady, setTextReady] = useState(false)
  useEffect(() => { void loadAiwsLocale().finally(() => setTextReady(true)) }, [])
  const names = request.items.map((item) => item.name)

  const choose = async (choice: HandoverChoice, progress: (text: string) => void) => {
    if (!client) return
    // a tab is opened inside the click, before anything is awaited (popup blockers); it is told where to go at the end
    const opened = request.way === 'page' ? openNamedTab(choice) : null
    const tab = opened?.tab ?? null
    try {
      // 1. the bytes of what is not a Zone reference, read here
      const items: ZoneContent[] = []
      const files: File[] = []
      for (const item of request.items) {
        if (item.zone) { items.push(item.zone); continue }
        const tooLarge = () => new HandoverMessage(t('aiworkspace.handover.tooLarge', { name: item.name, limit: formatLimit(AIWS_IMPORT_MAX_BYTES) }))
        if (item.size !== undefined && item.size > AIWS_IMPORT_MAX_BYTES) throw tooLarge()
        if (!item.read) continue
        progress(t('aiworkspace.handover.reading', { name: item.name }))
        let blob: Blob
        try {
          blob = await item.read(new AbortController().signal)
        } catch (error) {
          if (error instanceof AiwsImportTooLarge) throw tooLarge()
          if (error instanceof AiwsImportNotFile) throw new HandoverMessage(t('aiworkspace.handover.notFile', { name: item.name }))
          throw new HandoverMessage(t('aiworkspace.handover.readFailed', { name: item.name, reason: error instanceof Error ? error.message : String(error) }))
        }
        if (blob.size > AIWS_IMPORT_MAX_BYTES) throw tooLarge()
        files.push(new File([blob], item.name, { type: item.mime || blob.type || 'application/octet-stream' }))
      }
      // 2. the workspace (a new one now: its canvas is made when it opens)
      let workspaceId: string
      if ('create' in choice.workspace) {
        progress(t('aiworkspace.handover.creating'))
        workspaceId = unwrap(await client.wsCreate(choice.workspace.create)).workspace_id
      } else workspaceId = choice.workspace.id
      const target: HandoverTarget = 'id' in choice.surface
        ? { workspaceId, surfaceId: choice.surface.id }
        : { workspaceId, surfaceId: null, newSurface: { ...choice.surface.create, layout: phone ? 'flow' : 'free' } }
      progress(t('aiworkspace.handover.opening'))
      // 3. handed over
      if (request.way === 'window') {
        const windowId = await desktopUIStore.openWorkspace(workspaceId)
        if (!windowId) throw new HandoverMessage(t('aiworkspace.core.app.openLinkGone'))
        externalImports.offer({ name: names[0] ?? '', items, files, target }, windowId)
      } else {
        const info = unwrap(await client.wsGetInfo({ workspace_id: workspaceId }))
        const page = workspacePageUrl(info.public_base, info.title, 'id' in choice.surface ? { id: choice.surface.id, title: choice.surface.title } : null)
        if (!page) throw new HandoverMessage(t('aiworkspace.handover.noPage'))
        const destination = await workspaceLaunchUrl(withPageImport(page, { items, newSurface: target.newSurface }))
        if (tab) tab.location.replace(destination)
        else window.open(destination, workspaceWindowName(workspaceId))
      }
      onClose()
    } catch (error) {
      // a tab opened for this import goes again; the workspace's tab that was already there stays as it was
      if (opened?.fresh) tab?.close()
      throw error
    }
  }

  /** The tab of the chosen workspace: the one opened for it before from this page, by name, else a new one (a new
   * workspace has no name yet). Kept able to be told where to go (no `noopener`): both pages are the Zone's own. */
  function openNamedTab(choice: HandoverChoice): { tab: Window; fresh: boolean } | null {
    const name = 'id' in choice.workspace ? workspaceWindowName(choice.workspace.id) : '_blank'
    let tab: Window | null = null
    try { tab = reserveWorkspaceTab(name) } catch { return null }
    if (!tab) return null
    // a new tab is still this page's blank one; a workspace's page that was there is another origin's
    let fresh = false
    try { fresh = tab.location.href === 'about:blank' } catch { fresh = false }
    return { tab, fresh }
  }

  if (!textReady) return null
  const last = request.way === 'window' ? desktopUIStore.getWindowLayerModel().windows
    .filter(win => win.app.workspace && !win.app.workspace.zoneHost && !win.app.workspaceRevoked)
    .sort((a, b) => b.lastActive - a.lastActive)[0] : undefined
  return (
    <HandoverPanel
      client={client}
      unavailable={availability.ok ? null : availability.reason}
      names={names}
      currentWorkspaceId={last?.app.workspace?.workspaceId ?? null}
      overlay="fixed"
      phone={phone}
      onChoose={choose}
      onCancel={onClose}
    />
  )
}
