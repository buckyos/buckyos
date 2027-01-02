import { useEffect, useRef, useState } from 'react'
import { Check, CircleDashed, HelpCircle, Minus, X } from 'lucide-react'
import { describeError, runErrorText } from '../../api/session'
import type { CommandRunStep, Json, WishRunView } from '../../api/types'
import { useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { stepState, stepText, type StepState } from './commandRuns'
import { durationText } from './records'
import { isActive } from './WishService'
import './commandRuns.css'

const STATE_TEXT: Record<WishRunView['state'], string> = {
  queued: 'aiworkspace.devicerun.state.queued', snapshotting: 'aiworkspace.devicerun.state.running', running: 'aiworkspace.devicerun.state.running',
  validating: 'aiworkspace.devicerun.state.writing', applying: 'aiworkspace.devicerun.state.writing', succeeded: 'aiworkspace.devicerun.state.succeeded',
  failed: 'aiworkspace.devicerun.state.failed', cancelled: 'aiworkspace.devicerun.state.cancelled', interrupted: 'aiworkspace.devicerun.state.interrupted',
}
const STEP_LABEL: Record<StepState, string> = {
  done: 'aiworkspace.devicerun.stepState.done', failed: 'aiworkspace.devicerun.stepState.failed', running: 'aiworkspace.devicerun.stepState.running', unknown: 'aiworkspace.devicerun.stepState.unknown',
}

const PROCESS_LABEL: Record<NonNullable<CommandRunStep['process_state']>, string> = {
  not_dispatched: 'aiworkspace.devicerun.process.notDispatched',
  refused: 'aiworkspace.devicerun.process.refused',
  start_failed: 'aiworkspace.devicerun.process.startFailed',
  exited: 'aiworkspace.devicerun.process.exited',
  timed_out: 'aiworkspace.devicerun.process.timedOut',
  cancelled: 'aiworkspace.devicerun.state.cancelled',
}

function StepIcon({ state, handled }: { state: StepState; handled: boolean }) {
  const { t } = useAiwsText()
  const Icon = state === 'done' ? Check : handled ? Minus : state === 'failed' ? X : state === 'unknown' ? HelpCircle : CircleDashed
  return <Icon size={16} className={`aiws-dr-step-icon${handled ? '' : ` is-${state}`}`} aria-label={t(STEP_LABEL[state])} />
}

/** The object or the list a text is, when it is one: a tool's request and its answer are JSON. */
function valueOf(text: string): Json | undefined {
  const trimmed = text.trim()
  if (!/^[{[]/.test(trimmed)) return undefined
  try {
    const value = JSON.parse(trimmed) as Json
    return value && typeof value === 'object' ? value : undefined
  } catch { return undefined }
}

/** A value as one reads it: an object by its entries, a text with its own line breaks, nothing escaped. */
function Readable({ value }: { value: Json }) {
  if (typeof value === 'string') return <span className="aiws-dr-text">{value}</span>
  if (value === null || typeof value !== 'object') return <span>{String(value)}</span>
  const entries: [string, Json][] = Array.isArray(value) ? value.map((item, i) => [String(i + 1), item]) : Object.entries(value)
  if (!entries.length) return <span className="aiws-muted">{Array.isArray(value) ? '[]' : '{}'}</span>
  return <dl className="aiws-dr-tree">{entries.map(([name, item]) => <div key={name}><dt>{name}</dt><dd><Readable value={item} /></dd></div>)}</dl>
}

/** What a command printed. While it is at work the newest stays in view, unless the reader scrolled back. */
function Stream({ name, value, live }: { name: string; value: string; live: boolean }) {
  const box = useRef<HTMLPreElement>(null)
  const follow = useRef(true)
  useEffect(() => {
    const el = box.current
    if (live && el && follow.current) el.scrollTop = el.scrollHeight
  }, [live, value])
  const data = live ? undefined : valueOf(value)
  if (data !== undefined) return <div className="aiws-dr-code" data-stream={name}><Readable value={data} /></div>
  return <pre ref={box} className="aiws-dr-code" data-stream={name}
    onScroll={(e) => { follow.current = e.currentTarget.scrollHeight - e.currentTarget.scrollTop - e.currentTarget.clientHeight < 24 }}>{value}</pre>
}

/** The command as it was started. An argument that is a JSON object is shown as what it says. */
function Command({ step }: { step: CommandRunStep }) {
  const words = (step.argv ?? []).map((word) => ({ word, data: valueOf(word) }))
  if (!words.some(({ data }) => data !== undefined)) return <pre className="aiws-dr-code" data-testid="aiws-device-step-command">{step.command}</pre>
  return <div className="aiws-dr-code" data-testid="aiws-device-step-command">
    {words.map(({ word, data }, i) => data === undefined ? <span key={i}>{word} </span> : <div key={i} className="aiws-dr-arg"><Readable value={data} /></div>)}
  </div>
}

function StepRow({ step, ended, last }: { step: CommandRunStep; ended: boolean; last: boolean }) {
  const text = useAiwsText()
  const { t } = text
  const state = stepState(step)
  const shown = state === 'running' && ended ? 'unknown' : state
  const handled = shown === 'failed' && !last && !step.error
  const live = shown === 'running'
  // a step at work is open, to be followed, and stays open when it ends; the reader's own choice stays
  const [opened, setOpened] = useState(live)
  const meta = [
    step.process_state && t(PROCESS_LABEL[step.process_state]),
    step.store_id,
    step.op_id,
    step.signal ? 'signal ' + step.signal : '',
    typeof step.bytes_copied === 'number' ? step.bytes_copied + ' / ' + step.size + ' B' : '',
    step.sha256 && 'SHA-256 ' + step.sha256,
    typeof step.exit_code === 'number' ? t('aiworkspace.devicerun.exitCode', { code: step.exit_code }) : '',
    typeof step.duration_ms === 'number' ? durationText(step.duration_ms, text) : '',
    step.error ? runErrorText({ code: step.error.code ?? '', detail: step.error.detail, retryable: false }) ?? '' : '',
  ].filter(Boolean).join(' · ')
  const facts = [
    { name: 'aiworkspace.devicerun.step.account', value: step.account },
    { name: 'aiworkspace.devicerun.step.cwd', value: step.cwd },
    { name: 'aiworkspace.devicerun.step.from', value: step.from },
    { name: 'aiworkspace.devicerun.step.to', value: step.to },
  ].filter(({ value }) => value)
  const streams = [
    { name: 'stdout', value: step.stdout, truncated: step.stdout_truncated },
    { name: 'stderr', value: step.stderr, truncated: step.stderr_truncated },
  ].flatMap(({ name, value, truncated }) => typeof value === 'string' && (value || !live) ? [{ name, value, truncated }] : [])
  return (
    <li className="aiws-dr-step" data-testid="aiws-device-step" data-state={shown} data-kind={step.kind} data-action={step.action ?? ''}>
      <StepIcon state={shown} handled={handled} />
      <div className="aiws-dr-step-body">
        <div>{stepText(step)}</div>
        {meta && <div className={shown === 'failed' && !handled ? 'aiws-error' : 'aiws-muted'}>{meta}</div>}
        {step.error?.detail && !meta.includes(step.error.detail) && <pre className="aiws-dr-code">{step.error.detail}</pre>}
        {(step.command || facts.length > 0 || streams.length > 0) && (
          <details open={opened} onToggle={(e) => setOpened(e.currentTarget.open)}>
            <summary>{t('aiworkspace.devicerun.output')}</summary>
            {step.command && <><b>{t('aiworkspace.devicerun.executed')}</b><Command step={step} /></>}
            {facts.length > 0 && <dl className="aiws-wd-props">{facts.map(({ name, value }) => <div key={name}><dt>{t(name)}</dt><dd>{value}</dd></div>)}</dl>}
            {streams.map(({ name, value, truncated }) => <div key={name}>
              <b>{name}</b>{truncated && <span className="aiws-warning"> · {t('aiworkspace.datasource.truncated')}</span>}
              <Stream name={name} value={value} live={live} />
            </div>)}
          </details>
        )}
      </div>
    </li>
  )
}

export function CommandRunProgress({ run, recordedFailure = false }: { run: WishRunView; recordedFailure?: boolean }) {
  const store = useStore()
  const { t } = useAiwsText()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const active = isActive(run)
  const cancelling = active && Boolean(run.cancel)
  const steps = run.steps ?? []
  const act = (work: () => Promise<unknown>) => {
    setBusy(true)
    setError(null)
    work().catch((e: unknown) => setError(describeError(e))).finally(() => setBusy(false))
  }
  const said = run.state === 'failed' || run.state === 'interrupted' || run.state === 'cancelled' ? runErrorText(run.error) : undefined
  return (
    <div className="aiws-dr-progress" data-testid="aiws-device-run" data-run-id={run.run_id} data-state={run.state}>
      {!(recordedFailure && run.state === 'failed') && <div className={`aiws-dr-state is-${run.state}`} role="status" data-testid="aiws-device-run-state">
        <b>{t(cancelling ? 'aiworkspace.devicerun.state.cancelling' : STATE_TEXT[run.state])}</b>
        {said && <span>{said}</span>}
      </div>}
      {active && <div className="aiws-muted">{t('aiworkspace.devicerun.keepsRunning')}</div>}
      {run.delegation && <div className="aiws-muted">{[!run.delegation.trial && t('aiworkspace.devicerun.version', { version: run.delegation.version }), run.delegation.agent_id, run.run_id].filter(Boolean).join(' · ')}</div>}
      {steps.length > 0 && <ol className="aiws-dr-steps">{steps.map((step, i) => <StepRow key={step.seq} step={step} ended={!active} last={i === steps.length - 1} />)}</ol>}
      {run.state === 'interrupted' && <div className="aiws-warning">{t('aiworkspace.devicerun.interruptedHint')}</div>}
      <div className="aiws-inline-form">
        {active && !cancelling && <button type="button" data-testid="aiws-device-run-cancel" disabled={busy} onClick={() => act(() => store.wish.cancel(run))}>{t('aiworkspace.devicerun.cancelRun')}</button>}
        {run.state === 'interrupted' && (
          <>
            <button type="button" className="is-primary" data-testid="aiws-device-run-resume" disabled={busy} onClick={() => act(() => store.wish.continueDelegated(run, 'proc.resume'))}>{t('aiworkspace.devicerun.resume')}</button>
            <button type="button" data-testid="aiws-device-run-abandon" disabled={busy} onClick={() => act(() => store.wish.cancel(run))}>{t('aiworkspace.devicerun.abandon')}</button>
          </>
        )}
        {run.retry_write && (
          <>
            <button type="button" className="is-primary" data-testid="aiws-device-run-rewrite" disabled={busy} onClick={() => act(() => store.wish.continueDelegated(run, 'proc.retry_write'))}>{t('aiworkspace.devicerun.rewrite')}</button>
            <button type="button" data-testid="aiws-device-run-overwrite" disabled={busy} onClick={() => act(() => store.wish.continueDelegated(run, 'proc.retry_write', { overwrite: true }))}>{t('aiworkspace.devicerun.overwrite')}</button>
          </>
        )}
      </div>
      {run.retry_write && <div className="aiws-muted">{t('aiworkspace.devicerun.rewriteHint')}</div>}
      {error && <div className="aiws-error" role="alert">{error}</div>}
    </div>
  )
}
