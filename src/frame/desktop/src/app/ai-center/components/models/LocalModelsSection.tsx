import { useState, type FormEvent } from 'react'
import useSWR from 'swr'
import { ChevronDown, Cpu, GitFork, Play, RefreshCw, Square, Trash2, X } from 'lucide-react'
import { LoadingOrb } from '../../../../components/LoadingOrb'
import { useI18n } from '../../../../i18n/provider'
import { formatBytes, formatRelative } from '../../../settings/components/shared/format'
import { useManagementSudo } from '../../../app-service/data/sudo'
import { ConfirmDialog } from '../shared/ConfirmDialog'
import { Switch } from '../shared/Switch'
import { LM_KEYS, useLocalHardware, type LocalModelsView } from '../../hooks/use-local-models'
import {
  appsInFormats, BACKEND_LABELS, deployPercent, displayState, ENGINE_NAMES, engineChoices, idleMinutesToSecs, idleSecsToMinutes, isLoadedOrPending, isRoutable, STATE_TONE,
  type LmDeployView, type LmHardwareResult, type LmModelEntry, type LocalInstallFailure, type LocalInstallTask, type LocalTaskResult,
} from '../../datamodel/local-models'
import { devicesText, reservedText } from './local-format'
import type { ModelCardView } from '../../datamodel/model-catalog'
import { LocalContext } from './LocalContext'

const muted = { color: 'var(--cp-muted)' }

const message = (error: unknown) => (error instanceof Error ? error.message : String(error))

/** Uninstall tasks under way by AppId, so a row shown again keeps following its task. */
const removals = new Map<string, string>()

/** The model Apps installed on the Zone (`model.list`) and those downloading, above the catalog (§4.12 L9-2). */
export function LocalModelsSection({ lm, cards, onOpenHardware, onViewTask, onUseModel }: {
  lm: LocalModelsView
  cards: ModelCardView[]
  onOpenHardware: () => void
  onViewTask: (taskId: string) => void
  /** Opens the routing page to choose the usecases this exact model serves. */
  onUseModel?: (exactModel: string) => void
}) {
  const { t } = useI18n()
  const { hardware } = useLocalHardware(lm.isAdmin === true && !lm.unavailable)
  const models = lm.models?.models ?? []
  const downloads = lm.tasks.filter((task) => !models.some((model) => model.app_did === task.app_did))
  const failures = lm.failures.filter((failure) => !models.some((model) => model.app_did === failure.app_did) && !downloads.some((task) => task.app_did === failure.app_did))
  const count = models.length + downloads.length + failures.length

  return <section aria-labelledby="local-models-title" className="flex min-w-0 flex-col gap-2" data-testid="local-models">
    <header className="flex flex-wrap items-center justify-between gap-2">
      <h3 id="local-models-title" className="flex items-center gap-2 text-base font-medium">
        {t('aiCenter.local.title')}{lm.models && <span className="aic-num text-xs font-normal" style={muted}>{count}</span>}
      </h3>
      {lm.isAdmin && <button type="button" className="aic-btn aic-btn-ghost aic-q-touch" data-size="sm" onClick={onOpenHardware} data-testid="local-hardware-open">
        <Cpu size={16} strokeWidth={1.5} />{t('aiCenter.local.hw.title')}
      </button>}
    </header>
    {lm.unavailable && <div role="alert" className="aic-notice flex-wrap justify-between text-[13px]" data-tone="warning" data-testid="local-models-unavailable">
      {t('aiCenter.local.unavailable')}
      <button type="button" className="min-h-10 px-2 underline" onClick={() => void lm.refresh()}>{t('common.retry')}</button>
    </div>}
    {lm.error && !lm.unavailable && <div role="alert" className="aic-notice text-[13px]" data-tone="error">{t('aiCenter.local.error')} {lm.error.message}</div>}
    {lm.loading && <p role="status" className="flex items-center gap-2 py-3 text-sm" style={muted}><LoadingOrb size={16} decorative />{t('aiCenter.local.loading')}</p>}
    {lm.models && count === 0 && <p className="aic-card px-4 py-5 text-sm leading-5" style={muted} data-testid="local-models-empty">{t('aiCenter.local.empty')}</p>}
    {count > 0 && <ul className="aic-card flex flex-col divide-y" style={{ borderColor: 'var(--aic-line)' }}>
      {failures.map((failure) => <FailedInstallRow key={failure.task_id} failure={failure} lm={lm} />)}
      {downloads.map((task) => <DownloadRow key={task.task_id} task={task} onView={() => onViewTask(task.task_id)} />)}
      {models.map((model) => <LocalModelRow key={model.app_id} entry={model} lm={lm} hardware={hardware.data} onUseModel={onUseModel}
        card={cards.find((card) => card.id === model.catalog.id && card.vendorId === model.catalog.driver)} />)}
    </ul>}
  </section>
}

function DownloadRow({ task, onView }: { task: LocalInstallTask; onView: () => void }) {
  const { t } = useI18n()
  return <li className="flex flex-wrap items-center justify-between gap-3 px-4 py-3" style={{ borderColor: 'var(--aic-line)' }} data-testid="local-model-row" data-state="downloading" data-app-did={task.app_did}>
    <div className="min-w-0">
      <p className="break-words text-sm font-medium">{task.app_name ?? task.app_did}</p>
      <p className="mt-1 flex items-center gap-2 text-xs" style={muted}>
        <span className="aic-dot" data-tone={STATE_TONE.downloading} />
        {task.percent === null ? t('aiCenter.local.state.downloading') : t('aiCenter.local.download.percent', undefined, { percent: Math.round(task.percent) })}
      </p>
      {task.message && <p className="mt-1 break-words text-xs" style={muted} data-testid="local-model-download-message">{task.message}</p>}
      {task.percent !== null && <div className="aic-meter mt-2 w-48 max-w-full" data-active="true" role="progressbar" aria-valuenow={Math.round(task.percent)} aria-valuemin={0} aria-valuemax={100}>
        <span style={{ width: `${task.percent}%` }} />
      </div>}
    </div>
    <button type="button" className="aic-btn aic-q-touch" data-size="sm" onClick={onView}>{t('aiCenter.local.download.view')}</button>
  </li>
}

/** A model App install that failed: why, what is kept, Retry (resumes the download) and Abandon (releases it). */
function FailedInstallRow({ failure, lm }: { failure: LocalInstallFailure; lm: LocalModelsView }) {
  const { t, locale } = useI18n()
  const sudo = useManagementSudo()
  const [busy, setBusy] = useState<'retry' | 'abandon' | null>(null)
  const [error, setError] = useState<string | null>(null)
  const name = failure.app_name ?? failure.app_id ?? failure.app_did
  const downloaded = formatBytes(failure.downloaded_bytes, locale)

  const act = async (verb: 'retry' | 'abandon') => {
    setBusy(verb)
    setError(null)
    try {
      if (verb === 'retry') {
        const auth = await sudo(t('aiCenter.local.failure.retryLabel', undefined, { name }), t('common.retry'))
        if (!auth) return
        await lm.api.retryInstall(failure.task_id, auth.sessionToken)
      } else {
        await lm.api.abandonInstall(failure.task_id)
      }
      await lm.refresh()
    } catch (failed) {
      setError(message(failed))
    } finally {
      setBusy(null)
    }
  }

  return <li className="flex flex-col gap-2 px-4 py-3" style={{ borderColor: 'var(--aic-line)' }} data-testid="local-model-row" data-state="install-failed" data-app-did={failure.app_did}>
    <div className="flex flex-wrap items-start justify-between gap-x-3 gap-y-2">
      <p className="min-w-0 flex-1 break-words text-sm font-medium">{name}</p>
      <span className="flex min-h-6 items-center gap-1.5 text-[13px]"><span className="aic-dot" data-tone={STATE_TONE.failed} />{t('aiCenter.local.failure.state')}</span>
    </div>
    {failure.error?.message && <p className="aic-ink-error break-words text-xs leading-5" data-testid="local-install-failure-reason">{failure.error.message}</p>}
    {failure.downloaded_bytes > 0 && <p className="text-xs" style={muted} data-testid="local-install-failure-kept">
      {failure.size_bytes > 0
        ? t('aiCenter.local.failure.kept', undefined, { downloaded, size: formatBytes(failure.size_bytes, locale) })
        : t('aiCenter.local.failure.keptPlain', undefined, { downloaded })}
    </p>}
    <div className="flex flex-wrap items-center gap-2 pt-1">
      {failure.retryable && <button type="button" className="aic-btn aic-q-touch" data-size="sm" disabled={busy !== null}
        aria-label={t('aiCenter.local.failure.retryLabel', undefined, { name })} onClick={() => void act('retry')}>
        {busy === 'retry' ? <LoadingOrb size={14} decorative /> : <RefreshCw size={14} strokeWidth={1.5} />}{t('common.retry')}
      </button>}
      <button type="button" className="aic-btn aic-btn-ghost aic-q-touch" data-size="sm" disabled={busy !== null}
        aria-label={t('aiCenter.local.failure.abandonLabel', undefined, { name })} onClick={() => void act('abandon')}>
        {busy === 'abandon' ? <LoadingOrb size={14} decorative /> : <X size={14} strokeWidth={1.5} />}{t('aiCenter.local.failure.abandon')}
      </button>
    </div>
    {error && <p role="alert" className="aic-ink-error break-words text-xs">{error}</p>}
  </li>
}

function LocalModelRow({ entry, card, lm, hardware, onUseModel }: {
  entry: LmModelEntry
  card?: ModelCardView
  lm: LocalModelsView
  hardware: LmHardwareResult | undefined
  onUseModel?: (exactModel: string) => void
}) {
  const { t, locale } = useI18n()
  const [open, setOpen] = useState(false)
  const [busy, setBusy] = useState<'load' | 'unload' | null>(null)
  const [error, setError] = useState<string | null>(null)
  const state = displayState(entry.state)
  const loaded = isLoadedOrPending(entry.state)
  const canChange = lm.isAdmin === true && !lm.unavailable
  const settingsId = `local-model-settings-${entry.app_id}`
  const [removalTask, setRemovalTask] = useState<string | null>(() => removals.get(entry.app_id) ?? null)
  const removal = useSWR(removalTask ? [LM_KEYS.task, removalTask] : null, () => lm.api.taskResult(removalTask as string), {
    refreshInterval: (data) => (data && data.state !== 'running' ? 0 : 1500),
    revalidateOnFocus: false,
    onSuccess: (data) => {
      if (data.state === 'running') return
      removals.delete(entry.app_id)
      if (data.state === 'succeeded') void lm.refresh()
      else setOpen(true)
    },
  })
  const removeStarted = (taskId: string) => {
    removals.set(entry.app_id, taskId)
    setRemovalTask(taskId)
  }

  const run = async (verb: 'load' | 'unload') => {
    setBusy(verb)
    setError(null)
    try {
      await (verb === 'load' ? lm.api.load({ app_id: entry.app_id }) : lm.api.unload({ app_id: entry.app_id }))
      await lm.refresh()
    } catch (failed) {
      setError(message(failed))
    } finally {
      setBusy(null)
    }
  }

  const device = entry.reservations.length
    ? devicesText(entry.reservations, hardware, entry.node_id, t)
    : entry.settings.device === 'auto' ? t('aiCenter.local.device.auto') : entry.settings.device
  const meta = [
    [t('aiCenter.local.meta.engine'), [ENGINE_NAMES[entry.settings.engine] ?? entry.settings.engine, entry.backend ? BACKEND_LABELS[entry.backend] ?? entry.backend : null].filter(Boolean).join(' · ')],
    [t('aiCenter.local.meta.device'), entry.node_id && entry.reservations.length ? t('aiCenter.local.device.onNode', undefined, { device, node: entry.node_id }) : device],
    [t('aiCenter.local.meta.reserved'), reservedText(entry.reservations, t, locale)],
    [t('aiCenter.local.meta.lastUsed'), entry.last_used_at ? formatRelative(entry.last_used_at, locale) : t('aiCenter.local.lastUsed.never')],
  ]

  return <li className="flex flex-col gap-2 px-4 py-3" style={{ borderColor: 'var(--aic-line)' }} data-testid="local-model-row" data-state={state} data-app-id={entry.app_id}>
    <div className="flex flex-wrap items-start justify-between gap-x-3 gap-y-2">
      <div className="min-w-0 flex-1">
        <p className="break-words text-sm font-medium">{entry.show_name}</p>
        <p className="aic-id mt-0.5 text-xs" style={muted}>{entry.served_name} · {entry.variant}</p>
        {entry.mode === 'tts' && <p className="mt-0.5 text-xs" style={muted} data-testid="local-model-tts">{t('aiCenter.local.list.tts')}</p>}
      </div>
      <span className="flex min-h-6 items-center gap-1.5 text-[13px]" data-testid="local-model-state">
        <span className="aic-dot" data-tone={STATE_TONE[state]} />{t(`aiCenter.local.state.${state}`)}
        {entry.state === 'busy' && entry.in_flight > 0 && <span className="text-xs" style={muted}>· {t('aiCenter.local.inFlight', undefined, { count: entry.in_flight })}</span>}
      </span>
    </div>
    {entry.state === 'waiting' && <WaitingLine entry={entry} lm={lm} />}
    {entry.deploy && <DeployLine entry={entry} deploy={entry.deploy} lm={lm} canRetry={canChange} />}
    {entry.state === 'failed' && entry.reason && entry.reason !== entry.deploy?.reason && <p className="aic-ink-error break-words text-xs leading-5" data-testid="local-model-reason">{entry.reason}</p>}
    {entry.shadowed && <p className="text-xs" style={muted}>{t('aiCenter.local.shadowed')}</p>}
    <dl className="grid grid-cols-2 gap-x-4 gap-y-1.5 text-xs sm:grid-cols-4">
      {meta.map(([label, value]) => <div key={label} className="min-w-0"><dt style={muted}>{label}</dt><dd className="mt-0.5 break-words">{value}</dd></div>)}
    </dl>
    {!(canChange && open) && <LocalContext model={entry} card={card} />}
    {(canChange || (onUseModel && isRoutable(entry))) && <div className="flex flex-wrap items-center gap-2 pt-1">
      {canChange && (loaded
        ? <button type="button" className="aic-btn aic-q-touch" data-size="sm" disabled={busy !== null} onClick={() => void run('unload')}>
          {busy === 'unload' ? <LoadingOrb size={14} decorative /> : <Square size={14} strokeWidth={1.5} />}{t('aiCenter.local.unload')}
        </button>
        : <button type="button" className="aic-btn aic-q-touch" data-size="sm" disabled={busy !== null || entry.state === 'stopping'} onClick={() => void run('load')}>
          {busy === 'load' ? <LoadingOrb size={14} decorative /> : <Play size={14} strokeWidth={1.5} />}{t('aiCenter.local.load')}
        </button>)}
      {onUseModel && isRoutable(entry) && <button type="button" className="aic-btn aic-q-touch" data-size="sm" data-testid="local-model-use-for"
        aria-label={t('aiCenter.local.useForLabel', undefined, { model: entry.exact_model })} onClick={() => onUseModel(entry.exact_model)}>
        <GitFork size={14} strokeWidth={1.5} />{t('aiCenter.local.useFor')}
      </button>}
      {canChange && <button type="button" className="aic-btn aic-btn-ghost aic-q-touch" data-size="sm" aria-expanded={open} aria-controls={settingsId}
        aria-label={t('aiCenter.local.settings', undefined, { name: entry.show_name })} onClick={() => setOpen(!open)}>
        {t('aiCenter.local.settingsShort')}<ChevronDown size={14} strokeWidth={1.5} className={`transition-transform ${open ? 'rotate-180' : ''}`} />
      </button>}
    </div>}
    {error && <p role="alert" className="aic-ink-error break-words text-xs">{error}</p>}
    {canChange && open && <ModelSettings id={settingsId} entry={entry} card={card} lm={lm} removal={removalTask ? removal.data ?? { state: 'running' } : null} onRemoveStarted={removeStarted} />}
  </li>
}

/** The node's deploy of the model: the engine build downloading, or why it failed with Retry (`engine.select` `detect`). */
function DeployLine({ entry, deploy, lm, canRetry }: { entry: LmModelEntry; deploy: LmDeployView; lm: LocalModelsView; canRetry: boolean }) {
  const { t } = useI18n()
  const [retrying, setRetrying] = useState(false)
  const [error, setError] = useState<string | null>(null)

  if (deploy.state === 'deploying') {
    const percent = deployPercent(deploy.progress)
    return <div className="text-xs leading-5" data-testid="local-model-deploy" data-deploy="deploying">
      <p className="flex items-center gap-2"><span className="aic-dot" data-tone={STATE_TONE.loading} />
        {percent === null ? t('aiCenter.local.deploy.preparing') : t('aiCenter.local.deploy.preparingPercent', undefined, { percent })}</p>
      {percent !== null && <div className="aic-meter mt-1.5 w-48 max-w-full" data-active="true" role="progressbar" aria-valuenow={percent} aria-valuemin={0} aria-valuemax={100}>
        <span style={{ width: `${percent}%` }} />
      </div>}
    </div>
  }

  const retry = async () => {
    setRetrying(true)
    setError(null)
    try {
      await lm.api.selectEngine({ node_id: deploy.node_id, engine: entry.settings.engine, detect: true })
      await lm.refresh()
    } catch (failed) {
      setError(message(failed))
    } finally {
      setRetrying(false)
    }
  }

  return <div className="flex flex-col gap-1.5 text-xs leading-5">
    <div className="flex flex-wrap items-start justify-between gap-x-3 gap-y-1.5">
      <p className="aic-ink-error min-w-0 flex-1 break-words" data-testid="local-model-deploy" data-deploy="failed">
        {deploy.reason ? t('aiCenter.local.deploy.failed', undefined, { reason: deploy.reason }) : t('aiCenter.local.deploy.failedPlain')}
      </p>
      {canRetry && <button type="button" className="aic-btn aic-q-touch shrink-0" data-size="sm" disabled={retrying || !entry.settings.engine}
        aria-label={t('aiCenter.local.deploy.retryLabel', undefined, { name: entry.show_name })} onClick={() => void retry()}>
        {retrying ? <LoadingOrb size={14} decorative /> : <RefreshCw size={14} strokeWidth={1.5} />}{t('common.retry')}
      </button>}
    </div>
    {error && <p role="alert" className="aic-ink-error break-words">{error}</p>}
  </div>
}

function WaitingLine({ entry, lm }: { entry: LmModelEntry; lm: LocalModelsView }) {
  const { t, locale } = useI18n()
  const blockers = entry.waiting?.blockers ?? []
  if (!blockers.length) return <p className="text-xs" style={muted}>{t('aiCenter.local.waiting.unknown')}</p>
  const kept = blockers.filter((blocker) => blocker.release_at === undefined
    && lm.models?.models.some((model) => model.app_id === blocker.app_id && model.settings.load_policy === 'keep_loaded'))
  return <div className="text-xs leading-5" data-testid="local-model-waiting">
    <p>{t('aiCenter.local.waiting.for', undefined, { models: blockers.map((blocker) => blocker.served_name).join(', ') })}</p>
    {entry.waiting?.eta_at !== undefined && <p style={muted}>{t('aiCenter.local.waiting.eta', undefined, { time: formatRelative(entry.waiting.eta_at, locale) })}</p>}
    {kept.map((blocker) => <p key={blocker.app_id} style={muted}>{t('aiCenter.local.waiting.kept', undefined, { model: blocker.served_name })}</p>)}
  </div>
}

function ModelSettings({ id, entry, card, lm, removal, onRemoveStarted }: {
  id: string
  entry: LmModelEntry
  card?: ModelCardView
  lm: LocalModelsView
  /** The uninstall task this page started, followed until it ends. */
  removal: LocalTaskResult | null
  onRemoveStarted: (taskId: string) => void
}) {
  const { t, locale } = useI18n()
  const sudo = useManagementSudo()
  const { engines } = useLocalHardware(true)
  const [idle, setIdle] = useState(String(idleSecsToMinutes(entry.settings.idle_exit_secs)))
  const [note, setNote] = useState<{ tone: 'ok' | 'error'; text: string } | null>(null)
  const [saving, setSaving] = useState(false)
  const [confirming, setConfirming] = useState(false)
  const [deleting, setDeleting] = useState(false)
  const [deleteError, setDeleteError] = useState<string | null>(null)
  const choices = engineChoices(engines.data, entry.settings.engine)
  const idleChanged = idle.trim() !== String(idleSecsToMinutes(entry.settings.idle_exit_secs))

  const save = async (change: Parameters<LocalModelsView['api']['setModel']>[0], done?: string) => {
    setSaving(true)
    setNote(null)
    try {
      const result = await lm.api.setModel(change)
      if (!result.ok && result.needs_format?.length) {
        const name = choices.find((engine) => engine.id === change.engine)?.display_name ?? change.engine ?? ''
        const apps = appsInFormats(lm.catalog?.items ?? [], entry.catalog, result.needs_format)
        setNote({ tone: 'error', text: apps.length
          ? t('aiCenter.local.engine.needsFormat', undefined, { engine: name, apps: apps.map((app) => app.show_name).join(', ') })
          : t('aiCenter.local.engine.needsFormatNone', undefined, { engine: name, formats: result.needs_format.join(', ') }) })
      } else if (done) setNote({ tone: 'ok', text: done })
      await lm.refresh()
    } catch (failed) {
      setNote({ tone: 'error', text: message(failed) })
    } finally {
      setSaving(false)
    }
  }

  const saveIdle = (event: FormEvent) => {
    event.preventDefault()
    const secs = idleMinutesToSecs(idle)
    if (secs === null) {
      setNote({ tone: 'error', text: t('aiCenter.local.idle.invalid') })
      return
    }
    void save({ app_id: entry.app_id, idle_exit_secs: secs }, t('aiCenter.local.idle.saved'))
  }

  const remove = async () => {
    setDeleting(true)
    setDeleteError(null)
    try {
      const auth = await sudo(t('aiCenter.local.delete.sudo', undefined, { name: entry.show_name }), t('aiCenter.local.delete.confirm'))
      if (!auth) return
      const started = await lm.api.uninstall(entry.app_instance_id, auth.sessionToken)
      setConfirming(false)
      if (started.taskId) onRemoveStarted(started.taskId)
      await lm.refresh()
    } catch (failed) {
      setDeleteError(message(failed))
    } finally {
      setDeleting(false)
    }
  }

  return <div id={id} className="aic-inset mt-1 flex flex-col gap-4 p-3" data-testid="local-model-settings">
    <label className="flex flex-col gap-1.5 text-xs">
      <span style={muted}>{t('aiCenter.local.meta.engine')}</span>
      <select className="aic-field aic-q-touch w-full sm:w-64" value={entry.settings.engine} disabled={saving || !choices.length}
        onChange={(event) => void save({ app_id: entry.app_id, engine: event.target.value }, t('aiCenter.local.engine.changed'))}>
        {!choices.some((engine) => engine.id === entry.settings.engine) && <option value={entry.settings.engine}>{entry.settings.engine}</option>}
        {choices.map((engine) => <option key={engine.id} value={engine.id}>{engine.display_name} {engine.version}</option>)}
      </select>
    </label>
    <LocalContext key={`${entry.settings.ctx_size}-${entry.settings.parallel}`} model={entry} card={card} saving={saving}
      onSave={(config) => void save({ app_id: entry.app_id, ...config }, t('aiCenter.local.context.saved'))} />
    <form className="flex flex-col gap-1.5 text-xs" onSubmit={saveIdle} noValidate>
      <label htmlFor={`${id}-idle`} style={muted}>{t('aiCenter.local.idle')}</label>
      <div className="flex flex-wrap items-center gap-2">
        <input id={`${id}-idle`} className="aic-field aic-q-touch w-24" inputMode="numeric" value={idle} onChange={(event) => setIdle(event.target.value)}
          disabled={saving} aria-describedby={`${id}-idle-hint`} />
        {idleChanged && <button type="submit" className="aic-btn aic-q-touch" data-size="sm" disabled={saving}>{t('common.save')}</button>}
      </div>
      <span id={`${id}-idle-hint`} style={muted}>{t('aiCenter.local.idle.hint')}</span>
    </form>
    <div className="flex items-start justify-between gap-3">
      <div className="text-xs"><p className="text-[13px]">{t('aiCenter.local.keepLoaded')}</p><p className="mt-0.5" style={muted}>{t('aiCenter.local.keepLoaded.hint')}</p></div>
      <Switch checked={entry.settings.load_policy === 'keep_loaded'} disabled={saving} label={t('aiCenter.local.keepLoaded')} testId="local-model-keep-loaded"
        onChange={(checked) => void save({ app_id: entry.app_id, load_policy: checked ? 'keep_loaded' : 'on_demand' })} />
    </div>
    {note && <p role={note.tone === 'error' ? 'alert' : 'status'} className={`break-words text-xs leading-5 ${note.tone === 'error' ? 'aic-ink-error' : 'aic-ink-ok'}`} data-testid="local-model-note">{note.text}</p>}
    <div className="flex flex-col gap-2 border-t pt-3" style={{ borderColor: 'var(--aic-line)' }}>
      <button type="button" className="aic-btn aic-btn-danger aic-q-touch self-start" data-size="sm" disabled={removal?.state === 'running'} onClick={() => setConfirming(true)}>
        <Trash2 size={14} strokeWidth={1.5} />{t('aiCenter.local.delete')}
      </button>
      {removal?.state === 'running' && <p role="status" className="flex items-center gap-2 text-xs" style={muted} data-testid="local-model-delete-state">
        <LoadingOrb size={14} decorative />{t('aiCenter.local.deleting')}
      </p>}
      {(removal?.state === 'failed' || removal?.state === 'canceled') && <p role="alert" className="aic-ink-error break-words text-xs leading-5" data-testid="local-model-delete-error">
        {removal.state === 'canceled' ? t('aiCenter.local.delete.canceled')
          : removal.error ? t('aiCenter.local.delete.failed', undefined, { reason: removal.error }) : t('aiCenter.local.delete.failedPlain')}
      </p>}
    </div>
    <ConfirmDialog open={confirming} title={t('aiCenter.local.delete.title', undefined, { name: entry.show_name })}
      message={t('aiCenter.local.delete.body', undefined, { size: formatBytes(entry.size_bytes, locale), model: entry.served_name })}
      confirmLabel={t('aiCenter.local.delete.confirm')} confirmingLabel={t('aiCenter.local.deleting')} confirming={deleting} error={deleteError}
      onConfirm={() => void remove()} onCancel={() => { setConfirming(false); setDeleteError(null) }} />
  </div>
}
