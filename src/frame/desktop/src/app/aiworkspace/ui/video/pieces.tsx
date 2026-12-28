/* eslint-disable react-refresh/only-export-components -- small parts shared by the video Blocks, with their words */
/* What the board and a story have in common: a still, a request and how far it is, a film to keep, the box to say
 * something in. */

import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import { AlertCircle, Bot, CheckCircle2, CircleDashed, Download, Expand, FolderDown, Loader2, Play, RotateCcw, Send, Square } from 'lucide-react'
import { canSendCopy, prepareSendCopy, sendPreparedCopy, useSendCopyState } from '../../../../components/delivery'
import { VoiceRecorder } from '../../../../components/conversation/input/VoiceRecorder'
import { getAgentPanelSource } from '../../../messagehub/agentpanel/source'
import { clock } from '@video/model.ts'
import { describeError } from '../../api/session'
import { useStore } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import { useAiwsText } from '../../useAiwsText'
import { useDirectorySaveToZone } from '../directory/saveToZone'
import { AssetBlobImage } from '../extensions/AssetBlobImage'
import { openJarvis } from '../jarvis/open'
import { KIND_TEXT, STATE_TEXT } from './words'
import { again, isEnded, isWorking, NoAgent, stop, tell, type Film, type Job } from './data'

export const seconds = (ms: number) => clock(ms)

export function Still({ objectId, alt, video, photoType, onPlay, label }: { objectId?: string; alt: string; video?: boolean; photoType?: string; onPlay?: () => void; label?: string }) {
  const picture = objectId ? <AssetBlobImage objectId={objectId} mediaType={video ? 'video/mp4' : photoType ?? 'image/jpeg'} alt={alt} fit="cover" /> : <span className="aiws-video-blank" />
  if (!onPlay) return <span className="aiws-video-still">{picture}</span>
  const Icon = photoType ? Expand : Play
  return (
    <button type="button" className="aiws-video-still" aria-label={label ?? alt} onClick={onPlay} data-testid="aiws-video-play">
      {picture}<span className="aiws-video-mark" aria-hidden="true"><Icon size={16} fill={photoType ? 'none' : 'currentColor'} /></span>
    </button>
  )
}

/** One thing at a time, with what went wrong said beside the button that did it. */
export function useAct(): { busy: boolean; error: string | null; act: (run: () => Promise<unknown>) => Promise<boolean>; clear: () => void } {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const act = useCallback(async (run: () => Promise<unknown>) => {
    setBusy(true)
    setError(null)
    try { await run(); return true } catch (e) { setError(describeError(e)); return e instanceof NoAgent } finally { setBusy(false) }
  }, [])
  return { busy, error, act, clear: useCallback(() => setError(null), []) }
}

/** After this long without an answer a request that was sent is taken to be lost, and one being worked on to be stuck. */
const LOST_MS = 5 * 60_000
const STUCK_MS = 15 * 60_000
/** A request whose page was closed before the Agent was told of it: the next page of its author tells it. */
const UNTOLD_MS = 10_000

export function JobLine({ job }: { job: Job }) {
  const store = useStore()
  const { t } = useAiwsText()
  const { busy, error, act } = useAct()
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => { const timer = window.setInterval(() => setNow(Date.now()), 30_000); return () => window.clearInterval(timer) }, [])
  const quiet = now - job.updated
  const lost = job.state === 'saved' || (job.state === 'sent' && quiet > LOST_MS)
  const stuck = isWorking(job) && quiet > STUCK_MS
  const untold = job.state === 'saved' && quiet > UNTOLD_MS && job.row.values.author === store.session.principal
  const told = useRef<number | null>(null)
  useEffect(() => {
    if (!untold || told.current === job.attempt) return
    told.current = job.attempt
    void act(() => tell(store, job.id))
  }, [untold, job.attempt, job.id, act, store])
  const controls = getAgentPanelSource()
  const word = t(STATE_TEXT[stuck ? 'stuck' : job.state === 'sent' && lost ? 'lost' : job.state])
  const Icon = job.state === 'done' ? CheckCircle2 : job.state === 'failed' || job.state === 'waiting' || lost || stuck ? AlertCircle : isWorking(job) ? Loader2 : CircleDashed
  return (
    <div className="aiws-video-job" data-testid="aiws-video-job" data-job={job.id} data-state={job.state}>
      <Icon size={18} className={isWorking(job) && !stuck ? 'is-turning' : undefined} aria-hidden="true" />
      <div>
        <b>{t(KIND_TEXT[job.kind])}</b> <span role="status">{word}</span>
        {job.request?.words && <p className="aiws-video-quote">{job.request.words}</p>}
        {job.detail && <p className="aiws-video-detail">{job.detail}</p>}
        {error && <p className="aiws-error" role="alert">{error}</p>}
      </div>
      <span className="aiws-video-tools">
        {(lost || stuck || job.state === 'waiting' || job.state === 'failed') && (
          <button type="button" disabled={busy} data-testid="aiws-video-again" onClick={() => void act(async () => {
            // a session that was interrupted goes on where it was; only without one is the request handed out anew
            if (stuck && job.agent && job.session && await controls.resume(job.agent, job.session).then(() => true, () => false)) return
            await again(store, job)
          })}><RotateCcw size={15} aria-hidden="true" />{t('aiworkspace.common.retry')}</button>
        )}
        {job.session && !isEnded(job) && <button type="button" aria-label={t('aiworkspace.video.talk')} title={t('aiworkspace.video.talk')} onClick={() => openJarvis(store)}><Bot size={16} aria-hidden="true" /></button>}
        {!isEnded(job) && <button type="button" disabled={busy} aria-label={t('aiworkspace.video.stop')} title={t('aiworkspace.video.stop')} data-testid="aiws-video-stop"
          onClick={() => void act(() => stop(store, job, (agent, session) => controls.stop(agent, session, 'session')))}><Square size={15} aria-hidden="true" /></button>}
      </span>
    </div>
  )
}

/** Keeping a film: into the owner's files, to somebody through the phone's own sheet, or onto this device. */
export function FilmTools({ film, canExport }: { film: Film; canExport: boolean }) {
  const store = useStore()
  const { t } = useAiwsText()
  const { busy, error, act } = useAct()
  const [done, setDone] = useState<string | null>(null)
  const save = useDirectorySaveToZone(store)
  const name = film.file.member || `${film.title}.mp4`
  const sendable = canExport && canSendCopy(name, 'video/mp4', film.size)
  const key = sendable ? `video:${film.file.object_id}` : null
  const state = useSendCopyState(key)
  if (!canExport) return null
  return (
    <div className="aiws-video-filmtools">
      <button type="button" disabled={busy} data-testid="aiws-video-save" onClick={() => void act(async () => {
        const saved = await save([{ name, objectId: film.file.object_id }])
        if (saved.status === 'saved') setDone(t('aiworkspace.video.savedTo', { path: saved.path }))
      })}><FolderDown size={16} aria-hidden="true" />{t('aiworkspace.video.saveFile')}</button>
      {key && (state === 'ready'
        ? <button type="button" className="is-primary" data-testid="aiws-video-send" onClick={() => void act(() => sendPreparedCopy(key))}><Send size={16} aria-hidden="true" />{t('aiworkspace.video.sendNow')}</button>
        // the sheet has to open within the tap: the file is read first
        : <button type="button" disabled={state === 'preparing'} data-testid="aiws-video-send" onClick={() => void prepareSendCopy(key, { name, mime: 'video/mp4' }, () => store.session.fetchAsset(film.file.object_id))}>
          <Send size={16} aria-hidden="true" />{t(state === 'preparing' ? 'aiworkspace.video.loading' : 'aiworkspace.video.send')}</button>)}
      <button type="button" disabled={busy} data-testid="aiws-video-download" onClick={() => void act(() => download(store, film.file.object_id, name))}><Download size={16} aria-hidden="true" />{t('aiworkspace.video.download')}</button>
      {done && <p role="status">{done}</p>}
      {error && <p className="aiws-error" role="alert">{error}</p>}
    </div>
  )
}

/** Straight from the service to the device: a film is never held whole in the page. */
async function download(store: WorkspaceStore, objectId: string, name: string) {
  const url = await store.session.assetStreamUrl(objectId)
  const link = document.createElement('a')
  link.href = url ?? URL.createObjectURL(await store.session.fetchAsset(objectId))
  link.download = name
  link.rel = 'noopener'
  document.body.append(link)
  link.click()
  link.remove()
  if (!url) window.setTimeout(() => URL.revokeObjectURL(link.href), 60_000)
}

/** Saying something in one's own words, written or spoken (`voice`): what is spoken goes with the same request, and when
 * the microphone is refused the field is still there. */
export function Say({ label, placeholder, submit, busy, onSay, children, testId, optional, voice, draft }: { label: string; placeholder: string; submit: string; busy: boolean; onSay: (words: string, voice?: File) => Promise<boolean>; children?: ReactNode; testId: string; optional?: boolean; voice?: boolean; draft?: { value: string; change: (words: string) => void } }) {
  const [local, setWords] = useState('')
  const words = draft?.value ?? local
  const [recording, setRecording] = useState(false)
  return (
    <form className="aiws-video-say" onSubmit={(e) => { e.preventDefault(); if (words.trim() || optional) void onSay(words).then((ok) => { if (ok) setWords('') }) }}>
      <textarea aria-label={label} placeholder={placeholder} rows={2} value={words} data-testid={testId} onChange={(e) => (draft?.change ?? setWords)(e.target.value)} />
      {children}
      {voice && <VoiceRecorder onActiveChange={setRecording} onSend={(file) => void onSay(words, file).then((ok) => { if (ok) setWords('') })} />}
      <button type="submit" className="is-primary" hidden={recording} disabled={busy || (!optional && !words.trim())} data-testid={`${testId}-send`}>{submit}</button>
    </form>
  )
}
