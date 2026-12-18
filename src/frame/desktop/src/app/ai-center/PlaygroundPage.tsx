import { useEffect, useRef, useState } from 'react'
import useSWR from 'swr'
import { Play, RefreshCw, Square } from 'lucide-react'
import { LoadingOrb } from '../../components/LoadingOrb'
import { useI18n } from '../../i18n/provider'
import { isMockRuntime } from '../../runtime'
import { cancelPlaygroundTask, getPlaygroundTask, invokePlayground, listPlaygroundModels } from '../../api/aicc_playground'
import { useProviders } from './hooks/use-aicc-store'
import { useMyModelPrices } from './hooks/use-policy-api'
import { formatCredit, isPositiveCredit, modelLimitStatus } from './datamodel/policy'
import { usePriceText } from './components/policy/policy-labels'
import type { ApiType } from './mock/types'
import { defaultRequest, importRequest, PLAYGROUND_APIS, taskResponse, validateRequest, type JsonObject, type ValidationIssue } from './datamodel/playground'
import { RequestFields } from './components/playground/RequestFields'
import { checkboxClass, controlClass, monoStyle, rowClass } from './components/playground/styles'
import { JsonDetails, PlaygroundResult } from './components/playground/PlaygroundResult'

interface PlaygroundRun {
  id: number
  startedAt: number
  elapsed: number
  request: JsonObject
  response?: JsonObject
  task?: JsonObject
  error?: unknown
  submitting: boolean
  monitoring: boolean
  monitorError?: string
  cancelRequested?: boolean
}

function describeError(error: unknown): unknown {
  if (error instanceof Error) return { ...error, name: error.name, message: error.message }
  return error
}

export function PlaygroundPage({ active = true }: { active?: boolean }) {
  const { t, locale } = useI18n()
  const providers = useProviders()
  const [api, setApi] = useState<ApiType>('llm')
  const [params, setParams] = useState<JsonObject>(() => defaultRequest('llm'))
  const [provider, setProvider] = useState('')
  const [advanced, setAdvanced] = useState(false)
  const [source, setSource] = useState('')
  const [importError, setImportError] = useState('')
  const [importNotice, setImportNotice] = useState('')
  const [issues, setIssues] = useState<ValidationIssue[]>([])
  const [formVersion, setFormVersion] = useState(0)
  const [run, setRun] = useState<PlaygroundRun>()
  const [cancelling, setCancelling] = useState(false)
  const requestId = useRef(0)
  const mounted = useRef(true)
  useEffect(() => { mounted.current = true; return () => { mounted.current = false } }, [])
  const { data: models, error: modelsError, isLoading, mutate } = useSWR(active ? ['aicc-playground-models', providers] : null, () => listPlaygroundModels(providers), { revalidateOnFocus: false, shouldRetryOnError: false, keepPreviousData: true })
  const prices = useMyModelPrices()
  const priceText = usePriceText()
  // The viewer's price and limit state of a model, for its option label (§6 Models / Playground).
  const policyMark = (exact: string) => {
    const model = prices.models.get(exact)
    const status = modelLimitStatus(prices.effective?.limits ?? [], exact)
    const parts = [
      model ? priceText(model.price) : '',
      status === 'near_limit' ? t('aiCenter.policy.status.nearLimit', 'Near limit') : status ? t('aiCenter.policy.status.exhausted', 'Used up') : '',
    ].filter(Boolean)
    return parts.length ? ` · ${parts.join(' · ')}` : ''
  }
  const matchingModels = (models ?? []).filter((model) => model.api_types.includes(api) && (!provider || model.provider === provider))
  const exactModel = String(params.exact_model ?? '')
  const selectedModel = matchingModels.find((model) => model.exact_model === exactModel)
  const running = Boolean(run && !run.error && (run.submitting || run.response?.status === 'running'))
  const taskId = run?.response?.status === 'running' && typeof run.response.task_id === 'string' ? run.response.task_id : undefined
  const runId = run?.id
  const monitoring = run?.monitoring

  useEffect(() => {
    if (!running) return
    const timer = window.setInterval(() => setRun((current) => current ? { ...current, elapsed: Date.now() - current.startedAt } : current), 500)
    return () => window.clearInterval(timer)
  }, [running])

  useEffect(() => {
    if (!taskId || !monitoring) return
    let stopped = false
    let timer: ReturnType<typeof setTimeout>
    const deadline = Date.now() + 10 * 60 * 1000
    const poll = async () => {
      try {
        const task = await getPlaygroundTask(taskId)
        if (stopped) return
        const terminal = task.phase === 'Terminal'
        setRun((current) => current && current.id === runId ? { ...current, task, response: taskResponse(task, current.response!), elapsed: Date.now() - current.startedAt, monitoring: !terminal } : current)
        if (!terminal) {
          if (Date.now() >= deadline) setRun((current) => current && current.id === runId ? { ...current, monitoring: false, monitorError: 'monitorTimeout' } : current)
          else timer = setTimeout(() => void poll(), 1500)
        }
      } catch (error) {
        if (!stopped) setRun((current) => current && current.id === runId ? { ...current, monitoring: false, monitorError: error instanceof Error ? error.message : String(error) } : current)
      }
    }
    void poll()
    return () => { stopped = true; clearTimeout(timer) }
  }, [taskId, monitoring, runId])

  const updateParams = (next: JsonObject) => { setParams(next); setIssues([]); setImportNotice('') }
  const start = async () => {
    const errors = validateRequest(api, params)
    setIssues(errors)
    if (errors.length || !selectedModel || running) return
    const id = ++requestId.current
    const request = structuredClone(params)
    const startedAt = Date.now()
    setRun({ id, request, startedAt, elapsed: 0, submitting: true, monitoring: false })
    try {
      const response = await invokePlayground(api, request)
      if (!mounted.current) return
      if (!['succeeded', 'failed', 'running'].includes(String(response.status)) || typeof response.task_id !== 'string' || !response.task_id) {
        setRun({ id, request, response, startedAt, elapsed: Date.now() - startedAt, submitting: false, monitoring: false, error: t('aiCenter.playground.invalidResponse') })
        return
      }
      setRun({ id, request, response, startedAt, elapsed: Date.now() - startedAt, submitting: false, monitoring: response.status === 'running' })
    } catch (error) {
      if (mounted.current) setRun({ id, request, startedAt, elapsed: Date.now() - startedAt, submitting: false, monitoring: false, error: describeError(error) })
    }
  }

  return <div className="flex min-w-0 flex-col gap-6" style={{ color: 'var(--cp-text)' }}>
    <div className="flex items-start justify-between gap-3">
      <div className="min-w-0"><h1 className="aic-page-title">{t('aiCenter.playground.title')}</h1><p className="aic-page-desc">{t('aiCenter.playground.subtitle')}</p></div>
      <button type="button" aria-label={t('aiCenter.playground.refreshModels')} disabled={isLoading} onClick={() => void mutate()} className="aic-icon-btn max-md:!size-10">{isLoading ? <LoadingOrb size={16} decorative /> : <RefreshCw size={16} strokeWidth={1.5} />}</button>
    </div>
    {isMockRuntime() && <p className="aic-notice !items-start" data-tone="warning"><DotSlot tone="warning" />{t('aiCenter.playground.mock')}</p>}
    <div className="grid min-w-0 items-start gap-6" style={{ gridTemplateColumns: 'repeat(auto-fit, minmax(min(100%, 320px), 1fr))' }}>
      <form className="flex min-w-0 flex-col gap-4" onSubmit={(event) => { event.preventDefault(); void start() }}>
        <fieldset disabled={running} className="aic-card flex min-w-0 flex-col gap-4 p-4 md:p-5">
          <legend className="aic-section-title float-left w-full">{t('aiCenter.playground.request')}</legend>
          <label className={fieldLabel}><span>{t('aiCenter.providers.apiType')}</span><select aria-label={t('aiCenter.providers.apiType')} className={controlClass} value={api} onChange={(event) => {
            const next = event.target.value as ApiType
            setApi(next); setParams(defaultRequest(next)); setIssues([]); setImportNotice(''); setImportError(''); setFormVersion((value) => value + 1)
          }}>{(Object.keys(PLAYGROUND_APIS) as ApiType[]).map((key) => <option key={key} value={key}>{key} · {t(`aiCenter.playground.api.${key}`)}</option>)}</select></label>
          <div className="grid gap-3" style={{ gridTemplateColumns: 'repeat(auto-fit, minmax(min(100%, 220px), 1fr))' }}>
            <label className={fieldLabel}><span>{t('aiCenter.playground.field.provider')}</span><select aria-label={t('aiCenter.playground.field.provider')} className={controlClass} value={provider} onChange={(event) => { setProvider(event.target.value); updateParams({ ...params, exact_model: '' }) }}>
              <option value="">{t('aiCenter.playground.allProviders')}</option>{[...new Set((models ?? []).map((model) => model.provider))].sort().map((name) => <option key={name}>{name}</option>)}
            </select></label>
            <label className={fieldLabel}><span>{t('aiCenter.playground.model')}</span><select aria-label={t('aiCenter.playground.model')} className={controlClass} value={exactModel} onChange={(event) => updateParams({ ...params, exact_model: event.target.value })}>
              <option value="">{t('aiCenter.playground.chooseModel')}</option>{exactModel && !selectedModel && <option value={exactModel}>{exactModel} ({t('aiCenter.playground.unavailable')})</option>}
              {matchingModels.map((model) => <option key={model.exact_model} value={model.exact_model}>{model.exact_model}{model.health && model.health !== 'available' && model.health !== 'healthy' ? ` · ${model.health}` : ''}{policyMark(model.exact_model)}</option>)}
            </select></label>
          </div>
          {selectedModel && <PolicyNotice exactModel={selectedModel.exact_model} prices={prices} balanceText={formatCredit(prices.effective?.balance, locale)} />}
          {isLoading && <p role="status" className="text-[13px]" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.playground.loadingModels')}</p>}
          {modelsError && <div role="alert" className="flex flex-wrap items-center gap-x-3 gap-y-2 text-[13px]"><span className="aic-ink-error">{t('aiCenter.playground.modelsError')}</span> <button type="button" className="aic-btn max-md:!min-h-10" data-size="sm" onClick={() => void mutate()}>{t('common.retry')}</button></div>}
          {!isLoading && !modelsError && !matchingModels.length && <p className="text-[13px]" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.playground.noModels')}</p>}
          <label className={fieldLabel}><span>{t('aiCenter.playground.executionMode')}</span><select aria-label={t('aiCenter.playground.executionMode')} className={controlClass} value={String(params.execution_mode ?? 'immediate')} onChange={(event) => updateParams({ ...params, execution_mode: event.target.value })}>
            <option value="immediate">{t('aiCenter.playground.immediate')}</option>{api !== 'decision' && <option value="stream">{t('aiCenter.playground.stream')}</option>}
          </select></label>
          {api === 'llm' && <div className="flex flex-col">
            <label className={rowClass}><input type="checkbox" className={checkboxClass} checked={params.web_search === true} onChange={(event) => updateParams({ ...params, web_search: event.target.checked })} />{t('aiCenter.playground.webSearch')}</label>
            <p className="pl-6 text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.playground.webSearchHint')}</p>
          </div>}
          <div className="flex min-w-0 flex-col gap-3 border-t pt-4" style={lineStyle}>
            <p className="text-xs" style={{ color: 'var(--cp-muted)' }}><span className="aic-id" style={{ color: 'var(--cp-text)' }}>{PLAYGROUND_APIS[api].method}</span> · {t('aiCenter.playground.optionalHint')}</p>
            <RequestFields key={`${api}-${formVersion}`} fields={PLAYGROUND_APIS[api].fields.filter((field) => field.key !== 'web_search')} value={params} onChange={updateParams} />
          </div>
          <div className="flex min-w-0 flex-col gap-3 border-t pt-3" style={lineStyle}>
            <label className={rowClass}><input type="checkbox" className={checkboxClass} checked={advanced} onChange={(event) => setAdvanced(event.target.checked)} />{t('aiCenter.playground.advanced')}</label>
            {advanced && <div className="flex min-w-0 flex-col gap-3 pl-6">
              <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.playground.importHint')}</p>
              <textarea aria-label={t('aiCenter.playground.requestJson')} className={controlClass} style={monoStyle} rows={8} value={source} onChange={(event) => setSource(event.target.value)} />
              <div className="flex flex-wrap gap-2">
                <button type="button" className="aic-btn max-md:!min-h-10" data-size="sm" onClick={() => {
                  try {
                    const imported = importRequest(source, api)
                    setApi(imported.api); setParams(imported.params); setProvider(''); setIssues([]); setImportError(''); setFormVersion((value) => value + 1)
                    setImportNotice(t('aiCenter.playground.imported') + (imported.removed.length ? ` ${t('aiCenter.playground.removed')}: ${imported.removed.join(', ')}` : ''))
                  } catch (error) { setImportError(t(`aiCenter.playground.${error instanceof SyntaxError ? 'invalidJson' : error instanceof Error ? error.message : 'invalidImport'}`)); setImportNotice('') }
                }}>{t('aiCenter.playground.extract')}</button>
                <button type="button" className="aic-btn aic-btn-ghost max-md:!min-h-10" data-size="sm" onClick={() => setSource(JSON.stringify({ method: PLAYGROUND_APIS[api].method, params }, null, 2))}>{t('aiCenter.playground.editCurrent')}</button>
              </div>
              {importError && <p role="alert" className="aic-ink-error text-[13px]">{importError}</p>}
            </div>}
            {importNotice && <p role="status" className="flex items-start gap-2 text-[13px] leading-5"><DotSlot tone="ok" /><span className="min-w-0 [overflow-wrap:anywhere]">{importNotice}</span></p>}
          </div>
        </fieldset>
        {issues.length > 0 && <ul role="alert" className="aic-notice flex-col !items-stretch !gap-1" data-tone="error">{issues.map((issue, index) => <li key={index} className="[overflow-wrap:anywhere]"><span className="aic-id">{issue.path}</span>: {t(`aiCenter.playground.validation.${issue.code}`)}</li>)}</ul>}
        <div className="flex flex-wrap items-center gap-2">
          <button type="submit" disabled={running || !selectedModel || Boolean(modelsError)} className="aic-btn aic-btn-primary max-md:!min-h-10"><Play size={14} strokeWidth={1.5} />{t(running ? 'aiCenter.playground.running' : 'aiCenter.playground.run')}</button>
          <button type="button" disabled={running} className="aic-btn aic-btn-ghost max-md:!min-h-10" onClick={() => { setParams(defaultRequest(api)); setIssues([]); setImportError(''); setImportNotice(''); setSource(''); setFormVersion((value) => value + 1) }}>{t('common.reset')}</button>
          {taskId && <button type="button" disabled={cancelling || run?.cancelRequested} className="aic-btn max-md:!min-h-10" onClick={async () => {
            setCancelling(true)
            try {
              const receipt = await cancelPlaygroundTask(taskId)
              setRun((current) => current && current.id === runId ? { ...current, cancelRequested: receipt.accepted === true, monitorError: receipt.accepted === true ? undefined : t('aiCenter.playground.cancelRejected'), monitoring: true } : current)
            } catch (error) { setRun((current) => current && current.id === runId ? { ...current, monitorError: error instanceof Error ? error.message : String(error) } : current) }
            finally { if (mounted.current) setCancelling(false) }
          }}><Square size={14} strokeWidth={1.5} />{t(run?.cancelRequested ? 'aiCenter.playground.cancelRequested' : 'aiCenter.playground.cancel')}</button>}
        </div>
        <JsonDetails label={t('aiCenter.playground.requestPreview')} value={{ method: PLAYGROUND_APIS[api].method, params }} />
      </form>
      <div className="flex min-w-0 flex-col gap-4">
        {run?.monitorError && <div role="alert" className="aic-notice flex-col !items-stretch !gap-2" data-tone="warning">
          <p>{t('aiCenter.playground.monitorError')}</p><p className="[overflow-wrap:anywhere]" style={{ color: 'var(--cp-muted)' }}>{run.monitorError === 'monitorTimeout' ? t('aiCenter.playground.monitorTimeout') : run.monitorError}</p>
          {taskId && <button type="button" className="aic-btn self-start max-md:!min-h-10" data-size="sm" onClick={() => setRun((current) => current ? { ...current, monitoring: true, monitorError: undefined } : current)}>{t('aiCenter.playground.resumeMonitoring')}</button>}
        </div>}
        <PlaygroundResult key={run?.id ?? 0} request={run?.request} response={run?.response} task={run?.task} elapsed={run?.elapsed ?? 0} error={run?.error} />
      </div>
    </div>
  </div>
}

const fieldLabel = 'flex min-w-0 flex-col gap-1.5 text-[13px] leading-5'
const lineStyle = { borderColor: 'var(--aic-line)' }

/** A status dot centred on the first 20px line of the text beside it. */
function DotSlot({ tone }: { tone: 'ok' | 'warning' | 'error' }) {
  return <span className="flex h-5 shrink-0 items-center" aria-hidden><span className="aic-dot" data-tone={tone} /></span>
}

/** Why a call to the chosen model would be refused before it runs: no price for this viewer, an AI Credit
 * balance at or below zero for a priced model, or a limit used up. The service still decides. */
function PolicyNotice({ exactModel, prices, balanceText }: { exactModel: string; prices: ReturnType<typeof useMyModelPrices>; balanceText: string }) {
  const { t } = useI18n()
  const model = prices.models.get(exactModel)
  const status = modelLimitStatus(prices.effective?.limits ?? [], exactModel)
  let text = ''
  if (model?.price.state === 'unpriced') text = t('aiCenter.playground.unpricedNotice', 'This model has no price for you, so calls are refused. An administrator can price it or make it free.')
  else if (model?.price.state === 'priced' && prices.effective && !isPositiveCredit(prices.effective.balance)) text = t('aiCenter.playground.creditNotice', 'Your AI Credit balance is {{balance}}: calls to this priced model are refused until it is recharged.', { balance: balanceText })
  else if (status === 'exhausted' || status === 'forbidden') text = t('aiCenter.playground.limitNotice', 'A limit on this model is used up, so calls are refused until it resets.')
  if (!text) return null
  return <p data-testid="playground-policy-notice" className="flex items-start gap-2 text-[13px] leading-5"><DotSlot tone="warning" /><span className="min-w-0">{text}</span></p>
}
