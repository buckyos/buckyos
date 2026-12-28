import { useEffect, useRef, useState, type ReactNode } from 'react'
import { CheckCircle2 } from 'lucide-react'
import { useI18n } from '../../i18n/provider'
import { useMobileBackHandler } from '../../desktop/windows/MobileNavContext'
import { NOTIFY_PERMISSION } from '@buckyos/desktop-shared/permissions'
import {
  extToolsEnable,
  extToolsImport,
  extToolsPlan,
  extToolsPreview,
  listOwnAgents,
  skillsInstall,
  skillsInstallPlan,
  submit,
  toInstallerError,
  type InstallerCallError,
} from './rpc'
import { appIdOf, isSatisfied, newIdempotencyKey, packageBlockers, type InspectedPackage } from './session'
import { Busy, Button, CallError, Dot, Footer, formatBytes, localized, Notice, Row, Section } from './ui'
import { useApproval } from './useApproval'
import type { PikgInstalledResult } from './launch'
import type { AiwsPackageContents, PikgPackageCheck, ExtToolsImportResult, ExtToolsManifest, ExtToolsPlanResult, OwnAgent, SkillInstallPlan, WireInspection, WireSubmitResult } from './wire'

export interface DoneAction { label: string; primary?: boolean; testId?: string; run: () => void }

export interface FlowProps {
  pkg: InspectedPackage
  mayInstall: boolean
  userId: string | null
  agentId?: string
  onInstalled: (result: PikgInstalledResult) => void
  /** What the person can do next once it is installed (§3.6, last column). */
  doneActions: (result: PikgInstalledResult) => DoneAction[]
  onClose: () => void
}

function useAlive() {
  const alive = useRef(true)
  useEffect(() => { alive.current = true; return () => { alive.current = false } }, [])
  return alive
}

export function DoneView({ title, children, actions }: { title: string; children?: ReactNode; actions: DoneAction[] }) {
  return (
    <section data-testid="app-installer-done" className="space-y-4">
      <div className="flex items-start gap-3">
        <CheckCircle2 size={24} className="shrink-0 text-[var(--cp-success)]" aria-hidden />
        <h2 className="text-lg font-semibold">{title}</h2>
      </div>
      {children}
      <Footer>
        {actions.map(action => <Button key={action.label} primary={action.primary} testId={action.testId} onClick={action.run}>{action.label}</Button>)}
      </Footer>
    </section>
  )
}

function PermissionList({ pkg }: { pkg: InspectedPackage }) {
  const { t } = useI18n()
  const permissions = pkg.inspection.plan.app_doc.permissions ?? []
  return (
    <Section title={t('app22.permissions')}>
      {permissions.length ? (
        <ul className="space-y-1 text-sm">
          {permissions.map(item => (
            <li key={item.scope_path} className="break-all">
              {item.scope_path === NOTIFY_PERMISSION ? t('permission.notify', 'Send you notifications') : item.scope_path}{item.actions?.length ? ` (${item.actions.join(', ')})` : ''} · {t(item.required ? 'app22.required' : 'app22.optional')}
            </li>
          ))}
        </ul>
      ) : <p className="text-sm text-[var(--cp-muted)]">{t('appInstaller.app.noPermissions', 'No permissions asked for.')}</p>}
    </Section>
  )
}

/** Shared by the kinds that go through `apps.submit` and land at once (Agent template, AI Workspace library). */
function useSubmitOnce(pkg: InspectedPackage, aud: string) {
  const approve = useApproval()
  const alive = useAlive()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<InstallerCallError | null>(null)
  const key = useRef(newIdempotencyKey('desktop'))
  const run = async (): Promise<WireSubmitResult | null> => {
    if (busy) return null
    setBusy(true)
    setError(null)
    try {
      const plan = pkg.inspection.plan
      const token = await approve(aud, plan.app.show_name)
      if (!token || !alive.current) return null
      return await submit(pkg.source, plan, {}, `${key.current}:${plan.plan_fingerprint}`, token)
    } catch (cause) {
      if (alive.current) setError(toInstallerError('apps.submit', cause))
      return null
    } finally {
      if (alive.current) setBusy(false)
    }
  }
  return { run, busy, error }
}

/** `agent` (§3.6, row 2): registers the template in the caller's template library; Agents are created from it later. */
export function AgentTemplateFlow({ pkg, mayInstall, onInstalled, doneActions }: FlowProps) {
  const { t } = useI18n()
  const { inspection } = pkg
  const doc = inspection.plan.app_doc
  const [done, setDone] = useState<PikgInstalledResult | null>(null)
  const { run, busy, error } = useSubmitOnce(pkg, 'apps.submit')
  const satisfied = isSatisfied(inspection)
  const update = !!inspection.landing?.installed
  const install = async () => {
    const result = await run()
    if (!result) return
    const installed: PikgInstalledResult = { action: 'installed', kind: 'agent_template', app_id: appIdOf(inspection), version: result.version ?? inspection.plan.app.version, ...(result.template_id ? { detail: result.template_id } : {}) }
    setDone(installed)
    onInstalled(installed)
  }
  if (done) {
    return <DoneView title={t(update ? 'appInstaller.template.updated' : 'appInstaller.template.added', update ? 'Template updated' : 'Template added')} actions={doneActions(done)}>
      {update ? <p className="text-sm text-[var(--cp-muted)]">{t('appInstaller.template.followers', 'Agents created from it that follow template updates are rebuilt with this version.')}</p> : null}
    </DoneView>
  }
  const requirements = [
    ...(doc.sdk_version ? [`runtime ≥ ${doc.sdk_version}`] : []),
    ...Object.entries(doc.req_capbilities ?? {}).map(([name, value]) => `${name} ≥ ${value}`),
  ]
  const params = inspection.high_risk_params ?? { container_param: doc.service_config_tips?.container_param, start_param: doc.service_config_tips?.start_param }
  // M8: the Loader's checks of `agent.toml` and the behaviors, at inspect or as `apps.submit`'s INVALID_PACKAGE.
  const refused = error?.code === 'INVALID_PACKAGE' ? (error.details as { package_check?: PikgPackageCheck } | undefined)?.package_check : undefined
  const check = refused ?? inspection.package_check ?? null
  const checkFailed = check?.ok === false || inspection.blockers?.includes('package_check_failed') === true
  const blocked = checkFailed || packageBlockers(inspection).length > 0
  return (
    <div className="space-y-5" data-testid="app-installer-template">
      {checkFailed ? (
        <Notice tone="danger" testId="app-installer-package-check" title={t('appInstaller.template.checkFailed', 'The template does not pass the Agent loader’s checks')}>
          <ul className="mt-1 space-y-1">
            {(check?.problems ?? []).map((problem, index) => (
              <li key={index} className="break-words"><code className="break-all text-xs">{problem.file}</code>: {problem.message}</li>
            ))}
          </ul>
        </Notice>
      ) : check?.skipped ? (
        <p data-testid="app-installer-package-check-skipped" className="text-xs leading-5 text-[var(--cp-muted)]">
          {t(`appInstaller.template.checkSkipped.${check.skipped}`, t('appInstaller.template.checkSkipped', 'The Agent loader’s checks could not run now; the template is checked again when an Agent is created from it.'))}
        </p>
      ) : null}
      <PermissionList pkg={pkg} />
      {requirements.length ? (
        <Section title={t('appInstaller.template.requirements', 'Runtime requirements')}>
          <ul className="text-sm">{requirements.map(item => <li key={item}>{item}</li>)}</ul>
        </Section>
      ) : null}
      {params.container_param || params.start_param ? (
        <Section title={t('app22.risky')} testId="app-installer-risky-params">
          {(['container_param', 'start_param'] as const).filter(key => params[key]).map(key => (
            <div key={key} className="text-sm">{t(`appInstaller.risk.${key}`, key)}<pre className="mt-1 whitespace-pre-wrap break-all rounded-lg bg-[var(--cp-surface-2)] p-2 text-xs">{params[key]}</pre></div>
          ))}
        </Section>
      ) : null}
      {update ? <Notice>{t('appInstaller.template.followers', 'Agents created from it that follow template updates are rebuilt with this version.')}</Notice> : null}
      {refused ? null : <CallError error={error} />}
      <Footer>
        <Button primary testId="app-installer-submit" disabled={busy || !mayInstall || satisfied || blocked} onClick={() => void install()}>
          {t(busy ? 'app22.submitting' : update ? 'appInstaller.template.update' : 'appInstaller.template.add', update ? 'Update template' : 'Add template')}
        </Button>
      </Footer>
    </div>
  )
}

const listOf = (value: unknown): Array<{ name: string; kind?: string }> =>
  Array.isArray(value) ? value.flatMap(item => typeof item === 'string' ? [{ name: item }]
    : item && typeof item === 'object' && typeof (item as { name?: unknown }).name === 'string' ? [{ name: (item as { name: string }).name, kind: typeof (item as { kind?: unknown }).kind === 'string' ? (item as { kind: string }).kind : undefined }]
    : []) : []

const textOf = (value: string | Record<string, string> | undefined, locale: string) => typeof value === 'string' ? value : localized(value, locale)

/** The controls and templates an aiws package carries, before it is installed (`apps.inspect` `contents`). */
function AiwsContents({ contents }: { contents: AiwsPackageContents }) {
  const { t, locale } = useI18n()
  return (
    <div className="space-y-4" data-testid="app-installer-aiws-contents">
      {contents.controls.length ? (
        <Section title={t('appInstaller.aiws.controls', 'Controls')}>
          <ul className="space-y-1 text-sm">
            {contents.controls.map((control, index) => (
              <li key={control.ident ?? index} data-control-kind={control.kind} className="break-words">
                {textOf(control.title, locale) || control.name || control.ident}
                {control.kind ? ` · ${t(`appInstaller.aiws.kind.${control.kind}`, control.kind)}` : ''}
                {control.version ? ` · v${control.version}` : ''}
                {control.kind === 'html' ? <span className="block text-xs text-[var(--cp-warning)]">{t('appInstaller.aiws.htmlControl', 'Runs its own code in your Workspace pages')}</span> : null}
              </li>
            ))}
          </ul>
        </Section>
      ) : null}
      {contents.workspace_templates.length ? (
        <Section title={t('appInstaller.aiws.templates', 'Templates')}>
          <ul className="space-y-1 text-sm">
            {contents.workspace_templates.map((template, index) => (
              <li key={template.id ?? index} className="break-words">
                {textOf(template.title, locale) || template.id}
                {template.category ? ` · ${t(`appInstaller.aiws.category.${template.category}`, template.category)}` : ''}
              </li>
            ))}
          </ul>
        </Section>
      ) : null}
    </div>
  )
}

const aiwsContentsOf = (value: WireInspection['contents']): AiwsPackageContents | null =>
  value && 'controls' in value && Array.isArray(value.controls) ? { controls: value.controls, workspace_templates: Array.isArray(value.workspace_templates) ? value.workspace_templates : [] } : null

/** `aiws` (§3.6, row 4): into the caller's AI Workspace library; a Workspace takes from there. */
export function AiwsFlow({ pkg, mayInstall, onInstalled, doneActions }: FlowProps) {
  const { t } = useI18n()
  const { inspection } = pkg
  const contents = aiwsContentsOf(inspection.contents)
  const [done, setDone] = useState<{ result: PikgInstalledResult; controls: Array<{ name: string; kind?: string }>; templates: Array<{ name: string }> } | null>(null)
  const { run, busy, error } = useSubmitOnce(pkg, 'apps.submit')
  const html = contents?.controls.some(control => control.kind === 'html') || inspection.trust?.risk_items?.includes('html_controls') || inspection.trust?.content_class === 'sandboxed_code'
  const satisfied = isSatisfied(inspection)
  const install = async () => {
    const result = await run()
    if (!result) return
    const installed: PikgInstalledResult = { action: 'installed', kind: 'aiws', app_id: appIdOf(inspection), version: result.version ?? inspection.plan.app.version, ...(result.pkg_id ? { detail: result.pkg_id } : {}) }
    setDone({ result: installed, controls: listOf(result.controls), templates: listOf(result.workspace_templates) })
    onInstalled(installed)
  }
  if (done) {
    return (
      <DoneView title={t('appInstaller.aiws.done', 'Added to your AI Workspace library')} actions={doneActions(done.result)}>
        {done.controls.length ? <Section title={t('appInstaller.aiws.controls', 'Controls')}><ul className="text-sm">{done.controls.map(item => <li key={item.name}>{item.name}{item.kind ? ` · ${item.kind}` : ''}</li>)}</ul></Section> : null}
        {done.templates.length ? <Section title={t('appInstaller.aiws.templates', 'Templates')}><ul className="text-sm">{done.templates.map(item => <li key={item.name}>{item.name}</li>)}</ul></Section> : null}
      </DoneView>
    )
  }
  return (
    <div className="space-y-5" data-testid="app-installer-aiws">
      <p className="text-sm text-[var(--cp-muted)]">{t('appInstaller.aiws.where', 'The controls and templates go into your AI Workspace library. A Workspace takes them from there when you add them.')}</p>
      {contents ? <AiwsContents contents={contents} /> : null}
      {html ? <Notice tone="warn" testId="app-installer-html-controls">{t('appInstaller.aiws.html', 'It has HTML controls: they run their own code in your Workspace pages.')}</Notice> : null}
      <CallError error={error} />
      <Footer>
        <Button primary testId="app-installer-submit" disabled={busy || !mayInstall || satisfied || packageBlockers(inspection).length > 0} onClick={() => void install()}>
          {t(busy ? 'app22.submitting' : 'appInstaller.aiws.add', 'Add to library')}
        </Button>
      </Footer>
    </div>
  )
}

/**
 * `agent_skills` (§3.6, row 3): first one of the caller's own Agents, then that Agent's plan (each skill, what it
 * replaces, the commands it misses, its risk), then the install. The Agent's service reads the staged package (XS1).
 */
/** `onOpenSkills` is false when the Agent's page could not be opened: the installer stays and says so. */
export function SkillsFlow({ pkg, mayInstall, userId, agentId, onInstalled, doneActions, onOpenSkills }: FlowProps & { onOpenSkills?: (agentAppInstanceId: string | null, result: PikgInstalledResult) => boolean }) {
  const { t } = useI18n()
  const alive = useAlive()
  const [agents, setAgents] = useState<OwnAgent[] | null>(null)
  const [agent, setAgent] = useState<string | null>(agentId ?? null)
  const [plan, setPlan] = useState<SkillInstallPlan | null>(null)
  const [busy, setBusy] = useState<'plan' | 'install' | null>(null)
  const [error, setError] = useState<InstallerCallError | null>(null)
  const [done, setDone] = useState<PikgInstalledResult | null>(null)
  const [openFailed, setOpenFailed] = useState(false)
  const ref = pkg.staged?.content_obj_id ? { content_obj_id: pkg.staged.content_obj_id, pikg_digest: pkg.staged.pikg_digest } : null
  useMobileBackHandler(plan && !busy && !done ? () => setPlan(null) : null)
  useEffect(() => {
    if (!userId) return
    let live = true
    void listOwnAgents(userId).then(list => {
      if (!live) return
      setAgents(list)
      setAgent(current => current && list.some(item => item.agent_id === current) ? current : list.length === 1 ? list[0].agent_id : current)
    }, cause => { if (live) { setAgents([]); setError(toInstallerError('agent.list', cause)) } })
    return () => { live = false }
  }, [userId])
  const loadPlan = async () => {
    if (!agent || !ref || busy) return
    setBusy('plan')
    setError(null)
    try {
      const next = await skillsInstallPlan(agent, ref)
      if (alive.current) setPlan(next)
    } catch (cause) {
      if (alive.current) setError(toInstallerError('skills.install_plan', cause))
    } finally {
      if (alive.current) setBusy(null)
    }
  }
  const install = async () => {
    if (!agent || !ref || !plan || busy) return
    setBusy('install')
    setError(null)
    try {
      await skillsInstall(agent, ref, plan.plan_digest, plan.skills.some(skill => skill.replaces))
      if (!alive.current) return
      const installed: PikgInstalledResult = { action: 'installed', kind: 'agent_skills', app_id: appIdOf(pkg.inspection), version: plan.version || pkg.inspection.plan.app.version, detail: agent }
      setDone(installed)
      onInstalled(installed)
    } catch (cause) {
      if (alive.current) setError(toInstallerError('skills.install', cause))
    } finally {
      if (alive.current) setBusy(null)
    }
  }
  const agentName = agents?.find(item => item.agent_id === agent)?.display_name ?? agent ?? ''
  if (done) {
    const appInstanceId = agents?.find(item => item.agent_id === agent)?.app_instance_id ?? null
    return <DoneView title={t('appInstaller.skills.done', 'Skills installed on {{agent}}', { agent: agentName })} actions={[
      ...doneActions(done),
      ...(onOpenSkills ? [{ label: t('appInstaller.done.openSkills', 'Open Skills page'), primary: true, testId: 'app-installer-done-open-skills', run: () => { if (!onOpenSkills(appInstanceId, done)) setOpenFailed(true) } }] : []),
    ]}>
      {openFailed ? <Notice tone="danger" testId="app-installer-skills-open-failed">{t('appInstaller.done.skillsUnavailable', 'The Agent’s page could not be opened.')}</Notice> : null}
    </DoneView>
  }
  if (!ref) return <Notice tone="danger" testId="app-installer-skills-unavailable">{t('appInstaller.skills.noPackage', 'This package was not staged as a file in the Zone, so an Agent cannot read it. Open it from a file.')}</Notice>
  if (plan) {
    const missing = (plan.command_status ?? []).flatMap(entry => {
      const status = entry.status as { missing?: string[] } | undefined
      return (status?.missing ?? []).map(command => `${entry.name}: ${command}`)
    })
    return (
      <div className="space-y-5" data-testid="app-installer-skills-plan">
        <dl className="rounded-xl bg-[var(--cp-surface-2)] px-4">
          <Row label={t('appInstaller.skills.agent', 'Agent')}>{agentName}</Row>
          <Row label={t('app22.version')}>{plan.landing?.installed && plan.landing.version_decision === 'upgrade' ? `${plan.landing.installed.version} → ` : ''}{plan.version}</Row>
          {plan.pikg?.trust ? <Row label={t('appInstaller.trust.security', 'Security level')}>{t(`appInstaller.security.${plan.pikg.trust.security_level}`, plan.pikg.trust.security_level)}{plan.pikg.trust.signer ? ` · ${plan.pikg.trust.signer.signer_did}` : ''}</Row> : null}
          {(() => {
            const level = plan.pikg?.trust.risk_level ?? plan.risk?.level
            return level ? <Row label={t('appInstaller.trust.risk', 'Risk level')}><span className="inline-flex items-center gap-2"><Dot tone={level === 'low' ? 'ok' : level === 'medium' ? 'warn' : 'danger'} />{t(`appInstaller.riskLevel.${level}`, level)}</span></Row> : null
          })()}
        </dl>
        {plan.blockers?.length ? (
          <Notice tone="danger" testId="app-installer-skills-blocked" title={t('appInstaller.blocker.version_rejected', 'This version cannot replace the installed one')}>
            {plan.landing?.version_rejection ? (plan.landing.version_rejection.code === 'downgrade'
              ? `${plan.landing.version_rejection.installed} → ${plan.landing.version_rejection.offered}`
              : plan.landing.version_rejection.version) : plan.blockers.join(', ')}
          </Notice>
        ) : null}
        <Section title={t('appInstaller.skills.skills', 'Skills')}>
          <ul className="space-y-1 text-sm">
            {plan.skills.map(skill => (
              <li key={`${skill.kind ?? ''}:${skill.name}`} className="break-words">
                {skill.name}{skill.kind ? ` · ${skill.kind}` : ''}
                {skill.replaces ? <span className="block text-xs text-[var(--cp-warning)]">{t('appInstaller.skills.replaces', 'Replaces the one from {{origin}}', { origin: skill.replaces })}</span> : null}
              </li>
            ))}
          </ul>
        </Section>
        {plan.removes?.length ? <Notice tone="warn" title={t('appInstaller.skills.removes', 'Removed with this version')}>{plan.removes.join(', ')}</Notice> : null}
        {missing.length ? <Notice tone="warn" title={t('appInstaller.skills.missing', 'Commands the Agent does not have yet')}><ul>{missing.map(item => <li key={item} className="break-all">{item}</li>)}</ul></Notice> : null}
        {plan.risk?.findings.length ? (
          <Section title={t('appInstaller.skills.findings', 'Findings')}>
            <ul className="space-y-1 text-sm">{plan.risk.findings.map((finding, index) => <li key={index} className="break-words">{finding.level} · {finding.where}: {finding.note}</li>)}</ul>
          </Section>
        ) : null}
        <CallError error={error} />
        <Footer>
          <Button disabled={busy !== null} onClick={() => setPlan(null)}>{t('common.back')}</Button>
          <Button primary testId="app-installer-submit" disabled={busy !== null || !mayInstall || !!plan.blockers?.length} onClick={() => void install()}>
            {t(busy === 'install' ? 'app22.submitting' : plan.skills.some(skill => skill.replaces) ? 'appInstaller.skills.replace' : 'appInstaller.skills.install', plan.skills.some(skill => skill.replaces) ? 'Replace and install' : 'Install skills')}
          </Button>
        </Footer>
      </div>
    )
  }
  return (
    <div className="space-y-5" data-testid="app-installer-skills">
      <Section title={t('appInstaller.skills.chooseAgent', 'Install on which of your Agents?')}>
        {agents === null ? <Busy label={t('appInstaller.skills.loadingAgents', 'Reading your Agents…')} /> : agents.length === 0 ? (
          <p className="text-sm text-[var(--cp-muted)]">{t('appInstaller.skills.noAgents', 'You have no Agent yet.')}</p>
        ) : (
          <div role="radiogroup" className="space-y-1">
            {agents.map(item => (
              <label key={item.agent_id} className="flex min-h-11 items-center gap-3 text-sm">
                <input type="radio" name="skills-agent" checked={agent === item.agent_id} onChange={() => setAgent(item.agent_id)} />
                <span className="min-w-0 break-all">{item.display_name}</span>
              </label>
            ))}
          </div>
        )}
      </Section>
      <CallError error={error} />
      <Footer>
        <Button primary testId="app-installer-skills-next" disabled={!agent || busy !== null || !mayInstall} onClick={() => void loadPlan()}>
          {t(busy === 'plan' ? 'app22.rechecking' : 'appInstaller.skills.review', 'Review the skills')}
        </Button>
      </Footer>
    </div>
  )
}

function ExtToolsManifestRows({ manifest }: { manifest: ExtToolsManifest }) {
  const { t, locale } = useI18n()
  return (
    <dl className="rounded-xl bg-[var(--cp-surface-2)] px-4" data-testid="app-installer-ext-manifest">
      <Row label={t('appInstaller.ext.commands', 'Commands')}>{(manifest.provides ?? []).map(item => item.command).join(', ') || '—'}</Row>
      <Row label={t('appInstaller.ext.platforms', 'Platforms')}>{(manifest.platforms ?? []).join(', ') || '—'}</Row>
      <Row label={t('appInstaller.ext.size', 'Size')}>{Object.entries(manifest.size_bytes ?? {}).map(([platform, size]) => `${platform}: ${formatBytes(size, locale)}`).join('; ') || '—'}</Row>
      <Row label={t('appInstaller.ext.requires', 'Needs')}>{(manifest.requires ?? []).map(item => `${item.id} ${item.version}`).join(', ') || '—'}</Row>
      {manifest.online?.length ? <Row label={t('appInstaller.ext.online', 'Downloaded when needed')}>{manifest.online.map(item => `${item.id}${item.size_bytes ? ` (${formatBytes(item.size_bytes, locale)})` : ''}`).join(', ')}</Row> : null}
    </dl>
  )
}

function ExtToolsPlanView({ plan }: { plan: ExtToolsPlanResult }) {
  const { t } = useI18n()
  return (
    <Section title={t('appInstaller.ext.plan', 'Enabling it installs')} testId="app-installer-ext-plan">
      <ul className="text-sm">
        {plan.enable.map(entry => (
          <li key={`${entry.app_id}:${entry.manifest.id}`} className="break-words">
            {entry.manifest.id} {entry.manifest.version}
            {plan.decisions?.[entry.manifest.id] ? ` · ${t(`appInstaller.ext.decision.${plan.decisions[entry.manifest.id]}`, plan.decisions[entry.manifest.id])}` : ''}
          </li>
        ))}
      </ul>
      {(plan.notes ?? []).map((note, index) => <p key={index} className="text-xs text-[var(--cp-muted)]">{note}</p>)}
      {plan.errors.map((message, index) => <Notice key={index} tone="danger">{message}</Notice>)}
    </Section>
  )
}

/**
 * `ext_tools` (§3.6, row 5): a system extension, administrators only. A dry run shows what importing would do (the
 * manifest, rule 4, other publishers' packages of the same id, the enable plan); importing puts it into the Zone's
 * Repo; a second step asks whether to enable it on the nodes now. Another publisher's package is taken only when the
 * administrator says so, at import (`confirm_conflict`) and at enable (`replace`).
 */
export function ExtToolsFlow({ pkg, mayInstall, onInstalled, doneActions, onClose }: FlowProps) {
  const { t } = useI18n()
  const approve = useApproval()
  const alive = useAlive()
  const handle = pkg.staged?.handle ?? null
  const contents = pkg.inspection.contents
  const inspected = contents && !('controls' in contents) && typeof contents.id === 'string' ? contents : null
  const [preview, setPreview] = useState<ExtToolsImportResult | null>(null)
  const [imported, setImported] = useState<ExtToolsImportResult | null>(null)
  const [plan, setPlan] = useState<ExtToolsPlanResult | null>(null)
  const [confirmConflict, setConfirmConflict] = useState(false)
  const [replace, setReplace] = useState(false)
  const [enabled, setEnabled] = useState(false)
  const [busy, setBusy] = useState<'preview' | 'import' | 'enable' | null>(handle ? 'preview' : null)
  const [error, setError] = useState<InstallerCallError | null>(null)
  useEffect(() => {
    if (!handle) return
    let live = true
    void extToolsPreview(handle).then(
      value => { if (live) { setPreview(value); setBusy(null) } },
      cause => { if (live) { setError(toInstallerError('ext_tools.import', cause)); setBusy(null) } },
    )
    return () => { live = false }
  }, [handle])
  const result = (entry: ExtToolsImportResult): PikgInstalledResult => ({ action: 'installed', kind: 'ext_tools', app_id: entry.app_id || appIdOf(pkg.inspection), version: entry.version, detail: entry.id })
  const target = (entry: ExtToolsImportResult) => ({ id: entry.id, version: entry.version, app_id: entry.entry?.app_id ?? entry.app_id, replace })
  const doImport = async () => {
    if (!handle || !preview || busy) return
    setBusy('import')
    setError(null)
    try {
      const token = await approve('ext_tools.import', pkg.inspection.plan.app.show_name)
      if (!token || !alive.current) return
      const entry = await extToolsImport(handle, preview.conflicts.length > 0 && confirmConflict, token)
      if (!alive.current) return
      setImported(entry)
      setPlan(entry.enable_plan)
      onInstalled(result(entry))
    } catch (cause) {
      if (alive.current) setError(toInstallerError('ext_tools.import', cause))
    } finally {
      if (alive.current) setBusy(null)
    }
  }
  const replaces = plan?.replaces ?? []
  const toggleReplace = async (next: boolean) => {
    setReplace(next)
    if (!imported) return
    // The plan with `replace` is the one `set_desired` will carry out.
    const fresh = await extToolsPlan({ ...target(imported), replace: next }).catch(() => null)
    if (alive.current && fresh) setPlan(fresh)
  }
  const enable = async () => {
    if (!imported || busy) return
    setBusy('enable')
    setError(null)
    try {
      await extToolsEnable(target(imported))
      if (alive.current) setEnabled(true)
    } catch (cause) {
      if (alive.current) setError(toInstallerError('ext_tools.set_desired', cause))
    } finally {
      if (alive.current) setBusy(null)
    }
  }
  if (enabled && imported) return <DoneView title={t('appInstaller.ext.enabled', '{{id}} {{version}} is being installed on the devices', { id: imported.id, version: imported.version })} actions={doneActions(result(imported))} />
  if (imported) {
    return (
      <div className="space-y-5" data-testid="app-installer-ext-enable">
        <Notice tone="ok" title={t(imported.stored === false ? 'appInstaller.ext.alreadyImported' : 'appInstaller.ext.imported', imported.stored === false ? 'Already in the Zone' : 'Imported into the Zone')}>
          {t('appInstaller.ext.enableAsk', 'Enable it on the devices now? You can also do it later in Settings → Extension tools.')}
        </Notice>
        <ExtToolsManifestRows manifest={imported.manifest} />
        {plan ? <ExtToolsPlanView plan={plan} /> : null}
        {replaces.length || replace ? (
          <label className="flex min-h-11 items-start gap-3 text-sm" data-testid="app-installer-ext-replace">
            <input type="checkbox" className="mt-1" checked={replace} onChange={event => void toggleReplace(event.target.checked)} />
            <span className="min-w-0 break-words">{t('appInstaller.ext.confirmReplace', 'Replace {{others}} on the devices with this package', { others: replaces.map(item => item.app_id).join(', ') || imported.enabled?.app_id || '' })}</span>
          </label>
        ) : null}
        <CallError error={error} />
        <Footer>
          <Button disabled={busy !== null} onClick={onClose}>{t('appInstaller.ext.later', 'Not now')}</Button>
          <Button primary testId="app-installer-ext-enable-now" disabled={busy !== null || !!plan?.errors.length || (replaces.length > 0 && !replace)} onClick={() => void enable()}>
            {t(busy === 'enable' ? 'app22.submitting' : 'appInstaller.ext.enable', 'Enable now')}
          </Button>
        </Footer>
      </div>
    )
  }
  const rejection = preview?.rejection
  const conflicts = preview?.conflicts ?? []
  return (
    <div className="space-y-5" data-testid="app-installer-ext">
      <p className="text-sm text-[var(--cp-muted)]">{t('appInstaller.ext.where', 'Extension tools are commands installed on every device of the Zone, for Agents and system services.')}</p>
      {busy === 'preview' ? <Busy label={t('appInstaller.ext.previewing', 'Reading what the package provides…')} /> : null}
      {!preview && inspected ? <ExtToolsManifestRows manifest={inspected} /> : null}
      {preview ? (
        <>
          <ExtToolsManifestRows manifest={preview.manifest} />
          {preview.enabled ? <p className="text-sm">{t('appInstaller.ext.enabledNow', 'Enabled now: {{app_id}} {{version}}', { app_id: preview.enabled.app_id, version: preview.enabled.version })}</p> : null}
          {preview.in_repo ? <Notice>{t('appInstaller.ext.inRepo', 'This version is already in the Zone; importing it again changes nothing.')}</Notice> : null}
          {rejection ? (
            <Notice tone="danger" testId="app-installer-ext-rejection" title={t(`appInstaller.blocker.version_${rejection.code}`, rejection.code)} />
          ) : null}
          {conflicts.length ? (
            <section data-testid="app-installer-ext-conflicts" className="space-y-2 rounded-xl border border-[var(--cp-warning)] p-4 text-sm">
              <h3 className="font-semibold">{t('appInstaller.ext.conflicts', 'Other publishers use the same id')}</h3>
              <ul className="space-y-1">
                {conflicts.map(conflict => (
                  <li key={conflict.app_id} className="break-all">
                    {conflict.app_id}{conflict.versions.length ? ` · ${conflict.versions.join(', ')}` : ''}{conflict.enabled ? ` · ${t('appInstaller.ext.conflictEnabled', 'enabled now')}` : ''}
                  </li>
                ))}
              </ul>
              <label className="flex min-h-11 items-start gap-3">
                <input type="checkbox" className="mt-1" checked={confirmConflict} onChange={event => setConfirmConflict(event.target.checked)} />
                <span>{t('appInstaller.ext.confirmConflict', 'Import it anyway. The packages stay apart: enabling this one later replaces the other one only when you say so.')}</span>
              </label>
            </section>
          ) : null}
          <ExtToolsPlanView plan={preview.enable_plan} />
        </>
      ) : null}
      <CallError error={error} />
      <Footer>
        <Button primary testId="app-installer-submit" disabled={busy !== null || !mayInstall || !preview || !!rejection || (conflicts.length > 0 && !confirmConflict)} onClick={() => void doImport()}>
          {t(busy === 'import' ? 'app22.submitting' : 'appInstaller.ext.import', 'Import')}
        </Button>
      </Footer>
    </div>
  )
}
