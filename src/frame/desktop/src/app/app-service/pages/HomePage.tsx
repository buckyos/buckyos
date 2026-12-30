import { useState } from 'react'
import useSWR from 'swr'
import {
  AlertTriangle,
  Boxes,
  CheckCircle2,
  ChevronRight,
  CircleStop,
  Download,
  PackageOpen,
  Plus,
  RotateCcw,
  ServerCog,
} from 'lucide-react'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useI18n } from '../../../i18n/provider'
import { useWindowMenu } from '../../../desktop/windows/MobileNavContext'
import { useWindowDialog } from '../../../desktop/windows/dialogs'
import { useFormFactor } from '../../../models/DesktopUIDataModel'
import { useServiceText } from '../useServiceText'
import { AppIcon } from '../../../components/DesktopVisuals'
import type { AppServiceNav } from '../components/layout/navigation'
import { useAppServiceStore } from '../hooks/use-app-service-store'
import type { AppServiceItem } from '../types'
import { runtimeStatus } from '../mock/store'
import type { AppInstallerDialogParams } from '../../../sysdlg'
import { isMockRuntime } from '../../../runtime'
import { desktopUIStore } from '../../../models/DesktopUIDataModel'
import { getAppManagement, useAppTasks, useManagementAccess, type AppTaskView, type SystemServiceSetting } from '../data'
import { useManagementSudo } from '../data/sudo'
import { REVOKED_DIAGNOSTIC } from '../realApps'

function statusColor(status: AppServiceItem['status']) {
  switch (status) {
    case 'running':
      return 'var(--cp-success)'
    case 'starting':
      return 'var(--cp-accent)'
    case 'installing':
      return 'var(--cp-warning)'
    case 'error':
    case 'activation_failed':
      return 'var(--cp-danger)'
    case 'stopped':
    default:
      return 'var(--cp-muted)'
  }
}

function StatusIcon({ status }: { status: AppServiceItem['status'] }) {
  const props = { size: 13, 'aria-hidden': true }
  switch (status) {
    case 'running':
      return <CheckCircle2 {...props} />
    case 'starting':
      return <LoadingOrb size={props.size} decorative />
    case 'installing':
      return <Download {...props} />
    case 'error':
    case 'activation_failed':
      return <AlertTriangle {...props} />
    case 'stopped':
    default:
      return <CircleStop {...props} />
  }
}

function statusLabel(
  status: AppServiceItem['status'],
  t: ReturnType<typeof useI18n>['t'],
) {
  return t(`app22.status.${status}`, t('app22.unknown'))
}

function StatusBadge({ service }: { service: AppServiceItem }) {
  const { t } = useI18n()
  const color = statusColor(runtimeStatus(service.runtime))
  return (
    <span
      className="inline-flex min-h-7 shrink-0 items-center gap-1.5 rounded-full px-2.5 text-xs font-semibold"
      style={{
        color,
        border: `1px solid color-mix(in srgb, ${color} 24%, var(--cp-border))`,
        background: `color-mix(in srgb, ${color} 9%, var(--cp-surface))`,
      }}
    >
      <StatusIcon status={runtimeStatus(service.runtime)} />
      {statusLabel(runtimeStatus(service.runtime), t)}
    </span>
  )
}

function SectionHeading({
  title,
  count,
  description,
}: {
  title: string
  count?: number
  description?: string
}) {
  return (
    <div className="mb-3 flex items-end justify-between gap-4">
      <div>
        <div className="flex items-baseline gap-2">
          <h2
            className="font-display text-base font-semibold"
            style={{ color: 'var(--cp-text)' }}
          >
            {title}
          </h2>
          {count !== undefined && <span
            className="text-xs tabular-nums"
            style={{ color: 'var(--cp-muted)' }}
          >
            {count}
          </span>}
        </div>
        {description && (
          <p
            className="mt-0.5 text-xs leading-5"
            style={{ color: 'var(--cp-muted)' }}
          >
            {description}
          </p>
        )}
      </div>
    </div>
  )
}

function AppCard({
  service,
  onOpen,
}: {
  service: AppServiceItem
  onOpen: () => void
}) {
  const { t } = useI18n()
  const serviceText = useServiceText()
  return (
    <button
      type="button"
      onClick={onOpen}
      className="group flex min-h-40 w-full flex-col rounded-[20px] p-4 text-left transition-[transform,background-color,border-color] duration-200 hover:-translate-y-0.5"
      data-testid={`app-service-card-${service.id}`}
      style={{
        background: 'var(--cp-surface)',
        border: '1px solid var(--cp-border)',
        boxShadow:
          '0 10px 28px color-mix(in srgb, var(--cp-shadow) 6%, transparent)',
      }}
    >
      <div className="flex w-full items-start gap-3.5">
        <div
          className="flex size-12 shrink-0 items-center justify-center rounded-[14px]"
          style={{
            color: 'var(--cp-text)',
            background:
              'color-mix(in srgb, var(--cp-accent-soft) 13%, var(--cp-surface-2))',
            border: '1px solid var(--cp-border)',
          }}
        >
          <AppIcon iconKey={service.iconKey} iconUrl={service.iconUrl} className="!size-6" />
        </div>
        <div className="min-w-0 flex-1">
          <h3
            className="truncate text-sm font-semibold"
            style={{ color: 'var(--cp-text)' }}
          >
            {serviceText(service).title}
          </h3>
          <p className="mt-1 truncate text-xs text-[var(--cp-muted)]">
            {t('app22.owner')}: {service.owner_user_id}
          </p>
          {service.diagnostics.includes(REVOKED_DIAGNOSTIC) && (
            <p className="mt-1 inline-flex items-center gap-1.5 text-xs font-semibold" style={{ color: 'var(--cp-danger)' }} data-testid="app-service-card-revoked">
              <span aria-hidden="true" className="size-2 rounded-full" style={{ background: 'var(--cp-danger)' }} />
              {t('appServiceManage.revoked.badge')}
            </p>
          )}
          <p
            className="mt-1 line-clamp-2 text-xs leading-5"
            style={{ color: 'var(--cp-muted)' }}
          >
            {serviceText(service).summary}
          </p>
        </div>
        {service.runtime.type !== 'model' && <StatusBadge service={service} />}
      </div>

      <div
        className="mt-auto flex w-full items-center justify-between gap-3 border-t pt-3 text-[11px]"
        style={{ borderColor: 'var(--cp-border)', color: 'var(--cp-muted)' }}
      >
        <span className="min-w-0 truncate">
          {service.runtime.type === 'model' ? `${t('app22.runtimeType.model')} · ` : ''}
          {service.serviceInfo.node ??
            t('appService.home.localNode', 'Local node')}{' '}
          · v{service.version}
        </span>
        <span className="inline-flex shrink-0 items-center gap-1 font-semibold group-hover:text-[var(--cp-text)]">
          {t('appService.home.openDetails', 'Open details')}
          <ChevronRight size={13} aria-hidden="true" />
        </span>
      </div>
    </button>
  )
}

function SystemServices() {
  const { t } = useI18n()
  const dialog = useWindowDialog()
  const sudo = useManagementSudo()
  const api = getAppManagement().systemServices
  const { data, error, mutate } = useSWR('app-service/system-services', api.list, {
    refreshInterval: 15_000,
    shouldRetryOnError: false,
  })
  const [busy, setBusy] = useState<string | null>(null)
  const [failed, setFailed] = useState<string | null>(null)

  const change = async ({ serviceId, enabled }: SystemServiceSetting) => {
    if (busy) return
    const label = t(enabled ? 'appServiceManage.system.disable' : 'appServiceManage.system.enable')
    const title = t(enabled ? 'appServiceManage.system.disableTitle' : 'appServiceManage.system.enableTitle', undefined, { name: serviceId })
    setBusy(serviceId)
    try {
      const confirmed = await dialog.open<boolean>({
        title,
        description: t(enabled ? 'appServiceManage.system.disableBody' : 'appServiceManage.system.enableBody'),
        size: 'sm',
        dismissible: true,
        renderBody: () => <p className="text-sm">{t(`appServiceManage.system.impact.${serviceId}`, serviceId)}</p>,
        renderActions: ({ close, dismiss }) => (
          <>
            <button type="button" onClick={() => dismiss()} className="min-h-11 rounded-xl px-4 text-sm font-semibold">{t('common.cancel')}</button>
            <button type="button" onClick={() => close(true)} className="min-h-11 rounded-xl px-4 text-sm font-semibold text-[var(--cp-surface)]" style={{ background: enabled ? 'var(--cp-danger)' : 'var(--cp-accent)' }}>{label}</button>
          </>
        ),
      })
      if (!confirmed) return
      const auth = await sudo(title, label)
      if (!auth) return
      setFailed(null)
      await mutate(async (current) => {
        await api.setEnabled(serviceId, !enabled, auth)
        return current?.map((item) => item.serviceId === serviceId ? { ...item, enabled: !enabled } : item)
      }, { revalidate: false })
    } catch {
      setFailed(serviceId)
      void mutate()
    } finally {
      setBusy(null)
    }
  }

  return (
    <section data-testid="app-service-system">
      <SectionHeading title={t('appService.layer.system')} count={data?.length} description={t('appServiceManage.system.description')} />
      {error ? (
        <div role="alert" className="flex items-center justify-between gap-3 text-sm text-[var(--cp-danger)]">
          {t('appServiceManage.system.loadFailed')}
          <button type="button" className="min-h-11 px-3 font-semibold" onClick={() => void mutate()}>{t('common.retry')}</button>
        </div>
      ) : !data ? <LoadingOrb size={18} /> : !data.length ? (
        <p className="text-sm text-[var(--cp-muted)]">{t('appServiceManage.system.empty')}</p>
      ) : (
        <ul className="divide-y divide-[var(--cp-border)] overflow-hidden rounded-[18px] border border-[var(--cp-border)] bg-[var(--cp-surface)]">
          {data.map((service) => (
            <li key={service.serviceId} data-testid={`app-service-system-${service.serviceId}`} className="flex items-center justify-between gap-3 px-4 py-3">
              <div className="min-w-0">
                <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                  <span className="break-all text-sm font-semibold">{service.serviceId}</span>
                  <span className="inline-flex items-center gap-1.5 text-xs" style={{ color: service.enabled ? 'var(--cp-success)' : 'var(--cp-muted)' }}>
                    <span className="size-1.5 rounded-full bg-current" aria-hidden="true" />
                    {t(service.enabled ? 'appServiceManage.system.enabled' : 'appServiceManage.system.disabled')}
                  </span>
                </div>
                <p className="mt-1 text-xs leading-5 text-[var(--cp-muted)]">{t(`appServiceManage.system.impact.${service.serviceId}`, service.serviceId)}</p>
                {failed === service.serviceId && <p role="alert" className="mt-1 text-xs text-[var(--cp-danger)]">{t('appServiceManage.system.saveFailed')}</p>}
              </div>
              <button
                type="button"
                disabled={busy !== null}
                aria-busy={busy === service.serviceId}
                onClick={() => void change(service)}
                className="min-h-11 shrink-0 rounded-xl border border-[var(--cp-border)] px-4 text-sm font-semibold disabled:opacity-50"
                style={{ color: service.enabled ? 'var(--cp-text)' : 'var(--cp-accent)' }}
              >
                {t(service.enabled ? 'appServiceManage.system.disable' : 'appServiceManage.system.enable')}
                <span className="sr-only"> {service.serviceId}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}

function ServiceLedger({ services }: { services: AppServiceItem[] }) {
  const { t } = useI18n()
  const serviceText = useServiceText()
  return (
    <div
      className="overflow-hidden rounded-[18px]"
      style={{ border: '1px solid var(--cp-border)' }}
    >
      {services.map((service, index) => (
        <div
          key={service.id}
          className="grid min-h-16 grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 gap-y-1 px-4 py-3 sm:grid-cols-[minmax(190px,0.8fr)_minmax(220px,1.25fr)_auto]"
          style={{
            background:
              index % 2 === 0
                ? 'var(--cp-surface)'
                : 'color-mix(in srgb, var(--cp-surface-2) 56%, var(--cp-surface))',
            borderTop: index === 0 ? undefined : '1px solid var(--cp-border)',
          }}
        >
          <div className="min-w-0">
            <div
              className="truncate text-sm font-semibold"
              style={{ color: 'var(--cp-text)' }}
            >
              {serviceText(service).title}
            </div>
            <div
              className="mt-0.5 truncate text-[11px] tabular-nums"
              style={{ color: 'var(--cp-muted)' }}
            >
              v{service.version} ·{' '}
              {service.serviceInfo.node ??
                t('appService.home.localNode', 'Local node')}
            </div>
          </div>
          <p
            className="col-span-2 row-start-2 truncate text-xs sm:col-span-1 sm:col-start-2 sm:row-start-1"
            style={{ color: 'var(--cp-muted)' }}
          >
            {serviceText(service).summary}
          </p>
          <div className="col-start-2 row-start-1 sm:col-start-3">
            <StatusBadge service={service} />
          </div>
        </div>
      ))}
    </div>
  )
}

/** Finished tasks shown as banners; older ones stay reachable via Task Center. */
const RECENT_FINISHED_BANNERS = 3

function bannerTasks(tasks: AppTaskView[]): AppTaskView[] {
  // `tasks` is sorted by updatedAt desc.
  let finished = 0
  const done = (task: AppTaskView) => ['succeeded', 'failed', 'canceled'].includes(task.state)
  return tasks.filter(
    (task) => !done(task) || finished++ < RECENT_FINISHED_BANNERS,
  )
}

/** What a task bar entry says: an install keeps the installer's words, the other kinds their own. */
function taskMessage(task: AppTaskView): string {
  if (task.kind === 'install') {
    return {
      succeeded: 'app22.installComplete',
      failed: 'app22.installFailed',
      canceled: 'app22.installCanceled',
      waiting: 'app22.installWaiting',
      running: 'app22.executing',
      unknown: 'appServiceManage.tasks.unknown',
    }[task.state]
  }
  return task.state === 'running'
    ? `appServiceManage.tasks.${task.kind}`
    : `appServiceManage.tasks.${task.state}`
}

function ActiveTaskBanner({
  task,
  onOpen,
}: {
  task: AppTaskView
  onOpen: (() => void) | null
}) {
  const { t } = useI18n()
  return (
    <section
      data-testid="app-service-active-task"
      data-kind={task.kind}
      data-state={task.state}
      className="flex flex-wrap items-center justify-between gap-3 rounded-[20px] border border-[var(--cp-border)] bg-[var(--cp-surface)] p-4"
    >
      <div className="min-w-0 flex-1">
        <h2 className="break-words text-sm font-semibold">{task.title}</h2>
        <p className="mt-1 break-all text-xs text-[var(--cp-muted)]">
          {task.taskId}
        </p>
        <p className="mt-2 text-xs">{t(taskMessage(task))}</p>
      </div>
      {onOpen && (
        <button
          type="button"
          onClick={onOpen}
          className="min-h-11 rounded-xl bg-[var(--cp-accent)] px-4 text-sm font-semibold text-[var(--cp-surface)]"
        >
          {t(task.followInInstaller ? 'app22.viewTask' : 'appServiceManage.tasks.open')}
        </button>
      )}
    </section>
  )
}

const openInTaskCenter = (taskId: string) =>
  desktopUIStore.openAppWindow('task-center', { launch: { requestId: crypto.randomUUID(), payload: { taskId } } })

function LoadingState() {
  const { t } = useI18n()
  return (
    <div
      className="space-y-6"
      aria-label={t('appService.state.loading', 'Loading application services')}
    >
      <div
        className="h-24 animate-pulse rounded-[20px]"
        style={{ background: 'var(--cp-surface)' }}
      />
      <div className="grid gap-3 md:grid-cols-2">
        {[0, 1, 2, 3].map((item) => (
          <div
            key={item}
            className="h-40 animate-pulse rounded-[20px]"
            style={{ background: 'var(--cp-surface)' }}
          />
        ))}
      </div>
    </div>
  )
}

function ErrorState({ onRetry }: { onRetry: () => void }) {
  const { t } = useI18n()
  return (
    <div className="mx-auto flex max-w-xl flex-col items-start py-16">
      <AlertTriangle size={24} style={{ color: 'var(--cp-danger)' }} />
      <h2
        className="mt-4 font-display text-lg font-semibold"
        style={{ color: 'var(--cp-text)' }}
      >
        {t('appService.state.errorTitle', 'App Service data is unavailable')}
      </h2>
      <p
        className="mt-2 text-sm leading-6"
        style={{ color: 'var(--cp-muted)' }}
      >
        {t(
          'appService.state.errorBody',
          'The runtime snapshot could not be loaded. Retry without changing any application state.',
        )}
      </p>
      <button
        type="button"
        onClick={onRetry}
        className="mt-5 inline-flex min-h-11 items-center gap-2 rounded-xl px-4 text-sm font-semibold"
        style={{ background: 'var(--cp-accent)', color: 'var(--cp-surface)' }}
      >
        <RotateCcw size={15} aria-hidden="true" />
        {t('common.retry', 'Retry')}
      </button>
    </div>
  )
}

function EmptyApps({ onAdd }: { onAdd: () => void }) {
  const { t } = useI18n()
  return (
    <div
      className="flex flex-col items-start rounded-[20px] px-5 py-8"
      style={{
        background: 'var(--cp-surface)',
        border: '1px dashed var(--cp-border)',
      }}
    >
      <Boxes size={24} style={{ color: 'var(--cp-accent)' }} />
      <h3
        className="mt-4 text-sm font-semibold"
        style={{ color: 'var(--cp-text)' }}
      >
        {t('appService.state.emptyTitle', 'No applications are installed')}
      </h3>
      <p
        className="mt-1 max-w-lg text-xs leading-5"
        style={{ color: 'var(--cp-muted)' }}
      >
        {t(
          'appService.state.emptyBody',
          'Add an App DID, App Meta URL, or .pikg package to begin managing it here.',
        )}
      </p>
      <button
        type="button"
        onClick={onAdd}
        className="mt-4 inline-flex min-h-11 items-center gap-2 rounded-xl px-4 text-sm font-semibold"
        style={{ background: 'var(--cp-accent)', color: 'var(--cp-surface)' }}
      >
        <Plus size={16} aria-hidden="true" />
        {t('appService.home.addApp', 'Add app')}
      </button>
    </div>
  )
}

interface HomePageProps {
  onNavigate: (nav: AppServiceNav) => void
  onOpenInstaller: (params: AppInstallerDialogParams) => Promise<void>
}

export function HomePage({ onNavigate, onOpenInstaller }: HomePageProps) {
  const store = useAppServiceStore()
  const { t } = useI18n()
  const tasks = useAppTasks()
  const apps = store.getByLayer('app')
  const { isAdmin } = useManagementAccess()
  const kernelServices = store.getByLayer('kernel')

  const openInstaller = () => onNavigate({ page: 'install' })
  const openShelf = () => onNavigate({ page: 'shelf' })
  // A phone's title row already names the App: its heading goes, and Add app leads the window's menu.
  const isMobile = useFormFactor() === 'mobile'
  useWindowMenu(
    isMobile
      ? [
          { id: 'add', icon: 'add', label: t('appService.home.addApp', 'Add app') },
          { id: 'shelf', icon: 'archive', label: t('appServiceManage.shelf.nav') },
        ]
      : [],
    (id) => (id === 'shelf' ? openShelf() : openInstaller()),
  )

  return (
    <div className="space-y-8">
      {!isMobile && (
        <header className="flex items-start justify-between gap-5">
          <div className="min-w-0">
            <div
              className="flex items-center gap-2 text-[11px] font-semibold uppercase tracking-[0.18em]"
              style={{ color: 'var(--cp-muted)' }}
            >
              <ServerCog size={14} aria-hidden="true" />
              {t('appService.home.kicker', 'System control plane')}
            </div>
            <h1
              className="mt-2 font-display text-2xl font-semibold"
              style={{ color: 'var(--cp-text)' }}
            >
              {t('appService.title', 'App Service')}
            </h1>
            <p
              className="mt-1 max-w-xl text-sm leading-6"
              style={{ color: 'var(--cp-muted)' }}
            >
              {t(
                'appService.subtitle',
                'Install applications, observe runtime state, and understand failures.',
              )}
            </p>
          </div>
          <div className="flex shrink-0 flex-wrap justify-end gap-2">
            <button
              type="button"
              onClick={openShelf}
              data-testid="app-service-open-shelf"
              className="inline-flex min-h-11 items-center gap-2 rounded-xl px-3.5 text-sm font-semibold"
              style={{ background: 'var(--cp-surface)', color: 'var(--cp-text)', border: '1px solid var(--cp-border)' }}
            >
              <PackageOpen size={16} aria-hidden="true" />
              {t('appServiceManage.shelf.nav')}
            </button>
            <button
              type="button"
              onClick={openInstaller}
              className="inline-flex min-h-11 shrink-0 items-center gap-2 rounded-xl px-3.5 text-sm font-semibold sm:px-4"
              aria-label={t('appService.home.addApp', 'Add app')}
              style={{ background: 'var(--cp-accent)', color: 'var(--cp-surface)' }}
            >
              <Plus size={18} aria-hidden="true" />
              <span className="hidden sm:inline">
                {t('appService.home.addApp', 'Add app')}
              </span>
            </button>
          </div>
        </header>
      )}

      {store.viewStatus === 'loading' && <LoadingState />}
      {store.viewStatus === 'error' && (
        <ErrorState onRetry={() => store.retryLoad()} />
      )}

      {store.viewStatus === 'ready' && (
        <>
          <p className="text-xs leading-5 text-[var(--cp-muted)]">
            {t(
              !isMockRuntime() ? 'app22.visibility.real' : store.scope.role === 'admin'
                ? 'app22.visibility.admin'
                : 'app22.visibility.user',
            )}
          </p>
          {Object.values(store.drafts).map((draft) => (
            <section
              key={draft.draft_id}
              className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-[var(--cp-border)] p-4"
            >
              <span className="min-w-0 break-all text-sm">
                {draft.app.show_name} · {t('app22.draftHint')}
              </span>
              <button
                type="button"
                className="min-h-11 rounded-xl border border-[var(--cp-border)] px-4"
                onClick={() =>
                  void onOpenInstaller({ draft_id: draft.draft_id })
                }
              >
                {t('app22.restoreDraft')}
              </button>
            </section>
          ))}
          {bannerTasks(tasks).map((task) => (
            <ActiveTaskBanner
              key={task.taskId}
              task={task}
              onOpen={
                task.followInInstaller
                  ? () => void onOpenInstaller({ task_id: task.taskId })
                  : isMockRuntime()
                    ? null
                    : () => openInTaskCenter(task.taskId)
              }
            />
          ))}

          <section>
            <SectionHeading
              title={t('appService.layer.apps', 'Applications')}
              count={apps.length}
              description={t(
                'appService.layer.appsDescription',
                'Installed apps and their current runtime state.',
              )}
            />
            {apps.length === 0 ? (
              <EmptyApps onAdd={openInstaller} />
            ) : (
              <div className="grid gap-3 md:grid-cols-2">
                {apps.map((service) => (
                  <AppCard
                    key={service.id}
                    service={service}
                    onOpen={() =>
                      onNavigate({ page: 'detail', serviceId: service.id })
                    }
                  />
                ))}
              </div>
            )}
          </section>
        </>
      )}
      {isAdmin && <SystemServices />}
      {store.viewStatus === 'ready' && kernelServices.length > 0 && (
        <section>
          <SectionHeading
            title={t('appService.layer.kernel', 'Kernel')}
            count={kernelServices.length}
            description={t(
              'appService.layer.kernelDescription',
              'Low-level node services are shown as read-only runtime information.',
            )}
          />
          <ServiceLedger services={kernelServices} />
        </section>
      )}
    </div>
  )
}
