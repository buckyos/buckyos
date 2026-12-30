import { useState } from 'react'
import { ChevronRight } from 'lucide-react'
import { useI18n } from '../../../../i18n/provider'
import { scaledFontSize } from '../../../../theme/typography'
import { openAppLink } from '../../../openApp'
import { record, resourceUrl, type JsonObject } from '../../datamodel/playground'
import { monoStyle } from './styles'
import { ExactModelLabel, PolicyRefusalNote } from '../policy/PolicyWidgets'

const lineStyle = { borderColor: 'var(--aic-line)' }

/** A JSON value behind a disclosure: a card on its own (`card`), a hairline row inside the result card (`row`),
 * or a bare cell whose borders the caller draws (`cell`). */
export function JsonDetails({ label, value, open = false, variant = 'card', className = '' }: { label: string; value: unknown; open?: boolean; variant?: 'card' | 'row' | 'cell'; className?: string }) {
  const { t } = useI18n()
  const [copyState, setCopyState] = useState('')
  const source = JSON.stringify(value, null, 2)
  const preview = source.length > 64000 ? source.slice(0, 64000) : source
  const shell = variant === 'card' ? 'aic-card' : variant === 'row' ? 'border-t' : ''
  const inset = variant === 'card' ? 'px-4' : 'px-4 md:px-5'
  return <details open={open || undefined} className={`group min-w-0 ${shell} ${className}`} style={variant === 'card' ? undefined : lineStyle}>
    <summary className={`flex min-h-11 cursor-pointer list-none items-center gap-2 text-[13px] leading-5 [&::-webkit-details-marker]:hidden ${inset}`} style={{ color: 'var(--cp-text)' }}>
      <ChevronRight size={14} strokeWidth={1.5} className="shrink-0 transition-transform group-open:rotate-90" style={{ color: 'var(--cp-muted)' }} aria-hidden />
      <span className="min-w-0 truncate">{label}</span>
    </summary>
    <div className={`flex min-w-0 flex-col gap-2 pb-4 ${inset}`}>
      <div className="-ml-2.5 flex flex-wrap gap-1">
        <button type="button" className="aic-btn aic-btn-ghost" data-size="sm" onClick={async () => {
          try { await navigator.clipboard.writeText(source); setCopyState('common.copied') } catch { setCopyState('aiCenter.playground.copyFailed') }
        }}>{t(copyState || 'common.copy')}</button>
        <button type="button" className="aic-btn aic-btn-ghost" data-size="sm" onClick={() => {
          const url = URL.createObjectURL(new Blob([source], { type: 'application/json' }))
          const link = document.createElement('a'); link.href = url; link.download = `${label.replace(/[^\p{L}\p{N} -]/gu, '')}.json`; link.click()
          setTimeout(() => URL.revokeObjectURL(url), 1000)
        }}>{t('aiCenter.playground.download')}</button>
      </div>
      <pre className="aic-inset max-h-96 overflow-auto whitespace-pre-wrap p-3 [overflow-wrap:anywhere]" style={{ ...monoStyle, fontSize: scaledFontSize(12), lineHeight: 1.5, color: 'var(--cp-text)' }}>{preview}</pre>
      {source.length > preview.length && <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.playground.truncated')}</p>}
    </div>
  </details>
}

function MediaResult({ value, path }: { value: unknown; path: string }) {
  const { t } = useI18n()
  const [failed, setFailed] = useState(false)
  const ref = record(value)
  const url = resourceUrl(ref)
  const mime = String(ref.mime ?? ref.mime_hint ?? '')
  const kind = mime.startsWith('audio/') || /audio|stems/.test(path) ? 'audio' : mime.startsWith('image/') || /image|mask|last_frame/.test(path) ? 'image' : mime.startsWith('video/') || /video/.test(path) ? 'video' : 'file'
  return <div className="aic-inset flex min-w-0 flex-col gap-2 p-3">
    <p className="aic-id text-xs" style={{ color: 'var(--cp-muted)' }}>{path}</p>
    {url && !failed && kind === 'image' && <img src={url} alt={path} className="max-h-80 max-w-full self-start rounded-lg object-contain" onError={() => setFailed(true)} />}
    {url && !failed && kind === 'audio' && <audio src={url} controls preload="metadata" className="w-full" onError={() => setFailed(true)} />}
    {url && !failed && kind === 'video' && <video src={url} controls preload="metadata" className="max-h-80 w-full rounded-lg" onError={() => setFailed(true)} />}
    {failed && <p className="aic-ink-warn text-[13px]">{t('aiCenter.playground.previewFailed')}</p>}
    {url ? <a href={url} target="_blank" rel="noreferrer" className="aic-link self-start text-[13px] [overflow-wrap:anywhere]">{t('aiCenter.playground.openResource')}</a> : <p className="text-[13px] [overflow-wrap:anywhere]"><span className="aic-id">{String(ref.obj_id ?? '')}</span> · {t('aiCenter.playground.noPreview')}</p>}
    <p className="text-xs [overflow-wrap:anywhere]" style={{ color: 'var(--cp-muted)' }}>{mime || ref.kind as string}</p>
  </div>
}

function collectResources(value: unknown, path = '', result: { path: string; value: unknown }[] = [], depth = 0) {
  if (depth > 12 || result.length >= 32 || value === null || typeof value !== 'object') return result
  const obj = record(value)
  if (['url', 'base64', 'named_object'].includes(String(obj.kind))) { result.push({ path, value }); return result }
  Object.entries(value).forEach(([key, item]) => { if (key !== 'embedding') collectResources(item, path ? `${path}.${key}` : key, result, depth + 1) })
  return result
}

const statusTone: Record<string, string> = { succeeded: 'ok', failed: 'error', error: 'error', cancelled: 'muted', running: 'accent', submitting: 'accent' }

export function PlaygroundResult({ request, response, task, elapsed, error }: { request?: JsonObject; response?: JsonObject; task?: JsonObject; elapsed: number; error?: unknown }) {
  const { t } = useI18n()
  const textBlocks = Array.isArray(record(response?.message).content) ? (record(response?.message).content as unknown[]).map(record) : []
  const embeddings = Array.isArray(response?.data) ? response.data.map(record).filter((item) => Array.isArray(item.embedding)) : []
  const resources = collectResources(response)
  const resultError = error ?? response?.error
  const status = error ? 'error' : String(response?.status ?? 'submitting')
  const exactModel = String(request?.exact_model ?? '')
  return <section className="aic-card min-w-0 overflow-hidden" aria-label={t('aiCenter.playground.result')}>
    <h2 className="aic-section-title px-4 pt-4 md:px-5">{t('aiCenter.playground.result')}</h2>
    {!request && <p className="px-4 pb-5 pt-2 text-[13px] leading-5 md:px-5" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.playground.resultEmpty')}</p>}
    {request && <>
      <div className="flex min-w-0 flex-col gap-2 px-4 pb-4 pt-3 text-[13px] leading-5 md:px-5" aria-live="polite">
        <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
          <span className="inline-flex items-center gap-2">
            <span className="aic-dot" data-tone={statusTone[status] ?? 'muted'} />
            <strong className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{t(`aiCenter.playground.status.${status}`, String(response?.status ?? ''))}</strong>
          </span>
          <span className="aic-num" style={{ color: 'var(--cp-muted)' }}>{(elapsed / 1000).toFixed(1)} s</span>
        </div>
        {exactModel && <ExactModelLabel exactModel={exactModel} />}
        {(Boolean(response?.finish_reason) || Boolean(response?.provider_task_ref)) && <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1">
          {Boolean(response?.finish_reason) && <><dt style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.playground.finishReason')}</dt><dd className="aic-id">{String(response?.finish_reason)}</dd></>}
          {Boolean(response?.provider_task_ref) && <><dt style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.playground.providerTask')}</dt><dd className="aic-id">{String(response?.provider_task_ref)}</dd></>}
        </dl>}
        {Boolean(response?.task_id) && <a className="aic-link self-start [overflow-wrap:anywhere]" href={`/taskcenter?taskid=${encodeURIComponent(String(response?.task_id))}`} target="_blank" rel="noreferrer" onClick={openAppLink}>{t('aiCenter.playground.viewTask')}: {String(response?.task_id)}</a>}
        {Boolean(task?.phase) && <p style={{ color: 'var(--cp-muted)' }}>{String(task?.phase)} {task?.message ? `· ${String(task.message)}` : ''}</p>}
      </div>
      {resultError != null && <div className="px-4 pb-4 md:px-5">
        <div role="alert" className="aic-notice flex-col !items-stretch !gap-2" data-tone="error">
          <strong className="font-medium">{t('aiCenter.playground.error')}</strong>
          <PolicyRefusalNote error={resultError} />
          <pre className="whitespace-pre-wrap [overflow-wrap:anywhere]" style={{ ...monoStyle, fontSize: scaledFontSize(12), lineHeight: 1.5 }}>{typeof resultError === 'string' ? resultError : JSON.stringify(resultError, null, 2)}</pre>
        </div>
      </div>}
      {textBlocks.map((block, index) => (typeof block.text === 'string' || typeof block.summary === 'string') && <div key={index} className="border-t px-4 py-4 md:px-5" style={lineStyle}>
        <div className="aic-label mb-1">{String(block.type)}</div>
        <p className="whitespace-pre-wrap break-words text-sm leading-6" style={{ color: 'var(--cp-text)' }}>{String(block.text ?? block.summary)}</p>
      </div>)}
      {typeof response?.text === 'string' && <p className="whitespace-pre-wrap break-words border-t px-4 py-4 text-sm leading-6 md:px-5" style={{ ...lineStyle, color: 'var(--cp-text)' }}>{response.text}</p>}
      {resources.length > 0 && <div className="flex flex-col gap-3 border-t px-4 py-4 md:px-5" style={lineStyle}>
        {resources.map((resource) => <MediaResult key={resource.path} {...resource} />)}
      </div>}
      {embeddings.length > 0 && <div className="overflow-auto border-t px-1 py-2 md:px-2" style={lineStyle}><table className="aic-table"><thead><tr><th>ID</th><th data-align="end">{t('aiCenter.playground.dimensions')}</th><th>{t('aiCenter.playground.vectorPreview')}</th></tr></thead><tbody>{embeddings.map((item, index) => <tr key={index}><td className="aic-id">{String(item.id ?? item.index ?? index)}</td><td data-align="end">{(item.embedding as unknown[]).length}</td><td className="aic-id text-xs" style={{ color: 'var(--cp-muted)' }}>{JSON.stringify((item.embedding as unknown[]).slice(0, 6))}…</td></tr>)}</tbody></table></div>}
      {['videos', 'answers', 'results', 'captions', 'detections', 'masks', 'segments', 'actions', 'tool_calls', 'pages', 'structure', 'diagnostic'].map((key) => response?.[key] !== undefined && <JsonDetails key={key} variant="row" label={t(`aiCenter.playground.field.${key}`, key)} value={response[key]} open />)}
      {response && <div className="grid border-t sm:grid-cols-2" style={lineStyle}>
        <JsonDetails variant="cell" label={t('aiCenter.playground.usage')} value={response.usage ?? t('aiCenter.playground.notReported')} open />
        <JsonDetails variant="cell" className="max-sm:border-t sm:border-l" label={t('aiCenter.playground.cost')} value={response.cost ?? t('aiCenter.playground.notReported')} open />
      </div>}
      {Boolean(response?.route_trace) && <JsonDetails variant="row" label={t('aiCenter.playground.routeTrace')} value={response?.route_trace} />}
      {Boolean(task?.progress) && <JsonDetails variant="row" label={t('aiCenter.playground.progress')} value={task?.progress} open />}
      <JsonDetails variant="row" label={t('aiCenter.playground.sentRequest')} value={request} />
      {response && <JsonDetails variant="row" label={t('aiCenter.playground.rawResponse')} value={response} />}
      {task && <JsonDetails variant="row" label={t('aiCenter.playground.rawTask')} value={task} />}
    </>}
  </section>
}
