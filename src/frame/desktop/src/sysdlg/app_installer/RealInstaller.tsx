import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { FileArchive, X } from 'lucide-react'
import { useI18n } from '../../i18n/provider'
import { useWindowDialog } from '../../desktop/windows/dialogs'
import { useMobileBackHandler } from '../../desktop/windows/MobileNavContext'
import { fetchCurrentAccount } from '../../api/account'
import { getObjectAccess } from '../../components/conversation/history/objectAccess'
import { desktopUIStore } from '../../models/DesktopUIDataModel'
import { openAppRequest } from '../../app/openApp'
import { openSettings } from '../../app/settings/launch'
import { pickPackage } from './pick'
import { precheckLocalPackage } from './precheck'
import { AppFlow } from './AppFlow'
import { ModelFlow } from './ModelFlow'
import { AgentTemplateFlow, AiwsFlow, ExtToolsFlow, SkillsFlow, type DoneAction } from './KindFlows'
import { MaintenanceFlow } from './MaintenanceFlow'
import { PackageSummary } from './Summary'
import { TaskView } from './TaskView'
import { PIKG_MIME, type AppInstallerDialogResult, type PikgInstalledResult, type PikgInstallerLaunch } from './launch'
import { inspect, releaseStaging, stageLocalFile, stageNamedObject, stageZoneFile, toInstallerError, type InspectSource, type InstallerCallError } from './rpc'
import { appIdOf, callerMayInstall, isModelApp, landingKind, type InspectedPackage } from './session'
import { Busy, Button, CallError, Footer } from './ui'
import type { PikgLandingKind, PikgSourceRef, StagedPikg, WireSubmitResult } from './wire'

type Stage =
  | { step: 'pick' }
  | { step: 'staging'; name: string; percent: number | null }
  | { step: 'inspecting'; name: string }
  | { step: 'package'; pkg: InspectedPackage }
  | { step: 'task'; taskId: string }
  | { step: 'maintenance'; kind: 'reconfigure' | 'rollback'; appInstanceId: string }
  | { step: 'error'; error: InstallerCallError }

const baseName = (path: string) => path.slice(path.lastIndexOf('/') + 1) || path

async function openInstalledApp(appInstanceId: string) {
  await desktopUIStore.refreshApps().catch(() => {})
  return openAppRequest({ app: appInstanceId }).ok
}

/** A model App has no window of its own: AI Center's Models page manages it. */
const openModels = () => desktopUIStore.openAppWindow('ai-center', { launch: { requestId: crypto.randomUUID(), payload: { page: 'models' } } })

/**
 * The installer dialog over the real backend: the package is staged where it is (a Zone file is read by the server,
 * I7), inspected, and routed by its kind to one of the five confirmation pages of §3.6. A non-administrator sees the
 * inspection and stops at "needs an administrator" (§3.7).
 */
export function RealInstaller({ launch, onResult, onTaskCreated, page = false, shell = true }: {
  launch: PikgInstallerLaunch
  onResult: (result: AppInstallerDialogResult) => void
  onTaskCreated?: (taskId: string) => void
  /** A page of a phone window: the window's title row names it and its Back closes it. */
  page?: boolean
  /** Whether Desktop windows can be opened from here (not on a standalone App's embed page). */
  shell?: boolean
}) {
  const { t } = useI18n()
  const windowDialog = useWindowDialog()
  const initial = useMemo<Stage>(() =>
    'taskId' in launch ? { step: 'task', taskId: launch.taskId }
      : 'reconfigure' in launch ? { step: 'maintenance', kind: 'reconfigure', appInstanceId: launch.reconfigure }
      : 'rollback' in launch ? { step: 'maintenance', kind: 'rollback', appInstanceId: launch.rollback }
      : 'pick' in launch ? { step: 'pick' }
      : { step: 'inspecting', name: 'identifier' in launch ? launch.identifier : 'file' in launch ? launch.file.name : 'object' in launch ? launch.object.name : baseName(launch.zonePath) },
  // eslint-disable-next-line react-hooks/exhaustive-deps -- one dialog per launch
  [])
  const [stage, setStage] = useState<Stage>(initial)
  const [account, setAccount] = useState<{ user_id: string; user_type: string } | null>(null)
  const [installed, setInstalled] = useState<PikgInstalledResult | null>(null)
  const staged = useRef<string | null>(null)
  const submitted = useRef(false)
  const abort = useRef<AbortController | null>(null)
  const expectKind: PikgLandingKind | undefined = 'expectKind' in launch ? launch.expectKind : undefined
  const agentId = 'agentId' in launch ? launch.agentId : undefined
  const forPackage = !('taskId' in launch) && !('reconfigure' in launch) && !('rollback' in launch)

  const release = useCallback(() => {
    const handle = staged.current
    staged.current = null
    if (handle && !submitted.current) void releaseStaging(handle).catch(error => console.warn('PIKG staging release failed; the handle will expire:', error))
  }, [])
  useEffect(() => () => { abort.current?.abort(); release() }, [release])
  useEffect(() => {
    if (!forPackage) return
    let live = true
    void fetchCurrentAccount().then(value => { if (live && value) setAccount({ user_id: value.user_id, user_type: value.user_type }) }, () => {})
    return () => { live = false }
  }, [forPackage])

  const load = useCallback(async (name: string, origin: PikgSourceRef, stageIt: ((signal: AbortSignal) => Promise<StagedPikg>) | null, source: InspectSource | null) => {
    abort.current?.abort()
    release()
    submitted.current = false
    const controller = new AbortController()
    abort.current = controller
    try {
      let staging: StagedPikg | null = null
      if (stageIt) {
        setStage({ step: 'staging', name, percent: null })
        staging = await stageIt(controller.signal)
        if (controller.signal.aborted) { void releaseStaging(staging.handle).catch(() => {}); return }
        staged.current = staging.handle
      }
      setStage({ step: 'inspecting', name })
      const inspectSource: InspectSource = staging ? { staging_handle: staging.handle } : source!
      const inspection = await inspect(inspectSource)
      if (controller.signal.aborted) return
      setStage({ step: 'package', pkg: { source: inspectSource, staged: staging, inspection, name, origin } })
    } catch (cause) {
      if (!controller.signal.aborted) setStage({ step: 'error', error: toInstallerError('apps.inspect', cause) })
    }
  }, [release])

  const fromFile = useCallback(async (file: File, origin: PikgSourceRef) => {
    // Not a package: said here, before the bytes leave this device.
    const invalid = await precheckLocalPackage(file)
    if (invalid) { setStage({ step: 'error', error: invalid }); return }
    await load(file.name, origin, signal =>
      stageLocalFile(file, origin, signal, percent => setStage(current => current.step === 'staging' ? { ...current, percent } : current)), null)
  }, [load])
  const fromZone = useCallback((path: string, origin: PikgSourceRef) => load(baseName(path), origin, () => stageZoneFile(path, origin), null), [load])
  const fromObject = useCallback(async (object: { objId: string; name: string; size?: number; context?: string }, origin: PikgSourceRef) => {
    const access = getObjectAccess()
    await load(object.name, origin, async signal => {
      // An attachment is made readable to the viewer's own session; the server then reads it from the named store.
      try {
        const size = object.size ?? (access ? (await access.describe(object.objId, object.context)).size : undefined)
        const readable = access?.prepareSave && object.context ? (await access.prepareSave(object.objId, object.context)).objId : object.objId
        if (size === undefined) throw new Error('unknown size')
        return await stageNamedObject(readable, size, origin)
      } catch (direct) {
        if (!access) throw direct
        const url = await access.contentUrl(object.objId, object.context)
        const blob = await fetch(url, { signal }).then(response => { if (!response.ok) throw new Error(`HTTP ${response.status}`); return response.blob() })
        return stageLocalFile(new File([blob], object.name, { type: PIKG_MIME }), origin, signal, () => {})
      }
    }, null)
  }, [load])

  const pick = useCallback(async () => {
    const picked = await pickPackage(windowDialog, t('appInstaller.pick.title', 'Choose an application package'))
    if (!picked) return
    if (picked.kind === 'file') void fromFile(picked.file, { kind: 'upload' })
    else if (picked.kind === 'zone') void fromZone(picked.path, { kind: 'zone_file' })
    else void fromObject({ objId: picked.objId, name: picked.name, size: picked.size }, { kind: 'zone_file' })
  }, [fromFile, fromObject, fromZone, t, windowDialog])

  const started = useRef(false)
  useEffect(() => {
    if (started.current) return
    started.current = true
    void Promise.resolve().then(() => {
      if ('pick' in launch) void pick()
    else if ('file' in launch) void fromFile(launch.file, launch.source ?? { kind: 'upload' })
    else if ('zonePath' in launch) void fromZone(launch.zonePath, launch.source ?? { kind: 'zone_file' })
    else if ('object' in launch) void fromObject(launch.object, launch.source ?? { kind: 'message' })
      else if ('identifier' in launch) void load(launch.identifier, { kind: 'link', ...(launch.ref ? { referrer: launch.ref } : {}) }, null, { identifier: launch.identifier, ...(launch.ref ? { referrer: launch.ref } : {}) })
    })
  }, [fromFile, fromObject, fromZone, launch, load, pick])

  const followTask = (taskId: string) => {
    setStage({ step: 'task', taskId })
    onTaskCreated?.(taskId)
  }
  // Closing unmounts the dialog, which stops what is under way and releases an unused staging handle.
  const close = () => {
    if (installed) onResult(installed)
    else if (stage.step === 'task') onResult({ action: 'background' })
    else onResult({ action: 'close' })
  }
  useMobileBackHandler(page ? close : null)
  const onSubmitted = (pkg: InspectedPackage, result: WireSubmitResult) => {
    submitted.current = true
    if (result.task_id) {
      setInstalled({ action: 'installed', kind: 'app', app_id: appIdOf(pkg.inspection), version: pkg.inspection.plan.app.version, detail: pkg.inspection.plan.app_instance_id })
      followTask(result.task_id)
    } else onResult({ action: 'view-app', serviceId: result.app_instance_id ?? pkg.inspection.plan.app_instance_id })
  }
  const closeWith = (result: PikgInstalledResult): DoneAction => ({ label: t('common.close'), testId: 'app-installer-done-close', run: () => onResult(result) })
  const doneActions = (result: PikgInstalledResult): DoneAction[] => {
    if (!shell) return [closeWith(result)]
    switch (result.kind) {
      case 'agent_template':
        return [closeWith(result), { label: t('appInstaller.done.createAgent', 'Create an Agent with it'), primary: true, testId: 'app-installer-done-create-agent', run: () => {
          desktopUIStore.openAppWindow('agent-setup', { launch: { requestId: crypto.randomUUID(), payload: { source: 'users_agents', ...(result.detail ? { template_id: result.detail } : {}) } } })
          onResult(result)
        } }]
      case 'aiws':
        return [closeWith(result),
          { label: t('appInstaller.done.newFromTemplate', 'New from template'), testId: 'app-installer-done-new-from-template', run: () => {
            desktopUIStore.openAppWindow('aiworkspace', { launch: { requestId: crypto.randomUUID(), payload: { action: 'new_from_template', ...(result.detail ? { pkg_id: result.detail } : {}) } } })
            onResult(result)
          } },
          { label: t('appInstaller.done.openAiws', 'Open AI Workspace'), primary: true, testId: 'app-installer-done-open-aiws', run: () => { desktopUIStore.openAppWindow('aiworkspace'); onResult(result) } }]
      case 'ext_tools':
        return [closeWith(result), { label: t('appInstaller.done.openExtTools', 'Open extension tools'), primary: true, testId: 'app-installer-done-open-ext', run: () => { openSettings('ext-tools'); onResult(result) } }]
      default:
        return [closeWith(result)]
    }
  }
  const openSkills = (agentAppInstanceId: string | null, result: PikgInstalledResult) => {
    if (!agentAppInstanceId || !openAppRequest({ app: agentAppInstanceId, path: '/#/skills' }).ok) desktopUIStore.setSnackbar(t('appInstaller.done.skillsUnavailable', 'The Agent’s page could not be opened.'))
    onResult(result)
  }

  const renderPackage = (pkg: InspectedPackage) => {
    const kind = landingKind(pkg.inspection)
    const mayInstall = callerMayInstall(pkg.inspection, account?.user_type ?? null)
    const props = { pkg, mayInstall, userId: account?.user_id ?? null, agentId, onInstalled: setInstalled, doneActions, onClose: close }
    const flow = kind === 'app' && isModelApp(pkg.inspection) ? (
      <ModelFlow pkg={pkg} mayInstall={mayInstall} onSubmitted={result => onSubmitted(pkg, result)}
        onOpenModels={shell ? () => { openModels(); onResult({ action: 'close' }) } : undefined} />
    ) : kind === 'app' ? (
      <AppFlow
        pkg={pkg}
        mayInstall={mayInstall}
        onInspection={inspection => setStage({ step: 'package', pkg: { ...pkg, inspection } })}
        onSubmitted={result => onSubmitted(pkg, result)}
        onOpenApp={serviceId => onResult({ action: 'view-app', serviceId })}
      />
    ) : kind === 'agent_template' ? <AgentTemplateFlow {...props} />
      : kind === 'aiws' ? <AiwsFlow {...props} />
      : kind === 'agent_skills' ? <SkillsFlow {...props} onOpenSkills={shell ? openSkills : undefined} />
      : <ExtToolsFlow {...props} />
    return (
      <div className="space-y-6">
        <PackageSummary pkg={pkg} expectKind={expectKind} mayInstall={mayInstall} />
        {flow}
      </div>
    )
  }

  let body
  switch (stage.step) {
    case 'pick':
      body = (
        <div className="space-y-4" data-testid="app-installer-pick">
          <p className="text-sm text-[var(--cp-muted)]">{t('appInstaller.pick.hint', 'Choose a .pikg package from your Zone or from this device.')}</p>
          <Footer>
            <Button onClick={close}>{t('common.cancel')}</Button>
            <Button primary testId="app-installer-pick" onClick={() => void pick()}><FileArchive size={16} aria-hidden />{t('appInstaller.pick.choose', 'Choose package')}</Button>
          </Footer>
        </div>
      )
      break
    case 'staging':
      body = (
        <div className="space-y-3" data-testid="app-installer-staging">
          <Busy label={t('appInstaller.staging', 'Preparing {{name}}…', { name: stage.name })} />
          {stage.percent !== null ? <progress className="w-full" value={stage.percent} max={100} aria-label={t('app22.source.importing')} /> : null}
          <Footer><Button onClick={close}>{t('common.cancel')}</Button></Footer>
        </div>
      )
      break
    case 'inspecting':
      body = <Busy label={t('appInstaller.inspecting', 'Checking {{name}}…', { name: stage.name })} />
      break
    case 'package':
      body = renderPackage(stage.pkg)
      break
    case 'task':
      body = <TaskView key={stage.taskId} taskId={stage.taskId} onFollow={followTask} onBackground={() => onResult(installed ?? { action: 'background' })}
        onOpenApp={serviceId => { void openInstalledApp(serviceId).then(opened => onResult(opened ? (installed ?? { action: 'close' }) : { action: 'view-app', serviceId })) }}
        onOpenModels={shell ? () => { openModels(); onResult(installed ?? { action: 'close' }) } : undefined} />
      break
    case 'maintenance':
      body = <MaintenanceFlow kind={stage.kind} appInstanceId={stage.appInstanceId} onTask={taskId => { submitted.current = true; followTask(taskId) }} onClose={close} />
      break
    case 'error':
      body = (
        <div className="space-y-4" data-testid="app-installer-launch-error">
          <CallError error={stage.error} />
          <Footer>
            <Button onClick={close}>{t('common.close')}</Button>
            {forPackage && !('identifier' in launch) ? <Button primary onClick={() => onResult({ action: 'change-source' })}>{t('appInstaller.pick.other', 'Choose another package')}</Button> : null}
          </Footer>
        </div>
      )
  }
  if (page) return <section data-testid="app-installer-dialog" data-real="true" className="min-w-0 space-y-5 overflow-y-auto p-4 text-[var(--cp-text)]">{body}</section>
  return (
    <section data-testid="app-installer-dialog" data-real="true" className="min-h-[min(26rem,calc(100dvh-8rem))] min-w-0 rounded-[16px] border border-[var(--cp-border)] bg-[var(--cp-surface)] text-[var(--cp-text)] shadow-[var(--cp-window-shadow)] max-sm:rounded-none max-sm:border-0 max-sm:shadow-none">
      <header className="flex items-start justify-between gap-3 border-b border-[var(--cp-border)] p-4 sm:p-5">
        <div className="min-w-0">
          <h1 className="text-lg font-medium">{t('appInstaller.title', 'Install a package')}</h1>
          <p className="mt-1 text-xs text-[var(--cp-muted)]">{t(stage.step === 'task' ? 'app22.taskHint' : 'appInstaller.hint', 'Nothing is installed until an administrator confirms.')}</p>
        </div>
        <button type="button" onClick={close} aria-label={t('common.close')} className="flex size-11 shrink-0 items-center justify-center rounded-xl">
          <X size={19} />
        </button>
      </header>
      <div className="space-y-5 p-4 sm:p-6">{body}</div>
    </section>
  )
}
