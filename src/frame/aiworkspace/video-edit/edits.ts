/* Changing a story (notepads/smart-video-editing-todo.md C3): a person's own changes shot by shot, and an Agent's
 * proposal brought together with what happened meanwhile. A change touches the shots it is about and nothing else;
 * what plays later follows from the time line, never from rewritten times. */

import { canonical } from './digest.ts'
import { CUT, overlaps, type FileRef, type Shot, type Story, type Track } from './model.ts'
import { lengthOf } from './timeline.ts'
import { asList, change, insert, inOrder, orderOf, remove, shotValues, STORIES, type Op, type Row } from './studio.ts'

const same = (a: unknown, b: unknown) => canonical(a ?? null) === canonical(b ?? null)

/** The parts of a shot that decide the film; the others are what it is called and why it is there. */
export const CUT_KEYS = ['kind', 'source', 'photo', 'in_ms', 'out_ms', 'join', 'motion', 'captions', 'sound', 'fit', 'reveal', 'generate', 'made'] as const
const SHOT_KEYS = ['title', 'text', 'reason', 'sound_note', 'still', ...CUT_KEYS] as const
const STORY_KEYS = ['title', 'summary', 'tracks', 'events', 'output', 'limits'] as const

export interface Conflict { shot?: string; key: string; base: unknown; mine: unknown; theirs: unknown }

export interface Merged { story: Story; conflicts: Conflict[] }

/** `mine` was made from `base`; the story has become `theirs` since. Three ways, key by key: what only one side changed is
 * taken, what both changed differently is a conflict and stays as `theirs` until somebody decides. */
export function mergeStory(base: Story, mine: Story, theirs: Story): Merged {
  const conflicts: Conflict[] = []
  const pick = <T>(key: string, b: T, m: T, t: T, shot?: string): T => {
    if (same(m, t) || same(m, b)) return t
    if (same(t, b)) return m
    conflicts.push({ ...(shot ? { shot } : {}), key, base: b, mine: m, theirs: t })
    return t
  }
  const by = (s: Story) => new Map(s.shots.map((x) => [x.id, x]))
  const [b, m, t] = [by(base), by(mine), by(theirs)]
  const shots = new Map<string, Shot>()
  for (const id of new Set([...m.keys(), ...t.keys()])) {
    const [bs, ms, ts] = [b.get(id), m.get(id), t.get(id)]
    if (ms && ts) {
      const out = { ...ts } as Record<string, unknown>
      for (const key of SHOT_KEYS) {
        const value = pick(key, bs?.[key], ms[key], ts[key], id)
        if (value === undefined) delete out[key]
        else out[key] = value
      }
      shots.set(id, out as unknown as Shot)
    } else if (ms) {
      // new here, or taken out there: only a shot changed here is argued about
      if (!bs) shots.set(id, ms)
      else if (!same(ms, bs)) conflicts.push({ shot: id, key: 'deleted', base: bs, mine: ms, theirs: null })
    } else if (ts) {
      if (!bs) shots.set(id, ts)
      else if (!same(ts, bs)) { conflicts.push({ shot: id, key: 'deleted', base: bs, mine: null, theirs: ts }); shots.set(id, ts) }
    }
  }
  const orderIn = (s: Story) => s.shots.map((x) => x.id).filter((id) => shots.has(id))
  const common = (list: string[], a: Map<string, Shot>, c: Map<string, Shot>) => list.filter((id) => a.has(id) && c.has(id))
  const [ob, om, ot] = [base, mine, theirs].map((s) => common(orderIn(s), b, m).filter((id) => t.has(id)))
  const moved = pick('order', ob, om, ot)
  const lead = same(moved, om) && !same(om, ob) ? mine : theirs
  const other = lead === mine ? theirs : mine
  const order = orderIn(lead)
  // what only the other side has goes after the shot it follows there
  for (const [i, id] of orderIn(other).entries()) {
    if (order.includes(id)) continue
    const before = orderIn(other).slice(0, i).reverse().find((x) => order.includes(x))
    order.splice(before ? order.indexOf(before) + 1 : 0, 0, id)
  }
  const story = { ...theirs, shots: order.map((id) => shots.get(id)!) }
  for (const key of STORY_KEYS) (story as Record<string, unknown>)[key] = pick(key, base[key], mine[key], theirs[key])
  return { story, conflicts }
}

/** What a change comes to, for the person: shot by shot, only what is different. */
export interface Difference { shot: string; title: string; change: 'added' | 'removed' | 'changed' | 'moved'; keys: string[]; before?: Partial<Shot>; after?: Partial<Shot> }

export function differences(before: Story, after: Story): Difference[] {
  const out: Difference[] = []
  const [a, b] = [new Map(before.shots.map((s) => [s.id, s])), new Map(after.shots.map((s) => [s.id, s]))]
  const kept = (s: Story, o: Map<string, Shot>) => s.shots.map((x) => x.id).filter((id) => o.has(id))
  const [was, now] = [kept(before, b), kept(after, a)]
  for (const s of after.shots) {
    const old = a.get(s.id)
    if (!old) { out.push({ shot: s.id, title: s.title, change: 'added', keys: [], after: { in_ms: s.in_ms, out_ms: s.out_ms } }); continue }
    const keys = SHOT_KEYS.filter((k) => !same(old[k], s[k]))
    if (keys.length) {
      const only = (x: Shot) => Object.fromEntries(keys.map((k) => [k, x[k]])) as Partial<Shot>
      out.push({ shot: s.id, title: s.title, change: 'changed', keys: [...keys], before: only(old), after: only(s) })
    } else if (was.indexOf(s.id) !== now.indexOf(s.id)) out.push({ shot: s.id, title: s.title, change: 'moved', keys: ['order'] })
  }
  for (const s of before.shots) if (!b.has(s.id)) out.push({ shot: s.id, title: s.title, change: 'removed', keys: [] })
  return out
}

/** The operations that make the stored story `next`: cells that differ, each guarded by the version read, shots added and
 * taken out, and a number between its neighbours for a shot that moved. */
export function writeStory(row: Row, rows: readonly Row[], table: string, next: Story, more: Record<string, unknown> = {}): Op[] {
  const have = new Map(rows.map((r) => [r.record_id, r]))
  const orders = numbersFor(next.shots.map((s) => s.id), inOrder(rows))
  const added = next.shots.filter((s) => !have.has(s.id))
  return [
    ...next.shots.flatMap((s) => {
      const old = have.get(s.id)
      return old ? change(table, old, shotValues(s, orders.get(s.id))) : []
    }),
    ...(added.length ? [insert(table, added.map((s) => ({ record_id: s.id, values: shotValues(s, orders.get(s.id)) })))] : []),
    ...remove(table, rows.filter((r) => !next.shots.some((s) => s.id === r.record_id))),
    ...change(STORIES, row, { title: next.title, summary: next.summary, tracks: asList(next.tracks), events: asList(next.events), output: next.output, limits: next.limits, ...more }),
  ]
}

/** Numbers for `ids` in this order, keeping as many of the present ones as go up: one shot moved writes one number. */
export function numbersFor(ids: readonly string[], rows: readonly Row[]): Map<string, number> {
  const now = new Map(rows.map((r) => [r.record_id, orderOf(r)]))
  // the longest run of present numbers that already rises
  const known = ids.filter((id) => now.has(id) && now.get(id)! < Number.MAX_SAFE_INTEGER)
  const best: number[] = [], from: number[] = []
  known.forEach((id, i) => {
    best[i] = 1
    from[i] = -1
    for (let j = 0; j < i; j++) if (now.get(known[j])! < now.get(id)! && best[j] + 1 > best[i]) { best[i] = best[j] + 1; from[i] = j }
  })
  const stay = new Set<string>()
  for (let i = best.length ? best.indexOf(Math.max(...best)) : -1; i >= 0; i = from[i]) stay.add(known[i])
  const out = new Map<string, number>()
  let i = 0
  while (i < ids.length) {
    if (stay.has(ids[i])) { out.set(ids[i], now.get(ids[i])!); i++; continue }
    let j = i
    while (j < ids.length && !stay.has(ids[j])) j++
    const low = i > 0 ? out.get(ids[i - 1])! : j < ids.length ? now.get(ids[j])! - 1000 * (j - i + 1) : 0
    const high = j < ids.length ? now.get(ids[j])! : low + 1000 * (j - i + 1)
    const step = (high - low) / (j - i + 1)
    // no room left between two numbers: count afresh
    if (step < 1e-6) return new Map(ids.map((id, n) => [id, (n + 1) * 1000]))
    for (let k = i; k < j; k++) out.set(ids[k], low + step * (k - i + 1))
    i = j
  }
  return out
}

/** The next version of a story with some shots changed by hand. */
export function editShots(story: Story, patch: Record<string, Partial<Shot> | null>): Story {
  return reordered(story, story.shots.flatMap((s) => (patch[s.id] === null ? [] : [{ ...s, ...patch[s.id] }])))
}
function reordered(story: Story, shots: Shot[]): Story {
  if (shots[0] && shots[0].id !== story.shots[0]?.id && overlaps(shots[0].join.type)) shots[0] = { ...shots[0], join: CUT }
  return { ...story, shots }
}
export function moveShot(story: Story, id: string, by: number): Story {
  const from = story.shots.findIndex((s) => s.id === id)
  const to = Math.max(0, Math.min(story.shots.length - 1, from + by))
  if (from < 0 || to === from) return story
  const shots = [...story.shots]
  shots.splice(to, 0, ...shots.splice(from, 1))
  return reordered(story, shots)
}

/** Anchors that lost their shot, for the person to settle: nothing is tied to another shot by itself. */
export function looseEnds(story: Story): { tracks: Track[]; events: Story['events'] } {
  const lengths = new Map(story.shots.map((s) => [s.id, lengthOf(s)]))
  const loose = (a: Track['from']) => 'shot' in a && !(a.offset_ms <= (lengths.get(a.shot) ?? -1))
  return { tracks: story.tracks.filter((t) => loose(t.from) || (t.to !== undefined && loose(t.to))), events: story.events.filter((e) => !(e.offset_ms < (lengths.get(e.shot) ?? -1))) }
}

/** The stretches of originals `next` uses that `before` did not: what has to be looked at before it is promised. */
export function newStretches(before: Story | null, next: Story): { file: FileRef; from_ms: number; to_ms: number; shot: string }[] {
  const had = new Map<string, [number, number][]>()
  for (const s of before?.shots ?? []) if (s.source && !s.photo) had.set(s.source.object_id, [...(had.get(s.source.object_id) ?? []), [s.in_ms, s.out_ms]])
  return next.shots.flatMap((s) => (s.source && !s.photo ? subtract([s.in_ms, s.out_ms], had.get(s.source.object_id) ?? []).map(([from_ms, to_ms]) => ({ file: s.source!, from_ms, to_ms, shot: s.id })) : []))
}

/** `[from, to)` less what `cover` covers. */
export function subtract(range: [number, number], cover: readonly (readonly [number, number])[]): [number, number][] {
  let left: [number, number][] = [range]
  for (const [a, b] of cover) left = left.flatMap(([x, y]) => (b <= x || a >= y ? [[x, y]] : [[x, Math.min(a, y)], [Math.max(b, x), y]].filter(([p, q]) => q > p)) as [number, number][])
  return left
}
