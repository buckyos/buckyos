import { Fragment, useMemo, useState, type ReactNode } from 'react'
import clsx from 'clsx'
import { useSWRConfig } from 'swr'
import {
  BUILTIN_SELF_IMPROVE,
  CHECK_MIN_EVERY_SECS,
  CONTEXT_HINT,
  CONTEXT_LABEL,
  GUARANTEE_MIN_SECS,
  DECISION_LABEL,
  DECISION_TONE,
  GOAL_DEFAULTS,
  LIFECYCLE_LABEL,
  OUTCOME_TONE,
  STATUS_LABEL,
  STATUS_TONE,
  concernsDuty,
  dutiesOf,
  dutyOn,
  errorText,
  lastSkipReason,
  usageTokens,
} from '../goals'
import { lang, t, type TextKey } from '../i18n'
import { fmtDuration, fmtTime, fmtTokens, goalExtension, toText, useQuery } from '../lib'
import {
  dataModel,
  OpenDanError,
  type CheckOutcome,
  type GoalActivation,
  type GoalBudget,
  type GoalChange,
  type GoalCheckChange,
  type GoalDefinition,
  type GoalSchedule,
  type GoalScheduleSpec,
  type GoalState,
  type GoalUsage,
  type MaintenanceState,
  type SkillsState,
} from '../model'
import { Badge, ConfirmDialog, Dot, Empty, ErrorBox, Fields, Mono, Note, PageHead, Panel, Pre, Sid, Tag, Time, type ConfirmRequest } from '../ui'
import { JobsPanel } from './GoalJobs'
import { NextOpportunity, SkipReason } from './Goals'

const ACTIVATIONS = 200
const CHANGES = 50
const PERIODS = 7

const list = (items?: string[]): ReactNode => (items?.length ? <ul className="list-disc pl-4 text-xs leading-5 marker:text-mute">{items.map((x) => <li key={x}>{x}</li>)}</ul> : null)

interface DialogSpec {
  title: string
  hint: string
  confirmLabel: string
  reasonRequired?: boolean
  option?: TextKey
  danger?: boolean
  run: (reason: string, option: boolean) => Promise<string>
}

function GoalDialog({ spec, onClose, onDone }: { spec: DialogSpec; onClose: () => void; onDone: (what: string) => void }) {
  const [reason, setReason] = useState('')
  const [option, setOption] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const confirm = async () => {
    if (spec.reasonRequired && !reason.trim()) {
      setError(new Error(t('opReasonRequired')))
      return
    }
    setBusy(true)
    setError(null)
    try {
      onDone(await spec.run(reason.trim(), option))
      onClose()
    } catch (e) {
      setError(e)
      setBusy(false)
    }
  }
  return (
    <div className="scrim">
      <form
        role="dialog"
        aria-modal="true"
        aria-label={spec.title}
        className="dialog"
        onSubmit={(e) => {
          e.preventDefault()
          void confirm()
        }}
      >
        <h3 className="mb-2 text-[15px] font-medium leading-6">{spec.title}</h3>
        <p className="mb-4 text-xs leading-5 text-mute">{spec.hint}</p>
        <label className="mb-4 block text-xs text-mute">
          {t(spec.reasonRequired ? 'opReason' : 'opReasonOptional')}
          <input className="input mt-1 w-full" value={reason} onChange={(e) => setReason(e.target.value)} />
        </label>
        {spec.option && (
          <label className="mb-4 flex items-center gap-2 text-xs">
            <input type="checkbox" className="accent-[var(--accent)]" checked={option} onChange={(e) => setOption(e.target.checked)} />
            {t(spec.option)}
          </label>
        )}
        <ErrorBox error={error} />
        <div className="flex justify-end gap-2">
          <button type="button" className="btn" onClick={onClose} disabled={busy}>
            {t('cancel')}
          </button>
          <button type="submit" className={clsx('btn', spec.danger ? 'btn-danger' : 'btn-primary')} disabled={busy}>
            {spec.confirmLabel}
          </button>
        </div>
      </form>
    </div>
  )
}

/** `dutiesOff`: the self improvement Goal is off because every duty of it is. */
function Operations({ goal, schedule, dutiesOff, onDone }: { goal: GoalDefinition; schedule?: GoalSchedule | null; dutiesOff: boolean; onDone: () => void }) {
  const [spec, setSpec] = useState<DialogSpec | null>(null)
  const [confirm, setConfirm] = useState<ConfirmRequest | null>(null)
  const [done, setDone] = useState('')
  const ext = goalExtension(goal)
  const builtin = Boolean(ext?.builtin)
  const off = Boolean(schedule?.switched_off)
  const live = (goal.status === 'active' || goal.status === 'paused') && !off
  const ended = goal.status === 'archived' || goal.status === 'achieved'
  const id = goal.goal_id
  const vars = { title: goal.title }
  const setStatus = (status: 'paused' | 'active' | 'archived', title: TextKey, hint: TextKey, label: TextKey, danger = false) =>
    setSpec({
      title: t(title, vars),
      hint: t(hint, vars),
      confirmLabel: t(label),
      danger,
      reasonRequired: status === 'archived',
      run: async (reason) => t('opStatusSet', { status: t(STATUS_LABEL[(await dataModel.setGoalStatus(id, status, reason || undefined)).status]) }),
    })
  return (
    <Panel title={t('goalOperations')} testId="goal-operations">
      {builtin && (
        <div className="mb-3 flex flex-wrap items-center gap-x-6 gap-y-1 text-xs" data-testid="goal-builtin-info">
          <span>{t('goalSystemBuiltin')}</span>
          <span className="text-mute">
            {t('goalPolicyVersion')}: <Mono className="text-fg">{ext?.policy_version ?? 0}</Mono>
          </span>
          {!dutiesOff && (
            <span className="inline-flex items-baseline gap-2 text-mute">
              {t('goalConfigSwitch')}:
              <span className="inline-flex items-baseline gap-1.5 text-fg" data-testid="goal-config-switch">
                <Dot tone={off ? 'bad' : 'ok'} className="self-center" />
                {t(off ? 'switchOff' : 'switchOn')}
              </span>
            </span>
          )}
        </div>
      )}
      {off && <p className="mb-3 text-xs leading-5 text-mute" data-testid="goal-off-hint">{t(dutiesOff ? 'goalSwitchedOffDuties' : 'goalSwitchedOffHint')}</p>}
      <div className="flex flex-wrap items-center gap-2">
        {live && (
          <button
            className="btn btn-primary"
            onClick={() =>
              setSpec({
                title: t('opActivateTitle', vars),
                hint: t('opActivateHint'),
                confirmLabel: t('opActivate'),
                run: async (reason) => t('opActivated', { index: (await dataModel.activateGoal(id, reason || undefined)).index }),
              })
            }
          >
            {t('opActivate')}
          </button>
        )}
        {live && goal.status === 'active' && (
          <button className="btn" onClick={() => setStatus('paused', 'opPauseTitle', 'opPauseHint', 'opPause')}>
            {t('opPause')}
          </button>
        )}
        {live && goal.status === 'paused' && (
          <button className="btn" onClick={() => setStatus('active', 'opResumeTitle', 'opResumeHint', 'opResume')}>
            {t('opResume')}
          </button>
        )}
        {live && (
          <button
            className="btn text-bad"
            disabled={builtin}
            title={builtin ? t('opArchiveBuiltinHint') : undefined}
            onClick={() => setStatus('archived', 'opArchiveTitle', 'opArchiveHint', 'opArchive', true)}
          >
            {t('opArchive')}
          </button>
        )}
        {live && (
          <button
            className="btn"
            onClick={() =>
              setSpec({
                title: t('opRestartTitle', vars),
                hint: t('opRestartHint'),
                confirmLabel: t('opRestart'),
                reasonRequired: true,
                option: 'opCarryState',
                run: async (reason, carry) => t('opEpochOpened', { epoch: (await dataModel.restartGoal(id, reason, carry)).session.epoch }),
              })
            }
          >
            {t('opRestart')}
          </button>
        )}
        {ended && (
          <button
            className="btn btn-primary"
            onClick={() =>
              setSpec({
                title: t('opReopenTitle', vars),
                hint: t('opReopenHint'),
                confirmLabel: t('opReopen'),
                reasonRequired: true,
                option: 'opFreshState',
                run: async (reason, fresh) => t('opEpochOpened', { epoch: (await dataModel.reopenGoal(id, reason, fresh)).session.epoch }),
              })
            }
          >
            {t('opReopen')}
          </button>
        )}
        {ended && !builtin && (
          <button
            className="btn text-bad"
            data-testid="goal-delete"
            onClick={() =>
              setConfirm({
                title: t('opDeleteTitle', vars),
                detail: t('opDeleteHint'),
                confirmLabel: t('opDelete'),
                danger: true,
                run: async () => {
                  await dataModel.deleteGoal(id)
                  window.location.hash = '#/'
                },
              })
            }
          >
            {t('opDelete')}
          </button>
        )}
        {builtin && live && <span className="text-xs text-mute">{t('opArchiveBuiltinHint')}</span>}
      </div>
      {done && (
        <Note tone="ok" testId="goal-operation-result" className="mt-3">
          {t('opDone', { what: done })}
        </Note>
      )}
      {confirm && <ConfirmDialog request={confirm} onClose={() => setConfirm(null)} />}
      {spec && (
        <GoalDialog
          spec={spec}
          onClose={() => setSpec(null)}
          onDone={(what) => {
            setDone(what)
            onDone()
          }}
        />
      )}
    </Panel>
  )
}

const scheduleText = (schedule?: GoalScheduleSpec): string =>
  [
    schedule?.cron ? t('gateCron', { expr: schedule.cron, zone: schedule.timezone || 'UTC' }) : '',
    schedule?.every_secs ? t('goalEvery', { n: fmtDuration(schedule.every_secs) }) : '',
    schedule?.check ? t('goalCheckScriptV', { v: schedule.check.version }) : '',
    schedule?.min_interval_secs != null ? t('goalMinInterval', { n: fmtDuration(schedule.min_interval_secs) }) : '',
    schedule?.guarantee_secs != null ? (schedule.guarantee_secs ? t('goalGuarantee', { n: fmtDuration(schedule.guarantee_secs) }) : t('goalGuaranteeOff')) : '',
    schedule?.start_on_create ? t('goalStartOnCreate') : '',
  ]
    .filter(Boolean)
    .join(' · ')

const DIFF_FIELDS = [
  'title',
  'objective',
  'scope',
  'lifecycle',
  'achieved_when',
  'healthy_state',
  'distance_evaluation',
  'constraints',
  'initial_skills',
  'budget',
  'schedule',
  'behavior',
] as const

/** A value as the diff compares it: object keys in order, nothing for an empty value. */
const canon = (value: unknown): unknown => {
  if (value == null || value === '') return undefined
  if (Array.isArray(value)) return value.length ? value.map(canon) : undefined
  if (typeof value === 'object') {
    const entries = Object.keys(value)
      .sort()
      .map((k) => [k, canon((value as Record<string, unknown>)[k])] as const)
      .filter(([, v]) => v !== undefined)
    return entries.length ? Object.fromEntries(entries) : undefined
  }
  return value
}
const sameValue = (a: unknown, b: unknown) => JSON.stringify(canon(a)) === JSON.stringify(canon(b))

/** Field by field: what revision `revision` changed from the one before. */
function RevisionDiff({ goalId, revision }: { goalId: string; revision: number }) {
  const before = useQuery(['goals.revision', goalId, revision - 1], () => dataModel.goalRevision(goalId, revision - 1), false)
  const after = useQuery(['goals.revision', goalId, revision], () => dataModel.goalRevision(goalId, revision), false)
  const error = before.error ?? after.error
  const rows = before.data && after.data ? DIFF_FIELDS.filter((f) => !sameValue(before.data![f], after.data![f])) : []
  const text = (value: unknown) => {
    const v = canon(value)
    return v === undefined ? '–' : toText(v)
  }
  return (
    <div className="mt-4 border-t border-line pt-3" data-testid="goal-revision-diff">
      <h3 className="mb-2 text-xs font-medium text-mute">{t('goalDiffTitle', { from: revision - 1, to: revision })}</h3>
      <ErrorBox error={error} />
      {!before.data || !after.data ? (
        !error && <Empty>{t('loading')}</Empty>
      ) : rows.length ? (
        rows.map((field) => (
          <div key={field} className="mb-3 min-w-0 text-xs" data-testid={`goal-diff-${field}`}>
            <div className="mb-1 font-mono font-medium">{field}</div>
            <pre className="whitespace-pre-wrap break-words rounded-t-lg bg-bg px-3 py-1 font-mono leading-5 text-bad">− {text(before.data![field])}</pre>
            <pre className="whitespace-pre-wrap break-words rounded-b-lg border-t border-line bg-bg px-3 py-1 font-mono leading-5 text-ok">+ {text(after.data![field])}</pre>
          </div>
        ))
      ) : (
        <Empty>{t('goalDiffNone')}</Empty>
      )}
    </div>
  )
}

function Definition({ goal }: { goal: GoalDefinition }) {
  const [rev, setRev] = useState<number | null>(null)
  const [diff, setDiff] = useState(false)
  const snapshot = useQuery(rev != null ? ['goals.revision', goal.goal_id, rev] : null, () => dataModel.goalRevision(goal.goal_id, rev!), false)
  const shown = (rev != null && snapshot.data) || goal
  const shownRevision = rev ?? goal.revision
  const revisions = Array.from({ length: goal.revision }, (_, i) => goal.revision - i)
  const budget = shown.budget
  const schedule = shown.schedule
  return (
    <Panel
      title={t('goalDefinition')}
      testId="goal-definition"
      extra={
        <label className="flex items-center gap-2 text-xs text-mute">
          {t('goalRevision')}
          <select className="input" aria-label={t('goalRevision')} value={rev ?? goal.revision} onChange={(e) => setRev(Number(e.target.value) === goal.revision ? null : Number(e.target.value))}>
            {revisions.map((n) => (
              <option key={n} value={n}>
                {n}
              </option>
            ))}
          </select>
        </label>
      }
    >
      <ErrorBox error={snapshot.error} />
      <Fields
        rows={[
          [t('goalObjective'), <span className="text-xs">{shown.objective}</span>],
          [t('goalLifecycle'), t(LIFECYCLE_LABEL[shown.lifecycle ?? 'maintain'])],
          [t('goalHealthyState'), shown.healthy_state ? <span className="text-xs">{shown.healthy_state}</span> : null],
          [t('goalAchievedWhen'), shown.achieved_when ? <span className="text-xs">{shown.achieved_when}</span> : null],
          [t('goalConstraints'), list(shown.constraints)],
          [
            t('goalScope'),
            shown.scope && (shown.scope.objects?.length || shown.scope.paths?.length || shown.scope.workspace) ? (
              <Mono>{[...(shown.scope.objects ?? []), ...(shown.scope.paths ?? []), ...(shown.scope.workspace ? [`workspace:${shown.scope.workspace}`] : [])].join(', ')}</Mono>
            ) : null,
          ],
          [
            t('goalBudget'),
            budget ? (
              <Mono>
                {[
                  budget.activation?.max_total_tokens != null && `activation ≤ ${fmtTokens(budget.activation.max_total_tokens)} tokens`,
                  budget.activation?.max_runs != null && `≤ ${budget.activation.max_runs} runs`,
                  budget.activation?.max_wall_secs != null && `≤ ${fmtDuration(budget.activation.max_wall_secs)} wall`,
                  budget.period?.max_total_tokens != null && `period ≤ ${fmtTokens(budget.period.max_total_tokens)} tokens`,
                  budget.period?.max_activations != null && `≤ ${budget.period.max_activations} activations`,
                  budget.period?.max_works != null && `≤ ${budget.period.max_works} works`,
                  budget.period?.window_secs != null && `window ${fmtDuration(budget.period.window_secs)}`,
                ]
                  .filter(Boolean)
                  .join(' · ')}
              </Mono>
            ) : null,
          ],
          [
            t('goalScheduleSpec'),
            scheduleText(schedule) ? (
              <span className="text-xs">{scheduleText(schedule)}</span>
            ) : (
              <span className="text-xs text-mute">{t('goalManualOnly')}</span>
            ),
          ],
          [t('goalBehavior'), shown.behavior ? <Mono>{shown.behavior}</Mono> : null],
          [t('goalRevision'), <Mono>{shown.revision}{shown.revision !== goal.revision ? ` / ${goal.revision}` : ''}</Mono>],
          [
            t('goalCreatedBy'),
            <span data-testid="goal-created-by">
              <Mono>{goal.created_by.principal} {t('observeVia')} {goal.created_by.via}</Mono>
              {goal.created_by.work && <span className="text-xs text-mute"> · {t('observeWork')} <Sid sid={goal.created_by.work} /></span>}
            </span>,
          ],
          [
            t('goalStatusField'),
            <span className="flex flex-wrap items-center gap-1">
              <Badge value={t(STATUS_LABEL[goal.status])} tone={STATUS_TONE[goal.status]} />
              {goal.status_reason && <span className="text-xs text-mute">{goal.status_reason}</span>}
              {goal.status_changed_at_ms ? <Time ms={goal.status_changed_at_ms} /> : null}
            </span>,
          ],
          [
            t('goalEpochs'),
            goal.epochs?.length ? (
              <ul className="divide-y divide-line">
                {goal.epochs.map((ep) => (
                  <li key={ep.epoch} className="py-2 first:pt-0 last:pb-0 text-xs leading-5" data-testid={`goal-epoch-${ep.epoch}`}>
                    <div className="flex flex-wrap items-baseline gap-x-3">
                      <span className="font-mono text-mute">#{ep.epoch}</span>
                      <Tag>{ep.start}</Tag>
                      <Sid sid={ep.sid} />
                      <Time ms={ep.started_at_ms} />
                      {ep.end && <Tag>→ {ep.end}</Tag>}
                    </div>
                    {(ep.end_reason ?? ep.reason) && <div>{ep.end_reason ?? ep.reason}</div>}
                  </li>
                ))}
              </ul>
            ) : null,
          ],
        ]}
      />
      {shownRevision > 1 && (
        <button className="btn mt-3" aria-expanded={diff} onClick={() => setDiff(!diff)} data-testid="goal-diff-toggle">
          {diff ? t('goalDiffHide') : t('goalDiffShow', { n: shownRevision - 1 })}
        </button>
      )}
      {diff && shownRevision > 1 && <RevisionDiff goalId={goal.goal_id} revision={shownRevision} />}
    </Panel>
  )
}

function GoalStatePanel({ goal, state }: { goal: GoalDefinition; state?: GoalState | null }) {
  if (!state) {
    return (
      <Panel title={t('goalStateTitle')} testId="goal-state">
        <Empty>{state === null ? t('goalNoState') : t('loading')}</Empty>
      </Panel>
    )
  }
  const usage = state.usage
  const period = goal.budget?.period
  const used = usageTokens(usage).total
  const remaining = (max: number | undefined, value: number) => (max != null ? ` / ${fmtTokens(max)} (${t('goalRemaining', { n: fmtTokens(Math.max(0, max - value)) })})` : '')
  return (
    <Panel title={t('goalStateTitle')} testId="goal-state" extra={<span className="font-mono tabular-nums">{t('observeRev')} {state.rev} {t('observeEpoch')} {state.epoch}</span>}>
      <Fields
        rows={[
          [
            t('goalDistance'),
            state.distance ? (
              <span className="text-xs">
                {state.distance.text}
                {state.distance.observed_at_ms ? <span className="ml-1 text-mute">· <Time ms={state.distance.observed_at_ms} /></span> : null}
                {state.distance.unknowns?.length ? (
                  <span className="block text-mute">
                    {t('goalUnknowns')}: {state.distance.unknowns.join('; ')}
                  </span>
                ) : null}
              </span>
            ) : null,
          ],
          [t('goalPending'), list(state.pending)],
          [
            t('goalQuestions'),
            state.questions?.length ? (
              <ul className="text-xs">
                {state.questions.map((q, i) => (
                  <li key={`${q.epoch}-${q.activation}-${i}`} className="mb-2 leading-5" data-testid="goal-question">
                    <Badge value={q.status ?? 'open'} tone={q.status === 'answered' ? 'ok' : q.status === 'open' || !q.status ? 'waiting' : 'finished'} /> {q.text}
                    <span className="block text-mute">
                      #{q.epoch}.{q.activation} · <Time ms={q.at_ms} />
                      {q.notify_id && <> · {t('goalNotification')} <Mono>{q.notify_id}</Mono></>}
                      {q.candidate_id && <> · {t('goalCandidate')} <Mono>{q.candidate_id}</Mono></>}
                    </span>
                    {q.options?.length ? (
                      <span className="block text-mute" data-testid="goal-question-options">
                        {t('goalOptions')}: {q.options.map((o) => o.label).join(' · ')}{q.allow_text && ` · ${t('goalOptionText')}`}
                      </span>
                    ) : null}
                    {q.answer && <span className="block whitespace-pre-line">{t('goalAnswer')}: {q.answer}</span>}
                  </li>
                ))}
              </ul>
            ) : null,
          ],
          [
            t('goalActiveWorks'),
            state.active_works?.length ? (
              <ul className="text-xs">
                {state.active_works.map((w) => (
                  <li key={w.sid}>
                    <Sid sid={w.sid} /> {w.objective} <span className="text-mute">#{w.epoch}.{w.created_in_activation}</span>
                  </li>
                ))}
              </ul>
            ) : null,
          ],
          [
            t('goalRecentWorks'),
            state.recent_works?.length ? (
              <ul className="text-xs">
                {state.recent_works.map((w) => (
                  <li key={w.sid}>
                    <Sid sid={w.sid} /> {w.outcome && <Badge value={w.outcome} />} {w.one_line_status}
                    <span className="text-mute"> · #{w.absorbed_in[0]}.{w.absorbed_in[1]}</span>
                  </li>
                ))}
              </ul>
            ) : null,
          ],
          [
            t('goalUsage'),
            <span className="text-xs" data-testid="goal-usage">
              {t('goalUsageLine', { tokens: fmtTokens(used), activations: usage.activations ?? 0, works: usage.works ?? 0 })}
              <span className="block text-mute">
                {t('tokens')} {fmtTokens(used)}{remaining(period?.max_total_tokens, used)}
                {period?.max_activations != null && ` · activations ${usage.activations ?? 0} / ${period.max_activations}`}
                {period?.max_works != null && ` · works ${usage.works ?? 0} / ${period.max_works}`}
                {' · '}{t('goalPeriodSince', { time: new Date(usage.period_start_ms).toLocaleString(lang) })}
              </span>
            </span>,
          ],
          [t('goalLastError'), state.last_error != null ? <Pre value={state.last_error} className="text-bad" /> : null],
        ]}
      />
    </Panel>
  )
}

function Activations({ goal, activations, error }: { goal: GoalDefinition; activations?: GoalActivation[]; error?: unknown }) {
  const groups = useMemo(() => {
    const byEpoch = new Map<number, GoalActivation[]>()
    for (const a of activations ?? []) byEpoch.set(a.epoch, [...(byEpoch.get(a.epoch) ?? []), a])
    return [...byEpoch.entries()].sort((a, b) => b[0] - a[0]).map(([epoch, rows]) => ({ epoch, rows: rows.sort((a, b) => b.seq - a.seq) }))
  }, [activations])
  return (
    <Panel title={t('goalActivations')} count={activations?.length ?? 0} testId="goal-activations">
      <ErrorBox error={error} />
      {groups.length ? (
        groups.map(({ epoch, rows }) => {
          const ep = goal.epochs?.find((e) => e.epoch === epoch)
          const sid = ep?.sid ?? rows[0].session_id
          return (
            <div key={epoch} className="mb-4 last:mb-0" data-testid={`activations-epoch-${epoch}`}>
              <div className="mb-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs">
                <span className="font-medium">{t('goalEpochN', { n: epoch })}</span>
                {ep && <Tag>{ep.start}</Tag>}
                {ep?.end && <Tag>→ {ep.end}</Tag>}
                <span className="text-mute">{t('goalSession')}</span> <Sid sid={sid} />
              </div>
              <table className="tbl">
                <thead>
                  <tr>
                    <th>#</th>
                    <th>{t('goalReasons')}</th>
                    <th>{t('goalOutcome')}</th>
                    <th>{t('goalDecision')}</th>
                    <th>{t('goalStarted')}</th>
                    <th>{t('goalCost')}</th>
                    <th>{t('goalSummary')}</th>
                    <th>{t('goalSession')}</th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((a) => (
                    <tr key={a.seq} data-testid="activation-row">
                      <td className="w-px font-mono text-xs text-mute">{a.seq}</td>
                      <td className="text-xs">
                        {(a.reasons ?? []).map((r, i) => (
                          <div key={`${r.key}-${i}`}>
                            <Tag>{r.kind}</Tag>
                            {r.note && <span className="ml-2">{r.note}</span>}
                            {r.ref && <Mono className="ml-2 text-mute">{r.ref}</Mono>}
                            {r.missed ? <span className="ml-2 text-mute">{t('observeMissed')} {r.missed}</span> : null}
                          </div>
                        ))}
                      </td>
                      <td className="w-px"><Badge value={a.outcome} tone={OUTCOME_TONE[a.outcome]} /></td>
                      <td className="w-px"><Badge value={t(DECISION_LABEL[a.decision])} tone={DECISION_TONE[a.decision]} /></td>
                      <td className="w-px">
                        <Time ms={a.started_at_ms} />
                        {a.ended_at_ms > a.started_at_ms && <span className="block text-xs text-mute">{Math.round((a.ended_at_ms - a.started_at_ms) / 1000)}s</span>}
                      </td>
                      <td className="w-px whitespace-nowrap text-xs">
                        {t('goalRuns', { n: a.cost?.runs ?? 0 })} · {fmtTokens(a.cost?.total_tokens ?? 0)}
                      </td>
                      <td className="min-w-[16rem] text-xs">
                        {a.summary}
                        {a.works_created?.length ? <span className="block text-mute">+ {a.works_created.map((w) => <Sid key={w} sid={w} />)}</span> : null}
                        {a.end_reason && <span className="block text-mute">{a.end_reason}</span>}
                      </td>
                      <td className="w-px"><Sid sid={a.session_id} /></td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )
        })
      ) : (
        <Empty>{activations ? t('goalNoActivations') : t('loading')}</Empty>
      )}
    </Panel>
  )
}

/** The goal's statistics window (fixed windows, as the host counts them) and its usage there; an older window counts as zero. */
const currentPeriod = (goal: GoalDefinition, state?: GoalState | null) => {
  const windowSecs = goal.budget?.period?.window_secs || GOAL_DEFAULTS.window_secs
  const start = Math.floor(Date.now() / (windowSecs * 1000)) * windowSecs * 1000
  const usage: GoalUsage | undefined = state && state.usage.period_start_ms >= start ? state.usage : undefined
  return { windowSecs, start, usage }
}

const CHECK_TONE: Record<CheckOutcome, string> = { true: 'ok', false: 'finished', error: 'bad' }
const HOLD_LABEL: Record<string, TextKey> = { min_interval: 'gateHoldInterval', period_budget: 'gateHoldPeriod', agent_budget: 'gateHoldAgent', guarantee: 'gateHoldGuarantee' }
const heldText = (held: string) => (held === 'waiting' ? t('gateCheckHeldWaiting') : t('gateCheckHeld', { reason: held in HOLD_LABEL ? t(HOLD_LABEL[held]) : held }))
const withDefault = (value: number | undefined, fallback: number) =>
  value != null ? fmtDuration(value) : `${fmtDuration(fallback)} (${t('gateDefault')})`

function CheckScript({ goalId, version }: { goalId: string; version: number }) {
  const text = useQuery(['goals.check_script', goalId, version], () => dataModel.goalCheckScript(goalId, version), false)
  return (
    <div className="mt-2" data-testid="gate-script-text">
      <ErrorBox error={text.error} />
      {text.data != null ? <Pre value={text.data} /> : !text.error && <Empty>{text.data === null ? t('gateNoScriptText') : t('loading')}</Empty>}
    </div>
  )
}

type TimetableMode = 'default' | 'every' | 'cron'
type FormText = 'interval' | 'guarantee' | 'periodTokens' | 'window' | 'works' | 'actTokens' | 'runs' | 'wall' | 'every' | 'cron' | 'timezone' | 'reason'
const fieldText = (n?: number) => (n != null ? String(n) : '')
const localZone = () => {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone ?? ''
  } catch {
    return ''
  }
}

/** The owner edits the budget and the gates: a revision for those, a check change for the timetable. */
function GatesForm({ goal, onClose, onSaved, onConflict }: {
  goal: GoalDefinition
  onClose: () => void
  onSaved: (what: string) => void
  onConflict: (error: unknown) => void
}) {
  const s = goal.schedule ?? {}
  const b = goal.budget ?? {}
  const [revision] = useState(goal.revision)
  const [text, setText] = useState<Record<FormText, string>>({
    interval: fieldText(s.min_interval_secs),
    guarantee: s.guarantee_secs ? String(s.guarantee_secs) : '',
    periodTokens: fieldText(b.period?.max_total_tokens),
    window: fieldText(b.period?.window_secs),
    works: fieldText(b.period?.max_works),
    actTokens: fieldText(b.activation?.max_total_tokens),
    runs: fieldText(b.activation?.max_runs),
    wall: fieldText(b.activation?.max_wall_secs),
    every: fieldText(s.every_secs),
    cron: s.cron ?? '',
    timezone: s.timezone ?? '',
    reason: '',
  })
  const [guaranteeOff, setGuaranteeOff] = useState(s.guarantee_secs === 0)
  const [mode, setMode] = useState<TimetableMode>(s.cron ? 'cron' : s.every_secs ? 'every' : 'default')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const update = (key: FormText, value: string) => setText((old) => ({ ...old, [key]: value }))
  const parse = (key: FormText, label: TextKey, min: number): number | undefined => {
    const raw = text[key].trim()
    if (!raw) return undefined
    const n = Number(raw)
    if (!Number.isInteger(n) || n < min) throw new Error(t('formNumber', { field: t(label), min }))
    return n
  }
  const field = (key: FormText, label: TextKey, disabled = false) => (
    <label className="block min-w-0 text-xs text-mute">
      {t(label)}
      <input className="input mt-1 block w-full" inputMode="numeric" placeholder={t('gateDefault')} disabled={disabled} value={text[key]} onChange={(e) => update(key, e.target.value)} />
    </label>
  )

  const submit = async () => {
    let budget: GoalBudget
    let schedule: GoalScheduleSpec
    let change: GoalCheckChange | null = null
    try {
      budget = {
        activation: { ...b.activation, max_total_tokens: parse('actTokens', 'formActTokens', 1), max_runs: parse('runs', 'formRuns', 1), max_wall_secs: parse('wall', 'formWall', 1) },
        period: { ...b.period, max_total_tokens: parse('periodTokens', 'formPeriodTokens', 1), window_secs: parse('window', 'formWindow', 1), max_works: parse('works', 'formWorks', 0) },
      }
      schedule = { ...s, min_interval_secs: parse('interval', 'formInterval', 0), guarantee_secs: guaranteeOff ? 0 : parse('guarantee', 'formGuarantee', GUARANTEE_MIN_SECS) }
      if (mode === 'default') {
        schedule = { ...schedule, every_secs: undefined, cron: undefined, timezone: undefined }
      } else if (mode === 'every') {
        const every = parse('every', 'formEvery', CHECK_MIN_EVERY_SECS)
        if (every == null) throw new Error(t('formRequired', { field: t('formEvery') }))
        if (every !== s.every_secs) change = { every_secs: every }
      } else {
        const cron = text.cron.trim()
        const timezone = text.timezone.trim()
        if (!cron) throw new Error(t('formRequired', { field: t('formCron') }))
        if (cron !== s.cron || timezone !== (s.timezone ?? '')) change = { cron, timezone }
      }
    } catch (e) {
      setError(e)
      return
    }
    const reason = text.reason.trim()
    const revise = !sameValue(budget, goal.budget) || !sameValue(schedule, s)
    if (!revise && !change) {
      onSaved(t('formNoChange'))
      onClose()
      return
    }
    setBusy(true)
    setError(null)
    try {
      let saved = revision
      if (revise) saved = (await dataModel.reviseGoal(goal.goal_id, { expected_revision: revision, budget, schedule, ...(reason ? { reason } : {}) })).revision
      if (change) await dataModel.setGoalCheck(goal.goal_id, { ...change, ...(reason ? { reason } : {}) })
      onSaved(t('formSaved', { revision: saved }))
      onClose()
    } catch (e) {
      if (e instanceof OpenDanError && e.kind === 'goal_conflict') {
        onConflict(e)
        return
      }
      setError(e)
      setBusy(false)
    }
  }

  const legend = 'mb-2 text-xs font-medium'
  const group = 'mb-4 grid min-w-0 grid-cols-1 gap-3 sm:grid-cols-2'
  return (
    <form
      className="mt-4 min-w-0 rounded-lg border border-line p-4"
      data-testid="gate-form"
      onSubmit={(e) => {
        e.preventDefault()
        void submit()
      }}
    >
      <p className="mb-4 text-xs leading-5 text-mute">{t('formHint')}</p>
      <fieldset className={group}>
        <legend className={legend}>{t('formGates')}</legend>
        {field('interval', 'formInterval')}
        <div className="min-w-0">
          {field('guarantee', 'formGuarantee', guaranteeOff)}
          <label className="mt-1 flex items-center gap-2 text-xs">
            <input type="checkbox" className="accent-[var(--accent)]" checked={guaranteeOff} onChange={(e) => setGuaranteeOff(e.target.checked)} />
            {t('formGuaranteeOff')}
          </label>
        </div>
      </fieldset>
      <fieldset className={group}>
        <legend className={legend}>{t('gatePeriodBudget')}</legend>
        {field('periodTokens', 'formPeriodTokens')}
        {field('window', 'formWindow')}
        {field('works', 'formWorks')}
      </fieldset>
      <fieldset className={group}>
        <legend className={legend}>{t('formActivation')}</legend>
        {field('actTokens', 'formActTokens')}
        {field('runs', 'formRuns')}
        {field('wall', 'formWall')}
      </fieldset>
      <fieldset className={group}>
        <legend className={legend}>{t('gateTimetable')}</legend>
        <label className="block min-w-0 text-xs text-mute">
          {t('formTimetable')}
          <select
            className="input mt-1 block w-full"
            value={mode}
            onChange={(e) => {
              const next = e.target.value as TimetableMode
              if (next === 'cron' && !text.timezone) update('timezone', localZone())
              setMode(next)
            }}
          >
            <option value="default">{t('formTimetableDefault')}</option>
            <option value="every">{t('formTimetableEvery')}</option>
            <option value="cron">cron</option>
          </select>
        </label>
        {mode === 'every' && field('every', 'formEvery')}
        {mode === 'cron' && (
          <>
            <label className="block min-w-0 text-xs text-mute">
              {t('formCron')}
              <input className="input mt-1 block w-full font-mono" placeholder="0 9 * * *" value={text.cron} onChange={(e) => update('cron', e.target.value)} />
            </label>
            <label className="block min-w-0 text-xs text-mute">
              {t('formTimezone')}
              <input className="input mt-1 block w-full" placeholder="Asia/Shanghai" value={text.timezone} onChange={(e) => update('timezone', e.target.value)} />
            </label>
          </>
        )}
      </fieldset>
      <label className="mb-4 block text-xs text-mute">
        {t('opReasonOptional')}
        <input className="input mt-1 block w-full" value={text.reason} onChange={(e) => update('reason', e.target.value)} />
      </label>
      <ErrorBox error={error} />
      <div className="flex justify-end gap-2">
        <button type="button" className="btn" onClick={onClose} disabled={busy}>
          {t('cancel')}
        </button>
        <button type="submit" className="btn btn-primary" disabled={busy}>
          {t('save')}
        </button>
      </div>
    </form>
  )
}

/** The four gates of a run opportunity (hard guarantee, hard interval, period budget, check) and what they did this period. */
function Gates({ goal, state, schedule, onDone }: { goal: GoalDefinition; state?: GoalState | null; schedule?: GoalSchedule | null; onDone: () => void }) {
  const [editing, setEditing] = useState(false)
  const [script, setScript] = useState(false)
  const [spec, setSpec] = useState<DialogSpec | null>(null)
  const [done, setDone] = useState('')
  const [conflict, setConflict] = useState<unknown>(null)
  const s = goal.schedule ?? {}
  const check = s.check
  const limits = goal.budget?.period
  const { windowSecs, start, usage } = currentPeriod(goal, state)
  const tokens = usageTokens(usage)
  const limit = limits?.max_total_tokens ?? GOAL_DEFAULTS.period_max_total_tokens
  const stats = schedule && schedule.stats.period_start_ms >= start ? schedule.stats : undefined
  const holds = state && state.holds.period_start_ms >= start ? state.holds : undefined
  const last = schedule?.last_check
  const holding = state?.holding
  const pkg = check?.package
  const restorable = Boolean(pkg) && check?.source !== `package:${pkg}`
  const editable = (goal.status === 'active' || goal.status === 'paused') && !schedule?.switched_off
  const context = s.context ?? GOAL_DEFAULTS.context
  const otherContext = context === 'fresh' ? 'carry' : 'fresh'
  const timetable = s.cron
    ? t('gateCron', { expr: s.cron, zone: s.timezone || 'UTC' })
    : s.every_secs
      ? t('goalEvery', { n: fmtDuration(s.every_secs) })
      : check
        ? `${t('goalEvery', { n: fmtDuration(GOAL_DEFAULTS.check_every_secs) })} (${t('gateDefault')})`
        : t('gateNoTimetable')
  const finished = (what: string) => {
    setDone(what)
    setConflict(null)
    onDone()
  }
  return (
    <Panel title={t('gatesTitle')} testId="goal-gates">
      <p className="mb-4 max-w-2xl text-xs leading-5 text-mute">{t('gatesHint')}</p>
      <Fields
        rows={[
          [
            t('gateGuarantee'),
            <span className="text-xs" data-testid="gate-guarantee">
              {s.guarantee_secs === 0 ? t('gateOff') : withDefault(s.guarantee_secs, GOAL_DEFAULTS.guarantee_secs)}
            </span>,
          ],
          [t('gateInterval'), <span className="text-xs" data-testid="gate-interval">{withDefault(s.min_interval_secs, GOAL_DEFAULTS.min_interval_secs)}</span>],
          [
            t('gatePeriodBudget'),
            <span className="text-xs" data-testid="gate-budget">
              {t('gateUsed', {
                used: fmtTokens(tokens.total),
                limit: limits?.max_total_tokens != null ? fmtTokens(limit) : `${fmtTokens(limit)} (${t('gateDefault')})`,
                remaining: fmtTokens(Math.max(0, limit - tokens.total)),
              })}
              <span className="block text-mute">{t('gateUsedSplit', { goal: fmtTokens(tokens.goal), works: fmtTokens(tokens.works), jobs: fmtTokens(tokens.jobs) })}</span>
              {limits?.max_works != null && <span className="block text-mute">{t('gateWorks', { n: usage?.works ?? 0, max: limits.max_works })}</span>}
              <span className="block text-mute">{t('gateWindow', { window: fmtDuration(windowSecs), time: fmtTime(start + windowSecs * 1000) })}</span>
            </span>,
          ],
          [t('gateTimetable'), <span className="text-xs" data-testid="gate-timetable">{timetable}</span>],
          [
            t('gateScript'),
            check ? (
              <span className="text-xs" data-testid="gate-script">
                <Mono>v{check.version} · {check.source}</Mono> <Time ms={check.updated_at_ms} />
                {pkg && <span className="block text-mute">{t('gateScriptPackage', { path: pkg })}</span>}
              </span>
            ) : (
              <span className="text-xs text-mute" data-testid="gate-script">{t('gateNoScript')}</span>
            ),
          ],
          [
            t('gateLastCheck'),
            last ? (
              <span className="text-xs" data-testid="gate-last-check">
                <Badge value={last.outcome} tone={CHECK_TONE[last.outcome]} /> <Time ms={last.at_ms} />
                <span className="text-mute"> · v{last.script_version} · {last.elapsed_ms} ms</span>
                {last.held && (
                  <span className="block text-mute" data-testid="gate-last-check-held">
                    {heldText(last.held)}
                  </span>
                )}
                {last.notified && (
                  <span className="block" data-testid="gate-last-check-notified">{t('gateCheckNotified', { title: last.notified })}</span>
                )}
                {last.reason && <span className="block">{last.reason}</span>}
              </span>
            ) : null,
          ],
          [
            t('gateCheckErrors'),
            schedule && (schedule.check_errors || schedule.last_check_error) ? (
              <span className={clsx('text-xs', schedule.check_errors ? 'text-bad' : 'text-mute')} data-testid="gate-check-errors">
                {t('gateErrorsLine', { n: schedule.check_errors })}
                {schedule.last_check_error && <span className="block break-words">{t('goalLastError')}: {schedule.last_check_error}</span>}
              </span>
            ) : null,
          ],
          [
            t('gateCounts'),
            <span className="text-xs" data-testid="gate-counts">
              <span className="block">{t('gateCountChecks', { true: stats?.checks_true ?? 0, false: stats?.checks_false ?? 0, error: stats?.checks_error ?? 0 })}</span>
              <span className="block">{t('gateCountSkipped', { interval: stats?.skipped_min_interval ?? 0, budget: stats?.skipped_budget ?? 0 })}</span>
              <span className="block">{t('gateCountHeld', { interval: holds?.min_interval ?? 0, budget: holds?.budget ?? 0 })}</span>
              <span className="block">{t('gateCountGuarantees', { n: stats?.guarantees ?? 0 })}</span>
              <span className="block">{t('gateCountNotified', { n: stats?.notified ?? 0 })}</span>
            </span>,
          ],
          [
            t('gateContext'),
            <span className="text-xs" data-testid="gate-context">
              {t(CONTEXT_LABEL[context])}{!s.context && ` (${t('gateDefault')})`}
              <span className="block max-w-2xl text-mute">{t(CONTEXT_HINT[context])}</span>
            </span>,
          ],
          [t('gateNoAction'), <span className="text-xs" data-testid="gate-no-action">{state?.consecutive_no_action ?? 0}</span>],
          [
            t('gateHolding'),
            holding ? (
              <span className="inline-flex flex-wrap items-baseline gap-x-1 text-xs" data-testid="gate-holding">
                <Dot tone="warn" className="mr-1 self-center" />
                {t(HOLD_LABEL[holding.reason])} · {t('gateSince')} <Time ms={holding.since_ms} />
                {holding.until_ms ? <> · {t('gateUntil')} <Time ms={holding.until_ms} /></> : null}
              </span>
            ) : (
              <span className="text-xs text-mute" data-testid="gate-holding">{t('gateNotHolding')}</span>
            ),
          ],
        ]}
      />
      <div className="mt-4 flex flex-wrap gap-2">
        {check && (
          <button className="btn" onClick={() => setScript(!script)} data-testid="gate-script-toggle">
            {t(script ? 'gateScriptHide' : 'gateScriptShow')}
          </button>
        )}
        {restorable && editable && (
          <button
            className="btn"
            data-testid="gate-restore"
            onClick={() =>
              setSpec({
                title: t('gateRestoreTitle', { title: goal.title }),
                hint: t('gateRestoreHint', { path: pkg ?? '' }),
                confirmLabel: t('gateRestore'),
                run: async (reason) =>
                  t('gateRestored', { v: (await dataModel.setGoalCheck(goal.goal_id, { restore_package: true, ...(reason ? { reason } : {}) })).schedule?.check?.version ?? '?' }),
              })
            }
          >
            {t('gateRestore')}
          </button>
        )}
        {editable && (
          <button
            className="btn"
            data-testid="gate-context-switch"
            onClick={() =>
              setSpec({
                title: t('gateContextTitle', { title: goal.title }),
                hint: t(CONTEXT_HINT[otherContext]),
                confirmLabel: t(otherContext === 'fresh' ? 'gateContextToFresh' : 'gateContextToCarry'),
                run: async (reason) => {
                  await dataModel.setGoalCheck(goal.goal_id, { context: otherContext, ...(reason ? { reason } : {}) })
                  return t('gateContextSet', { context: t(CONTEXT_LABEL[otherContext]) })
                },
              })
            }
          >
            {t(otherContext === 'fresh' ? 'gateContextToFresh' : 'gateContextToCarry')}
          </button>
        )}
        {editable && !editing && (
          <button
            className="btn"
            data-testid="gate-edit"
            onClick={() => {
              setEditing(true)
              setDone('')
              setConflict(null)
            }}
          >
            {t('gateEdit')}
          </button>
        )}
      </div>
      {script && check && <CheckScript goalId={goal.goal_id} version={check.version} />}
      {conflict != null && (
        <div className="mt-2" data-testid="gate-conflict">
          <ErrorBox error={conflict} />
          <Note tone="warn">{t('formConflict')}</Note>
        </div>
      )}
      {done && (
        <Note tone="ok" testId="gate-result" className="mt-3">
          {t('opDone', { what: done })}
        </Note>
      )}
      {editing && (
        <GatesForm
          goal={goal}
          onClose={() => setEditing(false)}
          onSaved={finished}
          onConflict={(e) => {
            setEditing(false)
            setConflict(e)
            onDone()
          }}
        />
      )}
      {spec && <GoalDialog spec={spec} onClose={() => setSpec(null)} onDone={finished} />}
    </Panel>
  )
}

/** Tokens per day of the goal's own activations (last 7 days) and the current period's total. */
function Cost({ goal, state, activations }: { goal: GoalDefinition; state?: GoalState | null; activations?: GoalActivation[] }) {
  const days = useMemo(() => {
    const today = new Date()
    today.setHours(0, 0, 0, 0)
    return Array.from({ length: 7 }, (_, i) => {
      const from = new Date(today)
      from.setDate(today.getDate() - 6 + i)
      const to = new Date(from)
      to.setDate(from.getDate() + 1)
      const tokens = (activations ?? [])
        .filter((a) => a.ended_at_ms >= from.getTime() && a.ended_at_ms < to.getTime())
        .reduce((sum, a) => sum + (a.cost?.total_tokens ?? 0), 0)
      return { from, tokens }
    })
  }, [activations])
  const tokens = usageTokens(currentPeriod(goal, state).usage)
  const max = Math.max(1, ...days.map((d) => d.tokens))
  const week = days.reduce((sum, d) => sum + d.tokens, 0)
  return (
    <Panel title={t('costTitle')} testId="goal-cost">
      <p className="mb-4 text-xs" data-testid="cost-period">
        {t('costPeriod', {
          total: fmtTokens(tokens.total),
          goal: fmtTokens(tokens.goal),
          works: fmtTokens(tokens.works),
          jobs: fmtTokens(tokens.jobs),
        })}
      </p>
      <p className="mb-2 text-xs text-mute">{t('costByDay')}</p>
      <ul className="text-xs">
        {days.map(({ from, tokens }, i) => {
          const today = i === days.length - 1
          return (
            <li key={from.getTime()} className="flex h-7 items-center gap-3" data-testid="cost-day">
              <span className={clsx('w-24 shrink-0 tabular-nums', today ? 'text-fg' : 'text-mute')}>{from.toLocaleDateString(lang, { month: '2-digit', day: '2-digit', weekday: 'short' })}</span>
              <span className="h-1.5 min-w-0 flex-1 rounded-full bg-soft">
                {tokens > 0 && <span className={clsx('block h-1.5 min-w-1.5 rounded-full', today ? 'bg-accent' : 'bg-bar')} style={{ width: `${(tokens / max) * 100}%` }} />}
              </span>
              <span className={clsx('w-12 shrink-0 text-right font-mono tabular-nums', tokens ? 'text-fg' : 'text-mute')}>{fmtTokens(tokens)}</span>
            </li>
          )
        })}
      </ul>
      <p className="mt-2 text-xs text-mute" data-testid="cost-week">
        {t('costWeek', { n: fmtTokens(week) })}
      </p>
    </Panel>
  )
}

/** What the goal did and spent in each of its last statistics periods, newest first; those before it existed are left out. */
function Periods({ goal, rev }: { goal: GoalDefinition; rev?: number }) {
  // The service reads every record for this: asked again when the Goal State moves, not on every poll.
  const stats = useQuery(['goals.stats', goal.goal_id, rev], () => dataModel.goalStats(goal.goal_id, PERIODS), false)
  const rows = (stats.data?.periods ?? []).filter((p, i, all) => i === all.length - 1 || p.end_ms > goal.created_at_ms).reverse()
  const labels = [t('periodActivations'), t('periodTokens'), t('periodPerActivation'), t('periodChecks'), t('periodJobs')]
  const columns = 'sm:grid-cols-[minmax(9rem,1fr)_minmax(0,1.2fr)_minmax(0,1.4fr)_minmax(0,1fr)_minmax(0,1.3fr)_minmax(0,1fr)] sm:gap-x-4'
  return (
    <Panel title={t('periodsTitle')} testId="goal-periods">
      <ErrorBox error={stats.error} />
      {rows.length ? (
        <>
          <div aria-hidden className={clsx('hidden border-b border-line pb-2 text-xs text-mute sm:grid', columns)}>
            {[t('periodStart'), ...labels].map((label) => <span key={label}>{label}</span>)}
          </div>
          <ul className="divide-y divide-line text-xs tabular-nums">
            {rows.map((p, i) => {
              const groups = [
                [p.activations, p.decisions.no_action ?? 0],
                [p.tokens_by_goal, p.tokens_by_works, p.tokens_by_jobs],
                [p.tokens_per_activation],
                [p.checks_true, p.checks_false, p.checks_error],
                [p.job_runs_ok, p.job_runs_failed],
              ]
              const none = (numbers: number[]) => numbers.every((n) => !n)
              return (
                <li key={p.start_ms} className={clsx('py-2 leading-5 last:pb-0 sm:grid sm:items-baseline', columns)} data-testid="period-row">
                  <span className="flex items-baseline gap-2">
                    {new Date(p.start_ms).toLocaleString(lang, { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit' })}
                    {i === 0 && <Tag>{t('periodCurrent')}</Tag>}
                    {groups.every(none) && <span className="ms-auto text-mute sm:hidden">–</span>}
                  </span>
                  {groups.map((numbers, k) => (
                    // A phone leaves out what did not happen.
                    <span key={labels[k]} className={clsx('items-baseline justify-between gap-4 sm:block', none(numbers) ? 'hidden' : 'flex')}>
                      <span className="text-mute sm:sr-only">{labels[k]}</span>
                      <span className={clsx('font-mono', none(numbers) && 'text-mute')}>{numbers.map((n, j) => <Fragment key={j}>{j > 0 && ' / '}<bdi>{fmtTokens(n)}</bdi></Fragment>)}</span>
                    </span>
                  ))}
                </li>
              )
            })}
          </ul>
        </>
      ) : (
        !stats.error && <Empty>{t('loading')}</Empty>
      )}
    </Panel>
  )
}

/** The duties of the self improvement goal, each with what its last activation came to. */
function Duties({ skills, error, activations }: { skills?: SkillsState; error?: unknown; activations?: GoalActivation[] }) {
  const newest = [...(activations ?? [])].sort((a, b) => b.epoch - a.epoch || b.seq - a.seq)
  return (
    <Panel title={t('goalDuties')} testId="goal-duties" extra={<a className="text-accent hover:underline" href="#/skills">{t('goalDutiesOpen')}</a>}>
      <ErrorBox error={error} />
      <p className="mb-3 text-xs leading-5 text-mute">{t('goalDutiesHint')}</p>
      <ul className="divide-y divide-line">
        {dutiesOf(skills).map((duty) => {
          const last = newest.find((a) => concernsDuty(a.reasons, duty.id))
          const on = dutyOn(skills, duty.id)
          return (
            <li key={duty.id} className="py-3 text-xs leading-5 first:pt-0 last:pb-0" data-testid={`duty-${duty.id}`}>
              <div className="flex flex-wrap items-baseline gap-x-3">
                <span className="font-medium">{duty.label ? t(duty.label) : duty.id}</span>
                {skills && <Badge value={t(on ? 'switchOn' : 'switchOff')} tone={on ? 'ok' : 'finished'} />}
              </div>
              {duty.hint && <p className="max-w-3xl text-mute">{t(duty.hint)}</p>}
              <div className="mt-1" data-testid="duty-last">
                {last ? (
                  <>
                    <span className="flex flex-wrap items-baseline gap-x-3 text-mute">
                      {t('dutyLast')} <Badge value={t(DECISION_LABEL[last.decision])} tone={DECISION_TONE[last.decision]} /> <Time ms={last.ended_at_ms} />
                      <Mono>#{last.epoch}.{last.seq}</Mono>
                    </span>
                    <span className="block">{last.summary || last.end_reason}</span>
                  </>
                ) : (
                  <span className="text-mute">{activations ? t('dutyNoConclusion') : t('loading')}</span>
                )}
              </div>
            </li>
          )
        })}
      </ul>
    </Panel>
  )
}

const JOB_CHANGE: Record<string, TextKey> = { put: 'jobChangePut', enable: 'jobChangeEnable', disable: 'jobChangeDisable', rollback: 'jobChangeRollback', delete: 'jobChangeDelete' }

function ChangeDetail({ change }: { change: GoalChange }) {
  if (change.detail == null) return null
  const job = change.kind === 'job' ? (change.detail as { job_id?: string; what?: string; version?: number }) : null
  const label = job?.what ? JOB_CHANGE[job.what] : undefined
  return label ? <span className="block">{t(label, { job: job?.job_id ?? '', v: job?.version ?? '' })}</span> : <Mono className="text-mute">{errorText(change.detail)}</Mono>
}

function Maintenance({ maintenance }: { maintenance: MaintenanceState }) {
  return (
    <Panel title={t('goalMaintenance')} testId="goal-maintenance">
      <h3 className="mb-2 text-xs font-medium text-mute">{t('mntTitle')}</h3>
      <Fields
        rows={[
          [
            t('goalSummary'),
            <span className="text-xs">
              {t('mntCounts', {
                consolidations: maintenance.consolidations ?? 0,
                operations: maintenance.operations ?? 0,
                dispositions: maintenance.dispositions ?? 0,
                abandoned: maintenance.abandoned_batches ?? 0,
              })}
            </span>,
          ],
          [t('mntLastSuccess'), maintenance.last_successful_consolidation_at_ms ? <Time ms={maintenance.last_successful_consolidation_at_ms} /> : null],
          [t('goalLastError'), maintenance.last_error ? <span className="text-xs text-bad">{maintenance.last_error}</span> : null],
        ]}
      />
      <h3 className="mb-1 mt-4 text-xs font-medium text-mute">{t('mntReceipts')} ({maintenance.receipts?.length ?? 0})</h3>
      {maintenance.receipts?.length ? (
        <table className="tbl">
          <thead>
            <tr>
              <th>operation_id</th>
              <th>{t('observeStage')}</th>
              <th>{t('observeBatch')}</th>
              <th>#</th>
              <th>{t('observeOperations')}</th>
              <th>{t('observeDispositions')}</th>
              <th>{t('observeUpdated')}</th>
            </tr>
          </thead>
          <tbody>
            {maintenance.receipts.map((r) => (
              <tr key={r.operation_id} data-testid="receipt-row">
                <td><Mono>{r.operation_id}</Mono></td>
                <td>
                  <Badge value={r.stage} tone={r.stage === 'completed' ? 'ok' : r.stage === 'failed' ? 'bad' : 'pending'} />
                  {r.cleanup_pending && <span className="ml-2"><Badge value={t('cleanupPending')} tone="waiting" /></span>}
                </td>
                <td><Mono>{r.batch_id}</Mono></td>
                <td className="text-xs">#{r.epoch}.{r.activation}</td>
                <td>{r.operations ?? 0}</td>
                <td>{r.dispositions ?? 0}</td>
                <td><Time ms={r.updated_at_ms || r.created_at_ms} />{r.last_error && <span className="block text-xs text-bad">{r.last_error}</span>}</td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : (
        <Empty>{t('mntNoReceipts')}</Empty>
      )}
      <h3 className="mb-1 mt-4 text-xs font-medium text-mute">{t('mntCandidates')} ({maintenance.candidates?.length ?? 0})</h3>
      {maintenance.candidates?.length ? (
        <table className="tbl">
          <thead>
            <tr>
              <th>candidate_id</th>
              <th>{t('observeKind')}</th>
              <th>{t('observeTitle')}</th>
              <th>{t('observeStatus')}</th>
              <th>{t('observeUpdated')}</th>
            </tr>
          </thead>
          <tbody>
            {maintenance.candidates.map((c) => (
              <tr key={c.candidate_id} data-testid="candidate-row">
                <td><Mono>{c.candidate_id}</Mono></td>
                <td><Tag>{c.kind}</Tag></td>
                <td className="text-xs">
                  {c.title}
                  <span className="block text-mute">{c.action} · {c.intent_basis}{c.notify_id && <> · {t('goalNotification')} <Mono>{c.notify_id}</Mono></>}</span>
                  {c.last_error && <span className="block text-bad">{c.last_error}</span>}
                </td>
                <td><Badge value={c.status} tone={c.status === 'needs_confirmation' ? 'waiting' : c.status === 'created' || c.status === 'linked' || c.status === 'approved' ? 'ok' : c.status === 'rejected' || c.status === 'blocked' ? 'bad' : undefined} /></td>
                <td><Time ms={c.updated_at_ms || c.created_at_ms} /></td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : (
        <Empty>{t('mntNoCandidates')}</Empty>
      )}
    </Panel>
  )
}

export default function GoalDetailPage({ goalId }: { goalId: string }) {
  const { mutate } = useSWRConfig()
  const goal = useQuery(['goals.get', goalId], () => dataModel.goal(goalId))
  const state = useQuery(['goals.state', goalId], () => dataModel.goalState(goalId))
  const schedule = useQuery(['goals.schedule', goalId], () => dataModel.goalSchedule(goalId))
  const activations = useQuery(['goals.activations', goalId], () => dataModel.goalActivations(goalId, undefined, ACTIVATIONS))
  const changes = useQuery(['goals.changes', goalId], () => dataModel.goalChanges(goalId, CHANGES))
  const selfImprove = Boolean(goal.data && goalExtension(goal.data)?.builtin === BUILTIN_SELF_IMPROVE)
  const skills = useQuery(selfImprove ? ['skills.state'] : null, () => dataModel.skillsState())
  const back = { href: '#/', label: t('goals') }
  if (!goal.data) {
    return (
      <>
        <PageHead back={back} title={<span className="font-mono">{goalId}</span>} />
        {goal.error ? <ErrorBox error={goal.error} /> : <Empty>{goal.data === null ? t('goalNotFound') : t('loading')}</Empty>}
      </>
    )
  }
  const def = goal.data
  const builtin = goalExtension(def)?.builtin
  const off = Boolean(schedule.data?.switched_off)
  const skip = schedule.data && !off ? lastSkipReason(schedule.data) : undefined
  const last = state.data?.last_activation
  const dutiesOff = off && selfImprove && Boolean(skills.data) && dutiesOf(skills.data).every((d) => !dutyOn(skills.data, d.id))
  const failedActivations = state.data?.activations_failed_in_a_row ?? 0
  const failedWorks = state.data?.works_failed_in_a_row ?? 0
  const refresh = () => void mutate(() => true)
  return (
    <>
      <PageHead
        back={back}
        title={def.title}
        testId="goal-header"
        meta={
          <div className="mt-2 flex flex-wrap gap-x-6 gap-y-1 text-xs text-mute" data-testid="goal-summary">
            <span>
              {t('goalLastActivation')}: {last ? <><Time ms={last.at_ms} /> · {t(DECISION_LABEL[last.decision])}</> : t('goalNoActivation')}
            </span>
            {schedule.data && (
              <span>
                {t('goalNextOpportunity')}: <NextOpportunity schedule={schedule.data} />
              </span>
            )}
            {skip && (
              <span>
                {t('goalLastSkip')}: <SkipReason reason={skip} />
              </span>
            )}
            {failedActivations > 0 && (
              <span className="inline-flex items-baseline gap-2 text-bad" data-testid="goal-failing-activations"><Dot tone="bad" className="self-center" />{t('goalFailingActivations', { n: failedActivations })}</span>
            )}
            {failedWorks > 0 && (
              <span className="inline-flex items-baseline gap-2 text-bad" data-testid="goal-failing-works"><Dot tone="bad" className="self-center" />{t('goalFailingWorks', { n: failedWorks })}</span>
            )}
            {schedule.data?.last_error && <span className="inline-flex items-baseline gap-2 text-bad"><Dot tone="bad" className="self-center" />{t('goalLastError')}: {schedule.data.last_error}</span>}
          </div>
        }
      >
        <Mono className="text-mute">{def.goal_id}</Mono>
        {off ? (
          <span data-testid="goal-off">
            <Badge value={t('goalSwitchedOff')} tone="finished" />
          </span>
        ) : (
          <Badge value={t(STATUS_LABEL[def.status])} tone={STATUS_TONE[def.status]} />
        )}
        <Badge value={t(LIFECYCLE_LABEL[def.lifecycle ?? 'maintain'])} />
        {builtin && <Badge value={`${t('goalBuiltin')}: ${builtin}`} />}
      </PageHead>
      <ErrorBox error={goal.error ?? state.error ?? schedule.error} />
      <Operations goal={def} schedule={schedule.data} dutiesOff={dutiesOff} onDone={refresh} />
      {selfImprove && <Duties skills={skills.data} error={skills.error} activations={activations.data} />}
      <div className="grid grid-cols-1 gap-x-4 lg:grid-cols-2">
        <Definition goal={def} />
        <GoalStatePanel goal={def} state={state.data} />
      </div>
      <div className="grid grid-cols-1 gap-x-4 lg:grid-cols-2">
        <Gates goal={def} state={state.data} schedule={schedule.data} onDone={refresh} />
        <Cost goal={def} state={state.data} activations={activations.data} />
      </div>
      <Periods goal={def} rev={state.data?.rev} />
      <JobsPanel goal={def} off={off} onDone={refresh} />
      {state.data?.maintenance && <Maintenance maintenance={state.data.maintenance} />}
      <Activations goal={def} activations={activations.data} error={activations.error} />
      <Panel title={t('goalChanges')} count={changes.data?.length ?? 0} testId="goal-changes">
        <ErrorBox error={changes.error} />
        {changes.data?.length ? (
          <table className="tbl">
            <tbody>
              {[...changes.data].sort((a, b) => b.seq - a.seq).map((c) => (
                <tr key={c.seq} data-testid="change-row">
                  <td className="w-px text-xs text-mute">{c.seq}</td>
                  <td className="w-px"><Tag>{c.kind}</Tag></td>
                  <td className="text-xs">
                    <Mono>{c.who}</Mono> <span className="text-mute">{t('observeVia')} {c.via}</span>
                    {c.revision != null && <span className="text-mute"> {t('observeRevMeta')} {c.revision}</span>}
                    {c.epoch != null && <span className="text-mute"> {t('observeEpoch')} {c.epoch}</span>}
                    {c.reason && <span className="block">{c.reason}</span>}
                    <ChangeDetail change={c} />
                  </td>
                  <td className="w-px"><Time ms={c.at_ms} /></td>
                </tr>
              ))}
            </tbody>
          </table>
        ) : (
          <Empty>{changes.data ? t('goalNoChanges') : t('loading')}</Empty>
        )}
      </Panel>
    </>
  )
}
