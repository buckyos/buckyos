/* Files another part of the system hands to AI Workspace to import ("Import to AI Workspace…", TODO
 * notepads/aiws-import-quick-entry-todo.md): Zone files as their references, other content as its bytes (read in the
 * host it came from). A handover names where it goes — a workspace and a canvas of it, or a new canvas to make there —
 * once the user chose that in the handover panel (`ui/handover/`); the AI Workspace window then opens that canvas, which
 * takes it through the same steps as the same files pasted or dropped there (CanvasView `importZone` / `handleFiles`,
 * 剪贴板规范 §7 case 1): a PDF, Office document or table asks first (a file Block, or an import), a draw.io file is
 * imported, a Markdown or OPML outline becomes a mind map, a picture or any other file a file Block. A handover without
 * a target (the phone Shell's "Send to another BuckyOS app…" while no canvas is shown) waits for the panel the window
 * shows. Nothing is read or imported once it is dropped. */

import type { ZoneContent } from 'buckyos/content'
import { Emitter } from '../../state/emitter'

export const DRAWIO_ACCEPT = '.drawio,.xml,.png,.svg,application/xml,text/xml,image/png,image/svg+xml'
export const PDF_ACCEPT = '.pdf,application/pdf'

/** Where a handover goes: a canvas of a workspace, or a new canvas made there when the workspace opens. */
export interface HandoverTarget {
  workspaceId: string
  surfaceId?: string | null
  newSurface?: { parentId: string; title: string; layout: 'free' | 'flow' } | null
}

/** What is handed over: Zone files by reference (read when a canvas takes them), and bytes. */
export interface ExternalHandover {
  name: string
  items?: ZoneContent[]
  files?: File[]
  target?: HandoverTarget | null
  /** It is over: whether the files were placed, uploads included. False too when the user decided against it. */
  onEnd?: (placed: boolean) => void
}

export type ExternalImport = ExternalHandover & {
  id: number
  windowId?: string
  /** Why the canvas shown cannot take it now (read-only, presenting, another import asking); without a target, why it
   * came back to the panel. */
  blocked: string | null
}

class ExternalImports {
  private readonly pending = new Map<number, ExternalImport>()
  private readonly importing = new Set<number>()
  private next = 1
  private readonly emitter = new Emitter()
  readonly subscribe = this.emitter.subscribe

  snapshot(windowId?: string) {
    for (const request of this.pending.values()) {
      if (request.windowId === windowId) return this.importing.has(request.id) ? null : request
    }
    return null
  }

  offer(handover: ExternalHandover, windowId?: string): number {
    const id = this.next++
    this.pending.set(id, { ...handover, id, windowId, blocked: null })
    this.emitter.emit()
    return id
  }

  take(id: number, windowId?: string): ExternalHandover | null {
    const request = this.snapshot(windowId)
    if (request?.id !== id) return null
    this.importing.add(id)
    this.emitter.emit()
    return request
  }

  block(id: number, reason: string | null) {
    const request = this.pending.get(id)
    if (!request || request.blocked === reason) return
    this.pending.set(id, { ...request, blocked: reason })
    this.emitter.emit()
  }

  retarget(id: number, target: HandoverTarget | null, reason: string | null = null, windowId?: string) {
    const request = this.pending.get(id)
    if (!request || this.importing.has(id)) return
    this.pending.set(id, { ...request, windowId: windowId ?? request.windowId, target, blocked: target ? null : reason })
    this.emitter.emit()
  }

  /** Out of the list: the user decided against it, or the canvas that took it read it (and tells its end itself). */
  cancel(id: number) {
    const taken = this.importing.delete(id)
    const request = this.pending.get(id)
    if (!request) return
    this.pending.delete(id)
    this.emitter.emit()
    if (!taken) request.onEnd?.(false)
  }

  close(windowId: string) {
    for (const [id, request] of this.pending) if (request.windowId === windowId) this.cancel(id)
  }
}

export const externalImports = new ExternalImports()
