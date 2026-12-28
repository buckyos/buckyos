import { useMemo, useState } from 'react'
import clsx from 'clsx'
import {
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Globe,
  ImagePlus,
  MessageCircle,
  Minus,
  Pencil,
  Plus,
  Send,
  Settings,
  Trash2,
} from 'lucide-react'
import { useSWRConfig } from 'swr'
import { systemOpenAppUrl } from 'buckyos/open-app'
import { lang, ago, t, type TextKey } from '../i18n'
import { didName, fmtTokens, messageHubLink, sessionHref, useAppLink, useQuery, type AppLink } from '../lib'
import {
  dataModel,
  type AgentProfile,
  type ModelUsage,
  type MsgTunnel,
  type MsgTunnelState,
  type RegistryEntry,
  type UiBinding,
} from '../model'
import { pickFile } from '../pickFile'
import { pauseLabel, topInterrupted } from '../runtimes'
import { Dialog } from '../shell'
import { ErrorBox } from '../ui'
import { GoalList } from './Goals'
import { MemoryCard } from './Memory'
import { RuntimeList } from './Runtimes'
import { SkillsCard } from './Skills'
import { WorkspaceList } from './Workspaces'

const AVATAR_SIZE = 192
const NAME_MAX = 64
const BIO_MAX = 500
const TOP_MODELS = 3
const TELEGRAM_BOT_TOKEN_PATTERN = /^\d+:[A-Za-z0-9_-]{30,}$/

function Avatar({ profile, src, className }: { profile: AgentProfile; src?: string | null; className?: string }) {
  const image = src === undefined ? profile.avatar : src
  const [failed, setFailed] = useState<string | null>(null)
  return image && image !== failed ? (
    <img src={image} alt="" className={clsx('shrink-0 rounded-full object-cover', className)} onError={() => setFailed(image)} />
  ) : (
    <div
      aria-hidden
      className={clsx('flex shrink-0 items-center justify-center rounded-full bg-accent font-medium text-panel', className)}
    >
      {[...profile.display_name.trim()][0]?.toUpperCase() ?? '?'}
    </div>
  )
}

/** A square, centre-cropped copy small enough to keep in the profile. */
const toAvatar = async (file: File): Promise<string> => {
  const bitmap = await createImageBitmap(file)
  const side = Math.min(bitmap.width, bitmap.height)
  const canvas = document.createElement('canvas')
  canvas.width = canvas.height = AVATAR_SIZE
  const ctx = canvas.getContext('2d')
  if (!ctx) throw new Error('no canvas')
  ctx.drawImage(bitmap, (bitmap.width - side) / 2, (bitmap.height - side) / 2, side, side, 0, 0, AVATAR_SIZE, AVATAR_SIZE)
  bitmap.close()
  return canvas.toDataURL('image/jpeg', 0.85)
}

const TUNNEL_STATE: Record<MsgTunnelState, { key: TextKey; tone: string }> = {
  none: { key: 'channelStateNone', tone: 'text-mute' },
  skipped: { key: 'channelStateNone', tone: 'text-mute' },
  pending: { key: 'channelStatePending', tone: 'text-warn' },
  bound: { key: 'channelStateBound', tone: 'text-ok' },
  failed: { key: 'channelStateFailed', tone: 'text-bad' },
}

// The control panel's reasons (`<code>: <detail>`), in the owner's words.
const CHANNEL_ERRORS: [string, TextKey][] = [
  ['owner_identity_missing', 'channelErrIdentity'],
  ['telegram_bot_invalid', 'channelErrBot'],
  ['invalid_bot_token', 'channelErrBot'],
  ['telegram_unreachable', 'channelErrUnreachable'],
  ['tunnel_not_found', 'channelErrNotFound'],
]

const channelError = (error: unknown): unknown => {
  const message = error instanceof Error ? error.message : String(error)
  const known = CHANNEL_ERRORS.find(([code]) => message.includes(code))
  return known ? new Error(t(known[1])) : error
}

/** The Telegram channel: bound, changed and removed at once, apart from the profile's Save. */
function ChannelSection({ profile }: { profile: AgentProfile }) {
  const tunnel = useQuery(['agent.msg_tunnel'], () => dataModel.msgTunnel(), false)
  const app = useAppLink()
  const [entering, setEntering] = useState(false)
  const [token, setToken] = useState('')
  const [confirming, setConfirming] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const current = tunnel.data
  const valid = TELEGRAM_BOT_TOKEN_PATTERN.test(token.trim())
  const run = async (action: () => Promise<MsgTunnel>) => {
    setBusy(true)
    setError(null)
    try {
      await tunnel.mutate(await action(), { revalidate: false })
      setEntering(false)
      setToken('')
      setConfirming(false)
    } catch (e) {
      setError(channelError(e))
      if (e instanceof Error && e.message.includes('owner_identity_missing')) await tunnel.mutate()
    } finally {
      setBusy(false)
    }
  }
  const bind = () => {
    if (current && valid) void run(() => dataModel.setMsgTunnel(current, token.trim()))
  }
  const ownProfile: AppLink | null = profile.desktop_url
    ? { app: 'users-agents', path: '/self', href: systemOpenAppUrl(new URL(profile.desktop_url).origin, { app: 'users-agents', path: '/self' }) }
    : null
  const state = current && TUNNEL_STATE[current.state]

  return (
    <section className="mb-4" data-testid="channel-section">
      <h4 className="mb-1 text-sm text-mute">{t('channelTitle')}</h4>
      <div className="rounded-xl border border-line px-3 py-2" data-testid="channel-telegram">
        <div className="flex min-h-9 items-center gap-2">
          <Send size={16} className="shrink-0 text-mute" />
          <span className="font-medium">Telegram</span>
          {current?.bot_account_id && <span className="min-w-0 truncate text-sm" data-testid="channel-bot">@{current.bot_account_id}</span>}
          {state && <span className={clsx('ml-auto shrink-0 text-xs', state.tone)} data-testid="channel-state">{t(state.key)}</span>}
        </div>
        <ErrorBox error={tunnel.error} />
        {!current ? (
          !tunnel.error && <p className="py-1 text-sm text-mute">{t('loading')}</p>
        ) : confirming ? (
          <div role="group" aria-label={t('channelUnbind')}>
            <p className="py-1 text-sm">{t('channelUnbindConfirm', { bot: current.bot_account_id ?? '' })}</p>
            <div className="flex justify-end gap-2">
              <button type="button" className="tap px-3" disabled={busy} onClick={() => setConfirming(false)}>{t('cancel')}</button>
              <button type="button" className="tap bg-bad px-3 text-on-primary" disabled={busy} onClick={() => void run(() => dataModel.removeMsgTunnel(current))}>
                {t('channelUnbind')}
              </button>
            </div>
          </div>
        ) : entering ? (
          <div>
            <label className="block text-sm text-mute">
              {t('channelBotToken')}
              <input
                type="password"
                autoComplete="off"
                spellCheck={false}
                className="mt-1 block min-h-11 w-full rounded-xl border border-line bg-bg px-3 font-mono text-base text-fg"
                value={token}
                aria-invalid={Boolean(token.trim()) && !valid}
                onChange={(e) => setToken(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key !== 'Enter') return
                  e.preventDefault()
                  bind()
                }}
              />
            </label>
            <p className={clsx('mt-1 text-xs', token.trim() && !valid ? 'text-bad' : 'text-mute')}>
              {t(token.trim() && !valid ? 'channelBotTokenInvalid' : 'channelBotTokenHint')}
            </p>
            <div className="mt-1 flex justify-end gap-2">
              <button type="button" className="tap px-3" disabled={busy} onClick={() => { setEntering(false); setToken('') }}>{t('cancel')}</button>
              <button type="button" className="tap bg-accent px-3 text-panel" disabled={busy || !valid} onClick={bind}>{t('channelBind')}</button>
            </div>
          </div>
        ) : !current.owner_identity && !current.bot_account_id ? (
          <div>
            <p className="py-1 text-sm text-mute">{t('channelIdentityMissing')}</p>
            <div className="flex justify-end gap-2">
              <button type="button" className="tap px-3" disabled={tunnel.isValidating} onClick={() => void tunnel.mutate()}>{t('channelRecheck')}</button>
              {ownProfile && (
                <a href={ownProfile.href} onClick={app.open(ownProfile)} className="tap px-3 text-accent" data-testid="channel-open-profile">
                  {t('channelOpenProfile')}
                </a>
              )}
            </div>
          </div>
        ) : current.bot_account_id ? (
          <div className="flex justify-end gap-2">
            <button type="button" className="tap px-3" disabled={busy} onClick={() => setEntering(true)}>{t('channelReplace')}</button>
            <button type="button" className="tap px-3 text-bad" disabled={busy} onClick={() => setConfirming(true)}>{t('channelUnbind')}</button>
          </div>
        ) : (
          <div className="flex items-center gap-2">
            <p className="min-w-0 flex-1 py-1 text-sm text-mute">{t('channelTelegramHint')}</p>
            <button type="button" className="tap shrink-0 px-3 text-accent" onClick={() => setEntering(true)}>{t('channelBind')}</button>
          </div>
        )}
        <ErrorBox error={error ?? app.error} />
      </div>
    </section>
  )
}

function ProfileDialog({ profile, onClose }: { profile: AgentProfile; onClose: () => void }) {
  const { mutate } = useSWRConfig()
  const [name, setName] = useState(profile.display_name)
  const [bio, setBio] = useState(profile.bio)
  const [avatar, setAvatar] = useState(profile.avatar)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const pick = async () => {
    let picked: File | null
    try {
      picked = await pickFile([{ mime: 'image/*' }])
    } catch (e) {
      setError(e)
      return
    }
    if (!picked) return
    try {
      setAvatar(await toAvatar(picked))
      setError(null)
    } catch {
      setError(new Error(t('imageFailed')))
    }
  }

  const save = async () => {
    if (!name.trim()) {
      setError(new Error(t('nameRequired')))
      return
    }
    setBusy(true)
    setError(null)
    try {
      // Unchanged fields are not sent: a name that is only the fallback
      // (the agent's user name) stays a fallback.
      const saved = await dataModel.setProfile(profile, {
        ...(name.trim() !== profile.display_name ? { display_name: name.trim() } : {}),
        ...(bio.trim() !== profile.bio ? { bio: bio.trim() } : {}),
        ...(avatar !== profile.avatar ? { avatar: avatar ?? '' } : {}),
      })
      await mutate(['agent.profile'], saved, { revalidate: false })
      onClose()
    } catch (e) {
      setError(e)
      setBusy(false)
    }
  }

  return (
    <div className="fixed inset-0 z-10 flex items-end justify-center bg-black/40 sm:items-center sm:p-4">
      <form
        role="dialog"
        aria-modal="true"
        aria-label={t('editProfile')}
        className="home max-h-[92dvh] w-full overflow-y-auto rounded-t-2xl border border-line bg-panel p-5 sm:max-w-md sm:rounded-2xl"
        onSubmit={(e) => {
          e.preventDefault()
          void save()
        }}
      >
        <h3 className="mb-4 text-base font-semibold">{t('editProfile')}</h3>
        <div className="mb-4 flex items-center gap-4">
          <Avatar profile={{ ...profile, display_name: name || profile.display_name }} src={avatar} className="h-20 w-20 text-3xl" />
          <div className="flex flex-col items-start gap-1">
            <button type="button" className="tap border border-line" onClick={() => void pick()}>
              <ImagePlus size={16} />
              {t('changePhoto')}
            </button>
            {avatar && (
              <button type="button" className="tap text-bad" onClick={() => setAvatar(null)}>
                <Trash2 size={16} />
                {t('removePhoto')}
              </button>
            )}
          </div>
        </div>
        <label className="mb-3 block text-sm text-mute">
          {t('name')}
          <input
            className="mt-1 block min-h-11 w-full rounded-xl border border-line bg-bg px-3 text-base text-fg"
            value={name}
            maxLength={NAME_MAX}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        <label className="mb-4 block text-sm text-mute">
          <span className="flex justify-between">
            {t('bio')}
            <span className="tabular-nums">{[...bio].length}/{BIO_MAX}</span>
          </span>
          <textarea
            className="mt-1 block w-full rounded-xl border border-line bg-bg px-3 py-2 text-base text-fg"
            rows={4}
            value={bio}
            maxLength={BIO_MAX}
            placeholder={t('bioPlaceholder')}
            onChange={(e) => setBio(e.target.value)}
          />
        </label>
        {profile.desktop_url && <ChannelSection profile={profile} />}
        <ErrorBox error={error} />
        <div className="flex gap-2">
          <button type="button" className="tap flex-1 border border-line" onClick={onClose} disabled={busy}>
            {t('cancel')}
          </button>
          <button type="submit" className="tap flex-1 bg-accent text-panel" disabled={busy}>
            {t('save')}
          </button>
        </div>
      </form>
    </div>
  )
}

/**
 * The agent as a profile: who it is, and the three ways on from here. Opening a session goes to MessageHub where this
 * page is (a Desktop window, the BuckyOS client); outside a Zone, to the latest conversation's detail page.
 */
function AgentCard({ profile, latestUi }: { profile: AgentProfile; latestUi?: RegistryEntry }) {
  const [editing, setEditing] = useState(false)
  const [copied, setCopied] = useState(false)
  const app = useAppLink()
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(profile.agent_did)
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1500)
    } catch {
      // no clipboard here (insecure origin); the DID stays selectable
    }
  }
  const hub = messageHubLink(profile)
  const sessionTarget = hub?.href ?? (latestUi ? sessionHref(latestUi.session_id) : undefined)
  const did = encodeURIComponent(profile.agent_did)
  const browser: AppLink | null = profile.desktop_url
    ? { app: 'agent-browser', path: `/?agent=${did}`, href: `${profile.desktop_url}/?agent_browser=${did}` }
    : null
  return (
    <section className="card relative overflow-hidden" data-testid="agent-card">
      {profile.editable && (
        <button className="tap absolute right-1 top-1 w-11 px-0 text-mute hover:text-accent" onClick={() => setEditing(true)} aria-label={t('editProfile')} title={t('editProfile')}>
          <Pencil size={18} />
        </button>
      )}
      <div className="flex flex-col items-center px-4 pt-6 text-center">
        <Avatar profile={profile} className="h-20 w-20 text-3xl sm:h-24 sm:w-24 sm:text-4xl" />
        <h1 className="mt-3 max-w-full truncate text-xl font-semibold leading-tight">{profile.display_name}</h1>
        <p className={clsx('mt-1 line-clamp-3 max-w-prose whitespace-pre-line text-sm', profile.bio ? 'text-fg' : 'text-mute')}>
          {profile.bio || t('noBio')}
        </p>
        <button
          className="mt-2 inline-flex min-h-8 max-w-full items-center gap-1.5 rounded-full bg-soft px-3 text-xs text-mute"
          onClick={() => void copy()}
          aria-label={t('copyDid')}
          title={t('copyDid')}
        >
          <span className="min-w-0 truncate font-mono" data-testid="agent-did">{profile.agent_did}</span>
          {copied ? <Check size={14} className="shrink-0 text-ok" /> : <Copy size={14} className="shrink-0" />}
          {copied && <span className="shrink-0">{t('copied')}</span>}
        </button>
      </div>
      <div className="flex gap-2 p-4" data-testid="agent-actions">
        <a
          href={sessionTarget}
          onClick={hub ? app.open(hub) : undefined}
          aria-label={t('openSession')}
          aria-disabled={!sessionTarget}
          data-testid="open-default-session"
          className={clsx('tap tap-fit bg-accent text-panel', browser ? 'flex-[2]' : 'flex-1', !sessionTarget && 'pointer-events-none opacity-50')}
        >
          <MessageCircle size={18} />
          <span>{t('openSession')}</span>
        </a>
        {browser && (
          <a href={browser.href} onClick={app.open(browser)} aria-label={t('agentBrowser')} data-testid="open-agent-browser" className="tap tap-fit flex-1 bg-soft">
            <Globe size={18} />
            <span>{t('agentBrowser')}</span>
          </a>
        )}
        <a href="#/agent" aria-label={t('settings')} data-testid="open-settings" className="tap tap-fit flex-1 bg-soft">
          <Settings size={18} />
          <span>{t('settings')}</span>
        </a>
      </div>
      {app.error && (
        <div className="px-4">
          <ErrorBox error={app.error} />
        </div>
      )}
      {editing && <ProfileDialog profile={profile} onClose={() => setEditing(false)} />}
    </section>
  )
}

// Working: a Turn is open or about to be. Waiting: unfinished and idle, until
// someone starts it or answers it. The label follows the session's own state:
// a finished session is done, whatever its acceptance.
const isWorking = (e: RegistryEntry) =>
  e.status.run_state !== 'finished' &&
  !e.status.paused &&
  (e.status.run_state === 'running' ||
    e.status.run_state === 'ready' ||
    Boolean(e.status.turn_open) ||
    (e.status.run_state === 'waiting' && !e.status.needs_input))
const isWaiting = (e: RegistryEntry) => e.status.run_state !== 'finished' && !isWorking(e)
const isFailed = (e: RegistryEntry) => e.status.run_state === 'finished' && e.status.outcome === 'failed'

const sessionStatus = (e: RegistryEntry): { key: TextKey; tone: string } => {
  if (e.status.run_state === 'finished') {
    if (e.status.outcome === 'failed') return { key: 'stFailed', tone: 'text-bad' }
    if (e.status.outcome === 'stopped') return { key: 'stStopped', tone: 'text-mute' }
    return { key: 'stDone', tone: 'text-ok' }
  }
  if (e.status.paused) return { key: pauseLabel[e.status.paused], tone: 'text-warn' }
  if (isWorking(e)) return { key: 'stRunning', tone: 'text-accent' }
  if (e.status.run_state === 'created') return { key: 'stCreated', tone: 'text-mute' }
  return { key: 'stWaitingInput', tone: 'text-mute' }
}

function Stat({ label, value, tone, testId }: { label: string; value: number | undefined; tone?: string; testId: string }) {
  return (
    <div className={clsx('flex min-w-0 items-baseline justify-center gap-1.5', value === 0 && 'opacity-50')} data-testid={testId}>
      <span className={clsx('text-lg font-semibold tabular-nums', value ? tone : 'text-mute')}>{value ?? '–'}</span>
      <span className="truncate text-xs text-mute">{label}</span>
    </div>
  )
}

function ModelRow({ usage, max }: { usage: ModelUsage; max: number }) {
  return (
    <div className="grid grid-cols-[minmax(0,1fr)_3.5rem_3.5rem_3.75rem] items-center gap-x-2 py-2" data-testid="model-row">
      <div className="min-w-0">
        <div className="line-clamp-2 break-all text-sm font-medium" title={usage.model}>{usage.model.split('@')[0]}</div>
        <div className="mt-1 h-1 overflow-hidden rounded-full bg-soft">
          <div className="h-full rounded-full bg-accent" style={{ width: `${max ? Math.max(2, (usage.all.total / max) * 100) : 0}%` }} />
        </div>
      </div>
      {[usage.hour, usage.day, usage.all].map((w, i) => (
        <div
          key={i}
          className={clsx('text-right text-sm tabular-nums', i === 2 ? 'font-semibold' : w.total ? '' : 'text-mute')}
          title={`${w.total.toLocaleString(lang)} ${t('tokens')} (${t('observeInputOutput', { input: w.input.toLocaleString(lang), output: w.output.toLocaleString(lang) })})`}
        >
          {fmtTokens(w.total)}
        </div>
      ))}
    </div>
  )
}

function Overview({ entries }: { entries?: RegistryEntry[] }) {
  const usage = useQuery(['usage.models'], () => dataModel.usageModels())
  const models = usage.data?.models.slice(0, TOP_MODELS) ?? []
  const top = models[0]
  return (
    <section className="card px-4 py-3" data-testid="work-overview">
      <h2 className="mb-1 text-base font-semibold">{t('overview')}</h2>
      <div className="grid grid-cols-4 gap-2 py-1">
        <Stat testId="stat-working" label={t('working')} value={entries?.filter(isWorking).length} tone="text-accent" />
        <Stat testId="stat-waiting" label={t('waiting')} value={entries?.filter(isWaiting).length} tone="text-warn" />
        <Stat testId="stat-failed" label={t('failed')} value={entries?.filter(isFailed).length} tone="text-bad" />
        <Stat testId="stat-total" label={t('total')} value={entries?.length} />
      </div>
      <ErrorBox error={usage.error} />
      <div className="mt-1 border-t border-line" data-testid="model-usage">
        {top ? (
          <details className="group">
            <summary className="flex min-h-11 cursor-pointer list-none items-center gap-2 text-sm [&::-webkit-details-marker]:hidden" data-testid="model-summary">
              <span className="shrink-0 text-xs text-mute">{t('modelUsage')}</span>
              <span className="min-w-0 flex-1 truncate font-medium" title={top.model}>{top.model.split('@')[0]}</span>
              <span className="shrink-0 tabular-nums">{fmtTokens(top.all.total)} <span className="text-xs text-mute">{t('tokens')}</span></span>
              <ChevronDown size={16} className="shrink-0 text-mute transition-transform group-open:rotate-180" />
            </summary>
            <div className="grid grid-cols-[minmax(0,1fr)_3.5rem_3.5rem_3.75rem] gap-x-2 text-xs text-mute">
              <span className="font-medium">{t('topModels')}</span>
              <span className="text-right">{t('lastHour')}</span>
              <span className="text-right">{t('lastDay')}</span>
              <span className="text-right">{t('allTime')}</span>
            </div>
            <div className="divide-y divide-line">
              {models.map((m) => (
                <ModelRow key={m.model} usage={m} max={top.all.total} />
              ))}
            </div>
            {usage.data?.since_ms != null && (
              <p className="pb-1 text-xs text-mute">
                {t('usageSince', { date: new Date(usage.data.since_ms).toLocaleDateString(lang) })} · {t('tokens')}
              </p>
            )}
          </details>
        ) : (
          <p className="flex min-h-11 items-center text-sm text-mute">
            {usage.isLoading ? t('loading') : usage.data === null ? t('usageUnsupported') : t('noUsage')}
          </p>
        )}
      </div>
    </section>
  )
}

// What stopping an interrupted session means follows its kind: a conversation or a Goal session only gives up the
// Turn the restart cut short, a work ends.
const stopScope = (e: RegistryEntry) => (e.kind === 'ui' || e.kind === 'goal' ? 'turn' : 'session')

/** Sessions the host's restart cut short wait here until the owner resumes them. */
function Interrupted({ entries, bindings, refresh }: { entries: RegistryEntry[]; bindings: Map<string, UiBinding>; refresh: () => Promise<unknown> }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>()
  const [stopping, setStopping] = useState<RegistryEntry | null>(null)
  const top = topInterrupted(entries)
  const count = entries.filter((e) => e.status.paused === 'interrupted').length
  if (!count) return null
  const run = async (action: () => Promise<unknown>) => {
    setBusy(true)
    setError(undefined)
    try {
      await action()
    } catch (cause) {
      setError(cause)
    } finally {
      await refresh()
      setBusy(false)
    }
  }
  return (
    <section className="card border-warn p-4" data-testid="interrupted" role="status">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="min-w-0 flex-1 text-sm font-semibold text-warn">{t('interruptedTitle', { n: count })}</h2>
        <button className="tap bg-accent text-panel" disabled={busy} data-testid="resume-all"
          onClick={() => void run(async () => { for (const e of top) await dataModel.resumeSession(e.session_id) })}>
          {t('resumeAll')}
        </button>
      </div>
      <p className="mt-1 text-xs text-mute">{t('interruptedHint')}</p>
      <ErrorBox error={error} />
      <ul className="mt-1 divide-y divide-line">
        {top.map((e) => (
          <li key={e.session_id} className="flex items-center gap-2 py-1" data-testid={`interrupted-${e.session_id}`}>
            <a href={sessionHref(e.session_id)} className="flex min-h-11 min-w-0 flex-1 items-center truncate text-sm">{sessionTitle(e, bindings.get(e.session_id))}</a>
            <button className="tap border border-line px-3 text-xs" disabled={busy} onClick={() => void run(() => dataModel.resumeSession(e.session_id))}>{t('resume')}</button>
            <button className="tap border border-line px-3 text-xs text-bad" disabled={busy} onClick={() => setStopping(e)}>{t('stop')}</button>
          </li>
        ))}
      </ul>
      {stopping && (
        <Dialog title={t('stopInterruptedTitle')} busy={busy} danger label={t('stop')} testId="interrupted-stop" onClose={() => setStopping(null)}
          onSubmit={() => void run(() => dataModel.stopSession(stopping.session_id, stopScope(stopping))).then(() => setStopping(null))}>
          <p className="my-3 break-words text-sm">{sessionTitle(stopping, bindings.get(stopping.session_id))}</p>
          <p className="mb-4 text-sm text-mute">{t(stopScope(stopping) === 'turn' ? 'stopInterruptedTurnHint' : 'stopInterruptedWorkHint')}</p>
        </Dialog>
      )}
    </section>
  )
}

interface Tree {
  roots: RegistryEntry[]
  children: Map<string, RegistryEntry[]>
}

const toTree = (entries: RegistryEntry[]): Tree => {
  const ids = new Set(entries.map((e) => e.session_id))
  const byUpdate = (a: RegistryEntry, b: RegistryEntry) => b.status.updated_at_ms - a.status.updated_at_ms
  const children = new Map<string, RegistryEntry[]>()
  const roots: RegistryEntry[] = []
  for (const e of [...entries].sort(byUpdate)) {
    const parent = e.origin?.parent_session
    if (parent && parent !== e.session_id && ids.has(parent)) children.set(parent, [...(children.get(parent) ?? []), e])
    else roots.push(e)
  }
  return { roots, children }
}

const KIND_LABEL: Partial<Record<RegistryEntry['kind'], TextKey>> = {
  work: 'kindWork',
  goal: 'kindGoal',
}

const sessionTitle = (e: RegistryEntry, binding?: UiBinding): string => {
  if (e.kind === 'ui' && binding) return t(binding.kind === 'group_msg' ? 'groupChat' : 'chatWith', { name: didName(binding.to) })
  return e.objective || e.session_id
}

function SessionRow({
  entry,
  depth,
  tree,
  profile,
  bindings,
  open,
  toggle,
  openLink,
}: {
  entry: RegistryEntry
  depth: number
  tree: Tree
  profile: AgentProfile
  bindings: Map<string, UiBinding>
  open: Set<string>
  toggle: (sid: string) => void
  openLink: ReturnType<typeof useAppLink>['open']
}) {
  const kids = tree.children.get(entry.session_id) ?? []
  const expanded = open.has(entry.session_id)
  const binding = bindings.get(entry.session_id)
  const hub = messageHubLink(profile, entry, binding)
  const status = sessionStatus(entry)
  const kind = KIND_LABEL[entry.kind]
  const line = entry.kind === 'ui' ? entry.status.one_line_status : entry.status.one_line_status || entry.status.report_brief
  return (
    <li>
      <div className="flex items-stretch" style={{ paddingLeft: depth * 20 }} data-testid={`home-session-${entry.session_id}`}>
        {kids.length ? (
          <button
            className="flex w-10 shrink-0 items-center justify-center text-mute"
            onClick={() => toggle(entry.session_id)}
            aria-expanded={expanded}
            aria-label={`${t(expanded ? 'collapse' : 'expand')} (${kids.length})`}
          >
            <span className="flex h-6 w-6 items-center justify-center rounded-md border border-line">
              {expanded ? <Minus size={14} /> : <Plus size={14} />}
            </span>
          </button>
        ) : (
          <span className="w-10 shrink-0" />
        )}
        <a
          href={hub?.href ?? sessionHref(entry.session_id)}
          onClick={hub ? openLink(hub) : undefined}
          title={t(hub ? 'opensMessageHub' : 'opensDetail')}
          data-target={hub ? 'messagehub' : 'detail'}
          className="flex min-h-14 min-w-0 flex-1 items-center gap-3 rounded-xl py-2 pr-2 active:bg-soft"
        >
          <span className="min-w-0 flex-1">
            <span className="block truncate text-sm font-medium">{sessionTitle(entry, binding)}</span>
            <span className="block truncate text-xs text-mute">
              <span className={clsx('font-medium', status.tone)}>{t(status.key)}</span>
              {kind && ` · ${t(kind)}`}
              {line && ` · ${line}`}
            </span>
          </span>
          <span className="shrink-0 text-xs text-mute">{ago(entry.status.updated_at_ms)}</span>
          {hub ? <MessageCircle size={18} className="shrink-0 text-accent" /> : <ChevronRight size={18} className="shrink-0 text-mute" />}
        </a>
      </div>
      {expanded && (
        <ul>
          {kids.map((c) => (
            <SessionRow key={c.session_id} entry={c} depth={depth + 1} tree={tree} profile={profile} bindings={bindings} open={open} toggle={toggle} openLink={openLink} />
          ))}
        </ul>
      )}
    </li>
  )
}

function SessionList({ entries, tree, profile, loading, bindings, bindingError }: {
  entries?: RegistryEntry[]
  tree: Tree
  profile: AgentProfile
  loading: boolean
  bindings: Map<string, UiBinding>
  bindingError?: unknown
}) {
  const [open, setOpen] = useState<Set<string>>(new Set())
  const app = useAppLink()
  const toggle = (sid: string) =>
    setOpen((previous) => {
      const next = new Set(previous)
      if (!next.delete(sid)) next.add(sid)
      return next
    })
  return (
    <section className="card p-4" data-testid="session-list">
      <div className="mb-2 flex items-center justify-between gap-2">
        <h2 className="text-base font-semibold">
          {t('sessions')}
          {entries && <span className="ml-1.5 text-sm font-normal text-mute">{tree.roots.length}</span>}
        </h2>
      </div>
      <ErrorBox error={bindingError ?? app.error} />
      {tree.roots.length ? (
        <ul className="-mx-2 divide-y divide-line">
          {tree.roots.map((e) => (
            <SessionRow key={e.session_id} entry={e} depth={0} tree={tree} profile={profile} bindings={bindings} open={open} toggle={toggle} openLink={app.open} />
          ))}
        </ul>
      ) : (
        <p className="py-3 text-sm text-mute">{loading ? t('loading') : t('noSessions')}</p>
      )}
    </section>
  )
}

export default function HomePage() {
  const profile = useQuery(['agent.profile'], () => dataModel.profile())
  const sessions = useQuery(['sessions.query'], () => dataModel.sessions())
  const bindingList = useQuery(['ui.bindings'], () => dataModel.uiBindings())
  const bindings = useMemo(() => new Map((bindingList.data ?? []).map((b) => [b.session_id, b])), [bindingList.data])
  const tree = useMemo(() => toTree(sessions.data ?? []), [sessions.data])
  return (
    <div className="home mx-auto max-w-5xl">
      <ErrorBox error={profile.error ?? sessions.error} />
      {profile.data ? (
        <div className="grid grid-cols-[minmax(0,1fr)] gap-3">
          <Interrupted entries={sessions.data ?? []} bindings={bindings} refresh={() => sessions.mutate()} />
          <AgentCard profile={profile.data} latestUi={tree.roots.find((e) => e.kind === 'ui')} />
          <div className="grid grid-cols-[minmax(0,1fr)] items-start gap-3 lg:grid-cols-[minmax(0,5fr)_minmax(0,6fr)]">
            <div className="grid grid-cols-[minmax(0,1fr)] gap-3">
              <Overview entries={sessions.data} />
              <MemoryCard />
              <GoalList />
              <SkillsCard />
              <WorkspaceList entries={sessions.data} />
              <RuntimeList />
            </div>
            <SessionList entries={sessions.data} tree={tree} profile={profile.data} loading={sessions.isLoading} bindings={bindings} bindingError={bindingList.error} />
          </div>
        </div>
      ) : (
        !profile.error && <p className="py-10 text-center text-sm text-mute">{t('loading')}</p>
      )}
    </div>
  )
}
