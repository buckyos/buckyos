/* OutlineModel: the two trees of one open Workspace as an incrementally maintained map of envelopes
 * (phase two §9.3 rule 4). Structural change events are applied from the operations they carry —
 * a move or a placement never re-reads the whole outline — and only events the model cannot
 * interpret (no ops, an unknown entity, a restore) fall back to a full re-read.
 *
 * Every Block subscribes to its own entry (`subscribeEntity`), so one Block's change re-renders
 * that Block alone. Children lists are kept per parent for the trees and the RenderHost. */

import type { Capability, CommitEvent, EntityEnvelope, LockHolder, LockInfo, OutlineRead, StoredPlacement } from '../api/types'
import { Emitter } from './emitter'

type Listener = () => void

function compareSiblings(a: EntityEnvelope, b: EntityEnvelope): number {
  const ka = a.order_key ?? ''
  const kb = b.order_key ?? ''
  return ka < kb ? -1 : ka > kb ? 1 : a.entity_id < b.entity_id ? -1 : a.entity_id > b.entity_id ? 1 : 0
}

/** The payload keys the outline is made from. */
const PROJECTED = new Set(['title', 'source', 'view', 'source_ref', 'def_ref', 'kind', 'layout', 'executor', 'output_mode', 'target', 'media_type', 'def_id', 'icon', 'locked', 'start', 'end', 'flip', 'route',
  'controls', 'label', 'presentation', 'config', 'slot', 'surface_ref', 'center', 'zoom', 'purpose', 'stage', 'steps', 'ident', 'manifest_version', 'version', 'provenance', 'source_dir', 'deps', 'composition',
  'config_schema', 'on', 'events', 'bindings', 'actions'])

/** What the core projects from a payload (`outline_extras`): it names only what the payload has, the rest is cleared. */
const CLEARED = Object.fromEntries((['title', 'source', 'on_events', 'kind', 'layout', 'system', 'surface_id', 'content_folder_id', 'icon', 'unlisted', 'locked', 'config', 'def_id', 'bindings', 'binding_selectors', 'slot',
  'view_type', 'view_version', 'source_id', 'side', 'branch_color', 'live', 'connector', 'ink_stroke', 'executor', 'output_mode', 'def_kind', 'ident', 'manifest_version', 'def_version', 'provenance_pkg',
  'source_dir_id', 'def_events', 'deps', 'composition', 'config_defaults', 'def_actions', 'target_id', 'annotation_kind', 'media_type', 'viewport', 'show_path'] satisfies (keyof EntityEnvelope)[]).map((key) => [key, undefined]))

/** The projected part of a payload, as far as the outline knows it. */
function knownPayload(e: EntityEnvelope): Record<string, unknown> {
  const ref = (id: string | null | undefined) => (id ? { entity_id: id } : undefined)
  const bound = (id: string) => ({ entity_id: id, selector: e.binding_selectors?.[id] })
  const each = <T,>(names: string[] | null | undefined, value: T) => (names ? Object.fromEntries(names.map((name) => [name, value])) : undefined)
  const cut = e.ident?.lastIndexOf('#') ?? -1
  return {
    title: e.title, source: e.source ?? undefined, kind: e.def_kind ?? e.annotation_kind ?? e.kind, layout: e.layout, system: e.system, surface_id: e.surface_id, content_folder_id: e.content_folder_id,
    icon: e.icon ?? undefined, locked: e.locked ?? undefined, slot: e.slot ?? undefined,
    view: e.view_type ? { type: e.view_type, version: e.view_version ?? undefined } : undefined,
    source_ref: ref(e.source_id), def_ref: ref(e.def_id), def_id: e.def_id, target: ref(e.target_id), source_dir: ref(e.source_dir_id),
    executor: e.executor, output_mode: e.output_mode, media_type: e.media_type,
    ...e.connector,
    config: e.kind === 'surface' || e.kind === 'folder' ? (e.unlisted ? { unlisted: true } : undefined) : e.type_id === 'buckyos.container' ? e.config ?? undefined
      : { ...e.config, stroke: e.ink_stroke ?? undefined, side: e.side ?? undefined, branch_color: e.branch_color ?? undefined },
    bindings: e.bindings ? Object.fromEntries(Object.entries(e.bindings).map(([name, id]) => [name, Array.isArray(id) ? id.map(bound) : bound(id)])) : undefined,
    presentation: e.live ? { live: true } : undefined,
    surface_ref: ref(e.viewport?.surface_id), center: e.viewport?.center ?? undefined, zoom: e.viewport?.zoom ?? undefined,
    purpose: e.show_path?.purpose ?? undefined, stage: e.show_path?.stage ?? undefined, steps: e.show_path ? new Array(e.show_path.steps) : undefined,
    ident: e.ident ? { author_did: e.ident.slice(0, cut), name: e.ident.slice(cut + 1) } : undefined,
    manifest_version: e.manifest_version ?? undefined, version: e.def_version ?? undefined, provenance: e.provenance_pkg ? { pkg_id: e.provenance_pkg } : undefined,
    deps: e.deps?.map((ident) => ({ ident })), composition: e.composition ?? undefined, actions: e.def_actions ?? undefined,
    config_schema: e.config_defaults ? { properties: Object.fromEntries(Object.entries(e.config_defaults).map(([key, value]) => [key, { default: value }])) } : undefined,
    on: each(e.on_events, true), events: each(e.def_events, {}),
  }
}

export class OutlineModel {
  private entities = new Map<string, EntityEnvelope>()
  private children = new Map<string, Set<string>>()
  private readonly entityListeners = new Map<string, Set<Listener>>()
  private readonly emitter = new Emitter()
  private version = 0
  private targets: { version: number; ids: Set<string> } | null = null
  private loaded = false
  private reloadTimer: number | null = null
  private refreshTimer: number | null = null
  private readonly toRefresh = new Set<string>()
  private readonly renumbered = new Set<string>()
  /** For each outline on its way: what happened since it was asked for. */
  private readonly missed = new Set<CommitEvent[]>()
  private readonly load: () => Promise<OutlineRead>
  private readonly readEnvelopes: (ids: string[]) => Promise<(EntityEnvelope | null)[]>
  private readonly principal: string | null
  private readonly extras: (typeId: string, payload: Record<string, unknown>) => Partial<EntityEnvelope>
  readonly subscribe = this.emitter.subscribe
  /** A remote structural change of a Block this window placed recently (layout conflict, D1). */
  onRemoteLayoutChange: ((entityId: string, author: string | null, placement: StoredPlacement | undefined) => void) | null = null

  /** `extras`: what the outline adds to an envelope, from a payload (`outlineExtras`); used only when events are applied. */
  constructor(load: () => Promise<OutlineRead>, readEnvelopes: (ids: string[]) => Promise<(EntityEnvelope | null)[]>, principal: string | null,
    extras: (typeId: string, payload: Record<string, unknown>) => Partial<EntityEnvelope> = () => ({})) {
    this.load = load
    this.readEnvelopes = readEnvelopes
    this.principal = principal
    this.extras = extras
  }

  /** Monotonic counter: bumps on every applied change (for whole-tree subscribers). */
  snapshot = (): number => this.version
  isLoaded(): boolean { return this.loaded }

  /** A readable entity (path nodes are not: see `node`). */
  get(id: string): EntityEnvelope | undefined { const e = this.entities.get(id); return e?.path_only ? undefined : e }
  /** Any entry of the outline, a path node too (the trees). */
  node(id: string): EntityEnvelope | undefined { return this.entities.get(id) }
  all(): EntityEnvelope[] { return [...this.entities.values()].filter((e) => !e.path_only) }
  /** Alive readable children of `parentId` in sibling order. */
  childrenOf(parentId: string): EntityEnvelope[] {
    return this.treeChildrenOf(parentId).filter((e) => !e.path_only)
  }
  /** Alive children of `parentId` in sibling order, path nodes included: what the trees draw (canvas picker, object
   * tree), a path node as a row that only folds. */
  treeChildrenOf(parentId: string): EntityEnvelope[] {
    const ids = this.children.get(parentId)
    if (!ids) return []
    const out: EntityEnvelope[] = []
    for (const id of ids) { const e = this.entities.get(id); if (e && !e.deleted) out.push(e) }
    return out.sort(compareSiblings)
  }
  /** Every alive descendant of `id`, depth first. */
  descendants(id: string): EntityEnvelope[] {
    const out: EntityEnvelope[] = []
    const walk = (parent: string) => { for (const child of this.childrenOf(parent)) { out.push(child); walk(child.entity_id) } }
    walk(id)
    return out
  }
  /** Path of ancestor ids from the entity up to the root (entity first). */
  ancestors(id: string): string[] {
    const out: string[] = []
    let cur: string | undefined = id
    for (let i = 0; cur && i < 4096; i++) { out.push(cur); cur = this.entities.get(cur)?.parent_id }
    return out
  }

  subscribeEntity(id: string, listener: Listener): () => void {
    let set = this.entityListeners.get(id)
    if (!set) { set = new Set(); this.entityListeners.set(id, set) }
    set.add(listener)
    return () => { set?.delete(listener); if (set && set.size === 0) this.entityListeners.delete(id) }
  }

  private notifyEntity(id: string) {
    const set = this.entityListeners.get(id)
    if (set) for (const listener of [...set]) listener()
  }

  private bump(ids: Iterable<string>) {
    this.version += 1
    for (const id of ids) this.notifyEntity(id)
    this.emitter.emit()
  }

  private link(entity: EntityEnvelope) {
    if (!entity.parent_id) return
    let set = this.children.get(entity.parent_id)
    if (!set) { set = new Set(); this.children.set(entity.parent_id, set) }
    set.add(entity.entity_id)
  }
  private unlink(entity: EntityEnvelope) {
    if (!entity.parent_id) return
    this.children.get(entity.parent_id)?.delete(entity.entity_id)
  }

  /** Replace everything with a fresh read (initial load and the fallback), then apply what the read is too old for. A
   * path node comes with its place only: it is given the shape of an envelope that offers nothing. */
  async reload(): Promise<void> {
    const missed: CommitEvent[] = []
    this.missed.add(missed)
    let read: OutlineRead
    try { read = await this.load() } finally { this.missed.delete(missed) }
    const list = read.entities.map((entity) => (entity.path_only
      ? { ...entity, name: null, title: null, schema_version: 1, scope: 'shared', deleted: false, content_rev: 0, meta_rev: 0, life_rev: 0, write_policy: 'open' as const, capabilities: [] }
      : entity))
    const next = new Map<string, EntityEnvelope>()
    for (const entity of list) next.set(entity.entity_id, entity)
    const touched = new Set<string>([...this.entities.keys(), ...next.keys()])
    this.entities = next
    this.children = new Map()
    for (const entity of list) this.link(entity)
    this.loaded = true
    this.bump(touched)
    // a local change has the sequence number it was made at: at this one it may be in the read or not, and is applied again
    for (const event of missed) if (event.seq > read.head_seq || (event.local && event.seq === read.head_seq)) this.apply(event)
  }

  private scheduleReload() {
    if (this.reloadTimer !== null) return
    this.reloadTimer = window.setTimeout(() => {
      this.reloadTimer = null
      void this.reload().catch(() => { /* the next event or the caller's reload retries */ })
    }, 50)
  }

  /** Re-read the exact envelopes of entities that were patched optimistically (capabilities, lock holders…). */
  scheduleRefresh(ids: string[]) {
    for (const id of ids) this.toRefresh.add(id)
    if (this.refreshTimer !== null) return
    this.refreshTimer = window.setTimeout(() => {
      this.refreshTimer = null
      const ids = [...this.toRefresh]
      this.toRefresh.clear()
      void this.readEnvelopes(ids).then((read) => {
        const changed: string[] = []
        read.forEach((entity, index) => {
          const id = ids[index]
          if (!entity) return
          const current = this.entities.get(id)
          if (!current) return
          // a newer local view of the structure wins over a read that overlapped it (the revisions of a replica's own
          // changes can go down too, and its reads never overlap)
          if (!this.renumbered.delete(id) && (entity.struct_rev ?? 0) < (current.struct_rev ?? 0)) return
          // `doc.read` envelopes carry no outline extras: keep the known ones, refresh them from the payload when it is there
          const payload = (entity as { content?: { payload?: Record<string, unknown> } }).content?.payload
          const merged: EntityEnvelope = { ...current, placement: undefined, ...entity, ...(payload ? { ...CLEARED, ...this.extras(entity.type_id, payload) } : {}) }
          delete (merged as { content?: unknown }).content
          delete (merged as { head_seq?: unknown }).head_seq
          delete (merged as { ok?: unknown }).ok
          this.unlink(current)
          this.entities.set(id, merged)
          this.link(merged)
          changed.push(id)
        })
        if (changed.length > 0) this.bump(changed)
      }).catch(() => undefined)
    }, 80)
  }

  private patch(id: string, update: Partial<EntityEnvelope>): boolean {
    const current = this.entities.get(id)
    if (!current) return false
    const next = { ...current, ...update }
    if (next.parent_id !== current.parent_id) { this.unlink(current); this.link(next) }
    this.entities.set(id, next)
    return true
  }

  /** The capabilities of an entity this event created, until its envelope is read back: the parent's, and on the
   * caller's own writing with `comment` what the backend adds (`entity_caps`, 公开链接便签) — an annotation is
   * edited and deleted, a note Block shown with it in the same commit is also moved. */
  private createdCapabilities(event: CommitEvent, op: NonNullable<CommitEvent['ops']>[number], inherited: Capability[]): Capability[] {
    if (!this.principal || event.author !== this.principal || !inherited.includes('comment')) return inherited
    const payload = (op.payload as Record<string, unknown> | undefined) ?? {}
    const sourceId = (payload.source_ref as { entity_id?: string } | undefined)?.entity_id
    const extra: Capability[] = op.type_id === 'buckyos.annotation' ? ['update', 'delete']
      : op.type_id === 'buckyos.cell' && (payload.view as { type?: string } | undefined)?.type === 'note'
        && (event.ops ?? []).some((other) => other.op === 'entity.create' && other.entity_id === sourceId && other.type_id === 'buckyos.annotation') ? ['update', 'delete', 'structure']
        : []
    return [...new Set([...inherited, ...extra])]
  }

  /** Apply one change-stream event. Returns false when a full reload was scheduled instead. */
  applyEvent(event: CommitEvent): boolean {
    for (const list of this.missed) list.push(event)
    return this.apply(event)
  }

  private apply(event: CommitEvent): boolean {
    if (!this.loaded) return false
    if (event.reread) { this.scheduleReload(); return false }
    const touched = event.touched ?? []
    if (touched.length === 0) return true
    const ops = event.ops ?? []
    const opsFor = (id: string) => ops.filter((op) => op.entity_id === id)
    const remote = event.author !== undefined && event.author !== this.principal && !event.local
    const changed = new Set<string>()
    const refresh: string[] = []
    let reload = false
    for (const item of touched) {
      const id = item.entity_id
      // a path node this reader now hears of: what it may read has changed, read the outline again
      if (this.entities.get(id)?.path_only) { reload = true; continue }
      switch (item.change) {
        case 'moved':
        case 'placed': {
          const op = opsFor(id).find((candidate) => candidate.op === 'tree.move' || candidate.op === 'tree.place')
          if (!op) { reload = true; break }
          const update: Partial<EntityEnvelope> = { struct_rev: item.rev }
          if (op.op === 'tree.move') {
            if ('slot' in op) update.slot = typeof op.slot === 'string' ? op.slot : null
            update.parent_id = op.new_parent_id as string; update.order_key = op.order_key as string; update.placement = (op.placement as StoredPlacement | null | undefined) ?? undefined
            // into a folder this outline does not hold (nor as a path node, nor made by this event): only a read places it
            const into = update.parent_id
            if (!this.entities.has(into) && !ops.some((candidate) => candidate.op === 'entity.create' && candidate.entity_id === into)) { reload = true; break }
          }
          else {
            if (typeof op.order_key === 'string') update.order_key = op.order_key
            if ('placement' in op) update.placement = (op.placement as StoredPlacement | null) ?? undefined
          }
          if (!this.patch(id, update)) { reload = true; break }
          changed.add(id)
          if (remote) this.onRemoteLayoutChange?.(id, event.author ?? null, update.placement)
          break
        }
        case 'created': {
          if (this.entities.has(id)) { refresh.push(id); changed.add(id); break }
          const op = opsFor(id).find((candidate) => candidate.op === 'entity.create')
          const parent = op ? this.entities.get(op.parent_id as string) : undefined
          if (!op || !parent) { reload = true; break }
          const payload = (op.payload as Record<string, unknown> | undefined) ?? {}
          const entity: EntityEnvelope = {
            entity_id: id, type_id: op.type_id as string, schema_version: (op.schema_version as number | undefined) ?? 1,
            name: (op.name as string | undefined) ?? null, parent_id: op.parent_id as string, order_key: op.order_key as string,
            placement: (op.placement as StoredPlacement | undefined) ?? undefined, scope: (op.scope as string | undefined) === 'personal' ? 'personal' : 'shared', deleted: false,
            content_rev: item.rev, meta_rev: item.rev, life_rev: item.rev, struct_rev: item.rev, write_policy: 'open',
            capabilities: this.createdCapabilities(event, op, parent.capabilities), ...this.extras(op.type_id as string, payload),
          }
          this.entities.set(id, entity)
          this.link(entity)
          changed.add(id)
          refresh.push(id)
          break
        }
        case 'deleted': {
          const current = this.entities.get(id)
          if (current) { this.unlink(current); this.entities.delete(id); changed.add(id) }
          break
        }
        case 'restored':
          reload = true
          break
        case 'renamed': {
          const op = opsFor(id).find((candidate) => candidate.op === 'entity.rename' || candidate.op === 'entity.set_write_policy')
          // the service named it after its new title: read the name
          if (!op) { if (this.entities.has(id)) refresh.push(id); else reload = true; break }
          const update: Partial<EntityEnvelope> = { meta_rev: item.rev }
          if (op.op === 'entity.rename') update.name = (op.name as string | null) ?? null
          else update.write_policy = op.policy as 'open' | 'lock_required'
          // `null` gives the name back to the rule: the service chose it, read it back (canvas folders, PRD Q5)
          if (op.op === 'entity.rename' && op.name === null) refresh.push(id)
          if (!this.patch(id, update)) { reload = true; break }
          changed.add(id)
          break
        }
        case 'derived': {
          const op = opsFor(id).find((candidate) => candidate.op === 'entity.set_derived')
          if (!this.patch(id, { meta_rev: item.rev, derived: (op?.derived as EntityEnvelope['derived']) ?? null })) break
          changed.add(id)
          break
        }
        case 'renumbered':
          // a clone names no entity: its copies are found by reading
          if (!this.entities.has(id)) { reload = true; break }
          this.renumbered.add(id)
          refresh.push(id)
          break
        default: {
          // a submission taken back: what it had written is not in the event
          if (event.local && item.change === 'view' && opsFor(id).length === 0) { reload = true; break }
          // content changes: bump the version and refresh outline extras touched by keyed writes
          const current = this.entities.get(id)
          if (!current) break
          const update: Partial<EntityEnvelope> = { content_rev: Math.max(current.content_rev, item.rev) }
          const keyed = opsFor(id).filter((candidate) => candidate.op === 'entity.set_keys' || candidate.op === 'entity.unset_keys' || candidate.op === 'entity.set_props')
          if (keyed.length > 0) {
            const payload: Record<string, unknown> = {}
            let touchedExtras = false
            // per-property writes (扩展控件 P2, Q28) change the properties they name: merged over what is known below
            const props: { key: string; props: Record<string, unknown> }[] = []
            for (const op of keyed) {
              if (op.op === 'entity.set_props') { touchedExtras = true; props.push({ key: op.key as string, props: (op.props as Record<string, unknown> | undefined) ?? {} }); continue }
              for (const key of (op.keys as { key: string; value?: unknown }[] | undefined) ?? []) {
                if (PROJECTED.has(key.key)) touchedExtras = true
                if (op.op === 'entity.set_keys') payload[key.key] = key.value
              }
            }
            if (touchedExtras) {
              // the ops carry only the changed keys: over what is known of the others
              const known = knownPayload(current)
              for (const op of keyed) if (op.op === 'entity.unset_keys') for (const key of (op.keys as { key: string }[] | undefined) ?? []) delete known[key.key]
              const merged: Record<string, unknown> = { ...known, ...payload }
              for (const { key, props: changed } of props) {
                const next: Record<string, unknown> = { ...((merged[key] as Record<string, unknown> | undefined) ?? {}) }
                for (const [name, value] of Object.entries(changed)) { if (value === null) delete next[name]; else next[name] = value }
                merged[key] = Object.keys(next).length > 0 ? next : undefined
              }
              Object.assign(update, CLEARED, this.extras(current.type_id, merged))
            }
          }
          this.patch(id, update)
          changed.add(id)
        }
      }
    }
    if (reload) { console.debug('[aiworkspace] outline: event not interpretable, reloading', event.seq, touched.map((t) => `${t.entity_id}:${t.change}`).join(',')); this.scheduleReload(); return false }
    if (refresh.length > 0) this.scheduleRefresh(refresh)
    if (changed.size > 0) this.bump(changed)
    return true
  }

  /** What annotations are anchored to. */
  annotationTargets(): ReadonlySet<string> {
    if (this.targets?.version !== this.version) {
      const ids = new Set<string>()
      for (const entity of this.entities.values()) if (entity.type_id === 'buckyos.annotation' && entity.target_id) ids.add(entity.target_id)
      this.targets = { version: this.version, ids }
    }
    return this.targets.ids
  }

  /** Who holds the locks now (not part of the change stream). Returns the entities whose holder changed. */
  setLockHolders(locks: LockInfo[]): string[] {
    const held = new Map(locks.map((lock) => [lock.entity_id, lock]))
    const who = (lock: LockHolder | LockInfo | null | undefined) => (lock ? `${lock.principal} ${lock.session_id ?? ''} ${lock.acquired_at ?? ''}` : '')
    const changed: string[] = []
    for (const entity of this.entities.values()) {
      if (entity.write_policy !== 'lock_required') continue
      const lock = held.get(entity.entity_id)
      if (who(lock) === who(entity.lock_holder)) continue
      this.entities.set(entity.entity_id, { ...entity, lock_holder: lock ? { principal: lock.principal, session_id: lock.session_id, acquired_at: lock.acquired_at, expires_at: lock.expires_at, lock_id: lock.lock_id } : null })
      changed.push(entity.entity_id)
    }
    if (changed.length > 0) this.bump(changed)
    return changed
  }

  /** Apply a local optimistic patch (e.g. an accepted move before the stream brings it back): nothing is persisted here. */
  patchLocal(id: string, update: Partial<EntityEnvelope>) {
    if (this.patch(id, update)) this.bump([id])
  }

  dispose() {
    if (this.reloadTimer !== null) window.clearTimeout(this.reloadTimer)
    if (this.refreshTimer !== null) window.clearTimeout(this.refreshTimer)
    this.entityListeners.clear()
  }
}
