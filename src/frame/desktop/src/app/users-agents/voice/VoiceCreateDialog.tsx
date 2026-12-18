/* ── New personal voice: read the passage aloud (up to 30 seconds), or a Zone audio file with its transcript ── */

import { useEffect, useRef, useState } from 'react'
import {
  Alert, Button, Checkbox, Dialog, DialogActions, DialogContent, DialogTitle, FormControlLabel, LinearProgress, MenuItem, TextField,
} from '@mui/material'
import { FileAudio, Mic, RotateCcw, Square } from 'lucide-react'
import { AudioError, deleteRecording, getRecording, onRecordingState, startRecording, stopRecording } from 'buckyos'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useI18n } from '../../../i18n/provider'
import { usePickFiles } from '../../../sysdlg/select/pickFiles'
import type { LmModelEntry } from '../../ai-center/datamodel/local-models'
import {
  bytesToBase64, clock, isRecordingRefused, nextVoiceName, validVoiceName, VOICE_MAX_SECONDS, VOICE_NAME_MAX, VOICE_TEXT_MAX, type VoiceInfo,
} from '../datamodel/voice'
import { getVoiceApi } from './api'
import { toVoiceWav } from './audio'

type Source = 'record' | 'file'
interface Sample { wav: Uint8Array; seconds: number; url: string; fileName?: string }

const message = (error: unknown) => (error instanceof Error ? error.message : String(error))
const muted = { color: 'var(--cp-muted)' }
const AUDIO_ACCEPT = 'audio/*,.wav,.mp3,.m4a,.aac,.ogg,.oga,.opus,.flac,.webm'

export function VoiceCreateDialog({ models, voices, onClose, onCreated }: {
  /** Local TTS models, the larger first (`localTtsModels`). */
  models: LmModelEntry[]
  voices: VoiceInfo[]
  onClose: () => void
  onCreated: () => void
}) {
  const { t } = useI18n()
  const pickFiles = usePickFiles('users-agents.my-voice')
  const passage = t('usersAgents.voice.passage')
  const [source, setSource] = useState<Source>('record')
  const [sample, setSample] = useState<Sample | null>(null)
  const [recording, setRecording] = useState<{ startedAt: number; elapsed: number } | null>(null)
  const [converting, setConverting] = useState(false)
  const [transcript, setTranscript] = useState('')
  const [name, setName] = useState(() => nextVoiceName(t('usersAgents.voice.defaultName'), voices))
  const [model, setModel] = useState(models[0]?.exact_model ?? '')
  const [consent, setConsent] = useState(false)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)
  // The recording ran into the 30-second mark: the passage was probably not finished, and a transcript that does not
  // match the recording word for word makes the voice speak garbled or overlong audio. It is not saved.
  const [cutOff, setCutOff] = useState(false)
  // The system file picker is drawn in the window, under this dialog: step aside while it is open.
  const [picking, setPicking] = useState(false)
  const timers = useRef<{ tick?: number; stop?: number }>({})
  const recordingRef = useRef(false)
  const alive = useRef(true)

  const clearTimers = () => {
    window.clearInterval(timers.current.tick)
    window.clearTimeout(timers.current.stop)
    timers.current = {}
  }

  const replaceSample = (next: Sample | null) => setSample(next)

  useEffect(() => {
    alive.current = true
    return () => {
      alive.current = false
      clearTimers()
      if (recordingRef.current) {
        recordingRef.current = false
        void stopRecording().then((done) => deleteRecording(done.id)).catch(() => undefined)
      }
    }
  }, [])
  // The preview URL of a sample goes when the sample is replaced or the dialog closes.
  useEffect(() => () => { if (sample) URL.revokeObjectURL(sample.url) }, [sample])

  const audioErrorText = (failure: unknown) => {
    if (failure instanceof AudioError) {
      if (failure.code === 'denied') return t('usersAgents.voice.micDenied')
      if (failure.code === 'not_found') return t('usersAgents.voice.micMissing')
      if (failure.code === 'unsupported') return t('usersAgents.voice.micUnsupported')
      if (failure.code === 'busy') return t('usersAgents.voice.micBusy')
    }
    return t('usersAgents.voice.recordFailed', undefined, { reason: message(failure) })
  }

  /** The recording `id` is over: read it, drop the copy the recorder keeps, and turn it into the WAV. */
  const finish = async (id: string) => {
    setConverting(true)
    try {
      const done = await getRecording(id)
      void deleteRecording(id).catch(() => undefined)
      // A recording stopped at the 30-second mark may run a few milliseconds over; AICC refuses anything longer.
      const audio = await toVoiceWav(done.blob, VOICE_MAX_SECONDS)
      if (!alive.current) return
      replaceSample({ wav: audio.wav, seconds: Math.min(audio.seconds, VOICE_MAX_SECONDS), url: URL.createObjectURL(new Blob([audio.wav as BlobPart], { type: 'audio/wav' })) })
    } catch (failure) {
      if (alive.current) setError(t('usersAgents.voice.decodeFailed', undefined, { reason: message(failure) }))
    } finally {
      if (alive.current) setConverting(false)
    }
  }

  const stop = async (atLimit = false) => {
    if (!recordingRef.current) return
    recordingRef.current = false
    clearTimers()
    setRecording(null)
    setCutOff(atLimit)
    try {
      const done = await stopRecording()
      await finish(done.id)
    } catch (failure) {
      if (alive.current) setError(audioErrorText(failure))
    }
  }

  // The client can end a recording by itself (the system took the microphone): keep what was recorded.
  useEffect(() => onRecordingState((status) => {
    if (recordingRef.current && status.state === 'idle' && status.id) {
      recordingRef.current = false
      clearTimers()
      setRecording(null)
      void finish(status.id)
    }
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }), [])

  const record = async () => {
    setError(null)
    setCutOff(false)
    replaceSample(null)
    try {
      await startRecording({ channels: 1, title: t('usersAgents.voice.title') })
    } catch (failure) {
      setError(audioErrorText(failure))
      return
    }
    recordingRef.current = true
    const startedAt = Date.now()
    setRecording({ startedAt, elapsed: 0 })
    timers.current.tick = window.setInterval(() => setRecording((current) => (current ? { ...current, elapsed: (Date.now() - current.startedAt) / 1000 } : current)), 200)
    timers.current.stop = window.setTimeout(() => void stop(true), VOICE_MAX_SECONDS * 1000)
  }

  const chooseFile = async () => {
    setError(null)
    setPicking(true)
    let files: File[] | null = null
    try {
      files = await pickFiles({ accept: AUDIO_ACCEPT, title: t('usersAgents.voice.pickTitle') })
    } catch (failure) {
      setError(t('usersAgents.voice.decodeFailed', undefined, { reason: message(failure) }))
    } finally {
      setPicking(false)
    }
    const file = files?.[0]
    if (!file) return
    setConverting(true)
    try {
      const audio = await toVoiceWav(file)
      if (audio.seconds > VOICE_MAX_SECONDS) {
        setError(t('usersAgents.voice.fileTooLong', undefined, { seconds: Math.ceil(audio.seconds), max: VOICE_MAX_SECONDS }))
        return
      }
      setSource('file')
      setCutOff(false)
      replaceSample({ wav: audio.wav, seconds: audio.seconds, url: URL.createObjectURL(new Blob([audio.wav as BlobPart], { type: 'audio/wav' })), fileName: file.name })
    } catch (failure) {
      setError(t('usersAgents.voice.decodeFailed', undefined, { reason: message(failure) }))
    } finally {
      setConverting(false)
    }
  }

  const backToRecording = () => {
    setSource('record')
    replaceSample(null)
    setTranscript('')
    setError(null)
  }

  const text = source === 'record' ? passage : transcript.trim()
  const ready = !!sample && !(source === 'record' && cutOff) && !!model && consent && validVoiceName(name) && text.length > 0 && text.length <= VOICE_TEXT_MAX && !recording && !converting

  const save = async () => {
    if (!sample || !ready) return
    setSaving(true)
    setError(null)
    try {
      await getVoiceApi().create({
        exact_model: model,
        reference_audio: { kind: 'base64', mime: 'audio/wav', data_base64: bytesToBase64(sample.wav) },
        reference_text: text,
        name: name.trim(),
      })
      onCreated()
    } catch (failure) {
      const reason = message(failure)
      setError(isRecordingRefused(reason) ? t('usersAgents.voice.refused') : t('usersAgents.voice.saveFailed', undefined, { reason }))
      setSaving(false)
    }
  }

  const busy = saving || !!recording || converting
  const progress = recording ? Math.min(100, (recording.elapsed / VOICE_MAX_SECONDS) * 100) : 0

  return (
    <Dialog open={!picking} keepMounted onClose={busy ? undefined : onClose} fullWidth maxWidth="sm" aria-labelledby="self-voice-create-title"
      data-testid="self-voice-create">
      <DialogTitle id="self-voice-create-title">{t('usersAgents.voice.createTitle')}</DialogTitle>
      <DialogContent>
        <div className="space-y-4 pt-1">
          {source === 'record' ? (
            <>
              <p className="text-sm leading-6" style={{ color: 'var(--cp-text)' }}>{t('usersAgents.voice.readHint', undefined, { max: VOICE_MAX_SECONDS })}</p>
              <blockquote className="rounded-[14px] px-4 py-3 text-[15px] leading-7"
                style={{ background: 'var(--cp-surface-2)', color: 'var(--cp-text)' }} data-testid="self-voice-passage">
                {passage}
              </blockquote>
              <div className="flex flex-wrap items-center gap-3">
                {recording ? (
                  <Button variant="contained" color="error" startIcon={<Square size={14} />} onClick={() => void stop()} data-testid="self-voice-stop">
                    {t('usersAgents.voice.stop')}
                  </Button>
                ) : (
                  <Button variant={sample ? 'outlined' : 'contained'} startIcon={sample ? <RotateCcw size={14} /> : <Mic size={14} />} disabled={saving || converting}
                    onClick={() => void record()} data-testid="self-voice-record">
                    {sample ? t('usersAgents.voice.recordAgain') : t('usersAgents.voice.record')}
                  </Button>
                )}
                {recording ? (
                  <span className="text-sm tabular-nums" style={{ color: 'var(--cp-text)' }} role="timer" data-testid="self-voice-elapsed">
                    {t('usersAgents.voice.elapsed', undefined, { elapsed: clock(recording.elapsed), max: clock(VOICE_MAX_SECONDS) })}
                  </span>
                ) : null}
              </div>
              {recording ? <LinearProgress variant="determinate" value={progress} aria-label={t('usersAgents.voice.recordingNow')} /> : null}
              {!recording && sample && cutOff ? (
                <Alert severity="warning" data-testid="self-voice-cut-off">{t('usersAgents.voice.cutOff', undefined, { max: VOICE_MAX_SECONDS })}</Alert>
              ) : null}
              <Button variant="text" size="small" startIcon={<FileAudio size={14} />} disabled={busy} onClick={() => void chooseFile()} data-testid="self-voice-choose-file">
                {t('usersAgents.voice.chooseFile')}
              </Button>
            </>
          ) : (
            <>
              <p className="text-sm leading-6" style={{ color: 'var(--cp-text)' }} data-testid="self-voice-file">
                {t('usersAgents.voice.fromFile', undefined, { name: sample?.fileName ?? '' })}
              </p>
              <TextField label={t('usersAgents.voice.transcript')} helperText={t('usersAgents.voice.transcriptHint')} value={transcript} required multiline minRows={3}
                fullWidth onChange={(event) => setTranscript(event.target.value)} inputProps={{ maxLength: VOICE_TEXT_MAX, 'data-testid': 'self-voice-transcript' }} />
              <div className="flex flex-wrap gap-2">
                <Button variant="text" size="small" startIcon={<FileAudio size={14} />} disabled={busy} onClick={() => void chooseFile()}>{t('usersAgents.voice.chooseOther')}</Button>
                <Button variant="text" size="small" startIcon={<Mic size={14} />} disabled={busy} onClick={backToRecording}>{t('usersAgents.voice.recordInstead')}</Button>
              </div>
            </>
          )}

          {converting ? <p role="status" className="flex items-center gap-2 text-xs" style={muted}><LoadingOrb size={12} decorative />{t('usersAgents.voice.converting')}</p> : null}
          {sample ? (
            <div className="space-y-1" data-testid="self-voice-preview">
              <p className="text-xs" style={muted}>{t('usersAgents.voice.preview', undefined, { length: clock(sample.seconds) })}</p>
              <audio controls src={sample.url} className="w-full" />
            </div>
          ) : null}

          <TextField label={t('usersAgents.voice.name')} value={name} required fullWidth size="small" onChange={(event) => setName(event.target.value)}
            error={!validVoiceName(name)} inputProps={{ maxLength: VOICE_NAME_MAX, 'data-testid': 'self-voice-name' }} />
          {models.length > 1 ? (
            <TextField select label={t('usersAgents.voice.model')} helperText={t('usersAgents.voice.modelHint')} value={model} fullWidth size="small"
              onChange={(event) => setModel(event.target.value)} inputProps={{ 'data-testid': 'self-voice-model' }}>
              {models.map((entry) => <MenuItem key={entry.exact_model} value={entry.exact_model}>{entry.show_name}</MenuItem>)}
            </TextField>
          ) : null}
          <FormControlLabel
            control={<Checkbox checked={consent} onChange={(event) => setConsent(event.target.checked)} inputProps={{ 'aria-describedby': 'self-voice-consent-hint' }} />}
            label={t('usersAgents.voice.consent')}
            data-testid="self-voice-consent"
          />
          <p id="self-voice-consent-hint" className="-mt-2 pl-8 text-xs leading-5" style={muted}>{t('usersAgents.voice.consentHint')}</p>
          {error ? <Alert severity="error" data-testid="self-voice-error">{error}</Alert> : null}
        </div>
      </DialogContent>
      <DialogActions>
        <Button variant="text" disabled={busy} onClick={onClose}>{t('common.cancel')}</Button>
        <Button disabled={!ready || saving} onClick={() => void save()} data-testid="self-voice-save"
          aria-busy={saving}
          startIcon={saving ? <LoadingOrb size={13} decorative /> : undefined}>
          {t('usersAgents.voice.save')}
        </Button>
      </DialogActions>
    </Dialog>
  )
}
