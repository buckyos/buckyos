/* What a terminal knows of a running session, from the channel's timeline (第四期规划 §5.1, §6): the confirmed stage,
 * the presenter's pointer and free camera, the reactions — those flying over the stage and the latest of the class —
 * the presence the presenter sees, the active control terminal. An external store for React (`subscribe` / `snapshot`). */

import type { SessionChannel, Welcome } from './channel'
import type { MediaState, SessionEvent, SessionInfo, SessionStage, SpeakMode } from './types'

/** One person's speaking as the voice track says it (多人发言 §4.6): the right (`voice.allow`; the participant reads
 * only their own, the managers everyone's), the mode they picked, a request to speak. */
export interface VoicePerson { allow?: boolean; startMode?: 'auto' | 'manual'; mode?: SpeakMode; request?: boolean; requestSeq?: number; name?: string }

export interface FlyingReaction { id: number; kind: 'feedback' | 'danmaku'; text: string; symbol?: string; name?: string; x?: number; y?: number; surfaceId?: string; at: number }

/** One reaction of the class as the time line keeps it (`seq` orders it and tells the new ones from the read ones). */
export interface RoomReaction { seq: number; t: number; kind: 'feedback' | 'danmaku'; text: string; symbol?: string; name?: string; own: boolean }

export interface RoomSnapshot {
  state: SessionInfo['state']
  stage: SessionStage
  /** The presenter's pointer in stage coordinates (0…1), null when it is off. */
  pointer: { x: number; y: number } | null
  /** The presenter's free camera: a world rect of a Surface, with a number per sample. */
  camera: { surfaceId: string; rect: { x: number; y: number; w: number; h: number }; nonce: number } | null
  reactions: FlyingReaction[]
  /** The latest reactions of the class, oldest first, and how often each symbol came since it started. */
  log: RoomReaction[]
  counts: Record<string, number>
  presence: Record<string, { name: string; online: boolean }>
  controller: string | null
  /** The last voice event (start / stop) and whether a recording is under way. */
  voice: 'on' | 'off'
  voices: Record<string, VoicePerson>
  /** Who is speaking now (`voice.speaking`): principal → name (empty when the room shows no names). */
  speaking: Record<string, string>
  /** The event that last muted everyone (Q7), 0 for none. */
  muteAll: number
  lastCommitSeq: number
}

/** The voice track's part of a snapshot after `e` (a live room and the replay alike). */
export function applyVoice(snap: Pick<RoomSnapshot, 'voices' | 'speaking' | 'muteAll'>, e: SessionEvent): Pick<RoomSnapshot, 'voices' | 'speaking' | 'muteAll'> | null {
  if (!e.type.startsWith('voice.') && e.type !== 'session.end') return null
  const d = (e.data ?? {}) as Record<string, unknown>
  const who = typeof d.principal === 'string' ? d.principal : ''
  const person = (patch: VoicePerson) => ({ voices: { ...snap.voices, [who]: { ...snap.voices[who], ...patch } }, speaking: snap.speaking, muteAll: snap.muteAll })
  switch (e.type) {
    case 'voice.allow':
      // a manager's decision answers the request either way
      return person({ allow: d.allow === true, startMode: d.speak_mode === 'auto' ? 'auto' : 'manual', request: false, ...(typeof d.name === 'string' ? { name: d.name } : {}) })
    case 'voice.mode':
      return person({ mode: d.mode === 'auto' || d.mode === 'manual' ? d.mode : 'mute' })
    case 'voice.request':
      return person({ request: d.on === true, requestSeq: e.seq, ...(typeof d.name === 'string' ? { name: d.name } : {}) })
    case 'voice.speaking': {
      const speaking = { ...snap.speaking }
      if (d.on === true) speaking[who] = typeof d.name === 'string' ? d.name : ''
      else delete speaking[who]
      return { ...snap, speaking }
    }
    case 'voice.mute_all':
      return { ...snap, muteAll: e.seq }
    case 'voice.stop':
    case 'session.end':
      return { ...snap, speaking: {} }
    default:
      return null
  }
}

export const REACTION_MS = 6000
const LOG_MAX = 200

export const EMPTY_ROOM: Pick<RoomSnapshot, 'log' | 'counts'> = { log: [], counts: {} }

export class RoomModel {
  private snap: RoomSnapshot
  private readonly listeners = new Set<() => void>()
  private sweeper = 0
  private channel: SessionChannel | null = null
  private welcome: Welcome | null = null

  constructor(info: SessionInfo, controller: string | null) {
    this.snap = { state: info.state, stage: info.stage ?? {}, pointer: null, camera: null, reactions: [], ...EMPTY_ROOM, presence: {}, controller, voice: 'off', voices: {}, speaking: {}, muteAll: 0, lastCommitSeq: 0 }
  }

  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => { this.listeners.delete(listener) }
  }
  snapshot = (): RoomSnapshot => this.snap

  private set(patch: Partial<RoomSnapshot>) {
    this.snap = { ...this.snap, ...patch }
    for (const l of [...this.listeners]) l()
  }

  attach(channel: SessionChannel): () => void {
    this.channel = channel
    this.welcome = channel.welcome
    const offEvent = channel.onEvent((e) => this.apply(e))
    const offControl = channel.onControl((controller) => this.set({ controller, pointer: null }))
    // back after a disconnection: who controls and what is on stage may have changed meanwhile
    const offStatus = channel.onStatus(() => {
      const w = channel.welcome
      if (channel.status !== 'open' || !w || w === this.welcome) return
      this.welcome = w
      const stage = w.session.stage
      this.set({ state: w.session.state, controller: w.controller, ...(stage && this.newer(stage) ? { stage } : {}) })
    })
    this.sweeper = window.setInterval(() => {
      const now = performance.now()
      if (this.snap.reactions.some((r) => now - r.at > REACTION_MS)) this.set({ reactions: this.snap.reactions.filter((r) => now - r.at <= REACTION_MS) })
    }, 1000)
    return () => { offEvent(); offControl(); offStatus(); window.clearInterval(this.sweeper) }
  }

  /** Not older than what is on stage: an answer overtakes its event, and a new arrival reads the old ones again. */
  private newer(stage: SessionStage): boolean {
    const now = this.snap.stage
    const step = (stage.nonce ?? 0) - (now.nonce ?? 0)
    return step > 0 || (step === 0 && (stage.updated_ms ?? 0) >= (now.updated_ms ?? 0))
  }

  /** The stage as the presenter's own command confirmed it (the event follows, the answer is faster). */
  confirm(stage: SessionStage) {
    if (this.newer(stage)) this.set({ stage, ...(stage.free ? {} : { camera: null }) })
  }

  setState(state: SessionInfo['state']) { this.set({ state }) }

  media(entityId: string): MediaState | undefined {
    return this.snap.stage.media?.[entityId]
  }

  apply(e: SessionEvent) {
    const d = e.data as Record<string, unknown>
    const voice = applyVoice(this.snap, e)
    if (voice) this.set(voice)
    switch (e.type) {
      case 'session.start':
        this.set({ state: 'live', ...(d.stage && this.newer(d.stage as SessionStage) ? { stage: d.stage as SessionStage } : {}) })
        break
      case 'session.end':
        this.set({ state: 'ended', pointer: null })
        break
      case 'stage':
      case 'media.state': {
        const stage = d.stage as SessionStage | undefined
        if (stage) this.set({ ...(this.newer(stage) ? { stage } : {}), ...(stage.free ? {} : { camera: null }) })
        break
      }
      case 'sample.pointer':
        this.set({ pointer: d && typeof d.x === 'number' && typeof d.y === 'number' ? { x: d.x, y: d.y } : null })
        break
      case 'sample.camera': {
        const rect = d.rect as { x: number; y: number; w: number; h: number } | undefined
        if (typeof d.surface_id === 'string' && rect) this.set({ camera: { surfaceId: d.surface_id, rect, nonce: (this.snap.camera?.nonce ?? 0) + 1 } })
        break
      }
      case 'reaction': {
        const age = Math.max(0, (this.channel?.tRel() ?? e.t_rel_ms) - e.t_rel_ms)
        const said = { kind: d.kind === 'danmaku' ? 'danmaku' as const : 'feedback' as const, text: String(d.text ?? ''), symbol: typeof d.symbol === 'string' ? d.symbol : undefined, name: typeof d.name === 'string' ? d.name : undefined }
        const r: FlyingReaction = { id: e.seq, ...said, x: typeof d.x === 'number' ? d.x : undefined, y: typeof d.y === 'number' ? d.y : undefined,
                                    surfaceId: typeof d.surface_id === 'string' ? d.surface_id : undefined, at: performance.now() - age }
        this.set({
          log: [...this.snap.log.slice(1 - LOG_MAX), { seq: e.seq, t: e.t_rel_ms, ...said, own: !!e.actor && e.actor === this.welcome?.principal }],
          ...(said.symbol ? { counts: { ...this.snap.counts, [said.symbol]: (this.snap.counts[said.symbol] ?? 0) + 1 } } : {}),
          ...(age < REACTION_MS ? { reactions: [...this.snap.reactions.slice(-60), r] } : {}),
        })
        break
      }
      case 'presence.join':
      case 'presence.leave': {
        const who = String(d.principal ?? e.actor ?? '')
        if (who) this.set({ presence: { ...this.snap.presence, [who]: { name: String(d.name ?? who), online: e.type === 'presence.join' } } })
        break
      }
      case 'control':
        this.set({ controller: (d.controller as string | null) ?? null, pointer: null })
        break
      case 'voice.start':
        this.set({ voice: 'on' })
        break
      case 'voice.stop':
        this.set({ voice: 'off' })
        break
      case 'commit':
        this.set({ lastCommitSeq: Math.max(this.snap.lastCommitSeq, e.commit_seq ?? 0) })
        break
    }
  }
}
