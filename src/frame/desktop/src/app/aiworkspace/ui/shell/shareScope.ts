/* What the share panel opens: one canvas, or the whole Workspace. A canvas is an entry on it, on its content folder, and
 * `read` on what it shows from elsewhere in the Workspace (`acl.query by canvas`). No calls here: the panel reads the
 * rules and writes the changes. */

import type { AclChange, AclEntry, Capability } from '../../api/types'
import type { OutlineModel } from '../../state/outline'
import { ALL, CAPS, GUEST, sortCaps } from '../permissions/model'

type Rules = readonly AclEntry[]
type Outline = Pick<OutlineModel, 'ancestors'>

export interface CanvasParts { id: string; content: string | null; shown: string[] }

/** The layers deciding an entity, nearest first; the Workspace (`''`) is the last, and the only one of `null`. */
function layers(outline: Outline, id: string | null): string[] {
  return id === null ? [''] : [...outline.ancestors(id).filter((x) => x !== 'root'), '']
}

const at = (layer: string) => (e: AclEntry) => (e.resource.entity_id ?? '') === layer

function own(rules: Rules, subject: string, id: string | null): AclEntry | undefined {
  return rules.find((e) => e.subject === subject && e.resource.entity_id === id)
}

/** What the rules decide about `subject` (a group, or `@guest`: the visitors) on an entity (权限需求 §4.6): the nearest
 * layer mentioning `cap`, there a group before `@all`, a refusal first; null when nothing mentions it. */
export function ruling(rules: Rules, outline: Outline, subject: string, id: string | null, cap: Capability = 'read'): { allow: boolean; layer: string } | null {
  const tiers = subject === GUEST ? [[GUEST, ALL]] : [[subject], [ALL]]
  for (const layer of layers(outline, id)) {
    const here = rules.filter(at(layer))
    for (const tier of tiers) {
      const said = here.filter((e) => tier.includes(e.subject))
      if (said.some((e) => e.deny.includes(cap))) return { allow: false, layer }
      if (said.some((e) => e.allow.includes(cap))) return { allow: true, layer }
    }
  }
  return null
}

export function visitorsRead(rules: Rules, outline: Outline, id: string | null): boolean {
  return ruling(rules, outline, GUEST, id)?.allow === true
}

function allowing(rules: Rules, subject: string, id: string | null, caps: readonly Capability[]): AclChange {
  const entry = own(rules, subject, id)
  return { subject, resource: id ?? '/', allow: sortCaps([...(entry?.allow ?? []), ...caps]), deny: (entry?.deny ?? []).filter((c) => !caps.includes(c)) }
}

/** What the canvas shows that `subject` cannot read for want of a rule; what a rule below `/` refuses stays refused. */
export function missing(rules: Rules, outline: Outline, subject: string, shown: readonly string[]): string[] {
  return shown.filter((id) => (ruling(rules, outline, subject, id)?.layer ?? '') === '')
}

/** `read` for `subject` on what the canvas shows from elsewhere, where no rule below `/` decides it. */
export function showing(rules: Rules, outline: Outline, subject: string, shown: readonly string[]): AclChange[] {
  return missing(rules, outline, subject, shown).map((id) => allowing(rules, subject, id, ['read']))
}

/** One canvas, whole, for `subject`: `caps` on it and its content folder. */
export function openingCanvas(rules: Rules, outline: Outline, subject: string, canvas: CanvasParts, caps: readonly Capability[]): AclChange[] {
  return [canvas.id, ...(canvas.content ? [canvas.content] : [])].map((id) => allowing(rules, subject, id, caps)).concat(showing(rules, outline, subject, canvas.shown))
}

export function openingWorkspace(rules: Rules, caps: readonly Capability[]): AclChange[] {
  return [allowing(rules, GUEST, null, caps)]
}

/** Visitors hold nothing on `id` any more: their entry's allowances go, and what another rule (`@all`, a layer above)
 * would still give is refused there. */
function shut(rules: Rules, outline: Outline, id: string | null): AclChange {
  const entry = own(rules, GUEST, id)
  const rest = rules.filter((e) => e !== entry)
  const still = CAPS.filter((c) => ruling(rest, outline, GUEST, id, c)?.allow)
  return { subject: GUEST, resource: id ?? '/', allow: [], deny: CAPS.filter((c) => entry?.deny.includes(c) || still.includes(c)) }
}

/** The Workspace closed to visitors, whatever is open in it on its own; nothing to write when it is closed. */
export function closingWorkspace(rules: Rules, outline: Outline): AclChange[] {
  return CAPS.some((c) => ruling(rules, outline, GUEST, null, c)?.allow) ? [shut(rules, outline, null)] : []
}

/** One canvas closed to visitors. `elsewhere`: what the other canvases open to them show, which stays readable. */
export function closingCanvas(rules: Rules, outline: Outline, canvas: CanvasParts, elsewhere: ReadonlySet<string>): AclChange[] {
  const shown = canvas.shown.filter((id) => !elsewhere.has(id)).flatMap((id) => {
    const entry = own(rules, GUEST, id)
    return entry?.allow.includes('read') ? [{ subject: GUEST, resource: id, allow: entry.allow.filter((c) => c !== 'read'), deny: entry.deny }] : []
  })
  return [canvas.id, ...(canvas.content ? [canvas.content] : [])].map((id) => shut(rules, outline, id)).concat(shown)
}

/** The rules once `changes` are written. */
export function applied(rules: Rules, changes: readonly AclChange[]): AclEntry[] {
  const key = (subject: string, id: string | null) => `${subject} ${id ?? ''}`
  const out = new Map(rules.map((e) => [key(e.subject, e.resource.entity_id), e]))
  for (const c of changes) {
    const id = !c.resource || c.resource === '/' ? null : c.resource
    const entry: AclEntry = { subject: c.subject, kind: 'fixed', resource: { entity_id: id, path: '' }, allow: c.allow ?? [], deny: c.deny ?? [] }
    if (entry.allow.length || entry.deny.length) out.set(key(c.subject, id), entry)
    else out.delete(key(c.subject, id))
  }
  return [...out.values()]
}

/** The entities below `/` that a rule of their own lets visitors read. */
export function openedApart(rules: Rules, outline: Outline): string[] {
  const ids = rules.filter((e) => (e.subject === GUEST || e.subject === ALL) && e.allow.includes('read')).flatMap((e) => e.resource.entity_id ?? [])
  return [...new Set(ids)].filter((id) => visitorsRead(rules, outline, id))
}
