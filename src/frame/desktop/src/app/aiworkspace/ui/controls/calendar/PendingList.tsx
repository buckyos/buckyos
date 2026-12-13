/* What a calendar cannot place yet (待办与日历 TODO C1): the events and to-dos written relative to a base date that is
 * not set. One list — the top of the agenda, and what the line above the other views opens — grouped by the base date
 * they wait for, in the order of the days and clocks as written. The date is set right here; everything then moves to
 * where it computes to. The rows are the agenda's (`AGENDA_TEMPLATE`): their time column holds the day as written. */

import { useLayoutEffect, useRef, useState } from 'react'
import { instantiate } from '@controls/projection'
import type { RelBase } from 'buckyos'
import { useAiwsText } from '../../../useAiwsText'
import { BaseDateForm } from '../../RelDateEditor'
import { ProjectedView, projectedAt } from '../data/ProjectedView'
import { AGENDA_TEMPLATE, eventScope, pendingWhen, type Placed } from './model'

export interface WaitGroup {
  /** Where the base date is kept: tables that share one wait together. */
  key: string
  name: string
  /** A table with this base date (the date is set through it). */
  sourceId: string
  base: RelBase | null
  /** The tables' names, shown when two base dates are called the same. */
  tables: string | null
  items: Placed[]
}

const ROW = 40
const GAP = 2

export function PendingList({ containerId, groups, width, selected, active, setting: settingAtOpen, onOpen, onSet }: {
  containerId: string
  groups: WaitGroup[]
  /** The width of the rows; measured when absent (a panel). */
  width?: number
  selected: string | null
  active: boolean
  /** The group whose date form is open from the start. */
  setting?: string | null
  onOpen: (item: string, el: Element | null) => void
  /** A base date was set here. */
  onSet?: () => void
}) {
  const { t } = useAiwsText()
  const ref = useRef<HTMLDivElement>(null)
  const [measured, setMeasured] = useState(0)
  useLayoutEffect(() => {
    const el = ref.current
    if (width !== undefined || !el || typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(() => setMeasured(el.clientWidth))
    observer.observe(el)
    return () => observer.disconnect()
  }, [width])
  const w = width ?? measured
  const [setting, setSetting] = useState<string | null>(settingAtOpen ?? null)
  return (
    <div ref={ref} className="aiws-cal-wait" data-testid={`aiws-cal-wait-${containerId}`}
      onClick={(event) => { const hit = active ? projectedAt(event.target, ref.current) : null; if (hit) onOpen(hit.item, (event.target as HTMLElement).closest('.aiws-proj')) }}>
      {groups.map((g) => (
        <section key={g.key} className="aiws-cal-wait-group" data-testid="aiws-cal-wait-group" data-base={g.name} aria-label={g.base ? t('aiworkspace.reldate.notSet', { name: g.name }) : g.name}>
          <div className="aiws-cal-wait-head">
            <b>{g.base ? t('aiworkspace.reldate.notSet', { name: g.name }) : g.name}</b>
            {g.tables && <span className="aiws-dc-note">{g.tables}</span>}
            <span className="aiws-dc-spacer" />
            {g.base && setting !== g.key && <button type="button" className="aiws-link" disabled={!active} data-testid="aiws-cal-wait-set" onClick={() => setSetting(g.key)}>{t('aiworkspace.reldate.setBase', { name: g.name })}</button>}
          </div>
          {g.base && setting === g.key && <div className="aiws-reldate"><BaseDateForm sourceId={g.sourceId} base={g.base} onDone={() => { setSetting(null); onSet?.() }} onCancel={() => setSetting(null)} /></div>}
          <div className="aiws-cal-wait-rows" style={{ height: g.items.length * (ROW + GAP) }}>
            {w > 0 && g.items.flatMap((p, i) => instantiate(containerId, AGENDA_TEMPLATE, {
              key: `${p.occ.id}@wait`,
              scope: eventScope(p, { selected: selected === p.occ.id, dragging: false, text: '', time: pendingWhen(p, true), mode: 'agenda', height: ROW, width: w }),
            }, { x: 0, y: i * (ROW + GAP), w, h: ROW }).map((n) => ({ ...n, item: p.occ.id }))).map((n) => <ProjectedView key={n.id} node={n} />)}
          </div>
        </section>
      ))}
    </div>
  )
}
