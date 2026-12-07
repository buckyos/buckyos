/* What the Shell's transfer UI is doing (剪贴板规范 §5, §7): on a phone, "Send to another BuckyOS app…" (choose the App from
 * a list, switch to it, confirm there) and "Paste desktop object…", and the result notice. The desktop title bar no
 * longer has a drag handle or window menu for this (owner 12-02: nobody knew how to use them). */
import { desktopUIStore } from '../models/DesktopUIDataModel'
import { desktopTransfers, type TransferOffer } from './records'
import {
  beginTransfer, cancelTransfer, deliverTransfer, detachTransfer, liveOfferOf, pendingOfferFor, probeTransfer, retryTransfer,
  type DeliverOutcome, type ShellTransfer,
} from './shell'
import { subscribeWindowTransferTargets, windowTransferTarget, type TransferPoint, type TransferProbeAnswer } from './targets'

/** How long a window the Shell switched to may take to load and connect before it can be asked. */
const SWITCH_TIMEOUT = 15000

interface Base { op: ShellTransfer; count: number; sourceApp: string }
export type TransferGesture =
  /** One window at a time: choose the App from the list, then switch to it. */
  | (Base & { mode: 'choose'; returnFocus: HTMLElement | null })
  | (Base & { mode: 'paste'; windowId: string; answer?: TransferProbeAnswer | null; probing: boolean; returnFocus: HTMLElement | null })
  | (Base & { mode: 'delivering'; windowId: string })
  | (Base & { mode: 'switching'; windowId: string })

export interface TransferNotice {
  id: number
  key: string
  vars: Record<string, string | number>
  /** The window the result is about (its App is named in the text). */
  windowId?: string
  alert: boolean
  retry?: ShellTransfer
}

let gesture: TransferGesture | null = null
let notice: TransferNotice | null = null
let noticeId = 0
const listeners = new Set<() => void>()
let snapshot: { gesture: TransferGesture | null; notice: TransferNotice | null } = { gesture, notice }
const emit = () => { snapshot = { gesture, notice }; listeners.forEach((l) => l()) }
export const transferUi = {
  subscribe: (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener) } },
  getSnapshot: () => snapshot,
}
const set = (next: TransferGesture | null) => { gesture = next; emit() }

export function dismissNotice(): void { notice = null; emit() }
function show(n: Omit<TransferNotice, 'id'>): void { notice = { ...n, id: ++noticeId }; emit() }

const countOf = (op: ShellTransfer) => op.items.length

function report(outcome: DeliverOutcome, op: ShellTransfer): void {
  const vars = { count: outcome.items.filter((i) => i.status === 'done' || i.status === 'accepted').length }
  const windowId = outcome.windowId
  if (outcome.status === 'pending') return show({ key: 'transfer.result.pending', vars, windowId, alert: false, retry: op })
  if (outcome.status === 'rejected') {
    const key = outcome.reason === 'stale' ? 'transfer.result.stale' : outcome.reason === 'busy' ? 'transfer.result.busy' : 'transfer.result.rejected'
    return show({ key, vars, windowId, alert: true })
  }
  const done = outcome.items.filter((i) => i.status === 'done' || i.status === 'accepted').length
  const failed = outcome.items.filter((i) => i.status === 'failed').length
  if (outcome.status === 'failed' || !done) return show({ key: outcome.status === 'cancelled' ? 'transfer.result.cancelled' : 'transfer.result.failed', vars, windowId, alert: outcome.status !== 'cancelled' })
  if (failed) return show({ key: 'transfer.result.partial', vars: { done, failed }, windowId, alert: true })
  show({ key: outcome.status === 'accepted' ? 'transfer.result.accepted' : 'transfer.result.done', vars, windowId, alert: false })
}

async function deliver(op: ShellTransfer, windowId: string, at: TransferPoint, base: Base): Promise<void> {
  set({ ...base, mode: 'delivering', windowId })
  const outcome = await deliverTransfer(op, windowId, at)
  if (gesture?.op === op) set(null)
  report(outcome, op)
}

export async function retryNotice(op: ShellTransfer): Promise<void> {
  dismissNotice()
  report(await retryTransfer(op), op)
}

/** Ends whatever the transfer UI is doing without delivering. */
export function cancelGesture(options: { silent?: boolean } = {}): void {
  const current = gesture
  if (!current || current.mode === 'delivering' || current.mode === 'switching') return
  cancelTransfer(current.op)
  set(null)
  if ('returnFocus' in current) current.returnFocus?.focus()
  if (!options.silent) show({ key: 'transfer.result.nothing', vars: {}, alert: false })
}

// The source withdrew its selection (navigation, reload, a new selection) while the user was choosing: nothing goes.
desktopTransfers.subscribe(() => {
  if (gesture && gesture.mode !== 'delivering' && gesture.mode !== 'switching' && !gesture.op.detached && !desktopTransfers.isLive(gesture.op.offerId)) {
    cancelGesture({ silent: true })
    show({ key: 'transfer.result.stale', vars: {}, alert: true })
  }
})

function start(offer: TransferOffer | undefined): Base | undefined {
  if (gesture) cancelGesture({ silent: true })
  const op = offer ? beginTransfer(offer.offerId) : undefined
  return op ? { op, count: countOf(op), sourceApp: op.sourceApp } : undefined
}

// ─── Send to another BuckyOS app… (phone) ───

/** Starts choosing the App to send the window's live selection to, from the list of the other windows. */
export function startChoosing(windowId: string, returnFocus: HTMLElement | null): void {
  const base = start(liveOfferOf(windowId))
  if (base) set({ ...base, mode: 'choose', returnFocus })
}

/** The user picked the window to send to. */
export async function chooseDestination(windowId: string): Promise<void> {
  const current = gesture
  if (current?.mode !== 'choose' || windowId === current.op.sourceWindowId) return
  return sendToWindow(current, windowId)
}

/**
 * A phone shows one window at a time: the Shell reads the selection while its window is still loaded, switches to the
 * chosen window, waits until it can receive, and asks the user to confirm there.
 */
async function sendToWindow(current: Extract<TransferGesture, { mode: 'choose' }>, windowId: string): Promise<void> {
  const { op } = current
  set({ ...current, mode: 'switching', windowId })
  if (!await detachTransfer(op)) {
    cancelTransfer(op)
    if (gesture?.op === op) set(null)
    return show({ key: 'transfer.result.stale', vars: {}, alert: true })
  }
  const record = desktopUIStore.getSnapshot().runtime.windows.find((w) => w.id === windowId)
  if (record) desktopUIStore.openAppWindow(record.appId, { windowId })
  const ready = await new Promise<boolean>((resolve) => {
    if (windowTransferTarget(windowId)) return resolve(true)
    const timer = setTimeout(() => { stop(); resolve(false) }, SWITCH_TIMEOUT)
    const stop = subscribeWindowTransferTargets(() => { if (windowTransferTarget(windowId)) { clearTimeout(timer); stop(); resolve(true) } })
  })
  if (gesture?.op !== op) return
  if (!ready) {
    cancelTransfer(op)
    set(null)
    return show({ key: 'transfer.result.rejected', vars: {}, windowId, alert: true })
  }
  set({ op, count: current.count, sourceApp: current.sourceApp, mode: 'paste', windowId, probing: true, returnFocus: null })
  const outcome = await probeTransfer(op, windowId, 'focus')
  if (gesture?.mode === 'paste' && gesture.op === op && outcome.seq === op.seq) set({ ...gesture, answer: outcome.ok ? outcome.answer : null, probing: false })
}

// ─── Paste desktop object… ───

/** Opens "Paste desktop object…" for a window: the pending object of another window, probed at the window's focus. */
export function startPaste(windowId: string, returnFocus: HTMLElement | null): void {
  const base = start(pendingOfferFor(windowId))
  if (!base) return
  set({ ...base, mode: 'paste', windowId, probing: true, returnFocus })
  void probeTransfer(base.op, windowId, 'focus').then((outcome) => {
    if (gesture?.mode === 'paste' && gesture.op === base.op && outcome.seq === base.op.seq) set({ ...gesture, answer: outcome.ok ? outcome.answer : null, probing: false })
  })
}

export function confirmPaste(): void {
  const current = gesture
  if (current?.mode !== 'paste') return
  void deliver(current.op, current.windowId, 'focus', current).then(() => current.returnFocus?.focus())
}

/** Whether a window has something for "Paste desktop object…". */
export const hasPendingOffer = (windowId: string): boolean => !!pendingOfferFor(windowId)
