/* Who came in and who is here now, for those who manage the room (§5.4; 多人发言 §4.8): the list loads when people come
 * in and after a reconnection, the rest — here or gone, the right to speak, their mode, a raised hand — follows the
 * time line. The members tab, the raised hands and the count on the top bar read the same. */

import { useCallback, useEffect, useMemo, useState } from 'react'
import { describeError } from '../api/session'
import type { SessionChannel, Welcome } from './channel'
import { useChannelStatus } from './context'
import type { RoomSnapshot } from './room'
import type { SessionParticipant, SpeakPolicy } from './types'

const LOAD_MS = 300

export interface RoomSpeak { speak: SpeakPolicy; speak_mode: 'auto' | 'manual' }

export interface People {
  /** Everyone but the presenter. */
  list: SessionParticipant[]
  joined: number
  here: SessionParticipant[]
  room: RoomSpeak
  setRoom: (patch: Partial<RoomSpeak>) => Promise<string | null>
  online: (p: SessionParticipant) => boolean
  speaks: (p: SessionParticipant) => boolean
  asks: (p: SessionParticipant) => boolean
  /** Raised hands, first come first: one per person, who is here and may not speak yet. */
  hands: { principal: string; name: string }[]
  /** A manager's decision for one person; what went wrong, or null. */
  allow: (principal: string, value: boolean) => Promise<string | null>
  muteAll: () => Promise<string | null>
}

export function usePeople(channel: SessionChannel, snap: RoomSnapshot, welcome: Welcome): People {
  const [people, setPeople] = useState<SessionParticipant[]>([])
  const [room, setRoomState] = useState<RoomSpeak>({ speak: welcome.session.speak ?? 'granted', speak_mode: welcome.session.speak_mode ?? 'manual' })
  // a switch flipped shows at once, until the time line says how it came out
  const [pending, setPending] = useState<{ principal: string; allow: boolean; voices: RoomSnapshot['voices'] } | null>(null)
  const status = useChannelStatus(channel)
  const here = Object.entries(snap.presence).filter(([, p]) => p.online).map(([who]) => who).sort().join(' ')
  useEffect(() => {
    if (status === 'connecting') return
    let alive = true
    const timer = window.setTimeout(() => {
      channel.call<{ participants?: SessionParticipant[]; speak?: SpeakPolicy; speak_mode?: 'auto' | 'manual' }>('session.get', {}).then((r) => {
        if (!alive) return
        setPeople(r.participants ?? [])
        setRoomState({ speak: r.speak ?? 'granted', speak_mode: r.speak_mode ?? 'manual' })
      }, () => undefined)
    }, LOAD_MS)
    return () => { alive = false; window.clearTimeout(timer) }
  }, [channel, here, status])

  const { presence, voices } = snap
  const online = useCallback((p: SessionParticipant) => presence[p.principal]?.online ?? p.online, [presence])
  const speaks = useCallback((p: SessionParticipant) => (pending?.principal === p.principal && pending.voices === voices ? pending.allow : voices[p.principal]?.allow ?? p.speak), [pending, voices])
  const asks = useCallback((p: SessionParticipant) => !speaks(p) && (voices[p.principal]?.request ?? p.request), [speaks, voices])
  const voiced = welcome.session.voice
  const hands = useMemo(() => {
    if (!voiced) return []
    const known = new Map(people.map((p) => [p.principal, p]))
    const out: { principal: string; name: string; seq: number }[] = []
    for (const who of new Set([...people.filter((p) => p.request).map((p) => p.principal), ...Object.keys(voices)])) {
      const p = known.get(who)
      const v = voices[who]
      if (!(v?.request ?? p?.request) || (v?.allow ?? p?.speak) || !(presence[who]?.online ?? p?.online ?? true)) continue
      out.push({ principal: who, name: v?.name || p?.name || presence[who]?.name || who, seq: v?.requestSeq ?? 0 })
    }
    return out.sort((a, b) => a.seq - b.seq)
  }, [voiced, people, voices, presence])

  const call = useCallback((method: string, params: Record<string, unknown>) => channel.call(method, params).then(() => null, (e: unknown) => describeError(e)), [channel])
  const allow = useCallback(async (principal: string, value: boolean) => {
    setPending({ principal, allow: value, voices })
    const failed = await call('session.voice', { op: 'allow', principal, allow: value })
    if (failed) setPending(null)
    return failed
  }, [call, voices])
  const setRoom = useCallback(async (patch: Partial<RoomSpeak>) => {
    const before = room
    setRoomState({ ...room, ...patch })
    const failed = await call('session.set_access', patch)
    if (failed) setRoomState(before)
    return failed
  }, [call, room])
  const muteAll = useCallback(() => call('session.voice', { op: 'mute_all' }), [call])

  const audience = people.filter((p) => p.role === 'audience')
  return { list: people.filter((p) => p.role !== 'presenter'), joined: audience.length, here: audience.filter(online), room, setRoom, online, speaks, asks, hands, allow, muteAll }
}
