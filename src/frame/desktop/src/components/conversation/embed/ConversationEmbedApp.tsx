import { useEffect, useMemo, useState, useSyncExternalStore } from 'react'
import { z } from 'zod'
import { buckyos, type DID } from 'buckyos'
import { ConversationEmbedHost, type ConversationMemoryMode, type ConversationEmbedErrorCode, type ConversationEmbedHostInit, type ConversationEmbedReceipt, type ConversationEmbedSend, type ConversationEmbedTurnMode } from 'buckyos/app-frame'
import { fetchAppList } from '../../../api/app_mgr'
import { I18nProvider, useI18n } from '../../../i18n/provider'
import { matchSupportedLocale, type SupportedLocale } from '../../../models/ui'
import { isMockRuntime } from '../../../runtime'
import { PrototypeThemeProvider } from '../../../theme/provider'
import { LoadingOrb } from '../../LoadingOrb'
import { loadConversationBackend } from '../backend'
import type { AppSessionResult, ConversationBackend } from '../backendTypes'
import { sourcedSessions } from '../agentSessions'
import { InMemoryConversationMessageReader } from '../history/data-source'
import { ConversationSurface } from '../ConversationSurface'
import type { OutgoingPayload } from '../model/outgoing'
import { ConversationHosts, SessionConversation } from '../SessionConversation'
import type { ConversationSource } from '../source'
import { acceptEmbedder } from './origin'
import '../conversation.css'

function toLocale(locale: string): SupportedLocale {
  return matchSupportedLocale(locale) ?? 'en'
}

const didPattern = /^did:[a-z0-9]+:\S+$/i
/** The embedding App is untrusted input: what it asks for goes through a schema like every other caller's. */
const embedString = (max: number) => z.string().trim().refine(value => value.length <= max * 2 && Array.from(value).length <= max && !/\p{Cc}/u.test(value))
const targetSchema = z.discriminatedUnion('kind', [
  z.object({
    kind: z.literal('agent'),
    agentDid: z.string().max(512).regex(didPattern).optional(),
    memoryMode: z.enum(['normal', 'no_write', 'no_read_write']).optional(),
    conversationKey: embedString(128).refine(Boolean).optional(),
    newSession: z.boolean().optional(),
    title: embedString(64).optional(),
  }).strict().refine(target => !(target.newSession && target.conversationKey)),
  z.object({ kind: z.literal('session'), sessionId: z.string().min(1).max(512) }).strict(),
])

/**
 * §2.3 rule 1: the App is the one whose web host the embedder's origin is (`<web host>.<zone>`), never what the App
 * says it is. The mock runtime has no App list: the first label of a `*.localhost` host stands for it.
 */
async function appIdOfOrigin(origin: string): Promise<string | null> {
  const host = new URL(origin).hostname.toLowerCase()
  if (isMockRuntime()) return /^([a-z0-9-]+)\.localhost$/.exec(host)?.[1] ?? null
  const zone = buckyos.getZoneHostName()?.toLowerCase()
  if (!zone || !host.endsWith(`.${zone}`)) return null
  const label = host.slice(0, -(zone.length + 1))
  const { data, error } = await fetchAppList()
  if (error) throw error
  return data?.apps.find(app => app.web_hosts.some(web => web.trim().toLowerCase() === label))?.app_id ?? null
}

type Resolved = { kind: 'session'; sessionId: string; created: boolean } | { kind: 'new'; agent: { did: DID; name: string }; memoryMode?: ConversationMemoryMode; title?: string }
type Phase =
  | { phase: 'waiting' }
  | { phase: 'loading' }
  | { phase: 'error'; code: ConversationEmbedErrorCode }
  | { phase: 'ready'; appId: string; target: Resolved }

// One embed per document: the App creates the page for one conversation.
let view: { init: ConversationEmbedHostInit | null; theme: 'light' | 'dark'; locale: string; state: Phase } = { init: null, theme: 'light', locale: 'en', state: { phase: 'waiting' } }
const listeners = new Set<() => void>()
const publish = (next: Partial<typeof view>) => { view = { ...view, ...next }; listeners.forEach(fn => fn()) }
const subscribe = (fn: () => void) => { listeners.add(fn); return () => { listeners.delete(fn) } }

/** Messages the App sent before the conversation was there, and the ones it sends while a send is under way: sent in order. */
let initialized: Promise<void> = Promise.resolve()
let outbox = initialized
let opening: Promise<AppSessionResult> | undefined

function enqueue<T>(operation: () => Promise<T>): Promise<T> {
  const result = outbox.then(operation)
  outbox = result.then(() => undefined, () => undefined)
  return result
}

function fail(code: ConversationEmbedErrorCode) {
  publish({ state: { phase: 'error', code } })
  host.state({ status: 'error', error: code })
  if (code !== 'unavailable') host.error(code)
}

async function resolve(init: ConversationEmbedHostInit, parentOrigin: string) {
  const target = targetSchema.safeParse(init.target)
  if (!target.success) { fail('invalid_params'); return }
  publish({ state: { phase: 'loading' } })
  host.state({ status: 'loading' })
  let backend: ConversationBackend
  let appId: string | null
  try {
    backend = await loadConversationBackend()
    await backend.ensureReady()
    appId = await appIdOfOrigin(parentOrigin)
  } catch { fail('unavailable'); return }
  if (!appId) { fail('denied'); return }
  let resolved: Resolved
  try {
    if (target.data.kind === 'session') {
      const result = await backend.openAppSession(appId, { sessionId: target.data.sessionId })
      if ('error' in result) { fail(result.error); return }
      resolved = { kind: 'session', ...result }
    } else {
      const agent = target.data.agentDid ? { did: target.data.agentDid, name: '' } : await backend.defaultAgent()
      if (!agent) { fail('not_found'); return }
      const { memoryMode, conversationKey, newSession, title } = target.data
      backend.addAgent(agent.did, agent.name || undefined)
      if (newSession || conversationKey) {
        const result = await backend.openAppSession(appId, { agentDid: agent.did, memoryMode, conversationKey, title })
        if ('error' in result) { fail(result.error); return }
        resolved = { kind: 'session', ...result }
      } else {
        const latest = (await sourcedSessions(agent.did, appId)).find(session => !memoryMode || session.memoryMode === memoryMode)
        resolved = latest ? { kind: 'session', sessionId: latest.id, created: false } : { kind: 'new', agent, memoryMode, title }
      }
    }
  } catch { fail('unavailable'); return }
  publish({ state: { phase: 'ready', appId, target: resolved } })
  host.state({ status: 'ready', ...(resolved.kind === 'session' ? { sessionId: resolved.sessionId, created: resolved.created } : {}) })
}

async function conversationSession(): Promise<AppSessionResult> {
  const state = view.state
  if (state.phase !== 'ready') return { error: state.phase === 'error' ? state.code : 'unavailable' }
  if (state.target.kind === 'session') return state.target
  const { agent, memoryMode, title } = state.target
  opening ??= loadConversationBackend().then(backend => backend.openAppSession(state.appId, { agentDid: agent.did, memoryMode, title })).then(result => {
    if ('sessionId' in result) {
      publish({ state: { ...state, target: { kind: 'session', ...result } } })
      host.state({ status: 'ready', ...result })
    }
    return result
  }).finally(() => { opening = undefined })
  return opening
}

function prepare(message: ConversationEmbedSend) {
  const attachments: string[] = []
  const paths: string[] = []
  for (const ref of message.attachments ?? []) {
    if (ref.kind === 'object-id') attachments.push(ref.objectId)
    else paths.push(ref.path)
  }
  const text = [message.text.trim(), paths.join('\n')].filter(Boolean).join('\n\n')
  return text || attachments.length ? { text, attachments } : undefined
}

async function send(message: ConversationEmbedSend) {
  if (view.state.phase !== 'ready') return
  const payload = prepare(message)
  if (!payload) return
  const result = await conversationSession()
  if ('error' in result) { host.error(result.error); return }
  const backend = await loadConversationBackend()
  await backend.send(result.sessionId, { text: payload.text, attachments: payload.attachments.map(objId => ({ objId })) })
}

async function request(requestId: string, input?: ConversationEmbedSend): Promise<ConversationEmbedReceipt> {
  const failure = (error: ConversationEmbedErrorCode): ConversationEmbedReceipt => ({
    requestId, status: 'failed', error, retryable: error === 'unavailable' || error === 'busy' || error === 'login_required',
  })
  const state = view.state
  if (state.phase !== 'ready') return failure(state.phase === 'error' ? state.code : 'unavailable')
  const message = input && prepare(input)
  if (input && !message) return failure('invalid_params')
  if (!input && state.target.kind === 'new') return { requestId, status: 'not_found' }
  const result = state.target.kind === 'session' ? state.target : await conversationSession()
  if ('error' in result) return failure(result.error)
  const backend = await loadConversationBackend()
  return backend.appRequest({ appId: state.appId, sessionId: result.sessionId, requestId, message })
}

const host = new ConversationEmbedHost({
  accept: acceptEmbedder,
  onInit: init => {
    publish({ init, theme: init.theme, locale: init.locale })
    if (host.parentOrigin) {
      initialized = resolve(init, host.parentOrigin)
      outbox = initialized
    }
  },
  onUpdate: patch => publish(patch),
  onSend: message => { void enqueue(() => send(message)).catch(() => host.error('denied')) },
  onRequest: message => enqueue(() => request(message.requestId, message)),
  onQuery: requestId => initialized.then(() => request(requestId)),
})

const EMPTY_READER = InMemoryConversationMessageReader.empty()

/** Before the App's first message there is no conversation yet: the composer starts it. */
function NewConversation({ agent, placeholder, onTurnMode }: { agent: { did: DID; name: string }; placeholder?: string; onTurnMode: (mode: ConversationEmbedTurnMode) => void }) {
  const { t } = useI18n()
  const source = useMemo<ConversationSource>(() => ({
    sessionId: '',
    selfDid: '',
    reader: EMPTY_READER,
    historyStatus: 'ready',
    hasOlder: false,
    loadOlder: () => Promise.resolve(false),
    markRead: () => undefined,
    access: { mode: 'read_write', canManage: false, canEnableWrite: false, canEditPresentation: false, canEditSharedState: false, canEditOwnMemberState: false },
    canAct: false,
    send: async (payload: OutgoingPayload) => {
      const result = await conversationSession()
      if ('error' in result) throw Error(result.error)
      const backend = await loadConversationBackend()
      await backend.post(result.sessionId, payload)
    },
    displayName: () => agent.name,
    runtime: [],
    preferences: { showActions: true, pinned: null },
    peerMarkdown: true,
  }), [agent.name])
  useEffect(() => onTurnMode('idle'), [onTurnMode])
  return (
    <ConversationHosts>
      <ConversationSurface source={source} features={{ search: false }} placeholder={placeholder} emptyLabel={t('messagehub.startConversation')} />
    </ConversationHosts>
  )
}

function EmbeddedConversation({ state, placeholder }: { state: Extract<Phase, { phase: 'ready' }>; placeholder?: string }) {
  const [turn, setTurn] = useState<ConversationEmbedTurnMode | null>(null)
  useEffect(() => { if (turn) host.turn(turn) }, [turn])
  const height = useVisualViewportHeight()
  return (
    <div className="flex w-full flex-col" style={{ height: height ? `${height}px` : '100dvh', background: 'var(--cp-message-canvas)' }} data-testid="conversation-embed">
      {state.target.kind === 'session'
        ? <SessionConversation key={state.target.sessionId} sessionId={state.target.sessionId} testId="conversation-embed-session" placeholder={placeholder} onTurnMode={setTurn} />
        : <NewConversation agent={state.target.agent} placeholder={placeholder} onTurnMode={setTurn} />}
    </div>
  )
}

/** E3: in a frame on a phone the soft keyboard shrinks the visual viewport; the composer stays above it. */
const subscribeViewport = (listener: () => void) => {
  window.visualViewport?.addEventListener('resize', listener)
  return () => window.visualViewport?.removeEventListener('resize', listener)
}
const viewportHeight = () => window.visualViewport ? Math.round(window.visualViewport.height) : null
function useVisualViewportHeight(): number | null {
  return useSyncExternalStore(subscribeViewport, viewportHeight)
}

function Status({ state }: { state: Phase }) {
  const { t } = useI18n()
  if (state.phase === 'error') {
    const text = state.code === 'denied' ? t('messagehub.reason.permission_denied') : state.code === 'not_found' ? t('messagehub.noSessions') : t('messagehub.loadFailed')
    return <div className="mh-session-conversation-status h-[100dvh]" role="alert" data-testid="conversation-embed-error" data-code={state.code}><p>{text}</p></div>
  }
  return <div className="mh-session-conversation-status h-[100dvh]" role="status" data-testid="conversation-embed-loading"><LoadingOrb size={32} /><p>{t('messagehub.loadingHistory')}</p></div>
}

function StandaloneNotice() {
  const { t } = useI18n()
  return <p role="alert" className="p-6 text-sm">{t('messagehub.embedOnly')}</p>
}

/**
 * The system conversation component alone, for an App to show a conversation with an Agent inside its own layout
 * (`buckyos.conversation-embed`): no Desktop shell. It works with this origin's own session; the App only learns
 * whether the conversation is there and what the Agent is doing, never what was said.
 */
export function ConversationEmbedApp() {
  const { init, theme, locale, state } = useSyncExternalStore(subscribe, () => view)
  if (!host.parentOrigin) return <I18nProvider><StandaloneNotice /></I18nProvider>
  if (!init) return null
  return (
    <PrototypeThemeProvider mode={theme}>
      <I18nProvider locale={toLocale(locale)}>
        {state.phase === 'ready' ? <EmbeddedConversation state={state} placeholder={init.placeholder} /> : <Status state={state} />}
      </I18nProvider>
    </PrototypeThemeProvider>
  )
}
