/* One answer for the same read asked for several times while a page opens: the controls and extension frames of a page
 * each read the tables they show as they mount, and many show the same ones. A read joins the same one still on its
 * way, or takes its answer for a moment after (`HOLD_MS`), only while nothing this page knows of has changed in
 * between: any call that may write, and any news from the change stream, drops every answer — at its start and again
 * at its own answer — so a read after a write never gets an answer from before it. A change this page has not heard
 * of yet can be missed for that moment, as it would by the answer already on the screen; its news then asks again. */

/** Reads whose answer depends only on their parameters and the Workspace. */
const SHARED = new Set(['doc.read', 'doc.query'])
/** Calls that neither change what a shared read answers nor tell that it changed. Any other method counts as a write
 * (a run's state, the Workspace's head and the change stream are news: a read after them asks again). */
const NEUTRAL = new Set([
  'acl.groups', 'asset.grant_preview', 'asset.stream_url', 'doc.get_collab_state', 'doc.list_annotations', 'doc.list_versions',
  'doc.outline', 'doc.relations', 'ext.list_library', 'lock.list', 'map.locations', 'media.moments', 'presence.heartbeat', 'presence.leave',
  'presence.list', 'user.get_prefs', 'user.list', 'ws.get_user_state', 'ws.list', 'ws.list_subjects', 'ws.time',
])
/** How long an answer is given again: the controls of a page mount within a second of one another. */
const HOLD_MS = 1000

/** `until`: when the answer is too old to give again; not set while the read is on its way. */
interface Shared { answer: Promise<unknown>; until: number }

export class SharedReads {
  private readonly shared = new Map<string, Shared>()
  private readonly now: () => number

  constructor(now: () => number = () => performance.now()) {
    this.now = now
  }

  /** `send` the call, or give the answer of the same read. A read with its own `signal` is not shared: one reader
   * giving up must not end it for the others. */
  call<T>(method: string, params: Record<string, unknown>, signal: AbortSignal | undefined, send: () => Promise<T>): Promise<T> {
    if (SHARED.has(method)) return signal ? send() : this.read(`${method} ${JSON.stringify(params)}`, send)
    if (NEUTRAL.has(method)) return send()
    const forget = () => this.shared.clear()
    forget()
    const answer = send()
    answer.then(forget, forget)
    return answer
  }

  private read<T>(key: string, send: () => Promise<T>): Promise<T> {
    const now = this.now()
    for (const [k, entry] of this.shared) if (entry.until <= now) this.shared.delete(k)
    let entry = this.shared.get(key)
    if (!entry) {
      const made: Shared = { answer: send(), until: Infinity }
      made.answer.then(
        () => { made.until = this.now() + HOLD_MS },
        () => { if (this.shared.get(key) === made) this.shared.delete(key) },
      )
      this.shared.set(key, made)
      entry = made
    }
    // a copy each: a reader may change what it got
    return entry.answer.then((value) => structuredClone(value)) as Promise<T>
  }
}
