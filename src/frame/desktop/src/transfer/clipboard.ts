/* Clipboard and drag carriers for desktop Apps (剪贴板规范 §3): one way to write and read a transfer from a real
 * event, from a toolbar or menu command, and a fallback for browsers that fire no clipboard event for a shortcut. */
import {
  readClipboard, snapshotDataTransfer, transferReader, writeClipboard, writeDataTransfer,
  type TransferReader, type TransferRepresentations,
} from 'buckyos/transfer'

/** Writes one transfer in a `copy`, `cut` or `dragstart` event (call `preventDefault()` on a clipboard event after). */
export function writeTransferEvent(dt: DataTransfer | null | undefined, representations: TransferRepresentations): boolean {
  if (!dt) return false
  writeDataTransfer(dt, representations)
  return true
}

/** Reads a `paste` or `drop` event. Call it before the handler returns or awaits anything. */
export const readTransferEvent = (dt: DataTransfer | null | undefined): TransferReader => transferReader(snapshotDataTransfer(dt))

export type CommandCopyResult =
  | { ok: true; formats: string[]; /** false when a Web standard format (`text/plain`, `text/html`) could not be written. */ complete: boolean }
  | { ok: false }

/** A toolbar or menu Copy / Cut (inside the user's click): writes through the async clipboard. The BuckyOS standard
 * content and the transfer handle also travel embedded in `text/html`, so a browser without Web custom formats still
 * carries them; `text/uri-list` cannot be written this way. */
export async function copyWithCommand(representations: TransferRepresentations): Promise<CommandCopyResult> {
  try {
    const formats = await writeClipboard(representations)
    const standard = ['text/plain', 'text/html'].filter((f) => f in representations)
    return { ok: true, formats, complete: standard.every((f) => formats.includes(f)) }
  } catch {
    return { ok: false }
  }
}

export type CommandPasteResult = { ok: true; reader: TransferReader } | { ok: false; reason: 'denied' | 'unsupported' }

/** A toolbar or menu Paste (inside the user's click): reads the system clipboard. When the browser refuses, the caller
 * keeps focus and points to the paste shortcut. */
export async function readClipboardCommand(): Promise<CommandPasteResult> {
  if (!globalThis.navigator?.clipboard) return { ok: false, reason: 'unsupported' }
  try {
    return { ok: true, reader: transferReader(await readClipboard()) }
  } catch {
    return { ok: false, reason: 'denied' }
  }
}

// Some browsers (Safari with nothing selected) fire no clipboard event for Ctrl/⌘ C, X or V; on macOS others fire it
// late, through the application menu (Chrome, a WKWebView with an editable selection). A shortcut is done once: by its
// event when it comes first, else by the fallback through the async clipboard, and its late event is then dropped.

type ShortcutKind = 'copy' | 'cut' | 'paste'

const EVENT_WAIT_MS = 120
const LATE_MS = 1000

interface PendingShortcut {
  at: number
  by: 'event' | 'fallback' | null
  eventSeen: boolean
  late?: (event: ClipboardEvent) => boolean
}

const pending: Record<ShortcutKind, PendingShortcut[]> = { copy: [], cut: [], paste: [] }

const prune = (kind: ShortcutKind, now: number) => {
  pending[kind] = pending[kind].filter((entry) => now - entry.at < LATE_MS && !(entry.eventSeen && entry.by !== null))
}

function onClipboardEvent(event: Event) {
  const kind = event.type as ShortcutKind
  prune(kind, performance.now())
  const entry = pending[kind].find((e) => !e.eventSeen)
  if (!entry) return
  entry.eventSeen = true
  if (entry.by === null) { entry.by = 'event'; return }
  if (entry.late && !entry.late(event as ClipboardEvent)) return
  event.stopImmediatePropagation()
  if (!entry.late && kind === 'paste') event.preventDefault()
}

/** Other input after a shortcut the fallback did: a clipboard event from now on is not that shortcut's. */
function onInput(event: Event) {
  if (event instanceof KeyboardEvent && ['Meta', 'Control', 'Shift', 'Alt'].includes(event.key)) return
  for (const kind of ['copy', 'cut', 'paste'] as const) pending[kind] = pending[kind].filter((entry) => entry.by !== 'fallback')
}

if (typeof document !== 'undefined') {
  for (const kind of ['copy', 'cut', 'paste'] as const) document.addEventListener(kind, onClipboardEvent, true)
  document.addEventListener('keydown', onInput, true)
  document.addEventListener('pointerdown', onInput, true)
}

export interface ShortcutTurn {
  /** The shortcut's own event came meanwhile and did it. */
  readonly superseded: boolean
  /** Takes the shortcut right before acting; false when superseded. `late` gets a late event of the shortcut and says
   * whether it took it (false: the event is one of its own); without it a late paste is dropped, a late copy or cut
   * does the browser's own. */
  claim(late?: (event: ClipboardEvent) => boolean): boolean
}

/** From a shortcut's `keydown` (without `preventDefault()`): runs `fallback` when the browser fires no `copy`, `cut`
 * or `paste` event for it in time; the fallback claims the shortcut right before it acts. */
export function afterShortcut(kind: ShortcutKind, fallback: (turn: ShortcutTurn) => void): void {
  const now = performance.now()
  prune(kind, now)
  const entry: PendingShortcut = { at: now, by: null, eventSeen: false }
  pending[kind].push(entry)
  const turn: ShortcutTurn = {
    get superseded() { return entry.by === 'event' },
    claim(late) {
      if (entry.by === 'event') return false
      entry.by = 'fallback'
      entry.late = late
      return true
    },
  }
  window.setTimeout(() => { if (entry.by === null) fallback(turn) }, EVENT_WAIT_MS)
}

/** Whether two reads of the clipboard carry the same content: the same text, else both files, else the same HTML. */
export function sameClipboard(a: TransferReader, b: TransferReader): boolean {
  if (a.text !== undefined || b.text !== undefined) return (a.text ?? '') === (b.text ?? '')
  if (a.files.length > 0 || b.files.length > 0) return a.files.length > 0 && b.files.length > 0
  return (a.html ?? '') === (b.html ?? '')
}

/** The element an App's clipboard handler may claim: not an editor, field or dialog (they keep the platform's own
 * clipboard behaviour, §3.3). */
export function isEditableTarget(target: EventTarget | null): boolean {
  const el = target instanceof Element ? target : null
  return !!el?.closest('input, textarea, select, [contenteditable=""], [contenteditable="true"], [contenteditable="plaintext-only"], [role="dialog"], [data-role="editor"]')
}
