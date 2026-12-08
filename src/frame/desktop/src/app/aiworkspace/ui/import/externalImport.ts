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
}

export type ExternalImport = ExternalHandover & {
  id: number
  /** Why the canvas shown cannot take it now (read-only, presenting, another import asking); without a target, why it
   * came back to the panel. */
  blocked: string | null
}

class ExternalImports {
  private pending: ExternalImport | null = null
  private next = 1
  private readonly emitter = new Emitter()
  readonly subscribe = this.emitter.subscribe
  snapshot = () => this.pending
  /** Hand content over; it replaces what is still waiting. Returns its id. */
  offer(handover: ExternalHandover): number {
    this.pending = { ...handover, id: this.next++, blocked: null }
    this.emitter.emit()
    return this.pending.id
  }
  /** The canvas it goes to takes it to import (null when there is none, or it was taken). */
  take(id: number): ExternalHandover | null {
    if (this.pending?.id !== id) return null
    const { id: _id, blocked: _blocked, ...handover } = this.pending
    void _id
    void _blocked
    this.pending = null
    this.emitter.emit()
    return handover
  }
  /** The canvas shown says why it cannot take the files now. */
  block(id: number, reason: string | null) {
    if (this.pending?.id !== id || this.pending.blocked === reason) return
    this.pending = { ...this.pending, blocked: reason }
    this.emitter.emit()
  }
  /** Where it goes, chosen in the window's panel (a handover that came without a target), or the canvas made for it;
   * null sends it back to the panel, `reason` saying there why (its canvas is gone, or could not be made). */
  retarget(id: number, target: HandoverTarget | null, reason: string | null = null) {
    if (this.pending?.id !== id) return
    this.pending = { ...this.pending, target, blocked: target ? null : reason }
    this.emitter.emit()
  }
  cancel(id?: number) {
    if (id !== undefined && this.pending?.id !== id) return
    this.pending = null
    this.emitter.emit()
  }
  /** The workspace the Desktop's AI Workspace window shows now (the panel marks it and starts there). */
  windowWorkspace: string | null = null
}

export const externalImports = new ExternalImports()
