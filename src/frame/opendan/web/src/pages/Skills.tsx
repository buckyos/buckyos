import { useState, type ReactNode } from 'react'
import clsx from 'clsx'
import { BookOpen, ChevronRight, X } from 'lucide-react'
import { useSWRConfig } from 'swr'
import { BUILTIN_SELF_IMPROVE, SELF_IMPROVE_DAILY_TOKENS, dutiesOf, dutyOn } from '../goals'
import { lang, ago, t, type TextKey } from '../i18n'
import { fmtTokens, goalExtension, goalHref, sessionHref, toText, useQuery } from '../lib'
import {
  dataModel,
  type InstallPlan,
  type KnownRuntime,
  type SkillCommandsStatus,
  type SkillDraft,
  type SkillFinding,
  type SkillKind,
  type SkillMeta,
  type SkillRuntimeStatus,
  type SkillSource,
} from '../model'
import { SystemDialogError } from 'buckyos/content'
import { openInstaller, pickFile } from '../pickFile'
import { outerTarget } from '../runtimes'
import { Badge, ConfirmDialog, Empty, ErrorBox, Mono, Note, Panel, Pre, Sid, Time, type ConfirmRequest } from '../ui'

const PRIVATE = 'private'
const KINDS: SkillKind[] = ['work', 'plan', 'goal']
const KIND_LABEL: Record<SkillKind, TextKey> = { work: 'skKindWork', plan: 'skKindPlan', goal: 'skKindGoal' }
const ORIGIN_LABEL: Record<SkillMeta['origin'], TextKey> = {
  package: 'skOriginPackage',
  installed: 'skOriginInstalled',
  imported: 'skOriginImported',
  local: 'skOriginLocal',
}
const FINDING_TONE: Record<SkillFinding['level'], string> = { error: 'bad', block: 'bad', high: 'bad', medium: 'waiting', low: 'finished' }
const RISK_LABEL: Record<InstallPlan['risk']['level'], TextKey> = { low: 'skRiskLow', medium: 'skRiskMedium', high: 'skRiskHigh' }

const fmtBytes = (n: number): string => (n < 1024 ? `${n} B` : `${(n / 1024).toFixed(1)} KB`)
const hasUi = (scope?: string) => Boolean(scope?.split(',').some((part) => part.trim() === 'ui'))
const isSkillsKey = (key: unknown) => Array.isArray(key) && typeof key[0] === 'string' && key[0].startsWith('skills.')

/** Reloads everything this page shows; the runtime probe included. */
function useSkillsRefresh() {
  const { mutate } = useSWRConfig()
  return () => void mutate(isSkillsKey)
}

/** The home page's entry to the Skills page. */
export function SkillsCard() {
  const skills = useQuery(['skills.list'], () => dataModel.skills())
  const available = skills.data?.filter((s) => s.enabled).length
  const disabled = skills.data?.filter((s) => !s.enabled).length
  return (
    <section className="card min-w-0" data-testid="skills-card">
      <a href="#/skills" className="flex min-h-14 items-center gap-3 px-4 py-3">
        <span className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-soft text-accent">
          <BookOpen size={18} />
        </span>
        <span className="min-w-0 flex-1">
          <span className="block text-base font-semibold">{t('skills')}</span>
          <span className="block truncate text-xs text-mute" data-testid="skills-card-summary">
            {skills.data
              ? t('skSummary', { available: available ?? 0, disabled: disabled ?? 0 })
              : skills.error ? skills.error.message : t('loading')}
          </span>
        </span>
        <ChevronRight size={18} className="shrink-0 text-mute" />
      </a>
    </section>
  )
}

/** Commands that wait for an online item: the node downloads it, an administrator starts that in Desktop. */
function WaitingOnline({ waiting }: { waiting: NonNullable<SkillCommandsStatus['waiting_online']> }) {
  const profile = useQuery(['agent.profile'], () => dataModel.profile())
  const desktop = profile.data?.desktop_url
  return (
    <div data-testid="skill-waiting-online">
      {waiting.map((w) => (
        <div key={`${w.package}/${w.item}`}>{t('skWaitingOnline', { pkg: w.package, item: w.item, commands: w.commands.join(', ') })}</div>
      ))}
      <div className="text-mute">
        {t('skWaitingOnlineHint')}
        {desktop && <> <a className="text-accent hover:underline" href={`${desktop}/?settings=ext-tools`} target={outerTarget} data-testid="skill-waiting-open">{t('skWaitingOnlineOpen')}</a></>}
      </div>
    </div>
  )
}

function CommandsDetail({ status }: { status: SkillCommandsStatus }) {
  const waiting = new Set(status.waiting_online?.flatMap((w) => w.commands) ?? [])
  const missing = Object.entries(status.commands).filter(([name, c]) => !c.present && !waiting.has(name)).map(([name]) => name)
  const fromSystem = Object.entries(status.commands).filter(([, c]) => c.present && c.provided_by === 'system').map(([name]) => name)
  return (
    <>
      {missing.length > 0 && <div data-testid="skill-missing">{t('skMissingCommands', { commands: missing.join(', ') })}</div>}
      {status.waiting_online?.length ? <WaitingOnline waiting={status.waiting_online} /> : null}
      {status.recommended_packages?.map((p) => (
        <div key={p.id} data-testid="skill-recommended">
          {t('skRecommendedPackage', { pkg: `${p.id} ${p.version}`.trim(), commands: p.provides.join(', ') })}
          {p.requires_chain?.length ? ` · ${t('skRequiresChain', { chain: p.requires_chain.join(' → ') })}` : ''}
        </div>
      ))}
      {status.no_package?.length ? <div>{t('skNoPackage', { commands: status.no_package.join(', ') })}</div> : null}
      {status.state === 'ready_system' && (
        <div className="text-mute">{t('skReadySystemNote', { commands: fromSystem.join(', ') || '–' })}</div>
      )}
    </>
  )
}

/** The three levels of §3.6.2: not available / some steps lack commands / commands complete. */
function Availability({ skill, status, loading }: { skill: SkillMeta; status?: SkillRuntimeStatus; loading: boolean }) {
  const requires = status?.requires ?? skill.requires
  const declared = status ? Object.keys(status.commands.commands).length : 0
  return (
    <div className="min-w-[16rem] max-w-[28rem] space-y-0.5 text-xs leading-5" data-testid={`skill-availability-${skill.name}`}>
      {!status ? (
        <span className="text-mute">{loading ? t('skChecking') : '–'}</span>
      ) : status.unmet ? (
        <>
          <Badge value={t('skUnavailable')} tone="bad" />
          <div>{status.unmet}</div>
        </>
      ) : status.commands.state === 'partial' ? (
        <>
          <Badge value={t('skPartial')} tone="waiting" />
          <div><CommandsDetail status={status.commands} /></div>
        </>
      ) : (
        <>
          <Badge value={t('skReady')} tone="ok" />
          <div>
            {declared === 0 ? <span className="text-mute">{t('skNoCommandsDeclared')}</span> : <CommandsDetail status={status.commands} />}
          </div>
        </>
      )}
      {requires && <div className="text-mute">{t('skRequires')}: {requires}</div>}
    </div>
  )
}

function SkillRow({ skill, status, statusLoading, busy, run, ask }: {
  skill: SkillMeta
  status?: SkillRuntimeStatus
  statusLoading: boolean
  busy: boolean
  run: (action: () => Promise<unknown>) => void
  ask: (request: ConfirmRequest) => void
}) {
  const removable = skill.origin === 'installed' || skill.origin === 'imported'
  const title = `${t(KIND_LABEL[skill.kind])} · ${skill.name}`
  return (
    <tr data-testid={`skill-${skill.kind}-${skill.name}`} className={clsx(!skill.enabled && 'opacity-60')}>
      <td className="min-w-[14rem] max-w-[22rem]">
        <span className="flex flex-wrap items-center gap-x-3">
          <Mono className="font-medium text-fg">{skill.name}</Mono>
          {!skill.enabled && <Badge value={t('skDisabled')} tone="finished" />}
        </span>
        <div className="text-xs leading-5 text-mute">{skill.description || '–'}</div>
        {skill.disabled && (
          <div className="text-xs leading-5" data-testid="skill-disabled-reason">
            {t('skDisabledBy', { by: skill.disabled.by || '?', time: ago(skill.disabled.at_ms) })}
            {skill.disabled.reason ? `: ${skill.disabled.reason}` : ''}
          </div>
        )}
      </td>
      <td className="whitespace-nowrap"><Mono>{skill.scope ?? (skill.kind === 'work' ? 'work' : '–')}</Mono></td>
      <td className="whitespace-nowrap text-xs leading-5">
        {t(ORIGIN_LABEL[skill.origin] ?? 'skOriginLocal')}
        {skill.install && <div className="text-mute">{`${skill.install.package} ${skill.install.version}`.trim()}</div>}
      </td>
      <td className="whitespace-nowrap text-xs leading-5 tabular-nums">
        {fmtBytes(skill.size)}
        {skill.references?.length ? <div className="text-mute" title={skill.references.join('\n')}>{t('skReferences', { n: skill.references.length })}</div> : null}
      </td>
      <td className="whitespace-nowrap text-xs leading-5 tabular-nums">
        {skill.usage?.frozen ? (
          <>
            {t('skUsageFrozen', { n: skill.usage.frozen })}
            <div className="text-mute" title={new Date(skill.usage.last_ms).toLocaleString(lang)}>{ago(skill.usage.last_ms)}</div>
          </>
        ) : (
          <span className="text-mute">{t('skNeverUsed')}</span>
        )}
      </td>
      <td>
        {skill.kind === 'work'
          ? <Availability skill={skill} status={status} loading={statusLoading} />
          : <span className="text-xs text-mute">{skill.requires ? `${t('skRequires')}: ${skill.requires}` : '–'}</span>}
      </td>
      <td>
        <div className="flex justify-end gap-2">
          {skill.enabled ? (
            <button className="btn" disabled={busy} onClick={() => ask({
              title: t('skDisableTitle', { name: title }),
              detail: t('skNewSessionsOnly'),
              inputLabel: t('skReasonOptional'),
              confirmLabel: t('skDisable'),
              run: (reason) => dataModel.setSkillEnabled(skill.kind, skill.name, false, reason || undefined),
            })}>{t('skDisable')}</button>
          ) : (
            <button className="btn" disabled={busy} onClick={() => run(() => dataModel.setSkillEnabled(skill.kind, skill.name, true))}>{t('skEnable')}</button>
          )}
          {removable && (
            <button className="btn text-bad" disabled={busy} onClick={() => ask({
              title: t('skRemoveTitle', { name: title }),
              detail: t('skRemoveHint'),
              confirmLabel: t('skRemove'),
              danger: true,
              run: () => dataModel.removeSkill(skill.kind, skill.name),
            })}>{t('skRemove')}</button>
          )}
        </div>
      </td>
    </tr>
  )
}

function UiSetPanel({ busy, run }: { busy: boolean; run: (action: () => Promise<unknown>) => void }) {
  const ui = useQuery(['skills.ui_get'], () => dataModel.uiSkills())
  const [adding, setAdding] = useState('')
  const names = ui.data?.names ?? []
  const available = ui.data?.available ?? []
  const pick = available.includes(adding) ? adding : available[0] ?? ''
  return (
    <Panel
      title={t('skUiSet')}
      testId="skills-ui-set"
      extra={ui.data && (
        <span className="text-xs text-mute" data-testid="skills-ui-source">
          {t(ui.data.source === 'state' ? 'skUiSourceState' : 'skUiSourceTemplate')} · {fmtBytes(ui.data.total_bytes)}
        </span>
      )}
    >
      <p className="mb-3 max-w-3xl text-xs leading-5 text-mute">{t('skUiHint')}</p>
      <ErrorBox error={ui.error} />
      <div className="mb-3 flex flex-wrap gap-2">
        {names.map((name) => (
          <span key={name} className="inline-flex h-7 items-center gap-1 rounded-lg border border-line bg-bg pl-2.5 pr-1" data-testid={`ui-skill-${name}`}>
            <Mono>{name}</Mono>
            <button className="flex h-5 w-5 items-center justify-center rounded-md text-mute transition-colors hover:bg-hover hover:text-bad" disabled={busy} aria-label={`${t('skUiRemove')} ${name}`}
              title={t('skUiRemove')}
              onClick={() => run(() => dataModel.setUiSkills(names.filter((n) => n !== name)))}>
              <X size={12} />
            </button>
          </span>
        ))}
        {ui.data && names.length === 0 && <Empty>{t('skUiEmpty')}</Empty>}
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <select className="input" aria-label={t('skUiAdd')} value={pick} disabled={!available.length} onChange={(e) => setAdding(e.target.value)}>
          {available.length ? available.map((name) => <option key={name} value={name}>{name}</option>) : <option value="">{t('skUiNothingToAdd')}</option>}
        </select>
        <button className="btn" disabled={busy || !pick} onClick={() => run(() => dataModel.setUiSkills([...names, pick]))}>{t('skUiAdd')}</button>
        <button className="btn" disabled={busy || ui.data?.source !== 'state'} onClick={() => run(() => dataModel.setUiSkills(null))}>{t('skUiReset')}</button>
      </div>
    </Panel>
  )
}

/** The duties of the self improvement goal, each with the owner's switch. */
function SelfImprovePanel({ busy, run }: { busy: boolean; run: (action: () => Promise<unknown>) => void }) {
  const state = useQuery(['skills.state'], () => dataModel.skillsState())
  const goals = useQuery(['goals.list'], () => dataModel.goals())
  const goal = goals.data?.find((g) => goalExtension(g)?.builtin === BUILTIN_SELF_IMPROVE)
  return (
    <Panel
      title={t('skSelfImprove')}
      testId="skills-self-improve"
      extra={goal && <a className="text-accent hover:underline" href={goalHref(goal.goal_id)}>{t('skSelfImproveGoal')}</a>}
    >
      <ErrorBox error={state.error} />
      <p className="mb-4 max-w-3xl text-xs leading-5 text-mute">
        {t('skSelfImproveHint')} {t('skSelfImproveBudget', { n: fmtTokens(SELF_IMPROVE_DAILY_TOKENS) })}
      </p>
      <ul className="grid gap-4">
        {dutiesOf(state.data).map((duty) => {
          const on = dutyOn(state.data, duty.id)
          return (
            <li key={duty.id} data-testid={`skills-duty-${duty.id}`}>
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  role="switch"
                  className="h-4 w-4 shrink-0 accent-[var(--accent)]"
                  checked={Boolean(state.data) && on}
                  disabled={busy || !state.data}
                  onChange={(e) => run(() => dataModel.setSelfImprove(duty.id, e.target.checked))}
                />
                <span>{duty.label ? t(duty.label) : duty.id}</span>
                {state.data && <span className={clsx('text-xs', on ? 'text-ok' : 'text-mute')} data-testid="duty-state">{t(on ? 'switchOn' : 'switchOff')}</span>}
              </label>
              {duty.hint && <p className="ms-6 max-w-3xl text-xs leading-5 text-mute">{t(duty.hint)}</p>}
            </li>
          )
        })}
      </ul>
    </Panel>
  )
}

interface PlanRequest {
  source: SkillSource
  /** Tells one source from another in the query cache. */
  key: string
  title: string
}

/** §3.6.1 B: what a draft holds, what it replaces and the risks, its commands on the runtime the page shows; then the
 * owner says yes. */
function PlanDialog({ request, runtimeId, onClose, onDone }: { request: PlanRequest; runtimeId: string; onClose: () => void; onDone: (plan: InstallPlan) => void }) {
  const plan = useQuery(['skills.install_plan', request.key, runtimeId], () => dataModel.skillInstallPlan(request.source, runtimeId), false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const data = plan.data
  const stale = plan.isValidating || plan.isLoading
  const replaced = data?.skills.filter((s) => s.replaces) ?? []
  const notInstallable = (data?.risk.findings.some((f) => f.level === 'error') || Boolean(data?.blockers?.length)) ?? false
  const partial = data?.command_status?.filter((c) => c.status.state === 'partial') ?? []

  const install = async () => {
    if (!data) return
    setBusy(true)
    setError(null)
    try {
      await dataModel.installSkills(request.source, data.plan_digest, replaced.length > 0)
      onDone(data)
      onClose()
    } catch (e) {
      setError(e)
      setBusy(false)
    }
  }

  return (
    <div className="scrim">
      <div role="dialog" aria-modal="true" aria-label={request.title} data-testid="skill-plan-dialog"
        className="dialog max-w-2xl">
        <h3 className="mb-2 text-[15px] font-medium leading-6">{request.title}</h3>
        <ErrorBox error={plan.error} />
        {!data && !plan.error && <Empty>{t('loading')}</Empty>}
        {data && (
          <div className={clsx('text-xs leading-5', stale && 'opacity-60')}>
            <div className="mb-4 text-mute">
              <Mono>{`${data.package} ${data.version}`.trim()}</Mono> · <Mono>{data.digest}</Mono>
            </div>
            <h4 className="mb-1 font-medium text-mute">{t('skPlanSkills')}</h4>
            <ul className="mb-4" data-testid="plan-skills">
              {data.skills.map((s) => (
                <li key={`${s.kind}:${s.name}`} className="mb-2">
                  <Mono className="font-medium">{s.kind}:{s.name}</Mono>
                  {s.scope && <Mono className="ml-1 text-mute">{t('observeScope')} {s.scope}</Mono>}
                  {s.replaces && <span className="ml-1.5 text-warn" data-testid="plan-replaces">{t('skReplaces', { origin: s.replaces })}</span>}
                  <div className="text-mute">{s.description}</div>
                  {s.requires && <div className="text-mute">{t('skRequires')}: {s.requires}</div>}
                </li>
              ))}
            </ul>
            {partial.length > 0 && (
              <>
                <h4 className="mb-1 font-medium text-mute">
                  {t('skPartial')}{data.checked_runtime_id ? ` · ${data.checked_runtime_id}` : ''}
                </h4>
                <ul className="mb-4">
                  {partial.map((c) => (
                    <li key={c.name} className="mb-1"><Mono>{c.name}</Mono><CommandsDetail status={c.status} /></li>
                  ))}
                </ul>
              </>
            )}
            <h4 className="mb-1 font-medium text-mute">
              {t('skRisk')}: <span data-testid="plan-risk"><Badge value={t(RISK_LABEL[data.risk.level] ?? 'skRiskHigh')} tone={FINDING_TONE[data.risk.level]} /></span>
            </h4>
            {data.risk.findings.length ? (
              <ul className="mb-4" data-testid="plan-findings">
                {data.risk.findings.map((f, i) => (
                  <li key={`${f.code}-${f.where}-${i}`} className="mb-2">
                    <span className="flex flex-wrap items-center gap-x-2"><Badge value={f.level} tone={FINDING_TONE[f.level]} /> <Mono>{f.code}</Mono> <Mono className="text-mute">{f.where}</Mono></span>
                    <div>{f.note}</div>
                  </li>
                ))}
              </ul>
            ) : (
              <Empty>{t('skNoFindings')}</Empty>
            )}
            <p className="mb-4 text-mute" data-testid="plan-text-only">{t('skInstallTextOnly')}</p>
          </div>
        )}
        <ErrorBox error={error} />
        <div className="flex justify-end gap-2">
          <button className="btn" onClick={onClose} disabled={busy}>{t('cancel')}</button>
          {data && !notInstallable && (
            <button className={clsx('btn', data.risk.level === 'high' ? 'btn-danger' : 'btn-primary')}
              onClick={() => void install()} disabled={busy || stale} data-testid="plan-confirm">
              {t(replaced.length ? 'skInstallReplace' : 'skInstall')}
            </button>
          )}
        </div>
      </div>
    </div>
  )
}

/** Skill packages go through the system installer, like every `.pikg`: it shows the levels and this Agent's plan. */
function InstallPanel({ onInstalled }: { onInstalled: (notice: string) => void }) {
  const profile = useQuery(['agent.profile'], () => dataModel.profile())
  const agentId = profile.data?.agent_id
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const noInstaller = () => new Error(t('skPackageNoInstaller', { agent: agentId ?? '<agent_id>' }))
  const install = async () => {
    setBusy(true)
    setError(null)
    try {
      const result = await openInstaller({ expect_kind: 'agent_skills', agent_id: agentId })
      if (!result) throw noInstaller()
      if (result.action === 'installed') onInstalled(t('skPackageInstalled', { name: result.app_id, version: result.version }))
    } catch (e) {
      setError(e instanceof SystemDialogError && e.code === 'unsupported' ? noInstaller() : e)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Panel title={t('skPackageInstall')} testId="skills-install">
      <p className="mb-3 max-w-3xl text-xs leading-5 text-mute">{t('skPackageInstallHint')}</p>
      <ErrorBox error={error} />
      <button className="btn" disabled={busy || !agentId} data-testid="skills-package-install" onClick={() => void install()}>{t(busy ? 'loading' : 'skPackageChoose')}</button>
    </Panel>
  )
}

function ImportPanel() {
  const refresh = useSkillsRefresh()
  const [text, setText] = useState('')
  const [name, setName] = useState('')
  const [scope, setScope] = useState('')
  const [source, setSource] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const [session, setSession] = useState<string | null>(null)
  const load = async () => {
    try {
      const picked = await pickFile()
      if (!picked) return
      setText(await picked.text())
      setSource(picked.name)
      setError(null)
    } catch (e) {
      setError(e)
    }
  }
  const submit = async () => {
    setBusy(true)
    setError(null)
    setSession(null)
    try {
      const result = await dataModel.importSkill({
        text,
        ...(name.trim() ? { name: name.trim() } : {}),
        ...(scope ? { scope } : {}),
        ...(source ? { source } : {}),
      })
      setSession(result.session_id)
      setText('')
      setName('')
      setSource('')
      refresh()
    } catch (e) {
      setError(e)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Panel title={t('skImport')} testId="skills-import">
      <p className="mb-3 max-w-3xl text-xs leading-5 text-mute">{t('skImportHint')}</p>
      <textarea className="input mb-3 block w-full resize-y font-mono leading-5" rows={6} value={text} aria-label={t('skImportText')} placeholder={t('skImportText')}
        onChange={(e) => { setText(e.target.value); setSource('') }} />
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2 text-xs text-mute">
        <button className="btn" data-testid="skills-import-file" onClick={() => void load()}>{t('skImportFile')}</button>
        {source && <Mono>{source}</Mono>}
        <label>
          {t('skImportName')} <input className="input ml-2" value={name} onChange={(e) => setName(e.target.value)} />
        </label>
        <label>
          {t('skScope')}
          <select className="input ml-2" value={scope} onChange={(e) => setScope(e.target.value)}>
            <option value="">{t('skScopeAuto')}</option>
            <option value="work">{t('observeWork')}</option>
            <option value="ui">{t('observeUi')}</option>
            <option value="plan">{t('observePlan')}</option>
          </select>
        </label>
        <button className="btn btn-primary ml-auto" disabled={busy || !text.trim()} onClick={() => void submit()}>{t('skImportStart')}</button>
      </div>
      {error != null && <div className="mt-3"><ErrorBox error={error} /></div>}
      {session && (
        <Note tone="ok" testId="skills-import-started" className="mt-3">
          {t('skImportStarted')} <a className="font-mono text-accent hover:underline" href={sessionHref(session)}>{session}</a>
        </Note>
      )}
    </Panel>
  )
}

const draftField = (draft: unknown, key: string): unknown =>
  draft && typeof draft === 'object' ? (draft as Record<string, unknown>)[key] : undefined

function DraftFile({ slug, file }: { slug: string; file: string }) {
  const text = useQuery(['skills.draft_file', slug, file], () => dataModel.skillDraftFile(slug, file), false)
  return (
    <>
      <ErrorBox error={text.error} />
      {text.data ? <Pre value={text.data.text} /> : !text.error && <Empty>{t('loading')}</Empty>}
    </>
  )
}

function DraftView({ draft }: { draft: SkillDraft }) {
  const [file, setFile] = useState<string | null>(null)
  const risk = draftField(draft.draft, 'risk')
  const verified = draftField(draft.draft, 'verified')
  return (
    <div className="mt-3 rounded-lg border border-line p-3 text-xs leading-5" data-testid={`draft-view-${draft.slug}`}>
      {risk != null && (
        <Note tone="warn" testId="draft-risk" className="mb-3">
          <div className="font-medium">{t('skDraftRisk')}</div>
          <div className="whitespace-pre-wrap">{toText(risk)}</div>
        </Note>
      )}
      {verified != null && (
        <div className="mb-3">
          <div className="mb-1 font-medium text-mute">{t('skDraftVerified')}</div>
          <Pre value={verified} />
        </div>
      )}
      <div className="mb-1 font-medium text-mute">draft.json</div>
      {draft.draft != null ? <Pre value={draft.draft} /> : <Empty />}
      <div className="mb-1 mt-3 font-medium text-mute">{t('skDraftFiles')}</div>
      <div className="mb-2 flex flex-wrap gap-2">
        {draft.files.map((f) => (
          <button key={f} aria-pressed={file === f} className={clsx('btn font-mono', file === f && 'bg-soft')} onClick={() => setFile(file === f ? null : f)}>{f}</button>
        ))}
        {draft.files.length === 0 && <Empty />}
      </div>
      {file && <DraftFile key={file} slug={draft.slug} file={file} />}
    </div>
  )
}

function DraftsPanel({ plan, ask }: { plan: (request: PlanRequest) => void; ask: (request: ConfirmRequest) => void }) {
  const drafts = useQuery(['skills.drafts'], () => dataModel.skillDrafts())
  const [open, setOpen] = useState<string | null>(null)
  const sorted = [...(drafts.data ?? [])].sort((a, b) => b.updated_at_ms - a.updated_at_ms)
  return (
    <Panel title={t('skDrafts')} count={sorted.length} testId="skills-drafts">
      <p className="mb-1 max-w-3xl text-xs leading-5 text-mute">{t('skDraftsHint')}</p>
      <ErrorBox error={drafts.error} />
      {sorted.length === 0 && !drafts.error && <Empty>{t(drafts.isLoading ? 'loading' : 'skNoDrafts')}</Empty>}
      <ul className="divide-y divide-line">
        {sorted.map((draft) => (
          <li key={draft.slug} className="py-3 last:pb-0" data-testid={`draft-${draft.slug}`}>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
              <Mono className="font-medium">{draft.slug}</Mono>
              <Time ms={draft.updated_at_ms} />
              <span className="ml-auto flex gap-2">
                <button className="btn" onClick={() => setOpen(open === draft.slug ? null : draft.slug)}>{t(open === draft.slug ? 'skDraftHide' : 'skDraftView')}</button>
                <button className="btn" disabled={Boolean(draft.error)} onClick={() => plan({
                  source: { draft: draft.slug },
                  key: `draft:${draft.slug}:${draft.updated_at_ms}`,
                  title: t('skInstallTitle', { name: draft.slug }),
                })}>{t('skInstall')}</button>
                <button className="btn text-bad" onClick={() => ask({
                  title: t('skDiscardTitle', { name: draft.slug }),
                  detail: t('skDiscardHint'),
                  confirmLabel: t('skDiscard'),
                  danger: true,
                  run: () => dataModel.discardSkillDraft(draft.slug),
                })}>{t('skDiscard')}</button>
              </span>
            </div>
            {draft.skills.map((s) => (
              <div key={`${s.kind}:${s.name}`} className="mt-1 text-xs leading-5">
                <Mono>{s.kind}:{s.name}</Mono>{s.scope && <Mono className="ml-2 text-mute">{t('observeScope')} {s.scope}</Mono>}
                <span className="ml-2 text-mute">{s.description}</span>
              </div>
            ))}
            {draft.error && <Note tone="bad" testId="draft-error" className="mt-1 text-bad">{draft.error}</Note>}
            {open === draft.slug && <DraftView draft={draft} />}
          </li>
        ))}
      </ul>
    </Panel>
  )
}

function AuditPanel() {
  const state = useQuery(['skills.state'], () => dataModel.skillsState())
  const audit = [...(state.data?.audit ?? [])].reverse()
  const none = state.data?.usage?.none
  return (
    <Panel title={t('skAudit')} testId="skills-audit">
      <ErrorBox error={state.error} />
      {none?.frozen ? (
        <p className="mb-3 text-xs leading-5 text-mute" data-testid="skills-usage-none">
          {t('skUsageNone', { n: none.frozen })}
          {none.recent_sessions?.length ? <> · {none.recent_sessions.slice(-3).reverse().map((sid) => <span key={sid} className="mr-1.5"><Sid sid={sid} /></span>)}</> : null}
        </p>
      ) : null}
      <details>
        <summary className="cursor-pointer text-xs text-accent hover:underline" data-testid="skills-audit-toggle">{t('skAuditShow', { n: audit.length })}</summary>
        {audit.length ? (
          <table className="tbl mt-2">
            <thead>
              <tr><th>{t('skAuditTime')}</th><th>{t('skAuditBy')}</th><th>{t('skAuditAction')}</th><th>{t('skAuditSkill')}</th><th>{t('skAuditNote')}</th></tr>
            </thead>
            <tbody>
              {audit.map((a, i) => (
                <tr key={`${a.at_ms}-${i}`} data-testid="audit-row">
                  <td><Time ms={a.at_ms} /></td>
                  <td><Mono>{a.by}</Mono></td>
                  <td><Mono>{a.action}</Mono></td>
                  <td><Mono>{a.skill ?? ''}</Mono></td>
                  <td className="text-xs">{a.note ?? ''}</td>
                </tr>
              ))}
            </tbody>
          </table>
        ) : (
          <Empty>{t('skNoAudit')}</Empty>
        )}
      </details>
    </Panel>
  )
}

const runtimeLabel = (runtime: KnownRuntime) =>
  `${runtime.name} · ${runtime.runtime_id}${runtime.caps.os ? ` · ${runtime.caps.os}` : ''}${runtime.lifecycle === 'retired' ? ` · ${t('runtimeRetired')}` : ''}`

export default function SkillsPage() {
  const refresh = useSkillsRefresh()
  const skills = useQuery(['skills.list'], () => dataModel.skills())
  const runtimes = useQuery(['runtimes.list'], () => dataModel.runtimes())
  const [chosen, setChosen] = useState<string>()
  // The private runtime is the default; its record may carry another id than the alias.
  const runtimeId = chosen ?? runtimes.data?.find((r) => r.connector.type === 'native')?.runtime_id ?? PRIVATE
  // The service checks the commands on the runtime now: seconds, so not polled and never in the way of the list.
  const status = useQuery(['skills.status', runtimeId], () => dataModel.skillsStatus(runtimeId), false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const [notice, setNotice] = useState<ReactNode>(null)
  const [confirm, setConfirm] = useState<ConfirmRequest | null>(null)
  const [plan, setPlan] = useState<PlanRequest | null>(null)

  const run = (action: () => Promise<unknown>) => {
    setBusy(true)
    setError(null)
    setNotice(null)
    action()
      .catch(setError)
      .finally(() => {
        setBusy(false)
        refresh()
      })
  }
  // A confirmed write reloads the page's data once it is through.
  const ask = (request: ConfirmRequest) =>
    setConfirm({ ...request, run: async (input) => { await request.run(input); refresh() } })

  const all = skills.data ?? []
  const selectable = (runtimes.data ?? []).filter((r) => r.lifecycle === 'active' || r.runtime_id === runtimeId)
  // A status of another runtime (kept while the new one loads) says nothing about this one.
  const current = status.data && (status.data.runtime_id === runtimeId || !status.isValidating) ? status.data : undefined
  const byName = new Map((current?.skills ?? []).map((s) => [s.name, s]))
  const statusRuntime = current?.runtime_id ?? runtimeId

  return (
    <div data-testid="skills-page">
      <div className="mb-2 flex flex-wrap items-center gap-x-4 gap-y-2">
        <h1 className="text-lg font-medium leading-7">{t('skills')}</h1>
        {skills.data && (
          <span className="text-xs tabular-nums text-mute" data-testid="skills-summary">
            {t('skSummary', { available: all.filter((s) => s.enabled).length, disabled: all.filter((s) => !s.enabled).length })}
          </span>
        )}
        <label className="ml-auto text-xs text-mute">
          {t('skRuntime')}
          <select className="input ml-2" value={runtimeId} onChange={(e) => setChosen(e.target.value)} data-testid="skills-runtime-select">
            {!selectable.some((r) => r.runtime_id === runtimeId) && <option value={runtimeId}>{runtimeId}</option>}
            {selectable.map((r) => <option key={r.runtime_id} value={r.runtime_id}>{runtimeLabel(r)}</option>)}
          </select>
        </label>
        <button className="btn" disabled={status.isValidating} onClick={() => void status.mutate()} data-testid="skills-status-refresh">
          {t(status.isValidating ? 'skChecking' : 'skCheckRuntime')}
        </button>
      </div>
      <p className="mb-4 max-w-4xl text-xs leading-5 text-mute">{t('skAvailabilityHint')}</p>
      <ErrorBox error={skills.error ?? runtimes.error ?? error} />
      {status.error && <ErrorBox error={status.error} />}
      {notice && <Note tone="ok" testId="skills-notice" className="mb-4 rounded-lg border border-line bg-panel px-3 py-2">{notice}</Note>}

      {KINDS.map((kind) => {
        const rows = all.filter((s) => s.kind === kind).sort((a, b) => Number(hasUi(b.scope)) - Number(hasUi(a.scope)) || a.name.localeCompare(b.name))
        if (kind === 'goal' && rows.length === 0) return null
        return (
          <Panel key={kind} title={t(KIND_LABEL[kind])} count={rows.length} testId={`skills-${kind}`}>
            {rows.length ? (
              <table className="tbl">
                <thead>
                  <tr>
                    <th>{t('skName')}</th>
                    <th>{t('skScope')}</th>
                    <th>{t('skOrigin')}</th>
                    <th>{t('skSize')}</th>
                    <th>{t('skUsage')}</th>
                    <th>{kind === 'work' ? t('skAvailabilityOn', { runtime: statusRuntime }) : t('skRequires')}</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {rows.map((skill) => (
                    <SkillRow key={skill.name} skill={skill} status={byName.get(skill.name)} statusLoading={status.isValidating || status.isLoading}
                      busy={busy} run={run} ask={ask} />
                  ))}
                </tbody>
              </table>
            ) : (
              <Empty>{t(skills.isLoading ? 'loading' : 'skNone')}</Empty>
            )}
          </Panel>
        )
      })}

      <UiSetPanel busy={busy} run={run} />
      <SelfImprovePanel busy={busy} run={run} />
      <InstallPanel onInstalled={(text) => { setNotice(text); refresh() }} />
      <DraftsPanel plan={setPlan} ask={ask} />
      <ImportPanel />
      <AuditPanel />

      {confirm && <ConfirmDialog request={confirm} onClose={() => setConfirm(null)} />}
      {plan && (
        <PlanDialog
          key={plan.key}
          request={plan}
          runtimeId={runtimeId}
          onClose={() => setPlan(null)}
          onDone={(done) => {
            setNotice(t('skInstalled', { skills: done.skills.map((s) => s.name).join(', ') }))
            refresh()
          }}
        />
      )}
    </div>
  )
}
