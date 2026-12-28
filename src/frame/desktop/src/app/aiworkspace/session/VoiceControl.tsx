/* The voice controls of a room (多人发言 TODO §4.8): speaking — the three modes (auto, push to talk, mute) with the
 * microphone's level and whether it is sending, "talk", the request to speak — and listening, apart. On a phone they
 * fold into one button (C10: phones are listeners first, §2 裁决 4); the request and "talk" stay outside it. */

import { Hand, Mic, MicOff, Radio, Volume2, VolumeX } from 'lucide-react'
import { usePopover } from '../ui/shell/popover'
import { useAiwsText } from '../useAiwsText'
import type { SpeakMode } from './types'
import type { VoiceUi } from './useVoice'
import { VOICE_MODE_KEY, VOICE_MODE_TITLE_KEY } from './labels'

const MODES: SpeakMode[] = ['auto', 'manual', 'mute']

function touchScreen(): boolean {
  return typeof window.matchMedia === 'function' && window.matchMedia('(pointer: coarse)').matches
}

/** The switch of the presenter's voice, the modes and the level. */
function Speak({ voice, toggle, compact }: { voice: VoiceUi; toggle?: boolean; compact: boolean }) {
  const { t } = useAiwsText()
  const { v } = voice
  return (
    <>
      {toggle && (
        <button type="button" className="aiws-tool" aria-label={voice.connected ? t('aiworkspace.session.voice.stop') : t('aiworkspace.session.voice.start')} title={voice.connected ? t('aiworkspace.session.voice.stop') : t('aiworkspace.session.voice.start')} aria-pressed={voice.connected}
          data-testid="aiws-session-voice" disabled={v.state === 'connecting'} onClick={() => { void (voice.connected ? voice.disconnect() : voice.connect()) }}>
          {voice.connected ? <Radio size={18} /> : <MicOff size={18} />}
        </button>
      )}
      {voice.connected && v.sending && (
        <span className={`aiws-session-voice-modes${compact ? ' is-compact' : ''}`} role="radiogroup" aria-label={t('aiworkspace.session.voice.controls')} data-testid="aiws-session-voice-modes" data-mode={v.mode}>
          {MODES.map((m) => (
            <button key={m} type="button" role="radio" className={`aiws-tool aiws-tool-text${v.mode === m ? ' is-on' : ''}`} aria-checked={v.mode === m} title={t(VOICE_MODE_TITLE_KEY[m])}
              data-testid={`aiws-session-voice-mode-${m}`} onClick={() => voice.setMode(m)}>
              {m === 'auto' ? <Mic size={15} /> : m === 'manual' ? <Hand size={15} /> : <MicOff size={15} />}<span className={compact ? 'aiws-sr-only' : undefined}>{t(VOICE_MODE_KEY[m])}</span>
            </button>
          ))}
        </span>
      )}
      {voice.connected && v.sending && v.mic && (
        <span className={`aiws-session-voice-level${v.transmitting && v.open ? ' is-sending' : ''}`} role="meter" aria-label={t('aiworkspace.session.voice.level')} aria-valuemin={0} aria-valuemax={1} aria-valuenow={v.level}
          title={v.transmitting && v.open ? t('aiworkspace.session.voice.sending') : undefined} data-testid="aiws-session-voice-level" data-open={v.open ? 'true' : 'false'} data-sending={v.transmitting ? 'true' : 'false'}>
          <span style={{ width: `${Math.round(v.level * 100)}%` }} />
        </span>
      )}
    </>
  )
}

/** "Talk" while held, or the request to speak: what a listener reaches for, never folded away. */
export function VoiceAsk({ voice, interact, short = false }: { voice: VoiceUi; interact: boolean; short?: boolean }) {
  const { t } = useAiwsText()
  const { v } = voice
  if (!voice.available) return null
  if (voice.connected && v.sending && v.mode === 'manual' && v.mic) {
    const label = touchScreen() ? t('aiworkspace.session.voice.talkHold') : t('aiworkspace.session.voice.talk')
    return (
      <button type="button" className={`aiws-tool aiws-tool-text aiws-session-voice-talk${v.open ? ' is-on' : ''}`} aria-label={label} data-testid="aiws-session-voice-talk"
        onPointerDown={(e) => { e.currentTarget.setPointerCapture?.(e.pointerId); voice.talk(true) }} onPointerUp={() => voice.talk(false)} onPointerCancel={() => voice.talk(false)}
        onContextMenu={(e) => e.preventDefault()}>
        <Mic size={16} aria-hidden="true" />{!short && <span>{label}</span>}
      </button>
    )
  }
  if (!voice.connected || voice.allowed || !interact) return null
  return (
    <button type="button" className={`aiws-tool aiws-tool-text aiws-session-voice-ask${voice.requested ? ' is-on' : ''}`} aria-pressed={voice.requested} aria-label={t('aiworkspace.session.voice.request')} data-testid="aiws-session-voice-request"
      title={voice.requested ? t('aiworkspace.session.voice.requested') : t('aiworkspace.session.voice.request')} onClick={() => voice.request(!voice.requested)}>
      <Hand size={16} aria-hidden="true" />{!short && <span>{voice.requested ? t('aiworkspace.session.voice.requestedShort') : t('aiworkspace.session.voice.request')}</span>}
    </button>
  )
}

export function VoiceListen({ voice }: { voice: VoiceUi }) {
  const { t } = useAiwsText()
  if (!voice.available || !voice.connected) return null
  return (
    <button type="button" className="aiws-tool" aria-label={voice.listenMuted ? t('aiworkspace.session.voice.unmute') : t('aiworkspace.session.voice.mute')} title={voice.listenMuted ? t('aiworkspace.session.voice.unmute') : t('aiworkspace.session.voice.mute')} aria-pressed={voice.listenMuted}
      data-testid="aiws-session-listen" onClick={() => voice.setListenMuted(!voice.listenMuted)}>{voice.listenMuted ? <VolumeX size={18} /> : <Volume2 size={18} />}</button>
  )
}

/** The speaking part where there is room for it (the listening switch goes elsewhere), or everything folded into one
 * button that opens it above the bar. */
export function VoiceControl({ voice, toggle, fold, compact }: { voice: VoiceUi; toggle?: boolean; fold: boolean; compact: boolean }) {
  const { t } = useAiwsText()
  const { open, toggle: flip, bindAnchor, bindTrigger } = usePopover()
  const { v } = voice
  if (!voice.available) return null
  if (!fold) return <span className="aiws-session-voice" data-testid="aiws-session-voice-control"><Speak voice={voice} toggle={toggle} compact={compact} /></span>
  const icon = !voice.connected ? <MicOff size={18} /> : v.sending && v.mode !== 'mute' ? <Mic size={18} /> : voice.listenMuted ? <VolumeX size={18} /> : <Volume2 size={18} />
  return (
    <span ref={bindAnchor} className="aiws-session-voice is-folded" data-testid="aiws-session-voice-control">
      <button ref={bindTrigger} type="button" className={`aiws-tool${v.transmitting && v.open ? ' is-on' : ''}`} aria-label={t('aiworkspace.session.voice.controls')} title={t('aiworkspace.session.voice.controls')} aria-expanded={open} data-testid="aiws-session-voice-menu"
        onClick={flip}>{icon}</button>
      {open && <span className="aiws-session-voice-pop aiws-live-float" role="group" aria-label={t('aiworkspace.session.voice.controls')} data-testid="aiws-session-voice-pop"><Speak voice={voice} toggle={toggle} compact={false} /><VoiceListen voice={voice} /></span>}
    </span>
  )
}

/** What the voice has to say (a right given or taken, a refused microphone, a full mix) and the click that lets held
 * audio run. */
export function VoiceNotes({ voice }: { voice: VoiceUi }) {
  const { t } = useAiwsText()
  const lines = [voice.notice, voice.problem, voice.crowded ? t('aiworkspace.session.voice.crowded', { max: voice.maxSpeakers }) : null].filter((x): x is string => !!x)
  if (lines.length === 0 && !voice.v.suspended) return null
  const down = voice.problem !== null && (voice.v.state === 'idle' || voice.v.state === 'lost')
  return (
    <div className="aiws-live-float aiws-session-voice-note" role="status" data-testid="aiws-session-voice-note">
      {lines.map((l, i) => <span key={i}>{l}</span>)}
      {down && <button type="button" data-testid="aiws-session-voice-again" onClick={() => { void voice.connect() }}>{t('aiworkspace.session.voice.start')}</button>}
      <button type="button" data-testid="aiws-session-voice-ok" onClick={voice.dismiss}>{voice.v.suspended ? t('aiworkspace.session.voice.resume') : t('aiworkspace.session.voice.ok')}</button>
    </div>
  )
}
