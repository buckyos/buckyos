/* What one handover (`externalImport.ts`) still has to do on the canvas that took it: files being uploaded and placed,
 * and the dialogs that ask how a file goes in. Who handed it over hears the end once nothing is left. */

import type { ImportOutcome } from '../canvas/drawioImport'

interface Asked {
  insertAsFile?: () => void
  finish?: (outcome: ImportOutcome) => void
}

interface Shown {
  subscribe: (listener: () => void) => () => void
  snapshot: () => Asked | null
}

export class HandoverWork {
  private left = 1
  private placed = 0
  private failed = 0

  private readonly end: (placed: boolean) => void

  /** `end(placed)`: whether something was placed and nothing failed. */
  constructor(end: (placed: boolean) => void) {
    this.end = end
  }

  /** One more thing to do; the returned function ends it (once): placed, failed, or the user decided against it (null). */
  begin(): (placed: boolean | null) => void {
    this.left += 1
    let over = false
    return (placed) => {
      if (over) return
      over = true
      if (placed) this.placed += 1
      else if (placed === false) this.failed += 1
      this.leave()
    }
  }

  /** Every file was looked at: only what began is still to be done. */
  looked() {
    this.leave()
  }

  /** Opens a dialog that asks how a file goes in. `next`: a dialog the same request may go on in. */
  ask<T extends Asked>(sink: Shown & { open: (request: T | null) => void }, request: T, next?: Shown) {
    const end = this.begin()
    const { insertAsFile, finish } = request
    const asked: T = {
      ...request,
      ...(insertAsFile ? { insertAsFile: () => { insertAsFile(); end(null) } } : {}),
      finish: (outcome: ImportOutcome) => { finish?.(outcome); end(!outcome.error) },
    }
    const watch = (shown: Shown, then?: Shown) => {
      const off = shown.subscribe(() => {
        if (shown.snapshot()?.finish === asked.finish) return
        off()
        // what was chosen in the dialog is called right after it closed
        queueMicrotask(() => {
          if (then && then.snapshot()?.finish === asked.finish) watch(then)
          else end(null)
        })
      })
    }
    sink.open(asked)
    watch(sink, next)
  }

  private leave() {
    this.left -= 1
    if (this.left === 0) this.end(this.placed > 0 && this.failed === 0)
  }
}
